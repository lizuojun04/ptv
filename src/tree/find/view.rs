use super::*;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

impl Find {
    pub(in crate::tree) fn label<'a>(
        &self,
        line: &mut Line<'a>,
        text: &'a str,
        color: Color,
        row: usize,
        width: u16,
    ) {
        if self.search.hits.is_empty() {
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
            .search
            .current
            .filter(|i| matches.contains(i))
            .unwrap_or(matches.start);
        let hit = &self.search.hits[target];
        let mut space = usize::from(width).saturating_sub(line.width());
        if space < self.search.query.width().min(width as usize) {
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
            if space > self.search.query.width() {
                line.push_span("…".fg(palette::OVERLAY1));
            }
        }
        for i in matches {
            let m = &self.search.hits[i];
            if m.end <= start + at {
                continue;
            }
            let left = (m.start - start).max(at);
            if left > at {
                line.push_span(text[at..left].fg(color));
            }
            at = m.end - start;
            line.push_span(Span::styled(
                &text[left..at],
                highlight(self.search.current == Some(i)),
            ));
        }
        if at < text.len() {
            line.push_span(text[at..].fg(color));
        }
    }
}
