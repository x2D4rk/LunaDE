use gtk4::{gdk, glib};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

// ───────────────────────────── config ─────────────────────────────

#[derive(Deserialize, Clone)]
#[serde(default)]
pub(crate) struct Config {
    /// Icon size in pixels.
    pub(crate) icon_size: i32,
    /// Max label width in characters before it wraps.
    pub(crate) label_chars: i32,
    /// Width / height of one grid cell in pixels.
    pub(crate) cell_width: i32,
    pub(crate) cell_height: i32,
    /// Show dotfiles.
    pub(crate) show_hidden: bool,
    /// Folder to display. Defaults to your XDG Desktop directory.
    pub(crate) desktop_dir: Option<String>,
    /// Padding around the whole grid, px.
    pub(crate) padding: i32,
    /// Use GTK's software renderer to reduce GPU memory use.
    pub(crate) software_renderer: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            icon_size: 48,
            label_chars: 11,
            cell_width: 92,
            cell_height: 88,
            show_hidden: false,
            desktop_dir: None,
            padding: 16,
            software_renderer: true,
        }
    }
}

pub(crate) fn config_dir() -> PathBuf {
    glib::user_config_dir().join("lunade")
}

pub(crate) fn read_user_file(name: &str) -> Option<String> {
    std::fs::read_to_string(config_dir().join(name))
        .or_else(|_| std::fs::read_to_string(glib::user_config_dir().join("windesk").join(name)))
        .ok()
}

pub(crate) fn load_config() -> Config {
    read_user_file("config.toml")
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

pub(crate) fn load_accent_color() -> gdk::RGBA {
    let default = gdk::RGBA::parse("#4cc2ff").expect("default accent color must be valid");
    let Some(settings) = read_user_file("theme.toml") else {
        return default;
    };

    match toml::from_str::<ThemeSettings>(&settings) {
        Ok(settings) => match gdk::RGBA::parse(&settings.accent_color) {
            Ok(color) => color,
            Err(error) => {
                eprintln!("lunade: invalid accent color in theme.toml: {error}");
                default
            }
        },
        Err(error) => {
            eprintln!("lunade: invalid theme.toml: {error}");
            default
        }
    }
}

pub(crate) fn save_accent_color(color: &gdk::RGBA) -> std::io::Result<()> {
    fn channel(value: f32) -> u8 {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    let settings = format!(
        "accent_color = \"#{:02X}{:02X}{:02X}\"\n",
        channel(color.red()),
        channel(color.green()),
        channel(color.blue())
    );
    std::fs::create_dir_all(config_dir())?;
    std::fs::write(config_dir().join("theme.toml"), settings)
}

#[derive(Deserialize)]
struct ThemeSettings {
    accent_color: String,
}

pub(crate) fn desktop_dir(cfg: &Config) -> PathBuf {
    let dir = cfg
        .desktop_dir
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| glib::user_special_dir(glib::UserDirectory::Desktop))
        .unwrap_or_else(|| glib::home_dir().join("Desktop"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

// ───────────────────────────── saved layout ─────────────────────────────

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Layout {
    /// True when the user chose "Hide Desktop Icons".
    #[serde(default)]
    pub(crate) hidden: bool,
    #[serde(default)]
    pub(crate) show_grid: bool,
    #[serde(default)]
    pub(crate) positions: BTreeMap<String, (i32, i32)>,
}

pub(crate) fn load_layout() -> Layout {
    read_user_file("positions.toml")
        .and_then(|s| toml::from_str::<Layout>(&s).ok())
        .unwrap_or_default()
}
