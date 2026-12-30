use ratatui::prelude::*;
use std::ops::Range;

const COLOR: Color = Color::Rgb(0x55, 0xa9, 0x9e);
const CURRENT: &str = "\u{f192}";
const SELECTED: &str = "\u{f10c}";

pub(super) struct Rail {
    pub area: Rect,
    pub blocks: Range<usize>,
    pub cursor: usize,
}

impl Rail {
    pub fn draw(&self, f: &mut Frame, i: usize, y: isize, height: usize) {
        let area = self.area;
        if area.is_empty() || y >= area.height as isize {
            return;
        }
        let mut row = area.y + y.max(0) as u16;
        let buf = f.buffer_mut();
        if y >= 0 || i == self.cursor {
            let glyph = if i == self.cursor { CURRENT } else { SELECTED };
            buf[(area.x, row)].set_symbol(glyph).set_fg(COLOR);
            row += 1;
        }
        if i + 1 < self.blocks.end {
            let end = area.y + (y + height as isize).clamp(0, area.height as isize) as u16;
            for line in row..end {
                buf[(area.x, line)].set_symbol("│").set_fg(COLOR);
            }
        }
    }
}
