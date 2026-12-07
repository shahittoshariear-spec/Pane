//! Portable session persistence.
//!
//! Pane keeps its state next to the repository (`.local/pane-state.txt`) while
//! developing, and beside the executable in a portable install. The format is a
//! small line-oriented key/value file so no extra dependencies are needed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const STATE_FILE_NAME: &str = "pane-state.txt";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSession {
    pub path: PathBuf,
    pub sort_column: i32,
    pub sort_ascending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionState {
    pub dark: bool,
    pub relative_scale: bool,
    pub show_inspector: bool,
    pub show_hidden: bool,
    pub show_system: bool,
    pub show_dotfiles: bool,
    pub active: usize,
    pub tabs: Vec<TabSession>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            dark: true,
            relative_scale: false,
            show_inspector: true,
            show_hidden: true,
            show_system: true,
            show_dotfiles: true,
            active: 0,
            tabs: Vec::new(),
        }
    }
}

impl SessionState {
    pub fn load() -> Self {
        Self::load_from(&state_path()).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        Some(Self::parse(&text))
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&state_path())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let text = self.to_text();
        let tmp = path.with_extension("tmp");
        match fs::write(&tmp, &text).and_then(|()| fs::rename(&tmp, path)) {
            Ok(()) => Ok(()),
            Err(_) => {
                let _ = fs::remove_file(&tmp);
                fs::write(path, text)
            }
        }
    }

    pub fn parse(text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut state = Self::default();
        let mut tabs: Vec<TabSession> = Vec::new();

        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            match key {
                "theme" => state.dark = value.trim() != "light",
                "relative_scale" => {
                    state.relative_scale = parse_bool(value).unwrap_or(state.relative_scale)
                }
                "show_inspector" => {
                    state.show_inspector = parse_bool(value).unwrap_or(state.show_inspector)
                }
                "show_hidden" => state.show_hidden = parse_bool(value).unwrap_or(state.show_hidden),
                "show_system" => state.show_system = parse_bool(value).unwrap_or(state.show_system),
                "show_dotfiles" => {
                    state.show_dotfiles = parse_bool(value).unwrap_or(state.show_dotfiles)
                }
                "active" => state.active = value.trim().parse().unwrap_or(state.active),
                _ => {
                    let Some(rest) = key.strip_prefix("tab.") else {
                        continue;
                    };
                    let Some((index, field)) = rest.split_once('.') else {
                        continue;
                    };
                    let Ok(index) = index.parse::<usize>() else {
                        continue;
                    };
                    if index > 63 {
                        continue;
                    }
                    if tabs.len() <= index {
                        tabs.resize(
                            index + 1,
                            TabSession {
                                path: PathBuf::new(),
                                sort_column: 0,
                                sort_ascending: true,
                            },
                        );
                    }
                    let tab = &mut tabs[index];
                    match field {
                        "path" => tab.path = PathBuf::from(value),
                        "sort" => {
                            // 0 name, 1 size, 2 share, 3 attributes, 4 modified,
                            // 5 type. Type was previously clamped away.
                            tab.sort_column = value.trim().parse::<i32>().unwrap_or(0).clamp(0, 5)
                        }
                        "asc" => {
                            tab.sort_ascending = parse_bool(value).unwrap_or(tab.sort_ascending)
                        }
                        _ => {}
                    }
                }
            }
        }

        tabs.retain(|tab| !tab.path.as_os_str().is_empty());
        state.tabs = tabs;
        state.active = state.active.min(state.tabs.len().saturating_sub(1));
        state
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        text.push_str("# Pane portable session state\n");
        text.push_str("version=1\n");
        text.push_str(if self.dark {
            "theme=dark\n"
        } else {
            "theme=light\n"
        });
        text.push_str(&format!("relative_scale={}\n", self.relative_scale));
        text.push_str(&format!("show_inspector={}\n", self.show_inspector));
        text.push_str(&format!("show_hidden={}\n", self.show_hidden));
        text.push_str(&format!("show_system={}\n", self.show_system));
        text.push_str(&format!("show_dotfiles={}\n", self.show_dotfiles));
        text.push_str(&format!("active={}\n", self.active));
        for (index, tab) in self.tabs.iter().enumerate() {
            text.push_str(&format!("tab.{index}.path={}\n", tab.path.display()));
            text.push_str(&format!(
                "tab.{index}.sort={}\n",
                tab.sort_column.clamp(0, 5)
            ));
            text.push_str(&format!("tab.{index}.asc={}\n", tab.sort_ascending));
        }
        text
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Resolves the state file: `PANE_STATE_FILE`, then the repo-local `.local`
/// directory when present, then the executable's directory.
pub fn state_path() -> PathBuf {
    if let Some(file) = std::env::var_os("PANE_STATE_FILE") {
        return PathBuf::from(file);
    }
    if let Ok(cwd) = std::env::current_dir() {
        let local = cwd.join(".local");
        if local.is_dir() {
            return local.join(STATE_FILE_NAME);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join(STATE_FILE_NAME);
        }
    }
    PathBuf::from(STATE_FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_tabs_and_preferences() {
        let state = SessionState {
            dark: false,
            relative_scale: true,
            show_inspector: false,
            show_hidden: false,
            show_system: true,
            show_dotfiles: false,
            active: 1,
            tabs: vec![
                TabSession {
                    path: PathBuf::from(r"C:\Windows"),
                    sort_column: 2,
                    sort_ascending: false,
                },
                TabSession {
                    path: PathBuf::from(r"C:\Users\Example Folder"),
                    sort_column: 5,
                    sort_ascending: true,
                },
            ],
        };
        let parsed = SessionState::parse(&state.to_text());
        assert_eq!(parsed, state);
    }

    #[test]
    fn tolerates_missing_and_unknown_keys() {
        let parsed = SessionState::parse(
            "version=1\nunknown=value\ntheme=light\nrelative_scale=maybe\nactive=9\ntab.0.path=C:\\Temp\ntab.0.sort=99\ntab.0.asc=false\n",
        );
        assert!(!parsed.dark);
        assert!(!parsed.relative_scale);
        assert_eq!(parsed.active, 0);
        assert_eq!(parsed.tabs.len(), 1);
        assert_eq!(parsed.tabs[0].sort_column, 5);
        assert!(!parsed.tabs[0].sort_ascending);
    }

    #[test]
    fn drops_empty_tab_slots() {
        let parsed = SessionState::parse("tab.0.path=C:\\A\ntab.1.path=\ntab.2.path=C:\\B\n");
        assert_eq!(parsed.tabs.len(), 2);
        assert_eq!(parsed.tabs[0].path, PathBuf::from(r"C:\A"));
        assert_eq!(parsed.tabs[1].path, PathBuf::from(r"C:\B"));
    }
}
