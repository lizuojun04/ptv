use super::*;
use crate::clipboard::{Copy, filename};
use pt_render::clipboard::{CopyAction, Payload};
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
        let key = match &self.keys[self.index] {
            Key::Embedded(item, _) => {
                let cell = if action == 'y' && !self.show_source {
                    self.pane.cell()
                } else {
                    None
                };
                if let Some(Err(reason)) = cell {
                    self.notice = reason.into();
                    return;
                }
                let source = item.shared_source();
                let (tx, rx) = mpsc::channel();
                self.copying = Some(rx);
                std::thread::spawn(move || {
                    let (text, msg) = match cell.and_then(Result::ok) {
                        Some(value) => (value, "Copied cell"),
                        None => (source.to_string(), "Copied source"),
                    };
                    let _ = tx.send(Copy::Text(text).send().map(|()| msg));
                });
                return;
            }
            Key::Media(key) => key,
        };
        let dir = key.layout.dir.to_path_buf();
        let Some(block) = &self.active else { return };
        let view = block.borrow();
        let diagram = view.document.as_ref().unwrap().media()[key.index].clone();
        let file = self.asset.as_ref().and_then(|a| a.file.clone());
        // Freeze the exact displayed frame and crop before handing off to the worker.
        let frame = self
            .player
            .as_ref()
            .and_then(player::Player::frame)
            .or(self.viewer.as_ref())
            .cloned();
        // Character-cell previews contain only a thumbnail. Request an export
        // of the original media on the worker, including SVG and table images.
        let source = (action == 'Y'
            && diagram.kind() == Kind::Picture
            && frame.is_none()
            && !diagram.request().mode().graphics()
            && diagram.request().motion().is_none())
        .then(|| key.layout.source.to_string());
        let (tx, rx) = mpsc::channel();
        self.copying = Some(rx);
        std::thread::spawn(move || {
            let result = if let Some(source) = source {
                export_picture(&diagram, &source, file.as_deref())
            } else {
                selection(&diagram, &dir, action, file.as_deref(), frame.as_ref())
            }
            .and_then(|(content, msg)| content.send().map(|()| msg));
            let _ = tx.send(result);
        });
    }
}

fn export_picture(
    diagram: &Diagram,
    source: &str,
    file: Option<&Media>,
) -> io::Result<(Copy, &'static str)> {
    let media = file.ok_or_else(|| Error::other("Frame not ready"))?;
    let mut document = Renderer::new(Mode::Kitty).render(source, 80, "");
    let index = document
        .media()
        .iter()
        .position(|d| d.kind() == Kind::Picture && d.source() == diagram.source())
        .ok_or_else(|| Error::other("Image unavailable"))?;
    let update = document.media()[index]
        .request()
        .render(&fs::read(&media.path)?);
    document.apply([update]);
    let Payload::Png(png) = document.media()[index].copy(CopyAction::Frame, None)? else {
        unreachable!()
    };
    Ok((Copy::Image("frame.png".into(), png), "Copied frame"))
}

fn selection(
    diagram: &Diagram,
    dir: &Path,
    key: char,
    file: Option<&Media>,
    frame: Option<&Viewer>,
) -> io::Result<(Copy, &'static str)> {
    let action = match key {
        'c' => CopyAction::Source,
        'Y' => CopyAction::Frame,
        _ => CopyAction::Original,
    };
    let picture = diagram.kind() == Kind::Picture;
    let (target, motion) = match diagram.copy(action, frame)? {
        Payload::Text(text) if picture => {
            let path = match local(dir, text) {
                Some(p) => crate::workspace::display(&std::path::absolute(p)?)
                    .to_string_lossy()
                    .into_owned(),
                None => text.into(),
            };
            return Ok((Copy::Text(path), "Copied path"));
        }
        Payload::Text(text) => return Ok((Copy::Text(text.into()), "Copied source")),
        Payload::Png(bytes) => {
            let (name, msg) = match diagram.kind() {
                Kind::Picture => ("frame.png", "Copied frame"),
                Kind::Mermaid => ("mermaid.png", "Copied PNG"),
                _ => ("formula.png", "Copied PNG"),
            };
            return Ok((Copy::Image(name.into(), bytes), msg));
        }
        Payload::Original { target, motion } => (target, motion),
    };
    let video = motion == Some(Motion::Video);
    let content = if let Some(path) = local(dir, target) {
        if crate::workspace::mount(dir).is_some() {
            let file = file.ok_or_else(|| Error::other("Remote file not ready"))?;
            let name = original_name(target);
            if let Some(stream) = &file.stream {
                if stream.source.size > 256 * 1024 * 1024 {
                    return Err(Error::other("Video exceeds 256 MiB cache"));
                }
                let complete = stream.source.download()?;
                Copy::Video(persist_video(&complete, &name, &cache_dir()?)?)
            } else {
                Copy::Original(name, fs::read(&file.path)?)
            }
        } else if video {
            Copy::Video(path)
        } else {
            Copy::File(path)
        }
    } else {
        let media = file.ok_or_else(|| Error::other("Original file not ready"))?;
        let name = original_name(target);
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

    fn item(src: &str) -> Diagram {
        Renderer::default().render(src, 80, "/tmp").media()[0].clone()
    }
    fn copy(d: &Diagram, key: char) -> io::Result<(Copy, &'static str)> {
        selection(d, Path::new("/tmp"), key, None, None)
    }

    #[test]
    fn local_originals_are_paths_without_a_decode_or_read() {
        let video = item("![](movie%20%23.MP4?token=8)");
        let (Copy::Video(path), _) = copy(&video, 'y').unwrap() else {
            panic!()
        };
        assert_eq!(path, Path::new("/tmp/movie #.MP4"));
        let (Copy::Text(path), _) = copy(&video, 'c').unwrap() else {
            panic!()
        };
        assert_eq!(path, "/tmp/movie #.MP4");
        let gif = item("![](a.gif)");
        assert!(matches!(copy(&gif, 'y'), Ok((Copy::File(_), _))));
        assert!(copy(&gif, 'Y').is_err());
        assert_eq!(original_name("https://a/a%20b.gif?q=123"), "a b.gif");
    }

    #[test]
    fn different_keys_copy_source_or_full_diagram() {
        let formula = item("$$x = 2$$");
        let (Copy::Text(text), _) = copy(&formula, 'c').unwrap() else {
            panic!()
        };
        assert_eq!(text, "x = 2");
        for action in ['y', 'Y'] {
            let (Copy::Image(name, data), _) = copy(&formula, action).unwrap() else {
                panic!()
            };
            assert_eq!(name, "formula.png");
            assert_eq!(image::guess_format(&data).unwrap(), image::ImageFormat::Png);
        }
    }

    #[test]
    fn block_mode_exports_svg_from_the_original_table_cell() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shape.svg");
        fs::write(&path,r#"<svg xmlns="http://www.w3.org/2000/svg" width="144" height="36"><rect width="144" height="36" fill="blue"/></svg>"#).unwrap();
        let raw = "|Shape|\n|---|\n|![](shape.svg)|";
        let file = input::media(dir.path(), "shape.svg").unwrap();
        let (Copy::Image(name, data), _) = export_picture(&item(raw), raw, Some(&file)).unwrap()
        else {
            panic!()
        };
        assert_eq!(name, "frame.png");
        let image = image::load_from_memory(&data).unwrap();
        assert_eq!(image.width(), 4 * image.height());
        assert!(image.width() >= 144);
        assert_eq!(image.to_rgb8().get_pixel(0, 0).0, [0, 0, 255]);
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
