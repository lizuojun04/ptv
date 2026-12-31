use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::process::{Command, Stdio};
use tempfile::TempPath;

pub(super) fn web(src: &str) -> bool {
    src.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    })
}
pub(crate) struct Media {
    pub path: PathBuf,
    _cache: Option<TempPath>,
    pub stream: Option<crate::workspace::media::Stream>,
}
fn read_error(error: std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound => "[Image not found]",
        ErrorKind::PermissionDenied => "[Permission denied]",
        _ => "[Image read failed]",
    }
}

pub(super) fn media(dir: &Path, src: &str) -> Result<Media, &'static str> {
    if web(src) {
        let cache = tempfile::NamedTempFile::new()
            .map_err(|_| "[Cache unavailable]")?
            .into_temp_path();
        let ok = Command::new("curl")
            .args([
                "-q",
                "-gfsL",
                "--proto",
                "=https,http",
                "--max-time",
                "25",
                "--max-filesize",
                "268435456",
                "-o",
            ])
            .arg(&cache)
            .arg("--")
            .arg(src)
            .stdin(Stdio::null())
            .status();
        if !ok.is_ok_and(|s| s.success()) {
            return Err("[Image download failed]");
        }
        return Ok(Media {
            path: cache.to_path_buf(),
            _cache: Some(cache),
            stream: None,
        });
    }
    if let Some((head, data)) = src
        .strip_prefix("data:image/")
        .and_then(|s| s.split_once(','))
        && head.ends_with(";base64")
    {
        let cache = tempfile::NamedTempFile::new()
            .map_err(|_| "[Cache unavailable]")?
            .into_temp_path();
        fs::write(
            &cache,
            STANDARD.decode(data).map_err(|_| "[Image decode failed]")?,
        )
        .map_err(|_| "[Cache unavailable]")?;
        return Ok(Media {
            path: cache.to_path_buf(),
            _cache: Some(cache),
            stream: None,
        });
    }
    let path = local(dir, src).ok_or("[Invalid path]")?;
    if let Some(m) = crate::workspace::mount(dir) {
        let input = m.source(&path).map_err(read_error)?;
        if pt_render::motion(src) == Some(Motion::Video) {
            let stream = crate::workspace::media::Stream::new(input).map_err(read_error)?;
            return Ok(Media {
                path: stream.url.clone(),
                _cache: None,
                stream: Some(stream),
            });
        }
        if input.size > 128 * 1024 * 1024 {
            return Err("[Image too large]");
        }
        let temp = input.download().map_err(read_error)?;
        return Ok(Media {
            path: temp.to_path_buf(),
            _cache: Some(temp),
            stream: None,
        });
    }
    if !path.metadata().map_err(read_error)?.is_file() {
        return Err("[Not a file]");
    }
    Ok(Media {
        path,
        _cache: None,
        stream: None,
    })
}

pub(super) fn local(dir: &Path, src: &str) -> Option<PathBuf> {
    if web(src) || src.starts_with("data:") {
        return None;
    }
    let src = src.split(['?', '#']).next().unwrap_or("");
    let raw = src
        .strip_prefix("file://localhost")
        .or_else(|| src.strip_prefix("file://"))
        .or_else(|| src.strip_prefix("sandbox:"))
        .unwrap_or(src);
    let name = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?;
    if let Some(m) = crate::workspace::mount(dir) {
        return Some(m.resolve(dir, Path::new(name.as_ref())));
    }
    let path = if let Some(rel) = name.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rel)
    } else {
        dir.join(&*name)
    };
    Some(path)
}
// A transfer is shared across widths. Its temporary file lives only while a
// layout, worker or player still needs the original.
pub(super) type Download = Arc<std::sync::Mutex<std::sync::Weak<Media>>>;

pub(super) fn load(
    request: &Request,
    dir: &Path,
    download: Option<Download>,
    measured: impl Fn(Update),
) -> Result<(Update, Option<Arc<Media>>), &'static str> {
    if request.kind() != Kind::Picture {
        return Ok((request.render_measured(&[], measured), None));
    }
    let fetch = || media(dir, request.source()).map(Arc::new);
    let input = match download {
        Some(download) => {
            let mut shared = download.lock().unwrap();
            if let Some(file) = shared.upgrade() {
                file
            } else {
                let file = fetch()?;
                *shared = Arc::downgrade(&file);
                file
            }
        }
        None => fetch()?,
    };
    let motion = request.motion();
    let probe = if motion.is_some() {
        player::probe(&input.path)
    } else {
        player::Probe::default()
    };
    let video = motion == Some(Motion::Video);
    let bytes = if video {
        if let Some((w, h)) = probe.poster
            && let Some(update) = request.dimensions(w, h)
        {
            measured(update);
        }
        if input.stream.is_none() {
            fs::File::open(&input.path).map_err(read_error)?;
        }
        let out = player::ffmpeg(&input.path)
            .arg("-i")
            .arg(&input.path)
            .args([
                "-map",
                "0:V:0",
                "-frames:v",
                "1",
                "-vf",
                "scale='min(iw,1280)':-1",
                "-f",
                "image2pipe",
                "-c:v",
                "png",
                "-",
            ])
            .output()
            .map_err(|_| "[FFmpeg unavailable]")?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err("[Video decode failed]");
        }
        out.stdout
    } else {
        if input
            .path
            .metadata()
            .is_ok_and(|m| m.len() > 128 * 1024 * 1024)
        {
            return Err("[Image too large]");
        }
        fs::read(&input.path).map_err(read_error)?
    };
    let output = if video {
        request.render(&bytes)
    } else {
        request.render_measured(&bytes, measured)
    };
    Ok((output.with_duration(probe.duration), Some(input)))
}
