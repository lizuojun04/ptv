use super::{
    Art, Diagram, Kind, Layout, cell_size, math, palette, placeholder,
    rich::{self, Lines},
    size,
};
use ratatui::prelude::*;

#[derive(Default)]
pub(super) struct Cell {
    pub head: Line<'static>,
    row_offset: usize,
    row_height: usize,
    pub fitted: Option<(super::Texture, u32, u32)>,
}

impl Diagram {
    pub(crate) fn band(&self) -> std::ops::Range<usize> {
        if let Some(cell) = &self.cell {
            let top = self.top.saturating_sub(cell.row_offset);
            top..top + cell.row_height
        } else {
            self.top..self.top + self.height
        }
    }

    fn fallback(&self) -> Span<'static> {
        match (&self.kind, &self.art) {
            (Kind::Picture, None) => "Loading image…".fg(palette::SUBTEXT0),
            (Kind::Picture, Some(Art::Failed(message))) => (*message).fg(palette::CORAL),
            _ => self.src.to_string().fg(palette::TEAL),
        }
    }

    pub(super) fn cell_cols(&self) -> usize {
        if let Some((w, h)) = self.pixels() {
            let (cw, ch) = cell_size();
            return match self.kind {
                Kind::Picture => size::picture_cols(w, h),
                Kind::Display => (w as f32 * ch / (cw * math::EM * 0.88)).round().max(1.) as usize,
                _ => (w as f32 * ch / (cw * math::ROW)).round().max(1.) as usize,
            };
        }
        if let Some((cols, _)) = self.character_size(usize::MAX) {
            return cols;
        }
        match &self.art {
            Some(Art::Text(lines)) => lines.iter().map(Line::width).max().unwrap_or(1),
            _ => self.fallback().width(),
        }
    }

    fn cell_content(&mut self, width: usize) -> Lines {
        let mut rows = if let Some((w, h)) = self.pixels() {
            let (cw, ch) = cell_size();
            self.width = width;
            let height = if self.kind == Kind::Picture {
                size::picture_rows(width, w, h)
            } else {
                (width as f32 * cw * h as f32 / (w as f32 * ch))
                    .round()
                    .max(1.) as usize
            };
            if let Some(Art::Image(texture, ..)) = &self.art {
                // Kitty stretches placements to whole cells. Pad the thumbnail
                // when rounding changes the aspect, keeping the original for F1.
                let (tw, th) = (
                    (2. * width as f32 * cw).round() as u32,
                    (2. * height as f32 * ch).round() as u32,
                );
                let needs_fit = (tw as f32 * h as f32 / w as f32).round() as u32 != th;
                let cell = self.cell.as_mut().unwrap();
                if !needs_fit {
                    cell.fitted = None;
                } else if !matches!(cell.fitted, Some((_,w,h)) if w==tw && h==th) {
                    cell.fitted = texture.fit(tw, th).map(|t| (t, tw, th));
                }
            }
            self.reserved(width, height)
        } else if let Some((cols, rows)) = self.character_size(width) {
            self.character_picture(cols, rows)
        } else {
            match &self.art {
                Some(Art::Text(lines)) => lines
                    .iter()
                    .flat_map(|l| rich::wrap(l.clone(), width))
                    .collect(),
                _ => rich::wrap(Line::from(self.fallback()), width),
            }
        };
        for line in &mut rows {
            line.push_span(" ".repeat(width.saturating_sub(line.width())));
        }
        self.height = rows.len();
        rows
    }
}

impl Layout<'_> {
    // Track the whole row, including padding above and below shorter cells.
    pub(crate) fn align_cell(&mut self, line: &Line, offset: usize, height: usize) {
        for span in line.spans.iter().filter(|s| placeholder(s)) {
            let id = span.content.trim().parse::<usize>().unwrap();
            let cell = self.items[id].cell.as_mut().unwrap();
            cell.row_offset = offset;
            cell.row_height = height;
        }
    }

    pub fn add_cell(&mut self, src: String, kind: Kind) -> Span<'static> {
        self.insert(src, kind, true)
    }

    // Reserve the full rectangle before row alignment. The top-left marker is
    // resolved after wrapping, quoting and list indentation have fixed x/y.
    pub fn expand_cell(&mut self, line: Line<'static>) -> Lines {
        if !line.spans.iter().any(placeholder) {
            return vec![line];
        }
        let mut parts = vec![];
        let mut center = false;
        let mut height = 1;
        for span in line.spans {
            let width = span.width();
            let rows = if placeholder(&span) {
                let id = span.content.trim().parse::<usize>().unwrap();
                let d = &mut self.items[id];
                center |= d.kind != Kind::Inline;
                let mut rows = d.cell_content(width);
                d.cell.as_mut().unwrap().head = std::mem::replace(&mut rows[0], Line::from(span));
                rows
            } else {
                vec![Line::from(span)]
            };
            height = height.max(rows.len());
            parts.push((width, rows));
        }
        let base = if center {
            Line::default().centered()
        } else {
            Line::default()
        };
        let mut result = vec![base; height];
        for (width, mut rows) in parts {
            let start = (height - rows.len()) / 2;
            for (y, row) in result.iter_mut().enumerate() {
                if let Some(part) = y.checked_sub(start).and_then(|i| rows.get_mut(i)) {
                    row.spans.append(&mut part.spans);
                } else {
                    row.push_span(" ".repeat(width));
                }
            }
        }
        result
    }
}
