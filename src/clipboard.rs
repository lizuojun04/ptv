use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use std::{
    env, fs,
    io::{self, BufRead, Read, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};

const URI: &str = "text/uri-list";
// Nautilus treats any standard image/* offer as a request to flatten to PNG.
const ORIGINAL: &str = "application/x-ptv-original";
const TEXT: &str = "text/plain;charset=utf-8";

fn file_uri(path: &Path) -> String {
    const ESCAPE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'.')
        .remove(b'-')
        .remove(b'_')
        .remove(b'~');
    format!(
        "file://{}",
        percent_encode(path.as_os_str().as_bytes(), ESCAPE)
    )
}

pub fn filename(name: &str) -> &str {
    Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.contains(char::is_control))
        .unwrap_or("image.png")
}

fn image_mime(data: &[u8]) -> io::Result<&'static str> {
    if let Ok(format) = image::guess_format(data) {
        return Ok(format.to_mime_type());
    }
    if std::str::from_utf8(data).is_ok_and(|s| s.contains("<svg")) {
        return Ok("image/svg+xml");
    }
    Err(io::Error::other("Unsupported image format"))
}

pub enum Copy {
    Text(String),
    File(PathBuf),
    Video(PathBuf),
    Original(String, Vec<u8>),
    Image(String, Vec<u8>),
}

fn desktop(path: &str) -> bool {
    env::var_os(path).is_some_and(|s| !s.is_empty())
}

impl Copy {
    pub fn send(self) -> io::Result<()> {
        if !desktop("WAYLAND_DISPLAY") && !desktop("DISPLAY") {
            if let Self::Text(text) = self {
                return crate::external::yank(&text, env::var_os("TMUX").is_some());
            }
            return Err(io::Error::other("Media copy needs a local desktop"));
        }
        // The selection owner must survive closing the reader and its terminal.
        let mut cmd = Command::new(env::current_exe()?);
        let data = match self {
            Self::Text(text) => {
                cmd.arg("--clipboard-text");
                Some(text.into_bytes())
            }
            Self::File(path) => {
                cmd.arg("--clipboard-file").arg(path);
                None
            }
            Self::Video(path) => {
                cmd.arg("--clipboard-video").arg(path);
                None
            }
            Self::Original(name, bytes) => {
                cmd.arg("--clipboard-original").arg(name);
                Some(bytes)
            }
            Self::Image(name, bytes) => {
                cmd.arg("--clipboard-image").arg(name);
                Some(bytes)
            }
        };
        let mut child = cmd
            .process_group(0)
            .stdin(if data.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take();
        let output = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        if let Some(data) = data {
            input.take().unwrap().write_all(&data)?;
        }
        let mut line = String::new();
        io::BufReader::new(output).read_line(&mut line)?;
        match line.trim() {
            "ready" => Ok(()),
            "" => Err(io::Error::other("Clipboard unavailable")),
            msg => Err(io::Error::other(msg.to_owned())),
        }
    }
}

fn offer(mime: &str, data: impl Into<Vec<u8>>) -> MimeSource {
    MimeSource {
        mime_type: MimeType::Specific(mime.into()),
        source: Source::Bytes(data.into().into_boxed_slice()),
    }
}

fn fallback(mime: &str, data: &[u8]) -> io::Result<()> {
    let mut cmd = if desktop("WAYLAND_DISPLAY") {
        let mut cmd = Command::new("wl-copy");
        cmd.args(["--type", mime]);
        cmd
    } else {
        let mut cmd = Command::new("xclip");
        cmd.args(["-selection", "clipboard", "-t", mime, "-i"]);
        cmd
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    child.stdin.take().unwrap().write_all(data)?;
    if !child.wait()?.success() {
        return Err(io::Error::other("Clipboard write failed"));
    }
    println!("ready");
    Ok(())
}

pub fn serve(kind: &str, name: Option<PathBuf>) -> io::Result<()> {
    let mut data = Vec::new();
    let mut tmp = None;
    let mut offers = Vec::new();
    let mime = match kind {
        "--clipboard-text" => {
            io::stdin().read_to_end(&mut data)?;
            TEXT
        }
        "--clipboard-image" | "--clipboard-original" => {
            io::stdin().read_to_end(&mut data)?;
            let mime = image_mime(&data)?;
            let dir = tempfile::Builder::new()
                .prefix("ptv-clip-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()?;
            let path = dir.path().join(filename(
                name.as_deref()
                    .and_then(Path::to_str)
                    .unwrap_or("image.png"),
            ));
            fs::write(&path, &data)?;
            let uri = format!("{}\r\n", file_uri(&path));
            tmp = Some((dir, path));
            if kind == "--clipboard-original" {
                offers.push(offer(ORIGINAL, std::mem::take(&mut data)));
                data = uri.into_bytes();
                URI
            } else {
                offers.push(offer(URI, uri));
                mime
            }
        }
        _ => {
            let path = std::path::absolute(name.ok_or_else(|| io::Error::other("Missing path"))?)?;
            if !path.is_file() {
                return Err(io::Error::other("File no longer available"));
            }
            if kind == "--clipboard-file" && desktop("WAYLAND_DISPLAY") {
                if path.metadata()?.len() > 128 * 1024 * 1024 {
                    return Err(io::Error::other("Image too large"));
                }
                let bytes = fs::read(&path)?;
                image_mime(&bytes)?;
                offers.push(offer(ORIGINAL, bytes));
            }
            data = format!("{}\r\n", file_uri(&path)).into_bytes();
            URI
        }
    };
    if desktop("WAYLAND_DISPLAY") {
        let mut opts = Options::new();
        opts.foreground(true)
            .omit_additional_text_mime_types(mime != TEXT);
        if kind == "--clipboard-image" {
            offers.push(offer(mime, std::mem::take(&mut data)));
        } else {
            offers.push(offer(mime, &data[..]));
        }
        if let Ok(owner) = opts.prepare_copy_multi(offers) {
            println!("ready");
            let result = owner.serve().map_err(io::Error::other);
            drop(tmp);
            return result;
        }
    }
    if let Some((_, path)) = &tmp {
        let bytes = fs::read(path)?;
        return fallback(image_mime(&bytes)?, &bytes);
    }
    fallback(mime, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_escapes_names_as_one_file_even_with_hash_or_newline() {
        assert_eq!(
            file_uri(Path::new("/tmp/图 #1%\r\n.mp4")),
            "file:///tmp/%E5%9B%BE%20%231%25%0D%0A.mp4"
        );
        assert_eq!(filename("/tmp/elsewhere/a.gif"), "a.gif");
        assert_eq!(filename(".."), "image.png");
    }

    #[test]
    fn clipboard_type_comes_from_bytes_not_extension() {
        assert_eq!(image_mime(b"GIF89a").unwrap(), "image/gif");
        assert_eq!(image_mime(b"\x89PNG\r\n\x1a\n").unwrap(), "image/png");
        assert_eq!(image_mime(b"<svg/>").unwrap(), "image/svg+xml");
        assert!(image_mime(b"plain text").is_err());
    }
}
