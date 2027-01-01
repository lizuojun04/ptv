use crate::{app::App, graphics::Placement};
use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    queue,
};
use ratatui::{
    Terminal,
    backend::Backend,
    buffer::{Buffer, Cell},
    layout::Rect,
};
use std::{
    io,
    mem::{Discriminant, discriminant},
};
use unicode_width::UnicodeWidthStr;

fn width(cell: &Cell) -> u16 {
    let s = cell.symbol();
    if s.len() == 1 && s.is_ascii() {
        1
    } else {
        s.width() as u16
    }
}

// Compare the damaged rows in place. When a wide glyph shrinks, repaint its
// vacated columns even if the cells underneath were already blank.
fn changes<'a>(
    last: &'a Buffer,
    next: &'a Buffer,
    r: Rect,
) -> impl Iterator<Item = (u16, u16, &'a Cell)> {
    (r.top()..r.bottom()).flat_map(move |y| {
        let start = next.index_of(r.left(), y);
        let range = start..start + r.width as usize;
        let mut occupied = 0;
        let mut damaged = 0;
        last.content[range.clone()]
            .iter()
            .zip(&next.content[range])
            .enumerate()
            .filter_map(move |(i, (a, b))| {
                let x = r.left() + i as u16;
                let emit = x >= occupied && (x < damaged || a != b) && !b.skip;
                if !emit && a.symbol().len() == 1 && b.symbol().len() == 1 {
                    return None;
                }
                occupied = occupied.max(x + width(b));
                damaged = damaged.max(x + width(a));
                emit.then_some((x, y, b))
            })
    })
}

#[derive(Default)]
pub struct Display {
    last: Buffer,
    cursor: Option<Discriminant<SetCursorStyle>>,
}

impl Display {
    // The diff can end on any cell, even when only the footer changed.
    pub fn flush(&mut self, out: &mut impl io::Write, app: &App) -> io::Result<()> {
        let cursor = app
            .finder_cursor()
            .map(|p| (p, "insert"))
            .or_else(|| app.editor_cursor());
        if let Some((pos, mode)) = cursor {
            let style = match mode {
                "insert" | "cmdline" | "cmdline_normal" | "cmdline_insert" => {
                    SetCursorStyle::SteadyBar
                }
                "replace" | "cmdline_replace" => SetCursorStyle::SteadyUnderScore,
                _ => SetCursorStyle::SteadyBlock,
            };
            if self.cursor != Some(discriminant(&style)) {
                queue!(out, style)?;
                if self.cursor.is_none() {
                    queue!(out, Show)?;
                }
                self.cursor = Some(discriminant(&style));
            }
            queue!(out, MoveTo(pos.x, pos.y))?;
        } else {
            queue!(out, Hide)?;
            self.cursor = None;
        }
        out.flush()
    }

    pub fn draw(
        &mut self,
        term: &mut Terminal<impl Backend>,
        app: &mut App,
        placements: &mut Vec<Placement>,
    ) -> io::Result<Option<Rect>> {
        term.autoresize()?;
        let mut frame = term.get_frame();
        let viewport = frame.area();
        if self.last.area != viewport {
            self.last = Buffer::empty(viewport);
        } else if let Some(areas) = app.paint_tree(&mut frame) {
            self.update_regions(term, areas)?;
            return Ok(None);
        } else if let Some(areas) = app.paint_selection(&mut frame) {
            self.update_regions(term, areas)?;
            return Ok(None);
        }
        placements.clear();
        frame.buffer_mut().reset();
        app.draw(&mut frame, placements);
        let mut next = std::mem::take(frame.buffer_mut());
        term.backend_mut()
            .draw(changes(&self.last, &next, viewport))?;
        std::mem::swap(&mut next, &mut self.last);
        *term.current_buffer_mut() = next;
        Ok(Some(viewport))
    }

    pub fn update_finder(
        &mut self,
        term: &mut Terminal<impl Backend>,
        app: &mut App,
    ) -> io::Result<()> {
        let mut frame = term.get_frame();
        let area = app.paint_finder(&mut frame);
        app.library
            .renderer
            .plugins()
            .apply(frame.buffer_mut(), area);
        self.update_regions(term, [area])
    }

    pub fn update_editor(
        &mut self,
        term: &mut Terminal<impl Backend>,
        app: &mut App,
    ) -> io::Result<()> {
        let areas = app.paint_editor(&mut term.get_frame());
        self.update_regions(term, areas)
    }

    fn update_regions(
        &mut self,
        term: &mut Terminal<impl Backend>,
        areas: impl IntoIterator<Item = Rect>,
    ) -> io::Result<()> {
        let next = std::mem::take(term.current_buffer_mut());
        for r in areas.into_iter().filter(|r| !r.is_empty()) {
            term.backend_mut().draw(changes(&self.last, &next, r))?;
            for y in r.top()..r.bottom() {
                let offset = next.index_of(r.x, y);
                let cells = offset..offset + usize::from(r.width);
                self.last.content[cells.clone()].clone_from_slice(&next.content[cells]);
            }
        }
        *term.current_buffer_mut() = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;
    #[test]
    fn streaming_diff_matches_ratatui_for_wide_text_and_empty_cells() {
        let area = Rect::new(0, 0, 32, 2);
        let rows: Vec<_> = [
            "",
            "alpha 地 beta",
            "中文 test",
            "12345678",
            "1a✌️あ🚀 🦊",
            "两个字",
            "abc     ",
        ]
        .iter()
        .map(|s| {
            let mut buf = Buffer::empty(area);
            buf.set_string(0, 0, s, Style::default());
            buf.set_string(1, 1, s, Style::default());
            buf
        })
        .collect();
        for a in &rows {
            for b in &rows {
                assert_eq!(changes(a, b, area).collect::<Vec<_>>(), a.diff(b));
            }
        }
    }
}
