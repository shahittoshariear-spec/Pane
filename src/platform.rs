//! Native Windows integration: HWND discovery, DWM theming, taskbar icon and
//! window commands for the frameless Slint window.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use windows::Win32::Foundation::{
    BOOL, CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, GlobalFree, HANDLE,
    HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SetLastError, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW, HALFTONE,
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::DataExchange::{
    COPYDATASTRUCT, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, GetCurrentProcessId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    DROPFILES, DefSubclassProc, DragQueryFileW, HDROP, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, FindWindowW, GWL_STYLE, GetClassNameW, GetClientRect, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    ICON_BIG, ICON_SMALL, IMAGE_ICON, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    LR_DEFAULTSIZE, LR_LOADFROMFILE, LoadImageW, MINMAXINFO, PostMessageW, SM_CXSCREEN,
    SM_CYSCREEN, SMTO_ABORTIFHUNG, SMTO_BLOCK, SPI_GETCLIENTAREAANIMATION, SPI_GETDESKWALLPAPER,
    SW_MAXIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWMINIMIZED, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SendMessageTimeoutW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, SystemParametersInfoW, WINDOWPLACEMENT, WM_CLOSE, WM_COPYDATA, WM_DPICHANGED,
    WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_NCCALCSIZE, WM_NCHITTEST, WM_SETICON, WM_SIZE,
    WS_CAPTION, WS_SYSMENU,
};

use windows::core::{PCSTR, PCWSTR};

use crate::fs::scanner::to_wide;

const DWMWA_USE_IMMERSIVE_DARK_MODE: i32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: i32 = 33;
const DWMWA_BORDER_COLOR: i32 = 34;
const DWMWA_SYSTEMBACKDROP_TYPE: i32 = 38;
const DWMWA_MICA_EFFECT: i32 = 1029;
const DWMWA_TRANSITIONS_FORCEDISABLED: i32 = 3;
const DWMWA_NCRENDERING_POLICY: i32 = 2;
// COLORREF sentinels accepted by DWMWA_BORDER_COLOR.
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

const FORWARD_MAGIC: usize = 0x5041_4E45; // "PANE"
const FORWARD_SUBCLASS_ID: usize = 0x5041_4E45;

static FORWARD_SENDER: OnceLock<Sender<Option<PathBuf>>> = OnceLock::new();

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: i32,
    data: *mut c_void,
    size: usize,
}

/// Opt the process into Per-Monitor V2 DPI awareness before any HWND exists.
/// This must run before Slint/winit creates the window so logical pixels scale
/// cleanly at 100%, 125%, 150%, 175%, and 200%.
pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Whether Windows-wide client-area animations are enabled in Settings.
pub fn system_animations_enabled() -> bool {
    unsafe {
        let mut enabled = BOOL(0);
        let result = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut _ as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if result.is_ok() {
            enabled.as_bool()
        } else {
            true
        }
    }
}

/// Last icon handle installed by [`set_window_icon`], released on the next swap.
static CURRENT_ICON: AtomicIsize = AtomicIsize::new(0);

/// Finds this process's largest winit frame, skipping helper windows.
fn find_process_window() -> Option<HWND> {
    unsafe {
        let mut found: Option<(HWND, i64)> = None;
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(enum_window_proc),
            LPARAM(&mut found as *mut _ as isize),
        );
        found.map(|(hwnd, _)| hwnd)
    }
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let out = &mut *(lparam.0 as *mut Option<(HWND, i64)>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != GetCurrentProcessId() {
            return BOOL(1);
        }

        // The Slint title is the most reliable marker; the winit class name is
        // only used as a fallback for the brief pre-title window.
        let mut title = [0u16; 96];
        let length = GetWindowTextW(hwnd, &mut title);
        let title = String::from_utf16_lossy(&title[..length.max(0) as usize]);
        let title_matches = title.trim().eq_ignore_ascii_case("pane");

        let mut class = [0u16; 64];
        let length = GetClassNameW(hwnd, &mut class);
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        if !title_matches && class != "Window Class" {
            return BOOL(1);
        }

        // A minimized (or hidden) main frame must remain discoverable: the
        // startup reveal and forwarding listener rely on this lookup.
        // GetWindowRect reports minimized windows at (-32000, -32000), so use
        // the normal placement instead.
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let (width, height) = if GetWindowPlacement(hwnd, &mut placement).is_ok() {
            let rect = placement.rcNormalPosition;
            (
                (rect.right - rect.left) as i64,
                (rect.bottom - rect.top) as i64,
            )
        } else {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }
            (
                (rect.right - rect.left) as i64,
                (rect.bottom - rect.top) as i64,
            )
        };

        // Skip tiny helper/popup windows. Hidden and minimized frames stay
        // eligible, and the largest matching frame wins even when a popup
        // happens to share the "Pane" title.
        if width < 200 || height < 200 {
            return BOOL(1);
        }
        let area = width * height;
        // Titled frames rank above class-only fallbacks, then by area.
        let score = if title_matches {
            area.saturating_add(1_000_000_000)
        } else {
            area
        };
        if out.map(|(_, best)| score > best).unwrap_or(true) {
            *out = Some((hwnd, score));
        }
        BOOL(1)
    }
}

/// Current main frame for this process, if one exists.
pub fn main_hwnd() -> Option<HWND> {
    find_process_window()
}

/// Cheap validity check used by the UI pump so it does not enumerate every
/// top-level window just to refresh the maximize button state.
pub fn is_window(hwnd: Option<HWND>) -> bool {
    hwnd.is_some_and(|hwnd| unsafe { IsWindow(hwnd).as_bool() })
}

/// Applies dark-mode titlebar, rounded corners and the Windows 11 Acrylic
/// ("transient window") backdrop, with graceful Mica / Windows 10 fallbacks.
pub fn apply_theme(hwnd: Option<HWND>, dark: bool) {
    let Some(hwnd) = hwnd else {
        return;
    };
    enforce_frameless(hwnd);
    unsafe {
        apply_window_corners(hwnd);
        suppress_window_border(hwnd);
        apply_obsidian_glass(hwnd, dark);
        // Let Windows play its native scale-up + fade-in window reveal.
        let transitions_disabled: i32 = 0; // FALSE
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_TRANSITIONS_FORCEDISABLED),
            &transitions_disabled as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Removes the native Windows caption from the frameless window.
///
/// Winit keeps `WS_CAPTION`/`WS_SYSMENU` alive for Aero Snap and only overrides
/// the non-client area in `WM_NCCALCSIZE`. When the window is maximized or
/// restored, DWM can start painting its own minimize/maximize/close glyphs
/// behind Pane's custom caption buttons. Disabling non-client rendering and
/// stripping the caption bits keeps the titlebar visually frameless.
pub fn enforce_frameless(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let stripped = style & !((WS_CAPTION.0 | WS_SYSMENU.0) as isize);
        // Do NOT force `WS_POPUP`: winit's frameless windows keep the overlapped
        // frame styles so maximized windows clamp to the monitor work area
        // (taskbar stays visible) and Aero Snap keeps working.
        let frameless = stripped;
        if frameless != style {
            // Disabling NC rendering is only needed when the caption bits are
            // being stripped. Re-applying it on every pump tick made DWM
            // re-evaluate the frame during live resizes, which could leave the
            // client size stale and clip the scene.
            set_nc_rendering_disabled(hwnd);
            SetWindowLongPtrW(hwnd, GWL_STYLE, frameless);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            // Re-assert after any frame change; DWM can reintroduce its square
            // 1px border when the window style or size is rewritten.
            apply_window_corners(hwnd);
            suppress_window_border(hwnd);
        }
    }
}

/// Disables DWM non-client rendering so winit cannot paint native caption
/// glyphs behind Pane's custom caption buttons.
fn set_nc_rendering_disabled(hwnd: HWND) {
    let disabled: i32 = 2; // DWMNCRP_DISABLED
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_NCRENDERING_POLICY),
            &disabled as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Re-delivers the current client size to winit.
///
/// A native `SC_SIZE` drag runs a modal loop that can swallow `WM_SIZE`
/// messages. When that happens winit keeps the pre-drag inner size: the scene
/// renders cut off and Slint's resize hit zones no longer match the real
/// frame. Posting the true client size after the drag cures both.
pub fn sync_client_size(hwnd: Option<HWND>) {
    let Some(hwnd) = hwnd else {
        return;
    };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return;
        }
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect).is_err() {
            return;
        }
        let width = (rect.right - rect.left).max(0);
        let height = (rect.bottom - rect.top).max(0);
        if width == 0 || height == 0 {
            return;
        }
        // Only re-deliver when the client size actually changed; the periodic
        // pump calls this as a safety net after live resizes.
        static LAST_CLIENT_SIZE: AtomicU64 = AtomicU64::new(0);
        let packed64 = ((width as u64) << 32) | height as u64;
        if LAST_CLIENT_SIZE.swap(packed64, Ordering::Relaxed) == packed64 {
            return;
        }
        let packed = ((height as usize) << 16) | (width as usize & 0xFFFF);
        let _ = PostMessageW(
            hwnd,
            WM_SIZE,
            WPARAM(0), // SIZE_RESTORED
            LPARAM(packed as isize),
        );
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Matches Explorer's silhouette: rounded while windowed or snapped, square
/// while maximized (touch and snap layouts expect the full work area).
///
/// Windows resets this preference on some size/DPI transitions, so callers
/// re-assert it after frame changes instead of setting it once.
fn apply_window_corners(hwnd: HWND) {
    let maximized = unsafe { IsZoomed(hwnd).as_bool() };
    let preference: i32 = if maximized {
        1 // DWMWCP_DONOTROUND
    } else {
        2 // DWMWCP_ROUND
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_WINDOW_CORNER_PREFERENCE),
            &preference as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Hides the 1px DWM window border.
///
/// DWM draws its border along the rectangular window frame, not along the
/// rounded `DWMWA_WINDOW_CORNER_PREFERENCE` clip. With `resize-border-width`
/// and `no-frame`, that border reads as stray square outlines over Pane's
/// rounded glass corners and as a gray rim above the titlebar. Disabling the
/// border lets the rounded acrylic edge be the only visible window boundary.
/// `DWMWA_COLOR_NONE` is ignored gracefully on older Windows builds.
fn suppress_window_border(hwnd: HWND) {
    unsafe {
        let none = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_BORDER_COLOR),
            &none as *const _ as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Applies the Obsidian Dark frosted-glass backdrop to the frameless window.
///
/// This is deliberately split from `apply_theme` so the same routine can be
/// re-run whenever the moon/sun toggle changes the theme. Windows 11 22H2+
/// receives the real-time Acrylic backdrop (`DWMSBT_TRANSIENTWINDOW`); older
/// builds fall back to Mica and finally to the Windows 10 composition accent.
/// The winit swapchain is created transparent in `main::translucent_selector`,
/// so the DWM blur actually shows through the low-alpha obsidian layers.
pub fn apply_obsidian_glass(hwnd: HWND, dark_mode: bool) {
    unsafe {
        let dark_value: i32 = i32::from(dark_mode);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_USE_IMMERSIVE_DARK_MODE),
            &dark_value as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        // Extend the DWM frame across the whole client area so the acrylic
        // backdrop is allowed to show through every glass layer.
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        // Windows 11 22H2+: DWMSBT_TRANSIENTWINDOW = real-time Acrylic blur.
        // Fall back to Mica (2), the legacy Mica attribute (1029), then the
        // Windows 10 SetWindowCompositionAttribute acrylic accent.
        if !set_backdrop(hwnd, 3) && !set_backdrop(hwnd, 2) && !set_legacy_mica(hwnd) {
            apply_accent_acrylic(hwnd, dark_mode);
        }
    }
}

/// Sets `DWMWA_SYSTEMBACKDROP_TYPE`, returning whether Windows accepted it.
fn set_backdrop(hwnd: HWND, kind: i32) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_SYSTEMBACKDROP_TYPE),
            &kind as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
    }
}

/// Windows 11 21H2 exposed Mica through an undocumented attribute.
fn set_legacy_mica(hwnd: HWND) -> bool {
    let enabled: i32 = 1;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_MICA_EFFECT),
            &enabled as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
    }
}

/// Windows 10 acrylic blur (`SetWindowCompositionAttribute`).
fn apply_accent_acrylic(hwnd: HWND, dark: bool) {
    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> BOOL;

    unsafe {
        let user32_name = to_wide(Path::new("user32.dll"));
        let Ok(user32) = GetModuleHandleW(PCWSTR(user32_name.as_ptr())) else {
            return;
        };
        let Some(proc) = GetProcAddress(user32, PCSTR(b"SetWindowCompositionAttribute\0".as_ptr()))
        else {
            return;
        };
        let set_composition: SetWindowCompositionAttributeFn = std::mem::transmute(proc);

        // GradientColor is AABBGGRR (alpha, blue, green, red).
        let gradient = if dark { 0xCC1B100B } else { 0xCCFBF4EE };
        for accent_state in [4, 3] {
            // ACCENT_ENABLE_ACRYLICBLURBEHIND, then ACCENT_ENABLE_BLURBEHIND.
            let mut policy = AccentPolicy {
                accent_state,
                accent_flags: 2,
                gradient_color: gradient,
                animation_id: 0,
            };
            let mut data = WindowCompositionAttributeData {
                attribute: 19, // WCA_ACCENT_POLICY
                data: &mut policy as *mut _ as *mut c_void,
                size: std::mem::size_of::<AccentPolicy>(),
            };
            if set_composition(hwnd, &mut data).as_bool() {
                break;
            }
        }
    }
}

/// Loads the current Windows wallpaper and returns a small, heavily blurred
/// color map. Falls back to `None` for solid-color wallpapers or unreadable
/// files, leaving the desktop-capture fallback in charge.
pub fn capture_wallpaper_backdrop() -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut path = vec![0u16; 520];
        let result = SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            path.len() as u32,
            Some(path.as_mut_ptr() as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if result.is_err() {
            return None;
        }
        let length = path.iter().position(|&value| value == 0)?;
        if length == 0 {
            return None;
        }
        let path = PathBuf::from(String::from_utf16_lossy(&path[..length]));
        let reader = image::ImageReader::open(&path).ok()?;
        let decoded = reader.with_guessed_format().ok()?.decode().ok()?;
        let (source_width, source_height) = (decoded.width(), decoded.height());
        if source_width == 0 || source_height == 0 {
            return None;
        }
        // Focus on the central wallpaper composition; the outer edges are often
        // dark and flatten the glass into charcoal.
        let crop_width = (source_width as f32 * 0.72).round() as u32;
        let crop_height = (source_height as f32 * 0.72).round() as u32;
        let crop_x = (source_width - crop_width) / 2;
        let crop_y = (source_height - crop_height) / 2;
        let cropped = decoded.crop_imm(crop_x, crop_y, crop_width, crop_height);
        let target_width = 192u32;
        let target_height = ((target_width as f32 * crop_height as f32 / crop_width as f32).round()
            as u32)
            .clamp(64, 320);
        let resized = image::imageops::resize(
            &cropped.to_rgba8(),
            target_width,
            target_height,
            image::imageops::FilterType::Triangle,
        );
        let rgba = soften_rgba(resized.as_raw(), target_width, target_height, 7, 3);
        Some((target_width, target_height, rgba))
    }
}

/// Splits RGBA into RGB channels, blurs each independently, and recombines
/// them. The color is retained so the frosted layer reads as blurred vibrancy
/// rather than a gray tint.
fn soften_rgba(pixels: &[u8], width: u32, height: u32, radius: usize, passes: usize) -> Vec<u8> {
    let pixel_count = (width * height) as usize;
    let mut channels = [
        vec![0u8; pixel_count],
        vec![0u8; pixel_count],
        vec![0u8; pixel_count],
    ];
    for (index, pixel) in pixels.chunks_exact(4).enumerate() {
        channels[0][index] = pixel[0];
        channels[1][index] = pixel[1];
        channels[2][index] = pixel[2];
    }
    for channel in &mut channels {
        blur_channel(channel, width as usize, height as usize, radius, passes);
    }

    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for index in 0..pixel_count {
        rgba.extend_from_slice(&[
            channels[0][index],
            channels[1][index],
            channels[2][index],
            255,
        ]);
    }
    rgba
}

/// Captures the primary display and returns a small, softly blurred color map
/// used as the in-scene frosted-glass fallback when the wallpaper cannot be
/// decoded. Must run before the Pane window is shown.
pub fn capture_desktop_backdrop() -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let screen = GetDC(HWND::default());
        if screen.is_invalid() {
            return None;
        }
        let screen_width = GetSystemMetrics(SM_CXSCREEN).max(1);
        let screen_height = GetSystemMetrics(SM_CYSCREEN).max(1);
        // A deliberately small capture is then stretched over the window; the
        // combination of downscale + separable blur gives a much softer pane of
        // frosted glass and avoids retaining recognizable desktop detail.
        let target_width = 192i32;
        let target_height = ((target_width as f32 * screen_height as f32 / screen_width as f32)
            .round() as i32)
            .clamp(64, 320);

        let memory_dc = CreateCompatibleDC(screen);
        if memory_dc.is_invalid() {
            ReleaseDC(HWND::default(), screen);
            return None;
        }
        let bitmap = CreateCompatibleBitmap(screen, target_width, target_height);
        if bitmap.is_invalid() {
            let _ = DeleteDC(memory_dc);
            ReleaseDC(HWND::default(), screen);
            return None;
        }
        let previous = SelectObject(memory_dc, bitmap);

        let _ = SetStretchBltMode(memory_dc, HALFTONE);
        let copied = StretchBlt(
            memory_dc,
            0,
            0,
            target_width,
            target_height,
            screen,
            0,
            0,
            screen_width,
            screen_height,
            SRCCOPY,
        )
        .as_bool();
        if !copied {
            SelectObject(memory_dc, previous);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(memory_dc);
            ReleaseDC(HWND::default(), screen);
            return None;
        }

        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: target_width,
            biHeight: -target_height, // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut pixels = vec![0u8; (target_width * target_height * 4) as usize];
        // Win32 requires the bitmap to be deselected from the DC before
        // GetDIBits; leaving it selected can fail on some drivers.
        SelectObject(memory_dc, previous);
        let lines = GetDIBits(
            memory_dc,
            bitmap,
            0,
            target_height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );

        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(memory_dc);
        ReleaseDC(HWND::default(), screen);

        if lines == 0 {
            return None;
        }

        // Convert GDI's BGRA pixels into a soft color backdrop. Blurring each
        // RGB channel preserves the wallpaper hue instead of collapsing it
        // into a blue-gray luma wash.
        let mut source = Vec::with_capacity(pixels.len());
        for pixel in pixels.chunks_exact(4) {
            source.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
        let rgba = soften_rgba(&source, target_width as u32, target_height as u32, 10, 4);
        Some((target_width as u32, target_height as u32, rgba))
    }
}

/// Separable box blur for each backdrop color channel.
fn blur_channel(data: &mut [u8], width: usize, height: usize, radius: usize, passes: usize) {
    if width == 0 || height == 0 || radius == 0 || passes == 0 {
        return;
    }
    let mut scratch = vec![0u8; data.len()];
    let radius = radius as isize;
    for _ in 0..passes {
        for y in 0..height {
            for x in 0..width {
                let mut sum = 0u32;
                let mut count = 0u32;
                for dx in -radius..=radius {
                    let sx = (x as isize + dx).clamp(0, width as isize - 1) as usize;
                    sum += data[y * width + sx] as u32;
                    count += 1;
                }
                scratch[y * width + x] = (sum / count) as u8;
            }
        }
        for y in 0..height {
            for x in 0..width {
                let mut sum = 0u32;
                let mut count = 0u32;
                for dy in -radius..=radius {
                    let sy = (y as isize + dy).clamp(0, height as isize - 1) as usize;
                    sum += scratch[sy * width + x] as u32;
                    count += 1;
                }
                data[y * width + x] = (sum / count) as u8;
            }
        }
    }
}

/// Swaps the executable/taskbar icon between the light and obsidian glass icons.
pub fn set_window_icon(hwnd: Option<HWND>, dark: bool) {
    let Some(hwnd) = hwnd else {
        return;
    };
    let (file_name, resource_id) = if dark {
        ("Pane-Glass-Folder-Obsidian.ico", 1usize)
    } else {
        ("Pane-Glass-Folder.ico", 2usize)
    };

    let mut icon: Option<HANDLE> = None;
    if let Ok(module) = unsafe { GetModuleHandleW(None) } {
        let module = HINSTANCE(module.0);
        if let Ok(loaded) = unsafe {
            LoadImageW(
                module,
                PCWSTR(resource_id as *const u16),
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE,
            )
        } {
            icon = Some(loaded);
        }
    }

    if icon.is_none() {
        for base in icon_dirs() {
            let candidate = base.join("assets").join("ico").join(file_name);
            if !candidate.is_file() {
                continue;
            }
            let wide = to_wide(&candidate);
            if let Ok(loaded) = unsafe {
                LoadImageW(
                    HINSTANCE(std::ptr::null_mut()),
                    PCWSTR(wide.as_ptr()),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                )
            } {
                icon = Some(loaded);
                break;
            }
        }
    }

    if let Some(icon) = icon {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                windows::Win32::Foundation::WPARAM(ICON_BIG as usize),
                windows::Win32::Foundation::LPARAM(icon.0 as isize),
            );
            SendMessageW(
                hwnd,
                WM_SETICON,
                windows::Win32::Foundation::WPARAM(ICON_SMALL as usize),
                windows::Win32::Foundation::LPARAM(icon.0 as isize),
            );
        }
        let previous = CURRENT_ICON.swap(icon.0 as isize, Ordering::Relaxed);
        if previous != 0 {
            destroy_icon(HANDLE(previous as *mut c_void));
        }
    }
}

fn icon_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
            if let Some(grand) = parent.parent() {
                dirs.push(grand.to_path_buf());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd);
    }
    dirs
}

/// Brings the main window to the foreground on the very first launch.
pub fn reveal(hwnd: Option<HWND>, activate: bool) {
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if activate {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

/// Restores and focuses a window that is already running (second instance).
pub fn focus(hwnd: Option<HWND>) {
    if let Some(hwnd) = hwnd {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn is_maximized(hwnd: Option<HWND>) -> bool {
    hwnd.is_some_and(|hwnd| unsafe { IsZoomed(hwnd).as_bool() })
}

/// Native window rectangle plus zoom/iconic state, for geometry persistence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    pub iconic: bool,
}

pub fn window_geometry(hwnd: Option<HWND>) -> Option<WindowGeometry> {
    let hwnd = hwnd?;
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        Some(WindowGeometry {
            x: rect.left,
            y: rect.top,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
            maximized: IsZoomed(hwnd).as_bool(),
            iconic: IsIconic(hwnd).as_bool(),
        })
    }
}

/// Restores a previously saved window rectangle (physical pixels). Sizes
/// below a sane floor are ignored so a corrupt setting can never strand
/// Pane as an unusable sliver.
pub fn apply_window_geometry(
    hwnd: Option<HWND>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    maximized: bool,
) {
    let Some(hwnd) = hwnd else {
        return;
    };
    if width < 480 || height < 360 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        if maximized {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
}

/// True when the saved titlebar strip lands on a connected monitor.
/// A window saved on a now-disconnected display must fall back to the
/// default placement instead of opening off-screen.
pub fn geometry_on_visible_monitor(x: i32, y: i32, width: i32, height: i32) -> bool {
    if width <= 0 || height <= 0 {
        return false;
    }
    for probe_x in [x + 40, x + width - 40, x + width / 2] {
        let monitor = unsafe {
            MonitorFromPoint(
                POINT {
                    x: probe_x,
                    y: y + 12,
                },
                MONITOR_DEFAULTTONULL,
            )
        };
        if !monitor.0.is_null() {
            return true;
        }
    }
    false
}

/// Claim the per-session single-instance mutex. Returns `Some(receiver)` when
/// this process is the first instance; `None` means Pane is already running.
pub fn acquire_single_instance() -> Option<Receiver<Option<PathBuf>>> {
    // Keep the version in the mutex name: a stale, hidden instance from an older
    // build must never swallow a fresh launch and make it look like Pane opened
    // in the taskbar and immediately quit.
    let name = to_wide(Path::new("Local\\Pane.SingleInstance.v5"));
    unsafe {
        // CreateMutexW only sets ERROR_ALREADY_EXISTS when the object already
        // exists, but the thread's last error can be stale. Clear it first.
        SetLastError(ERROR_SUCCESS);
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    None
                } else {
                    // HANDLE is a plain Copy value without Drop; leaving it open
                    // keeps the single-instance mutex alive for this process.
                    let _ = handle;
                    let (tx, rx) = unbounded();
                    let _ = FORWARD_SENDER.set(tx);
                    Some(rx)
                }
            }
            Err(_) => {
                // If Windows refuses the mutex, keep working instead of failing
                // to start at all.
                let (tx, rx) = unbounded();
                let _ = FORWARD_SENDER.set(tx);
                Some(rx)
            }
        }
    }
}

/// Creates a fresh forwarding channel when a second instance could not locate
/// the running window. Keeps the new UI reachable by later launches.
pub fn subscribe_forwarding() -> Receiver<Option<PathBuf>> {
    let (tx, rx) = unbounded();
    let _ = FORWARD_SENDER.set(tx);
    rx
}

/// Forwards command-line paths to the already-running Pane window via
/// `WM_COPYDATA`, then raises it. Returns false when no window was found.
pub fn forward_to_running(paths: &[PathBuf]) -> bool {
    let mut target = None;
    for _ in 0..50 {
        target = find_existing_pane_window();
        if target.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let Some(hwnd) = target else {
        return false;
    };

    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
    // Never block forever on a hung older instance. If the target does not
    // answer, start a normal window instead of vanishing into the taskbar.
    let delivered = if paths.is_empty() {
        send_forward(hwnd, None)
    } else {
        paths.iter().all(|path| send_forward(hwnd, Some(path)))
    };
    if !delivered {
        return false;
    }
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

fn send_forward(hwnd: HWND, path: Option<&Path>) -> bool {
    let wide: Vec<u16> = match path {
        Some(path) => path.as_os_str().encode_wide().chain(Some(0)).collect(),
        None => Vec::new(),
    };
    let data = COPYDATASTRUCT {
        dwData: FORWARD_MAGIC,
        cbData: (wide.len() * std::mem::size_of::<u16>()) as u32,
        lpData: if wide.is_empty() {
            std::ptr::null_mut()
        } else {
            wide.as_ptr() as *mut c_void
        },
    };
    unsafe {
        let mut result = 0usize;
        let delivered = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            750,
            Some(&mut result),
        );
        delivered.0 != 0
    }
}

fn find_existing_pane_window() -> Option<HWND> {
    unsafe {
        let mut found: Option<HWND> = None;
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(find_pane_window_proc),
            LPARAM(&mut found as *mut _ as isize),
        );
        if found.is_some() {
            return found;
        }
        let title = to_wide(Path::new("Pane"));
        FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr()))
            .ok()
            .filter(|hwnd| !hwnd.is_invalid())
    }
}

unsafe extern "system" fn find_pane_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let mut title = [0u16; 96];
        let length = GetWindowTextW(hwnd, &mut title);
        let title = String::from_utf16_lossy(&title[..length.max(0) as usize]);
        if !title.trim().eq_ignore_ascii_case("pane") {
            return BOOL(1);
        }
        let out = &mut *(lparam.0 as *mut Option<HWND>);
        *out = Some(hwnd);
        BOOL(0)
    }
}

/// Installs the WM_COPYDATA listener used to accept paths from a second
/// instance. Must be called from the UI thread that owns the HWND.
pub fn install_single_instance_forwarder(hwnd: Option<HWND>) -> bool {
    let Some(hwnd) = hwnd else {
        return false;
    };
    unsafe {
        SetWindowSubclass(hwnd, Some(forward_subclass_proc), FORWARD_SUBCLASS_ID, 0).as_bool()
    }
}

unsafe extern "system" fn forward_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCALCSIZE {
            // Let the client area always equal the whole window. winit's
            // maximized branch pins rgrc[0] to the monitor work area; when a
            // top-edge drag restores from maximized that branch can leave the
            // client taller than the window (content clipped at the top) and
            // the resize grips pointing at the wrong coordinates.
            if wparam.0 != 0 {
                return LRESULT(0);
            }
        }
        if msg == WM_NCHITTEST {
            // Native edge hit-testing. Slint's frameless resize detection relies
            // on winit's cached inner size; when a native sizing loop swallowed
            // WM_SIZE that cache could go stale, the scene stayed clipped and
            // the edges stopped resizing until a restart. Letting Windows own
            // the resize border keeps the grips correct no matter what the
            // toolkit thinks the size is.
            if !IsZoomed(hwnd).as_bool() {
                let x = ((lparam.0 & 0xFFFF) as u16 as i16) as i32;
                let y = (((lparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
                let mut bounds = RECT::default();
                if GetWindowRect(hwnd, &mut bounds).is_ok() {
                    const BORDER: i32 = 8;
                    let left = x < bounds.left + BORDER;
                    let right = x >= bounds.right - BORDER;
                    let top = y < bounds.top + BORDER;
                    let bottom = y >= bounds.bottom - BORDER;
                    let hit = match (left, right, top, bottom) {
                        (true, _, true, _) => Some(HTTOPLEFT),
                        (_, true, true, _) => Some(HTTOPRIGHT),
                        (true, _, _, true) => Some(HTBOTTOMLEFT),
                        (_, true, _, true) => Some(HTBOTTOMRIGHT),
                        (true, _, _, _) => Some(HTLEFT),
                        (_, true, _, _) => Some(HTRIGHT),
                        (_, _, true, _) => Some(HTTOP),
                        (_, _, _, true) => Some(HTBOTTOM),
                        _ => None,
                    };
                    if let Some(hit) = hit {
                        return LRESULT(hit as isize);
                    }
                }
            }
        }
        if msg == WM_GETMINMAXINFO {
            // Keep maximized Pane inside the monitor work area so the taskbar
            // stays visible. `WM_NCCALCSIZE` alone is not enough because
            // winit sees `IsZoomed` as false while the maximize transition is
            // still in flight.
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                mmi.ptMaxPosition.x = info.rcWork.left - info.rcMonitor.left;
                mmi.ptMaxPosition.y = info.rcWork.top - info.rcMonitor.top;
                mmi.ptMaxSize.x = info.rcWork.right - info.rcWork.left;
                mmi.ptMaxSize.y = info.rcWork.bottom - info.rcWork.top;
            }
        }
        if msg == WM_SIZE {
            // Live resizes fire WM_SIZE continuously; only touch DWM when the
            // maximize/restore state actually changes. This keeps Win+Up, snap,
            // and programmatic maximizes in sync with the rounded/square look.
            static LAST_ZOOMED: AtomicIsize = AtomicIsize::new(-1);
            let zoomed = IsZoomed(hwnd).as_bool() as isize;
            if LAST_ZOOMED.swap(zoomed, Ordering::Relaxed) != zoomed {
                apply_window_corners(hwnd);
                suppress_window_border(hwnd);
            }
        }
        // A live resize makes DWM re-evaluate the frame. Only reassert after
        // the sizing loop ends (and on DPI changes): poking DWM on every
        // WM_SIZE could leave the client size stale mid-drag.
        if msg == WM_EXITSIZEMOVE || msg == WM_DPICHANGED {
            apply_window_corners(hwnd);
            suppress_window_border(hwnd);
            sync_client_size(Some(hwnd));
        }
        if msg == WM_COPYDATA {
            let data = &*(lparam.0 as *const COPYDATASTRUCT);
            if data.dwData == FORWARD_MAGIC {
                let path = if data.cbData >= 2 && !data.lpData.is_null() {
                    let length = (data.cbData / 2) as usize;
                    let utf16 = std::slice::from_raw_parts(data.lpData as *const u16, length);
                    let text = String::from_utf16_lossy(utf16);
                    let text = text.trim_end_matches('\0').trim().to_string();
                    (!text.is_empty()).then(|| PathBuf::from(text))
                } else {
                    None
                };
                if let Some(sender) = FORWARD_SENDER.get() {
                    let _ = sender.send(path);
                }
                return LRESULT(1);
            }
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// Whether the main window still exists and is visible (minimized counts).
#[allow(dead_code)]
pub fn window_visible(hwnd: Option<HWND>) -> bool {
    let Some(hwnd) = hwnd else {
        return false;
    };
    unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

/// Attempts to attach to the console of the launching shell so CLI modes can print.
pub fn attach_parent_console() {
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

pub fn minimize(hwnd: Option<HWND>) {
    if let Some(hwnd) = hwnd {
        unsafe {
            // Show minimized rather than plain SW_MINIMIZE: a window minimized
            // before its first present can lose its taskbar entry entirely.
            let _ = ShowWindow(hwnd, SW_SHOWMINIMIZED);
        }
    }
}

pub fn toggle_maximize(hwnd: Option<HWND>) {
    if let Some(hwnd) = hwnd {
        unsafe {
            let maximized = IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if maximized { SW_RESTORE } else { SW_MAXIMIZE });
            // Only touch DWM attributes here. Rewriting the window style (as
            // enforce_frameless does) during the maximize/restore transition
            // can derail the following drag-resize, so leave style repair to
            // the WM_SIZE handler and the periodic pump.
            apply_window_corners(hwnd);
            suppress_window_border(hwnd);
        }
    }
}

pub fn close(hwnd: Option<HWND>) {
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = PostMessageW(
                hwnd,
                WM_CLOSE,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
}

/// Current process working-set size in bytes.
pub fn working_set_bytes() -> usize {
    unsafe {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb).is_ok() {
            counters.WorkingSetSize
        } else {
            0
        }
    }
}

/// Soft Release-mode working-set budget. Pane is allowed to keep crisp RGBA
/// icons, shell thumbnails, and GPU animation buffers resident up to this cap;
/// it is still well under half of a typical Explorer window (~145 MB).
pub const WORKING_SET_TARGET_MAX: usize = 75 * 1024 * 1024;

/// Asks Windows to trim only when the process exceeds the 45–75 MB soft budget.
/// Below the cap, caches and GPU buffers stay warm instead of being paged out
/// immediately after a scan.
pub fn trim_working_set_if_needed() {
    if working_set_bytes() > WORKING_SET_TARGET_MAX {
        trim_working_set();
    }
}

/// Asks Windows to trim the process working set after a scan settles.
pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            windows::Win32::System::Memory::SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

/// Copies text to the Windows clipboard (`CF_UNICODETEXT`).
pub fn set_clipboard_text(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut copied = false;
        if let Ok(handle) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let target = GlobalLock(handle);
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, target as *mut u8, bytes);
                let _ = GlobalUnlock(handle);
                if SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(handle.0)).is_ok() {
                    copied = true;
                }
            }
        }
        let _ = CloseClipboard();
        copied
    }
}

/// Publishes real files to the Windows clipboard (`CF_HDROP`) so Copy/Cut can
/// be pasted into Explorer and other file managers. The Preferred DropEffect
/// tells Explorer whether the operation is a copy or a move.
pub fn set_clipboard_files(paths: &[PathBuf], cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    let header_size = std::mem::size_of::<DROPFILES>();
    let mut names: Vec<u16> = Vec::new();
    for path in paths {
        names.extend(path.as_os_str().encode_wide());
        names.push(0);
    }
    names.push(0);
    let total = header_size + names.len() * std::mem::size_of::<u16>();
    let drop_files = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT::default(),
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    let effect_name: Vec<u16> = "Preferred DropEffect"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut copied = false;
        if let Ok(handle) = GlobalAlloc(GMEM_MOVEABLE, total) {
            let target = GlobalLock(handle) as *mut u8;
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(
                    &drop_files as *const DROPFILES as *const u8,
                    target,
                    header_size,
                );
                std::ptr::copy_nonoverlapping(
                    names.as_ptr() as *const u8,
                    target.add(header_size),
                    names.len() * std::mem::size_of::<u16>(),
                );
                let _ = GlobalUnlock(handle);
                if SetClipboardData(CF_HDROP.0 as u32, HANDLE(handle.0)).is_ok() {
                    copied = true;
                } else {
                    let _ = GlobalFree(handle);
                }
            } else {
                let _ = GlobalFree(handle);
            }
        }
        if copied {
            let format = RegisterClipboardFormatW(PCWSTR(effect_name.as_ptr()));
            if format != 0 {
                if let Ok(handle) = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>()) {
                    let target = GlobalLock(handle) as *mut u32;
                    if !target.is_null() {
                        *target = if cut { 2 } else { 1 }; // DROPEFFECT_MOVE / COPY
                        let _ = GlobalUnlock(handle);
                        if SetClipboardData(format, HANDLE(handle.0)).is_err() {
                            let _ = GlobalFree(handle);
                        }
                    } else {
                        let _ = GlobalFree(handle);
                    }
                }
            }
        }
        let _ = CloseClipboard();
        copied
    }
}

/// Cheap probe used to enable/disable Paste without opening the clipboard.
pub fn clipboard_has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}

/// Monotonic clipboard change counter. Used to drop Pane's cached internal
/// selection when another application takes over the clipboard.
pub fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Reads file paths from the Windows clipboard, including files copied by
/// Explorer. The returned paths are copied (never moved).
pub fn clipboard_files() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return paths;
        }
        if let Ok(handle) = GetClipboardData(CF_HDROP.0 as u32) {
            if !handle.is_invalid() {
                let drop = HDROP(handle.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                for index in 0..count {
                    let length = DragQueryFileW(drop, index, None);
                    if length == 0 {
                        continue;
                    }
                    let mut buffer = vec![0u16; length as usize + 1];
                    let copied = DragQueryFileW(drop, index, Some(&mut buffer));
                    if copied > 0 {
                        buffer.truncate(copied as usize);
                        paths.push(PathBuf::from(String::from_utf16_lossy(&buffer)));
                    }
                }
            }
        }
        let _ = CloseClipboard();
    }
    paths
}

/// Releases an icon loaded with `LoadImageW`.
pub fn destroy_icon(icon: HANDLE) {
    if !icon.is_invalid() {
        let _ = unsafe { DestroyIcon(HICON(icon.0)) };
    }
}
