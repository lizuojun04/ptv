use super::*;
use mesh::{Card, Peer};

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Database {
    pub id: String,
    pub name: String,
    pub epoch: u64,
    pub aliases: BTreeMap<String, String>,
    pub known: BTreeMap<String, String>,
    pub last: Option<(String, u64)>,
    #[serde(rename = "next")]
    next_revision: u64,
    windows: BTreeMap<u64, Window>,
}
impl Database {
    fn load() -> io::Result<Self> {
        let mut db: Self = match fs::read(dir().join("host.json")) {
            Ok(data) => serde_json::from_slice(&data)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self {
                id: fs::read_to_string("/proc/sys/kernel/random/uuid")?
                    .trim()
                    .into(),
                name: String::new(),
                epoch: 0,
                aliases: BTreeMap::new(),
                known: BTreeMap::new(),
                last: None,
                next_revision: 0,
                windows: BTreeMap::new(),
            },
            Err(e) => return Err(e),
        };
        db.epoch += 1;
        if let Some(latest) = db.windows.values().map(|w| w.revision).max() {
            db.next_revision = db.next_revision.max(latest + 1);
        }
        db.store()?;
        Ok(db)
    }
    fn store(&self) -> io::Result<()> {
        workspace::draft::store(&dir().join("host.json"), &serde_json::to_vec_pretty(self)?)
    }
    fn summaries(&self) -> Vec<Summary> {
        let base = home();
        self.windows
            .values()
            .map(|w| Summary {
                number: w.number,
                name: w.name.clone(),
                folder: short(&w.view.root, &base),
                count: w.view.tabs.len(),
            })
            .collect()
    }
    fn get(&self, n: u64) -> io::Result<&Window> {
        self.windows
            .get(&n)
            .ok_or_else(|| io::Error::from_raw_os_error(2))
    }
    // A delayed save for a removed window must not overwrite its replacement.
    fn revision(&mut self) -> u64 {
        let revision = self.next_revision;
        self.next_revision += 1;
        revision
    }
    fn create(&mut self, view: View) -> u64 {
        let mut number = 0;
        for &occupied in self.windows.keys() {
            if occupied != number {
                break;
            }
            number += 1;
        }
        let revision = self.revision();
        self.windows.insert(
            number,
            Window {
                number,
                name: String::new(),
                revision,
                view,
            },
        );
        number
    }
    fn change(&mut self, op: Op) -> io::Result<Option<Window>> {
        let number = match op {
            Op::Read(n) => n,
            Op::New(path) => {
                let root = workspace::server::path(path);
                if !root.is_dir() {
                    return Err(io::Error::other("Select an existing directory"));
                }
                return self.change(Op::Open(vec![root.to_string_lossy().into_owned()], true));
            }
            Op::Open(paths, force) => {
                let workspace::Reply::Started(_, paths) =
                    workspace::server::query(workspace::Request::Start(paths))?
                else {
                    unreachable!()
                };
                let mut root = None;
                let mut tabs = vec![];
                for (path, dir) in paths {
                    if dir {
                        root = Some(path)
                    } else if !tabs.contains(&path) {
                        if path.exists() && !path.is_file() {
                            return Err(io::Error::other("Select a regular file"));
                        }
                        tabs.push(path);
                    }
                }
                let root = root
                    .or_else(|| tabs.first().map(|t| t.parent().unwrap().to_owned()))
                    .unwrap_or_else(home);
                if !force
                    && let Some(w) = self
                        .windows
                        .values()
                        .rev()
                        .find(|w| w.view.root == root && w.view.tabs == tabs)
                {
                    return Ok(Some(w.clone()));
                }
                self.create(View {
                    root,
                    side: Side {
                        files: tabs.is_empty(),
                        hidden: true,
                        ..Default::default()
                    },
                    tabs,
                    layout: Layout::Leaf(1),
                    active: 1,
                    panes: BTreeMap::from([(
                        1,
                        Pane {
                            tab: 0,
                            positions: BTreeMap::from([(0, (0, 0))]),
                        },
                    )]),
                })
            }
            Op::Save(n, rev, view) => {
                let current = self.get(n)?;
                if current.view == *view {
                    return Ok(Some(current.clone()));
                }
                if rev != current.revision {
                    // A stale reader must never silently replace another client's session.
                    self.create(*view)
                } else {
                    let revision = self.revision();
                    let w = self.windows.get_mut(&n).unwrap();
                    w.revision = revision;
                    w.view = *view;
                    n
                }
            }
            Op::Delete(n) => {
                self.get(n)?;
                self.windows.remove(&n);
                if self.last.as_ref() == Some(&(self.id.clone(), n)) {
                    self.last = None
                }
                return Ok(None);
            }
            Op::Rename(number, name) => {
                let name = name.trim().to_string();
                if name.chars().any(char::is_control) {
                    return Err(io::Error::other("Invalid name"));
                }
                if let Some(n) = number {
                    self.get(n)?;
                    self.windows.get_mut(&n).unwrap().name = name;
                } else {
                    self.name = name
                }
                return Ok(None);
            }
        };
        Ok(Some(self.get(number)?.clone()))
    }
}
pub(super) type Shared = Arc<Mutex<State>>;
pub(super) struct State {
    pub db: Database,
    pub me: Card,
    pub cards: BTreeMap<String, Card>,
    pub peers: BTreeMap<usize, Arc<Peer>>,
    pub connecting: BTreeMap<String, Vec<mpsc::Sender<Result<String, String>>>>,
    pub viewers: Vec<mpsc::SyncSender<()>>,
    hostname: String,
}
impl State {
    pub fn new() -> io::Result<Shared> {
        let db = Database::load()?;
        let hostname = fs::read_to_string("/proc/sys/kernel/hostname")?
            .trim()
            .to_string();
        let me = Card {
            id: db.id.clone(),
            name: if db.name.is_empty() {
                hostname.clone()
            } else {
                db.name.clone()
            },
            version: (db.epoch, 0),
            links: Default::default(),
        };
        Ok(Arc::new(Mutex::new(Self {
            db,
            me,
            hostname,
            peers: Default::default(),
            connecting: Default::default(),
            cards: Default::default(),
            viewers: vec![],
        })))
    }
    pub fn change<T>(&mut self, f: impl FnOnce(&mut Database) -> io::Result<T>) -> io::Result<T> {
        let mut db = self.db.clone();
        let result = f(&mut db)?;
        db.store()?;
        self.db = db;
        Ok(result)
    }
    pub fn op(&mut self, op: Op) -> io::Result<Option<Window>> {
        if let Op::Read(n) = op {
            return self.db.get(n).cloned().map(Some);
        }
        let before = self.summaries();
        let result = self.change(|db| db.change(op))?;
        let name = if self.db.name.is_empty() {
            &self.hostname
        } else {
            &self.db.name
        };
        if self.me.name != *name {
            self.me.name = name.clone();
            self.publish()
        }
        if before != self.summaries() {
            self.publish_windows()
        }
        Ok(result)
    }
    pub fn summaries(&self) -> Vec<Summary> {
        self.db.summaries()
    }
    pub fn notify(&mut self) {
        self.viewers
            .retain(|v| !matches!(v.try_send(()), Err(mpsc::TrySendError::Disconnected(()))))
    }
    pub fn catalog(&self) -> Catalog {
        let mut online = BTreeSet::from([self.me.id.clone()]);
        let mut todo = vec![&self.me];
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        while let Some(card) = todo.pop() {
            for id in &card.links {
                if let Some(next) = if id == &self.me.id {
                    Some(&self.me)
                } else {
                    self.cards.get(id)
                } && next.links.contains(&card.id)
                {
                    edges.entry(card.id.clone()).or_default().push(id.clone());
                    if online.insert(id.clone()) {
                        todo.push(next)
                    }
                }
            }
        }
        let mut nodes = vec![];
        for (id, name) in std::iter::once((&self.me.id, &self.me.name)).chain(&self.db.known) {
            let peer = self.outgoing(id);
            let local = id == &self.me.id;
            let windows = if local {
                Some(self.summaries())
            } else {
                peer.map(|p| p.windows.lock().unwrap().clone())
            };
            nodes.push(Node {
                id: id.clone(),
                name: name.clone(),
                online: online.contains(id),
                links: edges.remove(id).unwrap_or_default(),
                aliases: self
                    .db
                    .aliases
                    .iter()
                    .filter(|(_, v)| *v == id)
                    .map(|(a, _)| a.clone())
                    .collect(),
                direct: peer.and_then(|p| p.alias.clone()),
                windows,
            });
        }
        nodes[1..].sort_by(|a, b| a.name.cmp(&b.name));
        Catalog {
            local: self.me.id.clone(),
            nodes,
            last: self.db.last.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_smallest_gap_without_accepting_a_stale_save() {
        let mut db = Database {
            id: "local".into(),
            name: String::new(),
            epoch: 1,
            next_revision: 0,
            aliases: BTreeMap::new(),
            known: BTreeMap::new(),
            last: None,
            windows: BTreeMap::new(),
        };
        let root = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let open = || Op::New(root.clone());
        for i in 0..7 {
            assert_eq!(db.change(open()).unwrap().unwrap().number, i);
        }
        let mut gaps = db.clone();
        for i in [1, 3, 5] {
            gaps.change(Op::Delete(i)).unwrap();
        }
        for i in [1, 3, 5, 7] {
            assert_eq!(gaps.change(open()).unwrap().unwrap().number, i);
        }

        let old = db.get(0).unwrap().clone();
        for i in [0, 1, 3, 5] {
            db.change(Op::Delete(i)).unwrap();
        }
        let replacement = db.change(open()).unwrap().unwrap();
        assert_eq!(replacement.number, 0);
        assert_ne!(replacement.revision, old.revision);
        let mut edit = old.view;
        edit.side.outline = true;
        let restored = db
            .change(Op::Save(0, old.revision, Box::new(edit)))
            .unwrap()
            .unwrap();
        assert_eq!(restored.number, 1);
        assert_eq!(db.get(0).unwrap().view, replacement.view);
        assert_eq!(db.change(open()).unwrap().unwrap().number, 3);
        assert_eq!(db.change(open()).unwrap().unwrap().number, 5);
    }
}
