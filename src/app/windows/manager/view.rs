use super::*;
use crate::{clip, palette::*};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear},
};

impl Entry<'_> {
    fn badge(&self) -> (&'static str, &'static str, Color) {
        match self.node {
            None => ("", "SSH", SUBTEXT0),
            Some(_) if self.local() => ("󰍹", "✓ This computer", MINT),
            Some(n) if n.direct.as_deref() == Some(self.alias) => ("󰒋", "● Online", MINT),
            Some(n) if n.online => ("󰒋", "Saved · SSH", SAPPHIRE),
            Some(_) => ("󰒋", " Offline", OVERLAY1),
        }
    }
}

impl App {
    pub(in crate::app) fn draw_manager(&self, f: &mut Frame) -> bool {
        let Some(side) = &self.sidebar else {
            return false;
        };
        let Some(m) = &side.manager else { return false };
        let (rows, i) = m.entries(&side.catalog);
        let (detail, keys) = m.footer(rows.get(i), &side.catalog, self);
        let mut lines = Vec::new();
        let mut selected = 0;
        for (j, e) in rows.iter().enumerate() {
            if j > 0 && (rows[j - 1].local() || rows[j - 1].node.is_some() != e.node.is_some()) {
                lines.push(None);
            }
            if j == i {
                selected = lines.len();
            }
            lines.push(Some(e));
        }
        let a = f.area();
        let w = a.width.saturating_sub(2).min(94);
        let h = (lines.len().max(1) + 6).min(a.height as usize) as u16;
        let area = Rect::new((a.width - w) / 2, (a.height - h) / 2, w, h);
        f.render_widget(Clear, a);
        let mut panel = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(SAPPHIRE)
            .title(" Manage hosts ".fg(AQUA).bold());
        if w >= 32 {
            let count = if rows.len() == 1 {
                "1 entry".into()
            } else {
                format!("{} entries", rows.len())
            };
            panel = panel.title(
                Line::from(vec![format!(" {count} ").fg(SUBTEXT0), "─".fg(SAPPHIRE)])
                    .right_aligned(),
            );
        }
        f.render_widget(panel, area);
        let width = w.saturating_sub(4);
        let line = |y| Rect::new(area.x + 2, area.y + y, width, 1);
        let compact = h < 7;
        let search = if m.filter.is_empty() && !m.typing {
            "Filter by host or SSH alias".fg(OVERLAY1)
        } else {
            clip(m.filter.clone(), width.saturating_sub(4), true).fg(TEXT)
        };
        let mut header = vec!["  ".fg(AQUA), search];
        if m.typing {
            header.push("▏".fg(AQUA));
        }
        if !compact || m.typing {
            f.render_widget(Line::from(header), line(1));
        }
        let top = if compact && !m.typing { 1 } else { 2 };
        let bottom = if compact { h - 1 } else { h - 4 };
        let visible = (bottom - top) as usize;
        let start = selected
            .saturating_sub(visible / 2)
            .min(lines.len().saturating_sub(visible));
        let rule = "─".repeat(width as usize).fg(TABLE_RULE);
        if rows.is_empty() {
            f.render_widget("No matching hosts".fg(SUBTEXT0), line(top));
        }
        for (pos, item) in lines.iter().enumerate().skip(start).take(visible) {
            let r = line(top + (pos - start) as u16);
            let Some(entry) = item else {
                f.render_widget(&rule, r);
                continue;
            };
            let active = pos == selected;
            let (icon, badge, color) = entry.badge();
            let pad = if width >= 34 {
                Line::from(badge).width() as u16 + 1
            } else {
                0
            };
            let name = clip(
                rich::clean(entry.name()),
                width.saturating_sub(6 + pad),
                false,
            );
            let mut label = Line::from(vec![
                if active {
                    "›  ".fg(AQUA)
                } else {
                    "   ".into()
                },
                format!("{icon}  ").fg(if active {
                    AQUA
                } else if entry.node.is_some() {
                    SAPPHIRE
                } else {
                    OVERLAY1
                }),
                name.fg(if active { AQUA } else { TEXT }),
            ]);
            if active {
                f.buffer_mut().set_style(r, Style::new().bg(SELECT_BG));
            }
            if active || entry.local() {
                label = label.bold();
            }
            f.render_widget(label, r);
            if pad > 0 {
                f.render_widget(Line::from(badge.fg(color)).right_aligned(), r);
            }
        }
        if compact && (self.prompt.is_some() || m.connecting.is_some() || !self.notice.is_empty()) {
            f.render_widget(Clear, line(1));
            f.render_widget(detail, line(1));
        } else if !compact {
            f.render_widget(rule, line(h - 4));
            f.render_widget(detail, line(h - 3));
            f.render_widget(Line::from(hint_spans(keys)), line(h - 2));
        }
        true
    }
}

impl Manager {
    fn footer(
        &self,
        entry: Option<&Entry>,
        c: &Catalog,
        app: &App,
    ) -> (Line<'static>, &'static str) {
        if let Some((Prompt::Host(cmd), text)) = &app.prompt {
            return (
                Line::from(format!("{}  {}", cmd.label(), rich::clean(text))).fg(PEACH),
                if matches!(cmd, Command::Disconnect(_)) {
                    "y disconnect   Esc cancel"
                } else {
                    "Enter save   Ctrl+u clear   Esc cancel"
                },
            );
        }
        if let Some((alias, _)) = &self.connecting {
            return (
                Line::from(format!("Connecting to {alias}…")).fg(AQUA),
                "Esc stop waiting",
            );
        }
        let (mut detail, mut keys) = match entry {
            None => (
                Line::from(if self.filter.is_empty() {
                    "No SSH aliases found · check ~/.ssh/config"
                } else {
                    "Try another host name or SSH alias"
                })
                .fg(SUBTEXT0),
                "/ filter   R reload   Esc back",
            ),
            Some(e) => {
                let text = if e.local() { "Local host" } else { e.alias };
                let label = if let Some(n) = e.node {
                    rich::clean(&n.name)
                } else {
                    "from ~/.ssh/config".into()
                };
                let keys = if e.local() {
                    "j/k move   Enter open   r rename   / filter   R reload   Esc back"
                } else if e.ready() {
                    "j/k move   Enter open   r rename   x disconnect   / filter   R reload   Esc back"
                } else if e.node.is_some() {
                    "j/k move   Enter connect   x disconnect   / filter   R reload   Esc back"
                } else {
                    "j/k move   Enter connect   / filter   R reload   Esc back"
                };
                (
                    Line::from(vec![
                        "󰋽  ".fg(SAPPHIRE),
                        text.to_owned().fg(AQUA).bold(),
                        format!("   {label}").fg(SUBTEXT0),
                    ]),
                    keys,
                )
            }
        };
        if let Some(id) = &self.target
            && let Ok(n) = c.node(id)
        {
            detail.push_span(format!("   → {}", rich::clean(&n.name)).fg(PEACH));
        }
        if self.typing {
            keys = "Enter select   ↑↓ move   Ctrl+u clear   Esc clear filter";
        }
        if !app.notice.is_empty() {
            detail = Line::from(rich::clean(&app.notice)).fg(PEACH);
        }
        (detail, keys)
    }
}
