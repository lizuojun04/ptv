use super::{Doc, Path, Range, fs, io};
use std::io::Write;

pub struct Edit {
    at: usize,
    removed: String,
    added: String,
    before: usize,
    pub after: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Insert {
    Above,
    Below,
}

pub(super) fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn tight_right(rest: &str) -> bool {
    rest.lines().nth(1).is_some_and(|s| !s.trim().is_empty())
}

impl Edit {
    fn new(base: &str, range: Range<usize>, added: String) -> Self {
        Self {
            at: range.start,
            before: range.start,
            after: range.start,
            removed: base[range].into(),
            added,
        }
    }

    pub fn inverse(mut self) -> Self {
        std::mem::swap(&mut self.removed, &mut self.added);
        std::mem::swap(&mut self.before, &mut self.after);
        self
    }

    pub(super) fn insert(base: &str, anchor: Range<usize>, side: Insert, text: &str) -> Self {
        let nl = eol(base);
        let (at, before, after) = if base.trim_start().is_empty() {
            (0, 0, 0)
        } else if side == Insert::Above {
            let left = &base[..anchor.start];
            let tight = left
                .lines()
                .next_back()
                .is_some_and(|s| !s.trim().is_empty());
            (anchor.start, usize::from(tight), 2)
        } else {
            let right = &base[anchor.end..];
            (anchor.end, 2, usize::from(tight_right(right)))
        };
        let added = format!("{}{}{}", nl.repeat(before), text, nl.repeat(after));
        let mut edit = Self::new(base, at..at, added);
        edit.before = anchor.start;
        edit.after = at + before * nl.len();
        if at == base.len() && text.ends_with('\n') {
            edit.added.push_str(nl);
        }
        edit
    }

    pub(super) fn replace(base: &str, range: Range<usize>, mut content: String) -> Self {
        if content.ends_with('\n') && (range.end == base.len() || tight_right(&base[range.end..])) {
            content.push_str(eol(base));
        }
        Self::new(base, range, content)
    }

    pub(super) fn apply(&self, text: &mut String) {
        text.replace_range(self.at..self.at + self.removed.len(), &self.added);
    }

    pub fn matches(&self, old: &str, new: &str) -> bool {
        let a = self.at;
        let b = a + self.removed.len();
        let c = a + self.added.len();
        old.get(a..b) == Some(&self.removed)
            && new.get(a..c) == Some(&self.added)
            && old[..a] == new[..a]
            && old[b..] == new[c..]
    }

    pub fn write(&self, path: &Path, base: &str) -> io::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        tmp.as_file()
            .set_permissions(fs::metadata(path)?.permissions())?;
        tmp.write_all(&base.as_bytes()[..self.at])?;
        tmp.write_all(self.added.as_bytes())?;
        tmp.write_all(&base.as_bytes()[self.at + self.removed.len()..])?;
        tmp.as_file().sync_data()?;
        if fs::read_to_string(path)? != base {
            return Err(io::Error::other(
                "File changed externally · reload before editing",
            ));
        }
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}

impl Doc {
    pub fn block_at_or_after(&self, byte: usize) -> usize {
        self.blocks
            .partition_point(|b| b.bytes.end <= byte)
            .min(self.blocks.len() - 1)
    }

    pub fn block_span(&self, blocks: &Range<usize>) -> Range<usize> {
        let start = if blocks.start == 0 {
            0
        } else {
            self.blocks[blocks.start].bytes.start
        };
        let body = self.blocks[blocks.end - 1].bytes.end;
        let end = if let Some(next) = self.blocks.get(blocks.end) {
            let gap = &self.text[body..next.bytes.start];
            gap.strip_suffix('\n')
                .and_then(|s| s.rfind('\n'))
                .map_or(body, |i| body + gap[..i].trim_end_matches('\r').len())
        } else {
            self.text
                .strip_suffix('\n')
                .map_or(self.text.len(), |s| s.trim_end_matches('\r').len())
        };
        start..end
    }

    pub fn delete_blocks(&self, blocks: Range<usize>) -> Edit {
        let i = blocks.start;
        let block = self.block_span(&blocks);
        let range = if let Some(next) = self.blocks.get(blocks.end) {
            block.start..next.bytes.start
        } else if i > 0 {
            self.block_span(&(i - 1..i)).end..block.end
        } else {
            0..self.text.len()
        };
        // Removing a heading between two paragraphs must not join the paragraphs.
        let tight = i > 0
            && blocks.end < self.blocks.len()
            && self.text[self.blocks[i - 1].bytes.end..block.start]
                .matches('\n')
                .count()
                == 1;
        let trailing =
            i > 0 && range.end == self.text.len() && self.text[..range.start].ends_with('\n');
        let gap = if tight || trailing {
            eol(&self.text)
        } else {
            ""
        };
        let mut edit = Edit::new(&self.text, range, gap.into());
        edit.after += gap.len();
        edit.before = block.start;
        edit
    }

    pub fn paste_block(&self, i: usize, source: &str) -> Edit {
        let nl = eol(&self.text);
        let mut text = source.replace("\r\n", "\n");
        if nl == "\r\n" {
            text = text.replace('\n', nl);
        }
        Edit::insert(
            &self.text,
            self.block_span(&(i..i + 1)),
            Insert::Below,
            &text,
        )
    }
}
