use super::*;
use crate::workspace::{Mount, Pending, Reply, Request, poll};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Remote {
    dirs: HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    fetching: HashMap<PathBuf, Pending>,
    pub(super) focus: Option<PathBuf>,
    git: Option<Pending>,
    refresh_git: bool,
    refresh: bool,
}
impl Remote {
    pub fn git(&mut self, m: &Mount, root: &Path) {
        if self.git.is_some() {
            self.refresh_git = true;
            return;
        }
        self.git = Some(m.link.submit(Request::Git(m.remote(root))));
        self.refresh_git = false;
    }
    fn append(&self, p: &Path, depth: usize, expanded: &HashSet<PathBuf>, nodes: &mut Vec<Node>) {
        if let Some(rows) = self.dirs.get(p) {
            for (path, dir) in rows {
                nodes.push(Node {
                    path: path.clone(),
                    dir: *dir,
                    depth,
                });
                if *dir && expanded.contains(path) {
                    self.append(path, depth + 1, expanded, nodes)
                }
            }
        }
    }
}
impl Tree {
    pub(super) fn request(&mut self, m: &Mount, focus: Option<&Path>) {
        // A directory notification can arrive between a rename and its listing.
        // Only explicit navigation may supersede the requested destination.
        if let Some(path) = focus {
            self.remote.focus = Some(path.to_owned());
        }
        if !self.remote.fetching.is_empty() {
            self.remote.refresh = true;
            return;
        }
        self.remote.refresh = false;
        self.remote.git(m, &self.root);
        for p in std::iter::once(&self.root).chain(&self.expanded) {
            self.remote
                .fetching
                .insert(p.clone(), m.link.submit(Request::List(m.remote(p))));
        }
    }
    pub(super) fn update_remote(&mut self, m: Arc<Mount>) -> bool {
        let mut redraw = false;
        if let Some(result) = self.remote.git.as_ref().and_then(poll) {
            self.remote.git = None;
            if let Ok(Reply::Git(entries, meta)) = result {
                self.git.set(
                    entries.into_iter().map(|(p, f)| (m.local(&p), f)).collect(),
                    meta.map(|p| m.local(&p)),
                );
                redraw = true;
            }
            if self.remote.refresh_git {
                self.remote.git(&m, &self.root)
            }
        }
        let mut listed = false;
        self.remote.fetching.retain(|p, rx| {
            let Some(result) = poll(rx) else { return true };
            match result {
                Ok(Reply::List(rows)) => {
                    self.remote.dirs.insert(
                        p.clone(),
                        rows.into_iter()
                            .map(|(path, d)| (m.local(&path), d))
                            .collect(),
                    );
                }
                Err(e) => self.error = Some(e.to_string()),
                _ => (),
            }
            listed = true;
            false
        });
        if listed && self.remote.fetching.is_empty() {
            let focus = self
                .remote
                .focus
                .take()
                .or_else(|| self.selected().map(Path::to_owned));
            self.nodes.clear();
            self.remote
                .append(&self.root, 0, &self.expanded, &mut self.nodes);
            self.filter(focus.clone());
            if self.remote.refresh {
                self.request(&m, focus.as_deref())
            }
            return true;
        }
        if redraw {
            self.filter(self.selected().map(Path::to_owned))
        }
        redraw
    }
}

#[test]
fn refresh_does_not_overwrite_rename_target_or_a_later_search() {
    let mount = Mount::new("test".into(), "test".into(), "/".into(), Default::default()).unwrap();
    let mut tree = Tree::new(mount.root.clone(), true);
    let listing = |tree: &mut Tree, files: &[&str]| {
        let (tx, rx) = std::sync::mpsc::channel();
        let rows = files
            .iter()
            .map(|name| (Path::new("/").join(name), false))
            .collect();
        tx.send(Ok(Reply::List(rows))).unwrap();
        tree.remote.fetching.insert(tree.root.clone(), rx);
        assert!(tree.poll());
    };
    listing(&mut tree, &["fresh.md", "long.md"]);
    let target = mount.root.join("renamed.md");
    tree.refresh(Some(&target)).unwrap();
    tree.refresh(None).unwrap();
    listing(&mut tree, &["long.md", "renamed.md"]);
    assert_eq!(tree.selected(), Some(target.as_path()));
    tree.begin_find();
    tree.find_paste("long");
    tree.find_key(crossterm::event::KeyCode::Enter.into());
    listing(&mut tree, &["added.md", "long.md", "renamed.md"]);
    assert_eq!(tree.selected(), Some(mount.root.join("long.md").as_path()));
}
