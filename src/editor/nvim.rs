// The embedded UI grid is scoped to a single Markdown block. Neovim owns all
// editing state, including the undo graph, registers, visual modes and motions.
use crate::{doc::Change, palette};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers as Mods};
use ratatui::{prelude::*, widgets::Clear};
use rmpv::Value as V;
use rustix::event::{PollFd, PollFlags, poll};
use std::{
    collections::HashMap,
    io::{self, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

fn num(x: &V) -> u16 {
    x.as_u64().unwrap_or(0) as u16
}
fn arr(x: &V) -> &[V] {
    x.as_array().map_or(&[], Vec::as_slice)
}
fn style(v: &V) -> Style {
    let mut s = Style::default();
    if let Some(rgb) = v["foreground"].as_u64() {
        s = s.fg(Color::from_u32(rgb as u32))
    }
    if let Some(rgb) = v["background"].as_u64() {
        s = s.bg(Color::from_u32(rgb as u32))
    }
    for (key, modifier) in [
        ("bold", ratatui::style::Modifier::BOLD),
        ("italic", ratatui::style::Modifier::ITALIC),
        ("reverse", ratatui::style::Modifier::REVERSED),
        ("underline", ratatui::style::Modifier::UNDERLINED),
        ("strikethrough", ratatui::style::Modifier::CROSSED_OUT),
    ] {
        if v[key].as_bool() == Some(true) {
            s = s.add_modifier(modifier)
        }
    }
    s
}
use super::Update;
pub struct Nvim {
    child: Child,
    stdin: ChildStdin,
    stdout: io::BufReader<ChildStdout>,
    pending: Vec<u8>,
    sent: usize,
    prepared: Option<Change>,
    epoch: u64,
    pub mode: String,
    ready: bool,
    queued: Vec<(&'static str, Vec<V>)>,
    pub change: Option<Change>,
    grid: Buffer,
    damage: std::ops::Range<u16>,
    pub mode_changed: bool,
    size: (u16, u16),
    cursor: (u16, u16),
    styles: HashMap<u16, Style>,
}
impl Drop for Nvim {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Nvim {
    pub fn new(width: u16, height: u16) -> io::Result<Self> {
        let mut child = Command::new("nvim")
            .args(["--embed", "-u", "NONE", "-n", "-i", "NONE", "--noplugin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = io::BufReader::new(child.stdout.take().unwrap());
        let stdin = child.stdin.take().unwrap();
        // A large paste and a redraw can fill opposite pipes simultaneously.
        rustix::fs::fcntl_setfl(&stdin, rustix::fs::OFlags::NONBLOCK)?;
        let mut ui = Self {
            child,
            stdin,
            stdout,
            pending: Vec::new(),
            sent: 0,
            prepared: None,
            epoch: 0,
            grid: Buffer::empty(Rect::default()),
            damage: 0..0,
            mode_changed: false,
            cursor: (0, 0),
            size: (width, height),
            mode: String::new(),
            ready: false,
            queued: vec![],
            styles: HashMap::new(),
            change: None,
        };
        ui.send(
            "nvim_ui_attach",
            vec![
                width.into(),
                height.into(),
                V::Map(vec![
                    ("rgb".into(), true.into()),
                    ("ext_linegrid".into(), true.into()),
                ]),
            ],
        )?;
        Ok(ui)
    }
    fn send(&mut self, method: &str, args: Vec<V>) -> io::Result<()> {
        let msg = if method == "nvim_input" {
            V::Array(vec![2.into(), method.into(), V::Array(args)])
        } else {
            V::Array(vec![0.into(), 1.into(), method.into(), V::Array(args)])
        };
        self.write(&msg)
    }
    fn write(&mut self, msg: &V) -> io::Result<()> {
        rmpv::encode::write_value(&mut self.pending, msg).map_err(io::Error::other)?;
        self.drain()
    }
    fn drain(&mut self) -> io::Result<()> {
        while self.sent < self.pending.len() {
            match self.stdin.write(&self.pending[self.sent..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.sent += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        self.sent = 0;
        self.pending.clear();
        Ok(())
    }
    fn receive(&mut self) -> io::Result<Option<V>> {
        if self.stdout.buffer().is_empty() {
            let mut read = [PollFd::new(self.stdout.get_ref(), PollFlags::IN)];
            if poll(&mut read, Some(&Default::default()))? == 0 {
                return Ok(None);
            }
        }
        rmpv::decode::read_value(&mut self.stdout)
            .map(Some)
            .map_err(io::Error::other)
    }
    pub fn wait(&self, timeout: std::time::Duration) -> io::Result<()> {
        let stdin = io::stdin();
        let mut fds = [
            PollFd::new(&stdin, PollFlags::IN),
            PollFd::new(self.stdout.get_ref(), PollFlags::IN),
            PollFd::new(
                &self.stdin,
                if self.pending.is_empty() {
                    PollFlags::empty()
                } else {
                    PollFlags::OUT
                },
            ),
        ];
        match poll(&mut fds, Some(&timeout.try_into().unwrap())) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn prepare(&mut self, change: Change) -> io::Result<()> {
        if self
            .prepared
            .as_ref()
            .is_some_and(|c| c.same_buffer(&change))
        {
            return Ok(());
        }
        self.epoch += 1;
        let lines = change
            .source()
            .split('\n')
            .map(|s| s.trim_end_matches('\r').into())
            .collect();
        self.send(
            "nvim_exec_lua",
            vec![
                if self.epoch == 1 {
                    include_str!("../block.lua")
                } else {
                    "ptv_open(...)"
                }
                .into(),
                V::Array(vec![V::Array(lines), self.epoch.into()]),
            ],
        )?;
        self.mode.clear();
        self.ready = false;
        self.prepared = Some(change);
        Ok(())
    }
    pub fn edit(&mut self, change: Change) -> io::Result<()> {
        self.prepare(change)?;
        self.change = self.prepared.take();
        Ok(())
    }
    // Queued input belongs to the newly installed buffer only.
    fn dispatch(&mut self, method: &'static str, args: Vec<V>) -> io::Result<()> {
        if self.ready {
            return self.send(method, args);
        }
        self.queued.push((method, args));
        Ok(())
    }
    fn input(&mut self, keys: &str) -> io::Result<()> {
        self.dispatch("nvim_input", vec![keys.into()])
    }
    pub fn key(&mut self, k: KeyEvent) -> io::Result<()> {
        let mut mods = String::new();
        if k.modifiers.contains(Mods::CONTROL) {
            mods.push_str("C-")
        }
        if k.modifiers.contains(Mods::ALT) {
            mods.push_str("M-")
        }
        if k.modifiers.contains(Mods::SHIFT) && !matches!(k.code, Char(_) | BackTab) {
            mods.push_str("S-")
        }
        let name = match k.code {
            Char('<') => "LT".to_owned(),
            Char(c) if mods.is_empty() => return self.input(&c.to_string()),
            Char(c) => c.to_string(),
            F(n) => format!("F{n}"),
            code => match code {
                Esc => "Esc",
                Enter => "CR",
                Tab => "Tab",
                BackTab => "S-Tab",
                Backspace => "BS",
                Delete => "Del",
                Insert => "Insert",
                Home => "Home",
                End => "End",
                Up => "Up",
                Down => "Down",
                Left => "Left",
                Right => "Right",
                PageUp => "PageUp",
                PageDown => "PageDown",
                _ => return Ok(()),
            }
            .to_string(),
        };
        self.input(&format!("<{mods}{name}>"))
    }
    pub fn paste(&mut self, s: &str) -> io::Result<()> {
        self.dispatch(
            "nvim_exec_lua",
            vec![
                "ptv_j=nil; return vim.api.nvim_paste(...,true,-1)".into(),
                V::Array(vec![s.into()]),
            ],
        )
    }
    pub fn resize(&mut self, w: u16, h: u16) -> io::Result<()> {
        if self.size != (w, h) {
            self.size = (w, h);
            self.send("nvim_ui_try_resize", vec![w.into(), h.into()])?
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Vec<Update> {
        let mut effects = vec![];
        if self.drain().is_err() {
            return vec![Update::Closed];
        }
        loop {
            let v = match self.receive() {
                Ok(Some(v)) => v,
                Ok(None) => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    effects.push(Update::Closed);
                    break;
                }
            };
            if v[0].as_u64() == Some(1) && !v[2].is_nil() {
                effects.push(Update::Notice(v[2].to_string()));
                continue;
            }
            if v[0].as_u64() == Some(0) && v[2].as_str() == Some("ptv.edit") {
                let args = &v[3];
                let result = self.commit(&args[0]);
                let reply = match result {
                    Ok(saved) => {
                        let leave = args[1].as_bool() == Some(true);
                        if leave {
                            self.change = None;
                        }
                        effects.push(Update::Saved(saved, leave));
                        if let Some(action) = args[2].as_str().filter(|s| !s.is_empty()) {
                            effects.push(Update::Action(action.to_owned()))
                        }
                        // RPC nil becomes vim.NIL, which is truthy in Lua.
                        V::Boolean(false)
                    }
                    Err(e) => {
                        effects.push(Update::Notice(e.to_string()));
                        V::from(e.to_string())
                    }
                };
                let response = V::Array(vec![1.into(), v[1].clone(), V::Nil, reply]);
                if self.write(&response).is_err() {
                    effects.push(Update::Closed);
                    break;
                }
                continue;
            }
            match v[1].as_str() {
                Some("redraw") => {
                    for event in arr(&v[2]) {
                        for args in arr(event).iter().skip(1) {
                            self.redraw(event[0].as_str().unwrap_or(""), args)
                        }
                    }
                    if self.ready && self.change.is_some() {
                        effects.push(Update::Paint)
                    }
                }
                Some("ptv.ready") if v[2][0].as_u64() == Some(self.epoch) => {
                    self.mode = "normal".into();
                    self.mode_changed = true;
                    self.damage = 0..self.size.1;
                    self.ready = true;
                    if self.change.is_some() {
                        effects.push(Update::Paint)
                    }
                    for (method, args) in std::mem::take(&mut self.queued) {
                        if self.send(method, args).is_err() {
                            effects.push(Update::Closed);
                            return effects;
                        }
                    }
                }
                Some("ptv.read") => effects.push(Update::Read),
                Some("ptv.yank") => {
                    effects.push(Update::Yank(v[2][0].as_str().unwrap_or("").to_string()))
                }
                _ => (),
            }
        }
        effects
    }
    fn commit(&mut self, values: &V) -> io::Result<Option<crate::doc::Edit>> {
        let change = self
            .change
            .as_mut()
            .ok_or_else(|| io::Error::other("Block closed"))?;
        let lines: Option<Vec<String>> = arr(values)
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect();
        change.save(&lines.ok_or_else(|| io::Error::other("Invalid UTF-8 in block"))?)
    }
    fn mark(&mut self, y: u16) {
        if self.damage.is_empty() {
            self.damage = y..y + 1;
        } else {
            self.damage.start = self.damage.start.min(y);
            self.damage.end = self.damage.end.max(y + 1);
        }
    }
    fn redraw(&mut self, name: &str, a: &V) {
        match name {
            "mode_change" => {
                self.mode = a[0].as_str().unwrap_or("normal").to_owned();
                self.mode_changed = true;
            }
            "hl_attr_define" => {
                self.styles.insert(num(&a[0]), style(&a[1]));
            }
            "grid_resize" => {
                self.grid = Buffer::empty(Rect::new(0, 0, num(&a[1]), num(&a[2])));
                self.damage = 0..self.size.1;
            }
            "grid_clear" => {
                self.grid.reset();
                self.damage = 0..self.size.1;
            }
            "grid_cursor_goto" => {
                let pos = (num(&a[2]), num(&a[1]));
                if pos != self.cursor {
                    self.mark(self.cursor.1);
                    self.mark(pos.1);
                    self.cursor = pos;
                }
            }
            "grid_line" => {
                let (mut x, y) = (num(&a[2]), num(&a[1]));
                self.mark(y);
                let mut hl = 0;
                for part in arr(&a[3]) {
                    if !part[1].is_nil() {
                        hl = num(&part[1])
                    }
                    for _ in 0..num(&part[2]).max(1) {
                        if let Some(c) = self.grid.cell_mut((x, y)) {
                            c.reset();
                            if let Some(text) = part[0].as_str().filter(|s| !s.is_empty()) {
                                c.set_symbol(text);
                            }
                            if let Some(s) = self.styles.get(&hl) {
                                c.set_style(*s);
                            }
                        }
                        x += 1;
                    }
                }
            }
            "grid_scroll" => {
                let (t, b, l, r) = (num(&a[1]), num(&a[2]), num(&a[3]), num(&a[4]));
                self.mark(t);
                self.mark(b - 1);
                let delta = a[5].as_i64().unwrap_or(0) as i32;
                for i in 0..b - t {
                    let y = if delta > 0 { t + i } else { b - i - 1 };
                    let from = y as i32 + delta;
                    if (t as i32..b as i32).contains(&from) {
                        for x in l..r {
                            self.grid[(x, y)] = self.grid[(x, from as u16)].clone()
                        }
                    }
                }
            }
            _ => (),
        }
    }
    pub fn draw(&mut self, f: &mut Frame, r: Rect, full: bool) -> Rect {
        self.mode_changed = false;
        let rows = if full {
            0..r.height
        } else {
            self.damage.clone()
        };
        self.damage = 0..0;
        if !self.ready {
            f.render_widget(Clear, r);
            if let Some(c) = &self.change {
                f.render_widget(
                    ratatui::widgets::Paragraph::new(crate::rich::clean(c.source())),
                    r,
                );
            }
            return r;
        }
        let end = rows.end.min(r.height);
        if rows.start >= end {
            return Rect::default();
        }
        let area = Rect::new(r.x, r.y + rows.start, r.width, end - rows.start);
        if r.width > self.grid.area.width || end > self.grid.area.height {
            f.render_widget(Clear, area);
        }
        let w = usize::from(r.width.min(self.grid.area.width));
        let buf = f.buffer_mut();
        for y in rows.start..end.min(self.grid.area.height) {
            let start = buf.index_of(r.x, r.y + y);
            let src = self.grid.index_of(0, y);
            buf.content[start..start + w].clone_from_slice(&self.grid.content[src..src + w]);
        }
        if self.cursor.0 < r.width && self.cursor.1 < end && self.cursor.1 >= rows.start {
            f.buffer_mut()[(r.x + self.cursor.0, r.y + self.cursor.1)]
                .set_bg(palette::MINT)
                .set_fg(Color::Black);
        }
        area
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    #[test]
    fn embedded_grid_visual_modes_and_reuse() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("测试.md");
        fs::write(&path, "# Head\r\n\r\nabc\r\ndef\r\n").unwrap();
        let mut vim = Nvim::new(54, 8).unwrap();
        for i in 0..2 {
            let doc = crate::doc::Doc::load(path.clone()).unwrap();
            vim.edit(Change::new(&doc, 1)).unwrap();
            let start = Instant::now();
            let mut typed = false;
            let mut copies = vec![];
            'wait: loop {
                for e in vim.poll() {
                    match e {
                        Update::Saved(_, true) => break 'wait,
                        Update::Yank(s) => copies.push(s),
                        Update::Notice(e) => panic!("{e}"),
                        Update::Closed => panic!("lost nvim"),
                        _ => (),
                    }
                }
                if !typed && vim.mode == "normal" && vim.ready {
                    assert!(vim.grid.content.iter().any(|c| c.symbol() == "b"));
                    vim.input(if i == 0 {
                        "0vly0Vy0<C-v>jy0i甲<Esc><Esc>"
                    } else {
                        "ui乙<Esc>:w<CR>q"
                    })
                    .unwrap();
                    typed = true;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "iteration {i} mode {} typed {typed} copies {copies:?} grid {:?}",
                    vim.mode,
                    vim.grid
                        .content
                        .iter()
                        .map(|c| c.symbol())
                        .collect::<String>()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            if i == 0 {
                assert_eq!(copies, ["ab", "abc\n", "a\nd"])
            }
        }
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "# Head\r\n\r\n乙甲abc\r\ndef\r\n"
        );
    }
}
