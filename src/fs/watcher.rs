//! Per-tab live directory watching through `ReadDirectoryChangesW` (overlapped).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::Sender;
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::core::PCWSTR;

use super::scanner::{api_path, to_wide};

/// Notification emitted when the watched directory changes.
pub type WatchSender = Sender<PathBuf>;

pub struct DirWatcher {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Starts watching `dir` (non-recursive). The thread exits when the watcher is dropped.
pub fn watch_directory(dir: &Path, tx: WatchSender) -> Option<DirWatcher> {
    let path = dir.to_path_buf();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let worker = thread::Builder::new()
        .name("pane-watcher".into())
        .spawn(move || watch_loop(&path, tx, stop_thread))
        .ok()?;
    Some(DirWatcher {
        stop,
        worker: Some(worker),
    })
}

fn watch_loop(path: &Path, tx: WatchSender, stop: Arc<AtomicBool>) {
    let wide = to_wide(&api_path(path));
    let dir_handle = match unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            HANDLE(std::ptr::null_mut()),
        )
    } {
        Ok(handle) => handle,
        Err(_) => return,
    };

    let event = match unsafe { CreateEventW(None, BOOL(1), BOOL(0), PCWSTR::null()) } {
        Ok(event) => event,
        Err(_) => {
            let _ = unsafe { CloseHandle(dir_handle) };
            return;
        }
    };

    let mut overlapped = OVERLAPPED::default();
    overlapped.hEvent = event;
    let mut buffer = vec![0u8; 64 * 1024];

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let request = unsafe {
            ReadDirectoryChangesW(
                dir_handle,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                BOOL(0),
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE,
                None,
                Some(&mut overlapped),
                None,
            )
        };
        if request.is_err() {
            break;
        }

        let mut cancelled = false;
        loop {
            if stop.load(Ordering::Relaxed) {
                let _ = unsafe { CancelIoEx(dir_handle, Some(&overlapped)) };
                cancelled = true;
                break;
            }
            let wait = unsafe { WaitForSingleObject(event, 250) };
            if wait == WAIT_OBJECT_0 {
                break;
            }
            if wait != WAIT_TIMEOUT {
                cancelled = true;
                break;
            }
        }
        if cancelled {
            break;
        }

        let mut transferred = 0u32;
        if unsafe { GetOverlappedResult(dir_handle, &overlapped, &mut transferred, BOOL(0)) }
            .is_ok()
            && transferred > 0
        {
            let _ = tx.send(path.to_path_buf());
        }
        let _ = unsafe { ResetEvent(event) };

        // Coalesce bursts of writes.
        for _ in 0..6 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }
    }

    let _ = unsafe { CloseHandle(event) };
    let _ = unsafe { CloseHandle(dir_handle) };
}
