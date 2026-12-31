use super::*;
use crate::rich;
mod ssh;
mod view;

#[derive(Default)]
pub(super) struct Manager {
    target: Option<String>,
    aliases: Vec<String>,
    selected: String,
    pub(super) filter: String,
    typing: bool,
    connecting: Option<(String, Job<Node>)>,
}

struct Entry<'a> {
    alias: &'a str,
    node: Option<&'a Node>,
}

impl Entry<'_> {
    fn local(&self) -> bool {
        self.alias.is_empty()
    }
    fn ready(&self) -> bool {
        self.node.is_some_and(|n| n.windows.is_some())
    }
    fn name(&self) -> &str {
        self.node.map_or(self.alias, |n| &n.name)
    }
}

impl Manager {
    fn reload(&mut self, notice: &mut String) {
        match ssh::aliases() {
            Ok(aliases) => self.aliases = aliases,
            Err(e) => *notice = format!("Cannot read SSH config · {e}"),
        }
    }
    fn entries<'a>(&'a self, c: &'a Catalog) -> (Vec<Entry<'a>>, usize) {
        let mut rows = Vec::new();
        let mut saved = HashSet::new();
        for n in &c.nodes {
            let eligible = self.target.as_ref().is_none_or(|id| id == &n.id);
            if eligible && n.id == c.local {
                rows.push(Entry {
                    alias: "",
                    node: Some(n),
                });
            }
            for alias in &n.aliases {
                saved.insert(alias.to_ascii_lowercase());
                if eligible {
                    rows.push(Entry {
                        alias,
                        node: Some(n),
                    });
                }
            }
        }
        for alias in &self.aliases {
            if !saved.contains(&alias.to_ascii_lowercase()) {
                rows.push(Entry { alias, node: None });
            }
        }
        if !self.filter.is_empty() {
            let q = self.filter.to_lowercase();
            rows.retain(|e| {
                e.name().to_lowercase().contains(&q) || e.alias.to_lowercase().contains(&q)
            });
        }
        let index = rows
            .iter()
            .position(|e| e.alias == self.selected)
            .unwrap_or_default();
        (rows, index)
    }
}

impl Sidebar {
    pub(super) fn open_manager(&mut self, target: Option<String>, notice: &mut String) {
        let mut m = Manager {
            target,
            ..Manager::default()
        };
        m.reload(notice);
        self.manager = Some(m);
    }
    pub(super) fn poll_connection(&mut self, app: &mut App) -> bool {
        let Some(m) = &mut self.manager else {
            return false;
        };
        let Some((alias, rx)) = &m.connecting else {
            return false;
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(e) => Err(io::Error::other(e)),
            Ok(result) => result,
        };
        match result {
            Ok(n) => {
                app.notice = format!("Connected · {alias} → {}  ·  n new window", n.name);
                self.nav.select_host(n.id);
                self.manager = None;
            }
            Err(e) => {
                app.notice = format!("Failed · {alias} · {e}");
                m.connecting = None;
            }
        }
        true
    }
}

impl App {
    pub(in crate::app) fn manager_paste(&mut self, s: &str) {
        if let Some(m) = self.sidebar.as_mut().and_then(|s| s.manager.as_mut())
            && m.typing
        {
            m.filter.push_str(rich::clean(s).trim());
            m.selected.clear();
        }
    }
    pub(in crate::app) fn manager_key(&mut self, k: KeyEvent) -> bool {
        let Some(side) = &mut self.sidebar else {
            return false;
        };
        let Some(m) = &mut side.manager else {
            return false;
        };
        if m.connecting.is_some() {
            if k.code == Esc {
                side.manager = None;
                self.notice = "Stopped waiting · connection may still finish".into();
            }
            return true;
        }
        if m.typing {
            match k.code {
                Esc => {
                    m.filter.clear();
                    m.typing = false;
                    return true;
                }
                Up | Down | Tab | BackTab | Enter => m.typing = false,
                key => {
                    match key {
                        Backspace => {
                            m.filter.pop();
                        }
                        Char('u') if k.modifiers.contains(Mods::CONTROL) => m.filter.clear(),
                        Char(c) if !k.modifiers.contains(Mods::CONTROL) => m.filter.push(c),
                        _ => (),
                    }
                    m.selected.clear();
                    return true;
                }
            }
        }
        let (rows, i) = m.entries(&side.catalog);
        match (k.code, rows.get(i)) {
            (Esc | Char('q'), _) => side.manager = None,
            (Char('/'), _) => m.typing = true,
            (Char('R'), _) => m.reload(&mut self.notice),
            (Down | Char('j') | Tab, Some(_)) => {
                m.selected = rows[(i + 1) % rows.len()].alias.into();
            }
            (Up | Char('k') | BackTab, Some(_)) => {
                m.selected = rows[(i + rows.len() - 1) % rows.len()].alias.into();
            }
            (Char('x'), Some(e)) if e.node.is_some() && !e.local() => {
                self.prompt = Some((
                    Prompt::Host(Command::Disconnect(e.alias.into())),
                    String::new(),
                ));
            }
            (Char('r'), Some(e)) if e.ready() => {
                let id = e.node.unwrap().id.clone();
                self.prompt = Some((Prompt::Host(Command::Rename(id, None)), e.name().to_owned()));
                m.selected = e.alias.to_owned();
            }
            (Enter, Some(e)) => {
                if let Some(n) = e.node.filter(|_| e.ready()) {
                    side.nav.select_host(n.id.clone());
                    side.manager = None;
                } else {
                    let alias = e.alias.to_owned();
                    let expected = m.target.clone();
                    m.connecting =
                        Some((alias.clone(), job(move || host::connect(&alias, expected))));
                }
            }
            _ => (),
        }
        true
    }
}
