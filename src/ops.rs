//! File operations. Deletes go through the shell so they land in the Recycle
//! Bin; copy/move/rename use stdlib filesystem calls with conflict-safe names.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW, SHFileOperationW,
    ShellExecuteExW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

use crate::fs::scanner::wide_string;

pub fn open_in_shell(path: &Path) {
    // Launch through ShellExecuteEx with the file's own folder as the working
    // directory — Explorer does the same, and portable `.exe` builds (games,
    // installers) fail silently when started from Pane's install folder.
    // `SEE_MASK_NOASYNC` keeps the call from racing a following navigation.
    let file = wide_string(&path.to_string_lossy());
    let operation = wide_string("open");
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| wide_string(&parent.to_string_lossy()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        hwnd: HWND(std::ptr::null_mut()),
        lpVerb: PCWSTR(operation.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let launched = unsafe { ShellExecuteExW(&mut info).is_ok() };
    if !launched {
        // Fall back to the simple synchronous form for associations that
        // reject the extended info block.
        unsafe {
            let _ = ShellExecuteW(
                HWND(std::ptr::null_mut()),
                PCWSTR(operation.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

/// Launches an app name, URL, `shell:` namespace, or quoted/unquoted command
/// typed into the address bar. The whole string is tried first so paths with
/// spaces and URLs work; then a program/arguments split is attempted.
pub fn launch(command: &str) -> Result<(), String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("Nothing to launch".into());
    }
    if shell_execute(command, None) {
        return Ok(());
    }
    if let Some((program, arguments)) = split_command(command) {
        let parameters = (!arguments.is_empty()).then_some(arguments.as_str());
        if shell_execute(&program, parameters) {
            return Ok(());
        }
    }
    Err("The path or app could not be opened".into())
}

fn shell_execute(file: &str, parameters: Option<&str>) -> bool {
    let file = wide_string(file);
    let verb = wide_string("open");
    let parameters = parameters.map(wide_string);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        hwnd: HWND(std::ptr::null_mut()),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: parameters
            .as_ref()
            .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info).is_ok() }
}

fn split_command(input: &str) -> Option<(String, String)> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(rest) = input.strip_prefix('"') {
        let end = rest.find('"')?;
        let program = rest[..end].to_string();
        if program.is_empty() {
            return None;
        }
        return Some((program, rest[end + 1..].trim().to_string()));
    }
    let split = input.find(|ch: char| ch.is_whitespace())?;
    let program = input[..split].to_string();
    if program.is_empty() {
        None
    } else {
        Some((program, input[split..].trim().to_string()))
    }
}

pub fn rename_path(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err("Name cannot be empty.".into());
    }
    if new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Name contains characters that are not allowed.".into());
    }
    let parent = path
        .parent()
        .ok_or_else(|| "This item cannot be renamed.".to_string())?;
    let target = parent.join(new_name);
    if target.exists() && target != path {
        return Err("An item with that name already exists.".into());
    }
    fs::rename(path, &target).map_err(|e| format!("Rename failed: {e}"))?;
    Ok(target)
}

pub fn create_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let base = if name.is_empty() { "New folder" } else { name };
    if base.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Name contains characters that are not allowed.".into());
    }
    let mut candidate = dir.join(base);
    let mut index = 2u32;
    while candidate.exists() {
        candidate = dir.join(format!("{base} ({index})"));
        index += 1;
        if index > 9999 {
            return Err("Could not find a free folder name.".into());
        }
    }
    fs::create_dir(&candidate).map_err(|e| format!("Could not create folder: {e}"))?;
    Ok(candidate)
}

/// Creates an empty file, using the same conflict-safe naming as folders.
pub fn create_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let base = if name.is_empty() {
        "New file.txt"
    } else {
        name
    };
    if base.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Name contains characters that are not allowed.".into());
    }
    let path = Path::new(base);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "New file".into());
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_string());
    let mut candidate = dir.join(base);
    let mut index = 2u32;
    while candidate.exists() {
        let name = match &extension {
            Some(ext) if !ext.is_empty() => format!("{stem} ({index}).{ext}"),
            _ => format!("{stem} ({index})"),
        };
        candidate = dir.join(name);
        index += 1;
        if index > 9999 {
            return Err("Could not find a free file name.".into());
        }
    }
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&candidate)
        .map_err(|e| format!("Could not create file: {e}"))?;
    Ok(candidate)
}

/// Creates a `.paneignore` file with a short explanatory header.
pub fn create_paneignore(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join(".paneignore");
    if path.exists() {
        return Err(".paneignore already exists in this folder.".into());
    }
    let text = "# Pane ignore rules\n# One glob per line. Prefix with ! to re-include.\n# Examples:\n# *.tmp\n# node_modules/\n# target/\n";
    fs::write(&path, text).map_err(|e| format!("Could not create .paneignore: {e}"))?;
    Ok(path)
}

/// Opens the native Windows "Properties" dialog for a path.
pub fn open_properties(path: &Path) {
    let file = wide_string(&path.to_string_lossy());
    let verb = wide_string("properties");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        hwnd: HWND(std::ptr::null_mut()),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let _ = unsafe { ShellExecuteExW(&mut info) };
}

/// Opens the native Windows "Open with…" chooser for a file.
pub fn open_with(path: &Path) {
    let file = wide_string(&path.to_string_lossy());
    let verb = wide_string("openas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        hwnd: HWND(std::ptr::null_mut()),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let _ = unsafe { ShellExecuteExW(&mut info) };
}

fn shell_execute_verb(file: &str, verb: &str) -> bool {
    let file = wide_string(file);
    let verb = wide_string(verb);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        hwnd: HWND(std::ptr::null_mut()),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR::null(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info).is_ok() }
}

/// Ejects removable/optical media via the shell's drive verb, matching the
/// Explorer This PC → Eject command. Fails cleanly on fixed drives.
pub fn eject_drive(path: &Path) -> Result<(), String> {
    let file = path.to_string_lossy().to_string();
    if shell_execute_verb(&file, "Eject") {
        Ok(())
    } else {
        Err(format!(
            "Eject is only available for removable drives and optical media ({file})."
        ))
    }
}

/// Resolves a `.lnk` shortcut to its target path (Explorer's "Open file
/// location"). Uses WScript.Shell, the same mechanism as shortcut creation;
/// `%VAR%` segments in the stored target are expanded.
pub fn resolve_shortcut(path: &Path) -> Option<PathBuf> {
    let escaped = path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='Stop'; $ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut('{escaped}'); [Console]::Out.Write($s.TargetPath)"
    );
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return None;
    }
    let target = PathBuf::from(expand_env_vars(&text));
    if target.is_absolute() {
        Some(target)
    } else {
        path.parent().map(|parent| parent.join(target))
    }
}

fn expand_env_vars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var_os(name) {
                    Some(value) => out.push_str(&value.to_string_lossy()),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Opens a Windows shell namespace such as `shell:RecycleBinFolder`.
pub fn open_shell_namespace(namespace: &str) {
    let _ = std::process::Command::new("explorer.exe")
        .arg(namespace)
        .spawn();
}

/// Opens Windows Terminal (falling back to PowerShell) in `dir`.
pub fn open_terminal(dir: &Path) {
    let dir_text = dir.to_string_lossy().to_string();
    if std::process::Command::new("wt.exe")
        .arg("-d")
        .arg(&dir_text)
        .spawn()
        .is_ok()
    {
        return;
    }
    let escaped = dir_text.replace('\'', "''");
    let command = format!("Set-Location -LiteralPath '{escaped}'");
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoExit", "-Command", &command])
        .spawn();
}

/// Permanently deletes files and folders (Shift+Del).
pub fn delete_permanently(paths: &[PathBuf]) -> Result<usize, String> {
    let mut removed = 0usize;
    for path in paths {
        let result = if path.is_dir() && !path.is_symlink() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        match result {
            Ok(()) => removed += 1,
            Err(error) => return Err(format!("Could not delete {}: {error}", path.display())),
        }
    }
    Ok(removed)
}

/// Compresses the selected paths into a new `.zip` in `dest`. Uses the
/// PowerShell 5+ `Compress-Archive` cmdlet that ships with Windows 10/11.
pub fn compress_to_zip(paths: &[PathBuf], dest: &Path) -> Result<PathBuf, String> {
    if paths.is_empty() {
        return Err("Select one or more items to compress.".into());
    }
    let stem = if paths.len() == 1 {
        paths[0]
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| "Archive".into())
    } else {
        "Archive".into()
    };
    let mut target = dest.join(format!("{stem}.zip"));
    let mut index = 2u32;
    while target.exists() {
        target = dest.join(format!("{stem} ({index}).zip"));
        index += 1;
        if index > 9999 {
            return Err("Could not find a free ZIP name.".into());
        }
    }

    let quoted = paths
        .iter()
        .map(|path| format!("'{}'", path.to_string_lossy().replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(",");
    let destination = target.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         Compress-Archive -LiteralPath {quoted} -DestinationPath '{destination}' -Force"
    );
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("Could not start PowerShell: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            "Could not create the ZIP archive.".into()
        } else {
            format!("Could not create the ZIP archive: {detail}")
        });
    }
    Ok(target)
}

/// Extracts a `.zip` into a new folder beside the archive.
pub fn extract_zip(path: &Path, dest: &Path) -> Result<PathBuf, String> {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "Extracted".into());
    let mut target = dest.join(&stem);
    let mut index = 2u32;
    while target.exists() {
        target = dest.join(format!("{stem} ({index})"));
        index += 1;
        if index > 9999 {
            return Err("Could not find a free extraction folder.".into());
        }
    }
    std::fs::create_dir_all(&target)
        .map_err(|error| format!("Could not create the extraction folder: {error}"))?;

    let archive = path.to_string_lossy().replace('\'', "''");
    let destination = target.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         Expand-Archive -LiteralPath '{archive}' -DestinationPath '{destination}' -Force"
    );
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("Could not start PowerShell: {error}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&target);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            "Could not extract the ZIP archive.".into()
        } else {
            format!("Could not extract the ZIP archive: {detail}")
        });
    }
    Ok(target)
}

/// Creates Windows `.lnk` shortcuts for the selected paths in `dest`.
pub fn create_shortcuts(paths: &[PathBuf], dest: &Path) -> Result<usize, String> {
    if paths.is_empty() {
        return Err("Select one or more items to create shortcuts.".into());
    }
    let mut script =
        String::from("$ErrorActionPreference='Stop'; $ws = New-Object -ComObject WScript.Shell; ");
    let mut created = 0usize;
    let mut used = HashSet::new();
    for path in paths {
        let Some(stem) = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .filter(|stem| !stem.is_empty())
        else {
            continue;
        };
        let mut target = dest.join(format!("{stem} - Shortcut.lnk"));
        let mut index = 2u32;
        while target.exists() || used.contains(&target) {
            target = dest.join(format!("{stem} - Shortcut ({index}).lnk"));
            index += 1;
            if index > 9999 {
                return Err("Could not find a free shortcut name.".into());
            }
        }
        used.insert(target.clone());
        let source = path.to_string_lossy().replace('\'', "''");
        let link = target.to_string_lossy().replace('\'', "''");
        let working = path
            .parent()
            .map(|parent| parent.to_string_lossy().replace('\'', "''"))
            .unwrap_or_default();
        script.push_str(&format!(
            "$s = $ws.CreateShortcut('{link}'); \
             $s.TargetPath = '{source}'; \
             $s.WorkingDirectory = '{working}'; \
             $s.Save(); "
        ));
        created += 1;
    }
    if created == 0 {
        return Err("Nothing to create a shortcut for.".into());
    }
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("Could not start PowerShell: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            "Could not create the shortcut.".into()
        } else {
            format!("Could not create the shortcut: {detail}")
        });
    }
    Ok(created)
}

/// Moves a path back for undo, with an explicit error when the target exists.
pub fn move_back(from: &Path, to: &Path) -> Result<(), String> {
    if !from.exists() {
        return Err(format!("{} no longer exists.", from.display()));
    }
    if to.exists() {
        return Err(format!("{} already exists.", to.display()));
    }
    fs::rename(from, to).map_err(|error| format!("Could not move item back: {error}"))
}

/// Removes a path for undo (new folder/new file).
pub fn remove_created(path: &Path) -> Result<(), String> {
    let result = if path.is_dir() && !path.is_symlink() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    result.map_err(|error| format!("Could not remove {}: {error}", path.display()))
}

fn qualified_buffer(paths: &[PathBuf]) -> Vec<u16> {
    let mut buffer = Vec::new();
    for path in paths {
        for unit in path.as_os_str().to_string_lossy().encode_utf16() {
            buffer.push(unit);
        }
        buffer.push(0);
    }
    buffer.push(0);
    buffer
}

fn shell_operation(
    function: u32,
    paths: &[PathBuf],
    target: Option<&Path>,
    allow_undo: bool,
) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let from = qualified_buffer(paths);
    let to = target.map(|target| qualified_buffer(&[target.to_path_buf()]));
    let mut flags = FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0;
    if allow_undo {
        flags |= FOF_ALLOWUNDO.0;
    } else {
        flags |= FOF_SILENT.0;
    }
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: HWND(std::ptr::null_mut()),
        wFunc: function,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: to
            .as_ref()
            .map(|buffer| PCWSTR(buffer.as_ptr()))
            .unwrap_or(PCWSTR::null()),
        fFlags: flags as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 {
        return Err(format!("Shell file operation failed (code {code})."));
    }
    if operation.fAnyOperationsAborted.as_bool() {
        return Err("The operation was cancelled.".into());
    }
    Ok(())
}

/// Moves items to the Recycle Bin. Shell file operations are COM-backed and
/// must run in an initialized apartment; the delete worker is a raw thread.
pub fn recycle_paths(paths: &[PathBuf]) -> Result<(), String> {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let result = shell_operation(FO_DELETE, paths, None, true);
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    result
}

fn unique_destination(dest: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let candidate = dest.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Item".into());
    let extension = path.extension().map(|e| e.to_string_lossy().to_string());
    for index in 2..10_000u32 {
        let suffix = if index == 2 {
            " - Copy".to_string()
        } else {
            format!(" - Copy ({index})")
        };
        let file_name = match &extension {
            Some(ext) if !ext.is_empty() => format!("{stem}{suffix}.{ext}"),
            _ => format!("{stem}{suffix}"),
        };
        let candidate = dest.join(file_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    dest.join(format!("{stem} - Copy"))
}

fn copy_recursive(source: &Path, target: &Path) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(source).map_err(|e| format!("{}: {e}", source.display()))?;
    if metadata.file_type().is_symlink() {
        // Reparse points are intentionally skipped to avoid loops / double copies.
        return Ok(());
    }
    if metadata.is_dir() {
        fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
        let entries = fs::read_dir(source).map_err(|e| format!("{}: {e}", source.display()))?;
        for entry in entries.flatten() {
            let child_target = target.join(entry.file_name());
            copy_recursive(&entry.path(), &child_target)?;
        }
    } else {
        fs::copy(source, target).map_err(|e| {
            format!(
                "Could not copy {} to {}: {e}",
                source.display(),
                target.display()
            )
        })?;
    }
    Ok(())
}

/// Pastes paths into `dest` with automatic name conflict resolution.
/// Returns the `(source, destination)` pairs that were written so undo can
/// reverse moves.
pub fn paste_paths(
    paths: &[PathBuf],
    dest: &Path,
    cut: bool,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut pasted = Vec::new();
    for source in paths {
        if !source.exists() {
            continue;
        }
        if source == dest || (source.is_dir() && dest.starts_with(source)) {
            return Err("Cannot paste a folder into itself.".into());
        }
        let Some(name) = source.file_name() else {
            continue;
        };
        let target = unique_destination(dest, name);
        if cut {
            match fs::rename(source, &target) {
                Ok(()) => {}
                Err(_) => {
                    copy_recursive(source, &target)?;
                    let _ = if source.is_dir() {
                        fs::remove_dir_all(source)
                    } else {
                        fs::remove_file(source)
                    };
                }
            }
        } else {
            copy_recursive(source, &target)?;
        }
        pasted.push((source.clone(), target));
    }
    Ok(pasted)
}
