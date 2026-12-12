//! `.paneignore` glob engine and attribute visibility filters.
//!
//! Pane exposes 100% of filesystem objects by default. Hidden, system, and
//! dotfile attributes are *annotations*, not filters, unless the user turns a
//! visibility class off. `.paneignore` is the only pattern-based hiding layer.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use globset::{Glob, GlobMatcher};

use super::scanner::{FsEntry, is_drive_recycle_bin};

#[derive(Clone, Copy, Debug)]
pub struct VisibilitySettings {
    /// `FILE_ATTRIBUTE_HIDDEN` entries are surfaced by default.
    pub show_hidden: bool,
    /// `FILE_ATTRIBUTE_SYSTEM` entries are surfaced by default.
    pub show_system: bool,
    /// Dotfiles and dot-directories are surfaced by default.
    pub show_dotfiles: bool,
}

impl Default for VisibilitySettings {
    fn default() -> Self {
        Self {
            show_hidden: true,
            show_system: true,
            show_dotfiles: true,
        }
    }
}

struct Rule {
    negated: bool,
    matcher: GlobMatcher,
}

struct Layer {
    base: PathBuf,
    rules: Vec<Rule>,
}

/// All `.paneignore` files found from the volume root down to the current folder.
#[derive(Default)]
pub struct IgnoreRules {
    layers: Vec<Layer>,
}

impl IgnoreRules {
    pub fn load_for(dir: &Path) -> Self {
        let mut chain: Vec<PathBuf> = dir
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .collect();
        chain.reverse();

        let mut rules = IgnoreRules::default();
        for base in chain {
            let file = base.join(".paneignore");
            if !file.is_file() {
                continue;
            }
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let layer = parse_layer(&base, &text);
            if !layer.rules.is_empty() {
                rules.layers.push(layer);
            }
        }
        rules
    }

    pub fn is_ignored(&self, path: &Path, name: &str) -> bool {
        for layer in &self.layers {
            let rel = path.strip_prefix(&layer.base).unwrap_or(path);
            let mut positive = false;
            let mut negative = false;

            // Test the entry, its basename, and every ancestor prefix so the
            // contents of an ignored directory stay hidden if navigated into.
            let mut prefix = PathBuf::new();
            let mut candidates: Vec<PathBuf> = Vec::new();
            for component in rel.components() {
                prefix.push(component);
                candidates.push(prefix.clone());
            }
            if candidates.is_empty() {
                candidates.push(PathBuf::from(name));
            }

            'rules: for rule in &layer.rules {
                for candidate in &candidates {
                    if rule.matcher.is_match(candidate) {
                        if rule.negated {
                            negative = true;
                        } else {
                            positive = true;
                        }
                        continue 'rules;
                    }
                }
                // Match bare names too, so `*.tmp` works for nested entries.
                if rule.matcher.is_match(Path::new(name)) {
                    if rule.negated {
                        negative = true;
                    } else {
                        positive = true;
                    }
                }
            }

            if positive && !negative {
                return true;
            }
        }
        false
    }
}

fn parse_layer(base: &Path, text: &str) -> Layer {
    let mut rules = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (negated, pattern) = match line.strip_prefix('!') {
            Some(rest) if !rest.is_empty() => (true, rest),
            _ => (false, line),
        };
        let pattern = pattern.replace('\\', "/");
        let pattern = pattern.trim_start_matches('/').to_string();
        if pattern.is_empty() {
            continue;
        }
        let directory_only = pattern.ends_with('/');
        let base_pattern = pattern.trim_end_matches('/');

        let mut globs = Vec::new();
        globs.push(base_pattern.to_string());
        if !base_pattern.contains('/') {
            globs.push(format!("**/{base_pattern}"));
        }
        if directory_only {
            globs.push(format!("{base_pattern}/**"));
            globs.push(format!("**/{base_pattern}/**"));
        }
        for glob in globs {
            if let Ok(compiled) = Glob::new(&glob) {
                rules.push(Rule {
                    negated,
                    matcher: compiled.compile_matcher(),
                });
            }
        }
    }
    Layer {
        base: base.to_path_buf(),
        rules,
    }
}

/// Whether a listed entry passes the current visibility settings.
pub fn entry_visible(entry: &FsEntry, rules: &IgnoreRules, settings: &VisibilitySettings) -> bool {
    // Explorer parity: a drive root's `$Recycle.Bin` is never listed, whatever
    // the hidden/system toggles say. The bin itself stays reachable from the
    // sidebar's Recycle Bin entry.
    if is_drive_recycle_bin(&entry.path, &entry.name, entry.is_dir) {
        return false;
    }
    if rules.is_ignored(&entry.path, &entry.name) {
        return false;
    }
    if entry.is_hidden && !settings.show_hidden {
        return false;
    }
    if entry.is_system && !settings.show_system {
        return false;
    }
    if entry.is_dotfile && !settings.show_dotfiles {
        return false;
    }
    true
}

/// Appends a pattern to `<dir>/.paneignore`, creating it when absent.
pub fn add_ignore_pattern(dir: &Path, pattern: &str) -> std::io::Result<PathBuf> {
    let file = dir.join(".paneignore");
    let needs_newline = fs::read_to_string(&file)
        .map(|text| !text.is_empty() && !text.ends_with('\n'))
        .unwrap_or(false);
    let mut out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)?;
    if needs_newline {
        writeln!(out)?;
    }
    writeln!(out, "{pattern}")?;
    Ok(file)
}

/// Reads the non-comment patterns in the current folder's `.paneignore`.
pub fn local_patterns(dir: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(dir.join(".paneignore")) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Removes the first matching pattern from the current folder's `.paneignore`.
pub fn remove_ignore_pattern(dir: &Path, pattern: &str) -> std::io::Result<()> {
    let file = dir.join(".paneignore");
    let text = fs::read_to_string(&file)?;
    let mut removed = false;
    let mut kept = String::new();
    for line in text.lines() {
        if !removed && line.trim() == pattern {
            removed = true;
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    fs::write(file, kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, dir: &Path) -> FsEntry {
        FsEntry {
            name: name.to_string(),
            path: dir.join(name),
            size: 0,
            is_dir: false,
            is_hidden: false,
            is_system: false,
            is_reparse: false,
            is_readonly: false,
            is_dotfile: name.starts_with('.'),
            attributes: 0,
            created: None,
            modified: None,
            accessed: None,
        }
    }

    #[test]
    fn glob_rules_hide_and_negate() {
        let base = PathBuf::from(r"C:\work");
        let rules = IgnoreRules {
            layers: vec![parse_layer(&base, "*.tmp\n!keep.tmp\nnode_modules/\n")],
        };
        assert!(rules.is_ignored(&base.join("scratch.tmp"), "scratch.tmp"));
        assert!(!rules.is_ignored(&base.join("keep.tmp"), "keep.tmp"));
        assert!(rules.is_ignored(&base.join("node_modules"), "node_modules"));
        assert!(rules.is_ignored(
            &base.join("node_modules").join("pkg").join("index.js"),
            "index.js"
        ));
    }

    #[test]
    fn drive_recycle_bin_is_always_hidden() {
        let rules = IgnoreRules::default();
        let settings = VisibilitySettings::default();
        let mut root_bin = entry("$Recycle.Bin", Path::new(r"C:\"));
        root_bin.is_dir = true;
        root_bin.is_system = true;
        root_bin.is_hidden = true;
        assert!(!entry_visible(&root_bin, &rules, &settings));
        // A like-named folder deeper in the tree is an ordinary folder.
        let mut nested = entry("$Recycle.Bin", Path::new(r"C:\Users\shahi"));
        nested.is_dir = true;
        assert!(entry_visible(&nested, &rules, &settings));
        // A file with that name at a root is not the bin folder.
        let mut file = entry("$Recycle.Bin", Path::new(r"C:\"));
        file.is_dir = false;
        assert!(entry_visible(&file, &rules, &settings));
    }

    #[test]
    fn defaults_expose_everything() {
        let rules = IgnoreRules::default();
        let hidden = FsEntry {
            is_hidden: true,
            is_system: true,
            ..entry(".secret", Path::new(r"C:\work"))
        };
        assert!(entry_visible(
            &hidden,
            &rules,
            &VisibilitySettings::default()
        ));
    }
}
