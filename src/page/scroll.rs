use super::{Anchor, Doc, Library, Page};

impl Page {
    pub(super) fn scroll_rows(&mut self, n: isize, doc: &Doc, lib: &mut Library) {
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
    pub fn select_middle(&mut self) {
        // Use the last painted rows, including wrapping and media, without a second layout.
        let middle = (self.visible_height / 2) as isize;
        let end = self.visible.partition_point(|&(_, y)| y <= middle);
        let block = self.visible[..end]
            .last()
            .map_or(self.pos.block, |&(i, _)| i);
        self.select = Some(block);
        self.follow_selection = false;
    }

    pub fn select_block(&mut self, i: usize, doc: &Doc, lib: &mut Library) {
        if self.select.is_none() {
            // Switching out of READ must not rewind a partially visible block.
            let spacer =
                i + 1 < doc.blocks.len() && self.pos.row == self.block(doc, i, lib).height();
            self.select = Some(i + usize::from(spacer));
            self.follow_selection = false;
        } else {
            if self.current() != i && i == self.pos.block {
                self.pos.row = 0;
            }
            self.follow_selection |= i < self.current();
            self.select = Some(i);
        }
    }

    pub fn scroll(&mut self, n: isize, doc: &Doc, lib: &mut Library) {
        let Some(cursor) = self.select else {
            self.scroll_rows(n, doc, lib);
            return;
        };
        let y = self
            .visible
            .iter()
            .find(|(b, _)| *b == cursor)
            .map_or(0, |&(_, y)| y.max(0));
        if cursor != self.pos.block {
            self.pos = Anchor {
                block: cursor,
                row: 0,
            };
        }
        self.scroll_rows(n, doc, lib);
        if self.pos.row == self.block(doc, self.pos.block, lib).height() {
            self.scroll_rows(n.signum(), doc, lib);
        }
        // A half-page step inside an already fully displayed block must still advance.
        if n > 0
            && self.pos.block == cursor
            && cursor + 1 < doc.blocks.len()
            && self.rect.height as usize >= self.block(doc, cursor, lib).height()
        {
            self.pos = Anchor {
                block: cursor + 1,
                row: 0,
            };
        }
        let target = self.pos.block;
        self.select = Some(target);
        self.follow_selection = true;
        let len = self.block(doc, target, lib).height();
        let y = if len > self.rect.height as usize {
            -(self.pos.row as isize)
        } else {
            y
        };
        self.place(target, len, y, doc, lib);
    }

    pub fn center_selection(&mut self, doc: &Doc, lib: &mut Library) {
        let i = self.current();
        let len = self.block(doc, i, lib).height();
        let y = (self.rect.height as usize).saturating_sub(len) / 2;
        self.place(i, len, y as isize, doc, lib);
        self.follow_selection = true;
    }

    pub(super) fn keep_visible(&mut self, i: usize, y: isize, doc: &Doc, lib: &mut Library) {
        let height = self.rect.height as usize;
        if !self.follow_selection && i == self.pos.block {
            return;
        }
        let len = self.block(doc, i, lib).height();
        let middle = (height / 2) as isize;
        if !self.follow_selection && y <= middle && y + len as isize > middle {
            return;
        }
        if i == self.pos.block && self.pos.row > 0 && len > height {
            return;
        }
        // Reserve context around rendered content, not the separator after it.
        let room = height.saturating_sub(len);
        let margin = (height / 5).min(room / 2);
        let y = if i < self.pos.block { -1 } else { y };
        // On entry from READ, let the cursor walk down from the top without scrolling backwards.
        if !self.follow_selection && (0..margin as isize).contains(&y) {
            return;
        }
        self.follow_selection = true;
        let goal = y.clamp(margin as isize, (room - margin) as isize);
        if goal > y && self.pos.block == 0 && self.pos.row == 0 {
            return;
        }
        if goal != y {
            self.place(i, len, goal, doc, lib);
        }
    }

    fn place(&mut self, i: usize, len: usize, y: isize, doc: &Doc, lib: &mut Library) {
        // Negative y pages inside a tall block. At EOF, fill any missing rows from above.
        let room = self.rect.height as isize - len as isize;
        let y = y.min(room.max(0));
        let mut missing = room - y;
        for next in i + 1..doc.blocks.len() {
            if missing <= 0 {
                break;
            }
            missing -= self.block(doc, next, lib).height() as isize + isize::from(doc.md);
        }
        self.pos = Anchor { block: i, row: 0 };
        self.scroll_rows(-y - missing.max(0), doc, lib);
    }
}
