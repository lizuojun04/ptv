use crate::doc::{Stamp, stamp};
use inotify::{Inotify, WatchDescriptor, WatchMask};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

// Watch parent directories so a rename over an existing file never drops the
// subscription. Metadata sampling also catches changes through symlinks or NFS.
pub struct Watch {
    inotify: Option<Inotify>,
    dirs: HashMap<PathBuf, WatchDescriptor>,
    files: HashMap<PathBuf, Option<Stamp>>,
    last: Instant,
    pending: HashMap<PathBuf, Instant>,
}
impl Watch {
    pub fn new() -> Self {
        Self {
            inotify: Inotify::init().ok(),
            dirs: HashMap::new(),
            files: HashMap::new(),
            pending: HashMap::new(),
            last: Instant::now(),
        }
    }
    pub fn track(&mut self, files: Vec<PathBuf>, tree: Vec<PathBuf>) {
        let tracked: HashSet<_> = files.into_iter().collect();
        self.files.retain(|p, _| tracked.contains(p));
        let mut dirs: HashSet<_> = tree.into_iter().collect();
        for path in tracked {
            if let Some(dir) = path.parent() {
                dirs.insert(dir.to_path_buf());
            }
            self.files
                .entry(path.clone())
                .or_insert_with(|| stamp(&path));
        }
        let Some(n) = &self.inotify else { return };
        self.dirs.retain(|path, w| {
            if dirs.contains(path) {
                return true;
            }
            let _ = n.watches().remove(w.clone());
            false
        });
        for path in dirs {
            if !self.dirs.contains_key(&path)
                && let Ok(w) = n.watches().add(
                    &path,
                    WatchMask::CLOSE_WRITE
                        | WatchMask::MOVED_TO
                        | WatchMask::MOVED_FROM
                        | WatchMask::DELETE
                        | WatchMask::CREATE
                        | WatchMask::MODIFY
                        | WatchMask::MOVE_SELF
                        | WatchMask::DELETE_SELF,
                )
            {
                self.dirs.insert(path, w);
            }
        }
    }
    pub fn sync(&mut self, path: &Path, value: Option<Stamp>) {
        self.files.insert(path.to_owned(), value);
    }
    pub fn poll(&mut self) -> Vec<PathBuf> {
        let now = Instant::now();
        if let Some(n) = &mut self.inotify {
            let mut buf = [0; 16384];
            if let Ok(events) = n.read_events(&mut buf) {
                for event in events {
                    let Some(name) = event.name else {
                        self.dirs.retain(|_, w| *w != event.wd);
                        continue;
                    };
                    for (path, wd) in &self.dirs {
                        if *wd == event.wd {
                            self.pending.entry(path.join(name)).or_insert(now);
                        }
                    }
                }
            }
        }
        if now.duration_since(self.last) >= Duration::from_millis(450) {
            self.last = now;
            for (path, prev) in &self.files {
                if stamp(path) != *prev {
                    self.pending.entry(path.clone()).or_insert(now);
                }
            }
        }
        let mut changed = vec![];
        self.pending.retain(|p, start| {
            if start.elapsed() < Duration::from_millis(45) {
                return true;
            }
            if let Some(old) = self.files.get_mut(p) {
                let value = stamp(p);
                if value == *old {
                    return false;
                }
                *old = value;
            }
            changed.push(p.clone());
            false
        });
        changed
    }
}
