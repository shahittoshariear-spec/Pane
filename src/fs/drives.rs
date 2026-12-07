//! Logical drive enumeration (capacity + labels) and quick-access known folders.

use std::path::PathBuf;

use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR, PWSTR};

use super::scanner::{from_wide_null, read_wide_ptr, wide_string};

pub const DRIVE_REMOVABLE: u32 = 2;
pub const DRIVE_FIXED: u32 = 3;
pub const DRIVE_REMOTE: u32 = 4;
pub const DRIVE_CDROM: u32 = 5;
pub const DRIVE_RAMDISK: u32 = 6;

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub letter: char,
    pub path: PathBuf,
    pub label: String,
    pub filesystem: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub drive_type: u32,
}

impl DriveInfo {
    pub fn kind_label(&self) -> &'static str {
        match self.drive_type {
            DRIVE_REMOVABLE => "Removable",
            DRIVE_FIXED => "Fixed",
            DRIVE_REMOTE => "Network",
            DRIVE_CDROM => "Optical",
            DRIVE_RAMDISK => "RAM disk",
            _ => "Drive",
        }
    }

    pub fn used_fraction(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.total_bytes.saturating_sub(self.free_bytes)) as f64 / self.total_bytes as f64
        }
    }
}

fn read_volume_info(root: &str) -> (String, String) {
    let wide = wide_string(root);
    let mut label = [0u16; 261];
    let mut fs_name = [0u16; 64];
    let mut serial = 0u32;
    let mut max_component = 0u32;
    let mut flags = 0u32;
    let result = unsafe {
        GetVolumeInformationW(
            PCWSTR(wide.as_ptr()),
            Some(&mut label),
            Some(&mut serial),
            Some(&mut max_component),
            Some(&mut flags),
            Some(&mut fs_name),
        )
    };
    if result.is_ok() {
        (from_wide_null(&label), from_wide_null(&fs_name))
    } else {
        (String::new(), String::new())
    }
}

pub fn enumerate_drives() -> Vec<DriveInfo> {
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide = wide_string(&root);
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if drive_type <= 1 {
            continue;
        }

        let mut free_to_caller = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_to_caller),
                Some(&mut total),
                Some(&mut free),
            )
        };
        let (total_bytes, free_bytes) = if ok.is_ok() { (total, free) } else { (0, 0) };
        let (label, filesystem) = read_volume_info(&root);
        drives.push(DriveInfo {
            letter,
            path: PathBuf::from(&root),
            label: if label.is_empty() {
                "Local Disk".to_string()
            } else {
                label
            },
            filesystem,
            total_bytes,
            free_bytes,
            drive_type,
        });
    }
    drives.sort_by_key(|d| {
        let priority = match d.drive_type {
            DRIVE_FIXED => 0,
            DRIVE_REMOTE => 1,
            DRIVE_REMOVABLE => 2,
            DRIVE_CDROM => 3,
            _ => 4,
        };
        (priority, d.letter)
    });
    drives
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let ptr: PWSTR = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = read_wide_ptr(ptr);
    unsafe { CoTaskMemFree(Some(ptr.0 as *const std::ffi::c_void)) };
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

#[derive(Clone, Debug)]
pub struct QuickAccess {
    pub label: &'static str,
    pub path: PathBuf,
}

pub fn quick_access() -> Vec<QuickAccess> {
    let mut items = Vec::new();
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    if let Some(home) = &home {
        items.push(QuickAccess {
            label: "Home",
            path: home.clone(),
        });
    }
    let known: [(&'static str, &GUID); 6] = [
        ("Desktop", &FOLDERID_Desktop),
        ("Downloads", &FOLDERID_Downloads),
        ("Documents", &FOLDERID_Documents),
        ("Pictures", &FOLDERID_Pictures),
        ("Music", &FOLDERID_Music),
        ("Videos", &FOLDERID_Videos),
    ];
    for (label, id) in known {
        if let Some(path) = known_folder(id) {
            items.push(QuickAccess { label, path });
        }
    }
    items
}

/// Resolves one of Explorer's standard "Send to" destinations.
pub fn send_to_folder(which: &str) -> Option<PathBuf> {
    match which {
        "desktop" => known_folder(&FOLDERID_Desktop),
        "documents" => known_folder(&FOLDERID_Documents),
        "downloads" => known_folder(&FOLDERID_Downloads),
        "pictures" => known_folder(&FOLDERID_Pictures),
        "music" => known_folder(&FOLDERID_Music),
        "videos" => known_folder(&FOLDERID_Videos),
        _ => None,
    }
}
