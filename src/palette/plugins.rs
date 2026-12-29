use super::*;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{LazyLock, RwLock},
};

#[derive(Default, PartialEq)]
pub(super) struct Plugins {
    theme: Option<Theme>,
    code: HashMap<String, (String, Color)>,
}

#[derive(PartialEq)]
pub(super) struct Theme {
    id: String,
    pub base: &'static str,
    foreground: HashMap<Color, Color>,
    border: Option<Color>,
    pub background: Option<Color>,
}

fn rgb(value: &Value) -> Option<Color> {
    let hex = value.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(Color::from_u32)
}

fn glyph(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains(char::is_control))
}

impl Theme {
    fn parse(id: &str, theme: &Value) -> Option<Self> {
        let base = match theme["base"].as_str() {
            Some("terminal") => "terminal",
            Some("night") => "night",
            Some("plain") => "plain",
            _ => "tide",
        };
        let colors = &theme["colors"];
        let mut foreground = HashMap::new();
        let slots: &[(&str, &[Color])] = &[
            ("h1", &[H1]),
            ("h2", &[H2]),
            ("h3", &[H3]),
            ("h4", &[H4]),
            ("h5", &[H5]),
            ("h6", &[H6]),
            ("bold", &[STRONG]),
            ("code", &[INLINE_CODE]),
            ("link", &[WEB_LINK]),
            ("path", &[FILE_LINK]),
            ("image", &[PICTURE, IMAGE_TITLE]),
            ("text", &[TEXT, TIDE_SESSION]),
            ("muted", &[SUBTEXT0, SUBTEXT1, OVERLAY1]),
            (
                "accent",
                &[SKY, NIGHT_ACCENT, SAPPHIRE, AQUA, TEAL, LOADED_SESSION_ICON],
            ),
            ("success", &[MINT, GREEN, TASK_SUCCESS, TASK_DONE]),
            ("error", &[CORAL, TASK_FAILURE]),
            ("border", &[TABLE_RULE]),
        ];
        for &(name, targets) in slots {
            if let Some(color) = rgb(&colors[name]) {
                foreground.extend(targets.iter().map(|&target| (target, color)));
            }
        }
        let background = rgb(&colors["background"]);
        if foreground.is_empty() && background.is_none() {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            base,
            foreground,
            border: rgb(&colors["border"]),
            background,
        })
    }

    pub fn color(&self, fg: Color, symbol: &str) -> Option<Color> {
        // Borders share their default foreground with labels and dimmed text.
        if self.border.is_some()
            && matches!(
                fg,
                Color::DarkGray | OVERLAY1 | SAPPHIRE | SKY | NIGHT_ACCENT
            )
            && symbol.starts_with(|c| ('\u{2500}'..='\u{257f}').contains(&c))
        {
            return self.border;
        }
        self.foreground.get(&terminal(fg)).copied()
    }
}

impl Plugins {
    fn resolve(manifests: &Value, selected: &str) -> Self {
        let mut plugins = Self::default();
        let mut installed: Vec<_> = manifests
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p["id"].as_str()?, p)))
            .collect();
        plugins.theme = installed
            .iter()
            .find(|(id, _)| *id == selected)
            .and_then(|(id, p)| Theme::parse(id, &p["theme"]));
        installed.sort_unstable_by_key(|&(id, _)| (plugins.theme(id).is_some(), id));
        for (_, plugin) in installed {
            let icons = &plugin["icons"];
            for (lang, mark) in icons["code"].as_object().into_iter().flatten() {
                if let (Some(icon), Some(color)) = (glyph(&mark["glyph"]), rgb(&mark["color"])) {
                    plugins.code.insert(
                        lang.to_ascii_lowercase(),
                        (icon.to_owned(), icon_color(color)),
                    );
                }
            }
        }
        plugins
    }

    pub fn theme(&self, id: &str) -> Option<&Theme> {
        self.theme.as_ref().filter(|t| t.id == id)
    }
}

pub(super) static PLUGINS: LazyLock<RwLock<Plugins>> = LazyLock::new(RwLock::default);

pub fn configure_plugins(manifests: &Value, selected: &str) -> bool {
    let next = Plugins::resolve(manifests, selected);
    let mut current = PLUGINS.write().unwrap();
    if *current == next {
        return false;
    }
    *current = next;
    true
}

pub fn code_icon(language: &str) -> Option<(String, Color)> {
    PLUGINS.read().unwrap().code.get(language).cloned()
}
