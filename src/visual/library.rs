mod copy;
use super::*;
use crate::{graphics::Placement, viewer::Viewer};
use crossterm::event::KeyCode::{self, *};
use lru::LruCache;
use std::{
    collections::HashSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
};
use tempfile::TempPath;

#[derive(Clone, Hash, PartialEq, Eq)]
pub struct Key {
    kind: Kind,
    src: Arc<str>,
    source: Option<Arc<str>>,
    dir: PathBuf,
    cell: bool,
    stamp: Option<crate::doc::Stamp>,
}
impl Diagram {
    pub fn local_path(&self, dir: &Path) -> Option<PathBuf> {
        if self.kind == Kind::Picture {
            local(dir, &self.src)
        } else {
            None
        }
    }
    pub fn key(&self, dir: &Path) -> Key {
        Key {
            kind: self.kind,
            src: self.src.clone(),
            source: self.block_source.clone(),
            dir: dir.into(),
            cell: self.cell.is_some() && self.kind != Kind::Picture,
            stamp: self.local_path(dir).and_then(|p| crate::doc::stamp(&p)),
        }
    }
}
struct Asset {
    art: Art,
    duration: u64,
    finger: Option<u64>,
    file: Option<Arc<Media>>,
}
struct Loaded {
    output: Output,
    duration: u64,
    finger: Option<u64>,
    file: Option<Arc<Media>>,
}
pub(super) struct Media {
    pub path: PathBuf,
    _cache: Option<TempPath>,
}
fn media(dir: &Path, src: &str) -> Result<Media, &'static str> {
    if picture::web(src) {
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
        });
    }
    let path = local(dir, src).ok_or("[Invalid path]")?;
    if !path.is_file() {
        return Err("[Image not found]");
    }
    Ok(Media { path, _cache: None })
}

fn local(dir: &Path, src: &str) -> Option<PathBuf> {
    if picture::web(src) || src.starts_with("data:") {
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
    let path = if let Some(rel) = name.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rel)
    } else {
        dir.join(&*name)
    };
    Some(path)
}
fn load(k: &Key, mode: Mode, measured: &dyn Fn(u32, u32)) -> Result<Loaded, &'static str> {
    let graphics = mode != Mode::Blocks;
    if k.kind != Kind::Picture {
        return Ok(Loaded {
            output: k.kind.render(&k.src, graphics, k.cell, measured),
            duration: 0,
            finger: None,
            file: None,
        });
    }
    let input = Arc::new(media(&k.dir, &k.src)?);
    let motion = player::motion(&k.src);
    let probe = if motion.is_some() {
        player::probe(&input.path)
    } else {
        player::Probe::default()
    };
    let video = motion == Some(player::Motion::Video);
    let bytes = if video {
        if let Some((w, h)) = probe.poster {
            measured(w, h);
        }
        let out = player::ffmpeg()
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
        out.stdout
    } else {
        if input
            .path
            .metadata()
            .is_ok_and(|m| m.len() > 128 * 1024 * 1024)
        {
            return Err("[Image too large]");
        }
        fs::read(&input.path).map_err(|_| "[Image read failed]")?
    };
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    let output = if video {
        picture::poster(&bytes, graphics)
    } else {
        picture::render(&bytes, graphics, measured)
    };
    Ok(Loaded {
        output: output.ok_or("[Image decode failed]")?,
        duration: probe.duration,
        finger: Some(hash.finish()),
        file: Some(input),
    })
}

enum Reply {
    Measured(Key, Size),
    Ready(Key, Result<Loaded, &'static str>),
}
pub struct Library {
    pub mode: Mode,
    cache: LruCache<Key, Rc<Asset>>,
    sizes: LruCache<Key, Size>,
    bytes: usize,
    pending: HashSet<Key>,
    tx: mpsc::Sender<Reply>,
    rx: mpsc::Receiver<Reply>,
}
impl Asset {
    fn bytes(&self) -> usize {
        match &self.art {
            Art::Image(t, ..) => t.bytes(),
            Art::Text(lines) => lines.iter().map(|l| l.spans.len() * 96).sum(),
            _ => 0,
        }
    }
}
impl Library {
    pub fn new(mode: Mode) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            mode,
            cache: LruCache::unbounded(),
            sizes: LruCache::new(2048.try_into().unwrap()),
            bytes: 0,
            pending: HashSet::new(),
            tx,
            rx,
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(reply) = self.rx.try_recv() {
            let (key, result) = match reply {
                Reply::Measured(key, size) => {
                    changed |= self.sizes.put(key, size) != Some(size);
                    continue;
                }
                Reply::Ready(key, result) => (key, result),
            };
            self.pending.remove(&key);
            let asset = match result {
                Ok(r) => Asset {
                    art: match r.output {
                        Output::Png(png, w, h) => {
                            Art::Image(Texture::from_png(self.mode, STANDARD.encode(png)), w, h)
                        }
                        Output::Text(text) => Art::Text(Rc::new(text)),
                        Output::Source => Art::Source,
                    },
                    duration: r.duration,
                    finger: r.finger,
                    file: r.file,
                },
                Err(e) => Asset {
                    art: Art::Failed(e),
                    duration: 0,
                    finger: None,
                    file: None,
                },
            };
            match &asset.art {
                Art::Image(_, w, h) => {
                    self.sizes.put(key.clone(), Size::Pixels(*w, *h));
                }
                Art::Text(lines) if key.kind == Kind::Picture => {
                    self.sizes
                        .put(key.clone(), Size::Cells(lines[0].width(), lines.len()));
                }
                _ => {
                    self.sizes.pop(&key);
                }
            }
            self.bytes += asset.bytes();
            self.cache.put(key, Rc::new(asset));
            while self.cache.len() > 256 || self.cache.len() > 1 && self.bytes > 160 * 1024 * 1024 {
                self.bytes -= self.cache.pop_lru().unwrap().1.bytes();
            }
            changed = true;
        }
        changed
    }
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }
    fn get(&mut self, key: Key) -> Option<Rc<Asset>> {
        if let Some(item) = self.cache.get(&key) {
            return Some(item.clone());
        }
        // Slow downloads must not delay the dimensions of a local poster.
        let web = |k: &Key| k.kind == Kind::Picture && picture::web(&k.src);
        let remote = web(&key);
        if self.pending.iter().filter(|k| web(k) == remote).count() < 4
            && self.pending.insert(key.clone())
        {
            let tx = self.tx.clone();
            let mode = self.mode;
            let known = self.sizes.peek(&key).copied();
            std::thread::spawn(move || {
                let measured = |w, h| {
                    if w == 0 || h == 0 {
                        return;
                    }
                    let size = if key.kind == Kind::Picture {
                        Size::picture(w, h, mode)
                    } else if mode != Mode::Blocks {
                        Size::Pixels(w, h)
                    } else {
                        return;
                    };
                    if Some(size) != known {
                        let _ = tx.send(Reply::Measured(key.clone(), size));
                    }
                };
                let result = std::panic::catch_unwind(|| load(&key, mode, &measured))
                    .unwrap_or(Err("[Render failed]"));
                let _ = tx.send(Reply::Ready(key, result));
            });
        }
        None
    }
    pub fn fill(&mut self, diagrams: &mut [Diagram], dir: &Path) -> bool {
        let mut changed = false;
        for d in diagrams {
            if d.kind == Kind::Table || d.art.is_some() || d.fingerprint.is_some() {
                continue;
            }
            let key = d.key(dir);
            let mut size = self.sizes.get(&key).copied().or(d.size);
            if d.kind == Kind::Picture && size.is_none() {
                if picture::web(&key.src) {
                    size = Some(Size::estimate(self.mode));
                } else if key.stamp.is_some()
                    && !self.pending.contains(&key)
                    && player::motion(&key.src) != Some(player::Motion::Video)
                    && let Some(path) = d.local_path(dir)
                    && let Some(actual) = Size::header(&path, self.mode)
                {
                    self.sizes.put(key.clone(), actual);
                    size = Some(actual);
                }
            }
            if size != d.size {
                d.size = size;
                changed = true;
            }
            if let Some(item) = self.get(key) {
                d.art = Some(item.art.clone());
                d.duration = item.duration;
                d.fingerprint = item.finger;
                changed = true;
            }
        }
        changed
    }
}
pub struct Preview {
    keys: Vec<Key>,
    index: usize,
    viewer: Option<Viewer>,
    player: Option<player::Player>,
    x: u16,
    y: u16,
    asset: Option<Rc<Asset>>,
    error: Option<String>,
    show_source: bool,
    notice: String,
    copying: Option<mpsc::Receiver<std::io::Result<&'static str>>>,
}
impl Preview {
    pub fn new(keys: Vec<Key>, index: usize) -> Self {
        Self {
            keys,
            index,
            viewer: None,
            player: None,
            x: 0,
            y: 0,
            asset: None,
            error: None,
            show_source: false,
            notice: String::new(),
            copying: None,
        }
    }
    pub fn path(&self) -> Option<PathBuf> {
        let key = &self.keys[self.index];
        (key.kind == Kind::Picture)
            .then(|| local(&key.dir, &key.src))
            .flatten()
    }
    // Keep the user's current preview across an unrelated edit in the document.
    pub fn reconcile(&mut self, mut next: Self) {
        if let Some(index) = next.keys.iter().position(|k| *k == self.keys[self.index]) {
            self.index = index;
            self.keys = next.keys;
        } else {
            next.index = self.index.min(next.keys.len() - 1);
            *self = next
        }
    }
    pub fn refresh(&mut self, path: &Path) -> bool {
        let mut hit = false;
        for (i, key) in self.keys.iter_mut().enumerate() {
            if key.kind == Kind::Picture && local(&key.dir, &key.src).as_deref() == Some(path) {
                key.stamp = crate::doc::stamp(path);
                if i == self.index {
                    hit = true;
                    self.asset = None;
                    self.player = None;
                    self.viewer = None;
                    self.error = None;
                }
            }
        }
        hit
    }
    pub fn tick(&mut self) -> bool {
        let copied = self.poll_copy();
        self.player.as_mut().is_some_and(|p| p.tick()) || copied
    }
    pub fn key(&mut self, key: KeyCode) -> bool {
        self.notice.clear();
        let entry = &self.keys[self.index];
        match key {
            Char('s') if entry.kind != Kind::Picture => {
                self.show_source = !self.show_source;
                (self.x, self.y) = (0, 0)
            }
            Char(action @ ('c' | 'y' | 'Y')) => self.copy(action),
            Esc | Char('m' | 'q') => return false,
            Char('p' | 'n') => {
                let n = self.keys.len();
                self.index = (self.index + if key == Char('p') { n - 1 } else { 1 }) % n;
                *self = Self::new(std::mem::take(&mut self.keys), self.index);
                if let Some(path) = self.path() {
                    self.keys[self.index].stamp = crate::doc::stamp(&path)
                }
            }
            _ if self.player.is_some() => self.player.as_mut().unwrap().key(key),
            _ if self.viewer.is_some() && !self.show_source => {
                self.viewer.as_mut().unwrap().adjust(key)
            }
            Char('h') | Left => self.x = self.x.saturating_sub(4),
            Char('l') | Right => self.x = self.x.saturating_add(4),
            Char('j') | Down => self.y = self.y.saturating_add(1),
            Char('k') | Up => self.y = self.y.saturating_sub(1),
            _ => (),
        }
        true
    }
    pub fn draw(&mut self, f: &mut Frame, library: &mut Library, images: &mut Vec<Placement>) {
        let key = &self.keys[self.index];
        let n = self.keys.len();
        let page = format!(" · {}/{}", self.index + 1, n);
        if self.asset.is_none()
            && let Some(item) = library.get(key.clone())
        {
            if let (Some(file), Some(kind)) = (&item.file, player::motion(&key.src)) {
                match player::Player::new(file.clone(), kind, item.duration, library.mode) {
                    Ok(p) => self.player = Some(p),
                    Err(e) => self.error = Some(e.to_string()),
                }
            } else if let Art::Image(texture, w, h) = &item.art {
                self.viewer = Some(Viewer::graphic(texture.clone(), *w, *h));
            }
            self.asset = Some(item);
        }
        for i in [(self.index + 1) % n, (self.index + n - 1) % n] {
            library.get(self.keys[i].clone());
        }
        if let Some(p) = &mut self.player {
            p.draw(f, images, &page, n > 1, &self.notice);
            return;
        }
        let rect = f.area();
        let body = Rect {
            height: rect.height.saturating_sub(1),
            ..rect
        };
        let source;
        let mut size = String::new();
        let lines = if self.show_source {
            source = rich::clean(key.source.as_deref().unwrap_or(&key.src))
                .lines()
                .map(|s| Line::from(s.to_owned()).fg(palette::TEAL))
                .collect::<Vec<_>>();
            Some(&source)
        } else if let Some(Art::Text(lines)) = self.asset.as_deref().map(|a| &a.art) {
            Some(&**lines)
        } else {
            None
        };
        if let Some(lines) = lines {
            let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16;
            self.x = self.x.min(width.saturating_sub(body.width));
            self.y = self.y.min((lines.len() as u16).saturating_sub(body.height));
            let pad = body.height.saturating_sub(lines.len() as u16) / 2;
            let xpad = body.width.saturating_sub(width) / 2;
            for (j, line) in lines
                .iter()
                .skip(self.y as usize)
                .take(body.height as usize)
                .enumerate()
            {
                f.render_widget(
                    ratatui::widgets::Paragraph::new(line.clone()).scroll((0, self.x)),
                    Rect::new(xpad, pad + j as u16, body.width - xpad, 1),
                );
            }
        } else if let Some(v) = &mut self.viewer {
            size = v.canvas(f, rect, images);
        } else {
            let msg = match &self.asset {
                None => "Loading…",
                Some(a) => match &a.art {
                    Art::Failed(s) => s,
                    _ => self.error.as_deref().unwrap_or(&key.src),
                },
            };
            f.render_widget(
                ratatui::widgets::Paragraph::new(rich::clean(msg))
                    .wrap(ratatui::widgets::Wrap { trim: false }),
                body,
            );
        }
        let name = match key.kind {
            Kind::Picture => "Image",
            Kind::Mermaid => "Mermaid",
            Kind::Table => "Table",
            Kind::Display | Kind::Inline => "Formula",
        };
        let mut line = Line::from(format!("{name}{page}  {size}  ").fg(palette::SAPPHIRE));
        if self.notice.is_empty() {
            let mut hints = Vec::new();
            if !size.is_empty() {
                hints.push("+/- zoom  0 fit  1 actual")
            }
            hints.push("hjkl pan");
            if key.kind != Kind::Picture {
                hints.push(if self.show_source {
                    "s preview"
                } else {
                    "s source"
                })
            }
            if n > 1 {
                hints.push("p/n switch")
            }
            hints.push(match key.kind {
                Kind::Picture => "y file  c path  Y view",
                Kind::Table => "c source",
                _ => "y/Y PNG  c source",
            });
            hints.push("q/m back");
            while hints.len() > 1 && hints.join("  ").len() + line.width() > usize::from(rect.width)
            {
                hints.remove(0);
            }
            if line.width() + 8 > usize::from(rect.width) {
                line = Line::default()
            }
            line.spans.extend(palette::hint_spans(&hints.join("  ")));
        } else {
            line.push_span(self.notice.clone().fg(palette::MINT))
        }
        f.render_widget(line, Rect::new(0, body.height, rect.width, 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Duration;

    #[test]
    fn posters_svg_and_typeset_content_report_exact_size_before_completion() {
        let dir = tempfile::tempdir().unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8">
            <circle cx="4" cy="4" r="4"/></svg>"#;
        fs::write(dir.path().join("sample.svg"), svg).unwrap();
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=s=320x120:d=0.2",
                    "-c:v",
                    "mpeg4"
                ])
                .arg(dir.path().join("video.mp4"))
                .status()
                .unwrap()
                .success()
        );
        for (src, kind) in [
            ("video.mp4", Kind::Picture),
            ("sample.svg", Kind::Picture),
            ("x^2", Kind::Inline),
            (r"\frac{a}{b}", Kind::Display),
            ("flowchart LR\nA --> B", Kind::Mermaid),
        ] {
            let key = Diagram::new(src.to_owned(), kind).key(dir.path());
            let reported = Cell::new(None);
            let item = load(&key, Mode::Kitty, &|w, h| reported.set(Some((w, h)))).unwrap();
            let Output::Png(_, w, h) = item.output else {
                panic!("expected PNG for {src}");
            };
            assert_eq!(reported.get(), Some((w, h)), "{src}");
            if src.ends_with(".mp4") {
                assert!(item.duration > 0);
            }
        }
    }

    #[test]
    fn measurements_outlive_textures_but_not_replaced_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.png");
        let mut lib = Library::new(Mode::Kitty);
        let item = || Diagram::new("local.png".to_string(), Kind::Picture);
        image::RgbImage::new(126, 34).save(&path).unwrap();
        let mut first = [item()];
        assert!(lib.fill(&mut first, dir.path()));
        assert_eq!(first[0].pixels(), Some((126, 34)));
        let done = lib.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(done, Reply::Ready(..)));
        lib.tx.send(done).unwrap();
        assert!(lib.poll());
        lib.cache.clear();
        lib.bytes = 0;
        assert_eq!(
            lib.sizes.peek(&first[0].key(dir.path())),
            Some(&Size::Pixels(126, 34))
        );
        image::RgbImage::new(52, 240).save(&path).unwrap();
        let mut next = [item()];
        assert!(lib.fill(&mut next, dir.path()));
        assert_eq!(next[0].pixels(), Some((52, 240)));
    }
}
