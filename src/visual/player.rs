use crate::{
    graphics::{Mode, Placement},
    palette, progress,
    viewer::Viewer,
};
use ratatui::prelude::*;
use std::time::{Duration, Instant};

// tmux can discard entire batches of passthrough packets after accepting
// the write. A successful stdout flush therefore doesn't imply delivery.
#[derive(Default)]
struct FrameBudget {
    checked: Option<Instant>,
    hold_until: Option<Instant>,
    discarded: Option<u64>,
    max_side: Option<u32>,
}

impl FrameBudget {
    fn ready(&mut self, now: Instant, read_dropped: impl FnOnce() -> Option<u64>) -> bool {
        if self
            .checked
            .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(500))
        {
            self.checked = Some(now);
            if let Some(bytes) = read_dropped() {
                self.observe(bytes, now);
            }
        }
        self.hold_until.is_none_or(|until| now >= until)
    }

    fn observe(&mut self, bytes: u64, now: Instant) {
        if self
            .discarded
            .replace(bytes)
            .is_some_and(|last| bytes > last)
        {
            // tmux stays in discard mode under continuous output. Leave the
            // current frame up while the queue drains, without blocking input.
            self.hold_until = Some(now + Duration::from_millis(300));
            self.max_side = Some(self.max_side.map_or(320, |n| (n / 2).max(128)));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Motion {
    Gif,
    Video,
}

pub(super) fn motion(src: &str) -> Option<Motion> {
    let path = src.split(['?', '#']).next()?;
    let decoded = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    match decoded.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "gif" => Some(Motion::Gif),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "3gp" => Some(Motion::Video),
        _ => None,
    }
}

pub(super) fn time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}", s / 60, s % 60)
}

use super::library::Media;
use base64::{Engine, engine::general_purpose::STANDARD};
use crossterm::event::KeyCode;
use std::{
    io::{self, Read},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
};

// Never let an embedded playlist redirect FFmpeg to another file or URL.
fn decoder(cmd: &str) -> Command {
    let mut c = Command::new(cmd);
    c.stdin(Stdio::null()).stderr(Stdio::null()).args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "mov,matroska,webm,avi,gif,mpeg,mpegts,flv,asf,ogg",
    ]);
    c
}
pub(super) fn ffmpeg() -> Command {
    let mut c = decoder("ffmpeg");
    c.args(["-nostdin", "-threads", "2", "-filter_threads", "1"]);
    c
}
#[derive(Default)]
pub(super) struct Probe {
    pub duration: u64,
    pub poster: Option<(u32, u32)>,
}

fn poster(stream: &serde_json::Value) -> Option<(u32, u32)> {
    let mut w = u32::try_from(stream["width"].as_u64()?).ok()?;
    let mut h = u32::try_from(stream["height"].as_u64()?).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let rotation = stream["side_data_list"]
        .as_array()
        .and_then(|data| data.iter().find_map(|v| v["rotation"].as_i64()))
        .unwrap_or(0);
    if rotation.rem_euclid(180) == 90 {
        std::mem::swap(&mut w, &mut h);
    }
    if w > 1280 {
        h = (1280. * h as f64 / w as f64).round().max(1.) as u32;
        w = 1280;
    }
    Some((w, h))
}

pub(super) fn probe(file: &Path) -> Probe {
    let Some(data) = decoder("ffprobe")
        .args([
            "-select_streams",
            "V:0",
            "-show_entries",
            "stream=width,height:stream_side_data=rotation:format=duration",
            "-of",
            "json",
        ])
        .arg(file)
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
    else {
        return Probe::default();
    };
    Probe {
        duration: data["format"]["duration"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .map_or(0, |v| (v * 1000.) as u64),
        poster: poster(&data["streams"][0]),
    }
}
fn png(stream: &mut impl Read) -> io::Result<String> {
    let mut data = vec![0; 8];
    stream.read_exact(&mut data)?;
    loop {
        let mut header = [0; 8];
        stream.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        data.extend(header);
        let start = data.len();
        data.resize(start + size + 4, 0);
        stream.read_exact(&mut data[start..])?;
        if &header[4..] == b"IEND" {
            return Ok(STANDARD.encode(data));
        }
    }
}
struct Pipe {
    child: Child,
    frames: mpsc::Receiver<String>,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub(super) struct Player {
    file: Arc<Media>,
    mode: Mode,
    kind: Motion,
    paused: bool,
    ended: bool,
    position: u64,
    duration: u64,
    image: Option<Viewer>,
    budget: FrameBudget,
    error: Option<String>,
    pipe: Option<Pipe>,
    next: Instant,
    interval: Duration,
}
impl Player {
    pub fn new(file: Arc<Media>, kind: Motion, duration: u64, mode: Mode) -> io::Result<Self> {
        let fps = match mode {
            Mode::Kitty => 24,
            Mode::Tmux => 12,
            _ => 10,
        };
        let mut p = Self {
            file,
            kind,
            duration,
            mode,
            paused: false,
            ended: false,
            position: 0,
            image: None,
            budget: FrameBudget::default(),
            error: None,
            pipe: None,
            next: Instant::now(),
            interval: Duration::from_nanos(1_000_000_000 / fps),
        };
        p.start()?;
        Ok(p)
    }
    fn start(&mut self) -> io::Result<()> {
        self.pipe = None;
        let mut c = ffmpeg();
        if self.kind == Motion::Gif {
            c.args(["-stream_loop", "-1"]);
        }
        if self.position > 0 {
            c.arg("-ss")
                .arg(format!("{:.3}", self.position as f64 / 1000.));
        }
        let side = match self.mode {
            Mode::Kitty => 960,
            Mode::Tmux => 480,
            _ => 256,
        };
        let fps = (1. / self.interval.as_secs_f64()).round();
        let filter = format!(
            "fps={fps},scale='min(iw,{side})':'min(ih,{side})':force_original_aspect_ratio=decrease"
        );
        let child = c
            .arg("-i")
            .arg(&self.file.path)
            .args([
                "-an",
                "-vf",
                &filter,
                "-threads",
                "1",
                "-compression_level",
                "2",
                "-f",
                "image2pipe",
                "-c:v",
                "png",
                "-",
            ])
            .stdout(Stdio::piped());
        let mut child = child.spawn()?;
        let mut stream = child.stdout.take().unwrap();
        let (tx, frames) = mpsc::sync_channel(2);
        std::thread::spawn(move || {
            while let Ok(data) = png(&mut stream) {
                if tx.send(data).is_err() {
                    break;
                }
            }
        });
        self.pipe = Some(Pipe { child, frames });
        self.ended = false;
        self.error = None;
        self.next = Instant::now();
        Ok(())
    }
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        if self.paused || self.ended || now < self.next {
            return false;
        }
        let Some(pipe) = &self.pipe else { return false };
        let mut data = None;
        while self.next <= now {
            match pipe.frames.try_recv() {
                Ok(frame) => {
                    data = Some(frame);
                    self.position += self.interval.as_millis() as u64;
                    if self.kind == Motion::Gif && self.duration > 0 {
                        self.position %= self.duration
                    }
                    self.next += self.interval;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.next = now;
                    break;
                }
                Err(_) => {
                    if data.is_some() {
                        break;
                    }
                    self.ended = true;
                    if self.image.is_none() {
                        self.error = Some("Decode failed".into())
                    } else {
                        self.position = self.duration.max(self.position)
                    }
                    self.pipe = None;
                    return true;
                }
            }
        }
        let Some(frame) = data else { return false };
        if self.mode != Mode::Tmux || self.budget.ready(now, Mode::tmux_discarded) {
            self.image = Viewer::frame(frame, self.mode, self.budget.max_side);
        }
        true
    }
    pub fn frame(&self) -> Option<&Viewer> {
        self.image.as_ref()
    }
    pub fn key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Char(' ') if !self.ended => {
                self.paused = !self.paused;
                self.next = Instant::now();
                return;
            }
            KeyCode::Char(' ') => self.position = 0,
            KeyCode::Char('h') | KeyCode::Left if self.kind == Motion::Video => {
                self.position = self.position.saturating_sub(5000)
            }
            KeyCode::Char('l') | KeyCode::Right if self.kind == Motion::Video => {
                self.position = (self.position + 5000).min(self.duration.saturating_sub(100))
            }
            _ => return,
        }
        self.paused = false;
        if let Err(e) = self.start() {
            self.error = Some(e.to_string());
            self.ended = true
        }
    }
    pub fn draw(
        &mut self,
        f: &mut Frame,
        images: &mut Vec<Placement>,
        page: &str,
        switch: bool,
        notice: &str,
    ) {
        let r = f.area();
        if r.height < 5 || r.width < 4 {
            return;
        }
        let w = r.width as usize;
        let y = r.bottom() - 3;
        if let Some(image) = &mut self.image {
            image.canvas(f, Rect::new(0, 0, r.width, r.height - 2), images);
        } else if self.error.is_none() {
            f.render_widget(
                Line::from("Loading…".fg(palette::SUBTEXT0)).centered(),
                Rect::new(0, y / 2, r.width, 1),
            );
        }
        let video = self.kind == Motion::Video;
        let title = if video { "Video" } else { "GIF" };
        let state = if self.ended {
            " · Ended"
        } else if self.paused {
            " · Paused"
        } else {
            ""
        };
        let right = if self.duration > 0 {
            format!(
                "{}% {}/{}",
                self.position.min(self.duration) * 100 / self.duration,
                time(self.position),
                time(self.duration)
            )
        } else {
            time(self.position)
        };
        let left = self
            .error
            .clone()
            .unwrap_or_else(|| format!("{title}{page}{state}"));
        let gap = w.saturating_sub(left.chars().count() + right.len());
        let color = if self.error.is_some() {
            palette::CORAL
        } else {
            palette::SUBTEXT0
        };
        let info = Line::from(vec![
            left.fg(color),
            " ".repeat(gap).into(),
            right.fg(palette::SKY),
        ]);
        f.render_widget(info, Rect::new(0, y, r.width, 1));
        f.render_widget(
            progress::bar(w, self.position, self.duration.max(1), palette::SAPPHIRE),
            Rect::new(0, y + 1, r.width, 1),
        );
        if !notice.is_empty() {
            f.render_widget(
                Line::from(notice.fg(palette::MINT)),
                Rect::new(0, y + 2, r.width, 1),
            );
            return;
        }
        let toggle = if self.ended || self.error.is_some() {
            "replay"
        } else if self.paused {
            "play"
        } else {
            "pause"
        };
        let seek = if video { "h/l ±5s  " } else { "" };
        let cycle = if switch { "p/n switch  " } else { "" };
        let mut keys = format!("Space {toggle}  {seek}y file  c path  Y frame  {cycle}q/m back");
        if keys.chars().count() > w {
            keys = format!(
                "Space  {}y/c/Y  {}q/m",
                if video { "h/l  " } else { "" },
                if switch { "p/n  " } else { "" }
            );
        }
        f.render_widget(
            Line::from(palette::hint_spans(&keys)),
            Rect::new(0, y + 2, r.width, 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn poster_follows_autorotate_before_ffmpeg_width_limit() {
        assert_eq!(
            poster(&json!({"width": 1920, "height": 1080})),
            Some((1280, 720))
        );
        for angle in [-90, 90, 270] {
            assert_eq!(
                poster(
                    &json!({"width": 1920, "height": 1080,"side_data_list":[{"rotation":angle}]})
                ),
                Some((1080, 1920))
            );
        }
        assert_eq!(poster(&json!({"width": 0, "height": 100})), None);
    }
}
