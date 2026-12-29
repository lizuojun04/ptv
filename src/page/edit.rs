use super::{Doc, Library, Render};
use std::ops::Range;

struct Fragment {
    bytes: Range<usize>,
    width: usize,
    view: Render,
}

impl Fragment {
    fn new(bytes: Range<usize>) -> Option<Self> {
        (!bytes.is_empty()).then(|| Self {
            bytes,
            width: 0,
            view: Render::default(),
        })
    }

    fn prepare(&mut self, doc: &Doc, lib: &mut Library, width: usize) {
        let raw = doc.text[self.bytes.clone()].trim_matches(['\r', '\n']);
        if self.width != width {
            self.width = width;
            self.view.render(doc, raw, width);
        }
        if lib.fill(&mut self.view.art, doc.dir()) {
            self.view.render(doc, raw, width);
        }
    }
}

pub struct EditSpan {
    pub blocks: Range<usize>,
    pub lines: usize,
    before: Option<Fragment>,
    after: Option<Fragment>,
}

impl EditSpan {
    pub fn plain(blocks: Range<usize>, lines: usize) -> Self {
        Self {
            blocks,
            lines,
            before: None,
            after: None,
        }
    }

    pub fn new(doc: &Doc, range: Range<usize>) -> Self {
        let start = doc
            .blocks
            .partition_point(|b| b.bytes.end <= range.start && !b.bytes.is_empty());
        let end = doc.blocks.partition_point(|b| b.bytes.start < range.end);
        let mut span = Self::plain(
            start..end.max(start),
            doc.text[range.clone()].split('\n').count(),
        );
        if start < end {
            span.before = Fragment::new(doc.blocks[start].bytes.start..range.start);
            span.after = Fragment::new(range.end..doc.blocks[end - 1].bytes.end);
        }
        span
    }

    pub(super) fn prepare(&mut self, doc: &Doc, lib: &mut Library, width: usize) {
        for part in self.before.iter_mut().chain(&mut self.after) {
            part.prepare(doc, lib, width)
        }
    }

    pub(super) fn prefix(&self) -> Option<&Render> {
        self.before.as_ref().map(|p| &p.view)
    }

    pub(super) fn suffix(&self) -> Option<&Render> {
        self.after.as_ref().map(|p| &p.view)
    }

    pub(super) fn lead(&self) -> isize {
        self.prefix().map_or(0, |r| r.lines.len() as isize + 1)
    }
}
