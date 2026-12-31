use super::*;
use pt_render::{Format, Table, TableMode};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct FileView {
    pub(super) table: Option<Table>,
    pub(super) column: usize,
    mode: TableMode,
    folded: HashSet<usize>,
}
impl FileView {
    pub(super) fn reload(&mut self) {
        self.folded.clear();
        self.resize()
    }
    pub(super) fn resize(&mut self) {
        self.table = None;
    }
    pub(super) fn expand(&mut self, i: usize) -> bool {
        self.folded.remove(&i)
    }
    pub(super) fn plan(&mut self, doc: &Doc, w: usize) {
        if self.table.is_none() && matches!(doc.format(), Some(Format::Csv | Format::Tsv)) {
            self.table = doc.reading.as_ref().unwrap().table(w as u16, self.mode);
        }
    }
    pub(super) fn rows(&mut self, doc: &Doc, i: usize, w: usize) -> Option<rich::Lines> {
        if let Some(file) = &doc.reading {
            match file.format() {
                Format::Html => {
                    if self.folded.contains(&i)
                        && let Some(label) = file.summaries.get(&i)
                    {
                        return Some(rich::wrap(
                            Line::from(format!(" {label}").fg(palette::MINT)),
                            w,
                        ));
                    }
                }
                Format::Csv | Format::Tsv => {
                    self.plan(doc, w);
                    let plan = self.table.as_ref()?;
                    self.column = self.column.min(plan.last_start());
                    return Some(file.record(plan, i, self.column));
                }
                Format::Json | Format::Yaml | Format::Toml => {
                    if let Some(rows) = file.tree(i, w) {
                        return Some(rows);
                    }
                }
                _ => (),
            }
        }
        None
    }
    pub(super) fn block(&mut self, doc: &Doc, i: usize, w: usize, lib: &mut Library) -> Block {
        if let Some(rows) = self.rows(doc, i, w) {
            return View::plain(rows);
        }
        render(doc, doc.raw(i), doc.blocks[i].bytes.start, w, lib)
    }
}

impl Page {
    pub fn toggle_details(&mut self, doc: &Doc) -> bool {
        let i = self.reader.current();
        if !doc
            .reading
            .as_ref()
            .is_some_and(|f| f.summaries.contains_key(&i))
        {
            return false;
        }
        if !self.file.folded.remove(&i) {
            self.file.folded.insert(i);
        }
        self.cache.pop(&i);
        self.find.invalidate();
        if self.reader.top.block == i {
            self.reader.top.row = 0;
        }
        true
    }
    pub fn sheet(&self) -> bool {
        self.file.table.is_some()
    }
    pub fn pan_sheet(&mut self, by: isize) {
        if let Some(plan) = &self.file.table {
            self.file.column = self
                .file
                .column
                .saturating_add_signed(by)
                .min(plan.last_start());
            self.reset()
        }
    }
    pub fn table_mode(&mut self) {
        self.find.invalidate();
        self.file.mode = self.file.mode.next();
        self.file.table = None;
        self.reset()
    }
    pub fn file_source(&self, doc: &Doc) -> Option<Preview> {
        let item = if let Some(file) = &doc.reading {
            file.preview.clone()
        } else if doc.md {
            pt_render::Embed::standalone(Format::Markdown, doc.text.clone())
        } else {
            return None;
        };
        Some(Preview::source(
            item,
            doc.dir(),
            doc.blocks[self.reader.current()].line,
        ))
    }
    pub(super) fn full_file(&self, doc: &Doc) -> Option<Preview> {
        let file = doc.reading.as_ref()?;
        let mut p = Preview::new(
            vec![Key::Embedded(file.preview.clone(), doc.dir().into())],
            0,
        );
        if self.file.table.is_some() {
            p.start_grid(self.reader.current().saturating_sub(1), self.file.column)
        }
        Some(p)
    }
}
