use super::{Doc, Page, extent};
use crate::palette;
use pt_reader::Decoration;
use pt_reader::Reader;
use ratatui::prelude::*;
use ratatui::widgets::Clear;

pub(super) fn paint(buf: &mut Buffer, left: u16, body: Rect, decoration: Decoration) {
    const COLOR: Color = Color::Rgb(0x55, 0xa9, 0x9e);
    match decoration {
        Decoration::Dim(rows) => {
            for row in rows {
                palette::mute_row(buf, Rect::new(body.x, body.y + row as u16, body.width, 1));
            }
        }
        Decoration::Rail { node, stem } if left < body.x => {
            if let Some((row, node)) = node {
                buf[(left, body.y + row as u16)]
                    .set_symbol(node.glyph())
                    .set_fg(COLOR);
            }
            for row in stem {
                buf[(left, body.y + row as u16)]
                    .set_symbol("│")
                    .set_fg(COLOR);
            }
        }
        _ => {}
    }
}

impl Page {
    /// Reuse the last frame's coordinates and semantic colors when only the
    /// cursor moved. Live media keeps its existing terminal placements.
    pub fn repaint_selection(
        &mut self,
        f: &mut Frame,
        doc: &Doc,
        previous: Reader,
    ) -> Option<Rect> {
        let body = self.content_rect();
        if body.is_empty() || self.jumps.highlighting() {
            return None;
        }
        let damage = self.reader.damage_since(&previous)?;
        let first = self.visible.partition_point(|&(i, _)| i < damage.start);
        let rows = self.visible.get(first..first + damage.len())?;
        if rows[0].0 != damage.start {
            return None;
        }
        let top = rows[0].1.max(0) as u16;
        let end = self
            .visible
            .get(first + damage.len())
            .map_or(self.visible_height, |&(_, y)| y as u16);
        if top >= end || end > self.visible_height {
            return None;
        }
        let cursor = self.reader.current();
        let y = rows[cursor - damage.start].1;
        let len = self.cache.peek(&cursor)?.borrow().height();
        if self
            .reader
            .scroll_target(y, len, body.height.into())
            .is_some()
        {
            return None;
        }

        let area = Rect::new(self.rect.x, body.y + top, self.rect.width, end - top);
        f.render_widget(Clear, area);
        for &(i, y) in rows {
            let view = self.cache.peek(&i)?.borrow();
            if view
                .document
                .as_ref()
                .is_some_and(|layout| !layout.media().is_empty())
            {
                return None;
            }
            let size = extent(doc, i, &view);
            view.paint(f, body, y, &mut vec![], &mut vec![]);
            paint(
                f.buffer_mut(),
                self.rect.x,
                body,
                self.reader.decoration(i, y, size, body.height.into()),
            );
            self.find
                .paint(f.buffer_mut(), body, i, y, &view, &self.file);
        }
        Some(area)
    }
}
