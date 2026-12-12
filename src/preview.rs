//! Right-details previews: first-4 KB text/code previews and asynchronous
//! shell thumbnails decoded from `IShellItemImageFactory`.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_ICONONLY,
    SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY,
};
use windows::core::PCWSTR;

pub const TEXT_PREVIEW_BYTES: usize = 4 * 1024;
pub const THUMBNAIL_WIDTH: i32 = 320;
pub const THUMBNAIL_HEIGHT: i32 = 240;
/// Small thumbnails used by the icon / tile / content view modes.
pub const GRID_THUMBNAIL_SIZE: i32 = 96;

const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "rs",
    "toml",
    "json",
    "md",
    "log",
    "ps1",
    "py",
    "paneignore",
    "js",
    "ts",
    "tsx",
    "jsx",
    "css",
    "html",
    "xml",
    "yaml",
    "yml",
    "ini",
    "cfg",
    "conf",
    "sh",
    "bat",
    "cmd",
    "c",
    "h",
    "cpp",
    "hpp",
    "cs",
    "go",
    "java",
    "kt",
    "lua",
    "sql",
    "csv",
    "gitignore",
    "editorconfig",
];

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "ico", "webp", "bmp", "gif", "tif", "tiff",
];

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mkv", "mov", "avi", "wmv", "webm", "mpg", "mpeg", "flv", "3gp",
];

#[derive(Debug)]
pub enum Preview {
    None,
    Text(String),
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Message(String),
}

/// Launchable / installable types whose *own* icon (embedded in the file,
/// exactly as Explorer shows it) should be fetched from the shell instead of
/// the generic artwork. `.lnk` resolves to its target's icon.
const SHELL_ICON_EXTENSIONS: &[&str] = &[
    "exe", "com", "scr", "msi", "msp", "lnk", "bat", "cmd", "jar",
];

pub fn is_shell_icon_path(path: &Path) -> bool {
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    SHELL_ICON_EXTENSIONS.contains(&extension.as_str())
}

/// Whether a path is an image or video that should receive a shell preview
/// thumbnail in the icon/tile/content view modes.
pub fn is_media_path(path: &Path) -> bool {
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    IMAGE_EXTENSIONS.contains(&extension.as_str()) || VIDEO_EXTENSIONS.contains(&extension.as_str())
}

/// Loads a preview for a selected path. Safe to call from a worker thread.
pub fn load(path: &Path, is_dir: bool) -> Preview {
    if is_dir {
        return Preview::None;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_dotfile = name.starts_with('.');

    if IMAGE_EXTENSIONS.contains(&extension.as_str())
        || VIDEO_EXTENSIONS.contains(&extension.as_str())
    {
        return match shell_thumbnail(path) {
            Some(preview) => preview,
            None => Preview::Message("No thumbnail is available for this media file.".into()),
        };
    }
    if is_shell_icon_path(path) {
        return match shell_icon_sized(path, THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT) {
            Some(preview @ Preview::Image { .. }) => preview,
            _ => Preview::Message("No icon is available for this program.".into()),
        };
    }
    if TEXT_EXTENSIONS.contains(&extension.as_str()) || (is_dotfile && extension.is_empty()) {
        return match read_text_preview(path) {
            Some(text) => Preview::Text(text),
            None => Preview::Message("This file could not be read as text.".into()),
        };
    }
    Preview::Message("No preview for this file type.".into())
}

fn read_text_preview(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut buffer = vec![0u8; TEXT_PREVIEW_BYTES];
    let read = file.read(&mut buffer).ok()?;
    buffer.truncate(read);
    if buffer.is_empty() {
        return Some("(empty file)".into());
    }
    let nul = buffer.iter().filter(|byte| **byte == 0).count();
    if nul * 4 > buffer.len() {
        return None;
    }
    let mut text = String::from_utf8_lossy(&buffer).replace('\r', "");
    if read == TEXT_PREVIEW_BYTES {
        text.push_str("\n\n… (preview truncated at 4 KB)");
    }
    Some(text)
}

fn shell_thumbnail(path: &Path) -> Option<Preview> {
    shell_thumbnail_sized(path, THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT)
}

/// Loads a small shell thumbnail for a grid card. Returns straight RGBA bytes.
pub fn load_grid_thumbnail(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    match shell_thumbnail_sized(path, GRID_THUMBNAIL_SIZE, GRID_THUMBNAIL_SIZE)? {
        Preview::Image {
            width,
            height,
            rgba,
        } => Some((width, height, rgba)),
        _ => None,
    }
}

/// Loads the file's own shell icon (128px, transparent background) for
/// executables and similar launchables, the way Explorer renders them.
/// Returns straight RGBA bytes, or `None` when the shell has no icon.
pub fn load_shell_icon(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    match shell_icon_sized(path, 128, 128)? {
        Preview::Image {
            width,
            height,
            rgba,
        } => Some((width, height, rgba)),
        _ => None,
    }
}

fn shell_thumbnail_sized(path: &Path, width: i32, height: i32) -> Option<Preview> {
    shell_image(path, width, height, false)
}

fn shell_icon_sized(path: &Path, width: i32, height: i32) -> Option<Preview> {
    shell_image(path, width, height, true)
}

fn shell_image(path: &Path, width: i32, height: i32, icon_only: bool) -> Option<Preview> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let com_initialized = com.is_ok();
        let result = shell_thumbnail_inner(path, width, height, icon_only);
        if com_initialized {
            CoUninitialize();
        }
        result
    }
}

unsafe fn shell_thumbnail_inner(path: &Path, cx: i32, cy: i32, icon_only: bool) -> Option<Preview> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
    // ICONONLY (never THUMBNAILONLY) returns the file's embedded icon with a
    // transparent background; THUMBNAILONLY returns the cached Explorer
    // thumbnail and must never be combined with it.
    let flags = if icon_only {
        SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_ICONONLY.0)
    } else {
        SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_THUMBNAILONLY.0)
    };
    let bitmap = unsafe { factory.GetImage(SIZE { cx, cy }, flags) }.ok()?;

    let mut info = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            bitmap,
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut info as *mut _ as *mut std::ffi::c_void),
        )
    };
    if got == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 {
        let _ = unsafe { DeleteObject(bitmap) };
        return None;
    }
    let width = info.bmWidth as u32;
    let height = info.bmHeight.unsigned_abs();
    let mut pixels = vec![0u8; width as usize * height as usize * 4];

    let mut bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0 as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    let hdc = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            hdc,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr() as *mut std::ffi::c_void),
            &mut bitmap_info,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = ReleaseDC(None, hdc);
        let _ = DeleteObject(bitmap);
    }
    if lines == 0 {
        return None;
    }

    // Shell bitmaps are 32-bpp BGRA; alpha is usually premultiplied. Detect the
    // rare straight-alpha case by checking whether fully transparent pixels
    // still carry colour, then normalise to straight RGBA for Slint.
    let alpha_used = pixels.chunks_exact(4).any(|pixel| pixel[3] != 0);
    let mut transparent_rgb = 0usize;
    for pixel in pixels.chunks_exact(4) {
        if pixel[3] == 0 && (pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0) {
            transparent_rgb += 1;
        }
    }
    let premultiplied = alpha_used && transparent_rgb < (width * height / 8) as usize;

    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2); // BGRA -> RGBA
        let alpha = pixel[3];
        if !alpha_used {
            pixel[3] = 255;
        } else if premultiplied && alpha > 0 && alpha < 255 {
            let scale = 255.0 / alpha as f32;
            pixel[0] = ((pixel[0] as f32) * scale).min(255.0) as u8;
            pixel[1] = ((pixel[1] as f32) * scale).min(255.0) as u8;
            pixel[2] = ((pixel[2] as f32) * scale).min(255.0) as u8;
        }
    }

    Some(Preview::Image {
        width,
        height,
        rgba: pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_preview_reads_source() {
        let preview = load(Path::new("Cargo.toml"), false);
        match preview {
            Preview::Text(text) => assert!(text.contains("name = \"pane\"")),
            other => panic!("expected text preview, got {other:?}"),
        }
    }

    #[test]
    fn shell_icon_loads_for_current_exe() {
        assert!(is_shell_icon_path(Path::new("setup.exe")));
        assert!(is_shell_icon_path(Path::new("driver.MSI")));
        assert!(!is_shell_icon_path(Path::new("notes.txt")));
        let exe = std::env::current_exe().expect("current exe");
        let icon = load_shell_icon(&exe).expect("shell should return an icon for an exe");
        assert!(icon.0 > 0 && icon.1 > 0 && !icon.2.is_empty());
    }

    #[test]
    fn folders_have_no_preview() {
        assert!(matches!(load(Path::new("."), true), Preview::None));
    }
}
