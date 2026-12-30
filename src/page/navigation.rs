use super::*;
use std::time::{Duration, Instant};

pub struct Jump {
    pub preview: Option<(usize, usize)>,
    pub note: Option<String>,
    pub id: usize,
    pub pos: Anchor,
    pub select: Option<usize>,
    follow: bool,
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
            p.pos.block = shift(p.pos.block);
            p.select = p.select.map(&shift);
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
            .filter(|(to, pos)| *pos == self.pos && self.select.is_none_or(|s| s == to.block))
            .map(|(to, _)| to)
    }
    pub fn current_heading(&self, doc: &Doc) -> usize {
        let anchor = self.target().unwrap_or_else(|| {
            self.select
                .map_or(self.pos, |block| Anchor { block, row: 0 })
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
            pos: self.pos,
            select: self.select,
            follow: self.follow_selection,
            destination: self.target(),
        }
    }
    pub fn restore(&mut self, point: Jump) {
        self.pos = point.pos;
        self.pin = None;
        self.select = point.select;
        self.visual_anchor = None;
        self.follow_selection = point.follow;
        self.jumps.flash(
            point.destination.unwrap_or(Anchor {
                block: point.select.unwrap_or(point.pos.block),
                row: if point.select.is_some() {
                    0
                } else {
                    point.pos.row
                },
            }),
            self.pos,
        );
    }
    pub fn locate(&mut self, doc: &Doc, entry: usize, lib: &mut Library) -> Anchor {
        let h = &doc.anchors.entries()[entry];
        let mut block = doc.at_byte(h.offset);
        if !doc.md {
            return Anchor { block, row: 0 };
        }
        let doc_start = doc.blocks[block].bytes.start;
        let mut row = self
            .block(doc, block, lib)
            .document
            .as_ref()
            .and_then(|layout| doc.anchors.row(entry, doc_start, layout))
            .unwrap_or(0);
        while block + 1 < doc.blocks.len() && self.block(doc, block, lib).lines().len() <= row {
            row = 0;
            block += 1;
        }
        Anchor { block, row }
    }
    pub fn land(&mut self, target: Anchor, doc: &Doc, lib: &mut Library, context: bool) {
        self.pin = None;
        self.visual_anchor = None;
        self.jump(target.block);
        self.pos = target;
        self.follow_selection = false;
        if context {
            let height = self.rect.height as isize;
            let margin = height / 5;
            let mut missing = height - margin + target.row as isize;
            for i in target.block..doc.blocks.len() {
                if missing <= 0 {
                    break;
                }
                missing -= self.rows(doc, i, lib) as isize;
            }
            self.scroll_rows(-margin - missing.max(0), doc, lib);
        }
        self.jumps.flash(target, self.pos);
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
