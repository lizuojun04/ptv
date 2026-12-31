use super::*;
use crate::{
    host::{self, Catalog, Node, Op, Pane, Side, View, Window},
    workspace::{self as ws, Session},
};
use std::{sync::mpsc, thread};
mod manager;
mod tree;
pub use tree::Command;

#[derive(Clone)]
pub struct Config {
    pub mode: Mode,
    pub theme: String,
    pub manifests: serde_json::Value,
}

struct Loaded {
    id: String,
    window: Window,
    remote: Option<Session>,
    root: PathBuf,
    paths: Vec<PathBuf>,
}
impl Loaded {
    fn open(node: &Node, op: Op) -> io::Result<Self> {
        if node.direct.is_some() {
            host::pending::replay(&node.id)?
        }
        let window = host::window(&node.id, op)?;
        let view = &window.view;
        let (remote, root, paths) = if node.direct.is_some() {
            let args = std::iter::once(&view.root)
                .chain(&view.tabs)
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let (session, root, files) = Session::start(node, args)?;
            (Some(session), root, files)
        } else {
            if !view.root.is_dir() {
                return Err(io::Error::other(format!(
                    "Directory unavailable · {}",
                    view.root.display()
                )));
            }
            (
                None,
                view.root.clone(),
                view.tabs.iter().filter(|t| t.is_file()).cloned().collect(),
            )
        };
        Ok(Self {
            id: node.id.clone(),
            window,
            remote,
            root,
            paths,
        })
    }
    fn build(self, config: &Config) -> io::Result<(App, String, Window)> {
        let mut app = App::new(
            self.root,
            self.paths,
            config.mode,
            pt_render::Plugins::new(&config.manifests, &config.theme),
        )?;
        if let Some(session) = self.remote {
            app.attach(session)
        }
        let view = &self.window.view;
        let local = |p: &Path| {
            app.remote
                .as_ref()
                .map_or_else(|| p.to_owned(), |r| r.session.m.local(p))
        };
        let docs: Vec<_> = view
            .tabs
            .iter()
            .map(|t| {
                app.docs
                    .iter()
                    .find(|(_, d)| d.path == local(t))
                    .map(|(&id, _)| id)
            })
            .collect();
        if docs.iter().any(Option::is_none) {
            app.notice = "Some files are no longer available".into()
        }
        let side = &view.side;
        app.tree.visible = side.files || app.id() == 0;
        app.tree.expanded = side.expanded.iter().map(|p| local(p)).collect();
        app.tree.show_hidden = side.hidden;
        app.tree.show_ignored = side.ignored;
        if app.tree.visible {
            app.tree
                .refresh(side.selected.as_deref().map(local).as_deref())?
        }
        if app.id() != 0 {
            app.pages.clear();
            for (&i, pane) in &view.panes {
                let id = docs
                    .get(pane.tab)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| *app.docs.keys().next().unwrap());
                let mut page = Page::new(id);
                for (&tab, &(block, row)) in &pane.positions {
                    if let Some(&Some(key)) = docs.get(tab) {
                        let anchor = crate::page::Anchor {
                            block: block.min(app.docs[&key].blocks.len().saturating_sub(1)),
                            row,
                        };
                        if key == id {
                            page.reader.top = anchor
                        } else {
                            page.history.insert(key, anchor);
                        }
                    }
                }
                app.pages.insert(i, page);
            }
            app.win = view.active;
            app.last = *app.pages.keys().next_back().unwrap();
            app.layout = view.layout.clone();
            app.focus = Focus::Page(app.win);
            app.outline.visible = side.outline;
            app.outline.idx = side.heading;
            app.outline.folded = side.folded.iter().copied().collect();
        }
        host::last(self.id.clone(), self.window.number)?;
        Ok((app, self.id, self.window))
    }
}
type Job<T> = mpsc::Receiver<io::Result<T>>;
fn job<T: Send + 'static>(f: impl FnOnce() -> io::Result<T> + Send + 'static) -> Job<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}
pub(super) struct Sidebar {
    config: Config,
    catalog: Catalog,
    updates: mpsc::Receiver<Catalog>,
    id: String,
    window: Window,
    saved: Option<Job<Window>>,
    due: Instant,
    action: Option<Job<Option<Loaded>>>,
    nav: tree::Nav,
    manager: Option<manager::Manager>,
}
impl Sidebar {
    fn update(&mut self, w: Window, notice: &mut String) {
        if w.number != self.window.number {
            *notice = format!("Concurrent changes · saved as window {}", w.number);
            let _ = host::last(self.id.clone(), w.number);
            self.nav.activate(&self.id, w.number)
        }
        self.window = w
    }
    fn write(&mut self, view: View) {
        let (id, n, rev) = (self.id.clone(), self.window.number, self.window.revision);
        self.saved = Some(job(move || {
            host::window(&id, Op::Save(n, rev, Box::new(view)))
        }));
    }
    fn flush(&mut self, view: View, notice: &mut String) -> io::Result<()> {
        if let Some(rx) = self.saved.take()
            && let Ok(w) = rx.recv().map_err(io::Error::other)?
        {
            self.update(w, notice)
        }
        if self.window.view != view {
            let (n, rev) = (self.window.number, self.window.revision);
            match host::window(&self.id, Op::Save(n, rev, Box::new(view.clone()))) {
                Ok(w) => self.update(w, notice),
                Err(e) if self.id != self.catalog.local && e.kind() != io::ErrorKind::NotFound => {
                    host::pending::defer(&self.id, n, rev, &view)?;
                    *notice = format!("Window queued locally · {e}")
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    fn poll(&mut self, app: &mut App) -> io::Result<bool> {
        let mut redraw = false;
        if let Some(result) = self.saved.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.saved = None;
            match result {
                Ok(w) => self.update(w, &mut app.notice),
                Err(e) => {
                    self.due = Instant::now() + Duration::from_secs(3);
                    return Err(e);
                }
            }
            redraw = true;
        }
        if let Some(result) = self.action.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.action = None;
            if let Some(next) = result? {
                app.finish_sync()?;
                self.flush(app.snapshot(), &mut app.notice)?;
                let (mut app2, id, window) = next.build(&self.config)?;
                if app.notice.starts_with("Window queued")
                    || app.notice.starts_with("Concurrent changes")
                {
                    app2.notice = std::mem::take(&mut app.notice);
                }
                self.nav.activate(&id, window.number);
                self.nav.focus = false;
                self.id = id;
                self.window = window;
                app2.block_register = app.block_register.take();
                app2.browsers = std::mem::take(&mut app.browsers);
                *app = app2;
            } else {
                if let Some(m) = &mut self.manager {
                    m.filter.clear();
                }
                app.notice.clear()
            }
            redraw = true;
        }
        // Publish a new catalog and its newly attached page in the same frame.
        if self.action.is_none()
            && let Some(c) = self.updates.try_iter().last()
        {
            self.catalog = c;
            if let Some(r) = &mut app.remote
                && let Ok(n) = self.catalog.node(&self.id)
            {
                r.session.name = n.name.clone();
                *r.session.m.name.lock().unwrap() = n.name.clone();
            }
            redraw = true;
        }
        redraw |= self.poll_connection(app);
        if self.saved.is_none() && Instant::now() >= self.due && !app.editing() {
            self.due = Instant::now() + Duration::from_millis(400);
            let view = app.snapshot();
            if view != self.window.view && app.remote.as_ref().is_none_or(|r| r.session.online) {
                self.write(view)
            }
        }
        Ok(redraw)
    }
}
impl App {
    pub fn launch(config: Config, node: &Node, op: Op) -> io::Result<Self> {
        let (mut app, id, window) = Loaded::open(node, op)?.build(&config)?;
        let mut nav = tree::Nav::default();
        nav.activate(&id, window.number);
        app.sidebar = Some(Sidebar {
            config,
            catalog: host::list()?,
            updates: host::watch(),
            id,
            window,
            nav,
            manager: None,
            saved: None,
            action: None,
            due: Instant::now() + Duration::from_millis(400),
        });
        Ok(app)
    }
    pub(super) fn interrupt_host(&mut self, k: KeyEvent) -> bool {
        if let Some(side) = &mut self.sidebar
            && side.action.is_some()
        {
            match k.code {
                Esc => {
                    side.action = None;
                    self.notice = "Stopped waiting · submitted operations can still finish".into()
                }
                Char('Q') => self.exit = true,
                Char('c') if k.modifiers.contains(Mods::CONTROL) => self.exit = true,
                _ => (),
            }
            return true;
        }
        false
    }
    pub fn save_window(&mut self) -> io::Result<()> {
        let view = self.snapshot();
        if let Some(side) = &mut self.sidebar {
            side.flush(view, &mut self.notice)?
        }
        Ok(())
    }
    pub(super) fn windows_tick(&mut self) -> bool {
        let Some(mut side) = self.sidebar.take() else {
            return false;
        };
        let result = side.poll(self);
        self.sidebar = Some(side);
        result.unwrap_or_else(|e| {
            self.notice = e.to_string();
            true
        })
    }
    fn snapshot(&self) -> View {
        let indices: BTreeMap<_, _> = self
            .docs
            .keys()
            .enumerate()
            .map(|(i, &key)| (key, i))
            .collect();
        let panes = self
            .pages
            .iter()
            .map(|(&i, p)| {
                let positions = p
                    .history
                    .iter()
                    .chain(std::iter::once((&p.id, &p.reader.top)))
                    .filter_map(|(id, a)| indices.get(id).map(|t| (*t, (a.block, a.row))))
                    .collect();
                (
                    i,
                    Pane {
                        tab: indices[&p.id],
                        positions,
                    },
                )
            })
            .collect();
        View {
            root: ws::display(self.root()),
            tabs: self
                .docs
                .iter()
                .filter(|(id, _)| **id != 0)
                .map(|(_, d)| ws::display(&d.path))
                .collect(),
            layout: self.layout.clone(),
            active: self.win,
            panes,
            side: Side {
                files: self.tree.visible,
                expanded: self.tree.expanded.iter().map(|p| ws::display(p)).collect(),
                selected: self.tree.selected().map(ws::display),
                hidden: self.tree.show_hidden,
                ignored: self.tree.show_ignored,
                outline: self.outline.visible,
                heading: self.outline.idx,
                folded: self.outline.folded.iter().copied().collect(),
            },
        }
    }
}
