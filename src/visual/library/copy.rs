use super::*;
use crate::clipboard::{Copy, filename};
use std::{
    env,
    io::{self, Error},
};

impl Preview {
    pub(super) fn poll_copy(&mut self) -> bool {
        let Some(receiver) = &self.copying else {
            return false;
        };
        self.notice = match receiver.try_recv() {
            Ok(Ok(msg)) => msg.into(),
            Ok(Err(e)) => e.to_string(),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => "Copy failed".into(),
        };
        self.copying = None;
        true
    }

    pub(super) fn copy(&mut self, action: char) {
        self.poll_copy();
        self.notice = "Copying…".into();
        if self.copying.is_some() {
            return;
        }
        let key = self.keys[self.index].clone();
        let asset = self.asset.as_deref();
        let file = asset.and_then(|a| a.file.clone());
        // Freeze the exact displayed frame and crop before handing off to the worker.
        let frame = self
            .player
            .as_ref()
            .and_then(player::Player::frame)
            .or(self.viewer.as_ref())
            .cloned();
        let texture = asset.and_then(|a| match &a.art {
            Art::Image(t, ..) => Some(t.clone()),
            _ => None,
        });
        let (tx, rx) = mpsc::channel();
        self.copying = Some(rx);
        std::thread::spawn(move || {
            let result = key
                .selection(action, file.as_deref(), frame.as_ref(), texture.as_ref())
                .and_then(|(content, msg)| content.send().map(|()| msg));
            let _ = tx.send(result);
        });
    }
}

impl Key {
    fn selection(
        &self,
        action: char,
        file: Option<&Media>,
        frame: Option<&Viewer>,
        texture: Option<&Texture>,
    ) -> io::Result<(Copy, &'static str)> {
        if action == 'c' || self.kind == Kind::Table {
            if self.kind == Kind::Picture {
                let path = match local(&self.dir, &self.src) {
                    Some(p) => std::path::absolute(p)?.to_string_lossy().into_owned(),
                    None => self.src.to_string(),
                };
                return Ok((Copy::Text(path), "Copied path"));
            }
            return Ok((
                Copy::Text(self.source.as_deref().unwrap_or(&self.src).into()),
                "Copied source",
            ));
        }
        if self.kind != Kind::Picture {
            let png = match texture {
                Some(t) => t.png()?,
                None => match self.kind.render(&self.src, true, self.cell, &|_, _| {}) {
                    Output::Png(png, ..) => png,
                    _ => return Err(Error::other("PNG unavailable · c copies source")),
                },
            };
            let name = if self.kind == Kind::Mermaid {
                "mermaid.png"
            } else {
                "formula.png"
            };
            return Ok((Copy::Image(name.into(), png), "Copied PNG"));
        }
        let motion = player::motion(&self.src);
        if action == 'Y' {
            let png = if let Some(frame) = frame {
                frame.png()?
            } else if motion.is_none()
                && let Some(f) = file
                && let Some(Output::Png(bytes, ..)) =
                    picture::render(&fs::read(&f.path)?, true, &|_, _| {})
            {
                bytes
            } else {
                return Err(Error::other("Frame not ready"));
            };
            return Ok((Copy::Image("frame.png".into(), png), "Copied frame"));
        }
        let video = motion == Some(player::Motion::Video);
        let content = if let Some(path) = local(&self.dir, &self.src) {
            if video {
                Copy::Video(path)
            } else {
                Copy::File(path)
            }
        } else {
            let media = file.ok_or_else(|| Error::other("Original file not ready"))?;
            let name = original_name(&self.src);
            if video {
                Copy::Video(persist_video(&media.path, &name, &cache_dir()?)?)
            } else {
                Copy::Original(name, fs::read(&media.path)?)
            }
        };
        Ok((
            content,
            if video {
                "Copied video reference"
            } else {
                "Copied original"
            },
        ))
    }
}

fn original_name(src: &str) -> String {
    if let Some((format, _)) = src
        .strip_prefix("data:image/")
        .and_then(|s| s.split_once(';'))
    {
        return format!("image.{}", format.split('+').next().unwrap_or("png"));
    }
    let last = src
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    filename(&percent_encoding::percent_decode_str(last).decode_utf8_lossy()).to_owned()
}

fn cache_dir() -> io::Result<PathBuf> {
    let root = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| Error::other("Missing cache directory"))?;
    Ok(root.join("ptv/clipboard"))
}

// A downloaded video only has a temporary pathname. Keep the file behind
// the URI alive after closing the tab, with a bounded cache outside history.
fn persist_video(path: &Path, name: &str, root: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    const BUDGET: u64 = 256 * 1024 * 1024;
    let size = path.metadata()?.len();
    if size > BUDGET {
        return Err(Error::other("Video exceeds 256 MiB cache"));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let lock = fs::File::open(root)?;
    lock.lock()?;
    let dir = root.join(format!(
        "video-{}",
        path.file_name().unwrap().to_string_lossy()
    ));
    let dest = dir.join(filename(name));
    if dest.is_file() {
        return Ok(dest);
    }
    let mut entries = vec![];
    let mut total = size;
    for entry in fs::read_dir(root)? {
        let group = entry?;
        if !group.file_type()?.is_dir()
            || !group.file_name().as_encoded_bytes().starts_with(b"video-")
        {
            continue;
        }
        for entry in fs::read_dir(group.path())? {
            let file = entry?;
            if file.file_type()?.is_file() {
                let metadata = file.metadata()?;
                total += metadata.len();
                entries.push((metadata.modified()?, metadata.len(), file.path()));
            }
        }
    }
    entries.sort_unstable();
    let count = entries.len();
    for (index, (_, len, old)) in entries.into_iter().enumerate() {
        if total <= BUDGET && count - index < 100 {
            break;
        }
        fs::remove_file(&old)?;
        let _ = fs::remove_dir(old.parent().unwrap());
        total -= len;
    }
    fs::create_dir_all(dir)?;
    if let Err(e) = fs::hard_link(path, &dest) {
        if e.kind() != io::ErrorKind::CrossesDevices {
            return Err(e);
        }
        let tmp = tempfile::NamedTempFile::new_in(root)?;
        fs::copy(path, tmp.path())?;
        tmp.persist(&dest)?;
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(kind: Kind, src: &str) -> Key {
        Key {
            kind,
            src: src.into(),
            dir: "/tmp".into(),
            source: None,
            cell: false,
            stamp: None,
        }
    }

    #[test]
    fn local_originals_are_paths_without_a_decode_or_read() {
        let video = key(Kind::Picture, "movie%20%23.MP4?token=8");
        let (Copy::Video(path), _) = video.selection('y', None, None, None).unwrap() else {
            panic!()
        };
        assert_eq!(path, Path::new("/tmp/movie #.MP4"));
        let (Copy::Text(path), _) = video.selection('c', None, None, None).unwrap() else {
            panic!()
        };
        assert_eq!(path, "/tmp/movie #.MP4");
        let gif = key(Kind::Picture, "a.gif");
        assert!(matches!(
            gif.selection('y', None, None, None),
            Ok((Copy::File(_), _))
        ));
        assert!(gif.selection('Y', None, None, None).is_err());
        assert_eq!(original_name("https://a/a%20b.gif?q=123"), "a b.gif");
    }

    #[test]
    fn different_keys_copy_source_or_full_diagram() {
        let mut formula = key(Kind::Display, "x=2");
        formula.source = Some("x = 2".into());
        let (Copy::Text(text), _) = formula.selection('c', None, None, None).unwrap() else {
            panic!()
        };
        assert_eq!(text, "x = 2");
        for action in ['y', 'Y'] {
            let (Copy::Image(name, data), _) = formula.selection(action, None, None, None).unwrap()
            else {
                panic!()
            };
            assert_eq!(name, "formula.png");
            assert_eq!(image::guess_format(&data).unwrap(), image::ImageFormat::Png);
        }
    }

    #[test]
    fn copied_download_survives_eviction_and_is_bounded() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        file.as_file().set_len(150 * 1024 * 1024).unwrap();
        let first = persist_video(file.path(), "my film.mp4", &cache).unwrap();
        assert_eq!(first.file_name().unwrap(), "my film.mp4");
        assert_eq!(
            first.metadata().unwrap().ino(),
            file.as_file().metadata().unwrap().ino()
        );
        assert_eq!(
            persist_video(file.path(), "my film.mp4", &cache).unwrap(),
            first
        );
        drop(file);
        assert!(first.exists());
        let next = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        next.as_file().set_len(150 * 1024 * 1024).unwrap();
        let second = persist_video(next.path(), "second.mp4", &cache).unwrap();
        assert!(second.exists());
        assert!(!first.exists());
    }
}
