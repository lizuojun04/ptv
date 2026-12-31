use similar::TextDiff;
use std::ops::Range;
#[derive(PartialEq)]
struct Change<'a> {
    lines: Range<usize>,
    replacement: &'a str,
}
fn changes<'a>(base: &'a str, new: &'a str) -> Vec<Change<'a>> {
    let offsets = offsets(new);
    TextDiff::from_lines(base, new)
        .ops()
        .iter()
        .filter(|op| op.tag() != similar::DiffTag::Equal)
        .map(|op| {
            let r = op.new_range();
            Change {
                lines: op.old_range(),
                replacement: &new[offsets[r.start]..offsets[r.end]],
            }
        })
        .collect()
}
fn offsets(text: &str) -> Vec<usize> {
    let mut result = vec![0];
    for line in text.split_inclusive('\n') {
        result.push(result.last().unwrap() + line.len());
    }
    result
}
pub fn combine(path: &std::path::Path, base: &str, mine: &str, theirs: &str) -> Option<String> {
    if mine == base || mine == theirs {
        return Some(theirs.into());
    }
    if theirs == base {
        return Some(mine.into());
    }
    let mut edits = changes(base, mine);
    let other = changes(base, theirs);
    let doc = crate::doc::Doc::parse(path.into(), base.into(), None);
    if doc.selectable() {
        let blocks = |c: &Change| {
            doc.blocks.at_line(c.lines.start + 1)
                ..=doc.blocks.at_line(c.lines.end.max(c.lines.start + 1))
        };
        let mut local = edits.iter().peekable();
        for b in &other {
            while let Some(a) = local.peek() {
                if blocks(a).end() < blocks(b).start() {
                    local.next();
                    continue;
                }
                if a != &b && blocks(a).start() <= blocks(b).end() {
                    return None;
                }
                break;
            }
        }
    }
    edits.extend(other);
    edits.sort_by_key(|c| (c.lines.start, c.lines.end));
    edits.dedup();
    for pair in edits.windows(2) {
        let (a, b) = (&pair[0].lines, &pair[1].lines);
        if a.end > b.start || a.start == b.start || (a.end == b.start && b.is_empty()) {
            return None;
        }
    }
    let offsets = offsets(base);
    let mut out = String::new();
    let mut at = 0;
    for edit in edits {
        out.push_str(&base[at..offsets[edit.lines.start]]);
        out.push_str(edit.replacement);
        at = offsets[edit.lines.end];
    }
    out.push_str(&base[at..]);
    use pt_render::{Adapter, Format};
    if let Some(fmt @ (Format::Json | Format::Toml | Format::Yaml)) = Format::from_path(path) {
        fmt.parse(out.trim_start_matches('\u{feff}')).ok()?;
    }
    Some(out)
}
pub fn marked(local: &str, remote: &str) -> String {
    format!("<<<<<<< Local draft\n{local}\n=======\n{remote}\n>>>>>>> Remote file\n")
}
#[cfg(test)]
mod tests {

    fn combine(base: &str, mine: &str, theirs: &str) -> Option<String> {
        super::combine(std::path::Path::new("doc.md"), base, mine, theirs)
    }
    #[test]
    fn multiline_blocks_are_a_single_conflict_domain() {
        assert!(combine("one\ntwo", "local\ntwo", "one\nother").is_none());
    }
    #[test]
    fn independent_and_overlapping_edits() {
        let base = "甲\r\n\r\n乙";
        assert_eq!(
            combine(base, "张\r\n\r\n乙", "甲\r\n\r\n李").unwrap(),
            "张\r\n\r\n李"
        );
        assert!(combine(base, "张\r\n\r\n乙", "王\r\n\r\n乙").is_none());
        assert!(combine("", "one", "two").is_none());
        assert_eq!(combine(base, "same", "same").unwrap(), "same");
        assert!(combine("A\nB\n", "A\n", "A\nC\n").is_none());
    }
}
