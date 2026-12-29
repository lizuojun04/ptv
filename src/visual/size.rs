use super::{Art, Diagram, Kind, Mode, cell_size};
use image::ImageReader;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Size {
    Pixels(u32, u32),
    Cells(usize, usize),
}

impl Size {
    pub fn header(path: &Path, mode: Mode) -> Option<Self> {
        if !path.is_file() {
            return None;
        }
        let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
        let (w, h) = reader.into_dimensions().ok()?;
        (w > 0 && h > 0).then(|| Self::picture(w, h, mode))
    }

    pub fn picture(w: u32, h: u32, mode: Mode) -> Self {
        if mode != Mode::Blocks {
            return Self::Pixels(w, h);
        }
        let (cols, pixels) = thumbnail(w, h);
        Self::Cells(cols as usize, pixels.div_ceil(2) as usize)
    }

    pub fn estimate(mode: Mode) -> Self {
        Self::picture(1280, 720, mode)
    }
}

pub(super) fn thumbnail(w: u32, h: u32) -> (u32, u32) {
    let scale = (56. / w as f64).min(26. / h as f64);
    let fit = |n| ((n as f64 * scale).round() as u32).max(1);
    (fit(w), fit(h))
}

pub(super) fn picture_cols(w: u32, h: u32) -> usize {
    let (cw, ch) = cell_size();
    let scale = (14. * ch / h as f32).min(1.);
    (w as f32 * scale / cw).ceil().max(1.) as usize
}

pub(super) fn picture_rows(cols: usize, w: u32, h: u32) -> usize {
    let (cw, ch) = cell_size();
    (cols as f32 * cw * h as f32 / (w as f32 * ch))
        .round()
        .clamp(1., 14.) as usize
}

impl Diagram {
    pub(crate) fn measuring(&self) -> bool {
        self.kind == Kind::Picture && self.height > 0 && self.size.is_none() && self.art.is_none()
    }

    pub(super) fn pixels(&self) -> Option<(u32, u32)> {
        match (self.art.as_ref(), self.size) {
            (Some(Art::Image(_, w, h)), _) => Some((*w, *h)),
            (None, Some(Size::Pixels(w, h))) => Some((w, h)),
            _ => None,
        }
    }

    pub(super) fn character_size(&self, available: usize) -> Option<(usize, usize)> {
        if self.kind != Kind::Picture {
            return None;
        }
        let (w, h) = match (&self.art, self.size) {
            (Some(Art::Text(lines)), _) => (lines.first()?.width(), lines.len()),
            (None, Some(Size::Cells(w, h))) => (w, h),
            _ => return None,
        };
        let cols = w.min(available).max(1);
        Some((cols, (h * cols / w.max(1)).max(1)))
    }
}
