mod view;
use super::*;
use crate::find::{Action, Index, Search, highlight};
use crossterm::event::KeyEvent;
use std::ops::Range;

struct Origin {
    row: usize,
    path: Option<PathBuf>,
}

#[derive(Default)]
pub(super) struct Find {
    pub(super) names: Index,
    search: Search<Origin>,
}

impl Find {
    fn row(&self, row: usize) -> Range<usize> {
        self.search
            .within(self.names.starts[row]..self.names.end(row))
    }

    pub(super) fn reset_names(&mut self, row: usize) -> usize {
        let occurrence = self.search.current.map_or(0, |i| i - self.row(row).start);
        self.names.clear();
        occurrence
    }

    pub(super) fn follow(&mut self, row: usize) {
        if !self.search.hits.is_empty() {
            let matches = self.row(row);
            if !self.search.current.is_some_and(|i| matches.contains(&i)) {
                self.search.current = matches.into_iter().next();
            }
        }
    }
}

impl Tree {
    pub fn finding(&self) -> bool {
        self.find.search.typing()
    }
    pub fn has_search(&self) -> bool {
        self.find.search.active()
    }
    pub fn find_bar(&self, width: u16) -> Line<'static> {
        self.find.search.bar(
            width,
            "FILES",
            "  n next   N prev   Enter open   Space l clear",
            false,
        )
    }
    pub fn begin_find(&mut self) {
        self.find.search.begin(Origin {
            row: self.idx,
            path: self.selected().map(Path::to_owned),
        });
    }
    pub fn clear_find(&mut self) {
        self.find.search.clear();
    }
    pub fn find_key(&mut self, k: KeyEvent) {
        match self.find.search.key(k, false) {
            Action::Cancel(origin) => self.idx = origin.row,
            Action::Accept => (),
            Action::Edit => self.rematch(0),
        }
    }
    pub fn find_paste(&mut self, text: &str) {
        self.find.search.paste(text);
        self.rematch(0);
    }
    pub(super) fn reindex(&mut self, occurrence: usize) {
        if let Some(input) = self.find.search.origin_mut() {
            input.row = self
                .rows
                .iter()
                .position(|&i| Some(&self.nodes[i].path) == input.path.as_ref())
                .unwrap_or_else(|| input.row.min(self.rows.len().saturating_sub(1)));
        }
        if self.has_search() {
            self.rematch(occurrence);
        }
    }
    fn rematch(&mut self, occurrence: usize) {
        let f = &mut self.find;
        f.search.scan(&mut f.names);
        if let Some(input) = f.search.origin() {
            self.idx = input.row;
            self.remote.focus = None;
            self.find_next(false, 1);
        } else if !f.search.hits.is_empty() {
            let mut row = f.row(self.idx);
            f.search.current = row.clone().nth(occurrence).or_else(|| row.next());
        }
    }
    pub fn find_next(&mut self, backwards: bool, count: usize) {
        let f = &mut self.find;
        if let Some(&start) = f.names.starts.get(self.idx)
            && let Some(offset) = f.search.step(start, backwards, count)
        {
            self.idx = f.names.record(offset);
            self.remote.focus = None;
        }
    }
}
