use crate::{
    doc::Doc,
    graphics::Placement,
    palette, rich,
    visual::{Diagram, Library, Preview},
};
use lru::LruCache;
use ratatui::prelude::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

mod edit;
mod selection;
pub use edit::EditSpan;

enum Pin {
    Band(usize),
    Rule(usize),
}

#[derive(Default)]
struct Render {
    lines: rich::Lines,
    art: Vec<Diagram>,
    snippets: Vec<rich::Snippet>,
}
impl Render {
    fn new(doc: &Doc, i: usize, w: usize) -> Self {
        let mut r = Self::default();
        r.render(doc, doc.raw(i), w);
        r
    }
    fn render(&mut self, doc: &Doc, source: &str, w: usize) {
        let mut text = rich::clean_markdown(source.trim_start_matches('\u{feff}'));
        self.lines = if doc.md || doc.media {
            if !doc.refs.is_empty() && text.contains('[') {
                text.push('\n');
                text.push_str(&doc.refs)
            }
            rich::markdown_body(
                &text,
                w,
                &doc.dir().to_string_lossy(),
                Some(&mut self.art),
                &mut self.snippets,
            )
        } else {
            rich::wrap(Line::from(rich::clean(&text)), w)
        };
        if self.lines.is_empty() {
            self.lines.push(Line::default())
        }
    }
    // A single Markdown block can span many screens. Anchor the first
    // readable line after the preceding or partially scrolled media row.
    fn pin(&self, row: usize) -> Option<(Pin, isize)> {
        let media = self
            .art
            .iter()
            .enumerate()
            .map(|(i, d)| (Pin::Band(i), d.band()))
            .filter(|(_, band)| !band.is_empty() && band.start < row)
            .map(|(pin, band)| (pin, band.end));
        let rules = rich::table_rules(&self.lines)
            .take_while(|&y| y <= row)
            .enumerate()
            .map(|(i, y)| (Pin::Rule(i), y));
        media
            .chain(rules)
            .max_by_key(|(_, y)| *y)
            .map(|(pin, y)| (pin, row as isize - y as isize))
    }

    fn locate(&self, pin: Pin) -> Option<usize> {
        match pin {
            Pin::Rule(i) => rich::table_rules(&self.lines).nth(i),
            Pin::Band(i) => Some(self.art.get(i)?.band().end),
        }
    }

    fn paint(
        &self,
        f: &mut Frame,
        doc: &Doc,
        r: Rect,
        y: isize,
        images: &mut Vec<Placement>,
        assets: &mut Vec<PathBuf>,
    ) {
        for (idx, line) in self.lines.iter().enumerate().skip((-y).max(0) as usize) {
            let yy = y + idx as isize;
            if yy >= r.height as isize {
                break;
            }
            let row = Rect::new(r.x, r.y + yy as u16, r.width, 1);
            f.render_widget(line, row);
        }
        for d in &self.art {
            d.paint(f, r, y, images);
            if let Some(path) = d.local_path(doc.dir()) {
                assets.push(path)
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Anchor {
    pub block: usize,
    pub row: usize,
}

pub struct Page {
    pub id: usize,
    pub pos: Anchor,
    pub select: Option<usize>,
    pub visual_anchor: Option<usize>,
    history: HashMap<usize, Anchor>,
    cache: LruCache<usize, Render>,
    width: usize,
    pub rect: Rect,
    pub edit_rect: Rect,
    pub visible: Vec<(usize, isize)>,
}
impl Page {
    pub fn new(id: usize) -> Self {
        Self {
            id,
            pos: Anchor::default(),
            select: None,
            visual_anchor: None,
            history: HashMap::new(),
            cache: LruCache::new(384.try_into().unwrap()),
            width: 80,
            rect: Rect::default(),
            edit_rect: Rect::default(),
            visible: vec![],
        }
    }
    pub fn duplicate(&self) -> Self {
        let mut next = Self::new(self.id);
        next.history = self.history.clone();
        next.pos = self.pos;
        next
    }
    pub fn current(&self) -> usize {
        self.select.unwrap_or(self.pos.block)
    }
    pub fn selected_blocks(&self) -> std::ops::Range<usize> {
        let Some(cursor) = self.select else {
            return 0..0;
        };
        let anchor = self.visual_anchor.unwrap_or(cursor);
        anchor.min(cursor)..anchor.max(cursor) + 1
    }
    pub fn open(&mut self, id: usize) {
        if id == self.id {
            return;
        }
        self.history.insert(self.id, self.pos);
        self.id = id;
        self.pos = self.history.remove(&id).unwrap_or_default();
        self.select = None;
        self.visual_anchor = None;
        self.reset()
    }
    pub fn forget(&mut self, id: usize) {
        self.history.remove(&id);
    }
    pub fn reset(&mut self) {
        self.cache.clear();
        self.visible.clear()
    }
    pub fn jump(&mut self, idx: usize) {
        self.pos = Anchor { block: idx, row: 0 };
        if self.select.is_some() {
            self.select = Some(idx)
        }
    }
    pub fn moved(&mut self, id: usize, old: &Doc, next: &Doc) {
        let shift = |i: usize| {
            let i = i.min(old.blocks.len() - 1);
            let candidate = next.at_line(old.blocks[i].line);
            if next.raw(candidate) == old.raw(i) {
                return candidate;
            }
            // Keep the same paragraph on screen when an agent inserts material above it.
            let offset = old.blocks[i].bytes.start;
            let same_end = old
                .text
                .as_bytes()
                .iter()
                .rev()
                .zip(next.text.as_bytes().iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            if old.text.len() - offset <= same_end {
                return next.at_byte(next.text.len() - (old.text.len() - offset));
            }
            (0..next.blocks.len())
                .filter(|&j| next.raw(j) == old.raw(i))
                .min_by_key(|&j| j.abs_diff(candidate))
                .unwrap_or(candidate)
        };
        if self.id == id {
            self.pos.block = shift(self.pos.block);
            self.select = self.select.map(shift);
            self.visual_anchor = self.visual_anchor.map(shift);
            if old.refs != next.refs || old.media {
                self.reset()
            } else {
                let stale: Vec<_> = self
                    .cache
                    .iter()
                    .filter_map(|(&i, _)| {
                        (i >= next.blocks.len() || old.raw(i) != next.raw(i)).then_some(i)
                    })
                    .collect();
                for i in stale {
                    self.cache.pop(&i);
                }
                self.visible.clear()
            }
        } else if let Some(a) = self.history.get_mut(&id) {
            a.block = shift(a.block)
        }
    }
    fn block(&mut self, doc: &Doc, i: usize, lib: &mut Library) -> &Render {
        let w = self.width;
        let r = self.cache.get_or_insert_mut(i, || Render::new(doc, i, w));
        if lib.fill(&mut r.art, doc.dir()) {
            r.render(doc, doc.raw(i), w)
        }
        r
    }
    fn anchor_media(&mut self, doc: &Doc, lib: &mut Library) {
        let Anchor { block, row } = self.pos;
        if row == 0 {
            return;
        }
        let Some(r) = self.cache.peek_mut(&block) else {
            return;
        };
        if !lib.fill(&mut r.art, doc.dir()) {
            return;
        }
        let pin = r.pin(row);
        r.render(doc, doc.raw(block), self.width);
        if let Some((point, offset)) = pin
            && let Some(end) = r.locate(point)
        {
            let target = end as isize + offset;
            self.pos.row = target.max(0) as usize;
            if target < 0 && self.select.is_none() {
                self.scroll_rows(target, doc, lib);
            }
        }
    }
    fn rows(&mut self, doc: &Doc, i: usize, lib: &mut Library) -> usize {
        self.block(doc, i, lib).lines.len() + usize::from(doc.md && i + 1 < doc.blocks.len())
    }
    pub fn scroll(&mut self, n: isize, doc: &Doc, lib: &mut Library) {
        self.scroll_rows(n, doc, lib);
        if self.select.is_some() {
            if self.pos.row == self.block(doc, self.pos.block, lib).lines.len() {
                self.scroll_rows(n.signum(), doc, lib);
            }
            self.select = Some(self.pos.block);
        }
    }
    fn scroll_rows(&mut self, n: isize, doc: &Doc, lib: &mut Library) {
        let mut i = self.pos.block;
        let mut y = self.pos.row as isize + n;
        while y < 0 && i > 0 {
            i -= 1;
            y += self.rows(doc, i, lib) as isize
        }
        while i + 1 < doc.blocks.len() {
            let len = self.rows(doc, i, lib) as isize;
            if y < len {
                break;
            }
            y -= len;
            i += 1
        }
        self.pos = Anchor {
            block: i,
            row: (y.max(0) as usize).min(self.rows(doc, i, lib) - 1),
        };
    }
    pub fn end(&mut self, doc: &Doc, lib: &mut Library) {
        self.jump(doc.blocks.len() - 1);
        self.pos.row = self.rows(doc, self.pos.block, lib) - 1;
        self.scroll_rows(1 - self.rect.height as isize, doc, lib);
    }
    fn reveal(&mut self, i: usize, doc: &Doc, lib: &mut Library) {
        self.jump(i);
        if self.visual_anchor.is_some_and(|anchor| anchor < i) {
            let lines = self.block(doc, i, lib).lines.len() as isize;
            let height = self.rect.height as isize;
            if lines < height {
                self.scroll_rows(lines - height, doc, lib);
            }
        }
    }
    pub fn select_block(&mut self, i: usize, doc: &Doc, lib: &mut Library) {
        self.select = Some(i);
        let Some((_, y)) = self.visible.iter().find(|(b, _)| *b == i).copied() else {
            self.reveal(i, doc, lib);
            return;
        };
        let height = self.rect.height.max(1) as isize;
        let len = self.rows(doc, i, lib) as isize;
        if y < 0 || len >= height {
            self.jump(i)
        } else if y + len > height {
            self.scroll_rows(y + len - height, doc, lib)
        }
    }
    pub fn media(&self, doc: &Doc) -> Option<Preview> {
        let mut keys = vec![];
        let mut closest = ((usize::MAX, usize::MAX), 0);
        for i in 0..doc.blocks.len() {
            let raw = doc.raw(i);
            let uncached;
            let r = if let Some(r) = self.cache.peek(&i) {
                r
            } else {
                if !raw.contains(['[', '<', '$', '~', char::from(96), '\\']) {
                    continue;
                }
                // Do not run a syntax highlighter over unrelated code to open a picture.
                if !rich::may_have_visual(raw) {
                    continue;
                }
                uncached = Render::new(doc, i, self.width);
                &uncached
            };
            for d in &r.art {
                let Some(range) = d.lines_in_row() else {
                    continue;
                };
                let dist = (
                    i.abs_diff(self.current()),
                    if i == self.current() {
                        self.pos
                            .row
                            .clamp(range.start, range.end - 1)
                            .abs_diff(self.pos.row)
                    } else {
                        0
                    },
                );
                if dist < closest.0 || dist == closest.0 && i < self.current() {
                    closest = (dist, keys.len())
                }
                keys.push(d.key(doc.dir()))
            }
        }
        (!keys.is_empty()).then(|| Preview::new(keys, closest.1))
    }
    pub fn assets<'a>(&'a self, doc: &'a Doc) -> impl Iterator<Item = PathBuf> + 'a {
        self.visible
            .iter()
            .filter_map(|(i, _)| self.cache.peek(i))
            .flat_map(|r| &r.art)
            .filter_map(|d| d.local_path(doc.dir()))
    }
    pub fn invalidate_media(&mut self, doc: &Doc, path: &Path) -> bool {
        let targets: Vec<_> = self
            .cache
            .iter()
            .filter(|(_, r)| {
                r.art
                    .iter()
                    .any(|d| d.local_path(doc.dir()).as_deref() == Some(path))
            })
            .map(|(i, _)| *i)
            .collect();
        let hit = !targets.is_empty();
        for i in targets {
            self.cache.pop(&i);
        }
        hit
    }
    pub fn snippet(&self) -> Option<String> {
        let (_, s) = self
            .visible
            .iter()
            .flat_map(|(b, y)| {
                self.cache.peek(b).into_iter().flat_map(move |r| {
                    r.snippets
                        .iter()
                        .map(move |s| ((*y + s.lines.start as isize).unsigned_abs(), s))
                })
            })
            .min_by_key(|(d, _)| *d)?;
        Some(s.source.to_string())
    }
    fn content_rect(&self) -> Rect {
        let mut area = self.rect;
        let margin = 2.min(area.width.saturating_sub(1) / 2);
        area.x += margin;
        area.width -= 2 * margin;
        area
    }

    pub fn draw(
        &mut self,
        f: &mut Frame,
        doc: &Doc,
        lib: &mut Library,
        images: &mut Vec<Placement>,
        assets: &mut Vec<PathBuf>,
        edit: Option<&mut EditSpan>,
    ) {
        let mut r = self.content_rect();
        if r.is_empty() {
            return;
        }
        let edit = edit.map(|span| {
            span.prepare(doc, lib, r.width as usize);
            &*span
        });
        let selecting = edit.is_none() && self.select.is_some();
        if selecting {
            r.x = self.rect.right() - r.width;
        }
        let w = (r.width as usize).max(1);
        if self.width != w {
            self.width = w;
            self.reset()
        }
        let n = doc.blocks.len();
        self.pos.block = self.pos.block.min(n - 1);
        self.select = self.select.map(|i| i.min(n - 1));
        self.visual_anchor = self.visual_anchor.map(|i| i.min(n - 1));
        self.anchor_media(doc, lib);
        let top_rows = if selecting && self.select == Some(self.pos.block) {
            self.block(doc, self.pos.block, lib).lines.len()
        } else {
            self.rows(doc, self.pos.block, lib)
        };
        self.pos.row = self.pos.row.min(top_rows - 1);
        let mut y = -(self.pos.row as isize);
        let mut i = self.pos.block;
        // A resize or a newly decoded image can push a selected block below the fold.
        if let Some(sel) = self.select {
            let sel = edit.map_or(sel, |span| span.blocks.start);
            let mut before = y;
            let mut k = i;
            while k < sel && before < r.height as isize {
                before += self.rows(doc, k, lib) as isize;
                k += 1
            }
            if let Some(span) = edit {
                let room = (r.height - self.grid_area(0, span.lines).height) as isize;
                if sel == n && before + 1 > room {
                    self.pos = Anchor {
                        block: n - 1,
                        row: self.rows(doc, n - 1, lib) - 1,
                    };
                    self.scroll_rows((2 - room).min(0), doc, lib);
                } else if sel < i || before + span.lead() > room {
                    self.pos = Anchor { block: sel, row: 0 };
                    self.scroll_rows((span.lead() - room).min(0), doc, lib);
                }
                if sel == n && room < 2 {
                    i = n;
                    y = 0;
                } else {
                    i = self.pos.block;
                    y = -(self.pos.row as isize);
                }
            } else if sel < i || before >= r.height as isize {
                self.reveal(sel, doc, lib);
                i = self.pos.block;
                y = -(self.pos.row as isize);
            }
        }
        let previous = std::mem::take(&mut self.visible);
        let rail = selection::Rail {
            area: Rect::new(self.rect.x, r.y, r.x - self.rect.x, r.height),
            blocks: self.selected_blocks(),
            cursor: self.current(),
        };
        let mut pending = edit;
        let mut measured = r;
        while i <= n && y < r.height as isize {
            if let Some(span) = pending
                && span.blocks.start == i
            {
                pending = None;
                if !span.blocks.is_empty() {
                    self.visible.push((i, y));
                }
                let top = y + isize::from(i == n && y > 0);
                let area = self.grid_area(top.max(0) + span.lead(), span.lines);
                self.edit_rect = area;
                if let Some(prefix) = span.prefix() {
                    prefix.paint(
                        f,
                        doc,
                        r,
                        (area.y - r.y) as isize - span.lead(),
                        images,
                        assets,
                    );
                }
                y = (area.bottom() - r.y) as isize + 1;
                if let Some(suffix) = span.suffix()
                    && y < r.height as isize
                {
                    suffix.paint(f, doc, r, y, images, assets);
                    y += suffix.lines.len() as isize + 1;
                }
                i = span.blocks.end;
                continue;
            }
            if i >= n {
                break;
            }
            self.visible.push((i, y));
            let h = self.rows(doc, i, lib);
            let block = self.block(doc, i, lib);
            let selected = selecting && rail.blocks.contains(&i);
            // Keep scheduling the visible work, but don't place captions at
            // provisional coordinates while ffprobe is finding the first size.
            if edit.is_none()
                && let Some(start) = block
                    .art
                    .iter()
                    .filter(|d| d.measuring())
                    .map(|d| d.band().start)
                    .min()
            {
                let row = (y + start as isize).max(0);
                if row < measured.height as isize {
                    let row = row as u16;
                    measured.height = row;
                    f.render_widget(
                        Line::from("Measuring media…".fg(palette::SUBTEXT0)),
                        Rect::new(r.x, r.y + row, r.width, 1),
                    );
                }
            }
            if selected && y < measured.height as isize {
                rail.draw(f, i, y, block.lines.len(), h);
            }
            block.paint(f, doc, measured, y, images, assets);
            if selecting && !selected {
                for line in y.max(0)..(y + block.lines.len() as isize).min(measured.height as isize)
                {
                    palette::mute_row(
                        f.buffer_mut(),
                        Rect::new(r.x, r.y + line as u16, r.width, 1),
                    );
                }
            }
            y += h as isize;
            i += 1;
        }
        // Only visible blocks pin textures. Library retains recently used ones
        // under its byte budget and checks file identity when they come back.
        for (old, _) in previous {
            if !(self.pos.block..i).contains(&old)
                && self.cache.peek(&old).is_some_and(|r| !r.art.is_empty())
            {
                self.cache.pop(&old);
            }
        }
    }
    pub fn grid_area(&self, y: isize, lines: usize) -> Rect {
        let r = self.content_rect();
        let h = (lines + 3).max(7).min(r.height as usize) as u16;
        Rect::new(r.x, r.y + (y.max(0) as u16).min(r.height - h), r.width, h)
    }
}

#[cfg(test)]
mod media_tests;
