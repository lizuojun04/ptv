use super::*;
use std::time::{Duration, Instant};

pub struct Jump {
    pub preview: Option<(usize, usize)>,
    pub note: Option<String>,
    pub id: usize,
    reader: Reader,
    pub destination: Option<Anchor>,
}

#[derive(Default)]
pub struct History {
    pub back: Vec<Jump>,
    pub forward: Vec<Jump>,
    highlight: Option<Instant>,
    target: Option<(Anchor, Anchor)>,
}

impl History {
    pub(super) fn highlighting(&self) -> bool {
        self.highlight.is_some()
    }
    pub fn clear_marker(&mut self) {
        self.target = None;
        self.highlight = None
    }
    pub fn flash(&mut self, anchor: Anchor, pos: Anchor) {
        self.target = Some((anchor, pos));
        self.highlight = Some(Instant::now());
    }
    pub fn expire(&mut self) -> bool {
        self.highlight
            .take_if(|t| t.elapsed() >= Duration::from_millis(800))
            .is_some()
    }
    pub fn forget(&mut self, id: usize) {
        self.forward.retain(|p| p.id != id);
        self.back.retain(|p| p.id != id);
    }
    pub fn remap(&mut self, id: usize, shift: impl Fn(usize) -> usize) {
        for p in self
            .forward
            .iter_mut()
            .chain(&mut self.back)
            .filter(|p| p.id == id)
        {
            p.reader.remap(&shift);
            if let Some(a) = &mut p.destination {
                a.block = shift(a.block)
            }
        }
    }
}

impl Page {
    fn target(&self) -> Option<Anchor> {
        self.jumps
            .target
            .filter(|(to, pos)| {
                *pos == self.reader.top && self.reader.cursor().is_none_or(|s| s == to.block)
            })
            .map(|(to, _)| to)
    }
    pub fn current_heading(&self, doc: &Doc) -> usize {
        let anchor = self.target().unwrap_or_else(|| {
            self.reader
                .cursor()
                .map_or(self.reader.top, |block| Anchor { block, row: 0 })
        });
        let first = doc.heads.partition_point(|h| h.block < anchor.block);
        let end = doc.heads.partition_point(|h| h.block <= anchor.block);
        if first + 1 >= end {
            return end.saturating_sub(1);
        }
        if let Some(view) = self.cache.peek(&anchor.block)
            && let Some(layout) = &view.borrow().document
        {
            let (mut lo, mut hi) = (first, end);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if layout
                    .heading_row(mid - first)
                    .is_some_and(|y| y <= anchor.row)
                {
                    lo = mid + 1
                } else {
                    hi = mid
                }
            }
            return lo.saturating_sub(1);
        }
        first
    }
    pub fn checkpoint(&self) -> Jump {
        Jump {
            note: None,
            preview: None,
            id: self.id,
            reader: self.reader,
            destination: self.target(),
        }
    }
    pub fn restore(&mut self, point: Jump) {
        self.pin = None;
        self.reader = point.reader;
        self.reader.collapse();
        self.jumps.flash(
            point.destination.unwrap_or_else(|| {
                self.reader
                    .cursor()
                    .map_or(self.reader.top, |block| Anchor { block, row: 0 })
            }),
            self.reader.top,
        );
    }
    pub fn locate(&mut self, doc: &Doc, entry_index: usize, lib: &mut Library) -> Anchor {
        let h = &doc.anchors.entries()[entry_index];
        let mut block = doc.blocks.at_or_after(h.offset);
        if self.file.expand(block) {
            self.find.invalidate();
            self.cache.pop(&block);
        }
        if !doc.flow() {
            return Anchor { block, row: 0 };
        }
        let doc_start = doc.blocks[block].bytes.start;
        let mut row = entry(&mut self.cache, &mut self.file, self.width, doc, block, lib)
            .borrow()
            .document
            .as_ref()
            .and_then(|layout| doc.anchors.row(entry_index, doc_start, layout))
            .unwrap_or(0);
        while block + 1 < doc.blocks.len()
            && entry(&mut self.cache, &mut self.file, self.width, doc, block, lib)
                .borrow()
                .lines()
                .len()
                <= row
        {
            row = 0;
            block += 1;
        }
        Anchor { block, row }
    }
    pub fn land(&mut self, target: Anchor, doc: &Doc, lib: &mut Library, context: bool) {
        self.pin = None;
        self.viewport(doc, lib).land(target, context);
        self.jumps.flash(target, self.reader.top);
    }
    pub fn draw_jump(&self, buf: &mut Buffer) {
        if self.jumps.highlight.is_some()
            && let Some(target) = self.target()
            && self.rect.width >= 3
            && let Some((_, y)) = self.visible.iter().find(|(i, _)| *i == target.block)
        {
            paint_mark(buf, self.rect, *y + target.row as isize)
        }
    }
    pub fn hints(&self) -> Hints {
        let mut result = Hints::default();
        let area = self.content_rect();
        for &(i, y) in &self.visible {
            if let Some(view) = self.cache.peek(&i)
                && let Some(doc) = &view.borrow().document
            {
                result.collect(doc, area, y);
            }
        }
        result
    }
}

pub fn paint_mark(buf: &mut Buffer, area: Rect, y: isize) {
    if (0..area.height as isize).contains(&y) {
        buf[(area.x, area.y + y as u16)]
            .set_symbol("")
            .set_fg(palette::MINT)
            .set_style(Style::new().bold());
    }
}
