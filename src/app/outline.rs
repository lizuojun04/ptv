use super::*;
use crate::palette::*;
use crossterm::event::KeyCode;
use ratatui::prelude::*;

struct Row {
    heading: usize,
    parent: Option<usize>,
    more: bool,
}

#[derive(Default)]
pub(super) struct Outline {
    pub visible: bool,
    pub idx: usize,
    folded: HashSet<usize>,
    rows: Vec<Row>,
}

impl Outline {
    pub fn reset(&mut self) {
        self.folded.clear();
        self.rows.clear();
        self.idx = 0;
    }

    // Build once per document or fold change. Scrolling only needs a binary
    // search and the ancestor links of the rows actually on screen.
    fn populate(&mut self, doc: &Doc) {
        if !self.rows.is_empty() {
            return;
        }
        let mut stack: Vec<usize> = vec![];
        let mut hidden = usize::MAX;
        for (i, h) in doc.heads.iter().enumerate() {
            if h.depth > hidden {
                continue;
            }
            hidden = if self.folded.contains(&i) {
                h.depth
            } else {
                usize::MAX
            };
            let mut sibling = None;
            while stack
                .last()
                .is_some_and(|&pos| doc.heads[self.rows[pos].heading].depth >= h.depth)
            {
                sibling = stack.pop();
            }
            if let Some(pos) = sibling {
                self.rows[pos].more = true;
            }
            let parent = stack.last().copied();
            stack.push(self.rows.len());
            self.rows.push(Row {
                heading: i,
                parent,
                more: false,
            });
        }
    }

    fn guides(&self, mut pos: usize) -> String {
        let mut parts = Vec::with_capacity(6);
        let mut node = true;
        while let Some(parent) = self.rows[pos].parent {
            parts.push(match (node, self.rows[pos].more) {
                (true, true) => "├ ",
                (true, false) => "└ ",
                (false, true) => "│ ",
                (false, false) => "  ",
            });
            node = false;
            pos = parent;
        }
        parts.into_iter().rev().collect()
    }
}
impl App {
    pub(super) fn track_heading(&mut self) {
        if !self.outline.visible {
            return;
        }
        let doc = &self.docs[&self.id()];
        let block = self.page().current();
        self.outline.populate(doc);
        self.outline.idx = self
            .outline
            .rows
            .partition_point(|r| doc.heads[r.heading].block <= block)
            .saturating_sub(1);
    }

    pub(super) fn outline_key(&mut self, key: KeyCode, n: isize) {
        if matches!(key, Esc | Char('q')) {
            self.toggle_outline();
            return;
        }
        let doc = &self.docs[&self.id()];
        let out = &mut self.outline;
        out.populate(doc);
        let Some(row) = out.rows.get(out.idx) else {
            return;
        };
        let i = row.heading;
        let head = &doc.heads[i];
        let branch = doc
            .heads
            .get(i + 1)
            .is_some_and(|next| next.depth > head.depth);
        match key {
            Char('j') | Down => out.idx = (out.idx + n as usize).min(out.rows.len() - 1),
            Char('k') | Up => out.idx = out.idx.saturating_sub(n as usize),
            Char('G') => out.idx = out.rows.len() - 1,
            Char('h') | Left => {
                if branch && out.folded.insert(i) {
                    out.rows.clear();
                } else if let Some(parent) = row.parent {
                    out.idx = parent;
                }
            }
            Char('l') | Right => {
                if out.folded.remove(&i) {
                    out.rows.clear();
                } else if branch {
                    out.idx += 1;
                }
            }
            Char('o' | 'p') | Enter | Tab => {
                let target = head.block;
                self.page_mut().jump(target);
                if matches!(key, Char('o') | Enter) {
                    self.focus(Focus::Page(self.win))
                }
            }
            _ => (),
        }
    }

    pub(super) fn draw_outline(&mut self, f: &mut Frame) {
        if self.focus != Focus::Outline {
            self.track_heading();
        }
        let doc = &self.docs[&self.id()];
        let out = &mut self.outline;
        out.populate(doc);
        let r = self.right;
        if out.rows.is_empty() {
            f.render_widget("  No headings".dark_gray(), r);
            return;
        }
        let h = r.height as usize;
        let start = out
            .idx
            .saturating_sub(h / 2)
            .min(out.rows.len().saturating_sub(h));
        for (pos, row) in out.rows.iter().enumerate().skip(start).take(h) {
            let heading = &doc.heads[row.heading];
            let selected = pos == out.idx;
            let symbol = if out.folded.contains(&row.heading) {
                "⏵ "
            } else {
                "󰬶 "
            };
            let color = [H1, H2, H3, H4, H5, H6][heading.depth - 1];
            let mut line = Line::from(vec![
                out.guides(pos).fg(OVERLAY1),
                symbol.fg(color),
                heading
                    .title
                    .as_str()
                    .fg(if selected { MINT } else { SUBTEXT1 }),
            ]);
            let area = Rect::new(r.x, r.y + (pos - start) as u16, r.width, 1);
            if selected {
                line = line.bold();
                if self.focus == Focus::Outline {
                    f.buffer_mut().set_style(area, Style::new().bg(SELECT_BG))
                }
            }
            f.render_widget(line, area)
        }
    }
}
