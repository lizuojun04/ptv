pub use pt_render::theme::*;
use ratatui::prelude::*;

pub const SELECT_BG: Color = Color::from_u32(0x112533);

fn is_key_token(tok: &str, next: Option<&str>) -> bool {
    if tok == "/" {
        return matches!(next, Some("filter" | "search"));
    }
    matches!(
        tok,
        "F2" | "F3"
            | "F1"
            | "Enter"
            | "Esc"
            | "Tab"
            | "Shift+Tab"
            | "PgUp/PgDn"
            | "Space"
            | "Arrows"
            | "↑↓"
            | "←/→"
            | "j/k"
            | "h/l"
            | "hjkl"
            | "n"
            | "N"
            | "↑/↓"
            | "p/n"
            | "a"
            | "r"
            | "R"
            | "t"
            | "q/m"
            | "+/-"
            | "0"
            | "1"
            | "b/f"
            | "u/d"
            | "[/]"
            | "{/}"
            | "x"
            | "y"
            | "g/G"
            | "l"
            | "h"
            | "i"
            | "m"
            | "v"
            | "q"
            | "C"
            | "c"
            | "s"
    ) || tok.starts_with("Ctrl+")
        || tok.starts_with("Shift+")
        || tok.starts_with("Alt+")
}

pub fn hint_spans(tip: &str) -> Vec<Span<'static>> {
    let mut parts = Vec::new();
    let mut chars = tip.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        let ws = ch.is_whitespace();
        let mut end = start + ch.len_utf8();
        chars.next();
        while let Some(&(i, c)) = chars.peek() {
            if c.is_whitespace() != ws {
                break;
            }
            end = i + c.len_utf8();
            chars.next();
        }
        parts.push((ws, &tip[start..end]));
    }
    let mut spans = Vec::with_capacity(parts.len());
    for (idx, &(ws, seg)) in parts.iter().enumerate() {
        if ws {
            spans.push(seg.to_owned().gray());
            continue;
        }
        let next_word = parts[idx + 1..]
            .iter()
            .find_map(|&(w, s)| (!w).then_some(s));
        if is_key_token(seg, next_word) {
            spans.push(seg.to_owned().fg(SKY).bold());
        } else {
            spans.push(seg.to_owned().gray());
        }
    }
    spans
}
