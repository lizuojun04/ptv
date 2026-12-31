mod view;
use super::*;
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

// A NUL never occurs in a file name. One contiguous search keeps even
// unsuccessful lookups independent of the number of PathBuf allocations.
#[derive(Default)]
pub(super) struct Names {
    text: String,
    starts: Vec<usize>,
    folded: Vec<u8>,
    unicode_case: bool,
    upper: bool,
}

impl Names {
    fn clear(&mut self) {
        self.text.clear();
        self.starts.clear();
        self.folded.clear();
        self.unicode_case = false;
        self.upper = false;
    }

    pub(super) fn push(&mut self, name: &str) {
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

    fn end(&self, i: usize) -> usize {
        self.starts.get(i + 1).copied().unwrap_or(self.text.len())
    }

    pub(super) fn label(&self, i: usize) -> &str {
        &self.text[self.starts[i]..self.end(i) - 1]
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

struct Input {
    origin: usize,
    path: Option<PathBuf>,
    history: usize,
    draft: String,
}

#[derive(Default)]
pub(super) struct Find {
    pub(super) names: Names,
    hits: Vec<Range<usize>>,
    current: Option<usize>,
    input: Option<Input>,
    history: Vec<String>,
    query: String,
}

impl Find {
    fn row(&self, row: usize) -> Range<usize> {
        let start = self.names.starts[row];
        let end = self.names.end(row);
        let first = self.hits.partition_point(|m| m.start < start);
        let count = self.hits[first..]
            .iter()
            .take_while(|m| m.start < end)
            .count();
        first..first + count
    }

    pub(super) fn reset_names(&mut self, row: usize) -> usize {
        let occurrence = self.current.map_or(0, |i| i - self.row(row).start);
        self.names.clear();
        occurrence
    }

    pub(super) fn follow(&mut self, row: usize) {
        if !self.hits.is_empty() {
            let matches = self.row(row);
            if !self.current.is_some_and(|i| matches.contains(&i)) {
                self.current = matches.into_iter().next();
            }
        }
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
}

impl Tree {
    pub fn finding(&self) -> bool {
        self.find.input.is_some()
    }
    pub fn has_search(&self) -> bool {
        self.finding() || !self.find.query.is_empty()
    }
    pub fn begin_find(&mut self) {
        self.find.input = Some(Input {
            origin: self.idx,
            path: self.selected().map(Path::to_owned),
            history: self.find.history.len(),
            draft: String::new(),
        });
        self.find.query.clear();
        self.find.current = None;
        self.find.hits.clear();
    }
    pub fn clear_find(&mut self) {
        if let Some(input) = self.find.input.take() {
            self.idx = input.origin;
        }
        self.find.query.clear();
        self.find.current = None;
        self.find.hits.clear();
    }
    pub fn find_key(&mut self, k: KeyEvent) {
        match k.code {
            Esc => self.clear_find(),
            Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => self.clear_find(),
            Enter if self.find.query.is_empty() => self.clear_find(),
            Enter => {
                if !self.find.hits.is_empty() {
                    let f = &mut self.find;
                    if f.history.last() != Some(&f.query) {
                        f.history.push(f.query.clone());
                    }
                    f.input = None;
                }
            }
            _ => {
                self.find.edit(k);
                self.rematch(0);
            }
        }
    }
    pub fn find_paste(&mut self, text: &str) {
        self.find
            .query
            .push_str(&rich::clean(text.trim_end_matches(['\r', '\n'])).replace('\n', "⏎"));
        self.rematch(0);
    }
    pub(super) fn reindex(&mut self, occurrence: usize) {
        if let Some(input) = &mut self.find.input {
            input.origin = self
                .rows
                .iter()
                .position(|&i| Some(&self.nodes[i].path) == input.path.as_ref())
                .unwrap_or_else(|| input.origin.min(self.rows.len().saturating_sub(1)));
        }
        if self.has_search() {
            self.rematch(occurrence);
        }
    }
    fn rematch(&mut self, occurrence: usize) {
        let f = &mut self.find;
        if let Some(input) = &f.input {
            self.idx = input.origin;
            self.remote.focus = None;
        }
        if f.query.is_empty() {
            f.current = None;
            f.hits.clear();
            return;
        }
        f.names.matches(&f.query, &mut f.hits);
        if f.hits.is_empty() {
            f.current = None;
        } else if f.input.is_some() {
            f.current = None;
            self.find_next(false, 1);
        } else {
            let mut row = f.row(self.idx);
            f.current = row.clone().nth(occurrence).or_else(|| row.next());
        }
    }
    pub fn find_next(&mut self, backwards: bool, count: usize) {
        let f = &mut self.find;
        let len = f.hits.len();
        if len == 0 {
            return;
        }
        let i = match f.current {
            Some(i) if backwards => (i + len - count % len) % len,
            Some(i) => (i + count) % len,
            None => {
                let first = f
                    .hits
                    .partition_point(|hit| hit.start < f.names.starts[self.idx]);
                if backwards {
                    (first + len - count % len) % len
                } else {
                    (first + count - 1) % len
                }
            }
        };
        f.current = Some(i);
        self.idx = f.names.starts.partition_point(|&p| p <= f.hits[i].start) - 1;
        self.remote.focus = None;
    }
}
