use super::*;
use crate::{clip, palette::*, rich};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear, Paragraph},
};

#[derive(Clone, Default, PartialEq)]
enum Key {
    #[default]
    All,
    Host(String),
    Window(String, u64),
}
#[derive(Default)]
pub(super) struct Nav {
    pub focus: bool,
    closed: bool,
    expanded: HashSet<String>,
    key: Key,
    map: Option<usize>,
}
impl Nav {
    pub(super) fn select_host(&mut self, id: String) {
        self.focus = true;
        self.closed = false;
        self.expanded.insert(id.clone());
        self.key = Key::Host(id);
    }
    pub fn activate(&mut self, id: &str, n: u64) {
        self.key = Key::Window(id.to_owned(), n);
        self.closed = false;
        self.expanded.insert(id.into());
    }
}
pub enum Command {
    Disconnect(String),
    New(String),
    Rename(String, Option<u64>),
    Delete(String, u64),
}
impl Command {
    pub fn label(&self) -> String {
        match self {
            Self::Disconnect(a) => format!("Disconnect {a}?  y/N"),
            Self::New(_) => "New window · directory".into(),
            Self::Rename(_, None) => "Host name · empty resets".into(),
            Self::Rename(_, Some(_)) => "Window name · empty resets".into(),
            Self::Delete(_, n) => format!("Remove window {n} · keep files?  y/N"),
        }
    }
}
impl Sidebar {
    fn rows(&self) -> Vec<Key> {
        let mut rows = vec![Key::All];
        if !self.nav.closed {
            for n in &self.catalog.nodes {
                rows.push(Key::Host(n.id.clone()));
                if self.nav.expanded.contains(&n.id)
                    && let Some(wins) = &n.windows
                {
                    rows.extend(wins.iter().map(|w| Key::Window(n.id.clone(), w.number)))
                }
            }
        }
        rows
    }
    fn cursor(&self, rows: &[Key]) -> usize {
        rows.iter()
            .position(|key| *key == self.nav.key)
            .or_else(|| {
                if let Key::Window(id, _) = &self.nav.key {
                    rows.iter().position(|key| *key == Key::Host(id.clone()))
                } else {
                    None
                }
            })
            .unwrap_or(0)
    }
    fn draw(&self, f: &mut Frame, r: Rect, focus: bool) -> Rect {
        let rows = self.rows();
        let limit = (r.height / 2) as usize;
        let count = (rows.len() - 1).min(limit);
        let start = self
            .cursor(&rows)
            .saturating_sub(count.div_ceil(2))
            .min(rows.len() - 1 - count);
        let mark = |open| if open { "⏷" } else { "⏵" };
        for (idx, key) in std::iter::once((0, &rows[0]))
            .chain(rows.iter().enumerate().skip(start + 1).take(count))
        {
            let selected = focus && idx == self.cursor(&rows);
            let y = if idx == 0 { 0 } else { idx - start } as u16;
            let area = Rect::new(r.x, y, r.width, 1);
            let (prefix, text, mut hint, color) = match key {
                Key::All => (
                    format!(" {} 󰖟  ", mark(!self.nav.closed)),
                    "Hosts".to_string(),
                    format!(
                        "{} online",
                        self.catalog.nodes.iter().filter(|n| n.online).count()
                    ),
                    AQUA,
                ),
                Key::Host(id) => {
                    let n = self.catalog.node(id).unwrap();
                    let local = id == &self.catalog.local;
                    let glyph = if local { "󰍹" } else { "󰒋" };
                    let badge = if local {
                        "Local"
                    } else if !n.online {
                        " Offline"
                    } else if n.windows.is_none() {
                        " Online"
                    } else {
                        "● Online"
                    };
                    (
                        format!(
                            " {} {glyph}  ",
                            mark(self.nav.expanded.contains(id) && n.windows.is_some())
                        ),
                        n.name.clone(),
                        badge.to_string(),
                        if !n.online {
                            OVERLAY1
                        } else if self.id == *id {
                            MINT
                        } else {
                            SAPPHIRE
                        },
                    )
                }
                Key::Window(id, num) => {
                    let wins = self.catalog.node(id).unwrap().windows.as_ref().unwrap();
                    let w = wins.iter().find(|w| w.number == *num).unwrap();
                    let active = self.id == *id && self.window.number == *num;
                    let edge = if wins.last() == Some(w) { "└" } else { "├" };
                    let label = if w.name.is_empty() {
                        &w.folder
                    } else {
                        &w.name
                    };
                    (
                        format!("{}  {edge}─ 󰖲 {num}  ", if active { "▎" } else { " " }),
                        label.clone(),
                        format!("{} tab{}", w.count, if w.count == 1 { "" } else { "s" }),
                        if active { MINT } else { TEXT },
                    )
                }
            };
            let available = r
                .width
                .saturating_sub(Line::from(prefix.as_str()).width() as u16);
            if available < 12 {
                hint.clear()
            }
            let h = Line::from(hint.as_str()).width() as u16;
            let text = clip(
                rich::clean(&text),
                available.saturating_sub(h + 2),
                matches!(key, Key::Window(..)),
            );
            let gap = available.saturating_sub(h + 1 + Line::from(text.as_str()).width() as u16);
            if idx == 0 || selected {
                f.buffer_mut().set_style(area, Style::new().bg(SELECT_BG));
            }
            let line = Line::from(vec![
                prefix.fg(color),
                text.fg(color),
                " ".repeat(gap.into()).into(),
                hint.fg(if color == MINT { MINT } else { SUBTEXT0 }),
            ]);
            f.render_widget(if selected { line.bold() } else { line }, area);
        }
        let split = count as u16 + 1;
        f.render_widget(
            "─".repeat(r.width as usize).fg(TABLE_RULE),
            Rect::new(0, split, r.width, 1),
        );
        Rect::new(0, split + 1, r.width, r.height.saturating_sub(split))
    }
}
impl App {
    pub(in crate::app) fn hosts_active(&self) -> bool {
        self.focus == Focus::Tree && self.sidebar.as_ref().is_some_and(|s| s.nav.focus)
    }
    pub(in crate::app) fn focus_hosts(&mut self) -> io::Result<()> {
        if !self.tree.visible {
            self.tree.visible = true;
            self.tree.refresh(None)?
        }
        self.focus(Focus::Tree);
        if let Some(side) = &mut self.sidebar {
            side.nav.focus = true
        }
        Ok(())
    }
    pub(in crate::app) fn draw_hosts(&self, f: &mut Frame) -> Rect {
        self.sidebar
            .as_ref()
            .map_or(self.left, |s| s.draw(f, self.left, self.hosts_active()))
    }
    pub(in crate::app) fn hive_key(&mut self, key: KeyCode) -> bool {
        let Some(nav) = self.sidebar.as_mut().map(|s| &mut s.nav) else {
            return false;
        };
        if let Some(pos) = &mut nav.map {
            match key {
                Down | Char('j') => *pos = pos.saturating_add(1),
                Up | Char('k') => *pos = pos.saturating_sub(1),
                _ => nav.map = None,
            }
            return true;
        }
        false
    }
    pub(in crate::app) fn draw_hive(&self, f: &mut Frame) -> bool {
        let Some(side) = &self.sidebar else {
            return false;
        };
        let Some(pos) = side.nav.map else {
            return false;
        };
        let c = &side.catalog;
        let a = f.area();
        let w = a.width.min(90);
        let h = a.height.min(c.nodes.len() as u16 * 2 + 3);
        let area = Rect::new((a.width - w) / 2, (a.height - h) / 2, w, h);
        let panel = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(TABLE_RULE)
            .title(" 󰖟  Hive · j/k scroll · q back ".fg(AQUA));
        let inner = panel.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(panel, area);
        let mut lines = vec![];
        for n in &c.nodes {
            let local = n.id == c.local;
            let status = if local {
                "Local"
            } else if !n.online {
                "Offline"
            } else if n.direct.is_none() {
                "Online · SSH required"
            } else {
                "Online"
            };
            let links = n
                .links
                .iter()
                .filter_map(|id| c.node(id).ok())
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join("  ·  ");
            lines.push(Line::from(vec![
                format!(" {}  ", n.name)
                    .fg(if n.online { MINT } else { OVERLAY1 })
                    .bold(),
                status.fg(SUBTEXT0),
                format!("  {}  {}", n.aliases.join(", "), n.id).fg(OVERLAY1),
            ]));
            lines.push(Line::from(format!(" └─ {links}")).fg(SAPPHIRE))
        }
        let offset = pos.min(lines.len().saturating_sub(inner.height as usize));
        f.render_widget(Paragraph::new(lines).scroll((offset as u16, 0)), inner);
        true
    }
    pub(in crate::app) fn hosts_key(&mut self, key: KeyCode) -> io::Result<()> {
        let Some(side) = &mut self.sidebar else {
            return Ok(());
        };
        if matches!(key, Tab | BackTab) {
            side.nav.focus = !side.nav.focus;
            return Ok(());
        }
        let rows = side.rows();
        let idx = side.cursor(&rows);
        let nav = &mut side.nav;
        let selected = &rows[idx];
        let (id, num) = match selected {
            Key::Host(id) => (id.clone(), None),
            Key::Window(id, n) => (id.clone(), Some(*n)),
            Key::All => (side.id.clone(), None),
        };
        let node = side.catalog.node(&id)?;
        let all = matches!(selected, Key::All);
        match key {
            Char('j') | Down => nav.key = rows[(idx + 1).min(rows.len() - 1)].clone(),
            Char('k') | Up => nav.key = rows[idx.saturating_sub(1)].clone(),
            Char('G') => nav.key = rows.last().unwrap().clone(),
            Home | Char('g') => nav.key = Key::All,
            Char('H') => nav.map = Some(0),
            Char('q') | Esc => {
                nav.focus = false;
                self.focus(Focus::Page(self.win))
            }
            Char('a') => side.open_manager(None, &mut self.notice),
            Char('x') if !all => {
                if let Some(alias) = node.direct.as_ref().or(node.aliases.first()) {
                    self.prompt = Some((
                        Prompt::Host(Command::Disconnect(alias.clone())),
                        String::new(),
                    ))
                }
            }
            Char('h') | Left => {
                if all {
                    nav.closed = true
                } else if num.is_some() {
                    nav.key = Key::Host(id)
                } else if !nav.expanded.remove(&id) {
                    nav.key = Key::All
                }
            }
            Enter | Char('l') | Right if all => nav.closed = !nav.closed,
            Char('n') if all => side.open_manager(None, &mut self.notice),
            Enter | Char('n' | 'l' | 'r') | Right if node.windows.is_none() => {
                side.open_manager(Some(id), &mut self.notice)
            }
            Char('n') => {
                let text = num
                    .and_then(|n| node.windows.as_ref()?.iter().find(|w| w.number == n))
                    .map_or_else(|| "~".into(), |w| w.folder.clone());
                self.prompt = Some((Prompt::Host(Command::New(id)), text))
            }
            Char('r') if !all => {
                let text = if let Some(n) = num {
                    node.windows
                        .as_ref()
                        .unwrap()
                        .iter()
                        .find(|w| w.number == n)
                        .unwrap()
                        .name
                        .clone()
                } else {
                    node.name.clone()
                };
                self.prompt = Some((Prompt::Host(Command::Rename(id, num)), text))
            }
            Char('d') if num.is_some() => {
                let n = num.unwrap();
                if side.id == id && side.window.number == n {
                    return Err(io::Error::other(
                        "Switch away before removing the current window",
                    ));
                }
                self.prompt = Some((Prompt::Host(Command::Delete(id, n)), String::new()))
            }
            Enter | Char('l') | Right => {
                if let Some(n) = num {
                    if id == side.id && side.window.number == n {
                        nav.focus = false;
                        self.focus(Focus::Page(self.win))
                    } else {
                        let node = node.clone();
                        self.notice = "Opening window…  Esc stop waiting".into();
                        side.action = Some(job(move || Loaded::open(&node, Op::Read(n)).map(Some)))
                    }
                } else if key == Enter && nav.expanded.contains(&id) {
                    nav.expanded.remove(&id);
                } else {
                    nav.expanded.insert(id);
                    if node.windows.as_ref().is_some_and(Vec::is_empty) {
                        self.notice = "No windows · n new".into()
                    }
                }
            }
            _ => (),
        }
        Ok(())
    }
    pub(in crate::app) fn hosts_command(&mut self, cmd: Command, text: String) -> io::Result<()> {
        let side = self.sidebar.as_mut().unwrap();
        self.notice = "Working…  Esc stop waiting".into();
        let c = side.catalog.clone();
        side.action = Some(job(move || {
            match cmd {
                Command::Disconnect(alias) => host::disconnect(alias)?,
                Command::New(id) => return Loaded::open(c.node(&id)?, Op::New(text)).map(Some),
                Command::Rename(id, n) => {
                    host::manage(&id, Op::Rename(n, text))?;
                }
                Command::Delete(id, n) => {
                    host::manage(&id, Op::Delete(n))?;
                }
            }
            Ok(None)
        }));
        Ok(())
    }
}
