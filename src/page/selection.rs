use crate::graphics::{Mode, Placement, Texture};
use image::{DynamicImage, Rgba, RgbaImage};
use ratatui::prelude::*;
use std::{ops::Range, sync::OnceLock};

const RGB: [u8; 3] = [0x55, 0xa9, 0x9e];
const COLOR: Color = Color::Rgb(RGB[0], RGB[1], RGB[2]);

fn cursor_dot(mode: Mode) -> Option<&'static Texture> {
    static DIRECT: OnceLock<Option<Texture>> = OnceLock::new();
    static TMUX: OnceLock<Option<Texture>> = OnceLock::new();
    let cache = match mode {
        Mode::Blocks | Mode::Mono => return None,
        Mode::Kitty => &DIRECT,
        Mode::Tmux => &TMUX,
    };
    cache
        .get_or_init(|| {
            // Kitty scales the transparent overlay to the same cell as the branch glyph.
            let dot = RgbaImage::from_fn(60, 136, |x, y| {
                let radius = (x as f32 - 29.5).hypot(y as f32 - 67.5);
                let alpha = ((12.5 - radius).clamp(0., 1.) * 255.) as u8;
                Rgba([RGB[0], RGB[1], RGB[2], alpha])
            });
            Texture::from_image(mode, &DynamicImage::ImageRgba8(dot)).map(Texture::over_text)
        })
        .as_ref()
}

pub(super) struct Rail {
    pub area: Rect,
    pub blocks: Range<usize>,
    pub cursor: usize,
    pub mode: Mode,
}

impl Rail {
    pub fn draw(
        &self,
        f: &mut Frame,
        i: usize,
        y: isize,
        height: usize,
        images: &mut Vec<Placement>,
    ) {
        let area = self.area;
        if area.is_empty() || y >= area.height as isize {
            return;
        }
        let above = i > self.blocks.start;
        let below = i + 1 < self.blocks.end;
        let active = i == self.cursor;
        let top = y.max(0);
        if below {
            let end = (y + height as isize).min(area.height as isize);
            for row in top..end {
                f.buffer_mut()
                    .set_string(area.x, area.y + row as u16, "│", COLOR);
            }
        }
        if y < 0 && !active {
            return;
        }
        let row = area.y + top as u16;
        let glyph = if let Some(dot) = cursor_dot(self.mode) {
            if active {
                dot.place(f, Rect::new(area.x, row, 1, 1), None, images);
            }
            // https://github.com/kovidgoyal/kitty/blob/master/kitty/decorations.c
            match (above, below) {
                (false, false) => "\u{f5ef}",
                (false, true) => "\u{f5f7}",
                (true, false) => "\u{f5f9}",
                (true, true) => "\u{f5fb}",
            }
        } else if active {
            "⊙"
        } else {
            "○"
        };
        f.buffer_mut().set_string(area.x, row, glyph, COLOR);
    }
}
