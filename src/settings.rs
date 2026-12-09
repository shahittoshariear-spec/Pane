//! Portable JSON settings (`.local/pane_settings.json`).
//!
//! Unlike the line-oriented session file (tabs + sort), this file stores the
//! long-lived chrome preferences: theme, sidebar mode/width, column widths,
//! Quick Access pins, first-run completion, and Windows integration toggles.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

pub const SETTINGS_FILE_NAME: &str = "pane_settings.json";

/// Compact, no-far-right-eye-strain column widths (Name, Size, Share,
/// Attributes, Type, Date modified).
pub const COLUMN_MIN: [f32; 6] = [180.0, 75.0, 68.0, 75.0, 95.0, 125.0];
pub const COLUMN_MAX: [f32; 6] = [620.0, 480.0, 480.0, 480.0, 480.0, 520.0];

pub fn clamp_column(index: usize, width: f32) -> f32 {
    width.clamp(COLUMN_MIN[index], COLUMN_MAX[index])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomTheme {
    pub name: String,
    pub accent: String,
    /// Overall theme tint. Older theme records fall back to the accent.
    pub base: String,
    /// Legacy preset index retained for backward-compatible JSON.
    pub base_preset: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dark: bool,
    /// 0 = expanded, 1 = compact icon rail, 2 = fully hidden.
    pub sidebar_mode: i32,
    pub sidebar_width: f32,
    pub first_run_completed: bool,
    pub default_manager: bool,
    pub win_e_hotkey: bool,
    pub start_minimized: bool,
    pub comfortable: bool,
    /// Name, size, share, attributes, type, date-modified column widths.
    pub columns: [f32; 6],
    pub pins: Vec<PathBuf>,
    /// Built-in Quick Access folders the user removed from the sidebar.
    pub hidden_quick: Vec<PathBuf>,
    /// Explorer view mode: 0 Details, 1 XL, 2 Large, 3 Medium, 4 Small, 5 List, 6 Tiles, 7 Content.
    /// This is the fallback for folders that have no isolated view yet.
    pub view_mode: i32,
    /// Per-folder isolated view modes. Changing view for one folder must never
    /// disturb another folder or the outer shell.
    pub folder_views: HashMap<PathBuf, i32>,
    /// Live UI zoom, 0.85–1.50.
    pub ui_zoom: f32,
    /// Right details pane width, 240–500 logical px.
    pub details_width: f32,
    /// Contextual selection toolbar: 0 full labels, 1 icons only, 2 hidden.
    pub selection_bar_mode: i32,
    /// 0 Obsidian, 1 Graphite, 2 Honey, 3 Emerald, 4 Rose, 5 Frost, 6 Custom,
    /// 7 Emerald Gold, 8 Celestial Star.
    pub theme_preset: i32,
    /// Live frosted translucency. Off = solid opaque theme surfaces.
    pub glass_effects: bool,
    pub custom_accent: String,
    /// Overall theme tint for custom themes (accent is separate).
    pub custom_base: String,
    pub custom_base_preset: i32,
    pub custom_themes: Vec<CustomTheme>,
    pub font_family: String,
    /// Chrome text scale, 0.85–1.30.
    pub text_scale: f32,
    /// Explorer parity: hide known file extensions in listings when off
    /// (the full name still appears in rename, search paths, and the inspector).
    pub show_extensions: bool,
    /// Last on-screen window rectangle in physical pixels. All-zero means the
    /// user has never moved/resized the window, so winit picks the placement.
    pub window_x: i32,
    pub window_y: i32,
    pub window_width: i32,
    pub window_height: i32,
    pub window_maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: true,
            sidebar_mode: 0,
            sidebar_width: 248.0,
            first_run_completed: false,
            default_manager: true,
            win_e_hotkey: false,
            start_minimized: false,
            comfortable: true,
            columns: [260.0, 84.0, 72.0, 84.0, 112.0, 136.0],
            pins: Vec::new(),
            hidden_quick: Vec::new(),
            view_mode: 0,
            folder_views: HashMap::new(),
            ui_zoom: 1.0,
            details_width: 296.0,
            selection_bar_mode: 1,
            theme_preset: 0,
            glass_effects: true,
            custom_accent: "#0A84FF".into(),
            custom_base: "#0A84FF".into(),
            custom_base_preset: 0,
            custom_themes: Vec::new(),
            font_family: "Segoe UI Variable Text".into(),
            text_scale: 1.0,
            show_extensions: true,
            window_x: 0,
            window_y: 0,
            window_width: 0,
            window_height: 0,
            window_maximized: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        Self::load_from(&settings_path()).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        Self::from_json(&text)
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&settings_path())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let text = self.to_json();
        let tmp = path.with_extension("tmp");
        match fs::write(&tmp, &text).and_then(|()| fs::rename(&tmp, path)) {
            Ok(()) => Ok(()),
            Err(_) => {
                let _ = fs::remove_file(&tmp);
                fs::write(path, text)
            }
        }
    }

    pub fn to_json(&self) -> String {
        let pins: Vec<String> = self
            .pins
            .iter()
            .map(|pin| pin.to_string_lossy().to_string())
            .collect();
        let hidden_quick: Vec<String> = self
            .hidden_quick
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect();
        let folder_views: Map<String, Value> = self
            .folder_views
            .iter()
            .map(|(path, mode)| {
                (
                    path.to_string_lossy().to_string(),
                    Value::from((*mode).clamp(0, 7)),
                )
            })
            .collect();
        let value = json!({
            "version": 4,
            "dark": self.dark,
            "sidebar_mode": self.sidebar_mode.clamp(0, 2),
            "sidebar_width": self.sidebar_width,
            "first_run_completed": self.first_run_completed,
            "default_manager": self.default_manager,
            "win_e_hotkey": self.win_e_hotkey,
            "start_minimized": self.start_minimized,
            "comfortable": self.comfortable,
            "columns": self.columns.iter().map(|w| *w as f64).collect::<Vec<_>>(),
            "pins": pins,
            "hidden_quick": hidden_quick,
            "view_mode": self.view_mode.clamp(0, 7),
            "folder_views": folder_views,
            "ui_zoom": self.ui_zoom.clamp(0.85, 1.5),
            "details_width": self.details_width.clamp(240.0, 500.0),
            "selection_bar_mode": self.selection_bar_mode.clamp(0, 2),
            "theme_preset": self.theme_preset.clamp(0, 8),
            "glass_effects": self.glass_effects,
            "custom_accent": self.custom_accent,
            "custom_base": self.custom_base,
            "custom_base_preset": self.custom_base_preset.clamp(0, 5),
            "custom_themes": self.custom_themes.iter().map(|theme| json!({
                "name": theme.name,
                "accent": theme.accent,
                "base": theme.base,
                "base_preset": theme.base_preset.clamp(0, 5),
            })).collect::<Vec<_>>(),
            "font_family": self.font_family,
            "text_scale": self.text_scale.clamp(0.85, 1.30),
            "show_extensions": self.show_extensions,
            "window_x": self.window_x,
            "window_y": self.window_y,
            "window_width": self.window_width,
            "window_height": self.window_height,
            "window_maximized": self.window_maximized,
        });
        serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into())
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let object = value.as_object()?;
        let mut settings = Settings::default();
        // v1/v2 settings could leave Pane stranded as a taskbar-only minimized
        // window. Reset that flag once for existing installs; users can enable it
        // explicitly again from Settings.
        let version = object.get("version").and_then(Value::as_u64).unwrap_or(1);

        settings.dark = bool_of(object, "dark").unwrap_or(settings.dark);
        settings.sidebar_mode = object
            .get("sidebar_mode")
            .and_then(Value::as_i64)
            .map(|mode| (mode as i32).clamp(0, 2))
            .unwrap_or(settings.sidebar_mode);
        settings.sidebar_width = number_of(object, "sidebar_width")
            .map(|width| width.clamp(170.0, 380.0) as f32)
            .unwrap_or(settings.sidebar_width);
        settings.first_run_completed = bool_of(object, "first_run_completed")
            .or_else(|| bool_of(object, "first_run_completed_legacy"))
            .unwrap_or(settings.first_run_completed);
        settings.default_manager =
            bool_of(object, "default_manager").unwrap_or(settings.default_manager);
        settings.win_e_hotkey = bool_of(object, "win_e_hotkey").unwrap_or(settings.win_e_hotkey);
        settings.start_minimized = if version >= 3 {
            bool_of(object, "start_minimized").unwrap_or(settings.start_minimized)
        } else {
            false
        };
        settings.comfortable = bool_of(object, "comfortable").unwrap_or(settings.comfortable);
        settings.view_mode = object
            .get("view_mode")
            .and_then(Value::as_i64)
            .map(|mode| (mode as i32).clamp(0, 7))
            .unwrap_or(settings.view_mode);
        settings.ui_zoom = number_of(object, "ui_zoom")
            .map(|zoom| zoom.clamp(0.85, 1.5) as f32)
            .unwrap_or(settings.ui_zoom);
        settings.details_width = number_of(object, "details_width")
            .map(|width| width.clamp(240.0, 500.0) as f32)
            .unwrap_or(settings.details_width);
        settings.selection_bar_mode = object
            .get("selection_bar_mode")
            .and_then(Value::as_i64)
            .map(|mode| (mode as i32).clamp(0, 2))
            .unwrap_or(settings.selection_bar_mode);
        settings.theme_preset = object
            .get("theme_preset")
            .and_then(Value::as_i64)
            .map(|preset| (preset as i32).clamp(0, 8))
            .unwrap_or(settings.theme_preset);
        settings.glass_effects = bool_of(object, "glass_effects").unwrap_or(settings.glass_effects);
        if let Some(accent) = object.get("custom_accent").and_then(Value::as_str) {
            if is_hex_color(accent) {
                settings.custom_accent = accent.to_string();
            }
        }
        if let Some(base) = object.get("custom_base").and_then(Value::as_str) {
            if is_hex_color(base) {
                settings.custom_base = base.to_string();
            }
        }
        settings.custom_base_preset = object
            .get("custom_base_preset")
            .and_then(Value::as_i64)
            .map(|preset| (preset as i32).clamp(0, 5))
            .unwrap_or(settings.custom_base_preset);
        if let Some(font) = object.get("font_family").and_then(Value::as_str) {
            if !font.trim().is_empty() {
                settings.font_family = font.trim().to_string();
            }
        }
        settings.text_scale = number_of(object, "text_scale")
            .map(|scale| scale.clamp(0.85, 1.30) as f32)
            .unwrap_or(settings.text_scale);
        settings.show_extensions =
            bool_of(object, "show_extensions").unwrap_or(settings.show_extensions);
        // Window geometry is best-effort: clamp absurd values and treat a
        // zero-sized rectangle as "never saved" (winit chooses placement).
        settings.window_x = object
            .get("window_x")
            .and_then(Value::as_i64)
            .map(|value| (value as i32).clamp(-16384, 16384))
            .unwrap_or(settings.window_x);
        settings.window_y = object
            .get("window_y")
            .and_then(Value::as_i64)
            .map(|value| (value as i32).clamp(-16384, 16384))
            .unwrap_or(settings.window_y);
        settings.window_width = object
            .get("window_width")
            .and_then(Value::as_i64)
            .map(|value| (value as i32).clamp(0, 16384))
            .unwrap_or(settings.window_width);
        settings.window_height = object
            .get("window_height")
            .and_then(Value::as_i64)
            .map(|value| (value as i32).clamp(0, 16384))
            .unwrap_or(settings.window_height);
        settings.window_maximized =
            bool_of(object, "window_maximized").unwrap_or(settings.window_maximized);
        if let Some(themes) = object.get("custom_themes").and_then(Value::as_array) {
            for theme in themes.iter().take(32) {
                let Some(theme) = theme.as_object() else {
                    continue;
                };
                let Some(name) = theme.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let name = name.trim();
                if name.is_empty() {
                    continue;
                }
                let accent = theme
                    .get("accent")
                    .and_then(Value::as_str)
                    .filter(|accent| is_hex_color(accent))
                    .unwrap_or("#0A84FF");
                let base_preset = theme
                    .get("base_preset")
                    .and_then(Value::as_i64)
                    .map(|preset| (preset as i32).clamp(0, 5))
                    .unwrap_or(0);
                let base = theme
                    .get("base")
                    .and_then(Value::as_str)
                    .filter(|base| is_hex_color(base))
                    .map(str::to_string)
                    .unwrap_or_else(|| accent.to_string());
                settings.custom_themes.push(CustomTheme {
                    name: name.chars().take(40).collect(),
                    accent: accent.to_string(),
                    base,
                    base_preset,
                });
            }
        }

        if let Some(columns) = object.get("columns").and_then(Value::as_array) {
            // v3.2 stores six widths (Name first). Older five-value files are
            // shifted right so Size/Share/Attributes/Type/Date keep their values
            // and Name falls back to its compact 300px default.
            let offset = if columns.len() >= 6 { 0 } else { 1 };
            for (position, value) in columns.iter().take(6).enumerate() {
                let index = position + offset;
                if index >= 6 {
                    break;
                }
                if let Some(width) = value.as_f64() {
                    settings.columns[index] = clamp_column(index, width as f32);
                }
            }
        }

        if let Some(pins) = object.get("pins").and_then(Value::as_array) {
            settings.pins = pins
                .iter()
                .filter_map(Value::as_str)
                .filter(|pin| !pin.trim().is_empty())
                .map(PathBuf::from)
                .collect();
            settings.pins.dedup();
        }
        if let Some(hidden) = object.get("hidden_quick").and_then(Value::as_array) {
            settings.hidden_quick = hidden
                .iter()
                .filter_map(Value::as_str)
                .filter(|path| !path.trim().is_empty())
                .map(PathBuf::from)
                .collect();
            settings.hidden_quick.dedup();
        }
        if let Some(views) = object.get("folder_views").and_then(Value::as_object) {
            for (path, mode) in views {
                let Some(mode) = mode.as_i64() else {
                    continue;
                };
                if path.trim().is_empty() {
                    continue;
                }
                settings
                    .folder_views
                    .insert(PathBuf::from(path), (mode as i32).clamp(0, 7));
            }
        }
        Some(settings)
    }

    /// Hide a built-in Quick Access entry, or drop it from the custom pins.
    /// Locked built-ins (Recycle Bin) never reach this path.
    pub fn remove_quick(&mut self, path: &Path, builtin: bool) {
        if builtin && !self.hidden_quick.iter().any(|hidden| hidden == path) {
            self.hidden_quick.push(path.to_path_buf());
        }
        self.pins.retain(|pin| pin != path);
    }

    /// Pinning a folder makes it visible again if it was previously removed.
    pub fn add_pin(&mut self, path: PathBuf) {
        self.hidden_quick.retain(|hidden| hidden != &path);
        if !self.pins.iter().any(|pin| pin == &path) {
            self.pins.push(path);
        }
    }

    pub fn move_pin(&mut self, path: &Path, delta: i32) {
        let Some(index) = self.pins.iter().position(|pin| pin == path) else {
            return;
        };
        let target = (index as i32 + delta).clamp(0, self.pins.len() as i32 - 1) as usize;
        if target != index {
            let pin = self.pins.remove(index);
            self.pins.insert(target, pin);
        }
    }
}

fn bool_of(object: &Map<String, Value>, key: &str) -> Option<bool> {
    object.get(key).and_then(Value::as_bool)
}

fn number_of(object: &Map<String, Value>, key: &str) -> Option<f64> {
    object.get(key).and_then(Value::as_f64)
}

fn is_hex_color(value: &str) -> bool {
    let value = value.trim();
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// `.local/pane_settings.json`, or beside the executable in a portable install.
pub fn settings_path() -> PathBuf {
    if let Some(file) = std::env::var_os("PANE_SETTINGS_FILE") {
        return PathBuf::from(file);
    }
    if let Ok(cwd) = std::env::current_dir() {
        let local = cwd.join(".local");
        if local.is_dir() {
            return local.join(SETTINGS_FILE_NAME);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join(SETTINGS_FILE_NAME);
        }
    }
    PathBuf::from(SETTINGS_FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_settings() {
        let settings = Settings {
            dark: false,
            sidebar_mode: 1,
            sidebar_width: 312.5,
            first_run_completed: true,
            default_manager: false,
            win_e_hotkey: true,
            start_minimized: true,
            comfortable: false,
            columns: [300.0, 90.0, 100.0, 110.0, 120.0, 130.0],
            pins: vec![
                PathBuf::from(r"C:\Users\Example\Downloads"),
                PathBuf::from(r"C:\Users\Example\notes.txt"),
            ],
            hidden_quick: vec![PathBuf::from(r"C:\Users\Example\Music")],
            view_mode: 6,
            folder_views: HashMap::from([
                (PathBuf::from(r"C:\Users\Example\Downloads"), 2),
                (PathBuf::from(r"D:\Anime"), 0),
            ]),
            ui_zoom: 1.25,
            details_width: 410.0,
            selection_bar_mode: 2,
            theme_preset: 2,
            glass_effects: false,
            custom_accent: "#FFB340".into(),
            custom_base: "#2A1A05".into(),
            custom_base_preset: 4,
            custom_themes: vec![CustomTheme {
                name: "My Honey".into(),
                accent: "#FF9F0A".into(),
                base: "#2A1A05".into(),
                base_preset: 2,
            }],
            font_family: "Aptos".into(),
            text_scale: 1.10,
            show_extensions: false,
            window_x: 120,
            window_y: 80,
            window_width: 1440,
            window_height: 900,
            window_maximized: true,
        };
        let parsed = Settings::from_json(&settings.to_json()).expect("valid json");
        assert_eq!(parsed, settings);
    }

    #[test]
    fn clamps_and_tolerates_missing_keys() {
        let parsed = Settings::from_json(
            r#"{"sidebar_mode": 99, "sidebar_width": 9999, "pins": ["C:\\A", 4, ""], "view_mode": 42, "ui_zoom": 9, "details_width": 9000, "selection_bar_mode": 9}"#,
        )
        .expect("valid json");
        assert_eq!(parsed.sidebar_mode, 2);
        assert_eq!(parsed.sidebar_width, 380.0);
        assert_eq!(parsed.pins, vec![PathBuf::from(r"C:\A")]);
        assert_eq!(parsed.view_mode, 7);
        assert_eq!(parsed.ui_zoom, 1.5);
        assert_eq!(parsed.details_width, 500.0);
        assert_eq!(parsed.selection_bar_mode, 2);
        assert!(parsed.glass_effects);
        assert!(parsed.dark);
    }

    #[test]
    fn resets_legacy_start_minimized_once() {
        // v2 files could strand Pane as a taskbar-only process.
        let legacy =
            Settings::from_json(r#"{"version":2,"start_minimized":true}"#).expect("valid json");
        assert!(!legacy.start_minimized);

        let current =
            Settings::from_json(r#"{"version":3,"start_minimized":true}"#).expect("valid json");
        assert!(current.start_minimized);
    }

    #[test]
    fn pin_helpers_keep_order() {
        let mut settings = Settings::default();
        settings.add_pin(PathBuf::from(r"C:\A"));
        settings.add_pin(PathBuf::from(r"C:\B"));
        settings.add_pin(PathBuf::from(r"C:\A"));
        settings.move_pin(Path::new(r"C:\B"), -1);
        assert_eq!(
            settings.pins,
            vec![PathBuf::from(r"C:\B"), PathBuf::from(r"C:\A")]
        );
        settings.remove_quick(Path::new(r"C:\B"), false);
        assert_eq!(settings.pins, vec![PathBuf::from(r"C:\A")]);
    }

    #[test]
    fn quick_removal_distinguishes_builtins_and_pins() {
        let mut settings = Settings::default();
        let folder = PathBuf::from(r"C:\Users\Example\Downloads");

        settings.add_pin(folder.clone());
        settings.remove_quick(&folder, false);
        assert!(settings.pins.is_empty());
        assert!(settings.hidden_quick.is_empty());

        settings.remove_quick(&folder, true);
        assert_eq!(settings.hidden_quick, vec![folder.clone()]);

        // Pinning it again must clear the old hidden mark.
        settings.add_pin(folder.clone());
        assert!(settings.hidden_quick.is_empty());
        assert_eq!(settings.pins, vec![folder]);
    }
}
