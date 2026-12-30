use super::*;
use crate::palette::*;
use crossterm::event::KeyCode;
use ratatui::prelude::*;

struct Row {
    heading: usize,
    parent: Option<usize>,
    level: u16,
    branch: bool,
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
            self.rows.push(Row {
                heading: i,
                parent,
                level: stack.len() as u16,
                branch: doc
                    .heads
                    .get(i + 1)
                    .is_some_and(|next| next.depth > h.depth),
                more: false,
            });
            stack.push(self.rows.len() - 1);
        }
    }

    fn reading_row(&mut self, doc: &Doc, block: usize) -> usize {
        self.populate(doc);
        self.rows
            .partition_point(|r| doc.heads[r.heading].block <= block)
            .saturating_sub(1)
    }

    fn draw_prefix(
        &self,
        buf: &mut Buffer,
        area: Rect,
        row: &Row,
        color: Color,
        cursor: bool,
    ) -> u16 {
        // Drop outer guides first so a narrow split still has room for the title.
        let level = row.level.min(area.width.saturating_sub(6) / 2);
        let x = area.x + level * 2;
        let y = area.y;
        if cursor {
            buf.set_style(area, Style::new().bg(SELECT_BG).bold());
            if level > 0 {
                buf[(area.x, y)].set_bg(TABLE_RULE);
            }
        }
        let ancestors = std::iter::successors(row.parent, |&i| self.rows[i].parent);
        for (col, parent) in (1..level).rev().zip(ancestors) {
            if self.rows[parent].more {
                buf[(area.x + col * 2, y)].set_symbol("│").set_fg(OVERLAY1);
            }
        }
        let marker = if row.branch {
            if self.folded.contains(&row.heading) {
                ""
            } else {
                ""
            }
        } else if row.parent.is_none() {
            " "
        } else if row.more {
            "├"
        } else {
            "└"
        };
        buf[(x, y)].set_symbol(marker).set_fg(OVERLAY1);
        if area.width < 6 {
            return x + 2;
        }
        buf[(x + 2, y)].set_symbol("󰬶").set_fg(color);
        x + 4
    }
}

impl App {
    pub(super) fn track_heading(&mut self) {
        if self.outline.visible {
            let doc = &self.docs[&self.id()];
            self.outline.idx = self.outline.reading_row(doc, self.page().current());
        }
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
        match key {
            Char('j') | Down => out.idx = (out.idx + n as usize).min(out.rows.len() - 1),
            Char('k') | Up => out.idx = out.idx.saturating_sub(n as usize),
            Char('G') => out.idx = out.rows.len() - 1,
            Char('h') | Left => {
                if row.branch && out.folded.insert(i) {
                    out.rows.clear();
                } else if let Some(parent) = row.parent {
                    out.idx = parent;
                }
            }
            Char('l') | Right => {
                if out.folded.remove(&i) {
                    out.rows.clear();
                } else if row.branch {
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
        let doc = &self.docs[&self.id()];
        let block = self.page().current();
        let focused = self.focus == Focus::Outline;
        let out = &mut self.outline;
        let reading = out.reading_row(doc, block);
        if !focused {
            out.idx = reading;
        }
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
            let area = Rect::new(r.x, r.y + (pos - start) as u16, r.width, 1);
            let buf = f.buffer_mut();
            let color = [H1, H2, H3, H4, H5, H6][heading.depth - 1];
            let x = out.draw_prefix(buf, area, row, color, focused && pos == out.idx);
            let mut style = if pos == reading {
                Style::new().fg(MINT).bg(SELECT_BG)
            } else {
                Style::new().fg(SUBTEXT1)
            };
            if !focused && pos == reading {
                style = style.bold();
            }
            buf.set_stringn(
                x,
                area.y,
                &heading.title,
                (area.right() - x) as usize,
                style,
            );
        }
    }
}
