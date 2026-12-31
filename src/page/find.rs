mod text;

use super::*;
use crate::find::{Action, Index, Search, highlight};
use crossterm::event::KeyEvent;
use std::time::{Duration, Instant};
use text::Text;

#[derive(Clone, Copy)]
struct Origin {
    reader: Reader,
    column: usize,
}

#[derive(Default)]
pub(super) struct Find {
    search: Search<Origin>,
    text: Text,
    ready: bool,
    jump: bool,
    position: Option<Origin>,
    bookmark: Option<(usize, usize)>,
}

impl Find {
    pub fn invalidate(&mut self) {
        if let Some(i) = self.search.current.take() {
            let block = self.text.index.record(self.search.hits[i].start);
            let start = self.text.index.starts[block];
            self.bookmark = Some((
                block,
                i - self.search.hits.partition_point(|m| m.start < start),
            ));
        }
        self.ready = false;
        self.text = Text::default();
        self.search.hits.clear();
    }

    pub fn moved(&mut self, shift: impl Fn(usize) -> usize) {
        self.invalidate();
        if let Some(origin) = self.search.origin_mut() {
            origin.reader.remap(&shift);
        }
        if let Some(position) = &mut self.position {
            position.reader.remap(&shift);
        }
        if let Some((block, _)) = &mut self.bookmark {
            *block = shift(*block);
        }
    }

    fn focused_hit(&self, pos: Origin) -> Option<usize> {
        let previous = self.position?;
        let at = self.search.hits[self.search.current?].start;
        let block = self.text.index.record(at);
        (pos.reader.top == previous.reader.top
            && pos.column == previous.column
            && pos.reader.cursor().is_none_or(|cursor| cursor == block))
        .then_some(block)
    }

    fn rematch(&mut self, pos: Origin) {
        self.search.scan(&mut self.text.index);
        if let Some((block, n)) = self.bookmark.take()
            && !self.search.typing()
        {
            let matches = self
                .search
                .within(self.text.index.starts[block]..self.text.index.end(block));
            self.search.current = matches.clone().nth(n).or_else(|| matches.last());
            if self.search.current.is_some() {
                self.jump = self.focused_hit(pos).is_some();
                return;
            }
        }
        if !self.search.hits.is_empty() {
            self.search.step(self.text.offset(&pos.reader), false, 1);
            self.jump = true;
        }
    }

    pub fn paint(
        &self,
        buf: &mut Buffer,
        area: Rect,
        i: usize,
        y: isize,
        view: &View,
        file: &file::FileView,
    ) {
        if self.search.hits.is_empty() {
            return;
        }
        let range = self.text.visible(i, view, y, area.height);
        for j in self.search.within(range) {
            let hit = &self.search.hits[j];
            let style = highlight(self.search.current == Some(j))
                .remove_modifier(Modifier::DIM | Modifier::REVERSED);
            self.text.paint(hit.clone(), view, file, |row, x, width| {
                let line = y + row as isize;
                if (0..area.height as isize).contains(&line) && x < area.width as usize {
                    let w = width.min(area.width as usize - x);
                    buf.set_style(
                        Rect::new(area.x + x as u16, area.y + line as u16, w as u16, 1),
                        style,
                    );
                }
            });
        }
    }
}

impl Page {
    pub fn has_search(&self) -> bool {
        self.find.search.active()
    }
    pub fn finding(&self) -> bool {
        self.find.search.typing()
    }
    pub fn indexing(&self) -> bool {
        self.has_search() && !self.find.ready
    }
    pub fn find_bar(&self, mode: &str, width: u16) -> Line<'static> {
        self.find.search.bar(
            width,
            mode,
            "  n next   N prev   Space l clear",
            self.indexing(),
        )
    }
    fn position(&self) -> Origin {
        Origin {
            reader: self.reader,
            column: self.file.column,
        }
    }
    fn set_column(&mut self, c: usize) {
        if self.file.column != c {
            self.file.column = c;
            self.cache.clear();
            self.visible.clear();
        }
    }
    fn restore_find(&mut self, origin: Origin) {
        self.reader = origin.reader;
        self.set_column(origin.column);
        self.pin = None;
    }
    pub fn select_hit(&mut self) -> bool {
        let Some(block) = self.find.focused_hit(self.position()) else {
            return false;
        };
        self.reader.focus(block);
        true
    }
    pub fn begin_find(&mut self) {
        self.jumps.clear_marker();
        self.find.bookmark = None;
        self.find.jump = false;
        self.find.search.begin(self.position());
    }
    pub fn clear_find(&mut self) {
        self.find.search.clear();
        self.find.position = None;
        self.find.jump = false;
        self.find.bookmark = None;
        self.find.invalidate();
    }
    pub fn find_key(&mut self, k: KeyEvent) {
        match self.find.search.key(k, self.indexing()) {
            Action::Cancel(origin) => {
                self.restore_find(origin);
                self.clear_find();
            }
            Action::Accept => (),
            Action::Edit => self.find_changed(),
        }
    }
    pub fn find_paste(&mut self, text: &str) {
        self.find.search.paste(text);
        self.find_changed();
    }
    fn find_changed(&mut self) {
        let origin = *self.find.search.origin().unwrap();
        self.restore_find(origin);
        self.find.bookmark = None;
        if self.find.ready {
            self.find.rematch(origin);
        }
    }
    pub fn find_next(&mut self, backwards: bool, count: usize) {
        if self.find.search.hits.is_empty() {
            return;
        }
        let start = if self.find.focused_hit(self.position()).is_some() {
            0
        } else {
            self.find.search.current = None;
            self.find.text.offset(&self.reader)
        };
        self.find.search.step(start, backwards, count);
        self.find.jump = true;
    }

    // Work in short slices so typing, cancellation and file notifications
    // remain responsive. Layout alone never schedules image or network I/O.
    pub fn index_more(&mut self, doc: &Doc, renderer: &Renderer) -> bool {
        if !self.indexing() {
            return false;
        }
        self.file.plan(doc, self.width);
        let start = Instant::now();
        let pos = self.position();
        let f = &mut self.find;
        for i in f.text.index.starts.len()..doc.blocks.len() {
            f.text.append(
                doc,
                i,
                self.width,
                &mut self.file,
                renderer,
                self.cache.peek(&i),
            );
            if i + 1 < doc.blocks.len() && start.elapsed() >= Duration::from_millis(3) {
                return false;
            }
        }
        f.ready = true;
        f.rematch(pos);
        true
    }

    pub(super) fn locate_hit(&mut self, doc: &Doc, lib: &mut Library) {
        self.index_more(doc, &lib.renderer);
        let f = &mut self.find;
        if !std::mem::take(&mut f.jump) {
            return;
        }
        let Some(current) = f.search.current else {
            return;
        };
        let at = f.search.hits[current].start;
        let block = f.text.index.record(at);
        let (row, col) = {
            let view = entry(&mut self.cache, &mut self.file, self.width, doc, block, lib).borrow();
            f.text.target(at, &view)
        };
        if let Some(plan) = self.file.table.as_ref()
            && plan.scrollable()
        {
            self.set_column(plan.reveal(self.file.column, col));
        }
        self.pin = None;
        self.jumps.clear_marker();
        if self.reader.cursor().is_some() {
            self.reader.select_to(block);
        }
        self.reader.top = Anchor { block, row };
        let h = self.rect.height as isize;
        {
            let mut viewport = self.viewport(doc, lib);
            viewport.pan(h - 1 - h / 2);
            viewport.pan(1 - h);
            viewport.fit();
        }
        self.find.position = Some(self.position());
    }
}
