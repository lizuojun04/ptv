use ratatui::prelude::*;

mod plugins;
pub use plugins::{code_icon, configure_plugins};

// Terminal palette.
pub const NIGHT_ACCENT: Color = Color::Rgb(122, 162, 247);
pub const SAPPHIRE: Color = Color::from_u32(0x52bdff);
pub const SKY: Color = Color::from_u32(0x00e5ff);
pub const IMAGE_TITLE: Color = Color::from_u32(0x00bcd4);
pub const AQUA: Color = Color::from_u32(0x24dcd4);
pub const TEAL: Color = Color::from_u32(0x45e3d8);
pub const MINT: Color = Color::from_u32(0x37ddb1);
pub const GREEN: Color = Color::from_u32(0x1ac79c);

pub const PEACH: Color = Color::from_u32(0xff9452);
pub const CORAL: Color = Color::from_u32(0xff646a);

pub const TEXT: Color = Color::from_u32(0xf5f9fc);
pub const SUBTEXT1: Color = Color::from_u32(0xc4d6e2);
pub const SUBTEXT0: Color = Color::from_u32(0x8ca6b8);
pub const OVERLAY1: Color = Color::from_u32(0x60859c);
pub const TABLE_RULE: Color = Color::from_u32(0x47667b);

// Selection backgrounds cover only the active title row.
pub const SELECT_BG: Color = Color::from_u32(0x112533);

// Only text cells use indexed colors as semantic slots. Kitty anchors
// carry image IDs in the same field and bypass color resolution.
pub const H1: Color = Color::Indexed(0);
pub const H2: Color = Color::Indexed(1);
pub const H3: Color = Color::Indexed(2);
pub const H4: Color = Color::Indexed(3);
pub const H5: Color = Color::Indexed(4);
pub const H6: Color = Color::Indexed(5);
pub const STRONG: Color = Color::Indexed(6);
pub const INLINE_CODE: Color = Color::Indexed(7);
pub const WEB_LINK: Color = Color::Indexed(8);
pub const FILE_LINK: Color = Color::Indexed(9);
pub const PICTURE: Color = Color::Indexed(10);
pub const LIST_MARKER: Color = Color::Indexed(11);
pub const READING_HINT: Color = Color::Indexed(12);
pub const LOW_CONTEXT: Color = Color::Indexed(13);
pub const TASK_SUCCESS: Color = Color::Indexed(14);
pub const TASK_FAILURE: Color = Color::Indexed(15);
pub const TASK_DONE: Color = Color::Indexed(16);

pub const TIDE_SESSION: Color = Color::from_u32(0xe0efff);
pub const LOADED_SESSION_ICON: Color = Color::from_u32(0x14e4ff);

// An explicit icon RGB may coincide with a foreground recolored by the base
// palette or the selected theme. Reserve slots only for those collisions.
const ICON_BASE: u8 = 17;
const ICON_RGB: &[Color] = &[
    TEXT,
    SUBTEXT1,
    SUBTEXT0,
    OVERLAY1,
    TABLE_RULE,
    SAPPHIRE,
    SKY,
    IMAGE_TITLE,
    AQUA,
    TEAL,
    MINT,
    GREEN,
    PEACH,
    CORAL,
    NIGHT_ACCENT,
    TIDE_SESSION,
    LOADED_SESSION_ICON,
];

fn icon_color(color: Color) -> Color {
    match ICON_RGB.iter().position(|&rgb| color == rgb) {
        Some(i) => Color::Indexed(ICON_BASE + i as u8),
        None => color,
    }
}

fn foreground(color: Color, is_tide: bool) -> Color {
    let (base, rgb) = match color {
        H1 => (SKY, 0xc0d9ff),
        H2 => (SKY, 0x95bffa),
        H3 => (SAPPHIRE, 0xe08ba0),
        H4 => (TEAL, 0xa8c8df),
        H5 => (SUBTEXT1, 0x94adca),
        H6 => (SUBTEXT0, 0x8ea7b8),
        STRONG => (Color::Reset, 0x74d6c1),
        INLINE_CODE => (AQUA, 0x22b0bf),
        WEB_LINK => (SAPPHIRE, 0x99c7fc),
        FILE_LINK => (SAPPHIRE, 0x85d6d0),
        PICTURE => (SAPPHIRE, 0xc6b6ef),
        LIST_MARKER => (AQUA, 0x84deaf),
        READING_HINT if !is_tide => return Color::Yellow,
        READING_HINT | LOW_CONTEXT => return PEACH,
        TASK_SUCCESS => return if is_tide { GREEN } else { Color::Green },
        TASK_FAILURE => return if is_tide { CORAL } else { Color::Red },
        TASK_DONE => return MINT,
        _ if is_tide => return tide(terminal(color)),
        _ => return color,
    };
    if is_tide { Color::from_u32(rgb) } else { base }
}

fn terminal(color: Color) -> Color {
    match color {
        Color::Reset => TEXT,
        Color::DarkGray => OVERLAY1,
        Color::Gray => SUBTEXT0,
        Color::Cyan => AQUA,
        Color::LightBlue | Color::Blue => SAPPHIRE,
        Color::LightGreen => MINT,
        Color::Green => GREEN,
        Color::LightYellow | Color::Yellow => PEACH,
        Color::LightRed | Color::Red => CORAL,
        other => other,
    }
}

fn tide(color: Color) -> Color {
    Color::from_u32(match color {
        TEXT => 0xcddae4,
        SUBTEXT1 => 0xb8ccdc,
        SUBTEXT0 => 0x89a1b6,
        OVERLAY1 => 0x607d92,
        TABLE_RULE => 0x415f73,
        SAPPHIRE => 0x83b5eb,
        SKY => 0x66d8ea,
        IMAGE_TITLE => 0xc7b4f5,
        AQUA => 0x7adbc6,
        TEAL => 0x82cfca,
        MINT => 0x84deaf,
        GREEN => 0x72d5ac,
        PEACH => 0xf2bd84,
        CORAL => 0xf08c93,
        _ => return color,
    })
}

pub fn apply_theme(buffer: &mut Buffer, theme: &str) {
    apply_cells(&mut buffer.content, theme)
}

pub fn mute_row(buffer: &mut Buffer, row: Rect) {
    let start = buffer.index_of(row.x, row.y);
    for cell in &mut buffer.content[start..start + row.width as usize] {
        if !matches!(cell.symbol(), " " | "▀" | crate::graphics::ANCHOR) {
            cell.modifier.insert(Modifier::DIM);
        }
    }
}

fn muted(r: u8, g: u8, b: u8, background: Color) -> Color {
    let (br, bg, bb) = match background {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (11, 15, 19),
    };
    let mix = |c: u8, base: u8| ((72 * u16::from(c) + 28 * u16::from(base)) / 100) as u8;
    Color::Rgb(mix(r, br), mix(g, bg), mix(b, bb))
}

pub fn apply_cells(cells: &mut [ratatui::buffer::Cell], theme: &str) {
    let plugins = plugins::PLUGINS.read().unwrap();
    let plugin = plugins.theme(theme);
    let theme = plugin.map_or(theme, |t| t.base);
    let background = plugin.and_then(|t| t.background).unwrap_or(Color::Reset);
    let is_tide = theme == "tide" && plugin.is_none();
    for cell in cells {
        if is_tide && cell.fg == Color::Reset && cell.bg == Color::Reset && cell.symbol() == " " {
            cell.fg = tide(TEXT);
            continue;
        }
        if cell.symbol() == crate::graphics::ANCHOR
            || (cell.bg != Color::Reset && cell.symbol() == "▀")
        {
            continue;
        }
        if cell.bg == Color::Reset || theme == "plain" {
            cell.bg = background;
        }
        cell.fg = if let Color::Indexed(index @ ICON_BASE..) = cell.fg
            && let Some(&color) = ICON_RGB.get(usize::from(index - ICON_BASE))
            && theme != "plain"
        {
            color
        } else if let Some(color) = plugin.and_then(|t| t.color(cell.fg, cell.symbol())) {
            color
        } else {
            let fg = foreground(cell.fg, theme == "tide");
            match theme {
                "tide" => fg,
                "night" => match fg {
                    Color::Reset => Color::Rgb(192, 202, 245),
                    Color::DarkGray => Color::Rgb(113, 124, 160),
                    other => other,
                },
                "plain" => Color::Reset,
                _ => terminal(fg),
            }
        };
        if cell.modifier.contains(Modifier::DIM)
            && let Color::Rgb(r, g, b) = cell.fg
        {
            cell.modifier.remove(Modifier::DIM);
            cell.fg = muted(r, g, b, cell.bg);
        }
    }
}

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
