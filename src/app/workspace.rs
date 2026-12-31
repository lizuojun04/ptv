use super::*;
use crate::workspace::{self as ws, Operation, Pending, Request, Session};
use crate::{palette::*, rich};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear, Paragraph},
};

pub(super) enum Destination {
    Tab(usize),
    Link(usize, String),
    Editor,
}
pub(super) struct Remote {
    pub session: Session,
    open: Option<(PathBuf, Destination, Pending)>,
    change: Option<(Operation, Pending)>,
    pub panel: bool,
    pub dismissed: bool,
}
impl App {
    pub fn attach(&mut self, session: Session) {
        self.remote = Some(Remote {
            session,
            open: None,
            change: None,
            panel: false,
            dismissed: false,
        });
    }
    pub(super) fn fetch(&mut self, path: &Path, destination: Destination) -> io::Result<bool> {
        if let Some(remote) = &mut self.remote {
            if !path.starts_with(&remote.session.m.root) {
                return Err(io::Error::other("Path outside workspace"));
            }
            remote.open = None;
            if let Some(rx) = remote.session.open(path)? {
                self.notice = format!("Loading {}", tree::name(path));
                remote.open = Some((path.into(), destination, rx));
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn track(&mut self, files: Vec<PathBuf>, dirs: Vec<PathBuf>) {
        if let Some(r) = &mut self.remote {
            r.session.prune(&self.docs);
            r.session.subscribe(&files, &dirs)
        } else {
            self.watch.track(files, dirs);
        }
    }
    pub(super) fn editable(&self, path: &Path) -> io::Result<()> {
        if self
            .remote
            .as_ref()
            .and_then(|r| r.change.as_ref())
            .is_some_and(|(op, _)| op.affects(path))
        {
            return Err(io::Error::other("File operation pending"));
        }
        Ok(())
    }
    pub(super) fn queue_change(&mut self, op: Operation) -> io::Result<()> {
        let r = self.remote.as_mut().unwrap();
        if !r.session.online || r.change.is_some() {
            return Err(io::Error::other("Host busy or offline"));
        }
        let m = &r.session.m;
        let check = |p: &Path| -> io::Result<PathBuf> {
            if !p.starts_with(&m.root)
                || p.components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(io::Error::other("Use a path inside the workspace"));
            }
            if r.session
                .files
                .iter()
                .any(|(path, f)| path.starts_with(p) && (f.busy() || f.dirty()))
            {
                return Err(io::Error::other("Resolve pending writes first"));
            }
            Ok(m.remote(p))
        };
        let remote = match &op {
            Operation::Move(src, dest, cut) => Operation::Move(check(src)?, check(dest)?, *cut),
            Operation::Create(p, dir) => Operation::Create(check(p)?, *dir),
            Operation::Delete(p) => Operation::Delete(check(p)?),
        };
        let versions = r
            .session
            .files
            .iter()
            .filter(|(p, _)| op.affects(p))
            .filter_map(|(p, f)| f.version.map(|s| (m.remote(p), s)))
            .collect();
        r.change = Some((op, m.link.submit(Request::Change(remote, versions))));
        self.notice = "Updating workspace…".into();
        Ok(())
    }
    fn completed_change(&mut self, op: Operation) -> io::Result<()> {
        let session = &mut self.remote.as_mut().unwrap().session;
        self.notice.clear();
        match op {
            Operation::Create(p, _) => self.tree.reveal(&p),
            Operation::Delete(p) => {
                session.files.retain(|f, _| !f.starts_with(&p));
                let ids = self
                    .docs
                    .iter()
                    .filter_map(|(&id, d)| d.path.starts_with(&p).then_some(id))
                    .collect::<Vec<_>>();
                for id in ids {
                    self.close_doc(id)
                }
                self.tree.refresh(None)
            }
            Operation::Move(src, dest, cut) => {
                if cut {
                    session.m.ensure_dir(dest.parent().unwrap())?;
                    if src.exists() {
                        fs::rename(&src, &dest)?;
                    }
                    let moved: Vec<_> = session
                        .files
                        .keys()
                        .filter(|p| p.starts_with(&src))
                        .cloned()
                        .collect();
                    for p in moved {
                        let tail = p.strip_prefix(&src).unwrap();
                        let to = if tail.as_os_str().is_empty() {
                            dest.clone()
                        } else {
                            dest.join(tail)
                        };
                        let mut record = session.files.remove(&p).unwrap();
                        record.relocate(&session.m, &to)?;
                        session.files.insert(to, record);
                    }
                    self.moved_files(&src, &dest)?;
                    self.tree.clipboard = None
                }
                self.tree.refresh(Some(&dest))
            }
        }
    }
    fn remote_result(&mut self) -> io::Result<bool> {
        let Some(r) = &mut self.remote else {
            return Ok(false);
        };
        let editing = self.editor.as_ref().and_then(Editor::change);
        let mut redraw = r.session.tick(editing, &mut self.notice);
        let mut changed = std::mem::take(&mut r.session.changed);
        let opened = r
            .open
            .as_ref()
            .filter(|_| editing.is_none() && self.prompt.is_none())
            .and_then(|(_, _, pending)| ws::poll(pending))
            .map(|ans| (r.open.take().unwrap(), ans));
        let mutation = r
            .change
            .as_ref()
            .and_then(|(_, pending)| ws::poll(pending))
            .map(|ans| (r.change.take().unwrap().0, ans));
        if self.tree.visible
            && changed.iter().any(|path| {
                self.tree
                    .dirs()
                    .any(|dir| path == dir || path.parent() == Some(dir.as_path()))
            })
        {
            self.tree.sync()?;
        }
        changed.sort_unstable();
        changed.dedup();
        for path in changed {
            if let Some(id) = self
                .docs
                .iter()
                .find_map(|(&i, d)| (d.path == path).then_some(i))
            {
                redraw |= self.reload(id)?;
            }
            self.library.invalidate_asset(&path);
            for page in self.pages.values_mut() {
                redraw |= page.invalidate_media(&path)
            }
            if let Some(v) = &mut self.preview {
                redraw |= v.refresh(&path)
            }
        }
        if let Some((op, result)) = mutation {
            result?;
            self.completed_change(op)?;
            redraw = true;
        }
        if let Some(((p, dest, _), result)) = opened {
            self.remote
                .as_mut()
                .unwrap()
                .session
                .checkout(&p, result?)?;
            self.notice.clear();
            match dest {
                Destination::Tab(line) => self.open(&p, line)?,
                Destination::Link(id, url) if self.id() == id => self.follow(&url)?,
                Destination::Editor => {
                    self.open(&p, 0)?;
                    self.action = Some(Action::Editor)
                }
                _ => (),
            }
            redraw = true;
        }
        let file = &self.docs[&self.pages[&self.win].id].path;
        let r = self.remote.as_mut().unwrap();
        let conflict = r.session.files.get(file).filter(|f| f.conflict);
        if conflict.is_none() {
            r.panel = false;
            r.dismissed = false;
        } else if conflict.is_some_and(|f| f.resolving()) {
            r.panel = false;
        } else if !r.panel
            && !r.dismissed
            && self.editor.as_ref().is_none_or(|e| e.change().is_none())
            && self.preview.is_none()
            && self.prompt.is_none()
        {
            r.panel = true;
            redraw = true;
        }
        Ok(redraw)
    }
    pub(super) fn host_tick(&mut self) -> bool {
        match self.remote_result() {
            Ok(redraw) => redraw,
            Err(e) => {
                self.notice = e.to_string();
                true
            }
        }
    }
    pub fn full_editor(
        &mut self,
        path: &Path,
        warm: &mut Option<external::Warm>,
    ) -> io::Result<()> {
        self.editable(path)?;
        if let Some(r) = &mut self.remote {
            if let Some(f) = r.session.files.get_mut(path) {
                f.external(&r.session.m, path, warm)
            } else {
                Err(io::Error::other("Use Space E for remote binary files"))
            }
        } else {
            external::edit_local(warm, path)
        }
    }
    pub fn host_edit(&mut self) -> io::Result<()> {
        let path = self.editor_file().to_owned();
        self.editable(&path)?;
        if let Some(r) = &mut self.remote {
            if r.session.files.get(&path).is_some_and(|f| f.dirty()) {
                return Err(io::Error::other(
                    "Resolve pending writes before opening remote editor",
                ));
            }
            r.session.m.editor(&path)?;
            r.session.refresh();
        }
        Ok(())
    }
    pub(super) fn conflict_key(&mut self, key: crossterm::event::KeyCode) -> io::Result<()> {
        let p = self.doc().path.clone();
        let id = self.id();
        let r = self.remote.as_mut().unwrap();
        let Some(f) = r.session.files.get_mut(&p) else {
            return Ok(());
        };
        match key {
            Char('l') => f.decide(&p, Some(f.local.to_string()))?,
            Char('r') | Char('s') => {
                if key == Char('s') {
                    self.notice = format!("Saved copy · {}", f.copy()?);
                }
                f.decide(&p, None)?;
                if f.deleted {
                    r.session.files.remove(&p);
                    r.panel = false;
                    self.close_doc(id);
                    return Ok(());
                }
            }
            Char('m') if !f.deleted => self.action = Some(Action::Merge),
            Char('q' | 'c') | Esc => (),
            _ => return Ok(()),
        }
        r.panel = false;
        r.dismissed = true;
        self.reload(id)?;
        Ok(())
    }
    pub fn merge_file(&mut self) -> io::Result<()> {
        let p = self.doc().path.clone();
        if let Some(r) = &mut self.remote {
            let f = r.session.files.get_mut(&p).unwrap();
            f.manual(&p)?;
        }
        Ok(())
    }
    pub(super) fn draw_conflict(&self, frame: &mut Frame) {
        let Some(r) = self.remote.as_ref().filter(|r| r.panel) else {
            return;
        };
        let Some(file) = r.session.files.get(&self.doc().path) else {
            return;
        };
        let a = frame.area();
        let w = a.width.min(108);
        let h = a.height.min(21);
        let rect = Rect::new((a.width - w) / 2, (a.height - h) / 2, w, h);
        let border = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(SAPPHIRE)
            .title(
                format!(
                    " ⚠ Conflict · {} · {} ",
                    r.session.name,
                    tree::name(&self.doc().path)
                )
                .fg(PEACH),
            );
        let inner = border.inner(rect);
        frame.render_widget(Clear, rect);
        frame.render_widget(border, rect);
        let skip = file
            .local
            .lines()
            .zip(file.base.lines())
            .take_while(|(a, b)| a == b)
            .count()
            .saturating_sub(1);
        let mut lines = vec![];
        let rows = inner.height.saturating_sub(5) as usize / 2;
        for (label, text, color) in [
            ("Local draft", &*file.local, MINT),
            (
                "Remote",
                if file.deleted {
                    "[File removed]"
                } else {
                    &*file.base
                },
                PEACH,
            ),
        ] {
            lines.push(Line::from(label.fg(color).bold()));
            let start = if text == "[File removed]" { 0 } else { skip };
            lines.extend(
                text.lines()
                    .skip(start)
                    .take(rows)
                    .map(|s| Line::from(rich::clean(s).fg(TEXT))),
            );
        }
        lines.push(Line::from(
            "l  Keep local     r  Accept remote     s  Save local copy & accept remote"
                .fg(SAPPHIRE),
        ));
        lines.push(Line::from(
            if file.deleted {
                "Esc  Continue editing"
            } else {
                "m  Compare and merge in editor     Esc  Continue editing"
            }
            .fg(SAPPHIRE),
        ));
        frame.render_widget(Paragraph::new(lines), inner)
    }
}
impl App {
    pub fn finish_sync(&mut self) -> io::Result<()> {
        if self.remote.is_none() {
            return Ok(());
        }
        let started = Instant::now();
        loop {
            self.remote_result()?;
            let r = self.remote.as_ref().unwrap();
            let pending = r.session.files.values().any(|f| f.dirty());
            if !pending && r.change.is_none() {
                return Ok(());
            }
            if !r.session.online
                || started.elapsed() > Duration::from_secs(4)
                || r.session
                    .files
                    .values()
                    .any(|f| f.conflict || f.error.is_some())
            {
                return Err(io::Error::other(
                    "Remote changes unconfirmed · reopen the file to recover pending drafts",
                ));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}
