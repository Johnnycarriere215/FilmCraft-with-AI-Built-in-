//! Follows the desktop's theme. FilmCraft takes its colours from the Omarchy theme in
//! `~/.config/omarchy/current/theme/colors.toml`, the same file the bar and the terminal read, so
//! the whole app changes with the desktop theme. A theme switch shows at the next frame.
//!
//! [`palette`] gives the same theme's colours to the Agent terminal, so its background and ANSI
//! colours match the desktop too.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use craft::theme::ThemeDef;
use egui::Color32;

/// The prefix of the theme id the app shows for a desktop theme; it is not a built-in id, so the
/// app resolves its tokens from the definition. The desktop theme's name follows the prefix, so a
/// switch is another id and the app resolves its colours again instead of keeping the old ones.
const PREFIX: &str = "filmcraft.omarchy";

/// The terminal's colours: the background, text and cursor, and the 16 ANSI colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: Color32,
    pub foreground: Color32,
    pub cursor: Color32,
    pub muted: Color32,
    pub ansi: [Color32; 16],
}

impl Default for Palette {
    fn default() -> Self {
        let hex = |value: u32| Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8);
        Self {
            background: hex(0x1f_1f_28),
            foreground: hex(0xdc_d7_ba),
            cursor: hex(0x7e_9c_d8),
            muted: hex(0x72_71_69),
            ansi: [
                0x16_16_1d, 0xc3_40_43, 0x76_94_6a, 0xc0_a3_6e, 0x7e_9c_d8, 0x95_7f_b8, 0x6a_95_89, 0xc8_c0_93,
                0x72_71_69, 0xe8_24_24, 0x98_bb_6c, 0xe6_c3_84, 0x7f_b4_ca, 0x93_8a_a9, 0x7a_a8_9f, 0xdc_d7_ba,
            ]
            .map(hex),
        }
    }
}

struct Cached {
    at: Option<SystemTime>,
    theme: Option<ThemeDef>,
    palette: Option<Palette>,
}

fn cache() -> &'static Mutex<Cached> {
    static CACHE: OnceLock<Mutex<Cached>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cached { at: None, theme: None, palette: None }))
}

fn colors_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/omarchy/current/theme/colors.toml"))
}

fn modified(path: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The desktop theme, re-read after the file changes.
pub fn theme() -> Option<ThemeDef> {
    let path = colors_path()?;
    let at = modified(&path)?;
    let mut cached = cache().lock().unwrap_or_else(|poison| poison.into_inner());
    if cached.at == Some(at) {
        return cached.theme.clone();
    }
    let text = std::fs::read_to_string(&path).ok();
    cached.theme = text.as_deref().and_then(build);
    cached.at = Some(at);
    cached.theme.clone()
}

/// The desktop theme's terminal colours; the built-in ones when there is no theme file.
pub fn palette() -> Palette {
    let Some(path) = colors_path() else {
        return Palette::default();
    };
    let Some(at) = modified(&path) else {
        return Palette::default();
    };
    let mut cached = cache().lock().unwrap_or_else(|poison| poison.into_inner());
    if cached.at == Some(at)
        && let Some(palette) = cached.palette
    {
        return palette;
    }
    let palette = std::fs::read_to_string(&path).ok().and_then(|text| palette_of(&text)).unwrap_or_default();
    cached.palette = Some(palette);
    palette
}

/// The theme's display name, from the folder the current theme points at.
pub fn name() -> String {
    colors_path()
        .and_then(|path| path.parent()?.parent()?.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "Desktop".to_owned())
}

/// A `#rrggbb` colour of the file, or `fallback`.
fn color(values: &[(String, String)], key: &str, fallback: &str) -> String {
    values.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).filter(|v| v.len() == 7 && v.starts_with('#')).unwrap_or_else(|| fallback.to_owned())
}

/// The `key = "#rrggbb"` pairs of the file.
fn values_of(text: &str) -> Vec<(String, String)> {
    let mut values: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with("mode") {
            continue;
        }
        let Some((key, rest)) = line.split_once('=') else { continue };
        let value = rest.trim().trim_matches('"');
        if value.len() == 7 && value.starts_with('#') {
            values.push((key.trim().to_owned(), value.to_owned()));
        }
    }
    values
}

/// `#rrggbb` as a colour; `None` for another spelling.
fn hex(value: &str) -> Option<Color32> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some(Color32::from_rgb(channel(0)?, channel(2)?, channel(4)?))
}

fn palette_of(text: &str) -> Option<Palette> {
    let values = values_of(text);
    if values.is_empty() {
        return None;
    }
    let get = |key: &str| -> Option<Color32> {
        values.iter().find(|(k, _)| k == key).and_then(|(_, value)| hex(value))
    };
    let background = get("background")?;
    let foreground = get("foreground")?;
    let fallback = Palette::default();
    let pick = |key: &str, default: Color32| get(key).unwrap_or(default);
    Some(Palette {
        background,
        foreground,
        cursor: pick("cursor", pick("accent", foreground)),
        muted: pick("muted", pick("dark_foreground", fallback.muted)),
        ansi: [
            pick("black", pick("darker_background", background)),
            pick("red", fallback.ansi[1]),
            pick("green", fallback.ansi[2]),
            pick("yellow", fallback.ansi[3]),
            pick("blue", fallback.ansi[4]),
            pick("magenta", fallback.ansi[5]),
            pick("cyan", fallback.ansi[6]),
            pick("white", pick("light_foreground", foreground)),
            pick("bright_black", pick("dark_foreground", fallback.ansi[8])),
            pick("bright_red", fallback.ansi[9]),
            pick("bright_green", fallback.ansi[10]),
            pick("bright_yellow", fallback.ansi[11]),
            pick("bright_blue", fallback.ansi[12]),
            pick("bright_magenta", fallback.ansi[13]),
            pick("bright_cyan", fallback.ansi[14]),
            pick("bright_white", foreground),
        ],
    })
}

/// The theme id of the desktop theme `name`: ids hold letters, digits, `-` and `.`.
fn id_for(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    format!("{PREFIX}.{slug}")
}

fn build(text: &str) -> Option<ThemeDef> {
    let values = values_of(text);
    if values.is_empty() {
        return None;
    }
    let background = color(&values, "background", "#1f1f22");
    let darker = color(&values, "darker_background", &background);
    let canvas = color(&values, "dark_background", &background);
    let lighter = color(&values, "lighter_background", &background);
    let foreground = color(&values, "foreground", "#e6e6e6");
    let light = color(&values, "light_foreground", &foreground);
    let muted = color(&values, "muted", &light);
    let selection = color(&values, "selection", &lighter);
    let accent = color(&values, "accent", &foreground);
    let red = color(&values, "red", "#c34043");
    let green = color(&values, "green", "#76946a");
    let yellow = color(&values, "yellow", "#c0a36e");
    let blue = color(&values, "blue", "#7e9cd8");
    let pins = format!(
        r#""accent.border":"{accent}78","accent.soft":"{accent}2e","accent.solid":"{accent}",
"caption.close_hover":"{red}","caption.close_text":"{background}",
"data.scope":"{canvas}",
"line.border":"{lighter}","line.control_edge":"{muted}","line.divider":"{lighter}",
"state.hover":"{lighter}","state.pressed":"{selection}","state.selected":"{{accent.soft}}","state.selected_hover":"{{accent.soft}}",
"surface.background":"{background}","surface.canvas":"{canvas}","surface.panel":"{background}","surface.sunken":"{darker}",
"text.faint":"{muted}","text.muted":"{light}","text.normal":"{foreground}""#
    );
    let name = name();
    let id = id_for(&name);
    let json = format!(
        r#"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{name}","version":1,"variants":"both","contrast_intent":"standard",
"seeds":{{"accent":"{accent}","neutral":"{background}","status":{{"bad":"{red}","good":"{green}","info":"{blue}","warn":"{yellow}"}}}},
"shape":null,"light":{{{pins}}},"dark":{{{pins}}}}}"#
    );
    if let Ok(file) = craft::theme::format::parse(json.as_bytes()) {
        return Some(file.theme);
    }
    // A palette that fails the full check still gives its seeds, which derive the rest.
    let seeds = format!(
        r#"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{name}","version":1,"variants":"both","contrast_intent":"standard",
"seeds":{{"accent":"{accent}","neutral":"{background}","status":{{"bad":"{red}","good":"{green}","info":"{blue}","warn":"{yellow}"}}}},"shape":null}}"#
    );
    craft::theme::format::parse(seeds.as_bytes()).ok().map(|file| file.theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KANAGAWA: &str = r##"mode = "dark"
accent = "#dcd7ba"
muted = "#54546D"
background = "#1f1f28"
darker_background = "#111116"
foreground = "#dcd7ba"
light_foreground = "#c8c093"
red = "#c34043"
green = "#76946a"
yellow = "#c0a36e"
blue = "#7e9cd8"
magenta = "#957fb8"
cyan = "#6a9589"
bright_red = "#e82424"
"##;

    #[test]
    fn the_palette_takes_the_theme_colours() {
        let palette = palette_of(KANAGAWA).expect("a palette");
        assert_eq!(palette.background, Color32::from_rgb(0x1f, 0x1f, 0x28));
        assert_eq!(palette.foreground, Color32::from_rgb(0xdc, 0xd7, 0xba));
        assert_eq!(palette.cursor, Color32::from_rgb(0xdc, 0xd7, 0xba), "no cursor: the accent");
        assert_eq!(palette.ansi[1], Color32::from_rgb(0xc3, 0x40, 0x43));
        assert_eq!(palette.ansi[9], Color32::from_rgb(0xe8, 0x24, 0x24));
        assert_eq!(palette.ansi[5], Color32::from_rgb(0x95, 0x7f, 0xb8));
    }

    #[test]
    fn a_file_without_colours_has_no_palette_and_an_empty_one_has_no_theme() {
        assert!(palette_of("mode = \"dark\"\n").is_none());
        assert!(build("mode = \"dark\"\n").is_none());
    }

    #[test]
    fn a_theme_file_becomes_a_theme() {
        let theme = build(KANAGAWA).expect("a theme");
        assert!(theme.id.as_str().starts_with(PREFIX), "{}", theme.id.as_str());
    }

    #[test]
    fn each_desktop_theme_gets_its_own_id() {
        assert_ne!(id_for("kanagawa"), id_for("terminator"));
        assert_eq!(id_for("Gruvbox Dark"), "filmcraft.omarchy.gruvbox-dark");
    }
}
