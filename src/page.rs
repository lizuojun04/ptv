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
mod file;
mod find;
mod navigation;
pub use navigation::{Jump, paint_mark};
pub use pt_reader::Anchor;
use pt_reader::{Extent, Reader, Viewport};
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
    if let Some(format) = doc.format() {
        lib.open_as(format, raw, w as u16, doc.dir())
    } else if doc.md || doc.media {
        lib.open(&source(doc, raw, offset), w as u16, doc.dir())
    } else {
        let lang = doc
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("");
        let clean = rich::clean(raw.trim_start_matches('\u{feff}'));
        View::plain(
            rich::code(&clean, lang)
                .into_iter()
                .flat_map(|row| rich::wrap(row, w))
                .collect(),
        )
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

fn entry<'a>(
    cache: &'a mut LruCache<usize, Block>,
    file: &mut file::FileView,
    width: usize,
    doc: &Doc,
    i: usize,
    lib: &mut Library,
) -> &'a Block {
    let block = cache.get_or_insert_mut(i, || file.block(doc, i, width, lib));
    lib.reflow(block, width as u16, doc.dir());
    block
}

fn extent(doc: &Doc, i: usize, view: &View) -> Extent {
    Extent {
        rows: view.height(),
        gap: usize::from(doc.flow() && i + 1 < doc.blocks.len()),
    }
}

pub struct Page {
    pub id: usize,
    pub reader: Reader,
    pub(crate) history: HashMap<usize, Anchor>,
    pub jumps: navigation::History,
    cache: LruCache<usize, Block>,
    file: file::FileView,
    find: find::Find,
    pin: Option<(Anchor, pt_render::Anchor, usize)>,
    width: usize,
    pub rect: Rect,
    pub edit_rect: Rect,
    pub visible: Vec<(usize, isize)>,
    previous: Vec<(usize, isize)>,
    visible_height: u16,
    pub media_error: Option<&'static str>,
}
impl Page {
    pub fn new(id: usize) -> Self {
        Self {
            id,
            reader: Reader::default(),
            history: HashMap::new(),
            jumps: Default::default(),
            pin: None,
            file: Default::default(),
            find: Default::default(),
            cache: LruCache::new(384.try_into().unwrap()),
            width: 80,
            rect: Rect::default(),
            edit_rect: Rect::default(),
            visible: vec![],
            previous: vec![],
            visible_height: 0,
            media_error: None,
        }
    }
    pub fn duplicate(&self) -> Self {
        let mut next = Self::new(self.id);
        next.history = self.history.clone();
        next.reader.top = self.reader.top;
        next
    }
    pub fn select_middle(&mut self) {
        self.reader
            .select_middle(&self.visible, self.visible_height.into());
    }
    pub fn open(&mut self, id: usize) {
        if id == self.id {
            return;
        }
        self.history.insert(self.id, self.reader.top);
        self.clear_find();
        self.id = id;
        self.file = Default::default();
        self.jumps.clear_marker();
        self.reader.top = self.history.remove(&id).unwrap_or_default();
        self.reader.read();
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
            let candidate = next.blocks.at_line(old.blocks[i].line);
            if next.raw(candidate) == old.raw(i) {
                return candidate;
            }
            // Keep the same paragraph on screen when an agent inserts material above it.
            let offset = old.blocks[i].bytes.start;
            let same_end = suffix();
            if old.text.len() - offset <= same_end {
                return next
                    .blocks
                    .at_byte(next.text.len() - (old.text.len() - offset));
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
            self.find.moved(shift);
            self.reader.remap(shift);
            if old.reading.is_some() || next.reading.is_some() {
                self.file.reload();
                self.reset()
            } else if old.refs != next.refs || old.media || !old.anchors.same_notes(&next.anchors) {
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
    pub fn viewport<'a>(
        &'a mut self,
        doc: &'a Doc,
        lib: &'a mut Library,
    ) -> Viewport<'a, impl FnMut(usize) -> Extent + 'a> {
        let (cache, width, file) = (&mut self.cache, self.width, &mut self.file);
        self.reader
            .viewport(doc.blocks.len(), self.rect.height.into(), move |i| {
                let view = entry(cache, file, width, doc, i, lib).borrow();
                extent(doc, i, &view)
            })
    }

    fn remember_position(&mut self) {
        self.pin = None;
        if self.reader.top.row == 0 {
            return;
        }
        if let Some(block) = self.cache.peek(&self.reader.top.block)
            && let Some(layout) = &block.borrow().document
            && layout.media().iter().any(|d| d.status() == Status::Pending)
        {
            self.pin = Some((
                self.reader.top,
                layout.anchor(self.reader.top.row),
                layout.height(),
            ));
        }
    }
    fn anchor_media(&mut self, doc: &Doc, lib: &mut Library) {
        let Some((pos, pin, height)) = self.pin.take() else {
            return;
        };
        if pos != self.reader.top {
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
        self.reader.top.row = row;
        // A document anchor stops at its first row. A page may scroll further
        // into the preceding block to keep the following caption in place.
        let target = pos.row as isize + change;
        if row == 0 && target < 0 && self.reader.cursor().is_none() {
            self.viewport(doc, lib).pan(target)
        }
    }
    pub fn media(&self, doc: &Doc, renderer: &Renderer) -> Option<Preview> {
        if !doc.flow() && !doc.media {
            return self.full_file(doc);
        }
        let mut keys = vec![];
        let mut closest = ((usize::MAX, usize::MAX), 0);
        for &i in doc.media_candidates() {
            let raw = doc.raw(i);
            let mut visit = |index, range: std::ops::Range<usize>| {
                let dist = (
                    i.abs_diff(self.reader.current()),
                    if i == self.reader.top.block {
                        self.reader
                            .top
                            .row
                            .clamp(range.start, range.end - 1)
                            .abs_diff(self.reader.top.row)
                    } else {
                        0
                    },
                );
                if dist < closest.0 || dist == closest.0 && i < self.reader.current() {
                    closest = (dist, index)
                }
            };
            if let Some(r) = self.cache.peek(&i) {
                if let Some(layout) = r.borrow().document.as_ref() {
                    Key::collect(layout, doc.dir(), doc.format(), &mut keys, visit);
                }
            } else if let Some(format) = doc.format() {
                if raw.as_bytes().windows(4).any(|s| {
                    s.eq_ignore_ascii_case(b"<img")
                        || s.eq_ignore_ascii_case(b"<vid")
                        || s.eq_ignore_ascii_case(b"<pre")
                }) {
                    let layout = renderer.render_as(
                        format,
                        raw,
                        self.width as u16,
                        doc.dir().to_string_lossy(),
                    );
                    Key::collect(&layout, doc.dir(), doc.format(), &mut keys, visit);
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
                Key::collect(&layout, doc.dir(), doc.format(), &mut keys, visit);
            }
        }
        if keys.is_empty() {
            if pt_render::Format::from_path(&doc.path) == Some(pt_render::Format::Html) {
                self.full_file(doc)
            } else {
                None
            }
        } else {
            Some(Preview::new(keys, closest.1))
        }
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
        let selecting = edit.is_none() && self.reader.cursor().is_some();
        let w = (r.width as usize).max(1);
        if self.width != w {
            self.find.invalidate();
            self.width = w;
            if !doc.md && !doc.media {
                self.file.resize();
                self.reset()
            }
        }
        let n = doc.blocks.len();
        self.anchor_media(doc, lib);
        if edit.is_none() {
            self.locate_hit(doc, lib);
        }
        let start = if let Some(span) = edit {
            self.edit_start(span, doc, lib)
        } else {
            self.viewport(doc, lib).fit();
            self.reader.top
        };
        let mut i = start.block;
        let mut y = -(start.row as isize);
        std::mem::swap(&mut self.previous, &mut self.visible);
        self.visible.clear();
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
            let entry = entry(&mut self.cache, &mut self.file, self.width, doc, i, lib);
            let rows = (-y).max(0) as usize..(r.height as isize - y) as usize;
            lib.fill(entry, doc.dir(), rows.clone());
            let block = entry.borrow();
            let size = extent(doc, i, &block);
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
            block.paint(f, measured, y, images, assets);
            if block.has_media() && error.is_none() {
                error = block.error(rows)
            }
            if selecting {
                let decoration = self.reader.decoration(i, y, size, measured.height.into());
                selection::paint(f.buffer_mut(), self.rect.x, measured, decoration);
            }
            if edit.is_none() {
                self.find
                    .paint(f.buffer_mut(), measured, i, y, &block, &self.file);
            }
            y += size.total() as isize;
            i += 1;
        }
        self.visible_height = y.clamp(0, measured.height as isize) as u16;
        self.media_error = error;
        self.remember_position();
        // Only visible blocks pin textures. Library retains recently used ones
        // under its byte budget and checks file identity when they come back.
        for &(old, _) in &self.previous {
            if !(self.reader.top.block..i).contains(&old)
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
