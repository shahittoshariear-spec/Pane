//! Headless directory-scanner benchmark, used to fill in README telemetry.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::format::format_bytes;
use crate::fs::scanner::scan_directory;
use crate::platform;

pub fn console_writer() -> Box<dyn Write> {
    #[cfg(windows)]
    {
        if let Ok(file) = fs::OpenOptions::new().write(true).open("CONOUT$") {
            return Box::new(file);
        }
    }
    Box::new(std::io::stdout())
}

pub fn run(path: &Path) -> anyhow::Result<()> {
    let path: PathBuf = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let iterations = 30u32;

    // Warm the directory cache.
    let warm = scan_directory(&path)?;
    let mut best = u128::MAX;
    let mut total = 0u128;
    for _ in 0..iterations {
        let started = Instant::now();
        let _ = scan_directory(&path)?;
        let elapsed = started.elapsed().as_micros();
        best = best.min(elapsed);
        total += elapsed;
    }
    let average = total / iterations as u128;

    let entries = if warm.is_empty() {
        scan_directory(&path).unwrap_or_default()
    } else {
        warm
    };
    let files = entries.iter().filter(|entry| !entry.is_dir).count();
    let directories = entries.iter().filter(|entry| entry.is_dir).count();
    let bytes: u64 = entries
        .iter()
        .filter(|entry| !entry.is_dir)
        .map(|entry| entry.size)
        .sum();

    let mut out = console_writer();
    let mut text = String::new();
    let mut line = |text: &mut String, row: String| {
        let _ = writeln!(out, "{row}");
        text.push_str(&row);
        text.push('\n');
    };

    line(&mut text, format!("Pane headless scanner benchmark"));
    line(&mut text, format!("Path:          {}", path.display()));
    line(
        &mut text,
        format!(
            "Entries:       {} ({} folders, {} files, {} direct file bytes)",
            entries.len(),
            directories,
            files,
            format_bytes(bytes)
        ),
    );
    line(
        &mut text,
        format!(
            "Enumeration:   best {:.3} ms · avg {:.3} ms over {} runs",
            best as f64 / 1000.0,
            average as f64 / 1000.0,
            iterations
        ),
    );
    line(
        &mut text,
        format!(
            "Working set:   {:.1} MB",
            platform::working_set_bytes() as f64 / (1024.0 * 1024.0)
        ),
    );

    let report_path = std::env::current_dir()
        .map(|dir| dir.join("bench-results.txt"))
        .unwrap_or_else(|_| PathBuf::from("bench-results.txt"));
    let _ = fs::write(report_path, text);
    Ok(())
}
