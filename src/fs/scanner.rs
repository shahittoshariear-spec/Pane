//! Directory enumeration through `FindFirstFileExW`.
//!
//! Pane uses `FindExInfoBasic` (no short names) and `FIND_FIRST_EX_LARGE_FETCH`
//! to stream directory entries in large batches. Everything is surfaced: hidden,
//! system, dotfiles, and reparse points are annotated, never silently dropped.

use std::ffi::OsString;
use std::fmt;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::visibility::VisibilitySettings;

use windows::Win32::Foundation::{FILETIME, GetLastError, HANDLE};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, GetFileInformationByHandle, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows::core::{PCWSTR, PWSTR};

/// One directory entry as returned by the NT scanner.
#[derive(Clone, Debug)]
pub struct FsEntry {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_system: bool,
    pub is_reparse: bool,
    pub is_readonly: bool,
    pub is_dotfile: bool,
    pub attributes: u32,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
}

impl FsEntry {
    pub fn attribute_badges(&self) -> Vec<&'static str> {
        let mut badges = Vec::new();
        if self.is_hidden {
            badges.push("HIDDEN");
        }
        if self.is_system {
            badges.push("SYSTEM");
        }
        if self.is_dotfile {
            badges.push("DOTFILE");
        }
        if self.is_reparse {
            badges.push("JUNCTION");
        }
        if self.is_readonly {
            badges.push("READONLY");
        }
        badges
    }

    /// Full NTFS attribute flags for the details inspector.
    pub fn attribute_flags(&self) -> Vec<&'static str> {
        const FLAGS: [(u32, &str); 8] = [
            (0x1, "READONLY"),
            (0x2, "HIDDEN"),
            (0x4, "SYSTEM"),
            (0x10, "DIRECTORY"),
            (0x20, "ARCHIVE"),
            (0x80, "NORMAL"),
            (0x400, "REPARSE_POINT"),
            (0x800, "COMPRESSED"),
        ];
        FLAGS
            .iter()
            .filter(|(bit, _)| self.attributes & bit != 0)
            .map(|(_, label)| *label)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanError {
    NotFound,
    AccessDenied,
    Other(String),
}

impl ScanError {
    pub fn user_message(&self) -> String {
        match self {
            ScanError::NotFound => "The path no longer exists.".to_string(),
            ScanError::AccessDenied => {
                "Access denied. Try running Pane as administrator or check permissions.".to_string()
            }
            ScanError::Other(msg) => msg.clone(),
        }
    }
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.user_message())
    }
}

impl std::error::Error for ScanError {}

/// Converts an absolute path to a Win32 extended-length path only when needed.
/// Some mapped/subst drives reject the `\\?\` prefix, so ordinary paths are
/// passed through unchanged.
pub fn api_path(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    if path.starts_with(r"\\?\") {
        return path.to_path_buf();
    }
    if !path.is_absolute() || path.to_string_lossy().len() < 240 {
        return path.to_path_buf();
    }
    if let Some(unc) = path.to_string_lossy().strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{}", unc))
    } else {
        PathBuf::from(format!(r"\\?\{}", path.display()))
    }
}

pub fn to_wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn wide_string(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide_null(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn filetime_to_unix(ft: FILETIME) -> Option<SystemTime> {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    if ticks == 0 {
        return None;
    }
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    if ticks >= EPOCH_DIFF_100NS {
        Some(UNIX_EPOCH + Duration::from_nanos((ticks - EPOCH_DIFF_100NS) * 100))
    } else {
        Some(UNIX_EPOCH - Duration::from_nanos((EPOCH_DIFF_100NS - ticks) * 100))
    }
}

fn map_win32_error(code: u32) -> ScanError {
    match code {
        2 | 3 | 18 => ScanError::NotFound,
        5 | 32 | 33 => ScanError::AccessDenied,
        other => ScanError::Other(format!("Windows error {other}")),
    }
}

/// Streams every entry of `dir` using `FindFirstFileExW` with the large-fetch flag.
pub fn scan_directory(dir: &Path) -> Result<Vec<FsEntry>, ScanError> {
    let api = api_path(dir);
    let mut pattern = api.into_os_string();
    if !pattern.to_string_lossy().ends_with('\\') {
        pattern.push("\\");
    }
    pattern.push("*");
    let mut wide = to_wide(Path::new(&pattern));

    let mut data = WIN32_FIND_DATAW::default();
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(wide.as_mut_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut std::ffi::c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };

    let handle = match handle {
        Ok(h) => h,
        Err(err) => {
            let code = unsafe { GetLastError() }.0;
            return match code {
                2 | 3 | 18 => Ok(Vec::new()),
                _ => Err(map_win32_error(if code == 0 {
                    err.code().0 as u32
                } else {
                    code
                })),
            };
        }
    };

    let mut entries = Vec::with_capacity(64);
    loop {
        push_entry(dir, &data, &mut entries);

        let next = unsafe { FindNextFileW(handle, &mut data) };
        if next.is_err() {
            let code = unsafe { GetLastError() }.0;
            if code == 18 || code == 0 {
                break;
            }
            // A failure after at least one batch is not fatal: return what we have.
            break;
        }
    }
    let _ = unsafe { FindClose(handle) };
    Ok(entries)
}

fn push_entry(dir: &Path, data: &WIN32_FIND_DATAW, out: &mut Vec<FsEntry>) {
    let name = from_wide_null(&data.cFileName);
    if name.is_empty() || name == "." || name == ".." {
        return;
    }
    let attributes = data.dwFileAttributes;
    let is_dir = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    let is_hidden = attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0;
    let is_system = attributes & FILE_ATTRIBUTE_SYSTEM.0 != 0;
    let is_reparse = attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
    let is_readonly = attributes & 0x1 != 0;
    let size = ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64;
    let created = filetime_to_unix(data.ftCreationTime);
    let modified = filetime_to_unix(data.ftLastWriteTime);
    let accessed = filetime_to_unix(data.ftLastAccessTime);
    out.push(FsEntry {
        is_dotfile: name.starts_with('.'),
        path: dir.join(OsString::from(&name)),
        name,
        size: if is_dir { 0 } else { size },
        is_dir,
        is_hidden,
        is_system,
        is_reparse,
        is_readonly,
        attributes,
        created,
        modified,
        accessed,
    });
}

/// True for a drive root's own `$Recycle.Bin` folder (`C:\$Recycle.Bin`).
/// Explorer never surfaces it in drive listings, so Pane hides exactly that
/// one entry — a like-named folder anywhere deeper stays visible.
pub fn is_drive_recycle_bin(path: &Path, name: &str, is_dir: bool) -> bool {
    if !is_dir || !name.eq_ignore_ascii_case("$Recycle.Bin") {
        return false;
    }
    match path.parent() {
        // `C:\$Recycle.Bin`.parent() is the root `C:\`, whose own parent is None.
        Some(parent) => parent.parent().is_none() || parent == Path::new("\\"),
        None => false,
    }
}

/// Directory-only scan used by the navigation tree.
pub fn scan_subdirectories(dir: &Path) -> Result<Vec<FsEntry>, ScanError> {
    let mut entries = scan_directory(dir)?;
    entries.retain(|e| e.is_dir);
    entries.sort_by(|a, b| natural_name_cmp(&a.name, &b.name));
    Ok(entries)
}

/// Recursively finds entries whose names contain `needle` (case-insensitive).
///
/// The walk is depth-first, never follows reparse points, respects the active
/// hidden/system/dotfile visibility classes, and stops as soon as `cancel` is
/// set or `max_results` matches are found. Callers still apply `.paneignore`
/// rules to the returned entries.
pub fn search_recursive(
    root: &Path,
    needle: &str,
    cancel: &AtomicBool,
    filters: VisibilitySettings,
    max_results: usize,
) -> Vec<FsEntry> {
    let needle = needle.to_lowercase();
    if needle.is_empty() || max_results == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut scanned = 0usize;
    'walk: while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(entries) = scan_directory(&dir) else {
            continue;
        };
        for entry in entries {
            if is_drive_recycle_bin(&entry.path, &entry.name, entry.is_dir) {
                continue;
            }
            scanned += 1;
            if scanned > 250_000 || cancel.load(Ordering::Relaxed) {
                break 'walk;
            }
            if entry.name.to_lowercase().contains(needle.as_str()) {
                out.push(entry.clone());
                if out.len() >= max_results {
                    break 'walk;
                }
            }
            if entry.is_dir
                && !entry.is_reparse
                && (!entry.is_hidden || filters.show_hidden)
                && (!entry.is_system || filters.show_system)
                && (!entry.is_dotfile || filters.show_dotfiles)
            {
                stack.push(entry.path);
            }
        }
    }
    out
}

/// Case-insensitive natural ordering (`file2` before `file10`).
pub fn natural_name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ac), Some(bc)) => {
                if ac.is_ascii_digit() && bc.is_ascii_digit() {
                    let mut an = String::new();
                    while let Some(c) = ai.peek().copied().filter(|c| c.is_ascii_digit()) {
                        an.push(c);
                        ai.next();
                    }
                    let mut bn = String::new();
                    while let Some(c) = bi.peek().copied().filter(|c| c.is_ascii_digit()) {
                        bn.push(c);
                        bi.next();
                    }
                    let av = an.trim_start_matches('0');
                    let bv = bn.trim_start_matches('0');
                    let ord = av.len().cmp(&bv.len()).then_with(|| av.cmp(bv));
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                } else {
                    let ord = ac.to_lowercase().cmp(bc.to_lowercase());
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}

/// Identity of a directory for the size cache: volume serial + NTFS file id + mtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StableKey {
    pub volume_serial: u32,
    pub file_index: u64,
    pub mtime_ticks: u64,
}

/// Opens the directory for metadata only and reads its stable identity.
pub fn stable_key(path: &Path) -> Option<StableKey> {
    let wide = to_wide(&api_path(path));
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            HANDLE(std::ptr::null_mut()),
        )
    }
    .ok()?;

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let result = unsafe { GetFileInformationByHandle(handle, &mut info) };
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
    result.ok()?;

    let mtime_ticks = ((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
        | info.ftLastWriteTime.dwLowDateTime as u64;
    Some(StableKey {
        volume_serial: info.dwVolumeSerialNumber,
        file_index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        mtime_ticks,
    })
}

/// Best-effort short display name for a path (drive roots keep `C:\`).
pub fn display_name(path: &Path) -> String {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if !name.is_empty() {
            return name.to_string();
        }
    }
    path.to_string_lossy().to_string()
}

/// Reads a NUL-terminated wide buffer from a pointer into a String (for shell APIs).
pub fn read_wide_ptr(ptr: PWSTR) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.0.add(len) != 0 {
            len += 1;
            if len > 32767 {
                break;
            }
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_search_finds_nested_names() {
        let root = std::env::temp_dir().join(format!(
            "pane-search-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("alpha").join("deep")).unwrap();
        std::fs::create_dir_all(root.join("beta")).unwrap();
        std::fs::write(root.join("alpha").join("target.txt"), b"x").unwrap();
        std::fs::write(root.join("alpha").join("deep").join("Target Two.log"), b"x").unwrap();
        std::fs::write(root.join("beta").join("other.txt"), b"x").unwrap();
        std::fs::write(root.join("root-target.md"), b"x").unwrap();

        let cancel = AtomicBool::new(false);
        let hits = search_recursive(&root, "target", &cancel, VisibilitySettings::default(), 100);
        let mut names: Vec<&str> = hits.iter().map(|entry| entry.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["Target Two.log", "root-target.md", "target.txt"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn natural_sort_orders_numbers() {
        assert_eq!(
            natural_name_cmp("file2", "file10"),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            natural_name_cmp("File2", "file2"),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn scans_current_directory() {
        let entries = scan_directory(Path::new(".")).expect("scan");
        assert!(!entries.is_empty());
    }
}
