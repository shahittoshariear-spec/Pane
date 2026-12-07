#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bench;
mod default_manager;
mod format;
mod fs;
mod ops;
mod platform;
mod preview;
mod recycle;
mod session;
mod settings;
mod ui;

use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::PCWSTR;

slint::include_modules!();

fn main() {
    install_crash_reporter();
    if let Err(error) = run() {
        report_fatal(&format!("{error:#}"));
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    // DPI awareness must be set before Slint/winit creates the HWND.
    platform::enable_per_monitor_dpi();

    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        platform::attach_parent_console();
        let mut out = bench::console_writer();
        let _ = writeln!(out, "Pane {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    if let Some(position) = args.iter().position(|arg| arg == "--bench") {
        platform::attach_parent_console();
        let path = args
            .get(position + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        bench::run(&path)?;
        return Ok(());
    }

    let mut positional: Option<PathBuf> = None;
    let mut tab_paths = Vec::new();
    let mut renderer: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--tab" {
            if let Some(path) = args.get(index + 1) {
                tab_paths.push(PathBuf::from(path));
                index += 2;
                continue;
            }
        } else if args[index] == "--renderer" {
            if let Some(name) = args.get(index + 1) {
                renderer = Some(name.to_ascii_lowercase());
                index += 2;
                continue;
            }
        } else if !args[index].starts_with('-') && positional.is_none() {
            positional = Some(PathBuf::from(&args[index]));
        }
        index += 1;
    }

    match renderer.as_deref() {
        None => {
            // Prefer the GPU renderer, but never let a broken OpenGL driver
            // leave Pane as a taskbar-only process. The software renderer is
            // compiled into the default build as a fail-safe.
            let gpu = translucent_selector()
                .renderer_name("femtovg".into())
                .select();
            if gpu.is_err() {
                translucent_selector()
                    .renderer_name("software".into())
                    .select()
                    .map_err(|error| {
                        anyhow::anyhow!(
                            "no usable Slint renderer (FemtoVG and software both failed): {error}"
                        )
                    })?;
            }
        }
        Some("femtovg") => {
            if !cfg!(feature = "renderer-femtovg") {
                anyhow::bail!("this build was compiled without the femtovg renderer");
            }
            translucent_selector()
                .renderer_name("femtovg".into())
                .select()?;
        }
        Some("software") => {
            if !cfg!(feature = "renderer-software") {
                anyhow::bail!(
                    "this build was compiled without the software renderer \
                     (rebuild with --features renderer-software)"
                );
            }
            translucent_selector()
                .renderer_name("software".into())
                .select()?;
        }
        Some(other) => {
            anyhow::bail!("unknown renderer '{other}' (expected 'femtovg' or 'software')")
        }
    }

    let forward_rx = match platform::acquire_single_instance() {
        Some(receiver) => receiver,
        None => {
            // Another Pane window owns the session: hand it our target paths and
            // raise it instead of silently starting (and hiding) a second window.
            let mut forward_paths = Vec::new();
            if let Some(path) = &positional {
                forward_paths.push(path.clone());
            }
            forward_paths.extend(tab_paths.iter().cloned());
            if platform::forward_to_running(&forward_paths) {
                return Ok(());
            }
            // The mutex exists but the frame could not be located (for example
            // while the first instance is still starting). Never vanish: start a
            // normal window and keep listening for forwarded paths.
            platform::subscribe_forwarding()
        }
    };

    let explicit_path = positional.is_some();
    let initial = positional.unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    });

    let ui = MainWindow::new()?;
    app::run(ui, initial, explicit_path, tab_paths, Some(forward_rx))
}

/// Configures Slint's winit backend to create the swapchain with a real alpha
/// channel. Without this the surface is opaque, and DWM Acrylic has nothing to
/// composite the desktop wallpaper through.
fn translucent_selector() -> slint::BackendSelector {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(|attributes| attributes.with_transparent(true))
}

/// Persist fatal panics and surface them in a dialog. Release builds use the
/// Windows subsystem, so without this an early panic would just remove the
/// process from the taskbar with no explanation.
fn install_crash_reporter() {
    std::panic::set_hook(Box::new(|info| {
        let message = format!("Pane encountered a fatal error.\n\n{info}");
        append_diagnostic("crash", &message);
        show_error_dialog("Pane stopped", &message);
    }));
}

fn report_fatal(message: &str) {
    append_diagnostic("startup", message);
    show_error_dialog("Pane could not start", message);
}

fn append_diagnostic(kind: &str, message: &str) {
    let Some(path) = diagnostic_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "[{timestamp}] {kind}\n{message}\n");
    }
}

fn diagnostic_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("Pane").join("pane_diagnostics.log"))
}

fn show_error_dialog(title: &str, message: &str) {
    let message = wide(message);
    let title = wide(title);
    unsafe {
        let _ = MessageBoxW(
            HWND::default(),
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(Some(0))
        .collect()
}
