use super::*;
use crate::palette::*;
use unicode_width::UnicodeWidthStr;

const ACTIVE: Color = Color::from_u32(0xe99b68);
const ON_ACTIVE: Color = Color::from_u32(0x171b20);
const MATCH: Color = Color::from_u32(0x80dfcf);
const MATCH_BG: Color = Color::from_u32(0x153d40);

impl Find {
    pub(in crate::tree) fn label<'a>(
        &self,
        line: &mut Line<'a>,
        text: &'a str,
        color: Color,
        row: usize,
        width: u16,
    ) {
        if self.hits.is_empty() {
            line.push_span(text.fg(color));
            return;
        }
        let matches = self.row(row);
        if matches.is_empty() {
            line.push_span(text.fg(color));
            return;
        }
        let start = self.names.starts[row];
        let target = self
            .current
            .filter(|i| matches.contains(i))
            .unwrap_or(matches.start);
        let hit = &self.hits[target];
        let mut space = usize::from(width).saturating_sub(line.width());
        if space < self.query.width().min(width as usize) {
            line.spans.clear();
            space = width as usize;
        }
        let mut at = 0;
        if text[..hit.end - start].width() > space {
            let before = &text[..hit.start - start];
            let remaining =
                space.saturating_sub(1 + text[hit.start - start..hit.end - start].width());
            at = before.len();
            let mut used = 0;
            for (pos, g) in before.grapheme_indices(true).rev() {
                used += g.width();
                if used > remaining / 2 {
                    break;
                }
                at = pos;
            }
            if space > self.query.width() {
                line.push_span("…".fg(OVERLAY1));
            }
        }
        for i in matches {
            let m = &self.hits[i];
            if m.end <= start + at {
                continue;
            }
            let left = (m.start - start).max(at);
            if left > at {
                line.push_span(text[at..left].fg(color));
            }
            at = m.end - start;
            let span = text[left..at].bold();
            line.push_span(if self.current == Some(i) {
                span.fg(ON_ACTIVE).bg(ACTIVE)
            } else {
                span.fg(MATCH).bg(MATCH_BG)
            });
        }
        if at < text.len() {
            line.push_span(text[at..].fg(color));
        }
    }
}

impl Tree {
    pub fn find_bar(&self, width: u16) -> Line<'static> {
        let f = &self.find;
        let mut line = Line::default();
        if width >= 22 {
            line.push_span(" FILES ".bg(SELECT_BG).fg(MINT).bold());
            line.push_span("  ");
        }
        let current = f.current.map_or(0, |i| i + 1).to_string();
        let total = f.hits.len().to_string();
        let sep = if width >= 22 { " / " } else { "/" };
        let counter = (current.len() + total.len() + sep.len()) as u16;
        let space =
            width.saturating_sub(line.width() as u16 + counter + 3 + u16::from(self.finding()));
        line.push_span("/".fg(AQUA).bold());
        line.push_span(clip(f.query.clone(), space.max(1), true).fg(TEXT).bold());
        if self.finding() {
            line.push_span("▏".fg(MINT));
        }
        let gap = width.saturating_sub(line.width() as u16 + counter + 1);
        line.push_span(" ".repeat(gap as usize));
        line.push_span(
            current
                .fg(if f.hits.is_empty() { CORAL } else { ACTIVE })
                .bold(),
        );
        line.push_span(sep.fg(OVERLAY1));
        line.push_span(total.fg(SUBTEXT0).bold());
        line.push_span(" ");
        line.push_span("│".fg(TABLE_RULE));
        let keys = if self.finding() {
            "  Enter accept   ↑/↓ history   Esc cancel"
        } else {
            "  n next   N prev   Enter open   Esc clear"
        };
        line.spans.extend(hint_spans(keys));
        line
    }
}
