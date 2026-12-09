//! Native Recycle Bin listing and restore.
//!
//! Pane reads the per-volume `$Recycle.Bin` metadata directly instead of
//! forwarding `shell:RecycleBinFolder` to Explorer, so the native Windows shell
//! never takes over the window. Item metadata comes from the `$I` sidecar
//! files; the payload lives in the matching `$R` file or folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
use windows::core::PCWSTR;

use crate::fs::drives::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};
use crate::fs::scanner::wide_string;

// SHERB_* flags for SHEmptyRecycleBinW. Pane shows its own confirmation, so
// the shell must not raise a second progress/confirmation UI behind it.
const SHERB_NOCONFIRMATION: u32 = 0x0000_0001;
const SHERB_NOPROGRESSUI: u32 = 0x0000_0002;
const SHERB_NOSOUND: u32 = 0x0000_0004;

#[derive(Clone, Debug)]
pub struct RecycleItem {
    pub name: String,
    pub original: PathBuf,
    pub data: PathBuf,
    pub info: PathBuf,
    pub size: u64,
    pub deleted: Option<SystemTime>,
    pub is_dir: bool,
}

/// How a restore resolves an item that already sits at the original path,
/// mirroring Explorer's conflict dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreMode {
    /// Restore beside the existing item as `name (1).ext`, `name (2).ext`, …
    KeepBoth,
    /// Permanently remove the existing item, then restore in its place.
    Replace,
}

fn filetime_to_time(ticks: u64) -> Option<SystemTime> {
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    if ticks >= EPOCH_DIFF_100NS {
        Some(UNIX_EPOCH + Duration::from_nanos((ticks - EPOCH_DIFF_100NS).saturating_mul(100)))
    } else {
        Some(UNIX_EPOCH - Duration::from_nanos((EPOCH_DIFF_100NS - ticks).saturating_mul(100)))
    }
}

/// `$Recycle.Bin` folders on local volumes only. Enumerating every letter
/// A–Z made an empty floppy or a dead network mapping stall the listing;
/// the shell only keeps per-volume bin data on fixed/removable volumes.
fn recycle_bin_dirs() -> Vec<PathBuf> {
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    let mut dirs = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide = wide_string(&root);
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK) {
            dirs.push(PathBuf::from(format!("{letter}:\\$Recycle.Bin")));
        }
    }
    if dirs.is_empty() {
        // Fall back to probing fixed-drive letters directly when the drive
        // bitmask is unavailable (should not happen on real Windows).
        for letter in b'C'..=b'Z' {
            dirs.push(PathBuf::from(format!("{}:\\$Recycle.Bin", letter as char)));
        }
    }
    dirs
}

/// Lists recyclable items from every local volume's `$Recycle.Bin`.
/// Orphaned `$I` records whose `$R` payload is gone are skipped: Explorer
/// never shows them, and offering to restore one could only fail.
pub fn list() -> Vec<RecycleItem> {
    let mut out = Vec::new();
    for bin in recycle_bin_dirs() {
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
                if let Some(mut entry) = parse_info(&info, file_name) {
                    let Ok(metadata) = fs::symlink_metadata(&entry.data) else {
                        continue;
                    };
                    entry.is_dir = metadata.is_dir();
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
    parse_info_bytes(&bytes, info, file_name)
}

/// Parses one `$I` record (Windows Vista+ layout, version 2):
/// version(4) · file count(4) · original size(8) · deletion FILETIME(8) ·
/// original-path character count(4) · path as UTF-16LE.
fn parse_info_bytes(bytes: &[u8], info: &Path, file_name: &str) -> Option<RecycleItem> {
    if bytes.len() < 28 {
        return None;
    }
    let version = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    if !matches!(version, 1 | 2) {
        // Unknown future layout: showing a garbage path would be worse than
        // omitting the item.
        return None;
    }
    let size = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let deleted = filetime_to_time(u64::from_le_bytes(bytes[16..24].try_into().ok()?));
    let chars = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
    if chars == 0 || chars > 32767 {
        return None;
    }
    let end = (28 + chars.saturating_mul(2)).min(bytes.len());
    let utf16: Vec<u16> = bytes[28..end]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    // Only the NUL terminator is stripped. Trimming whitespace here would
    // corrupt legitimate names with leading/trailing spaces and send the
    // restore to the wrong path.
    let original = String::from_utf16_lossy(&utf16);
    let original = original.trim_end_matches('\0');
    if original.is_empty() {
        return None;
    }
    let original = PathBuf::from(original);
    let suffix = file_name.strip_prefix("$I").unwrap_or("");
    if suffix.is_empty() {
        return None;
    }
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
        is_dir: false,
    })
}

/// Explorer-style type label for the bin's Type column.
pub fn type_label(item: &RecycleItem) -> String {
    if item.is_dir {
        "File folder".to_string()
    } else {
        match item.original.extension() {
            Some(extension) if !extension.is_empty() => {
                format!("{} file", extension.to_string_lossy().to_uppercase())
            }
            _ => "File".to_string(),
        }
    }
}

/// The path a restored item would occupy under `mode`. `KeepBoth` yields the
/// original path when free, otherwise `name (1).ext`, `name (2).ext`, …
pub fn restore_target(item: &RecycleItem, mode: RestoreMode) -> PathBuf {
    match mode {
        RestoreMode::Replace => item.original.clone(),
        RestoreMode::KeepBoth => unique_restore_path(&item.original),
    }
}

pub fn unique_restore_path(original: &Path) -> PathBuf {
    if !original.exists() {
        return original.to_path_buf();
    }
    let parent = original
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let file_name = original
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Item".to_string());
    let path = Path::new(&file_name);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| file_name.clone());
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned())
        .filter(|extension| !extension.is_empty());
    for index in 1..10_000u32 {
        let candidate_name = match &extension {
            Some(extension) => format!("{stem} ({index}).{extension}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    original.to_path_buf()
}

pub fn restore(item: &RecycleItem, mode: RestoreMode) -> Result<PathBuf, String> {
    if !item.data.exists() {
        return Err("The recycled data file is missing.".into());
    }
    let target = restore_target(item, mode);
    if target != item.original && target.exists() {
        return Err(format!(
            "A file already exists at {}.",
            item.original.display()
        ));
    }
    if mode == RestoreMode::Replace && target.exists() {
        remove_path(&target)
            .map_err(|error| format!("Could not replace {}: {error}", item.name))?;
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not recreate {}: {error}", parent.display()))?;
    }
    move_path(&item.data, &target)
        .map_err(|error| format!("Could not restore {}: {error}", item.name))?;
    let _ = remove_path_quiet(&item.info);
    Ok(target)
}

pub fn delete_forever(item: &RecycleItem) -> Result<(), String> {
    if item.data.exists() || item.data.symlink_metadata().is_ok() {
        remove_path(&item.data)
            .map_err(|error| format!("Could not delete {}: {error}", item.name))?;
    }
    let _ = remove_path_quiet(&item.info);
    Ok(())
}

pub fn empty() -> Result<(), String> {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    unsafe {
        SHEmptyRecycleBinW(None, None, flags)
            .map_err(|error| format!("Could not empty the Recycle Bin: {error}"))
    }
}

/// Same-volume rename, with a copy+remove fallback for the rare cross-volume
/// or locked-directory case where `fs::rename` refuses.
fn move_path(source: &Path, target: &Path) -> Result<(), String> {
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            copy_recursive(source, target)?;
            match remove_path(source) {
                Ok(()) => Ok(()),
                Err(error) => {
                    let _ = remove_path_quiet(target);
                    Err(format!("{error} (rename failed: {rename_error})"))
                }
            }
        }
    }
}

fn copy_recursive(source: &Path, target: &Path) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(source).map_err(|error| format!("{}: {error}", source.display()))?;
    if metadata.file_type().is_symlink() {
        // Reparse points are skipped to avoid loops / double copies; a plain
        // rename (the normal same-volume path) preserves them untouched.
        return Ok(());
    }
    if metadata.is_dir() {
        fs::create_dir_all(target).map_err(|error| format!("{}: {error}", target.display()))?;
        let entries =
            fs::read_dir(source).map_err(|error| format!("{}: {error}", source.display()))?;
        for entry in entries.flatten() {
            copy_recursive(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else {
        fs::copy(source, target)
            .map_err(|error| format!("Could not copy {}: {error}", source.display()))?;
    }
    Ok(())
}

/// Removes a file or folder tree, clearing read-only attributes first.
/// Windows refuses to delete read-only files, which Explorer's bin can
/// legitimately contain (the attribute survives the trip into `$R`).
fn remove_path(path: &Path) -> Result<(), String> {
    clear_readonly(path);
    match fs::symlink_metadata(path) {
        Err(error) => Err(format!("{}: {error}", path.display())),
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            fs::remove_dir_all(path).map_err(|error| format!("{}: {error}", path.display()))
        }
        Ok(_) => fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display())),
    }
}

fn remove_path_quiet(path: &Path) -> Result<(), String> {
    if path.symlink_metadata().is_ok() {
        remove_path(path)
    } else {
        Ok(())
    }
}

fn clear_readonly(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    if metadata.file_type().is_symlink() {
        return;
    }
    if metadata.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                clear_readonly(&entry.path());
            }
        }
    }
    if metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pane-recycle-{tag}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn info_bytes(size: u64, deleted_ticks: u64, original: &str) -> Vec<u8> {
        let mut path_units: Vec<u16> = original.encode_utf16().collect();
        path_units.push(0);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2u32.to_le_bytes()); // version
        bytes.extend_from_slice(&1u32.to_le_bytes()); // file count
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&deleted_ticks.to_le_bytes());
        bytes.extend_from_slice(&(path_units.len() as u32).to_le_bytes());
        for unit in path_units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn item_in(dir: &Path, original: PathBuf) -> RecycleItem {
        RecycleItem {
            name: original
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            original,
            data: dir.join("$RABC123.txt"),
            info: dir.join("$IABC123.txt"),
            size: 5,
            deleted: None,
            is_dir: false,
        }
    }

    #[test]
    fn parses_v2_info_record() {
        let dir = temp_dir("parse");
        let info = dir.join("$IABC123.txt");
        let bytes = info_bytes(12345, 132223104000000000, r"C:\Users\A\notes.txt");
        fs::write(&info, &bytes).expect("write info");
        let item = parse_info(&info, "$IABC123.txt").expect("parsed");
        assert_eq!(item.size, 12345);
        assert_eq!(item.original, PathBuf::from(r"C:\Users\A\notes.txt"));
        assert_eq!(item.name, "notes.txt");
        assert_eq!(item.data, dir.join("$RABC123.txt"));
        assert_eq!(
            item.deleted,
            Some(UNIX_EPOCH + Duration::from_secs(1_577_836_800))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn filetime_conversion_matches_known_epoch_offset() {
        assert_eq!(filetime_to_time(116444736000000000), Some(UNIX_EPOCH));
        assert_eq!(
            filetime_to_time(132223104000000000),
            Some(UNIX_EPOCH + Duration::from_secs(1_577_836_800))
        );
    }

    #[test]
    fn unique_restore_path_numbers_conflicts() {
        let dir = temp_dir("unique");
        let original = dir.join("notes.txt");
        fs::write(&original, b"current").expect("seed");
        assert_eq!(unique_restore_path(&original), dir.join("notes (1).txt"));
        fs::write(dir.join("notes (1).txt"), b"other").expect("seed");
        assert_eq!(unique_restore_path(&original), dir.join("notes (2).txt"));
        let folder = dir.join("Photos");
        fs::create_dir_all(&folder).expect("seed folder");
        assert_eq!(unique_restore_path(&folder), dir.join("Photos (1)"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_keep_both_preserves_existing_file() {
        let dir = temp_dir("keepboth");
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let original = dir.join("notes.txt");
        fs::write(&original, b"current").expect("seed original");
        let mut item = item_in(&bin, original.clone());
        fs::write(&item.data, b"recycled").expect("seed payload");
        fs::write(&item.info, b"meta").expect("seed info");
        item.original = original.clone();

        let restored = restore(&item, RestoreMode::KeepBoth).expect("restore");
        assert_eq!(restored, dir.join("notes (1).txt"));
        assert_eq!(fs::read_to_string(&original).expect("read"), "current");
        assert_eq!(fs::read_to_string(&restored).expect("read"), "recycled");
        assert!(!item.data.exists());
        assert!(!item.info.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_replace_swaps_existing_file() {
        let dir = temp_dir("replace");
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).expect("bin");
        let original = dir.join("notes.txt");
        fs::write(&original, b"current").expect("seed original");
        let mut item = item_in(&bin, original.clone());
        fs::write(&item.data, b"recycled").expect("seed payload");
        fs::write(&item.info, b"meta").expect("seed info");
        item.original = original.clone();

        let restored = restore(&item, RestoreMode::Replace).expect("restore");
        assert_eq!(restored, original);
        assert_eq!(fs::read_to_string(&original).expect("read"), "recycled");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_forever_clears_readonly_payload() {
        let dir = temp_dir("readonly");
        let original = dir.join("notes.txt");
        let item = item_in(&dir, original);
        fs::write(&item.data, b"recycled").expect("seed payload");
        let mut permissions = fs::metadata(&item.data).expect("metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&item.data, permissions).expect("set readonly");
        fs::write(&item.info, b"meta").expect("seed info");

        delete_forever(&item).expect("delete");
        assert!(!item.data.exists());
        assert!(!item.info.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
