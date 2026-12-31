use super::{Arc, Doc, Edit, Insert, PathBuf, Range, edit, fs, io};

pub struct Change {
    base: Arc<str>,
    format: Option<super::Format>,
    range: Range<usize>,
    pub path: PathBuf,
    pub insert: Option<Insert>,
}
impl Change {
    pub fn new(doc: &Doc, idx: usize) -> Self {
        Self {
            base: doc.text.clone(),
            range: doc.span(&(idx..idx + 1)),
            format: doc.format(),
            insert: None,
            path: doc.path.clone(),
        }
    }
    pub fn draft(doc: &Doc, idx: usize, side: Insert) -> Self {
        let mut change = Self::new(doc, idx);
        change.insert = Some(side);
        change.range.start = doc.blocks[idx].bytes.start;
        change
    }
    pub fn syntax(&self) -> &'static str {
        use super::Format::*;
        match self.format {
            Some(Html) => "html",
            Some(Json) => "json",
            Some(Yaml) => "yaml",
            Some(Toml) => "toml",
            Some(Svg) => "xml",
            Some(Csv | Tsv | Mermaid) => "text",
            _ => "markdown",
        }
    }
    pub fn same_buffer(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.base, &other.base)
            && self.range == other.range
            && self.path == other.path
            && self.insert == other.insert
    }
    pub fn source(&self) -> &str {
        if self.insert.is_some() {
            ""
        } else {
            &self.base[self.range.clone()]
        }
    }
    // Only rebase an edit onto an unmodified span; repeated text alone is not an anchor.
    pub fn rebase(&self, disk: &str) -> Option<Range<usize>> {
        if std::ptr::eq(disk, &*self.base) || disk == &*self.base {
            return Some(self.range.clone());
        }
        if self.range.is_empty() {
            return None;
        }
        let original = &self.base[self.range.clone()];
        let mut old = 0;
        let mut new = 0;
        for op in similar::TextDiff::from_lines(&*self.base, disk).iter_all_changes() {
            let n = op.value().len();
            if op.tag() == similar::ChangeTag::Equal
                && old <= self.range.start
                && self.range.start < old + n
            {
                let pos = new + self.range.start - old;
                if disk.get(pos..pos + self.range.len()) == Some(original)
                    && (self.format.is_some()
                        || pos + self.range.len() == disk.len()
                        || disk[pos + self.range.len()..].starts_with(['\r', '\n']))
                {
                    return Some(pos..pos + self.range.len());
                }
                break;
            }
            if op.old_index().is_some() {
                old += n
            }
            if op.new_index().is_some() {
                new += n
            }
        }
        None
    }
    pub fn save(&mut self, lines: &[String]) -> io::Result<Option<Edit>> {
        let content = lines.join(edit::eol(&self.base));
        if content == self.source() || (self.insert.is_some() && content.trim().is_empty()) {
            return Ok(None);
        }
        let mut disk = fs::read_to_string(&self.path)?;
        let range = self.rebase(&disk).ok_or_else(|| {
            io::Error::other(
                "External edit overlaps this block. Save a copy with :w /path or discard with :q!",
            )
        })?;
        let len = content.len();
        let edit = match (self.format, self.insert) {
            (Some(format), Some(side)) => Edit::add_unit(&disk, range, side, &content, format),
            (Some(_), None) => Edit::new(&disk, range, content),
            (None, Some(side)) => Edit::insert(&disk, range, side, &content),
            (None, None) => Edit::replace(&disk, range, content),
        };
        edit.validate(self.format, &disk)?;
        edit.write(&self.path, &disk)?;
        let byte = edit.after;
        self.range = byte..byte + len;
        self.insert = None;
        edit.apply(&mut disk);
        self.base = disk.into();
        Ok(Some(edit))
    }
}
