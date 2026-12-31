use super::{
    link::Link,
    wire::{Reply, Request},
};
use crate::doc::Stamp;
use std::collections::HashMap;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use tempfile::TempDir;

pub struct Mount {
    _temp: TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
    pub host: String,
    pub name: Mutex<String>,
    pub id: String,
    pub link: Link,
    pub chunks: super::media::Chunks,
    pub assets: Mutex<HashMap<PathBuf, Stamp>>,
}

// Media workers and local subprocesses refer to the same per-session namespace.
static ACTIVE: Mutex<Vec<Weak<Mount>>> = Mutex::new(Vec::new());
pub fn mount(path: &Path) -> Option<Arc<Mount>> {
    ACTIVE
        .lock()
        .unwrap()
        .iter()
        .filter_map(Weak::upgrade)
        .find(|m| path.starts_with(&m.root))
}
pub fn display(path: &Path) -> PathBuf {
    mount(path).map_or_else(|| path.into(), |m| m.remote(path))
}
fn normalized(path: &Path) -> PathBuf {
    let mut dest = PathBuf::from("/");
    for c in path.components() {
        match c {
            Component::Normal(name) => dest.push(name),
            Component::ParentDir => {
                dest.pop();
            }
            _ => (),
        }
    }
    dest
}
impl Mount {
    pub fn new(id: String, host: String, home: PathBuf, link: Link) -> io::Result<Arc<Self>> {
        let temp = tempfile::Builder::new().prefix("ptv-").tempdir()?;
        let root = temp.path().canonicalize()?.join("files");
        fs::create_dir(&root)?;
        let m = Arc::new(Self {
            _temp: temp,
            root,
            name: Mutex::new(host.clone()),
            host,
            id,
            home,
            link,
            chunks: Default::default(),
            assets: Mutex::default(),
        });
        let mut active = ACTIVE.lock().unwrap();
        active.retain(|m| m.strong_count() > 0);
        active.push(Arc::downgrade(&m));
        Ok(m)
    }
    pub fn remote(&self, path: &Path) -> PathBuf {
        normalized(path.strip_prefix(&self.root).expect("workspace path"))
    }
    pub fn local(&self, remote: &Path) -> PathBuf {
        self.root
            .join(normalized(remote).strip_prefix("/").unwrap())
    }
    pub fn resolve(&self, dir: &Path, value: &Path) -> PathBuf {
        let dest = if let Ok(rel) = value.strip_prefix("~") {
            self.home.join(rel)
        } else if value.starts_with(&self.root) {
            return self.local(&self.remote(value));
        } else {
            self.remote(dir).join(value)
        };
        self.local(&dest)
    }
    pub fn request(&self, req: Request) -> io::Result<Reply> {
        self.link.call(req)
    }
    pub fn ensure_dir(&self, path: &Path) -> io::Result<()> {
        let relative = path.strip_prefix(&self.root).map_err(io::Error::other)?;
        let mut p = self.root.clone();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(io::Error::other("Invalid cache path"));
            };
            p.push(name);
            if p.is_symlink() {
                return Err(io::Error::other("Unexpected cache symlink"));
            }
            fs::create_dir_all(&p)?;
        }
        Ok(())
    }
}
impl Mount {
    pub fn editor(&self, path: &Path) -> io::Result<()> {
        let dest = self.remote(path);
        let arg = shell_words::quote(
            dest.to_str()
                .ok_or_else(|| io::Error::other("Invalid file path"))?,
        );
        let cmd = format!(
            r#"export PATH="$HOME/.local/bin:$PATH"; if command -v nvim >/dev/null; then exec nvim -- {arg}; else exec vim -- {arg}; fi"#
        );
        let result = std::process::Command::new("ssh")
            .args(["-tt", "--", &self.host, &cmd])
            .status()?;
        if result.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "Remote editor exited with {result}"
            )))
        }
    }
}
