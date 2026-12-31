use crate::{clip, palette::*, rich};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};
use ratatui::prelude::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

// NUL separates independent records and cannot occur in a cleaned query.
#[derive(Default)]
pub struct Index {
    text: String,
    pub starts: Vec<usize>,
    folded: Vec<u8>,
    unicode_case: bool,
    upper: bool,
}

impl Index {
    pub fn clear(&mut self) {
        self.text.clear();
        self.starts.clear();
        self.folded.clear();
        self.unicode_case = false;
        self.upper = false;
    }

    pub fn push(&mut self, name: &str) {
        self.starts.push(self.text.len());
        self.upper = self.upper || name.bytes().any(|c| c.is_ascii_uppercase());
        if !self.unicode_case && !name.is_ascii() {
            self.unicode_case = name
                .chars()
                .any(|c| !c.is_ascii() && (c.is_uppercase() || c.is_lowercase()));
        }
        self.text.push_str(name);
        self.text.push('\0');
    }

    pub fn end(&self, i: usize) -> usize {
        self.starts.get(i + 1).copied().unwrap_or(self.text.len())
    }

    pub fn label(&self, i: usize) -> &str {
        &self.text[self.starts[i]..self.end(i) - 1]
    }

    pub fn slice(&self, range: Range<usize>) -> &str {
        &self.text[range]
    }
    pub fn record(&self, offset: usize) -> usize {
        self.starts.partition_point(|&p| p <= offset) - 1
    }
    fn matches(&mut self, query: &str, hits: &mut Vec<Range<usize>>) {
        hits.clear();
        let sensitive = query.chars().any(char::is_uppercase);
        if !sensitive && self.unicode_case {
            // Unicode case folding can change byte lengths. Keep offsets
            // in the original string for highlights and wide glyphs.
            if let Ok(re) = regex_automata::meta::Regex::builder()
                .syntax(regex_automata::util::syntax::Config::new().case_insensitive(true))
                .build(&regex_syntax::escape(query))
            {
                hits.extend(re.find_iter(&self.text).map(|m| m.range()));
            }
            return;
        }
        let bytes = if sensitive || !self.upper {
            self.text.as_bytes()
        } else {
            if self.folded.is_empty() {
                self.folded.extend_from_slice(self.text.as_bytes());
                self.folded.make_ascii_lowercase();
            }
            &self.folded
        };
        hits.extend(memchr::memmem::find_iter(bytes, query).map(|at| at..at + query.len()));
    }
}

struct Input<T> {
    origin: T,
    history: usize,
    draft: String,
}

pub enum Action<T> {
    Cancel(T),
    Accept,
    Edit,
}

pub struct Search<T> {
    pub hits: Vec<Range<usize>>,
    pub current: Option<usize>,
    input: Option<Input<T>>,
    history: Vec<String>,
    pub query: String,
}

impl<T> Default for Search<T> {
    fn default() -> Self {
        Self {
            hits: vec![],
            current: None,
            input: None,
            history: vec![],
            query: String::new(),
        }
    }
}

impl<T> Search<T> {
    pub fn typing(&self) -> bool {
        self.input.is_some()
    }
    pub fn active(&self) -> bool {
        self.typing() || !self.query.is_empty()
    }
    pub fn origin(&self) -> Option<&T> {
        self.input.as_ref().map(|i| &i.origin)
    }
    pub fn origin_mut(&mut self) -> Option<&mut T> {
        self.input.as_mut().map(|i| &mut i.origin)
    }

    pub fn begin(&mut self, origin: T) {
        self.clear();
        self.input = Some(Input {
            origin,
            history: self.history.len(),
            draft: String::new(),
        });
    }

    pub fn clear(&mut self) {
        self.input = None;
        self.query.clear();
        self.current = None;
        self.hits.clear();
    }

    pub fn key(&mut self, k: KeyEvent, pending: bool) -> Action<T> {
        match k.code {
            Esc => (),
            Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => (),
            Enter if self.query.is_empty() => (),
            Enter if pending || !self.hits.is_empty() => {
                if self.history.last() != Some(&self.query) {
                    self.history.push(self.query.clone());
                }
                self.input = None;
                return Action::Accept;
            }
            _ => {
                self.edit(k);
                return Action::Edit;
            }
        }
        let origin = self.input.take().unwrap().origin;
        self.clear();
        Action::Cancel(origin)
    }
    pub fn paste(&mut self, text: &str) {
        self.query
            .push_str(&rich::clean(text.trim_end_matches(['\r', '\n'])).replace('\n', "⏎"));
    }
    pub fn scan(&mut self, index: &mut Index) {
        self.current = None;
        if self.query.is_empty() {
            self.hits.clear();
        } else {
            index.matches(&self.query, &mut self.hits)
        }
    }
    pub fn within(&self, range: Range<usize>) -> Range<usize> {
        let first = self.hits.partition_point(|m| m.end <= range.start);
        let end = self.hits.partition_point(|m| m.start < range.end);
        first..end
    }
    pub fn step(&mut self, offset: usize, backwards: bool, count: usize) -> Option<usize> {
        let len = self.hits.len();
        if len == 0 {
            return None;
        }
        let first = self
            .current
            .unwrap_or_else(|| self.hits.partition_point(|m| m.start < offset));
        let i = if backwards {
            (first + len - count % len) % len
        } else {
            (first + count - usize::from(self.current.is_none())) % len
        };
        self.current = Some(i);
        Some(self.hits[i].start)
    }

    fn edit(&mut self, k: KeyEvent) {
        let input = self.input.as_mut().unwrap();
        match k.code {
            Up | Down => {
                let n = self.history.len();
                if input.history == n {
                    input.draft.clone_from(&self.query);
                }
                input.history = if k.code == Up {
                    input.history.saturating_sub(1)
                } else {
                    (input.history + 1).min(n)
                };
                self.query
                    .clone_from(self.history.get(input.history).unwrap_or(&input.draft));
            }
            Backspace => {
                if let Some((at, _)) = self.query.grapheme_indices(true).next_back() {
                    self.query.truncate(at);
                }
            }
            Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => self.query.clear(),
            Char(c)
                if !c.is_control()
                    && !k
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.query.push(c)
            }
            _ => (),
        }
    }
    pub fn bar(&self, width: u16, mode: &str, hint: &str, pending: bool) -> Line<'static> {
        let f = self;
        let mut line = Line::default();
        if width >= 22 {
            line.push_span(format!(" {mode} ").bg(SELECT_BG).fg(MINT).bold());
            line.push_span("  ");
        }
        let current = f.current.map_or(0, |i| i + 1).to_string();
        let total = if pending {
            "…".to_owned()
        } else {
            f.hits.len().to_string()
        };
        let sep = if width >= 22 { " / " } else { "/" };
        let counter = (current.len() + total.len() + sep.len()) as u16;
        let space =
            width.saturating_sub(line.width() as u16 + counter + 3 + u16::from(self.typing()));
        line.push_span("/".fg(AQUA).bold());
        line.push_span(clip(f.query.clone(), space.max(1), true).fg(TEXT).bold());
        if self.typing() {
            line.push_span("▏".fg(MINT));
        }
        let gap = width.saturating_sub(line.width() as u16 + counter + 1);
        line.push_span(" ".repeat(gap as usize));
        line.push_span(
            current
                .fg(if f.hits.is_empty() { CORAL } else { ACTIVE })
                .bold(),
        );
        line.push_span(sep.fg(OVERLAY1));
        line.push_span(total.fg(SUBTEXT0).bold());
        line.push_span(" ");
        line.push_span("│".fg(TABLE_RULE));
        let keys = if self.typing() {
            "  Enter accept   ↑/↓ history   Esc cancel"
        } else {
            hint
        };
        line.spans.extend(hint_spans(keys));
        line
    }
}

const ACTIVE: Color = Color::from_u32(0xe99b68);
const ON_ACTIVE: Color = Color::from_u32(0x171b20);
const MATCH: Color = Color::from_u32(0x80dfcf);
const MATCH_BG: Color = Color::from_u32(0x153d40);

pub fn highlight(active: bool) -> Style {
    let style = Style::default().bold();
    if active {
        style.fg(ON_ACTIVE).bg(ACTIVE)
    } else {
        style.fg(MATCH).bg(MATCH_BG)
    }
}
