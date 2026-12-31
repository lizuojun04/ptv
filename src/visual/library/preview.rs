use super::*;
mod copy;
mod document;
use crossterm::event::KeyCode::{Char, Down, Esc, Left, Right, Up};
use crossterm::event::KeyEvent;
use pt_render::preview::Action;
use pt_render::{Embed, Presentation};

fn content_area(frame: Rect, graphic: bool) -> Rect {
    if graphic {
        Rect {
            height: frame.height.saturating_sub(1),
            ..frame
        }
    } else {
        // The bottom margin is occupied by the status line.
        frame.inner(Margin::new(2, 1))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Key {
    Media(MediaKey),
    Embedded(Embed, Rc<Path>),
}
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MediaKey {
    layout: LayoutKey,
    index: usize,
    kind: Kind,
    src: Arc<str>,
}
impl Key {
    pub fn collect(
        doc: &Document,
        dir: &Path,
        format: Option<Format>,
        keys: &mut Vec<Self>,
        mut visit: impl FnMut(usize, std::ops::Range<usize>),
    ) {
        let mut push = |(range, key)| {
            visit(keys.len(), range);
            keys.push(key);
        };
        let mut fences = doc
            .embeds()
            .iter()
            .filter(|item| item.presentation() != Presentation::Html)
            .map(|item| {
                let range = item.lines.start..item.lines.end.max(item.lines.start + 1);
                (range, Self::Embedded(item.clone(), dir.into()))
            })
            .peekable();
        let mut layout = None;
        // Keep media in source order. A tall image can start above a shorter
        // formula to its left in the same table row.
        for (index, d) in doc.media().iter().enumerate() {
            if d.kind() == Kind::Inline {
                continue;
            }
            let Some(range) = d.lines_in_row() else {
                continue;
            };
            while let Some(fence) = fences.next_if(|(lines, _)| lines.start <= range.start) {
                push(fence);
            }
            let layout = layout.get_or_insert_with(|| LayoutKey {
                format,
                ..LayoutKey::new(doc.source(), dir, doc.width())
            });
            push((
                range,
                Self::Media(MediaKey {
                    layout: layout.clone(),
                    index,
                    kind: d.kind(),
                    src: d.source().into(),
                }),
            ));
        }
        fences.for_each(push);
    }
    fn picture(&self) -> bool {
        matches!(self, Self::Media(key) if key.kind == Kind::Picture)
    }
}
struct Asset {
    diagram: Diagram,
    file: Option<Arc<Media>>,
    table: Option<rich::Lines>,
}
impl Library {
    fn preview(&mut self, key: &MediaKey, block: &Block) -> Option<Asset> {
        let view = block.borrow();
        let doc = view.document.as_ref().unwrap();
        let diagram = doc.media().get(key.index)?;
        if diagram.status() == Status::Pending {
            self.schedule(diagram.request(), block, &key.layout.dir);
            return None;
        }
        let slot = view.slots.get(&diagram.id());
        let table = if key.kind == Kind::Table {
            let expanded = self.renderer.render(doc.source(), u16::MAX, doc.base());
            expanded
                .media()
                .get(key.index)?
                .lines_in_row()
                .map(|range| expanded.lines()[range].to_vec())
        } else {
            None
        };
        Some(Asset {
            diagram: diagram.clone(),
            file: slot.and_then(|s| s.file.clone()),
            table,
        })
    }
}
pub struct Preview {
    keys: Vec<Key>,
    index: usize,
    pane: document::Pane,
    viewer: Option<Viewer>,
    player: Option<player::Player>,
    x: u16,
    y: u16,
    active: Option<Block>,
    asset: Option<Asset>,
    prefetched: bool,
    error: Option<String>,
    show_source: bool,
    notice: String,
    copying: Option<mpsc::Receiver<std::io::Result<&'static str>>>,
}
impl Preview {
    pub fn new(keys: Vec<Key>, index: usize) -> Self {
        Self {
            keys,
            index,
            pane: Default::default(),
            viewer: None,
            player: None,
            x: 0,
            y: 0,
            active: None,
            asset: None,
            prefetched: false,
            error: None,
            show_source: false,
            notice: String::new(),
            copying: None,
        }
    }
    pub fn is_file_source(&self) -> bool {
        self.pane.file_source
    }
    pub fn start_grid(&mut self, row: usize, column: usize) {
        self.pane.grid.start_at(row, column)
    }
    pub fn source(item: Embed, dir: &Path, line: usize) -> Self {
        let mut preview = Self::new(vec![Key::Embedded(item, dir.into())], 0);
        preview.show_source = true;
        preview.pane.file_source = true;
        preview.pane.source_top = line.saturating_sub(1);
        preview
    }
    pub fn path(&self) -> Option<PathBuf> {
        let Key::Media(key) = &self.keys[self.index] else {
            return None;
        };
        (key.kind == Kind::Picture)
            .then(|| local(&key.layout.dir, &key.src))
            .flatten()
    }
    // Keep the user's current preview across an unrelated edit in the document.
    pub fn reconcile(&mut self, mut next: Self) {
        if let Some(index) = next.keys.iter().position(|k| *k == self.keys[self.index]) {
            self.index = index;
            self.keys = next.keys;
            self.prefetched = false;
        } else {
            next.index = self.index.min(next.keys.len() - 1);
            *self = next
        }
    }
    pub fn assets(&self) -> Vec<PathBuf> {
        self.path().into_iter().chain(self.pane.assets()).collect()
    }
    pub fn refresh(&mut self, path: &Path) -> bool {
        if self.pane.assets().iter().any(|p| p == path) {
            self.pane.block = None;
            return true;
        }
        if self.path().as_deref() != Some(path) {
            return false;
        }
        self.active = None;
        self.asset = None;
        self.player = None;
        self.viewer = None;
        self.error = None;
        true
    }
    pub fn position(&self) -> (usize, usize) {
        (self.index, self.pane.top)
    }
    pub fn restore_position(&mut self, (index, top): (usize, usize)) {
        self.index = index.min(self.keys.len() - 1);
        self.pane.top = top;
    }
    pub fn forward_empty(&self) -> bool {
        !self.show_source && self.pane.block.is_some() && self.pane.forward.is_empty()
    }
    pub fn hints(&self) -> crate::page::Hints {
        if self.show_source {
            Default::default()
        } else {
            self.pane.hints()
        }
    }
    pub fn fragment(&mut self, id: &str) -> std::io::Result<()> {
        self.notice.clear();
        self.pane.jump(id)
    }
    pub fn link_notice(&mut self, message: String) {
        self.notice = message
    }
    pub fn tick(&mut self) -> bool {
        let copied = self.poll_copy() | self.pane.expire();
        self.player.as_mut().is_some_and(|p| p.tick()) || copied
    }
    pub fn key(&mut self, event: KeyEvent) -> bool {
        let key = event.code;
        self.notice.clear();
        let entry = &self.keys[self.index];
        match key {
            Char('s') if self.pane.file_source => return false,
            Char('n' | 'p') if self.pane.file_source => (),
            Char('s') if !entry.picture() => {
                self.show_source = !self.show_source;
                (self.x, self.y) = (0, 0)
            }
            Char(action @ ('c' | 'y' | 'Y')) => self.copy(action),
            Char('m') => return false,
            Char('p' | 'n') => {
                let n = self.keys.len();
                self.index = (self.index + if key == Char('p') { n - 1 } else { 1 }) % n;
                *self = Self::new(std::mem::take(&mut self.keys), self.index);
            }
            _ if matches!(entry, Key::Embedded(..)) => {
                return self.pane.key(event, self.show_source);
            }
            Esc | Char('q') => return false,
            _ if self.player.is_some() => self.player.as_mut().unwrap().key(key),
            _ if self.viewer.is_some() && !self.show_source => {
                let action = match key {
                    Char('+' | '=') => Action::ZoomIn,
                    Char('-') => Action::ZoomOut,
                    Char('0') => Action::Fit,
                    Char('1') => Action::Actual,
                    Char('h') | Left => Action::Left,
                    Char('l') | Right => Action::Right,
                    Char('j') | Down => Action::Down,
                    Char('k') | Up => Action::Up,
                    _ => return true,
                };
                self.viewer.as_mut().unwrap().adjust(action)
            }
            Char('h') | Left => self.x = self.x.saturating_sub(4),
            Char('l') | Right => self.x = self.x.saturating_add(4),
            Char('j') | Down => self.y = self.y.saturating_add(1),
            Char('k') | Up => self.y = self.y.saturating_sub(1),
            _ => (),
        }
        true
    }
    pub fn draw(&mut self, f: &mut Frame, library: &mut Library, images: &mut Vec<Placement>) {
        let key = &self.keys[self.index];
        let n = self.keys.len();
        let page = if self.pane.file_source {
            String::new()
        } else {
            format!(" · {}/{}", self.index + 1, n)
        };
        let key = match key {
            Key::Embedded(item, dir) => {
                self.pane
                    .draw(item, dir, self.show_source, f, library, images);
                let rect = f.area();
                let info =
                    self.pane
                        .status(item, self.show_source, &page, &self.notice, rect.width);
                f.render_widget(
                    info,
                    Rect::new(0, rect.height.saturating_sub(1), rect.width, 1),
                );
                return;
            }
            Key::Media(key) => key,
        };
        let active = self
            .active
            .get_or_insert_with(|| library.layout(key.layout.clone()));
        if self.asset.is_none()
            && let Some(item) = library.preview(key, active)
        {
            if key.kind == Kind::Picture
                && item.diagram.status() == Status::Ready
                && let (Some(file), Some(kind)) = (&item.file, pt_render::motion(&key.src))
            {
                match player::Player::new(
                    file.clone(),
                    kind,
                    item.diagram.duration_ms().unwrap_or_default(),
                    library.renderer.mode(),
                ) {
                    Ok(p) => self.player = Some(p),
                    Err(e) => self.error = Some(e.to_string()),
                }
            } else {
                self.viewer = item.diagram.viewer();
            }
            self.asset = Some(item);
        }
        if !self.prefetched {
            self.prefetched = true;
            for offset in 1..n.min(3) {
                let i = (self.index + if offset == 1 { 1 } else { n - 1 }) % n;
                let Key::Media(next) = &self.keys[i] else {
                    continue;
                };
                let block = library.layout(next.layout.clone());
                let view = block.borrow();
                let d = &view.document.as_ref().unwrap().media()[next.index];
                if d.status() == Status::Pending {
                    self.prefetched &= library.schedule(d.request(), &block, &next.layout.dir);
                }
            }
        }
        if let Some(p) = &mut self.player {
            p.draw(
                f,
                images,
                library.renderer.cell_size(),
                &page,
                n > 1,
                &self.notice,
            );
            return;
        }
        let rect = f.area();
        let graphic = !self.show_source && key.kind != Kind::Table;
        let body = content_area(rect, graphic);
        let source;
        let mut size = String::new();
        let lines = if self.show_source {
            source = rich::clean(&key.src)
                .lines()
                .map(|s| Line::from(s.to_owned()).fg(palette::TEAL))
                .collect::<Vec<_>>();
            Some(&source)
        } else {
            self.asset
                .as_ref()
                .and_then(|a| a.table.as_ref().or_else(|| a.diagram.text()))
        };
        if let Some(lines) = lines {
            let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16;
            self.x = self.x.min(width.saturating_sub(body.width));
            self.y = self.y.min((lines.len() as u16).saturating_sub(body.height));
            let area = if graphic {
                body.inner(Margin::new(
                    body.width.saturating_sub(width) / 2,
                    body.height.saturating_sub(lines.len() as u16) / 2,
                ))
            } else {
                body
            };
            for (j, line) in lines
                .iter()
                .skip(self.y as usize)
                .take(area.height as usize)
                .enumerate()
            {
                f.render_widget(
                    ratatui::widgets::Paragraph::new(line.clone()).scroll((0, self.x)),
                    Rect::new(area.x, area.y + j as u16, area.width, 1),
                );
            }
        } else if let Some(v) = &mut self.viewer {
            size = v.canvas(f, body, library.renderer.cell_size(), images);
        } else {
            let msg = match &self.asset {
                None => "Loading…",
                Some(a) => match a.diagram.status() {
                    Status::Failed(reason) => reason,
                    _ => self.error.as_deref().unwrap_or(&key.src),
                },
            };
            f.render_widget(
                ratatui::widgets::Paragraph::new(rich::clean(msg))
                    .wrap(ratatui::widgets::Wrap { trim: false }),
                body,
            );
        }
        let name = match key.kind {
            Kind::Picture => "Image",
            Kind::Svg => "SVG",
            Kind::Mermaid => "Mermaid",
            Kind::Table => "Table",
            Kind::Display | Kind::Inline => "Formula",
        };
        let mut line = Line::from(format!("{name}{page}  {size}  ").fg(palette::SAPPHIRE));
        if self.notice.is_empty() {
            let mut hints = Vec::new();
            if !size.is_empty() {
                hints.push("+/- zoom  0 fit  1 actual")
            }
            hints.push("hjkl pan");
            if key.kind != Kind::Picture {
                hints.push(if self.show_source {
                    "s preview"
                } else {
                    "s source"
                })
            }
            if n > 1 {
                hints.push("p/n switch")
            }
            hints.push(match key.kind {
                Kind::Picture => "y file  c path  Y view",
                Kind::Table => "c source",
                _ => "y/Y PNG  c source",
            });
            hints.push("q/m back");
            while hints.len() > 1 && hints.join("  ").len() + line.width() > usize::from(rect.width)
            {
                hints.remove(0);
            }
            if line.width() + 8 > usize::from(rect.width) {
                line = Line::default()
            }
            line.spans.extend(palette::hint_spans(&hints.join("  ")));
        } else {
            line.push_span(self.notice.clone().fg(palette::MINT))
        }
        f.render_widget(line, Rect::new(rect.x, rect.bottom() - 1, rect.width, 1));
    }
}
