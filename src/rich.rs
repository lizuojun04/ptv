use crate::palette;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::{prelude::*, style::Stylize};

mod emphasis;
mod fences;
use fences::Fence;
pub(crate) use fences::{configure_plugins, may_have_visual};
mod lists;
mod markup;
mod math;
use crate::visual::{Kind, Layout as VisualLayout, placeholder};
mod reference;
pub use reference::picture;
mod snippets;
pub(crate) use snippets::{Snippet, code_block};
mod table;
pub(crate) use table::{table_rules, tsv};
mod template;

use std::sync::LazyLock;
use syntect::{
    easy::HighlightLines,
    highlighting::{StyleModifier, Theme, ThemeItem},
    parsing::SyntaxSet,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub type Lines = Vec<Line<'static>>;

pub fn clean(s: &str) -> String {
    clean_markdown(s).replace('\t', "    ")
}

pub(crate) fn clean_markdown(s: &str) -> String {
    s.chars()
        .filter(|c| matches!(c, '\t' | '\n') || !c.is_control())
        .collect()
}

pub fn wrap(line: Line<'static>, width: usize) -> Lines {
    wrap_indented(line, width, 0)
}

pub(crate) fn wrap_indented(line: Line<'static>, width: usize, indent: usize) -> Lines {
    if line.width() <= width {
        return vec![line];
    }
    let mut lines = vec![];
    let mut current = Line::default().style(line.style);
    let mut x = 0;
    for span in line.spans {
        if placeholder(&span) {
            if x + span.width() > width && x > indent {
                lines.push(current);
                current = Line::default().style(line.style);
                x = indent;
                if indent > 0 {
                    current.push_span(" ".repeat(indent));
                }
            }
            let mut mark = span;
            let n = mark.width().min(width.saturating_sub(x));
            if n < mark.width() {
                let len = n.max(mark.content.trim_end().len());
                mark.content.to_mut().truncate(len);
            }
            x += mark.width();
            current.push_span(mark);
            continue;
        }
        let mut text = String::new();
        for g in span.content.graphemes(true) {
            let size = g.width();
            if x + size > width && x > 0 {
                if !text.is_empty() {
                    current.push_span(Span::styled(std::mem::take(&mut text), span.style));
                }
                lines.push(current);
                current = Line::default().style(line.style);
                x = indent;
                if indent > 0 {
                    current.push_span(" ".repeat(indent));
                }
            }
            text.push_str(g);
            x += size;
        }
        if !text.is_empty() {
            current.push_span(Span::styled(text, span.style));
        }
    }
    lines.push(current);
    lines
}

static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
static THEME: LazyLock<Theme> = LazyLock::new(|| {
    let mut theme = Theme::default();
    theme.settings.foreground = Some(syntect::highlighting::Color {
        r: 245,
        g: 249,
        b: 252,
        a: 255,
    });
    for (scope, (r, g, b)) in [
        ("source, text", (245, 249, 252)),
        ("comment", (96, 133, 156)),
        ("string", (55, 221, 177)),
        ("keyword, storage", (82, 189, 255)),
        ("constant, variable.parameter", (255, 148, 82)),
        (
            "entity.name.function, support.function, variable.function",
            (0, 229, 255),
        ),
        (
            "entity.name.type, support.class, support.type",
            (36, 220, 212),
        ),
        ("keyword.operator", (0, 229, 255)),
        (
            "variable.other.shell, variable.other.readwrite.shell",
            (36, 220, 212),
        ),
        ("punctuation.definition.string.shell", (55, 221, 177)),
    ] {
        theme.scopes.push(ThemeItem {
            scope: scope.parse().unwrap(),
            style: StyleModifier {
                foreground: Some(syntect::highlighting::Color { r, g, b, a: 255 }),
                ..Default::default()
            },
        });
    }
    theme
});
pub fn code(src: &str, lang: &str) -> Lines {
    let syntax = SYNTAX
        .find_syntax_by_token(lang)
        .or_else(|| SYNTAX.find_syntax_by_extension(lang))
        .unwrap_or_else(|| SYNTAX.find_syntax_plain_text());
    let mut highlighter = HighlightLines::new(syntax, &THEME);
    src.split_inclusive('\n')
        .map(|raw| {
            let s = raw.trim_end_matches('\n');
            if lang == "diff" {
                let color = match s.chars().next() {
                    Some('+') => Color::Green,
                    Some('-') => Color::Red,
                    Some('@') => Color::Cyan,
                    _ => Color::Reset,
                };
                return Line::from(s.to_owned()).fg(color);
            }
            let spans = highlighter
                .highlight_line(raw, &SYNTAX)
                .unwrap_or_default()
                .into_iter()
                .map(|(style, t)| {
                    let c = style.foreground;
                    Span::styled(
                        t.trim_end_matches('\n').to_owned(),
                        Color::Rgb(c.r, c.g, c.b),
                    )
                })
                .collect::<Vec<_>>();
            if spans.is_empty() {
                Line::from(s.to_owned())
            } else {
                Line::from(spans)
            }
        })
        .collect()
}
pub(crate) fn framed_block(
    mut body: Lines,
    label: &str,
    hint: &str,
    width: usize,
    border: Color,
    title: Color,
) -> Lines {
    if width < 7 {
        return body;
    }
    let label = crate::clip(
        label.to_owned(),
        width.saturating_sub(6 + hint.width()) as u16,
        false,
    );
    let inner = width - 4;
    let rule = "─".repeat(inner.saturating_sub(label.width() + hint.width() + 1));
    let mut lines = vec![
        Line::from(vec![
            "╭─ ".into(),
            label.fg(title),
            format!("{hint} {rule}╮").into(),
        ])
        .fg(border),
    ];
    if body.is_empty() {
        body.push(Line::default());
    }
    for mut row in body.into_iter().flat_map(|l| wrap(l, inner)) {
        let pad = " ".repeat(inner.saturating_sub(row.width()));
        row.spans.insert(0, "│ ".fg(border));
        row.push_span(format!("{pad} │").fg(border));
        lines.push(row);
    }
    lines.push(Line::from(format!("╰{}╯", "─".repeat(inner + 2))).fg(border));
    lines
}
fn gap(out: &mut Lines) {
    if out.last().is_some_and(|line| line.width() > 0) {
        out.push(Line::default());
    }
}

// Space whole blocks before resolving visual placeholders. Neighbours share
// the same gap, and blocks() removes the final gap at each nesting level.
fn push_block(out: &mut Lines, block: impl IntoIterator<Item = Line<'static>>) {
    gap(out);
    out.extend(block);
    gap(out);
}

#[cfg(test)]
pub fn markdown(s: &str, width: usize, cwd: &str) -> Lines {
    markdown_body(s, width, cwd, None, &mut vec![])
}

pub fn markdown_body(
    s: &str,
    width: usize,
    cwd: &str,
    mut diagrams: Option<&mut Vec<crate::visual::Diagram>>,
    snippets: &mut Vec<Snippet>,
) -> Lines {
    let options = options();
    let prepared = markup::prepare(s, options);
    let s = prepared.as_ref();
    let prose = options - Options::ENABLE_TABLES;
    let protected = math::protect_dollars(s, prose);
    let normalized = math::brackets(&protected, prose);
    let protected = math::protect_pipes(&normalized, options);
    let s = protected.as_ref();
    let source = emphasis::prepare(s, options);
    let registry = fences::registry();
    let mut events = Parser::new_ext(&source, options)
        .into_offset_iter()
        .map(|(event, range)| {
            if let Event::Start(Tag::CodeBlock(block)) = &event {
                let renderer = registry.resolve(block, &source[range]);
                return (event, Some(renderer));
            }
            if matches!(source, std::borrow::Cow::Owned(_))
                && let Event::Text(ref text) = event
                && text.as_ref() == &source[range.clone()]
                && source[range.clone()] != s[range.clone()]
            {
                return (Event::Text(s[range].into()), None);
            }
            (event, None)
        });
    let mut layout = VisualLayout::new(diagrams.as_deref_mut());
    snippets.clear();
    let lines = blocks(&mut events, width, cwd, &mut layout, snippets);
    let mut lines = layout.finish(lines, width);
    if !snippets.is_empty() {
        snippets::locate(&mut lines, snippets);
    }
    if let Some(diagrams) = diagrams {
        let count = snippets.len();
        snippets.extend(diagrams.iter().filter_map(crate::visual::Diagram::snippet));
        if snippets.len() != count {
            snippets.sort_by_key(|s| s.lines.start);
        }
    }
    lines
}

fn blocks<'a>(
    events: &mut impl Iterator<Item = (Event<'a>, Option<Fence>)>,
    width: usize,
    cwd: &str,
    layout: &mut VisualLayout<'_>,
    snippets: &mut Vec<Snippet>,
) -> Lines {
    let mut out = vec![];
    let mut line = Line::default();
    let mut style = Style::default();
    let mut styles = vec![];
    let mut links = Vec::new();
    let mut lists = lists::Lists::default();
    let mut fence = None;
    let mut body = String::new();
    let mut rows: Vec<Lines> = vec![];
    let mut alignment = vec![];
    let mut pictures = vec![];
    while let Some((e, renderer)) = events.next() {
        let e = match e {
            Event::Text(t) if fence.is_none() && t.contains('\t') => {
                Event::Text(t.replace('\t', "    ").into())
            }
            Event::Code(t) if t.contains('\t') => Event::Code(t.replace('\t', "    ").into()),
            other => other,
        };
        if let Some((_, linked)) = pictures.last_mut()
            && matches!(&e, Event::Text(t) | Event::Code(t) if t.contains(char::is_alphanumeric))
        {
            // Prose between an original link and a new image makes them independent.
            *linked = false;
        }
        // Tight list items have no Paragraph event. Finish their text before
        // emitting previews, including punctuation following a picture link.
        if !pictures.is_empty()
            && matches!(
                e,
                Event::End(
                    TagEnd::Paragraph
                        | TagEnd::Item
                        | TagEnd::Heading(_)
                        | TagEnd::BlockQuote(_)
                        | TagEnd::FootnoteDefinition
                ) | Event::Start(
                    Tag::List(_)
                        | Tag::BlockQuote(_)
                        | Tag::CodeBlock(_)
                        | Tag::Heading { .. }
                        | Tag::Table(_)
                ) | Event::DisplayMath(_)
                    | Event::Rule
            )
        {
            lists.flush(&mut out, &mut line, width);
            for picture in layout.pictures(&mut pictures) {
                push_block(&mut out, [picture]);
            }
        }
        match e {
            Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(vec![]),
            Event::Start(Tag::Table(a)) => {
                alignment = a;
                lists.flush(&mut out, &mut line, width)
            }
            Event::End(TagEnd::TableCell) => {
                rows.last_mut().unwrap().push(std::mem::take(&mut line))
            }
            Event::End(TagEnd::Table) => {
                lists.flush(&mut out, &mut line, width);
                let table = table::tables(&[std::mem::take(&mut rows)], width, &alignment, layout);
                push_block(&mut out, table);
            }
            Event::Start(Tag::Heading { level, .. }) => {
                lists.flush(&mut out, &mut line, width);
                line.push_span(format!("{} ", "#".repeat(level as usize)).fg(palette::OVERLAY1));
                style = markup::heading(level);
            }
            Event::End(TagEnd::Heading(_)) => {
                lists.flush(&mut out, &mut line, width);
                gap(&mut out);
                style = Style::default();
            }
            Event::Start(tag @ (Tag::Strong | Tag::Emphasis | Tag::Strikethrough)) => {
                styles.push(style);
                style = match tag {
                    Tag::Emphasis => style.italic(),
                    Tag::Strikethrough => style.crossed_out(),
                    _ => markup::strong(style),
                };
            }
            Event::End(TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough) => {
                style = styles.pop().unwrap_or_default()
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let mut alt = String::new();
                for (e, _) in events.by_ref() {
                    match e {
                        Event::End(TagEnd::Image) => break,
                        Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                        _ => {}
                    }
                }
                if !rows.is_empty() && layout.interactive() {
                    let image = layout.add_cell(dest_url.to_string(), Kind::Picture);
                    table::block(&mut line, image);
                    continue;
                }
                if !alt.is_empty() || !layout.interactive() || !links.is_empty() {
                    if alt.is_empty() {
                        alt = "Image".into()
                    }
                    line.push_span(Span::styled(alt, style.fg(palette::PICTURE)));
                }
                if layout.interactive() {
                    pictures.push((dest_url.to_string(), false));
                    if pictures.len() == 1 && links.is_empty() {
                        // An explicit image without a preceding file link is a block in its own right.
                        lists.flush(&mut out, &mut line, width);
                        for picture in layout.pictures(&mut pictures) {
                            push_block(&mut out, [picture]);
                        }
                    }
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                styles.push(style);
                let picture = reference::picture(&dest_url);
                let color = if picture {
                    palette::PICTURE
                } else {
                    palette::WEB_LINK
                };
                style = style.fg(color).underlined();
                links.push((line.spans.len(), dest_url, picture, pictures.len()));
            }
            Event::End(TagEnd::Link) => {
                let (start, dest, picture, before) = links.pop().unwrap();
                if line.spans[start.min(line.spans.len())..]
                    .iter()
                    .any(placeholder)
                {
                    line.push_span(Span::styled(dest.to_string(), style));
                } else {
                    reference::finish(&mut line, start, &dest, cwd, picture);
                    if layout.interactive() && pictures.len() == before && picture {
                        if rows.is_empty() {
                            pictures.push((dest.to_string(), true));
                        } else {
                            table::block(
                                &mut line,
                                layout.add_cell(dest.to_string(), Kind::Picture),
                            );
                        }
                    }
                }
                style = styles.pop().unwrap_or_default();
            }
            Event::Start(Tag::List(n)) => {
                lists.flush(&mut out, &mut line, width);
                lists.start(n);
            }
            Event::End(TagEnd::List(_)) => {
                lists.end(&mut out);
                if lists.empty() {
                    gap(&mut out);
                }
            }
            Event::Start(Tag::Item) => {
                lists.flush(&mut out, &mut line, width);
                lists.item(&mut out, &mut line, width);
            }
            Event::Start(Tag::FootnoteDefinition(name)) => {
                lists.flush(&mut out, &mut line, width);
                gap(&mut out);
                line.push_span(format!("[{name}] ").fg(palette::SKY).bold());
            }
            Event::End(TagEnd::FootnoteDefinition) => lists.flush(&mut out, &mut line, width),
            Event::FootnoteReference(name) => line.push_span(format!("[{name}]").fg(palette::SKY)),
            Event::Start(Tag::BlockQuote(alert)) => {
                lists.flush(&mut out, &mut line, width);
                let inner = width.saturating_sub(2).max(1);
                let mut quote = vec![];
                let rail = if let Some(kind) = alert {
                    let (name, color) = markup::alert(kind);
                    quote.extend(wrap(Line::from(name).fg(color).bold(), inner));
                    color
                } else {
                    palette::TEAL
                };
                quote.extend(blocks(events, inner, cwd, layout, snippets));
                if width > 2 {
                    for row in &mut quote {
                        row.spans.insert(0, "▋ ".fg(rail));
                    }
                }
                push_block(&mut out, quote);
            }
            Event::End(TagEnd::BlockQuote(_)) => break,
            Event::Start(Tag::CodeBlock(_)) => {
                lists.flush(&mut out, &mut line, width);
                fence = renderer;
            }
            Event::End(TagEnd::CodeBlock) => {
                let source = std::mem::take(&mut body);
                let block = fence
                    .take()
                    .unwrap()
                    .render(source, width, layout, snippets);
                push_block(&mut out, block);
            }
            Event::DisplayMath(t) if rows.is_empty() => {
                lists.flush(&mut out, &mut line, width);
                let formula = layout.add(math::cell_source(&t), Kind::Display);
                push_block(&mut out, [Line::from(formula)]);
            }
            Event::DisplayMath(t) => {
                table::block(
                    &mut line,
                    layout.add_cell(math::cell_source(&t), Kind::Display),
                );
            }
            Event::InlineMath(t) if !rows.is_empty() => {
                line.push_span(layout.add_cell(math::cell_source(&t), Kind::Inline));
            }
            Event::InlineMath(t) => {
                if links.is_empty() {
                    line.push_span(layout.add(math::cell_source(&t), Kind::Inline));
                } else {
                    line.push_span(Span::styled(math::cell_source(&t), style));
                }
            }
            Event::Text(t) if fence.is_some() => body.push_str(&t),
            Event::InlineHtml(t)
                if ["<br>", "<br/>", "<br />"]
                    .iter()
                    .any(|br| t.eq_ignore_ascii_case(br)) =>
            {
                if rows.is_empty() {
                    lists.flush(&mut out, &mut line, width);
                } else {
                    line.push_span("\n");
                }
            }
            Event::InlineHtml(t) => markup::inline(&t, &mut style, &mut styles, &mut line),
            Event::Text(t)
                if line.spans.last().is_some_and(|s| s.content == "\n")
                    || (line.spans.is_empty()
                        && out.last().is_some_and(|l| l.spans.is_empty())) =>
            {
                let value = t.trim_start();
                if !value.is_empty() {
                    line.push_span(Span::styled(value.to_owned(), style));
                }
            }
            Event::Text(t) | Event::Html(t) => line.push_span(Span::styled(t.into_string(), style)),
            Event::Code(t) => line.push_span(Span::styled(
                t.into_string(),
                if links.is_empty() {
                    style.fg(palette::INLINE_CODE)
                } else {
                    style
                },
            )),
            Event::TaskListMarker(checked) => line.push_span(if checked {
                "[x] ".fg(palette::TASK_DONE)
            } else {
                "[ ] ".dark_gray()
            }),
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Item) => {
                lists.flush(&mut out, &mut line, width)
            }
            Event::End(TagEnd::Paragraph) => {
                lists.flush(&mut out, &mut line, width);
                if lists.empty() {
                    gap(&mut out);
                }
            }
            Event::Rule => {
                lists.flush(&mut out, &mut line, width);
                push_block(&mut out, [Line::from("─".repeat(width)).dark_gray()]);
            }
            _ => {}
        }
    }
    lists.flush(&mut out, &mut line, width);
    while out.last().is_some_and(|r| r.spans.is_empty()) {
        out.pop();
    }
    out.into_iter().flat_map(|line| wrap(line, width)).collect()
}
pub fn half_blocks(thumb: &image::RgbImage) -> Lines {
    (0..thumb.height())
        .step_by(2)
        .map(|y| {
            let spans = (0..thumb.width())
                .map(|x| {
                    let color = |y| {
                        let [r, g, b] = thumb.get_pixel(x, y).0;
                        Color::Rgb(r, g, b)
                    };
                    Span::styled(
                        "▀",
                        Style::new()
                            .fg(color(y))
                            .bg(color((y + 1).min(thumb.height() - 1))),
                    )
                })
                .collect::<Vec<_>>();
            Line::from(spans)
        })
        .collect()
}
pub fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
}

#[cfg(test)]
mod flow_tests {
    use super::markdown;

    #[test]
    fn quotes_align_every_wrapped_line_paragraph_and_nested_quote() {
        let lines = markdown(
            "> 第一段很长需要换行\n>\n> > nested quote\n>\n> tail\n\n正文",
            14,
            "",
        );
        let rows: Vec<_> = lines.iter().map(ToString::to_string).collect();
        assert!(lines.iter().all(|l| l.width() <= 14));
        assert!(
            rows[..rows.len() - 2].iter().all(|s| s.starts_with("▋ ")),
            "{rows:?}"
        );
        assert!(rows.iter().any(|s| s.starts_with("▋ ▋ ")));
        assert_eq!(rows[rows.len() - 2..], ["", "正文"]);
    }

    #[test]
    fn explicit_cell_breaks_count_toward_row_height_but_inline_code_stays_literal() {
        let lines = markdown(
            "|a|b|\n|---|---|\n|x|one<br>two<br />three|\n|y|`<br>`|",
            64,
            "",
        );
        let rows: Vec<_> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(rows.len(), 7, "{rows:?}");
        assert!(rows[4].ends_with("three"));
        assert_eq!(rows[5], rows[1]);
        assert!(rows[6].contains("<br>"));
        assert!(lines.iter().all(|l| l.width() == lines[0].width()));
    }

    #[test]
    fn rules_precede_each_row_even_when_only_the_last_wraps() {
        let lines = markdown("|a|b|\n|---|---|\n|x|1|\n|y|2|\n|z|3<br>4|", 40, "");
        let rows: Vec<_> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[3], rows[1]);
        assert_eq!(rows[5], rows[1]);
        assert!(rows[7].trim_end().ends_with('4'));
    }

    #[test]
    fn rules_separate_logical_rows_at_every_width_without_a_bottom_rule() {
        let text =
            "|A|B|C|\n|---|---|---|\n|x|abcdefghij|123456789012|\n|y|b|c|\n|z|long entry|end|";
        for width in [80, 20, 80] {
            let lines = markdown(text, width, "");
            let rows: Vec<_> = lines.iter().map(ToString::to_string).collect();
            assert_eq!(rows[1].matches('┼').count(), 2);
            assert_eq!(rows.iter().filter(|s| s.contains('┼')).count(), 3);
            for label in ['x', 'y', 'z'] {
                let start = rows.iter().position(|s| s.starts_with(label)).unwrap();
                assert_eq!(lines[start - 1], lines[1]);
            }
            assert!(rows.last().unwrap().contains('│'));
            assert!(rows.iter().all(|s| !s.trim_matches([' ', '│']).is_empty()));
            assert!(lines.iter().all(|l| l.width() == lines[0].width()));
        }
    }
}
