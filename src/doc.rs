mod change;
mod edit;
mod structured;
use crate::rich;
pub use change::Change;
pub use edit::{Edit, Insert};
use pt_reader::Blocks;
use pt_render::navigation::{Catalog, Kind};
use pt_render::{Format, reading::Reading};
use std::{
    fs, io,
    ops::Range,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Stamp(u64, u64, i64, i64, i64, i64);
pub fn stamp(p: &Path) -> Option<Stamp> {
    let m = fs::metadata(p).ok()?;
    Some(Stamp(
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    ))
}

pub struct Heading {
    pub entry: usize,
    pub depth: usize,
    pub title: String,
    pub block: usize,
}
pub struct Doc {
    pub path: PathBuf,
    pub text: Arc<str>,
    pub blocks: Blocks,
    pub heads: Vec<Heading>,
    pub md: bool,
    pub reading: Option<Reading>,
    pub media: bool,
    pub refs: String,
    pub anchors: Catalog,
    candidates: std::cell::OnceCell<Vec<usize>>,
    pub stamp: Option<Stamp>,
}
impl Doc {
    pub fn load(path: PathBuf) -> io::Result<Self> {
        let stamp = stamp(&path);
        let (text, media) = Self::read(&path)?;
        let mut doc = Self::parse(path, text.into(), stamp);
        doc.media = media;
        Ok(doc)
    }

    pub fn reread(&self, stamp: Option<Stamp>) -> io::Result<Option<Self>> {
        let (text, media) = Self::read(&self.path)?;
        if !media && text == *self.text {
            return Ok(None);
        }
        let mut doc = Self::parse(self.path.clone(), text.into(), stamp);
        doc.media = media;
        Ok(Some(doc))
    }

    fn read(path: &Path) -> io::Result<(String, bool)> {
        if !path.is_file() {
            return Err(io::Error::other("Select a regular file"));
        }
        let image = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|e| rich::picture(&format!("media.{e}")));
        if image && Format::from_path(path) != Some(Format::Svg) {
            use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
            let name = path.file_name().unwrap().to_string_lossy();
            let uri = utf8_percent_encode(&name, NON_ALPHANUMERIC);
            return Ok((format!("![]({uri})"), true));
        }
        let text = match fs::read_to_string(path) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                "[Binary file · Ctrl+E to open in $EDITOR]".into()
            }
            result => result?,
        };
        Ok((text, false))
    }
    pub fn empty(root: &Path) -> Self {
        Self::parse(root.join(""), "".into(), None)
    }
    pub(crate) fn parse(path: PathBuf, text: Arc<str>, stamp: Option<Stamp>) -> Self {
        let md = path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "mdx" | "mdown" | "mkd" | "mkdn" | "qmd" | "rmd"
            )
        });
        let format = if md {
            Some(Format::Markdown)
        } else {
            Format::from_path(&path)
        };
        let mut reading = format.and_then(|fmt| Reading::new(fmt, text.clone()));
        let md = md && reading.is_none();
        let src = &*text;
        let mut refs = String::new();
        let mut anchors = Catalog::default();
        let mut heads = Vec::new();
        let blocks = if md {
            let index = pt_render::markdown::Index::new(src);
            anchors = Catalog::markdown(src, &index);
            for def in index.references {
                refs.push('\n');
                refs.push_str(&src[def]);
                refs.push('\n');
            }
            Blocks::markdown(src, index.blocks)
        } else if let Some(file) = &mut reading {
            anchors = std::mem::take(&mut file.anchors);
            if matches!(file.format(), Format::Csv | Format::Tsv) {
                Blocks::ranges(src, std::mem::take(&mut file.ranges))
            } else {
                Blocks::ranges(src, file.ranges.iter().cloned())
            }
        } else {
            Blocks::lines(src)
        };
        for (entry, h) in anchors.entries().iter().enumerate() {
            let Kind::Heading(depth) = h.kind else {
                continue;
            };
            let (title, pos) = (&h.title, h.offset);
            heads.push(Heading {
                entry,
                depth,
                title: rich::clean(title),
                block: blocks.at_or_after(pos),
            })
        }
        Self {
            path,
            md,
            reading,
            media: false,
            text,
            stamp,
            blocks,
            heads,
            refs,
            anchors,
            candidates: Default::default(),
        }
    }
    pub fn format(&self) -> Option<Format> {
        self.reading.as_ref().map(Reading::format)
    }
    pub fn flow(&self) -> bool {
        self.md || self.format() == Some(Format::Html)
    }
    pub fn selectable(&self) -> bool {
        self.md || self.reading.is_some()
    }
    pub fn span(&self, selected: &Range<usize>) -> Range<usize> {
        if self.md {
            self.blocks.span(&self.text, selected)
        } else {
            self.blocks[selected.start].bytes.start..self.blocks[selected.end - 1].bytes.end
        }
    }
    pub fn dir(&self) -> &Path {
        if self.stamp.is_none() {
            &self.path
        } else {
            self.path.parent().unwrap()
        }
    }
    pub fn raw(&self, idx: usize) -> &str {
        &self.text[self.blocks[idx].bytes.clone()]
    }
    pub fn media_candidates(&self) -> &[usize] {
        self.candidates.get_or_init(|| {
            (0..self.blocks.len())
                .filter(|&i| Self::may_contain_media(self.raw(i)))
                .collect()
        })
    }
    pub fn may_contain_media(raw: &str) -> bool {
        raw.starts_with([' ', '\t']) || raw.contains(['[', '<', '$', '~', char::from(96), '\\'])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn md(text: &str) -> Doc {
        Doc::parse("test.md".into(), text.into(), None)
    }
    #[test]
    fn spans_cover_whole_compounds_and_keep_whitespace() {
        let blocks = [
            "# 名字",
            "one  \nnext",
            "- parent\n  - child\n- other",
            "> line\n> next",
            "| A | B |\n|-|-|\n|1|2|",
            "```rs\n# ignored\n\nlet i = 2;\n```",
            "$$x=3$$\n\n$$x=4$$",
            "Setext\n===",
            "[src]: https://example.org",
        ];
        let doc = md(&blocks.join("\n\n"));
        assert_eq!(
            (0..doc.blocks.len())
                .map(|i| doc.raw(i))
                .collect::<Vec<_>>(),
            blocks
        );
        assert_eq!(
            doc.heads
                .iter()
                .map(|h| (h.depth, &*h.title, h.block))
                .collect::<Vec<_>>(),
            [(1, "名字", 0), (1, "Setext", 7)]
        );
        assert_eq!(doc.blocks.at_line(4), 1);
    }
    #[test]
    fn edits_rebase_across_an_atomic_replace_but_never_overwrite_an_overlapping_edit() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("paper.md");
        let base = "# Intro\r\n\r\nalpha\r\nbeta\r\n\r\nTail";
        fs::write(&file, base).unwrap();
        let doc = Doc::load(file.clone()).unwrap();
        let mut change = Change::new(&doc, 1);
        fs::write(t.path().join("new"), format!("Agent\r\n\r\n{base}")).unwrap();
        fs::rename(t.path().join("new"), &file).unwrap();
        change.save(&["hello".into(), "changed".into()]).unwrap();
        let saved = fs::read_to_string(&file).unwrap();
        assert_eq!(
            saved,
            "Agent\r\n\r\n# Intro\r\n\r\nhello\r\nchanged\r\n\r\nTail"
        );
        let agent = saved.replace("changed", "newer");
        fs::write(&file, &agent).unwrap();
        assert!(change.save(&["oops".into()]).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), agent);
    }
    #[test]
    fn editing_preserves_user_blanks_without_changing_rendered_ranges() {
        let source = "\n\n# Head\nNext\n \n\t\n\nTail\n\n";
        for nl in ["\n", "\r\n"] {
            let doc = md(&source.replace('\n', nl));
            assert_eq!(doc.blocks.len(), 3);
            for (i, (raw, editable)) in [
                ("# Head", "\n\n# Head"),
                ("Next", "Next\n \n\t"),
                ("Tail", "Tail\n"),
            ]
            .iter()
            .enumerate()
            {
                assert_eq!(doc.raw(i), *raw);
                assert_eq!(Change::new(&doc, i).source(), editable.replace('\n', nl));
            }
        }
    }
    #[test]
    fn insertions_preserve_spacing_line_endings_and_undo_bytes() {
        for (source, i, side, expected) in [
            ("", 0, Insert::Below, "X"),
            ("\n", 0, Insert::Above, "X\n"),
            ("# A\nB", 1, Insert::Above, "# A\n\nX\n\nB"),
            ("# A\nB", 0, Insert::Below, "# A\n\nX\n\nB"),
            ("A\n\n\n\nB", 0, Insert::Below, "A\n\n\n\nX\n\nB"),
            ("A\n\n\n\nB", 1, Insert::Above, "A\n\n\n\nX\n\nB"),
            ("A\n\n\n", 0, Insert::Below, "A\n\n\n\nX\n"),
            ("A", 0, Insert::Above, "X\n\nA"),
            ("A", 0, Insert::Below, "A\n\nX"),
        ] {
            for nl in ["\n", "\r\n"] {
                let t = tempfile::tempdir().unwrap();
                let file = t.path().join("draft.md");
                let source = source.replace('\n', nl);
                fs::write(&file, &source).unwrap();
                let mut c = Change::draft(&Doc::load(file.clone()).unwrap(), i, side);
                let saved = c.save(&["X".into()]).unwrap();
                let disk = fs::read_to_string(&file).unwrap();
                assert_eq!(
                    disk,
                    expected.replace('\n', if source.contains('\n') { nl } else { "\n" })
                );
                assert_eq!(c.source(), "X");
                assert!(c.save(&["X".into()]).unwrap().is_none());
                saved.unwrap().inverse().write(&file, &disk).unwrap();
                assert_eq!(fs::read_to_string(&file).unwrap(), source);
            }
        }
    }
    #[test]
    fn tight_heading_can_gain_blank_lines_and_draft_checks_its_anchor() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("title.md");
        fs::write(&file, "# A\r\nB\r\n").unwrap();
        let mut c = Change::new(&Doc::load(file.clone()).unwrap(), 0);
        c.save(&["# A".into(), "".into(), "".into()]).unwrap();
        let doc = Doc::load(file.clone()).unwrap();
        assert_eq!(Change::new(&doc, 0).source(), "# A\r\n\r\n");
        let mut draft = Change::draft(&doc, 1, Insert::Above);
        fs::write(&file, "# A\r\n\r\nC\r\n").unwrap();
        assert!(draft.save(&["X".into()]).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "# A\r\n\r\nC\r\n");
    }
    #[test]
    fn no_final_newline_and_empty_file() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("empty.md");
        fs::write(&file, "").unwrap();
        let mut c = Change::new(&Doc::load(file.clone()).unwrap(), 0);
        c.save(&["# 内容".into()]).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "# 内容")
    }
}
