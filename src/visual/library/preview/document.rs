use super::*;
use crossterm::event::{
    KeyCode::{PageDown, PageUp},
    KeyModifiers,
};
use pt_render::{Adapter, Format, preview::Grid};
use ratatui::widgets::Paragraph;

#[derive(Default)]
pub(super) struct Pane {
    pub block: Option<Block>,
    pub(super) grid: Grid,
    pub(super) top: usize,
    body: Rect,
    back: Vec<usize>,
    pub(super) forward: Vec<usize>,
    marker: Option<(usize, std::time::Instant)>,
    page: usize,
    pub(super) source_top: usize,
    pub(super) file_source: bool,
    left: u16,
    highlighted: Option<rich::Lines>,
    offsets: Vec<usize>,
}
impl Pane {
    pub fn hints(&self) -> crate::page::Hints {
        let mut hints = crate::page::Hints::default();
        if let Some(block) = &self.block
            && let Some(doc) = &block.borrow().document
        {
            hints.collect(doc, self.body, -(self.top as isize))
        }
        hints
    }
    pub fn expire(&mut self) -> bool {
        self.marker
            .take_if(|(_, t)| t.elapsed() >= std::time::Duration::from_millis(800))
            .is_some()
    }
    pub fn jump(&mut self, id: &str) -> std::io::Result<()> {
        let row = if id.is_empty() {
            0
        } else {
            self.block
                .as_ref()
                .and_then(|b| b.borrow().document.as_ref()?.anchor_row(id))
                .ok_or_else(|| std::io::Error::other(format!("Anchor not found: #{id}")))?
        };
        self.back.push(self.top);
        self.forward.clear();
        self.top = row.saturating_sub(self.page / 5);
        self.marker = Some((row, std::time::Instant::now()));
        Ok(())
    }
    pub fn assets(&self) -> Vec<PathBuf> {
        self.block
            .as_ref()
            .map(|b| b.borrow().assets().cloned().collect())
            .unwrap_or_default()
    }
    pub fn cell(&self) -> Option<Result<String, &'static str>> {
        let view = self.block.as_ref()?.borrow();
        let doc = view.document.as_ref()?;
        doc.table()?;
        Some(
            self.grid
                .cell(doc)
                .map(|c| c.into_owned())
                .ok_or("No field"),
        )
    }

    pub fn key(&mut self, event: KeyEvent, source: bool) -> bool {
        if !source && let Some(block) = &self.block {
            let mut view = block.borrow_mut();
            let doc = view.document.as_mut().unwrap();
            if doc.table().is_some() {
                return self.grid.key(doc, event);
            }
        }
        if !source
            && (event.code == crossterm::event::KeyCode::Tab
                || event.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(event.code, Char('o' | 'i')))
        {
            let (from, to) = if event.code == Char('o') {
                (&mut self.back, &mut self.forward)
            } else {
                (&mut self.forward, &mut self.back)
            };
            if let Some(top) = from.pop() {
                to.push(self.top);
                self.top = top;
                self.marker = None;
            }
            return true;
        }
        let top = if source || self.block.is_none() {
            &mut self.source_top
        } else {
            &mut self.top
        };
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        match event.code {
            Esc | Char('q') => return false,
            Char('j') | Down => *top = top.saturating_add(1),
            Char('k') | Up => *top = top.saturating_sub(1),
            Char('h') | Left => self.left = self.left.saturating_sub(4),
            Char('l') | Right => self.left = self.left.saturating_add(4),
            Char('0') => self.left = 0,
            Char('g') => *top = 0,
            Char('G') => *top = usize::MAX,
            PageDown => *top = top.saturating_add(self.page),
            PageUp => *top = top.saturating_sub(self.page),
            Char('d') if ctrl => *top = top.saturating_add(self.page.div_ceil(2)),
            Char('u') if ctrl => *top = top.saturating_sub(self.page.div_ceil(2)),
            _ => (),
        }
        true
    }

    pub fn draw(
        &mut self,
        item: &Embed,
        dir: &Path,
        source: bool,
        f: &mut Frame,
        lib: &mut Library,
        images: &mut Vec<Placement>,
    ) {
        let graphic = !source && matches!(item.format(), Some(Format::Mermaid | Format::Svg));
        let body = content_area(f.area(), graphic);
        self.page = body.height as usize;
        self.body = body;
        if body.is_empty() {
            return;
        }
        if source || item.format().is_none() {
            self.draw_source(item, source, f, body);
            return;
        }
        let block = self.block.get_or_insert_with(|| {
            let doc = item
                .open(&lib.renderer, body.width, dir.to_string_lossy())
                .unwrap();
            View::markdown(doc, dir, &mut lib.sizes)
        });
        {
            let mut view = block.borrow_mut();
            let doc = view.document.as_mut().unwrap();
            doc.resize(body.width);
            if doc.table().is_some() {
                self.grid.draw(doc, f, body);
                return;
            }
            self.top = self.top.min(doc.height().saturating_sub(self.page));
        }
        let rows = self.top..self.top + self.page;
        lib.fill(block, dir, rows.clone());
        let view = block.borrow();
        let doc = view.document.as_ref().unwrap();
        for (i, line) in doc
            .lines()
            .iter()
            .skip(self.top)
            .take(self.page)
            .enumerate()
        {
            f.render_widget(line, Rect::new(body.x, body.y + i as u16, body.width, 1));
        }
        for d in doc.visible(rows) {
            d.paint(f, body, -(self.top as isize), images)
        }
        if let Some((row, _)) = self.marker
            && body.x > 0
        {
            crate::page::paint_mark(
                f.buffer_mut(),
                Rect {
                    x: body.x - 1,
                    ..body
                },
                row as isize - self.top as isize,
            );
        }
        if doc.height() == 0 {
            f.render_widget("No visible content · s source".fg(palette::TEAL), body)
        }
    }

    fn draw_source(&mut self, item: &Embed, source: bool, f: &mut Frame, area: Rect) {
        let raw = item.source();
        let plain = matches!(item.format(), Some(Format::Csv | Format::Tsv))
            || (item.format().is_none() && source);
        // A file can include megabytes of data URLs. Only highlight the visible rows.
        let indexed = plain || self.file_source;
        let lines = if indexed {
            if self.offsets.is_empty() {
                self.offsets.push(0);
                self.offsets
                    .extend(raw.match_indices('\n').map(|(n, _)| n + 1));
                if self.offsets.last() != Some(&raw.len()) {
                    self.offsets.push(raw.len())
                }
            }
            self.offsets.len() - 1
        } else {
            self.highlighted
                .get_or_insert_with(|| item.source_lines())
                .len()
        };
        self.source_top = self.source_top.min(lines.saturating_sub(self.page));
        let visible: Vec<_> = (self.source_top..lines.min(self.source_top + self.page))
            .map(|i| {
                if indexed {
                    let line = rich::clean(
                        raw[self.offsets[i]..self.offsets[i + 1]].trim_end_matches(['\r', '\n']),
                    );
                    if plain {
                        Line::from(line)
                    } else {
                        rich::code(&line, item.language()).pop().unwrap_or_default()
                    }
                } else {
                    self.highlighted.as_ref().unwrap()[i].clone()
                }
            })
            .collect();
        let width = visible.iter().map(Line::width).max().unwrap_or(0);
        self.left = self.left.min(
            width
                .saturating_sub(area.width as usize)
                .min(u16::MAX as usize) as u16,
        );
        f.render_widget(Paragraph::new(visible).scroll((0, self.left)), area)
    }

    pub fn status(
        &self,
        item: &Embed,
        source: bool,
        page: &str,
        notice: &str,
        width: u16,
    ) -> Line<'static> {
        let label = match item.format() {
            Some(fmt) => fmt.name(),
            None if item.language().is_empty() => "Code",
            None => item.language(),
        };
        let mut title = format!("{label}{page}");
        let mut help = if source {
            "s preview  c source"
        } else {
            "s source  c copy"
        };
        if !source && let Some(block) = &self.block {
            let view = block.borrow();
            let doc = view.document.as_ref().unwrap();
            if !doc.links(self.top..self.top + self.page).is_empty() {
                help = "F links  s source  c copy"
            }
            if let Some(t) = doc.table() {
                let (row, col) = self.grid.position();
                title.push_str(&format!(
                    "  {}/{} rows  {}/{} cols",
                    (row + 1).min(t.rows()),
                    t.rows(),
                    (col + 1).min(t.columns().len()),
                    t.columns().len()
                ));
                if self.grid.detail() {
                    help = "Esc back  y cell  s source";
                } else {
                    title.push_str(&format!("  {:?}", t.mode()));
                    help = if t.scrollable() {
                        "h/l cols  s source  w mode  Enter cell  y cell"
                    } else {
                        "s source  w mode  Enter cell  y cell  c copy"
                    };
                }
            }
        }
        if title.len() + help.len() + 2 > width as usize && help.contains("w mode") {
            help = "h/l  s source  w  Enter cell  y copy";
        }
        let mut line = Line::from(format!("{title}  ").fg(palette::SAPPHIRE));
        if !notice.is_empty() {
            line.push_span(notice.to_owned().fg(palette::MINT));
        } else {
            let text = if self.file_source {
                format!("{help}  q/m back")
            } else {
                format!("{help}  n/p switch  q/m back")
            };
            let hints = if line.width() + text.len() <= width as usize {
                &text
            } else {
                help
            };
            line.spans.extend(palette::hint_spans(hints));
        }
        line
    }
}
