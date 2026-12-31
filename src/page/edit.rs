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

impl super::Page {
    pub(super) fn edit_start(
        &mut self,
        span: &EditSpan,
        doc: &Doc,
        lib: &mut Library,
    ) -> super::Anchor {
        use super::Anchor;
        let n = doc.blocks.len();
        let selected = span.blocks.start;
        let room = (self.rect.height - self.grid_area(0, span.lines).height) as isize;
        self.viewport(doc, lib).clamp_top();
        let before = self.viewport(doc, lib).row_of(selected);
        if selected == n && before + 1 > room {
            let rows = super::entry(&mut self.cache, &mut self.file, self.width, doc, n - 1, lib)
                .borrow()
                .height();
            self.reader.top = Anchor {
                block: n - 1,
                row: rows - 1,
            };
            self.viewport(doc, lib).pan((2 - room).min(0));
        } else if selected < self.reader.top.block || before + span.lead() > room {
            self.reader.top = Anchor {
                block: selected,
                row: 0,
            };
            self.viewport(doc, lib).pan((span.lead() - room).min(0));
        }
        if selected == n && room < 2 {
            Anchor { block: n, row: 0 }
        } else {
            self.reader.top
        }
    }
}
