use super::{Block, Doc, Library, Ref, View, render};
use std::ops::Range;

struct Fragment {
    bytes: Range<usize>,
    width: usize,
    view: Option<Block>,
}

impl Fragment {
    fn new(bytes: Range<usize>) -> Option<Self> {
        (!bytes.is_empty()).then(|| Self {
            bytes,
            width: 0,
            view: None,
        })
    }

    fn prepare(&mut self, doc: &Doc, lib: &mut Library, width: usize) {
        if self.width != width {
            self.width = width;
            let text = doc.text[self.bytes.clone()].trim_start_matches(['\r', '\n']);
            let offset = self.bytes.end - text.len();
            self.view = Some(render(
                doc,
                text.trim_end_matches(['\r', '\n']),
                offset,
                width,
                lib,
            ));
        }
        lib.fill(self.view.as_ref().unwrap(), doc.dir(), 0..usize::MAX);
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

    pub(super) fn prefix(&self) -> Option<Ref<'_, View>> {
        self.before
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .map(|v| v.borrow())
    }

    pub(super) fn suffix(&self) -> Option<Ref<'_, View>> {
        self.after
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .map(|v| v.borrow())
    }

    pub(super) fn lead(&self) -> isize {
        self.prefix().map_or(0, |r| r.height() as isize + 1)
    }
}
