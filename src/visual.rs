mod math;
mod mermaid;
mod picture;
mod player;
mod size;
mod table;
mod unicode;
use size::Size;

use crate::{
    graphics::{Crop, Mode, Texture, cell_size},
    palette,
    rich::{self, Lines},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ratatui::prelude::*;
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

// Only virtual spans are hidden. They reserve cells until wrapping and table
// layout have established their final coordinates.
pub fn placeholder(span: &Span) -> bool {
    span.style.add_modifier.contains(Modifier::HIDDEN)
}
#[derive(Copy, Clone, Eq, Hash, PartialEq)]
pub enum Kind {
    Mermaid,
    Table,
    Picture,
    Inline,
    Display,
}
enum Output {
    Png(Vec<u8>, u32, u32),
    Text(Lines),
    Source,
}
impl Kind {
    fn render(self, src: &str, graphics: bool, table: bool, measured: &dyn Fn(u32, u32)) -> Output {
        match self {
            Self::Picture => unreachable!(),
            Self::Mermaid => mermaid::render(src, graphics, measured),
            Self::Table => Output::Text(rich::tsv(src, usize::MAX)),
            _ => math::render(src, self == Self::Display, graphics, table, measured),
        }
    }
}

pub fn closed(raw: &str) -> bool {
    // pulldown-cmark synthesizes End(CodeBlock) even for an incomplete stream.
    let Some((first, last)) = raw.trim_end().rsplit_once('\n') else {
        return false;
    };
    let fence = first
        .trim_start()
        .bytes()
        .take_while(|c| matches!(c, b'`' | b'~'))
        .count();
    let last = last.trim_start_matches([' ', '>', '\t']);
    fence >= 3 && last.len() >= fence && last.bytes().all(|b| b == first.trim_start().as_bytes()[0])
}

#[derive(Clone)]
enum Art {
    Image(Texture, u32, u32),
    Text(std::rc::Rc<Lines>),
    Failed(&'static str),
    Source,
}
pub struct Diagram {
    kind: Kind,
    block_source: Option<Arc<str>>,
    src: Arc<str>,
    art: Option<Art>,
    size: Option<Size>,
    duration: u64,
    fingerprint: Option<u64>,

    cell: Option<table::Cell>,
    top: usize,
    left: usize,
    width: usize,
    height: usize,
}
impl Diagram {
    fn new(src: String, kind: Kind) -> Self {
        Self {
            kind,
            block_source: None,
            src: src.into(),
            art: None,
            size: None,
            duration: 0,
            fingerprint: None,

            cell: None,
            top: 0,
            left: 0,
            width: 0,
            height: 0,
        }
    }

    pub fn lines_in_row(&self) -> Option<std::ops::Range<usize>> {
        (self.height > 0 && !matches!(self.art, Some(Art::Source | Art::Failed(_))))
            .then_some(self.top..self.top + self.height)
    }

    pub fn snippet(&self) -> Option<rich::Snippet> {
        let source = self.block_source.as_ref()?;
        (self.height > 0).then(|| rich::Snippet {
            lines: self.top..self.top + self.height,
            source: source.clone(),
        })
    }

    fn source(&self) -> &str {
        self.block_source.as_deref().unwrap_or(&self.src)
    }

    fn lines(&mut self, width: usize, interactive: bool) -> Lines {
        if self.kind == Kind::Table {
            return rich::tsv(&self.src, width);
        }
        if self.kind == Kind::Display {
            return self.formula_text(width);
        }
        let available = width.saturating_sub(4);
        let picture = self.kind == Kind::Picture;
        let (name, title) = if picture {
            let name = match player::motion(&self.src) {
                Some(player::Motion::Gif) => " GIF",
                Some(player::Motion::Video) => " video",
                None => " image",
            };
            (name, palette::IMAGE_TITLE)
        } else {
            ("mermaid", palette::AQUA)
        };
        let mut hint = String::new();
        if picture && player::motion(&self.src) == Some(player::Motion::Video) {
            let stamp = if self.duration > 0 {
                player::time(self.duration)
            } else {
                "--:--".into()
            };
            if width >= name.width() + stamp.len() + 9 {
                hint = format!(" · {stamp}");
            }
        }
        if interactive && width >= 30 && name.width() + hint.width() + 18 <= width {
            hint.push_str(" · m preview");
        }
        let (lines, cols) = if width >= 7
            && let Some((w, h)) = self.pixels()
        {
            let (cols, rows) = if picture {
                let cols = available.min(size::picture_cols(w, h));
                (cols, size::picture_rows(cols, w, h))
            } else {
                let (cw, ch) = cell_size();
                let cols = available.min(w.div_ceil(24) as usize);
                (
                    cols,
                    (cols as f32 * cw * h as f32 / (w as f32 * ch))
                        .ceil()
                        .max(1.) as usize,
                )
            };
            (self.reserved(cols, rows), cols)
        } else if let Some((cols, rows)) = self.character_size(available.max(1)) {
            (self.character_picture(cols, rows), cols)
        } else {
            match &self.art {
                Some(Art::Text(lines)) => {
                    let cols = lines.iter().map(Line::width).max().unwrap_or(0);
                    if cols > available {
                        if !picture && (!interactive || width < 30) {
                            return rich::code_block(self.source(), "mermaid", width);
                        }
                        // Clip each row at the same column; wrapping would break the edges.
                        let rows = lines
                            .iter()
                            .cloned()
                            .map(|line| {
                                if line.width() <= available {
                                    return line;
                                }
                                let mut first =
                                    rich::wrap(line, available.saturating_sub(1).max(1)).remove(0);
                                first.push_span("…".fg(palette::AQUA));
                                first
                            })
                            .collect();
                        return rich::framed_block(
                            rows,
                            name,
                            " · m pan",
                            width,
                            palette::OVERLAY1,
                            title,
                        );
                    }
                    (lines.as_ref().clone(), cols)
                }
                None if picture => return vec![Line::from("…".fg(palette::SUBTEXT0))],
                Some(Art::Failed(message)) => {
                    return vec![Line::from((*message).fg(palette::CORAL))];
                }
                _ if picture => return vec![Line::from("[Image]".fg(palette::PICTURE))],
                _ => return rich::code_block(self.source(), "mermaid", width),
            }
        };
        if width < 7 {
            return lines;
        }
        let frame = (cols + 4).max(name.width() + hint.width() + 6).min(width);
        self.left += (frame - cols) / 2;
        self.width = cols;
        rich::framed_block(lines, name, &hint, frame, palette::OVERLAY1, title)
    }
}

pub struct Layout<'a> {
    cache: Option<&'a mut Vec<Diagram>>,
    old: std::collections::VecDeque<Diagram>,
    items: Vec<Diagram>,
}
impl<'a> Layout<'a> {
    pub fn new(mut cache: Option<&'a mut Vec<Diagram>>) -> Self {
        let old = cache
            .as_deref_mut()
            .map(std::mem::take)
            .unwrap_or_default()
            .into();
        Self {
            cache,
            old,
            items: vec![],
        }
    }
    pub fn interactive(&self) -> bool {
        self.cache.is_some()
    }
    pub fn add(&mut self, src: String, kind: Kind) -> Span<'static> {
        self.insert(src, kind, false)
    }
    pub fn add_fence(
        &mut self,
        source: String,
        output: Option<String>,
        kind: Kind,
    ) -> Span<'static> {
        let (body, original) = match output {
            Some(body) => (body, Some(Arc::from(source))),
            None => (source, None),
        };
        let mark = self.add(body, kind);
        let item = self.items.last_mut().unwrap();
        item.block_source = Some(original.unwrap_or_else(|| item.src.clone()));
        mark
    }
    fn insert(&mut self, src: String, kind: Kind, table: bool) -> Span<'static> {
        let mut d = self
            .old
            .iter()
            .position(|d| d.kind == kind && *d.src == src && d.cell.is_some() == table)
            .and_then(|i| self.old.remove(i))
            .unwrap_or_else(|| Diagram::new(src, kind));
        if self.cache.is_none() && kind != Kind::Table {
            d.art = Some(match kind.render(&d.src, false, table, &|_, _| {}) {
                Output::Text(lines) => Art::Text(lines.into()),
                _ => Art::Source,
            });
        }
        d.width = 0;
        d.height = 0;
        d.block_source = None;
        let index = self.items.len();
        let mark = if table {
            d.cell.get_or_insert_default();
            Span::raw(format!("{index:<cols$}", cols = d.cell_cols())).hidden()
        } else {
            match (&kind, &d.art) {
                (Kind::Inline, Some(Art::Source)) => d.src.to_string().fg(palette::TEAL),
                (Kind::Inline, _) => {
                    Span::raw(format!("{index:<cols$}", cols = d.inline_cols())).hidden()
                }
                _ => Span::raw(index.to_string()).hidden(),
            }
        };
        self.items.push(d);
        mark
    }
    pub fn finish(mut self, lines: Lines, width: usize) -> Lines {
        if self.items.is_empty() {
            return lines;
        }
        let mut out = Lines::new();
        let mut lines = lines.into_iter();
        while let Some(mut line) = lines.next() {
            let mut x = 0;
            let mut block = None;
            let mut cells = vec![];
            for (k, span) in line.spans.iter_mut().enumerate() {
                if placeholder(span) {
                    let id = span.content.trim().parse::<usize>().unwrap();
                    let d = &mut self.items[id];
                    d.top = out.len();
                    d.left = x;
                    if let Some(cell) = &mut d.cell {
                        cells.push((k, std::mem::take(&mut cell.head.spans)));
                        x += span.width();
                        continue;
                    }
                    if d.kind != Kind::Inline {
                        block = Some(id);
                        break;
                    }
                    d.height = 1;
                    *span = d.inline_span(span.width());
                }
                x += span.width();
            }
            for (k, spans) in cells.into_iter().rev() {
                line.spans.splice(k..=k, spans);
            }
            if let Some(id) = block {
                line.spans.pop();
                let available = width.saturating_sub(x).max(1);
                let body =
                    math::frame(&mut self.items, id, &line, &mut lines, available, out.len())
                        .unwrap_or_else(|| {
                            let d = &mut self.items[id];
                            let body = d.lines(available, self.cache.is_some());
                            d.height = body.len();
                            body
                        });
                for mut row in body {
                    row.spans.splice(0..0, line.spans.clone());
                    out.push(row);
                }
            } else {
                out.push(line);
            }
        }
        if let Some(items) = self.cache {
            *items = self.items;
        }
        out
    }
}

mod library;
pub use library::{Library, Preview};
impl Diagram {
    pub fn paint(
        &self,
        f: &mut Frame,
        rect: Rect,
        top: isize,
        placements: &mut Vec<crate::graphics::Placement>,
    ) {
        let d = self;
        let y = top + d.top as isize;
        let Some(Art::Image(texture, w, h)) = &d.art else {
            return;
        };
        if d.width == 0 || d.left + d.width > usize::from(rect.width) {
            return;
        }
        let (texture, w, h) = d
            .cell
            .as_ref()
            .and_then(|c| c.fitted.as_ref())
            .map_or((texture, w, h), |(t, w, h)| (t, w, h));
        let border =
            usize::from(d.cell.is_none() && matches!(d.kind, Kind::Picture | Kind::Mermaid));
        let height = d.height.saturating_sub(2 * border);
        let y = y + border as isize;
        let skip = (-y).max(0) as usize;
        let visible = height
            .saturating_sub(skip)
            .min((rect.height as usize).saturating_sub(y.max(0) as usize));
        if visible == 0 {
            return;
        }
        let area = Rect::new(
            rect.x + d.left as u16,
            rect.y + y.max(0) as u16,
            d.width as u16,
            visible as u16,
        );
        let crop = (height != visible).then(|| {
            let sy = skip * (*h as usize) / height;
            Crop {
                x: 0,
                y: sy as u32,
                width: *w,
                height: (((skip + visible) * (*h as usize) / height - sy).max(1)) as u32,
                actual: false,
            }
        });
        texture.place(f, area, crop, placements);
    }
}
