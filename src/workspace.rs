pub mod draft;
pub mod link;
pub mod media;
mod merge;
mod mount;
pub mod picker;
pub mod server;
mod sync;
pub mod wire;
use crate::{doc::Stamp, rich};
use link::{Client, Event};
pub use link::{Pending, poll};
pub use mount::{Mount, display, mount};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};
use sync::Record;
pub use wire::{Operation, Reply, Request};

pub struct Session {
    pub m: Arc<Mount>,
    pub name: String,
    client: Client,
    pub online: bool,
    pub files: HashMap<PathBuf, Record>,
    tracked: HashSet<PathBuf>,
    dirs: HashSet<PathBuf>,
    listen: Option<Pending>,
    resubscribe: bool,
    pub changed: Vec<PathBuf>,
}
pub fn target(spec: &str) -> Option<(&str, &str)> {
    let (host, path) = spec.split_once(':')?;
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.@-".contains(&c))
        || path.starts_with("//")
    {
        return None;
    }
    Some((host, path))
}
fn picture(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|e| rich::picture(&format!("media.{e}")) && !e.eq_ignore_ascii_case("svg"))
}
impl Session {
    pub fn start(
        node: &crate::host::Node,
        args: Vec<String>,
    ) -> io::Result<(Self, PathBuf, Vec<PathBuf>)> {
        let client = Client::connect(&node.id)?;
        let Reply::Started(home, paths) = client.link.call(Request::Start(args))? else {
            return Err(io::Error::other("Bad host greeting"));
        };
        let m = Mount::new(
            node.id.clone(),
            node.direct
                .clone()
                .ok_or_else(|| io::Error::other("Offline"))?,
            home,
            client.link.clone(),
        )?;
        *m.name.lock().unwrap() = node.name.clone();
        let mut root = None;
        let mut jobs = vec![];
        let mut files = vec![];
        for (path, dir) in paths {
            let p = m.local(&path);
            if dir {
                root = Some(p)
            } else if !files.contains(&p) {
                if !picture(&p) {
                    jobs.push((p.clone(), m.link.submit(Request::Get(path, None))))
                } else {
                    m.ensure_dir(p.parent().unwrap())?;
                    fs::File::create(&p)?;
                }
                files.push(p);
            }
        }
        let root = root.unwrap_or_else(|| files.first().unwrap().parent().unwrap().to_owned());
        m.ensure_dir(&root)?;
        let mut session = Self {
            name: node.name.clone(),
            client,
            m,
            files: HashMap::new(),
            online: true,
            tracked: HashSet::new(),
            dirs: HashSet::new(),
            listen: None,
            resubscribe: true,
            changed: vec![],
        };
        for (p, rx) in jobs {
            session.checkout(&p, rx.recv().map_err(io::Error::other)??)?;
        }
        Ok((session, root, files))
    }
    pub fn open(&mut self, p: &Path) -> io::Result<Option<Pending>> {
        if self.files.contains_key(p) {
            return Ok(None);
        }
        if picture(p) {
            self.m.ensure_dir(p.parent().unwrap())?;
            if !p.exists() {
                fs::File::create_new(p)?;
            }
            return Ok(None);
        }
        Ok(Some(
            self.m.link.submit(Request::Get(self.m.remote(p), None)),
        ))
    }
    pub fn checkout(&mut self, p: &Path, reply: Reply) -> io::Result<()> {
        self.files
            .insert(p.to_owned(), Record::checkout(&self.m, p, reply)?);
        Ok(())
    }
    pub fn capture(&mut self, p: &Path) -> io::Result<()> {
        if let Some(file) = self.files.get_mut(p) {
            file.capture(p)?;
        }
        Ok(())
    }
    pub fn status(&self, p: &Path, editing: bool) -> String {
        let file = self.files.get(p);
        let state = if !self.online {
            " Offline"
        } else if file.is_some_and(|f| f.conflict) {
            "⚠ Conflict · Space c"
        } else if file.is_some_and(|f| f.error.is_some()) {
            "! Sync error · Ctrl+r"
        } else if file.is_some_and(|f| f.waiting()) {
            "⚠ Remote edit pending"
        } else if file.is_some_and(|f| f.dirty()) {
            "⠹ Saving"
        } else if editing {
            "● Editing"
        } else if file.is_some_and(|f| f.busy() || f.refresh) {
            "↻ Refresh"
        } else {
            "✓ Synced"
        };
        format!("{}  {state}", self.name)
    }
    pub fn subscribe(&mut self, paths: &[PathBuf], dirs: &[PathBuf]) {
        let files: HashSet<_> = paths
            .iter()
            .filter(|p| p.starts_with(&self.m.root))
            .cloned()
            .collect();
        let dirs: HashSet<_> = dirs.iter().cloned().collect();
        if files != self.tracked || dirs != self.dirs {
            self.tracked = files;
            self.dirs = dirs;
            self.resubscribe = true
        }
    }
    fn listen(&mut self) {
        let assets = self.m.assets.lock().unwrap();
        let files: Vec<(PathBuf, Option<Stamp>)> = self
            .tracked
            .iter()
            .map(|p| {
                // A pending Get already revalidates this document on reconnect.
                let v = match self.files.get(p) {
                    Some(doc) if doc.refresh => None,
                    Some(doc) => doc.version,
                    None => assets.get(p).copied(),
                };
                (self.m.remote(p), v)
            })
            .collect();
        let dirs = self.dirs.iter().map(|d| self.m.remote(d)).collect();
        self.listen = Some(self.m.link.submit(Request::Listen(files, dirs)));
        self.resubscribe = false;
    }
    fn updates(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let local = self.m.local(&path);
            if let Some(file) = self.files.get_mut(&local) {
                file.refresh = true;
            } else if self.tracked.contains(&local) {
                self.m.invalidate(&local);
            }
            self.changed.push(local)
        }
    }
    pub fn prune(&mut self, docs: &std::collections::BTreeMap<usize, crate::doc::Doc>) {
        self.files
            .retain(|path, f| f.dirty() || f.busy() || docs.values().any(|d| d.path == *path));
    }
    pub fn refresh(&mut self) {
        for f in self.files.values_mut() {
            f.refresh = true;
            f.error = None
        }
        self.resubscribe = true;
    }
    pub fn tick(&mut self, editor: Option<&crate::doc::Change>, notice: &mut String) -> bool {
        let mut redraw = false;
        while let Ok(event) = self.client.events.try_recv() {
            match event {
                Event::Online => {
                    self.online = true;
                    self.refresh();
                    self.changed.extend(self.dirs.iter().cloned());
                    self.changed.extend(
                        self.tracked
                            .iter()
                            .filter(|p| !self.files.contains_key(*p))
                            .cloned(),
                    );
                    *notice = "Reconnected · checking drafts".into()
                }
                Event::Offline => {
                    self.online = false;
                    *notice = "Local drafts retained".into()
                }
                Event::Changed(paths) => self.updates(paths),
                Event::Revision(delta) => {
                    let local = self.m.local(&delta.path);
                    if let Some(doc) = self.files.get_mut(&local) {
                        if doc.revision(*delta).is_err() {
                            doc.refresh = true;
                        }
                        self.changed.push(local)
                    }
                }
            }
            redraw = true
        }
        if let Some(reply) = self.listen.as_ref().and_then(poll) {
            self.listen = None;
            if let Ok(Reply::Changed(paths)) = reply {
                self.updates(paths)
            }
        }
        if self.online && self.resubscribe && self.listen.is_none() {
            self.listen()
        }
        for (p, doc) in &mut self.files {
            let was = doc.local.clone();
            match doc.step(
                &self.m,
                p,
                self.online,
                editor
                    .filter(|c| c.path == *p)
                    .map_or(sync::Writer::Read, sync::Writer::Block),
            ) {
                Ok(change) => {
                    redraw |= change;
                    if was != doc.local {
                        self.changed.push(p.clone());
                    }
                }
                Err(e) => {
                    doc.error = Some(e.to_string());
                    *notice = e.to_string();
                    redraw = true
                }
            }
        }
        redraw
    }
}
