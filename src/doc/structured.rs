use super::{Doc, Edit, Format, Insert, edit::eol};
use pt_render::Adapter;
use std::{io, ops::Range};

impl Doc {
    pub fn selection_text(&self, blocks: &Range<usize>) -> String {
        if self.format() != Some(Format::Html) {
            return self.text[self.span(blocks)].to_owned();
        }
        let mut result = String::new();
        for i in blocks.clone() {
            if i > blocks.start {
                let between = &self.text[self.blocks[i - 1].bytes.end..self.blocks[i].bytes.start];
                result.push_str(if between.trim().is_empty() {
                    between
                } else {
                    eol(&self.text)
                });
            }
            result.push_str(self.raw(i));
        }
        result
    }

    pub(super) fn remove_units(&self, blocks: Range<usize>, format: Format) -> Edit {
        let mut range = self.span(&blocks);
        let before = range.start;
        let mut keep = String::new();
        if format == Format::Html {
            // A selection can cross section boundaries without owning their tags.
            for pair in self.blocks[blocks].windows(2) {
                let gap = &self.text[pair[0].bytes.end..pair[1].bytes.start];
                if !gap.trim().is_empty() {
                    keep.push_str(gap)
                }
            }
        } else if let Some(next) = self.blocks.get(blocks.end)
            && comma(&self.text[range.end..next.bytes.start])
        {
            range.end = next.bytes.start;
        } else if blocks.start > 0
            && comma(&self.text[self.blocks[blocks.start - 1].bytes.end..range.start])
        {
            range.start = self.blocks[blocks.start - 1].bytes.end;
        } else if matches!(
            format,
            Format::Csv | Format::Tsv | Format::Yaml | Format::Toml
        ) {
            let nl = eol(&self.text);
            if self.text[range.end..].starts_with(nl) {
                range.end += nl.len()
            }
        }
        let mut edit = Edit::new(&self.text, range, keep);
        edit.before = before;
        edit
    }
}

fn comma(gap: &str) -> bool {
    gap.trim() == ","
}

impl Edit {
    pub(super) fn add_unit(
        base: &str,
        anchor: Range<usize>,
        side: Insert,
        text: &str,
        format: Format,
    ) -> Self {
        let above = side == Insert::Above;
        let mut at = if above { anchor.start } else { anchor.end };
        let container = base[anchor.clone()].trim();
        let structured = matches!(format, Format::Json | Format::Yaml);
        let empty = structured
            && base[..anchor.start]
                .trim_start_matches('\u{feff}')
                .trim()
                .is_empty()
            && container
                .strip_prefix(['[', '{'])
                .and_then(|s| s.strip_suffix([']', '}']))
                .is_some_and(|s| s.trim().is_empty());
        let sep = if empty || container.is_empty() {
            if empty {
                at = anchor.start + base[anchor.clone()].trim_end().len() - 1;
            }
            ""
        } else if structured
            && (format == Format::Json
                || base
                    .trim_start_matches('\u{feff}')
                    .trim_start()
                    .starts_with(['[', '{']))
        {
            ", "
        } else {
            eol(base)
        };
        let payload = if above {
            format!("{text}{sep}")
        } else {
            format!("{sep}{text}")
        };
        let mut edit = Self::new(base, at..at, payload);
        edit.before = anchor.start;
        edit.after = at + if above { 0 } else { sep.len() };
        edit
    }

    pub(super) fn validate(&self, format: Option<Format>, base: &str) -> io::Result<()> {
        if let Some(fmt @ (Format::Json | Format::Toml | Format::Yaml)) = format {
            let mut next = base.to_owned();
            self.apply(&mut next);
            fmt.parse(next.trim_start_matches('\u{feff}'))
                .map_err(|msg| io::Error::other(format!("{} · {msg}", fmt.name())))?;
        }
        Ok(())
    }

    pub fn write_to(&self, doc: &Doc) -> io::Result<()> {
        self.validate(doc.format(), &doc.text)?;
        self.write(&doc.path, &doc.text)
    }
}
