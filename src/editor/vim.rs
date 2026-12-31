use super::{Change, Update};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers as Mods};
use ratatui::style::Modifier;
use ratatui::{
    prelude::*,
    widgets::{Clear, Paragraph},
};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{self, CWD, Mode, OFlags},
    process,
    pty::{self, OpenptFlags},
    termios::{Winsize, tcsetwinsize},
};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    process::{Child, Command, Stdio},
    time::Duration,
};
use tempfile::TempDir;

pub struct Vim {
    child: Child,
    dir: TempDir,
    tty: File,
    events: File,
    messages: Vec<u8>,
    reply: Option<&'static [u8]>,
    terminal: vt100::Parser,
    size: (u16, u16),
    initialized: bool,
    epoch: u64,
    ready: bool,
    input: Vec<u8>,
    prepared: Option<Change>,
    pub change: Option<Change>,
    pub mode: String,
    pub mode_changed: bool,
}

fn size(w: u16, h: u16) -> Winsize {
    Winsize {
        ws_row: h,
        ws_col: w,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}
impl Drop for Vim {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Vim {
    pub fn new(w: u16, h: u16) -> io::Result<Self> {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let script = dir.path().join("block.vim");
        std::fs::write(
            &script,
            concat!(include_str!("block.vim"), "\n", include_str!("tide.vim")),
        )?;
        for name in ["events", "reply"] {
            fs::mkfifoat(CWD, dir.path().join(name), Mode::RUSR | Mode::WUSR)?;
        }
        let events = File::from(fs::open(
            dir.path().join("events"),
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let tty = File::from(pty::openpt(flags)?);
        pty::grantpt(&tty)?;
        pty::unlockpt(&tty)?;
        let slave = pty::ioctl_tiocgptpeer(&tty, flags)?;
        tcsetwinsize(&tty, size(w, h))?;
        fs::fcntl_setfl(&tty, OFlags::NONBLOCK)?;
        let mut command = Command::new("vim");
        command
            .args([
                "-N",
                "-X",
                "-u",
                "NONE",
                "-i",
                "NONE",
                "-n",
                "--noplugin",
                "-S",
            ])
            .arg(script)
            .env("PTV_BLOCK_DIR", dir.path())
            .env("TERM", "xterm-256color")
            .env_remove("LINES")
            .env_remove("COLUMNS")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        // Only async-signal-safe operations between fork and exec. fd 0 now
        // refers to the private slave, not ptv's own controlling terminal.
        unsafe {
            command.pre_exec(|| {
                process::setsid()?;
                process::ioctl_tiocsctty(std::os::fd::BorrowedFd::borrow_raw(0))?;
                Ok(())
            });
        }
        Ok(Self {
            child: command.spawn()?,
            dir,
            tty,
            events,
            messages: Vec::new(),
            reply: None,
            terminal: vt100::Parser::new(h, w, 0),
            size: (w, h),
            initialized: false,
            epoch: 0,
            ready: false,
            input: Vec::new(),
            prepared: None,
            change: None,
            mode: String::new(),
            mode_changed: false,
        })
    }
    pub fn load(&mut self, change: Change, preload: bool) -> io::Result<()> {
        if !self
            .prepared
            .as_ref()
            .is_some_and(|c| c.same_buffer(&change))
        {
            let next = self.epoch + 1;
            std::fs::write(
                self.dir.path().join(next.to_string()),
                format!(
                    "{}\n{}",
                    change.syntax(),
                    change.source().replace("\r\n", "\n")
                ),
            )?;
            self.epoch = next;
            self.ready = false;
            self.mode.clear();
            self.prepared = Some(change);
            self.send(b"\x1b[24~")?;
        }
        if !preload {
            self.change = self.prepared.take();
        }
        Ok(())
    }
    pub fn resize(&mut self, w: u16, h: u16) -> io::Result<()> {
        if self.size != (w, h) {
            tcsetwinsize(&self.tty, size(w, h))?;
            self.terminal.set_size(h, w);
            self.size = (w, h);
        }
        Ok(())
    }
    fn drain(&mut self) -> io::Result<()> {
        if self.initialized && !self.input.is_empty() {
            match self.tty.write(&self.input) {
                Ok(n) => {
                    self.input.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e),
            }
        }
        if let Some(reply) = self.reply {
            // Vim opens its reader immediately after publishing a save.
            // Do not block the UI if the process exits between those calls.
            match fs::open(
                self.dir.path().join("reply"),
                OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => {
                    File::from(fd).write_all(reply)?;
                    self.reply = None;
                }
                Err(rustix::io::Errno::NXIO) => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
    fn send(&mut self, keys: &[u8]) -> io::Result<()> {
        self.input.extend_from_slice(keys);
        self.drain()
    }
    pub fn paste(&mut self, s: &str) -> io::Result<()> {
        self.send(format!("\x1b[200~{s}\x1b[201~").as_bytes())
    }
    pub fn key(&mut self, key: KeyEvent) -> io::Result<()> {
        let ctrl = key.modifiers.contains(Mods::CONTROL);
        let alt = key.modifiers.contains(Mods::ALT);
        let bytes = match key.code {
            Char('e') if ctrl => "\x1b[23~e",
            Char(c @ ('h' | 'j' | 'k' | 'l')) if alt => {
                return self.send(format!("\x1b[23~{c}").as_bytes());
            }
            Char(c) if ctrl && c.is_ascii() => return self.send(&[(c as u8) & 31]),
            Char(c) if alt => return self.send(format!("\x1b{c}").as_bytes()),
            Char(c) => return self.send(c.encode_utf8(&mut [0; 4]).as_bytes()),
            // F10 carries a standalone Esc, F11 a ptv action and F12 a new block.
            Esc => "\x1b[21~",
            Enter => "\r",
            Tab => "\t",
            BackTab => "\x1b[Z",
            Backspace => "\x7f",
            Up => "\x1bOA",
            Down => "\x1bOB",
            Left => "\x1bOD",
            Right => "\x1bOC",
            Home => "\x1bOH",
            End => "\x1bOF",
            Delete => "\x1b[3~",
            Insert => "\x1b[2~",
            PageUp => "\x1b[5~",
            PageDown => "\x1b[6~",
            _ => return Ok(()),
        };
        self.send(bytes.as_bytes())
    }
    pub fn wait(&self, timeout: Duration) -> io::Result<()> {
        let stdin = io::stdin();
        let mut flags = PollFlags::IN;
        if self.initialized && !self.input.is_empty() {
            flags |= PollFlags::OUT;
        }
        let mut fds = [
            PollFd::new(&stdin, PollFlags::IN),
            PollFd::new(&self.tty, flags),
            PollFd::new(&self.events, PollFlags::IN),
        ];
        let timeout = if self.reply.is_some() {
            Duration::from_millis(1)
        } else {
            timeout
        };
        match poll(&mut fds, Some(&timeout.try_into().unwrap())) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    fn event(&mut self, v: Value, out: &mut Vec<Update>) {
        match v[0].as_str() {
            Some("init") => self.initialized = true,
            Some("ready") if v[1].as_u64() == Some(self.epoch) => {
                self.ready = true;
                self.mode = "normal".into();
                self.mode_changed = true;
            }
            Some("mode") => {
                self.mode = v[1].as_str().unwrap_or_default().to_owned();
                self.mode_changed = true;
            }
            Some("save") => {
                let result = self
                    .change
                    .as_mut()
                    .ok_or_else(|| io::Error::other("Block closed"))
                    .and_then(|c| {
                        let lines: Vec<String> = serde_json::from_value(v[3].clone())?;
                        c.save(&lines)
                    });
                self.reply = Some(match result {
                    Ok(saved) => {
                        let leave = v[1] == 1;
                        if leave {
                            self.change = None;
                        }
                        out.push(Update::Saved(saved, leave));
                        if let Some(action) = v[2].as_str().filter(|s| !s.is_empty()) {
                            out.push(Update::Action(action.into()))
                        }
                        b"ok\n"
                    }
                    Err(e) => {
                        out.push(Update::Notice(e.to_string()));
                        b"fail\n"
                    }
                });
            }
            Some("read") => out.push(Update::Read),
            Some("yank") => out.push(Update::Yank(v[1].as_str().unwrap_or_default().into())),
            _ => (),
        }
    }
    pub fn poll(&mut self) -> Vec<Update> {
        let mut updates = Vec::new();
        let mut buf = [0; 16384];
        let mut painted = false;
        while let Ok(n @ 1..) = self.tty.read(&mut buf) {
            self.terminal.process(&buf[..n]);
            painted = true;
        }
        while let Ok(n @ 1..) = self.events.read(&mut buf) {
            self.messages.extend_from_slice(&buf[..n]);
        }
        if let Some(end) = self.messages.iter().rposition(|b| *b == b'\n') {
            let tail = self.messages.split_off(end + 1);
            let lines = std::mem::replace(&mut self.messages, tail);
            for line in lines.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
                match serde_json::from_slice(line) {
                    Ok(v) => self.event(v, &mut updates),
                    Err(e) => updates.push(Update::Notice(e.to_string())),
                }
            }
        }
        if self.change.is_some() && self.ready && (painted || self.mode_changed) {
            updates.push(Update::Paint)
        }
        if self.drain().is_err() || self.child.try_wait().ok().flatten().is_some() {
            updates.push(Update::Closed)
        }
        updates
    }
    pub fn cursor(&self) -> Option<(u16, u16)> {
        let screen = self.terminal.screen();
        let (row, col) = screen.cursor_position();
        (self.ready && !screen.hide_cursor()).then_some((col, row))
    }
    pub fn draw(&mut self, f: &mut Frame, r: Rect) -> Rect {
        self.mode_changed = false;
        f.render_widget(Clear, r);
        if !self.ready {
            if let Some(c) = &self.change {
                f.render_widget(Paragraph::new(crate::rich::clean(c.source())), r);
            }
            return r;
        }
        let screen = self.terminal.screen();
        for y in 0..r.height {
            for x in 0..r.width {
                let Some(cell) = screen.cell(y, x) else {
                    continue;
                };
                let dest = &mut f.buffer_mut()[(r.x + x, r.y + y)];
                if cell.has_contents() {
                    dest.set_symbol(&cell.contents());
                }
                dest.set_fg(color(cell.fgcolor()))
                    .set_bg(color(cell.bgcolor()));
                for (on, m) in [
                    (cell.bold(), Modifier::BOLD),
                    (cell.italic(), Modifier::ITALIC),
                    (cell.underline(), Modifier::UNDERLINED),
                    (cell.inverse(), Modifier::REVERSED),
                ] {
                    if on {
                        dest.modifier.insert(m);
                    }
                }
            }
        }
        r
    }
}
fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}
