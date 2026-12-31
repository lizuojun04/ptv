use crate::{
    doc::{Change, Doc, Insert},
    editor::{Editor, Update},
    external::{self, Action},
    graphics::Mode,
    layout::{self, Focus, Layout},
    page::{EditSpan, Page},
    tree::{self, Tree},
    visual::{Library, Preview},
    watch::Watch,
};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers as Mods};
use ratatui::layout::Rect;
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
mod blocks;
mod help;
mod input;
mod navigation;
mod outline;
pub mod windows;
mod workspace;
use outline::Outline;
mod ui;

pub enum Prompt {
    Host(windows::Command),
    Rename(PathBuf),
    Create(PathBuf),
    Paste(PathBuf, bool, PathBuf),
    Delete(PathBuf),
}
pub struct App {
    sidebar: Option<windows::Sidebar>,
    remote: Option<workspace::Remote>,
    histories: BTreeMap<usize, blocks::History>,
    block_register: Option<String>,
    pub docs: BTreeMap<usize, Doc>,
    next: usize,
    pub pages: BTreeMap<usize, Page>,
    layout: Layout,
    win: usize,
    last: usize,
    focus: Focus,
    tree: Tree,
    outline: Outline,
    left: Rect,
    file_area: Rect,
    right: Rect,
    pub library: Library,
    preview: Option<Preview>,
    editor: Option<Editor>,
    edit_span: Option<EditSpan>,
    picker: Option<PathBuf>,
    pub finder: Option<external::picker::Panel>,
    prompt: Option<(Prompt, String)>,
    help: Option<help::Help>,
    hints: Option<crate::page::Hints>,
    browsers: Vec<std::process::Child>,
    pub notice: String,
    prefix: String,
    prepare_at: Option<Instant>,
    pub grid_dirty: bool,
    selection_before: Option<pt_reader::Reader>,
    paint_files: bool,
    since: Instant,
    repeat: usize,
    watch: Watch,
    pub action: Option<Action>,
    pub exit: bool,
}
impl App {
    pub fn new(
        root: PathBuf,
        paths: Vec<PathBuf>,
        mode: Mode,
        plugins: pt_render::Plugins,
    ) -> io::Result<Self> {
        let mut docs = BTreeMap::new();
        let mut next = 1;
        let tree = Tree::new(root.clone(), paths.is_empty());
        if paths.is_empty() {
            docs.insert(0, Doc::empty(&root));
        }
        for path in paths {
            if docs.values().any(|d| d.path == path) {
                continue;
            }
            docs.insert(next, Doc::load(path)?);
            next += 1;
        }
        let id = *docs.keys().next().unwrap();
        Ok(Self {
            remote: None,
            sidebar: None,
            histories: BTreeMap::new(),
            block_register: None,
            docs,
            next,
            pages: BTreeMap::from([(1, Page::new(id))]),
            layout: Layout::Leaf(1),
            win: 1,
            last: 1,
            focus: if tree.visible {
                Focus::Tree
            } else {
                Focus::Page(1)
            },
            tree,
            outline: Outline::default(),
            left: Rect::default(),
            file_area: Rect::default(),
            right: Rect::default(),
            library: Library::configured(mode, plugins),
            preview: None,
            editor: None,
            edit_span: None,
            picker: None,
            finder: None,
            prompt: None,
            notice: String::new(),
            prefix: String::new(),
            prepare_at: None,
            grid_dirty: false,
            selection_before: None,
            paint_files: false,
            since: Instant::now(),
            repeat: 0,
            watch: Watch::new(),
            action: None,
            exit: false,
            help: None,
            hints: None,
            browsers: vec![],
        })
    }
    fn page(&self) -> &Page {
        &self.pages[&self.win]
    }
    fn page_mut(&mut self) -> &mut Page {
        self.pages.get_mut(&self.win).unwrap()
    }
    fn id(&self) -> usize {
        self.page().id
    }
    pub fn root(&self) -> &Path {
        &self.tree.root
    }
    pub fn doc(&self) -> &Doc {
        &self.docs[&self.id()]
    }
    pub fn editor_file(&self) -> &Path {
        if self.focus == Focus::Tree
            && let Some(file) = self.tree.selected_file()
        {
            return file;
        }
        &self.doc().path
    }
    pub fn resize_cells(&mut self) {
        self.hints = None;
        if self.library.resize_cells() {
            for p in self.pages.values_mut() {
                p.reset();
            }
            self.sync_edit_span();
        }
    }
    pub fn previewing(&self) -> bool {
        self.preview.is_some()
    }
    pub fn editing(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.change().is_some())
    }
    fn focus(&mut self, f: Focus) {
        if let Focus::Page(w) = f {
            if self.pages[&w].id != self.id() {
                self.outline.reset()
            }
            self.win = w;
        }
        self.focus = f;
        if f == Focus::Outline {
            self.outline.origin = None;
            self.track_heading()
        }
    }
    fn tab(&mut self, id: usize) {
        self.page_mut().open(id);
        self.focus = Focus::Page(self.win);
        self.outline.reset();
        if self.tree.visible && id != 0 {
            let path = self.doc().path.clone();
            if let Err(e) = self.tree.reveal(&path) {
                self.notice = e.to_string()
            }
        }
    }
    pub fn open(&mut self, path: &Path, line: usize) -> io::Result<()> {
        if self.fetch(path, workspace::Destination::Tab(line))? {
            return Ok(());
        }
        let path = fs::canonicalize(path)?;
        let id = if let Some((&id, _)) = self.docs.iter().find(|(_, d)| d.path == path) {
            id
        } else {
            let doc = Doc::load(path)?;
            let id = self.next;
            self.next += 1;
            self.docs.insert(id, doc);
            id
        };
        self.tab(id);
        if self.docs.remove(&0).is_some() {
            for p in self.pages.values_mut() {
                if p.id == 0 {
                    p.open(id)
                }
                p.forget(0);
            }
        }
        if line > 0 {
            let i = self.doc().blocks.at_line(line);
            self.page_mut().reader.jump(i)
        }
        Ok(())
    }
    fn close_doc(&mut self, id: usize) {
        if id == 0 {
            return;
        }
        self.docs.remove(&id);
        self.histories.remove(&id);
        self.outline.reset();
        let Some(&next) = self
            .docs
            .keys()
            .find(|&&key| key > id)
            .or_else(|| self.docs.keys().next_back())
        else {
            self.docs.insert(0, Doc::empty(&self.tree.root));
            self.pages = BTreeMap::from([(self.win, Page::new(0))]);
            self.layout = Layout::Leaf(self.win);
            self.outline.visible = false;
            self.focus = Focus::Page(self.win);
            self.editor = None;
            self.prepare_at = None;
            self.edit_span = None;
            return;
        };
        for page in self.pages.values_mut() {
            if page.id == id {
                page.open(next)
            }
            page.forget(id)
        }
    }
    fn split(&mut self, vertical: bool) {
        let size = self.page().rect;
        if (vertical && size.width < 21) || (!vertical && size.height < 7) {
            self.notice = "Not enough room for a split".into();
            return;
        }
        self.last += 1;
        self.layout.split(self.win, self.last, vertical);
        self.pages.insert(self.last, self.page().duplicate());
        self.focus(Focus::Page(self.last));
    }
    fn close_win(&mut self) {
        if self.pages.len() == 1 {
            self.exit = true;
            return;
        }
        let closing = self.win;
        let next = *self.pages.keys().find(|&&id| id != closing).unwrap();
        self.focus(Focus::Page(next));
        self.layout.remove(closing);
        self.pages.remove(&closing);
    }
    fn move_to(&mut self, dir: char) {
        if matches!(
            (self.focus, dir),
            (Focus::Tree, 'l') | (Focus::Outline, 'h')
        ) {
            self.focus = Focus::Page(self.win);
            return;
        }
        let r = match self.focus {
            Focus::Page(_) => self.page().rect,
            Focus::Tree => self.left,
            Focus::Outline => self.right,
        };
        let items = self
            .pages
            .iter()
            .map(|(i, p)| (Focus::Page(*i), p.rect))
            .chain([(Focus::Tree, self.left), (Focus::Outline, self.right)])
            .filter(|(_, r)| !r.is_empty());
        if let Some(f) = layout::adjacent(r, items, dir) {
            self.focus(f)
        }
    }
    fn reload(&mut self, id: usize) -> io::Result<bool> {
        if id == 0 {
            return Ok(false);
        }
        let old = &self.docs[&id];
        let stamp = crate::doc::stamp(&old.path);
        if old.stamp == stamp {
            return Ok(false);
        }
        let next = old.reread(stamp)?;
        if self.remote.is_none() {
            self.watch.sync(&old.path, stamp);
        }
        if self.tree.visible && old.path.starts_with(&self.tree.root) {
            self.tree.refresh_git();
        }
        let Some(next) = next else {
            self.docs.get_mut(&id).unwrap().stamp = stamp;
            return Ok(false);
        };
        for p in self.pages.values_mut() {
            p.moved(id, old, &next)
        }
        if self.id() == id {
            self.hints = None;
            self.outline.reset();
            if let Some(preview) = &self.preview {
                let next_preview = if preview.is_file_source() {
                    self.page().file_source(&next)
                } else {
                    self.page().media(&next, &self.library.renderer)
                };
                match next_preview {
                    Some(new) => self.preview.as_mut().unwrap().reconcile(new),
                    None => self.preview = None,
                }
            }
        }
        self.histories.remove(&id);
        self.docs.insert(id, next);
        if self.id() == id {
            self.sync_edit_span();
            self.track_heading()
        }
        Ok(true)
    }
    pub fn refresh(&mut self) {
        if let Some(r) = &mut self.remote {
            r.session.refresh();
        }
        for id in self.docs.keys().copied().collect::<Vec<_>>() {
            if let Err(e) = self.reload(id) {
                self.notice = e.to_string()
            }
        }
        if self.tree.visible
            && let Err(e) = self.tree.sync()
        {
            self.notice = e.to_string()
        }
    }
    fn changes(&mut self) -> bool {
        let mut redraw = false;
        let mut tree = false;
        for path in self.watch.poll() {
            if self.tree.visible && self.tree.dirs().any(|p| Some(p.as_path()) == path.parent()) {
                tree = true
            }
            if let Some(id) = self
                .docs
                .iter()
                .find_map(|(&id, d)| (d.path == path).then_some(id))
            {
                match self.reload(id) {
                    Ok(true) => {
                        let overlap =
                            self.editor
                                .as_ref()
                                .and_then(|e| e.change())
                                .is_some_and(|c| {
                                    c.path == path && c.rebase(&self.docs[&id].text).is_none()
                                });
                        self.notice = if overlap {
                            "External change in this block · :w /path to keep a copy · :q! discard"
                                .to_owned()
                        } else {
                            format!("󰑓  {} reloaded", tree::name(&path))
                        };
                        redraw = true
                    }
                    Ok(false) => (),
                    Err(e) => {
                        self.notice = format!("{} · {e} · keeping last view", tree::name(&path));
                        redraw = true;
                    }
                }
            }
            for p in self.pages.values_mut() {
                if p.invalidate_media(&path) {
                    redraw = true
                }
            }
            if let Some(v) = &mut self.preview {
                redraw |= v.refresh(&path)
            }
        }
        if tree {
            if let Err(e) = self.tree.sync() {
                self.notice = e.to_string()
            }
            redraw = true;
        }
        redraw
    }
    fn sync_edit_span(&mut self) {
        if let Some(change) = self.editor.as_ref().and_then(|e| e.change()) {
            let doc = self.doc();
            let range = change.rebase(&doc.text);
            let anchor = range.as_ref().map_or_else(
                || self.page().reader.current(),
                |r| doc.blocks.at_or_after(r.start),
            );
            let span = if let Some(side) = change.insert {
                let slot = anchor + usize::from(side == Insert::Below);
                let blocks = if doc.blocks[anchor].bytes.is_empty() {
                    anchor..anchor + 1
                } else {
                    slot..slot
                };
                EditSpan::plain(blocks, 1)
            } else if let Some(range) = range {
                EditSpan::new(doc, range)
            } else {
                EditSpan::plain(anchor..anchor + 1, change.source().split('\n').count())
            };
            self.page_mut().reader.focus(anchor);
            self.edit_span = Some(span);
        }
    }
    fn start_edit(&mut self, insert: Option<Insert>) -> io::Result<()> {
        self.prepare_at = None;
        self.open_editor(false, insert)?;
        self.sync_edit_span();
        Ok(())
    }
    fn open_editor(&mut self, preload: bool, insert: Option<Insert>) -> io::Result<()> {
        let doc = self.doc();
        self.editable(&doc.path)?;
        let idx = self.page().reader.current();
        let change = match insert {
            Some(side) => Change::draft(doc, idx, side),
            None => Change::new(doc, idx),
        };
        let area = self
            .page()
            .grid_area(0, change.source().split('\n').count());
        if area.width < 12 || area.height < 3 {
            return Err(io::Error::other("Window too small for block editing"));
        }
        if self.editor.is_none() {
            self.editor = Some(Editor::new(area.width, area.height)?)
        }
        let editor = self.editor.as_mut().unwrap();
        editor.resize(area.width, area.height)?;
        editor.load(change, preload)?;
        if insert.is_some() {
            editor.key(KeyEvent::new(Char('i'), Mods::NONE))?;
        }
        Ok(())
    }
    pub fn start_finder(&mut self, kind: external::picker::Find) -> io::Result<()> {
        let file = if kind == external::picker::Find::Anchors {
            &self.doc().path
        } else {
            self.editor_file()
        };
        self.finder = Some(external::picker::start(
            kind,
            self.root(),
            file,
            self.docs
                .values()
                .filter(|d| d.stamp.is_some())
                .map(|d| d.path.as_path()),
            &self.doc().anchors,
            self.page().rect,
        )?);
        Ok(())
    }

    fn poll_finder(&mut self) -> io::Result<bool> {
        let Some(panel) = self.finder.as_mut() else {
            return Ok(false);
        };
        let std::task::Poll::Ready(result) = panel.poll(&mut self.grid_dirty)? else {
            return Ok(false);
        };
        self.finder = None;
        match result {
            Some(external::Choice::File(p, line)) => self.open(&p, line)?,
            Some(external::Choice::Anchor(id)) => {
                let idx = self
                    .doc()
                    .anchors
                    .find(&id)
                    .ok_or_else(|| io::Error::other("Anchor no longer available"))?;
                self.go_anchor(idx);
            }
            None => (),
        }
        Ok(true)
    }
    pub fn paste(&mut self, s: String) -> io::Result<()> {
        if let Some(panel) = &mut self.finder {
            panel.paste(&s);
        } else if self.editing() {
            self.editor.as_mut().unwrap().paste(&s)?
        } else if let Some((_, s0)) = &mut self.prompt {
            s0.push_str(s.trim_end_matches(['\n', '\r']))
        } else if self.tree.finding() {
            self.tree.find_paste(&s);
            self.paint_files = true;
        } else if matches!(self.focus, Focus::Page(_)) && self.page().finding() {
            self.page_mut().find_paste(&s);
        } else {
            self.manager_paste(&s)
        }
        Ok(())
    }
    pub fn tick(&mut self) -> bool {
        let mut redraw = self.windows_tick()
            | self.host_tick()
            | self.library.poll()
            | (self.remote.is_none() && self.changes())
            | self.tree.poll()
            | self.poll_browser();
        if let Some(e) = self.tree.error.take() {
            self.notice = e;
            redraw = true;
        }
        for p in self.pages.values_mut() {
            redraw |= p.jumps.expire();
            if p.indexing() {
                redraw |= p.index_more(&self.docs[&p.id], &self.library.renderer);
            }
        }
        if self.preview.as_mut().is_some_and(|v| v.tick()) {
            redraw = true
        }
        if self.prepare_at.is_some_and(|at| Instant::now() >= at) {
            self.prepare_at = None;
            if self.page().reader.cursor().is_some() && !self.editing() {
                // Explicit opens report a missing editor or a small pane.
                let _ = self.open_editor(true, None);
            }
        }
        if !self.prefix.is_empty() && self.since.elapsed() > Duration::from_millis(1600) {
            self.prefix.clear();
            self.repeat = 0;
            redraw = true;
        }
        // Drain late exit notifications even after the save has closed the block.
        if let Some(editor) = self.editor.as_mut() {
            for event in editor.poll() {
                redraw |= !matches!(event, Update::Paint);
                match event {
                    Update::Paint => self.grid_dirty = true,
                    Update::Read => {
                        if !self.editing() {
                            self.page_mut().reader.read();
                        }
                    }
                    Update::Action(s) => {
                        self.page_mut().reader.read();
                        if s == "editor" {
                            self.action = Some(Action::Editor)
                        } else if let Some(c) = s.chars().next() {
                            self.move_to(c)
                        }
                    }
                    Update::Closed => {
                        self.editor = None;
                        self.edit_span = None;
                        self.notice = "Block editor closed".into()
                    }
                    Update::Notice(msg) => self.notice = msg,
                    Update::Yank(s) => self.copy(&s),
                    Update::Saved(edit, leave) => {
                        if let Err(e) = self.written(edit, blocks::Step::New) {
                            self.notice = e.to_string();
                            continue;
                        }
                        if leave {
                            self.edit_span = None;
                        }
                        self.notice = if leave { "".into() } else { "Written".into() }
                    }
                }
            }
        }
        match self.poll_finder() {
            Ok(changed) => redraw |= changed,
            Err(e) => {
                self.finder = None;
                self.notice = e.to_string();
                redraw = true;
            }
        }
        if redraw {
            self.paint_files = false;
            self.selection_before = None;
        }
        redraw
    }
    pub fn wait_input(&self) -> io::Result<bool> {
        use crossterm::event;
        if self.pages.values().any(Page::indexing) {
            return event::poll(Duration::ZERO);
        }
        let mut delay = Duration::from_millis(if self.preview.is_some() {
            12
        } else if self.library.busy() {
            24
        } else {
            80
        });
        if self.remote.is_some() {
            delay = delay.min(Duration::from_millis(22));
        }
        if let Some(at) = self.prepare_at {
            delay = delay.min(at.saturating_duration_since(Instant::now()));
        }
        if let Some(panel) = &self.finder {
            if !event::poll(Duration::ZERO)? {
                panel.wait(delay)?;
            }
            event::poll(Duration::ZERO)
        } else if let Some(e) = &self.editor {
            if event::poll(Duration::ZERO)? {
                return Ok(true);
            }
            e.wait(delay)?;
            event::poll(Duration::ZERO)
        } else {
            event::poll(delay)
        }
    }
    fn copy(&mut self, s: &str) {
        self.notice = match external::yank(s, self.library.renderer.mode() == Mode::Tmux) {
            Ok(()) => "Yanked".into(),
            Err(e) => e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests;
