use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
};
#[derive(Serialize, Deserialize)]
pub struct Draft {
    pub base: Arc<str>,
    pub local: Arc<str>,
    pub sent: Option<Arc<str>>,
    pub conflict: bool,
    pub deleted: bool,
}
pub fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    temp.write_all(bytes)?;
    temp.as_file().sync_data()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub struct Journal {
    root: PathBuf,
    active: Option<(PathBuf, File)>,
}
impl Journal {
    pub fn new(host: &str, path: &Path) -> io::Result<Self> {
        let state = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|s| PathBuf::from(s).join(".local/state")))
            .ok_or_else(|| io::Error::other("Missing state directory"))?;
        // Encode the entire name so that file and directory names cannot collide.
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as ENCODE};
        let mut root = state.join("ptv/drafts").join(ENCODE.encode(host));
        for piece in ENCODE
            .encode(path.as_os_str().as_encoded_bytes())
            .as_bytes()
            .chunks(180)
        {
            root.push(std::str::from_utf8(piece).unwrap())
        }
        Ok(Self { root, active: None })
    }
    pub fn recover(&mut self) -> io::Result<Option<Draft>> {
        let entries = match fs::read_dir(&self.root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        // Each writer owns its own draft. Only adopt a draft after its owner exits.
        for entry in entries {
            let entry = entry?;
            if !entry.file_name().as_encoded_bytes().starts_with(b"draft-") {
                continue;
            }
            let path = entry.path();
            let file = match File::open(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            match file.try_lock() {
                Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
                Ok(()) => (),
            }
            if !path
                .metadata()
                .is_ok_and(|m| file.metadata().is_ok_and(|f| f.ino() == m.ino()))
            {
                continue;
            }
            let draft = bincode::deserialize_from(&file).map_err(io::Error::other)?;
            self.active = Some((path, file));
            return Ok(Some(draft));
        }
        Ok(None)
    }
    pub fn write(&mut self, draft: Draft) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.root)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        temp.as_file().lock()?;
        bincode::serialize_into(&mut temp, &draft).map_err(io::Error::other)?;
        temp.as_file().sync_data()?;
        let path = match &self.active {
            Some((p, _)) => p.clone(),
            None => self.root.join(format!(
                "draft-{}",
                temp.path().file_name().unwrap().to_string_lossy()
            )),
        };
        let file = temp.persist(&path).map_err(|e| e.error)?;
        self.active = Some((path, file));
        Ok(())
    }
    pub fn clean(&mut self) -> io::Result<()> {
        if let Some((path, _)) = &self.active {
            fs::remove_file(path)?;
            self.active = None;
        }
        Ok(())
    }
    pub fn keep(&self, text: &str) -> io::Result<PathBuf> {
        let mut file = tempfile::Builder::new()
            .prefix("local-")
            .tempfile_in(&self.root)?;
        file.write_all(text.as_bytes())?;
        Ok(file.keep()?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simultaneous_drafts_are_private_and_recovered_once() {
        let temp = tempfile::tempdir().unwrap();
        let journal = || Journal {
            root: temp.path().into(),
            active: None,
        };
        let mut a = journal();
        let mut b = journal();
        let save = |local: &str| Draft {
            base: "original".into(),
            local: local.into(),
            sent: None,
            conflict: false,
            deleted: false,
        };
        a.write(save("client A")).unwrap();
        assert!(b.recover().unwrap().is_none());
        b.write(save("client B")).unwrap();
        a.write(save("newest A")).unwrap();
        drop(a);
        let mut c = journal();
        assert_eq!(&*c.recover().unwrap().unwrap().local, "newest A");
        assert!(journal().recover().unwrap().is_none());
        c.clean().unwrap();
        drop(b);
        assert_eq!(&*c.recover().unwrap().unwrap().local, "client B");
        c.clean().unwrap();
        assert!(journal().recover().unwrap().is_none());
    }
}
