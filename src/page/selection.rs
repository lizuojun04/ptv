use ratatui::prelude::*;
use std::ops::Range;

const COLOR: Color = Color::from_u32(0x55a99e);
const ARROW: &str = "\u{f061}";

pub(super) struct Rail {
    pub area: Rect,
    pub blocks: Range<usize>,
    pub cursor: usize,
}

impl Rail {
    pub fn draw(&self, f: &mut Frame, i: usize, y: isize, lines: usize, height: usize) {
        let area = self.area;
        if area.is_empty() {
            return;
        }
        let last = i + 1 == self.blocks.end;
        let end = y + if last { lines } else { height } as isize;
        for row in y.max(0)..end.min(area.height as isize) {
            let head = row == y;
            let top = head && i == self.blocks.start;
            let bottom = last && row + 1 == end;
            let active = i == self.cursor && row == y.max(0);
            let branch = match (top, bottom) {
                (true, true) => "──",
                (true, false) => "╭─",
                (false, true) => "╰─",
                _ if head || active => "├─",
                _ => "│",
            };
            let buf = f.buffer_mut();
            let at = area.y + row as u16;
            buf.set_string(area.x, at, branch, COLOR);
            if active {
                buf.set_string(area.x + 2.min(area.width - 1), at, ARROW, COLOR);
            }
        }
    }
}
