use crate::palette::*;
use crossterm::event::KeyCode::{self, *};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear},
};
use unicode_width::UnicodeWidthStr;

const ROWS: &[(&str, &str, &str)] = &[
    ("Read", "j/k   u/d   b/f", "Line, half page, page"),
    ("Read", "gg / G", "Start / end"),
    ("Read", "F   Space fa", "Follow visible link / find anchor"),
    ("Read", "s / Enter", "File source / fold HTML details"),
    ("Read", "Ctrl+o   Ctrl+i / Tab", "Older / newer jump"),
    (
        "Read",
        "v / y",
        "Select blocks visually / yank visible code",
    ),
    (
        "Find",
        "/   n/N",
        "Find in document or expanded tree / next, previous",
    ),
    ("Find", "Space l", "Clear highlights in the focused pane"),
    (
        "Find",
        "Space ff / fb / fl",
        "Find files / buffers / live grep",
    ),
    ("Panels", "Space h / e / o", "Hosts / files / outline"),
    (
        "Panels",
        "Space j/k   Space w",
        "Next / previous tab / close tab",
    ),
    (
        "Panels",
        "Alt+h/j/k/l",
        "Move between visible panes, including search",
    ),
    (
        "Panels",
        "Ctrl+w v/s   q   o",
        "Split vertically / horizontally, close, keep only",
    ),
    ("Panels", "q / Q", "Close pane / quit reader"),
    ("Hosts", "a", "Manage hosts"),
    (
        "Hosts",
        "Enter   n   r   d",
        "Open, new, rename, remove window",
    ),
    (
        "SSH",
        "Space E / Space c",
        "Remote editor / resolve conflict",
    ),
    (
        "Block",
        "i → j/k → i → i",
        "Select block → move → Normal → insert",
    ),
    (
        "Block",
        "zz",
        "Center the current block or visual selection",
    ),
    ("Block", "o / O", "Insert new block below / above"),
    (
        "Block",
        "v   j/k   Esc",
        "Toggle visual, extend selection, cancel",
    ),
    (
        "Block",
        "d y p   u r",
        "Delete, copy, paste below / undo, redo",
    ),
    (
        "Editor",
        "jk   Esc / q",
        "Leave insert, save and select, return to read",
    ),
    (
        "Editor",
        "v / V / Ctrl+v   y",
        "Visual / line / rectangle, yank",
    ),
    (
        "Editor",
        ":w   :q!",
        "Save / discard changes since last write",
    ),
    ("Editor", "Ctrl+e", "Edit the whole file with $EDITOR"),
    (
        "Preview",
        "m   n/p   s   q/m",
        "Preview, next / previous, source, back",
    ),
    (
        "CSV/TSV",
        "hjkl   w   Enter   y",
        "Move, layout, inspect, copy field",
    ),
    (
        "Media",
        "y / c / Y",
        "File or PNG / path or source / view or frame",
    ),
    (
        "Files",
        "h/l   o   s",
        "Parent / child, open, set folder as root",
    ),
    (
        "Files",
        "a r y x p d",
        "New, rename, copy, cut, paste, delete",
    ),
    ("Files", "Y / X", "Cancel pending copy or cut"),
    ("Files", ". / I", "Toggle dotfiles / Git-ignored entries"),
    (
        "Files",
        "cc cd cf cn cr",
        "Path, directory, filename, stem, relative path",
    ),
    (
        "Outline",
        "h/l   Tab   o/Enter",
        "Fold / expand, preview, jump",
    ),
];

#[derive(Default)]
pub(super) struct Help {
    offset: usize,
    page: usize,
}

impl Help {
    pub fn key(&mut self, k: KeyCode) -> bool {
        let step = self.page.max(1);
        self.offset = match k {
            Char('j') | Down => self.offset.saturating_add(1),
            Char('k') | Up => self.offset.saturating_sub(1),
            Char('f') | PageDown => self.offset.saturating_add(step),
            Char('b') | PageUp => self.offset.saturating_sub(step),
            Char('g') | Home => 0,
            Char('G') | End => usize::MAX,
            _ => return false,
        };
        true
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let w = area.width.min(94);
        let width = usize::from(w.saturating_sub(10)).max(3);
        let cols = [8.min(width / 3), 23.min(width / 2)];
        let widths = [cols[0], cols[1], width - cols[0] - cols[1]];
        let mut lines = Vec::new();
        for &(group, keys, text) in ROWS {
            let parts = [group, keys, text];
            let [a, b, c] = std::array::from_fn(|i| wrap(parts[i], widths[i]));
            for j in 0..a.len().max(b.len()).max(c.len()) {
                lines.push((
                    group,
                    j,
                    [a.get(j), b.get(j), c.get(j)].map(|s| s.copied().unwrap_or("")),
                ));
            }
        }
        let h = area.height.min(lines.len() as u16 + 4);
        let rect = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
        self.page = usize::from(h.saturating_sub(4));
        self.offset = self.offset.min(lines.len().saturating_sub(self.page));
        // A CJK glyph straddling the left border would consume its first cell.
        if rect.x > 0 {
            for y in rect.y..rect.bottom() {
                let prev = &mut f.buffer_mut()[(rect.x - 1, y)];
                if prev.symbol().width() > 1 {
                    prev.reset();
                }
            }
        }
        f.render_widget(Clear, rect);
        let title = if w >= 60 {
            " PTV · Shortcuts    j/k scroll   b/f page   Esc back "
        } else {
            " PTV · Keys "
        };
        let mut frame = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(OVERLAY1)
            .title(title.fg(SAPPHIRE).bold());
        if self.page < lines.len() && w >= 26 {
            frame = frame.title_bottom(
                Line::from(format!(
                    " {}–{} / {} ",
                    self.offset + 1,
                    self.offset + self.page,
                    lines.len()
                ))
                .fg(SUBTEXT0)
                .right_aligned(),
            );
        }
        f.render_widget(frame, rect);
        let x = rect.x + 1;
        let mut row = |i: u16, values: [&str; 3], header: bool| {
            let y = rect.y + 1 + i;
            let mut start = x;
            for (j, s) in values.into_iter().enumerate() {
                let width = widths[j] as u16;
                let style = if header {
                    Style::default().fg(TEXT).bold()
                } else {
                    Style::default().fg([SAPPHIRE, MINT, SUBTEXT1][j])
                };
                f.render_widget(Span::styled(s, style), Rect::new(start + 1, y, width, 1));
                start += width + 2;
                if j < 2 {
                    f.buffer_mut()[(start, y)]
                        .set_symbol("│")
                        .set_fg(TABLE_RULE);
                    start += 1;
                }
            }
        };
        row(0, ["Area", "Keys", "Action"], true);
        let mut previous = "";
        for (i, &(group, j, mut parts)) in
            lines.iter().skip(self.offset).take(self.page).enumerate()
        {
            if group == previous && j == 0 {
                parts[0] = "";
            }
            row(i as u16 + 2, parts, false);
            previous = group;
        }
        let rule = widths.map(|n| "─".repeat(n + 2)).join("┼");
        f.render_widget(
            format!("├{rule}┤").fg(TABLE_RULE),
            Rect::new(rect.x, rect.y + 2, w, 1),
        );
    }
}

fn wrap(mut s: &str, width: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    while s.width() > width {
        let end = s.char_indices().nth(width).unwrap().0;
        let take = s[..end].rfind(' ').filter(|&i| i > 0).unwrap_or(end);
        rows.push(&s[..take]);
        s = s[take..].trim_start();
    }
    rows.push(s);
    rows
}
