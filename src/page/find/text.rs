use super::*;
use pt_render::Table;
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Text {
    pub index: Index,
    runs: Vec<Run>,
    scratch: String,
    multi_column: std::collections::HashSet<usize>,
}

struct Run {
    start: usize,
    row: usize,
    x: usize,
    column: usize,
    anchor: Option<pt_render::Anchor>,
}

impl Run {
    fn row(&self, view: &View) -> usize {
        self.anchor
            .zip(view.document.as_ref())
            .map_or(self.row, |(a, d)| d.locate(a))
    }
}

fn divider(s: &Span) -> bool {
    s.style.fg == Some(palette::TABLE_RULE) && s.content == " │ "
}

impl Text {
    pub fn offset(&self, origin: &Reader) -> usize {
        let block = origin.current();
        let first = self.index.starts[block];
        if origin.cursor().is_some() || origin.top.row == 0 {
            return first;
        }
        let end = self.index.end(block);
        self.runs[self.runs.partition_point(|r| r.start < first)..]
            .iter()
            .take_while(|r| r.start < end)
            .find(|r| r.row >= origin.top.row)
            .map_or(end, |r| r.start)
    }

    pub fn target(&self, at: usize, view: &View) -> (usize, usize) {
        let run = &self.runs[self.runs.partition_point(|r| r.start <= at) - 1];
        (run.row(view), run.column)
    }

    fn run(&mut self, row: usize, x: usize, column: usize, join: bool) {
        if !join && !self.scratch.is_empty() {
            self.scratch.push('\0');
        }
        self.runs.push(Run {
            start: self.scratch.len(),
            row,
            x,
            column,
            anchor: None,
        });
    }

    // Cell wraps continue down a column. Joining whole screen rows would match
    // unrelated cells, and count columns repeated by horizontal scrolling.
    fn table(&mut self, lines: &[Line], row: usize, gutter: bool, scroll: Option<(usize, usize)>) {
        let mut cells: Vec<Vec<_>> = vec![];
        for (y, line) in lines.iter().enumerate() {
            let mut x = 0;
            for (i, spans) in line.spans.split(divider).enumerate() {
                let width = spans.iter().map(Span::width).sum::<usize>();
                if let Some(col) = i.checked_sub(usize::from(gutter)) {
                    if col >= cells.len() {
                        cells.resize_with(col + 1, Vec::new);
                    }
                    let value: String = spans.iter().map(|s| s.content.as_ref()).collect();
                    let left = value.len() - value.trim_start_matches(' ').len();
                    if left < value.len() {
                        let offset = if scroll.is_some() { left } else { x + left };
                        cells[col].push((row + y, offset, value, left));
                    }
                }
                x += width + 3;
            }
        }
        let (first, skip) = scroll.unwrap_or_default();
        for (col, parts) in cells.into_iter().enumerate().skip(skip) {
            for (i, (y, x, s, left)) in parts.into_iter().enumerate() {
                self.run(y, x, first + col, i != 0);
                self.scratch.push_str(s[left..].trim_end_matches(' '));
            }
        }
    }

    fn sheet(&mut self, doc: &Doc, i: usize, plan: &Table) {
        let file = doc.reading.as_ref().unwrap();
        let mut done = 0;
        while done < plan.columns().len() {
            let start = done.min(plan.last_start());
            let shown = plan.visible_columns(start);
            let mut lines = file.record(plan, i, start);
            if i < plan.rows() {
                lines.pop();
            }
            let gutter = plan.gutter() != 0;
            if plan.bands() > 1 {
                // A folded record can reuse the same x for unrelated columns.
                for (row, line) in lines.iter().enumerate() {
                    self.table(std::slice::from_ref(line), row, gutter, None);
                }
                break;
            }
            let scroll = plan
                .scrollable()
                .then_some((shown.start, done - shown.start));
            self.table(&lines, 0, gutter, scroll);
            done = shown.end;
        }
    }

    fn lines(&mut self, lines: &[Line], width: usize) {
        let mut y = 0;
        let mut room = usize::MAX;
        while y < lines.len() {
            let line = &lines[y];
            let row = y;
            y += 1;
            if line.spans.iter().any(divider) {
                while y < lines.len() && lines[y].spans.iter().any(divider) {
                    y += 1;
                }
                self.table(&lines[row..y], row, false, None);
                room = usize::MAX;
                continue;
            }
            let mut spans = &line.spans[..];
            let mut x = 0;
            while let Some((head, rest)) = spans.split_first()
                && head.content == "▋ "
            {
                x += 2;
                spans = rest;
            }
            let frame = matches!(spans, [a,..,b] if a.content=="│ " && b.content.ends_with(" │"));
            if frame {
                spans = &spans[1..spans.len() - 1];
                x += 2;
            } else if line.style.fg == Some(palette::TABLE_RULE)
                || line.style.fg.is_some()
                    && spans
                        .first()
                        .is_some_and(|s| s.content.starts_with("╭─") || s.content.starts_with("╰─"))
            {
                room = usize::MAX;
                continue;
            }
            let mut join = room == 0;
            if room <= 1
                && !frame
                && let Some((indent, rest)) = spans.split_first()
                && !rest.is_empty()
                && indent.content.trim().is_empty()
            {
                x += indent.width();
                spans = rest;
            }
            if room == 1 {
                join = spans
                    .iter()
                    .find_map(|s| s.content.chars().next())
                    .is_some_and(|c| unicode_width::UnicodeWidthChar::width(c) == Some(2));
            }
            let w = spans.iter().map(Span::width).sum::<usize>();
            room = if frame && line.width() != width {
                usize::MAX
            } else {
                width.saturating_sub(w + x + if frame { 2 } else { 0 })
            };
            if w == 0 {
                room = usize::MAX;
                continue;
            }
            self.run(row, x, 0, join);
            for s in spans {
                self.scratch.push_str(&s.content);
            }
        }
    }

    pub fn append(
        &mut self,
        doc: &Doc,
        i: usize,
        width: usize,
        file: &mut file::FileView,
        renderer: &Renderer,
        cached: Option<&Block>,
    ) {
        self.scratch.clear();
        let first = self.runs.len();
        let raw = doc.raw(i);
        if let Some(plan) = file.table.as_ref() {
            self.sheet(doc, i, plan);
        } else if let Some(view) = cached.map(|b| b.borrow())
            && view
                .document
                .as_ref()
                .is_none_or(|d| d.width() as usize == width && d.media().is_empty())
        {
            self.lines(view.lines(), width);
        } else if let Some(lines) = file.rows(doc, i, width) {
            self.lines(&lines, width);
        } else if doc.flow() || doc.format().is_some() {
            let dir = doc.dir().to_string_lossy();
            let layout = if let Some(format) = doc.format() {
                renderer.render_as(format, raw, width as u16, dir)
            } else {
                renderer.render(
                    source(doc, raw, doc.blocks[i].bytes.start),
                    width as u16,
                    dir,
                )
            };
            self.lines(layout.lines(), width);
            if !layout.media().is_empty() {
                for run in &mut self.runs[first..] {
                    run.anchor = Some(layout.anchor(run.row));
                }
            }
        } else if raw.len() <= width && raw.bytes().all(|b| matches!(b, 32..=126)) {
            self.run(0, 0, 0, false);
            self.scratch.push_str(raw);
        } else {
            let raw = rich::clean(raw.trim_start_matches('\u{feff}'));
            self.lines(&rich::wrap(Line::from(raw), width), width);
        }
        if self.runs[first..]
            .windows(2)
            .any(|pair| pair[0].row > pair[1].row)
        {
            self.multi_column.insert(i);
        }
        self.index.push(&self.scratch);
        for run in &mut self.runs[first..] {
            run.start += self.index.starts[i];
        }
    }

    // A long code block may contain thousands of hits. Only visit the runs
    // that intersect this frame, unless cells wrap in different columns.
    pub fn visible(&self, i: usize, view: &View, y: isize, height: u16) -> Range<usize> {
        let range = self.index.starts[i]..self.index.end(i);
        if (y >= 0 && y + view.height() as isize <= height as isize)
            || self.multi_column.contains(&i)
        {
            return range;
        }
        let start = self.runs.partition_point(|r| r.start < range.start);
        let end = self.runs.partition_point(|r| r.start < range.end);
        let runs = &self.runs[start..end];
        let offset = |line: isize| {
            runs.get(runs.partition_point(|r| y + (r.row(view) as isize) < line))
                .map_or(range.end, |r| r.start)
        };
        offset(0)..offset(height as isize)
    }

    pub fn paint(
        &self,
        hit: Range<usize>,
        view: &View,
        file: &file::FileView,
        mut style: impl FnMut(usize, usize, usize),
    ) {
        let first = self.runs.partition_point(|r| r.start <= hit.start) - 1;
        for i in first..self.runs.len() {
            let r = &self.runs[i];
            if r.start >= hit.end {
                break;
            }
            let mut x = r.x;
            if let Some(plan) = &file.table
                && plan.scrollable()
            {
                let shown = plan.visible_columns(file.column);
                if !shown.contains(&r.column) {
                    continue;
                }
                x += plan.gutter()
                    + (shown.start..r.column)
                        .map(|c| plan.width(c) + 3)
                        .sum::<usize>();
            }
            let a = hit.start.max(r.start);
            let b = self
                .runs
                .get(i + 1)
                .map_or(hit.end, |next| hit.end.min(next.start));
            x += self.index.slice(r.start..a).width();
            style(r.row(view), x, self.index.slice(a..b).width());
        }
    }
}
