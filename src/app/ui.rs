use super::*;
use crate::{clip, graphics::Placement, palette::*, rich};
use ratatui::{prelude::*, widgets::Clear};

fn nums(n: usize, alphabet: &str) -> String {
    n.to_string()
        .bytes()
        .map(|v| alphabet.chars().nth((v - b'0') as usize).unwrap())
        .collect()
}
fn rule(f: &mut Frame, r: Rect, vertical: bool) {
    if r.is_empty() {
        return;
    }
    if vertical {
        for y in r.y..r.bottom() {
            f.buffer_mut()[(r.x, y)].set_symbol("│").set_fg(TABLE_RULE);
        }
    } else {
        f.render_widget("─".repeat(r.width as usize).fg(TABLE_RULE), r)
    }
}
fn top_label(f: &mut Frame, r: Rect, s: &str) {
    if r.width == 0 {
        return;
    }
    let row = Rect::new(r.x, 0, r.width, 1);
    f.buffer_mut().set_style(row, Style::new().bg(SELECT_BG));
    f.render_widget(
        clip(s.to_owned(), row.width, false).fg(SUBTEXT1).bold(),
        row,
    );
}
impl App {
    fn tabs(&self, f: &mut Frame, bar: Rect) {
        if self.sidebar.is_none() {
            top_label(f, self.left, "  File explorer");
        }
        top_label(f, self.right, "  Outline");
        let mut items = vec![];
        let mut width = 0;
        for (n, (&id, doc)) in self.docs.iter().enumerate() {
            let file = if id == 0 {
                "PTV".to_owned()
            } else {
                tree::name(&doc.path)
            };
            let (glyph, color) = tree::icon(&file);
            let current = id == self.id();
            let caption = if self
                .docs
                .values()
                .any(|d| d.path != doc.path && d.path.file_name() == doc.path.file_name())
            {
                format!("{}/{}", tree::name(doc.dir()), file)
            } else {
                file
            };
            let label = format!(" {}·{} ", nums(id, "⁰¹²³⁴⁵⁶⁷⁸⁹"), nums(n + 1, "₀₁₂₃₄₅₆₇₈₉"));
            let mut line = Line::from(vec![
                if current {
                    "▎".fg(MINT)
                } else {
                    "│".fg(TABLE_RULE)
                },
                label.fg(if current { AQUA } else { OVERLAY1 }),
                format!("{glyph} ").fg(color),
                format!(
                    "{}  ",
                    clip(caption, bar.width.saturating_sub(11).clamp(1, 36), true)
                )
                .fg(if current { TEXT } else { SUBTEXT0 }),
            ]);
            if current {
                line = line.bg(SELECT_BG).bold()
            }
            width += line.width();
            items.push((line, current));
        }
        let mut start = 0;
        while width > bar.width as usize && start < items.len() && !items[start].1 {
            width -= items[start].0.width();
            start += 1
        }
        let mut x = bar.x;
        for (line, _) in items.into_iter().skip(start) {
            let w = (line.width() as u16).min(bar.right() - x);
            f.render_widget(line, Rect::new(x, 0, w, 1));
            x += w;
            if x >= bar.right() {
                break;
            }
        }
    }
    fn editor_area(&self) -> Option<Rect> {
        let grid = self.page().edit_rect;
        (grid.width >= 12 && grid.height >= 3).then_some(grid)
    }
    pub fn editor_cursor(&self) -> Option<(Position, &str)> {
        let editor = self.editor.as_ref()?;
        editor.change()?;
        Some((editor.cursor(self.editor_area()?)?, editor.mode()))
    }
    pub fn paint_finder(&self, f: &mut Frame) -> Rect {
        self.finder
            .as_ref()
            .unwrap()
            .panel
            .draw(f, self.finder_focused())
    }
    pub fn paint_editor(&mut self, f: &mut Frame) -> [Rect; 2] {
        let area = f.area();
        let Some(grid) = self.editor_area() else {
            return [Rect::default(); 2];
        };
        let editor = self.editor.as_mut().unwrap();
        let status = editor.mode_changed();
        let grid = editor.draw(f, grid, false);
        if !status {
            return [grid, Rect::default()];
        }
        let footer = Rect::new(0, area.bottom() - 1, area.width, 1);
        f.render_widget(Clear, footer);
        self.footer(f, footer);
        let buf = f.buffer_mut();
        let offset = buf.index_of(0, footer.y);
        self.library
            .renderer
            .plugins()
            .apply_cells(&mut buf.content[offset..]);
        [grid, footer]
    }
    fn footer(&self, f: &mut Frame, r: Rect) {
        let doc = self.doc();
        let page = self.page();
        let mode = if let Some(e) = &self.editor
            && self.editing()
        {
            format!("{} {}", e.label(), e.mode().to_uppercase())
        } else if self.picker.is_some() {
            "OPEN".to_owned()
        } else if self.hints.is_some() {
            "LINK".to_owned()
        } else if matches!(self.focus, Focus::Page(_)) && page.reader.origin().is_some() {
            format!("VISUAL · {}", page.reader.selected().len())
        } else {
            match self.focus {
                Focus::Hosts => "HOSTS",
                Focus::Tree => "FILES",
                Focus::Outline => "OUTLINE",
                _ if page.reader.cursor().is_some() => "BLOCK",
                _ => "READ",
            }
            .to_owned()
        };
        let searching = match self.focus {
            Focus::Tree => self.tree.has_search() && self.prefix != "c",
            Focus::Page(_) => page.has_search() && !self.editing() && self.hints.is_none(),
            Focus::Outline | Focus::Hosts | Focus::Finder => false,
        } && self.prompt.is_none()
            && self.picker.is_none()
            && self.notice.is_empty();
        let remote = self
            .remote
            .as_ref()
            .map(|r| r.session.status(&doc.path, self.editing()));
        let left = if searching {
            let mut line = if self.focus == Focus::Tree {
                self.tree.find_bar(self.left.width)
            } else {
                page.find_bar(&mode, (r.width / 3).clamp(25, 48).min(r.width))
            };
            if let Some(status) = remote {
                line.push_span(format!("   {status}").fg(SUBTEXT0));
            }
            line
        } else if self.finder_focused() {
            let panel = &self.finder.as_ref().unwrap().panel;
            let mut left = Line::from(" FIND ".bg(SELECT_BG).fg(AQUA).bold());
            left.push_span("  ");
            let hint = match r.width {
                0..=29 => "Esc back",
                30..=57 => "Enter open   Esc back",
                _ => panel.hint(),
            };
            left.spans.extend(hint_spans(hint));
            if r.width >= 76 {
                left.spans.extend(hint_spans("   Alt+k read"));
            }
            left
        } else if let Some((prompt, txt)) = &self.prompt {
            let label = match prompt {
                Prompt::Host(cmd) => cmd.label(),
                Prompt::Rename(_) => "Rename".into(),
                Prompt::Create(_) => "Create · end with / for directory".into(),
                Prompt::Delete(p) => format!("Delete {}?  y/N", tree::name(p)),
                Prompt::Paste(..) => "Paste as".into(),
            };
            Line::from(vec![
                format!(" {label}   ").fg(PEACH),
                rich::clean(txt).fg(TEXT),
                "▏".fg(MINT),
            ])
        } else {
            let mode = if let Some(status) = remote {
                format!("{mode}   {status}")
            } else {
                mode
            };
            let msg = if self.picker.is_some() {
                "Choose a window · Esc cancel"
            } else if self.hints.is_some() {
                "Type hint · Esc cancel"
            } else if !self.notice.is_empty() {
                &self.notice
            } else if self.editing() {
                match self.editor.as_ref().unwrap().mode() {
                    "insert" => "jk / Esc  normal",
                    "normal" => "i insert   Esc / q save & select   :q! discard",
                    _ => "Esc  normal",
                }
            } else {
                match self.focus {
                    Focus::Hosts => {
                        "Alt+j files  Enter open  n new  r rename  d remove  a manage  x disconnect  H hive"
                    }
                    Focus::Tree if self.prefix == "c" => {
                        "c path   d directory   f filename   n stem   r relative"
                    }
                    Focus::Tree if self.sidebar.is_none() => {
                        "/ search   h/l folder   s root   . hidden   I ignored   y/x/p   ? help"
                    }
                    Focus::Tree => {
                        "/ search   Alt+k hosts   h/l folder   s root   . hidden   I ignored   y/x/p   ? help"
                    }
                    Focus::Outline => "j/k move   h/l fold   Tab preview   o/Enter jump",
                    _ if page.reader.origin().is_some() => {
                        "j/k extend   d/y/p delete/copy/paste   u/r undo/redo   v/Esc back"
                    }
                    _ if page.reader.cursor().is_some() && doc.reading.is_some() => {
                        "j/k move   v visual   i edit   s source   y copy   u/r undo/redo   q back"
                    }
                    _ if page.reader.cursor().is_some() => {
                        "j/k move   v visual   i source   o/O below/above   d/y/p delete/copy/paste   u/r undo/redo   q back"
                    }
                    _ if page.sheet() => "/ search   h/l columns   w wrap   i block   v visual   s source   m grid   ? help",
                    _ if doc.flow() => page.media_error.unwrap_or(
                        "/ search   i block   v visual   F links   s source   m preview   Space o outline   ? help",
                    ),
                    _ if doc.selectable()=>page.media_error.unwrap_or("/ search   i block   v visual   s source   m preview   ? help"),
                    _ if doc.media => page
                        .media_error
                        .unwrap_or("m preview   Space e files   ? help"),
                    _ if self.id() != 0 => "/ search   Space e files   Space ff find   ? help",
                    _ => "Space e files   Space ff find   ? help",
                }
            };
            let prefix = if self.prefix.is_empty() && self.repeat == 0 {
                String::new()
            } else {
                format!(
                    "  {}{} … ",
                    if self.repeat > 0 {
                        self.repeat.to_string()
                    } else {
                        String::new()
                    },
                    self.prefix.replace(' ', "Space ")
                )
            };
            Line::from(vec![
                format!(" {mode} ").bg(SELECT_BG).fg(MINT).bold(),
                prefix.fg(PEACH),
                format!("  {}", rich::clean(msg).replace('\n', " ")).fg(
                    if self.notice.is_empty() {
                        SUBTEXT0
                    } else {
                        PEACH
                    },
                ),
            ])
        };
        let info = format!(
            " {}   {} / {}  ",
            tree::name(&doc.path),
            page.reader.current() + 1,
            doc.blocks.len()
        );
        let right = if self.prompt.is_some()
            || !self.notice.is_empty()
            || (searching || self.finder_focused()) && left.width() + info.len() > r.width as usize
        {
            0
        } else {
            (Line::from(info.as_str()).width() as u16).min(r.width / 3)
        };
        f.render_widget(
            left,
            Rect {
                width: r.width - right,
                ..r
            },
        );
        if right > 0 {
            f.render_widget(
                clip(info, right, true).fg(SAPPHIRE),
                Rect::new(r.right() - right, r.y, right, 1),
            )
        }
    }
    fn prepare_selection(&mut self) {
        // Coalesce fast selection changes. Never start an editor for a read-only visit.
        self.prepare_at = (!self.editing()
            && !self.page().finding()
            && self.page().reader.cursor().is_some()
            && self.page().reader.origin().is_none()
            && matches!(self.focus, Focus::Page(_)))
        .then(|| Instant::now() + Duration::from_millis(12));
    }

    fn draw_files(&self, f: &mut Frame) {
        self.tree.draw(
            f,
            self.file_area,
            self.focus == Focus::Tree,
            &self.doc().path,
        );
    }
    pub fn paint_tree(&mut self, f: &mut Frame) -> Option<[Rect; 2]> {
        let area = f.area();
        if !std::mem::take(&mut self.paint_files)
            || self.left.is_empty()
            || area.height < 4
            || area.width < 12
        {
            return None;
        }
        let files = self.file_area;
        let footer = Rect::new(0, area.bottom() - 1, area.width, 1);
        f.render_widget(Clear, files);
        f.render_widget(Clear, footer);
        self.draw_files(f);
        self.footer(f, footer);
        for r in [files, footer] {
            self.library.renderer.plugins().apply(f.buffer_mut(), r);
        }
        Some([files, footer])
    }
    pub fn paint_selection(&mut self, f: &mut Frame) -> Option<[Rect; 3]> {
        let previous = self.selection_before.take()?;
        let area = f.area();
        if area.width < 12 || area.height < 4 {
            return None;
        }
        let page = self.pages.get_mut(&self.win).unwrap();
        let changed = page.repaint_selection(f, &self.docs[&page.id], previous)?;
        self.prepare_selection();
        if !self.right.is_empty() {
            f.render_widget(Clear, self.right);
            self.draw_outline(f);
        }
        let footer = Rect::new(0, area.bottom() - 1, area.width, 1);
        f.render_widget(Clear, footer);
        self.footer(f, footer);
        let areas = [changed, self.right, footer];
        for r in areas {
            self.library.renderer.plugins().apply(f.buffer_mut(), r);
        }
        Some(areas)
    }

    pub fn draw(&mut self, f: &mut Frame, images: &mut Vec<Placement>) {
        self.selection_before = None;
        self.paint_files = false;
        self.page_mut().edit_rect = Rect::default();
        let area = f.area();
        if area.width < 12 || area.height < 4 {
            self.dismiss_finder();
            self.page_mut().rect = Rect::default();
            f.render_widget("PTV", area);
            return;
        }
        if let Some(v) = &mut self.preview {
            let tracked = self
                .docs
                .values()
                .filter(|d| d.stamp.is_some())
                .map(|d| d.path.clone())
                .chain(self.pages.values().flat_map(|p| p.assets()))
                .chain(v.assets())
                .collect();
            self.track(tracked, vec![]);
            let v = self.preview.as_mut().unwrap();
            v.draw(f, &mut self.library, images);
            if self
                .hints
                .as_mut()
                .is_some_and(|h| !h.reposition(v.hints()))
            {
                self.hints = None;
            }
            if let Some(hints) = &self.hints {
                hints.draw(f.buffer_mut(), area.right().saturating_sub(2));
                f.render_widget(
                    " LINK  Type hint · Esc cancel".fg(MINT),
                    Rect::new(0, area.bottom() - 1, area.width, 1),
                );
            }
            self.library
                .renderer
                .plugins()
                .apply_cells(&mut f.buffer_mut().content);
            return;
        }
        let h = area.height - 2;
        let tree = if self.tree.visible {
            33.min(area.width / 3)
        } else {
            0
        };
        let outline = if self.outline.visible {
            (area.width / 100 * 18 + area.width % 100 * 18 / 100)
                .max(20)
                .min(area.width / 3)
        } else {
            0
        };
        self.left = Rect::new(0, 1, tree, h);
        self.right = Rect::new(area.width - outline, 1, outline, h);
        let x = if tree > 0 { tree + 1 } else { 0 };
        let w = self.right.x - x - u16::from(outline > 0);
        let mut seps = vec![];
        self.layout
            .arrange(Rect::new(x, 1, w, h), &mut self.pages, &mut seps);
        self.tabs(f, Rect::new(x, 0, w, 1));
        self.file_area = Rect::default();
        if tree > 0 {
            self.file_area = self.draw_hosts(f);
            self.draw_files(f);
            rule(f, Rect::new(tree, 0, 1, h + 1), true)
        }
        if outline > 0 {
            self.draw_outline(f);
            rule(f, Rect::new(self.right.x - 1, 0, 1, h + 1), true)
        }
        let mut assets = vec![];
        let editing = self.editing();
        self.prepare_selection();
        if self.pages.len() > 1 {
            for (&win, p) in &mut self.pages {
                if p.rect.is_empty() {
                    continue;
                }
                p.rect.height -= 1;
                let selected = win == self.win;
                let label = format!(
                    " {} {} ",
                    if selected { "●" } else { "○" },
                    tree::name(&self.docs[&p.id].path)
                );
                f.render_widget(
                    Line::from(label)
                        .right_aligned()
                        .fg(if selected { MINT } else { OVERLAY1 })
                        .bg(SELECT_BG),
                    Rect::new(p.rect.x, p.rect.bottom(), p.rect.width, 1),
                );
            }
        }
        self.layout_finder();
        for (&win, p) in &mut self.pages {
            if p.rect.is_empty() {
                continue;
            }
            if p.id == 0 {
                let mut a = p.rect;
                a.y += a.height / 2;
                a.height = 1;
                f.render_widget(
                    Line::from("󰈙  PTV   ·   Open a file   Space ff")
                        .centered()
                        .fg(SAPPHIRE),
                    a,
                );
            } else {
                p.draw(
                    f,
                    &self.docs[&p.id],
                    &mut self.library,
                    images,
                    &mut assets,
                    if editing && win == self.win {
                        self.edit_span.as_mut()
                    } else {
                        None
                    },
                )
            }
        }
        assets.extend(
            self.docs
                .iter()
                .filter(|(id, _)| **id != 0)
                .map(|(_, d)| d.path.clone()),
        );
        self.track(
            assets,
            if tree > 0 {
                self.tree.dirs().cloned().collect()
            } else {
                vec![]
            },
        );
        for (r, v) in seps {
            rule(f, r, v)
        }
        if self
            .hints
            .as_mut()
            .is_some_and(|h| !h.reposition(self.pages[&self.win].hints()))
        {
            self.hints = None;
        }
        self.footer(f, Rect::new(0, area.height - 1, area.width, 1));
        if self.finder.is_some() {
            self.paint_finder(f);
        }
        if self.picker.is_some() {
            images.clear();
            for (p, letter) in self.pages.values().zip(Self::windows()) {
                let r = p.rect;
                if r.is_empty() {
                    continue;
                }
                let w = r.width.min(9);
                let h = r.height.min(3);
                let a = Rect::new(r.x + (r.width - w) / 2, r.y + (r.height - h) / 2, w, h);
                f.buffer_mut().set_style(a, Style::default().bg(SELECT_BG));
                for y in a.y..a.bottom() {
                    f.render_widget(
                        " ".repeat(w as usize).bg(SELECT_BG),
                        Rect::new(a.x, y, w, 1),
                    )
                }
                f.render_widget(
                    Line::from(format!("[ {} ]", letter.to_ascii_uppercase()))
                        .centered()
                        .bold()
                        .fg(MINT),
                    Rect::new(a.x, a.y + h / 2, w, 1),
                )
            }
        }
        if !editing {
            for page in self.pages.values().filter(|p| !p.rect.is_empty()) {
                page.draw_jump(f.buffer_mut());
            }
        }
        if let Some(hints) = &self.hints {
            hints.draw(f.buffer_mut(), self.page().rect.right());
        }
        if self.remote.as_ref().is_some_and(|r| r.panel) {
            images.clear();
            self.draw_conflict(f);
        } else if self.draw_hive(f) || self.draw_manager(f) {
            images.clear()
        }
        if let Some(help) = &mut self.help {
            images.clear();
            help.draw(f)
        }
        self.library
            .renderer
            .plugins()
            .apply_cells(&mut f.buffer_mut().content);
        if editing && let Some(area) = self.editor_area() {
            let e = self.editor.as_mut().unwrap();
            if let Err(err) = e.resize(area.width, area.height) {
                self.notice = err.to_string()
            }
            images.retain(|p| !p.area.intersects(area));
            e.draw(f, area, true);
        }
    }
}
