use super::{Choice, Find, bridge::Bridge, choice};
use crate::{palette::*, pty};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers as Mods};
use ratatui::{prelude::*, widgets::Clear};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{OFlags, fcntl_setfl},
};
use std::{
    borrow::Cow,
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
    task::Poll,
    thread,
    time::Duration,
};
use unicode_width::UnicodeWidthStr;

pub(super) fn grid(page: Rect) -> io::Result<Rect> {
    let height = ((u32::from(page.height) * 2 + 2) / 5) as u16;
    if page.width < 12 || height < 5 {
        return Err(io::Error::other("Enlarge the reading pane to search"));
    }
    Ok(Rect::new(
        page.x + 1,
        page.bottom() - height + 1,
        page.width - 2,
        height - 1,
    ))
}

fn compact_directory(path: &str, width: u16) -> Cow<'_, str> {
    let columns = usize::from(width);
    if path.width() <= columns {
        return path.into();
    }
    // Preserve the host or home prefix and the innermost folder first.
    let (root, dirs) = path.split_at(path.find('/').unwrap() + 1);
    let mut tail = dirs.split_inclusive('/').rev();
    let last = tail.next().unwrap_or_default();
    let Some(mut room) = columns.checked_sub(root.width() + 2 + last.width()) else {
        if root.width() + 2 > columns {
            return crate::clip(path.to_owned(), width, true).into();
        }
        let suffix = crate::clip(dirs.to_owned(), width - root.width() as u16, true);
        return format!("{root}{suffix}").into();
    };
    let mut left = root.len();
    let mut right = path.len() - last.len();
    let mut headroom = (columns * 2 / 5).saturating_sub(root.width()).min(room);
    for part in path[left..right].split_inclusive('/') {
        let w = part.width();
        if w > headroom {
            break;
        }
        left += part.len();
        headroom -= w;
        room -= w;
    }
    for part in tail {
        let Some(rest) = room.checked_sub(part.width()) else {
            break;
        };
        right -= part.len();
        room = rest;
    }
    format!("{}…/{}", &path[..left], &path[right..]).into()
}

pub struct Panel {
    action: Find,
    root: PathBuf,
    directory: String,
    child: Child,
    tty: File,
    screen: vt100::Parser,
    area: Rect,
    input: Vec<u8>,
    result: Vec<u8>,
    errors: mpsc::Receiver<io::Error>,
    _bridge: Option<Bridge>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Panel {
    pub(super) fn spawn(
        action: Find,
        mut cmd: Command,
        bridge: Option<Bridge>,
        area: Rect,
        root: PathBuf,
        feed: impl FnOnce(ChildStdin) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let (tty, slave) = pty::open(area.width, area.height)?;
        // fzf reads candidates and returns the choice on pipes. Only its UI uses /dev/tty.
        cmd.stderr(Stdio::from(slave))
            .env("TERM", "xterm-256color")
            .env_remove("LINES")
            .env_remove("COLUMNS")
            .env_remove("FZF_TTY");
        pty::control(&mut cmd, 2);
        let mut child = cmd
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("fzf: {e}")))?;
        let stdin = child.stdin.take().unwrap();
        let (tx, errors) = mpsc::channel();
        let panel = Self {
            action,
            directory: super::directory(&root),
            root,
            child,
            tty,
            area,
            errors,
            _bridge: bridge,
            input: vec![],
            result: vec![],
            screen: vt100::Parser::new(area.height, area.width, 0),
        };
        fcntl_setfl(panel.child.stdout.as_ref().unwrap(), OFlags::NONBLOCK)?;
        thread::spawn(move || {
            if let Err(e) = feed(stdin)
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                let _ = tx.send(e);
            }
        });
        Ok(panel)
    }

    pub fn key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(Mods::ALT) {
            self.input.push(27);
        }
        let s = match key.code {
            Char(c) if key.modifiers.contains(Mods::CONTROL) && c.is_ascii() => {
                self.input.push(c as u8 & 31);
                return;
            }
            Char(c) => {
                self.input
                    .extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                return;
            }
            Enter => "\r",
            Tab => "\t",
            BackTab => "\x1b[Z",
            Esc => "\x1b",
            Backspace => "\x7f",
            Delete => "\x1b[3~",
            Left => "\x1b[D",
            Right => "\x1b[C",
            Up => "\x1b[A",
            Down => "\x1b[B",
            Home => "\x1b[H",
            End => "\x1b[F",
            PageUp => "\x1b[5~",
            PageDown => "\x1b[6~",
            _ => return,
        };
        self.input.extend_from_slice(s.as_bytes());
    }
    pub fn paste(&mut self, text: &str) {
        self.input.extend_from_slice(b"\x1b[200~");
        self.input.extend_from_slice(text.as_bytes());
        self.input.extend_from_slice(b"\x1b[201~");
    }

    pub fn wait(&self, timeout: Duration) -> io::Result<()> {
        let stdin = io::stdin();
        let mut flags = PollFlags::IN;
        if !self.input.is_empty() {
            flags |= PollFlags::OUT;
        }
        let mut fds = [
            PollFd::new(&stdin, PollFlags::IN),
            PollFd::new(&self.tty, flags),
            PollFd::new(self.child.stdout.as_ref().unwrap(), PollFlags::IN),
        ];
        match poll(&mut fds, Some(&timeout.try_into().unwrap())) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn poll(&mut self, repaint: &mut bool) -> io::Result<Poll<Option<Choice>>> {
        if let Ok(e) = self.errors.try_recv() {
            return Err(e);
        }
        let mut chunk = [0; 16384];
        loop {
            match self.tty.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    self.screen.process(&chunk[..n]);
                    *repaint = true;
                }
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        || e.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) =>
                {
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        let status = self.child.try_wait()?;
        if let Err(e) = self
            .child
            .stdout
            .as_mut()
            .unwrap()
            .read_to_end(&mut self.result)
            && e.kind() != io::ErrorKind::WouldBlock
        {
            return Err(e);
        }
        if let Some(status) = status {
            if matches!(status.code(), Some(1 | 130)) {
                return Ok(Poll::Ready(None));
            }
            if let Ok(e) = self.errors.try_recv() {
                return Err(e);
            }
            if !status.success() {
                return Err(io::Error::other(format!(
                    "fzf exited with {status} · {}",
                    self.screen.screen().contents().trim()
                )));
            }
            return Ok(Poll::Ready(if self.result.is_empty() {
                None
            } else {
                Some(choice(self.action, &self.root, &self.result)?)
            }));
        }
        if !self.input.is_empty() {
            match self.tty.write(&self.input) {
                Ok(n) => {
                    self.input.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e),
            }
        }
        Ok(Poll::Pending)
    }

    pub fn cursor(&self) -> Option<Position> {
        let s = self.screen.screen();
        let (row, col) = s.cursor_position();
        (!s.hide_cursor() && col < self.area.width && row < self.area.height)
            .then(|| Position::new(self.area.x + col, self.area.y + row))
    }

    pub fn hint(&self) -> &'static str {
        match self.action {
            Find::Buffers => "↑/↓ move   Enter switch   Ctrl+U clear   Esc back",
            Find::Anchors => "↑/↓ move   Enter jump   Ctrl+U clear   Esc back",
            _ => "↑/↓ move   Enter open   Ctrl+U clear   Esc back",
        }
    }
    pub fn rect(&self) -> Rect {
        let area = self.area;
        Rect::new(area.x - 1, area.y - 1, area.width + 2, area.height + 1)
    }

    pub fn resize(&mut self, page: Rect) -> io::Result<()> {
        let area = grid(page)?;
        if self.area.as_size() != area.as_size() {
            pty::resize(&self.tty, area.width, area.height)?;
            self.screen.set_size(area.height, area.width);
        }
        self.area = area;
        Ok(())
    }

    pub fn draw(&self, f: &mut Frame, focused: bool) -> Rect {
        let pane = self.rect();
        f.render_widget(Clear, pane);
        let (title, key) = match self.action {
            Find::Files => ("Find files", "ff"),
            Find::Text => ("Live grep", "fl"),
            Find::Buffers => ("Buffers", "fb"),
            Find::Anchors => ("Jump to anchor", "fa"),
        };
        let head = Rect::new(pane.x, pane.y, pane.width, 1);
        f.render_widget("─".repeat(head.width.into()).fg(TABLE_RULE), head);
        f.render_widget(
            format!("   {title} ")
                .fg(if focused { AQUA } else { SUBTEXT0 })
                .bold(),
            Rect::new(head.x + 2, head.y, head.width - 2, 1),
        );
        if head.width >= 36 {
            f.render_widget(
                format!(" Space {key} ").fg(SUBTEXT0),
                Rect::new(head.right() - 12, head.y, 10, 1),
            );
        }
        let area = self.area;
        let buf = f.buffer_mut();
        pty::draw(self.screen.screen(), buf, area);
        // fzf reserves a blank header. Its preview can switch sides on resize.
        let end = (area.x..area.right())
            .find(|&x| buf[(x, area.y)].symbol() != " ")
            .unwrap_or(area.right());
        let width = end - area.x;
        if width > 1 {
            let prefix = if width >= 8 { "    " } else { "" };
            let path = compact_directory(&self.directory, width - prefix.width() as u16 - 1);
            let label = Line::from(vec![prefix.into(), path.into()])
                .fg(Color::from_u32(0x7dcfff))
                .bold();
            buf.set_line(area.x, area.y, &label, width);
        }
        pane
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_header_keeps_the_host_and_leaf_in_terminal_columns() {
        let path = "host:/mnt/storage/engineer/workspace/training/experiments/run_042/";
        assert_eq!(
            compact_directory(path, 51),
            "host:/mnt/storage/…/training/experiments/run_042/"
        );
        assert_eq!(compact_directory(path, 20), "host:/…/run_042/");
        assert_eq!(compact_directory(path, 80), path);
        let wide = "站点:/目录/工作区/项目/";
        assert_eq!(compact_directory(wide, 13), "站点:/…/项目/");
        for path in [wide, "host:/", "~/", "/", "~/one/two/e\u{301}宽目录/"] {
            for width in 1..=32 {
                assert!(compact_directory(path, width).width() <= width as usize);
            }
        }
    }
}
