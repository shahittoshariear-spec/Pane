//! Native Recycle Bin listing and restore.
//!
//! Pane reads the per-volume `$Recycle.Bin` metadata directly instead of
//! forwarding `shell:RecycleBinFolder` to Explorer, so the native Windows shell
//! never takes over the window.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::UI::Shell::SHEmptyRecycleBinW;

#[derive(Clone, Debug)]
pub struct RecycleItem {
    pub name: String,
    pub original: PathBuf,
    pub data: PathBuf,
    pub info: PathBuf,
    pub size: u64,
    pub deleted: Option<SystemTime>,
}

fn filetime_to_time(ticks: u64) -> Option<SystemTime> {
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    if ticks >= EPOCH_DIFF_100NS {
        Some(UNIX_EPOCH + Duration::from_nanos((ticks - EPOCH_DIFF_100NS) * 100))
    } else {
        Some(UNIX_EPOCH - Duration::from_nanos((EPOCH_DIFF_100NS - ticks) * 100))
    }
}

/// Lists recyclable items from every volume's `$Recycle.Bin`.
pub fn list() -> Vec<RecycleItem> {
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        let bin = PathBuf::from(format!("{}:\\$Recycle.Bin", letter as char));
        let Ok(sids) = fs::read_dir(&bin) else {
            continue;
        };
        for sid in sids.flatten() {
            let sid_path = sid.path();
            if !sid_path.is_dir() {
                continue;
            }
            let Ok(items) = fs::read_dir(&sid_path) else {
                continue;
            };
            for item in items.flatten() {
                let info = item.path();
                let Some(file_name) = info.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !file_name.starts_with("$I") {
                    continue;
                }
                if let Some(entry) = parse_info(&info, file_name) {
                    out.push(entry);
                }
            }
        }
    }
    out.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    out
}

fn parse_info(info: &Path, file_name: &str) -> Option<RecycleItem> {
    let bytes = fs::read(info).ok()?;
    if bytes.len() < 28 {
        return None;
    }
    let size = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let deleted = filetime_to_time(u64::from_le_bytes(bytes[16..24].try_into().ok()?));
    let chars = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
    let end = (28 + chars.saturating_mul(2)).min(bytes.len());
    let utf16: Vec<u16> = bytes[28..end]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let original = String::from_utf16_lossy(&utf16);
    let original = original.trim_end_matches('\0').trim();
    if original.is_empty() {
        return None;
    }
    let original = PathBuf::from(original);
    let suffix = file_name.strip_prefix("$I").unwrap_or("");
    let data = info.with_file_name(format!("$R{suffix}"));
    let name = original
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| original.to_string_lossy().into_owned());
    Some(RecycleItem {
        name,
        original,
        data,
        info: info.to_path_buf(),
        size,
        deleted,
    })
}

pub fn restore(item: &RecycleItem) -> Result<PathBuf, String> {
    if !item.data.exists() {
        return Err("The recycled data file is missing.".into());
    }
    if item.original.exists() {
        return Err(format!(
            "A file already exists at {}.",
            item.original.display()
        ));
    }
    if let Some(parent) = item.original.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not recreate {}: {error}", parent.display()))?;
    }
    fs::rename(&item.data, &item.original)
        .map_err(|error| format!("Could not restore {}: {error}", item.name))?;
    let _ = fs::remove_file(&item.info);
    Ok(item.original.clone())
}

pub fn delete_forever(item: &RecycleItem) -> Result<(), String> {
    if item.data.is_dir() {
        fs::remove_dir_all(&item.data)
            .map_err(|error| format!("Could not delete {}: {error}", item.name))?;
    } else if item.data.exists() {
        fs::remove_file(&item.data)
            .map_err(|error| format!("Could not delete {}: {error}", item.name))?;
    }
    let _ = fs::remove_file(&item.info);
    Ok(())
}

pub fn empty() -> Result<(), String> {
    unsafe {
        SHEmptyRecycleBinW(None, None, 0)
            .map_err(|error| format!("Could not empty the Recycle Bin: {error}"))
    }
}
