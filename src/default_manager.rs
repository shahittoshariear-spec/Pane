//! Safe, reversible Windows File Explorer integration.
//!
//! Everything is written under `HKEY_CURRENT_USER\Software\Classes`, requires no
//! elevation, and can be removed again with one call. The optional Win+E
//! interception uses a low-level keyboard hook only while Pane is running.

use std::process::Command;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HINSTANCE, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY,
    REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LWIN, VK_RWIN};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};
use windows::core::PCWSTR;

const VK_E: u32 = 0x45;
const CLASSES: [&str; 3] = ["Folder", "Directory", "Drive"];

fn command_key(class: &str) -> String {
    format!(r"Software\Classes\{class}\shell\open\command")
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn write_string(subkey: &str, value: &str) -> Result<(), String> {
    let subkey = wide(subkey);
    let mut key = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("Could not open HKCU key (status {})", status.0));
    }
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe {
        std::slice::from_raw_parts(
            data.as_ptr() as *const u8,
            std::mem::size_of_val(data.as_slice()),
        )
    };
    let status = unsafe { RegSetValueExW(key, PCWSTR::null(), 0, REG_SZ, Some(bytes)) };
    let _ = unsafe { RegCloseKey(key) };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "Could not write registry value (status {})",
            status.0
        ));
    }
    Ok(())
}

fn key_exists(subkey: &str) -> bool {
    let subkey = wide(subkey);
    let mut key = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status == ERROR_SUCCESS {
        let _ = unsafe { RegCloseKey(key) };
        true
    } else {
        false
    }
}

fn delete_tree(subkey: &str) {
    let subkey = wide(subkey);
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr())) };
    let _ = status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND;
}

/// Registers Pane as the handler for folders and drives for the current user.
pub fn register() -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|error| format!("Could not locate pane.exe: {error}"))?;
    let command = format!("\"{}\" \"%1\"", exe.display());
    for class in CLASSES {
        write_string(&command_key(class), &command)?;
    }
    Ok(())
}

/// Removes Pane's HKCU overrides so Windows File Explorer becomes the default.
pub fn unregister() -> Result<(), String> {
    for class in CLASSES {
        delete_tree(&format!(r"Software\Classes\{class}\shell\open"));
    }
    Ok(())
}

pub fn is_registered() -> bool {
    CLASSES.iter().all(|class| key_exists(&command_key(class)))
}

fn launch_pane() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).spawn();
    }
}

/// Handle to the Win+E low-level keyboard hook. Dropping it stops the hook.
pub struct HotkeyHook {
    thread_id: u32,
    worker: Option<JoinHandle<()>>,
}

impl Drop for HotkeyHook {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Starts intercepting Win+E while Pane runs.
pub fn start_win_e_hook() -> Option<HotkeyHook> {
    let (tx, rx) = mpsc::channel::<u32>();
    let worker = thread::Builder::new()
        .name("pane-wine-hook".into())
        .spawn(move || unsafe {
            let thread_id = windows::Win32::System::Threading::GetCurrentThreadId();
            let _ = tx.send(thread_id);
            let hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), HINSTANCE::default(), 0);
            let Ok(hook) = hook else {
                return;
            };
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let _ = UnhookWindowsHookEx(hook);
        })
        .ok()?;
    let thread_id = rx.recv_timeout(Duration::from_secs(2)).ok()?;
    Some(HotkeyHook {
        thread_id,
        worker: Some(worker),
    })
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) {
        let event = unsafe {
            &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::KBDLLHOOKSTRUCT)
        };
        if event.vkCode == VK_E {
            let left = unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) } as u16 & 0x8000 != 0;
            let right = unsafe { GetAsyncKeyState(VK_RWIN.0 as i32) } as u16 & 0x8000 != 0;
            if left || right {
                launch_pane();
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_keys_are_under_hkcu_classes() {
        assert_eq!(
            command_key("Directory"),
            r"Software\Classes\Directory\shell\open\command"
        );
    }

    #[test]
    fn wide_strings_are_nul_terminated() {
        let wide = wide("Pane");
        assert_eq!(wide.last(), Some(&0));
    }
}
