use super::{
    Mount,
    draft::{Draft, Journal, store},
    link::{Pending, poll},
    merge,
    wire::*,
};
use crate::doc::Stamp;
use std::{fs, io, path::Path, sync::Arc};

pub enum Writer<'a> {
    Read,
    Block(&'a crate::doc::Change),
    External,
}
pub struct Record {
    incoming: Option<(Option<Stamp>, Arc<str>)>,
    overlap: bool,
    pub version: Option<Stamp>,
    pub base: Arc<str>,
    pub local: Arc<str>,
    journal: Journal,
    pending: Option<Pending>,
    sent: Option<Arc<str>>,
    pub refresh: bool,
    pub conflict: bool,
    pub error: Option<String>,
    pub deleted: bool,
}
fn text(patch: Patch, base: &str) -> io::Result<Arc<str>> {
    Ok(String::from_utf8(patch.apply(base.as_bytes())?)
        .map_err(io::Error::other)?
        .into())
}
impl Record {
    pub fn checkout(m: &Mount, p: &Path, reply: Reply) -> io::Result<Self> {
        let Reply::File(version, patch) = reply else {
            return Err(io::Error::other("Expected a file"));
        };
        let remote = text(patch, "")?;
        let mut journal = Journal::new(&m.id, &m.remote(p))?;
        let draft = journal.recover()?;
        if version.is_none() && draft.is_none() {
            return Err(io::ErrorKind::NotFound.into());
        }
        m.ensure_dir(p.parent().unwrap())?;
        let mut doc = Self {
            base: remote.clone(),
            local: remote.clone(),
            version,
            conflict: false,
            deleted: version.is_none(),
            journal,
            pending: None,
            incoming: None,
            overlap: false,
            sent: None,
            refresh: false,
            error: None,
        };
        if let Some(d) = draft {
            doc.base = d.base;
            doc.local = d.local;
            doc.sent = d.sent;
            doc.conflict = d.conflict;
            doc.deleted = d.deleted;
            doc.reconcile(p, version, remote)?;
        }
        store(p, doc.local.as_bytes())?;
        Ok(doc)
    }
    pub fn dirty(&self) -> bool {
        self.local != self.base || self.sent.is_some() || self.conflict || self.deleted
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    fn persist(&mut self) -> io::Result<()> {
        if !self.dirty() {
            return self.journal.clean();
        }
        self.journal.write(Draft {
            base: self.base.clone(),
            local: self.local.clone(),
            sent: self.sent.clone(),
            conflict: self.conflict,
            deleted: self.deleted,
        })
    }
    pub fn capture(&mut self, p: &Path) -> io::Result<()> {
        let local = fs::read_to_string(p)?;
        if local != *self.local {
            self.local = local.into();
            if self.error.take().is_some() {
                self.refresh = true;
            }
            self.conflict = self.conflict && (self.deleted || self.local != self.base);
            self.persist()?;
        }
        Ok(())
    }
    fn reconcile(&mut self, p: &Path, version: Option<Stamp>, remote: Arc<str>) -> io::Result<()> {
        if let Some(sent) = self.sent.take()
            && version.is_some()
            && sent == remote
        {
            self.base = sent
        }
        let mine = self.local.clone();
        if version.is_none() {
            self.conflict |= !self.deleted;
        } else if self.deleted && remote != mine && remote != self.base {
            self.conflict = true;
        } else if remote == mine {
            self.conflict = false;
        } else if !self.conflict {
            if mine == self.base {
                self.local = remote.clone()
            } else if let Some(combined) = merge::combine(p, &self.base, &mine, &remote) {
                self.local = combined.into();
            } else {
                self.conflict = true
            }
        } else if self.deleted && remote == self.base {
            self.conflict = false;
        }
        self.deleted = version.is_none();
        if !self.deleted {
            self.base = remote;
        }
        self.version = version;
        self.persist()?;
        if self.local != mine {
            store(p, self.local.as_bytes())?
        }
        Ok(())
    }
    pub fn resolving(&self) -> bool {
        self.busy() || self.refresh || self.waiting()
    }
    pub fn decide(&mut self, p: &Path, value: Option<String>) -> io::Result<()> {
        if self.resolving() {
            return Err(io::Error::other("Waiting for latest version"));
        }
        let recreate = value.is_some();
        self.local = value.map_or_else(|| self.base.clone(), Into::into);
        if self.deleted && !recreate {
            return self.journal.clean();
        }
        if self.deleted {
            self.base = Arc::from("");
        }
        self.conflict = false;
        self.error = None;
        self.persist()?;
        store(p, self.local.as_bytes())
    }
    pub fn copy(&self) -> io::Result<String> {
        Ok(self.journal.keep(&self.local)?.display().to_string())
    }
    pub fn revision(&mut self, delta: Revision) -> io::Result<()> {
        if self.busy() || self.version != Some(delta.previous) || self.waiting() {
            self.refresh = true;
        } else {
            self.incoming = Some((delta.version, text(delta.patch, &self.base)?));
        }
        Ok(())
    }
    pub fn waiting(&self) -> bool {
        self.incoming.is_some()
    }
    pub fn step(&mut self, m: &Mount, p: &Path, online: bool, editor: Writer) -> io::Result<bool> {
        let mut changed = false;
        if let Some(reply) = self.pending.as_ref().and_then(poll) {
            self.pending = None;
            changed = true;
            match reply? {
                Reply::File(version, patch) => {
                    let contents = text(patch, &self.base)?;
                    self.incoming = Some((version, contents));
                }
                Reply::Same => {
                    self.sent = None;
                    self.persist()?;
                }
                Reply::Saved(version) => {
                    self.base = self.sent.take().unwrap();
                    self.version = Some(version);
                    self.deleted = false;
                    self.persist()?;
                }
                _ => return Err(io::Error::other("Unexpected workspace reply")),
            }
        }
        if let Some((v, remote)) = &self.incoming {
            let hold = match editor {
                Writer::Read => false,
                Writer::Block(change) => {
                    if self.local == self.base && !self.overlap {
                        self.overlap = v.is_none() || change.rebase(remote).is_none();
                    }
                    self.local == self.base && self.overlap
                }
                Writer::External => true,
            };
            if hold {
                return Ok(changed);
            }
            self.overlap = false;
            let (v, data) = self.incoming.take().unwrap();
            self.reconcile(p, v, data)?;
            changed = true;
        }
        if online && !self.busy() && self.error.is_none() {
            if self.refresh {
                self.refresh = false;
                self.pending = Some(m.link.submit(Request::Get(m.remote(p), self.version)));
            } else if !self.conflict
                && (self.local != self.base || self.deleted)
                && self.sent.is_none()
            {
                let patch = Patch::between(
                    if self.version.is_none() {
                        &[]
                    } else {
                        self.base.as_bytes()
                    },
                    self.local.as_bytes(),
                );
                // The current local value is already journaled. A subsequent edit
                // records this in-flight value alongside the new draft.
                self.sent = Some(self.local.clone());
                self.pending = Some(
                    m.link
                        .submit(Request::Save(m.remote(p), self.version, patch)),
                );
                changed = true;
            }
        }
        Ok(changed)
    }
}
impl Record {
    pub fn external(
        &mut self,
        m: &Mount,
        path: &Path,
        warm: &mut Option<crate::external::Warm>,
    ) -> io::Result<()> {
        let mut watch = crate::watch::Watch::new();
        watch.track(vec![path.to_owned()], vec![]);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                let mut last = None;
                while matches!(
                    rx.recv_timeout(std::time::Duration::from_millis(45)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    if watch.poll().iter().any(|p| p == path)
                        && let Err(e) = self.capture(path)
                    {
                        last = Some(e);
                        continue;
                    }
                    if let Err(e) = self.step(m, path, true, Writer::External) {
                        self.error = Some(e.to_string());
                        last = Some(e)
                    }
                }
                self.capture(path)?;
                last.map_or(Ok(()), Err)
            });
            let outcome = crate::external::edit_local(warm, path);
            drop(tx);
            worker
                .join()
                .map_err(|_| io::Error::other("Editor sync stopped"))??;
            outcome
        })
    }
    pub fn manual(&mut self, path: &Path) -> io::Result<()> {
        let temp = tempfile::Builder::new()
            .suffix(&format!(
                ".{}",
                path.extension().unwrap_or_default().to_string_lossy()
            ))
            .tempfile()?;
        let initial = merge::marked(&self.local, &self.base);
        fs::write(temp.path(), &initial)?;
        crate::external::edit_local(&mut None, temp.path())?;
        let result = fs::read_to_string(temp.path())?;
        if result == initial {
            return Ok(());
        }
        if result
            .lines()
            .any(|l| matches!(l, "<<<<<<< Local draft" | ">>>>>>> Remote file" | "======="))
        {
            let keep = self.journal.keep(&result)?;
            return Err(io::Error::other(format!(
                "Unresolved merge saved at {}",
                keep.display()
            )));
        }
        self.decide(path, Some(result))
    }
    pub fn relocate(&mut self, m: &Mount, path: &Path) -> io::Result<()> {
        self.journal = Journal::new(&m.id, &m.remote(path))?;
        self.refresh = true;
        Ok(())
    }
}
