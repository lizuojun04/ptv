use crate::{
    doc::Doc,
    graphics::{Mode, Placement},
    palette, rich,
    visual::{Block, Key, Library, Preview, View},
};
use lru::LruCache;
use pt_render::{Renderer, Status};
use ratatui::prelude::*;
use std::{borrow::Cow, cell::Ref};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

mod edit;
mod navigation;
mod scroll;
pub use navigation::{Jump, paint_mark};
mod hints;
pub use hints::Hints;
mod selection;
pub use edit::EditSpan;

fn source<'a>(doc: &Doc, raw: &'a str, offset: usize) -> Cow<'a, str> {
    let raw = doc.anchors.block(raw, offset);
    if !doc.refs.is_empty()
        && raw.contains('[')
        && !raw.trim_start().starts_with(['~', '`'])
        && !pt_render::markdown::html_document(&raw)
    {
        format!("{raw}\n{}", doc.refs).into()
    } else {
        raw
    }
}
fn render(doc: &Doc, raw: &str, offset: usize, w: usize, lib: &mut Library) -> Block {
    if doc.md || doc.media {
        lib.open(&source(doc, raw, offset), w as u16, doc.dir())
    } else {
        View::plain(rich::wrap(
            Line::from(rich::clean(raw.trim_start_matches('\u{feff}'))),
            w,
        ))
    }
}
impl View {
    fn paint(
        &self,
        f: &mut Frame,
        r: Rect,
        y: isize,
        images: &mut Vec<Placement>,
        assets: &mut Vec<PathBuf>,
    ) {
        let start = (-y).max(0) as usize;
        let end = (r.height as isize - y).max(0) as usize;
        if let Some(layout) = &self.document
            && layout.renderer().mode() == Mode::Mono
        {
            let offset = y.max(0) as u16;
            let area = Rect::new(
                r.x,
                r.y + offset,
                r.width,
                (r.height.saturating_sub(offset) as usize).min(self.height().saturating_sub(start))
                    as u16,
            );
            layout.paint(f, area, start, images);
            assets.extend(self.assets().cloned());
            return;
        }
        // Keep semantic colors until the page has marked unselected rows as
        // dim. The application resolves the theme once for the whole frame.
        for (idx, line) in self.lines().iter().enumerate().take(end).skip(start) {
            f.render_widget(
                line,
                Rect::new(r.x, r.y + (y + idx as isize) as u16, r.width, 1),
            );
        }
        if let Some(layout) = &self.document {
            for d in layout.visible(start..end) {
                d.paint(f, r, y, images)
            }
            assets.extend(self.assets().cloned());
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Anchor {
    pub block: usize,
    pub row: usize,
}

pub struct Page {
    pub id: usize,
    pub pos: Anchor,
    pub select: Option<usize>,
    pub visual_anchor: Option<usize>,
    follow_selection: bool,
    history: HashMap<usize, Anchor>,
    pub jumps: navigation::History,
    cache: LruCache<usize, Block>,
    pin: Option<(Anchor, pt_render::Anchor, usize)>,
    width: usize,
    pub rect: Rect,
    pub edit_rect: Rect,
    pub visible: Vec<(usize, isize)>,
    visible_height: u16,
    pub media_error: Option<&'static str>,
}
impl Page {
    pub fn new(id: usize) -> Self {
        Self {
            id,
            pos: Anchor::default(),
            select: None,
            visual_anchor: None,
            follow_selection: false,
            history: HashMap::new(),
            jumps: Default::default(),
            pin: None,
            cache: LruCache::new(384.try_into().unwrap()),
            width: 80,
            rect: Rect::default(),
            edit_rect: Rect::default(),
            visible: vec![],
            visible_height: 0,
            media_error: None,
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
        self.jumps.clear_marker();
        self.pos = self.history.remove(&id).unwrap_or_default();
        self.select = None;
        self.visual_anchor = None;
        self.reset()
    }
    pub fn forget(&mut self, id: usize) {
        self.history.remove(&id);
        self.jumps.forget(id);
    }
    pub fn reset(&mut self) {
        self.pin = None;
        self.cache.clear();
        self.visible.clear()
    }
    pub fn jump(&mut self, idx: usize) {
        self.pos = Anchor { block: idx, row: 0 };
        if self.select.is_some() {
            self.select = Some(idx);
            self.follow_selection = true;
        }
    }
    pub fn moved(&mut self, id: usize, old: &Doc, next: &Doc) {
        let tail = std::cell::OnceCell::new();
        let suffix = || {
            *tail.get_or_init(|| {
                old.text
                    .as_bytes()
                    .iter()
                    .rev()
                    .zip(next.text.as_bytes().iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count()
            })
        };
        let matches = std::cell::OnceCell::new();
        let shift = |i: usize| {
            let i = i.min(old.blocks.len() - 1);
            let candidate = next.at_line(old.blocks[i].line);
            if next.raw(candidate) == old.raw(i) {
                return candidate;
            }
            // Keep the same paragraph on screen when an agent inserts material above it.
            let offset = old.blocks[i].bytes.start;
            let same_end = suffix();
            if old.text.len() - offset <= same_end {
                return next.at_byte(next.text.len() - (old.text.len() - offset));
            }
            let map = matches.get_or_init(|| {
                let mut map = HashMap::<&str, Vec<usize>>::new();
                for j in 0..next.blocks.len() {
                    map.entry(next.raw(j)).or_default().push(j);
                }
                map
            });
            let Some(found) = map.get(old.raw(i)) else {
                return candidate;
            };
            let j = found.partition_point(|&x| x < candidate);
            found[j.saturating_sub(1)..(j + 1).min(found.len())]
                .iter()
                .min_by_key(|&&x| x.abs_diff(candidate))
                .copied()
                .unwrap_or(candidate)
        };
        self.jumps.remap(id, shift);
        if self.id == id {
            self.jumps.clear_marker();
            self.pos.block = shift(self.pos.block);
            self.select = self.select.map(shift);
            self.visual_anchor = self.visual_anchor.map(shift);
            if old.refs != next.refs || old.media || !old.anchors.same_notes(&next.anchors) {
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
    fn entry(&mut self, doc: &Doc, i: usize, lib: &mut Library) -> &Block {
        let block = self.cache.get_or_insert_mut(i, || {
            render(doc, doc.raw(i), doc.blocks[i].bytes.start, self.width, lib)
        });
        lib.reflow(block, self.width as u16, doc.dir());
        block
    }
    fn block(&mut self, doc: &Doc, i: usize, lib: &mut Library) -> Ref<'_, View> {
        self.entry(doc, i, lib).borrow()
    }
    fn remember_position(&mut self) {
        self.pin = None;
        if self.pos.row == 0 {
            return;
        }
        if let Some(block) = self.cache.peek(&self.pos.block)
            && let Some(layout) = &block.borrow().document
            && layout.media().iter().any(|d| d.status() == Status::Pending)
        {
            self.pin = Some((self.pos, layout.anchor(self.pos.row), layout.height()));
        }
    }
    fn anchor_media(&mut self, doc: &Doc, lib: &mut Library) {
        let Some((pos, pin, height)) = self.pin.take() else {
            return;
        };
        if pos != self.pos {
            return;
        }
        let Some(block) = self.cache.peek(&pos.block) else {
            return;
        };
        let (row, change) = {
            let view = block.borrow();
            let Some(layout) = &view.document else { return };
            (
                if pos.row == height {
                    layout.height()
                } else {
                    layout.locate(pin)
                },
                layout.height() as isize - height as isize,
            )
        };
        if change == 0 && row == pos.row {
            return;
        }
        self.pos.row = row;
        // A document anchor stops at its first row. A page may scroll further
        // into the preceding block to keep the following caption in place.
        let target = pos.row as isize + change;
        if row == 0 && target < 0 && self.select.is_none() {
            self.scroll_rows(target, doc, lib)
        }
    }
    fn rows(&mut self, doc: &Doc, i: usize, lib: &mut Library) -> usize {
        self.block(doc, i, lib).height() + usize::from(doc.md && i + 1 < doc.blocks.len())
    }
    pub fn media(&self, doc: &Doc, renderer: &Renderer) -> Option<Preview> {
        if !doc.md && !doc.media {
            let format = pt_render::Format::from_path(&doc.path)?;
            let item = pt_render::Embed::standalone(format, doc.text.clone());
            return Some(Preview::new(vec![Key::Embedded(item, doc.dir().into())], 0));
        }
        let mut keys = vec![];
        let mut closest = ((usize::MAX, usize::MAX), 0);
        for &i in doc.media_candidates() {
            let raw = doc.raw(i);
            let mut visit = |index, range: std::ops::Range<usize>| {
                let dist = (
                    i.abs_diff(self.current()),
                    if i == self.pos.block {
                        self.pos
                            .row
                            .clamp(range.start, range.end - 1)
                            .abs_diff(self.pos.row)
                    } else {
                        0
                    },
                );
                if dist < closest.0 || dist == closest.0 && i < self.current() {
                    closest = (dist, index)
                }
            };
            if let Some(r) = self.cache.peek(&i) {
                if let Some(layout) = r.borrow().document.as_ref() {
                    Key::collect(layout, doc.dir(), &mut keys, visit);
                }
            } else if !renderer.plugins().may_have_visual(raw) {
                if let Some(item) =
                    pt_render::Embed::fence(doc.text.clone(), doc.blocks[i].bytes.clone())
                {
                    visit(keys.len(), 0..1);
                    keys.push(Key::Embedded(item, doc.dir().into()));
                }
            } else {
                let layout = renderer.render(
                    source(doc, raw, doc.blocks[i].bytes.start),
                    self.width as u16,
                    doc.dir().to_string_lossy(),
                );
                Key::collect(&layout, doc.dir(), &mut keys, visit);
            }
        }
        (!keys.is_empty()).then(|| Preview::new(keys, closest.1))
    }
    pub fn assets(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.visible
            .iter()
            .filter_map(|(i, _)| self.cache.peek(i))
            .flat_map(|block| block.borrow().assets().cloned().collect::<Vec<_>>())
    }
    pub fn invalidate_media(&mut self, path: &Path) -> bool {
        let targets: Vec<_> = self
            .cache
            .iter()
            .filter(|(_, r)| r.borrow().assets().any(|p| p == path))
            .map(|(i, _)| *i)
            .collect();
        let hit = !targets.is_empty();
        for i in targets {
            self.cache.pop(&i);
        }
        hit
    }
    pub fn snippet(&self) -> Option<String> {
        self.visible
            .iter()
            .filter_map(|(b, y)| {
                let view = self.cache.peek(b)?.borrow();
                view.document
                    .as_ref()?
                    .snippets()
                    .iter()
                    .map(|s| {
                        (
                            (*y + s.lines.start as isize).unsigned_abs(),
                            s.source.clone(),
                        )
                    })
                    .min_by_key(|(d, _)| *d)
            })
            .min_by_key(|(d, _)| *d)
            .map(|(_, source)| source.to_string())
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
        let r = self.content_rect();
        if r.is_empty() {
            return;
        }
        let edit = edit.map(|span| {
            span.prepare(doc, lib, r.width as usize);
            &*span
        });
        let selecting = edit.is_none() && self.select.is_some();
        let w = (r.width as usize).max(1);
        if self.width != w {
            self.width = w;
            if !doc.md && !doc.media {
                self.reset()
            }
        }
        let n = doc.blocks.len();
        self.pos.block = self.pos.block.min(n - 1);
        self.select = self.select.map(|i| i.min(n - 1));
        self.visual_anchor = self.visual_anchor.map(|i| i.min(n - 1));
        self.anchor_media(doc, lib);
        let top_rows = if selecting && self.select == Some(self.pos.block) {
            self.block(doc, self.pos.block, lib).height()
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
            } else {
                self.keep_visible(sel, before, doc, lib);
                i = self.pos.block;
                y = -(self.pos.row as isize);
            }
        }
        let previous = std::mem::take(&mut self.visible);
        let margin = r.x - self.rect.x;
        let mut rail = selection::Rail {
            area: Rect::new(self.rect.x, r.y, margin, r.height),
            blocks: self.selected_blocks(),
            cursor: self.current(),
        };
        let mut pending = edit;
        let mut measured = r;
        let mut error = None;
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
                    prefix.paint(f, r, (area.y - r.y) as isize - span.lead(), images, assets);
                }
                y = (area.bottom() - r.y) as isize + 1;
                if let Some(suffix) = span.suffix()
                    && y < r.height as isize
                {
                    suffix.paint(f, r, y, images, assets);
                    y += suffix.height() as isize + 1;
                }
                i = span.blocks.end;
                continue;
            }
            if i >= n {
                break;
            }
            self.visible.push((i, y));
            let entry = self.entry(doc, i, lib);
            let rows = (-y).max(0) as usize..(r.height as isize - y) as usize;
            lib.fill(entry, doc.dir(), rows.clone());
            let block = entry.borrow();
            let h = block.height() + usize::from(doc.md && i + 1 < n);
            let selected = selecting && rail.blocks.contains(&i);
            // Keep scheduling the visible work, but don't place captions at
            // provisional coordinates while ffprobe is finding the first size.
            if edit.is_none()
                && let Some(start) = block.measuring(rows.clone())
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
            if selected {
                rail.area.height = measured.height;
                rail.draw(f, i, y, h);
            }
            block.paint(f, measured, y, images, assets);
            if block.has_media() && error.is_none() {
                error = block.error(rows)
            }
            if selecting && !selected {
                for line in y.max(0)..(y + block.height() as isize).min(measured.height as isize) {
                    palette::mute_row(
                        f.buffer_mut(),
                        Rect::new(r.x, r.y + line as u16, r.width, 1),
                    );
                }
            }
            y += h as isize;
            i += 1;
        }
        self.visible_height = y.clamp(0, measured.height as isize) as u16;
        self.media_error = error;
        self.remember_position();
        // Only visible blocks pin textures. Library retains recently used ones
        // under its byte budget and checks file identity when they come back.
        for (old, _) in previous {
            if !(self.pos.block..i).contains(&old)
                && self
                    .cache
                    .peek(&old)
                    .is_some_and(|r| r.borrow().has_media())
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
