# Pane — Handoff for the next chat

## Project
- **Pane 5.0.0** — native Windows file manager built with Rust + Slint.
- Project root: `S:\Personal Code\Pane`
- Source: `src/`, `ui/main.slint`, `ui/theme.slint`, `assets/`, `scripts/`
- Build bins: `target/debug/pane.exe`, `target/release/pane.exe`
- Repo: https://github.com/shahittoshariear-spec/Pane (release `v5.0.0`)
- Installed copy: `C:\Users\shahi\AppData\Local\Programs\Pane\pane.exe`

## Fixed this session: resize-from-maximized clipping (root cause found)
- **Symptom:** dragging an edge — especially the top edge — out of a maximized window cut
  off the top of the UI and the window could not be resized again until restart.
- **Root cause:** winit's `WM_NCCALCSIZE` handler pins `rgrc[0]` to the monitor work area
  whenever `IsZoomed` is true. During a restore-from-maximized sizing loop this ran late
  and left the **client rect at 1920x1032 while the window rect was 1920x832**. The scene was
  rendered taller than the window (top 200px clipped) and Slint's resize hit zones used the
  stale size, so edges stopped responding.
- **Fixes in `src/platform.rs`:**
  - Intercept `WM_NCCALCSIZE` (wParam != 0) and return 0 so the client always equals the
    full window rect; winit's maximized branch can no longer override it.
  - Native `WM_NCHITTEST` returns HTTOP/HTLEFT/… within an 8px border while windowed, using
    `GetWindowRect` screen coordinates (independent of any client-rect cache). Maximized
    returns no resize codes.
  - `WM_EXITSIZEMOVE` / `WM_DPICHANGED` reassert corners + suppressed border and post the
    true client size (deduped) plus `InvalidateRect`.
  - `WM_SIZE` only touches DWM when `IsZoomed` actually flips, keeping snap / Win+Up in sync
    without DWM churn during live resizes.
  - `enforce_frameless` only sets `DWMWA_NCRENDERING_POLICY` when it actually strips caption
    bits, instead of every 400ms pump tick.
- **Verified:** maximize 1920x1032 → top drag → 0,200 1920x832 → second top drag →
  0,300 1920x732; client rect matches window rect at every step; corners probe 2 → 1 → 2.

## Fixed this session: native rounded window and theme flyout
- `platform::apply_window_corners` now picks DWMWCP_ROUND (2) while windowed/snapped and
  DWMWCP_DONOTROUND (1) while maximized. Verified with DwmGetWindowAttribute: 2 → 1 → 2
  across restore/maximize/restore. The suppressed DWM border is unchanged, so corners are
  clean with no square rim.
- `toggle_maximize` no longer calls `enforce_frameless` during the ShowWindow transition;
  it only reasserts DWM attributes. Style repair stays in the WM_SIZE handler and the
  periodic pump. Drag-resize from maximized still restores and resizes correctly
  (1920x1032 max → 1370x632 after an edge drag).
- Background context menu gains a **Theme** flyout: all eight presets with a check on the
  active one, plus a Glass effects on/off row. Verified applying Emerald Gold from the
  flyout persists `theme_preset: 7` and closes the menus.

## Fixed this session: dual-tone themes and solid mode
- New presets **7 Emerald Gold** and **8 Celestial Star** in `ui/theme.slint` and the
  Appearance cards. `accent-2` is an explicit partner colour for these presets and drives
  `accent-gradient`, `theme-wash`, aurora layers and selection states; each card preview is a
  two-tone miniature.
- `PaneTheme.glass-enabled` (persisted as `glass_effects`) swaps `GlassTokens` to opaque
  solid fills, hides the captured desktop image, and strengthens the wash. Toggle lives in
  Settings → Appearance; `theme_preset` clamps are now 0..8.
- Debug hook: `PANE_OPEN_SETTINGS=1` opens the Appearance page at startup (debug builds).
- Verified in the debug build: Emerald Gold (green/gold), Celestial Star + glass off
  (violet/cyan on a solid canvas), the switch persists, and clicking a theme card saves the
  preset.

## Fixed this session: square frame, pin reorder, Recycle Bin
### Corners / outlines
- The remaining "rounded corners with square outlines" came from a **root-level Rectangle
  with `border-radius: 14px`** ("specular shell rim") drawn over the whole window. The
  window itself is square (`DWMWCP_DONOTROUND`), so the arc read as an outline. The rim was
  removed, and the titlebar/command-bar `chrome-sheen` rectangles now bleed to the frame
  edge (no 1px darker strip).
- `platform::enforce_frameless` now always re-suppresses the DWM border, and the subclass
  handler re-asserts square corners + no border on `WM_SIZE` and `WM_DPICHANGED`, so the
  outline cannot return during/after a manual resize.

### Quick Access pin reordering
- Dragging a pinned Quick Access row vertically reorders it. `SidebarItem` carries a
  `pin-index`, the row reports pointer events to MainWindow, and `reorder-pins(from, to)`
  moves the pin in `settings.pins` and persists the order. The dragged row dims; a plain
  click still navigates.
- Verified with a real PostMessage drag: settings went `[Games, Personal Code]` →
  `[Personal Code, Games]` and the sidebar re-rendered in the new order.

### Recycle Bin
- Verified that the panel lists items (104 items / 21.9 GB on this machine) and opens on a
  real sidebar click (`sidebar_open: shell:RecycleBinFolder` in the debug log).
- The entrance no longer depends on element `init` ordering: `changed recycle-open` sets
  `recycle-born = false` and starts a 16ms timer that sets it true, so the panel cannot be
  created with opacity 0.
- Debug hook: run the **debug** build with `PANE_OPEN_RECYCLE=1` to open the bin at startup
  (compiled out of release). Debug builds also print `sidebar_open: <path>` to stderr.

## Fixed this session: "Pane isn't starting" with Start minimized on
### Root cause
- Pane has **no tray icon**. With `start_minimized: true`, every launch opened only as a
  minimized taskbar entry, so it looked like Pane never started.
- The installed config at `C:\Users\shahi\AppData\Local\Programs\Pane\pane_settings.json`
  had `"start_minimized": true` with `first_run_completed: true`, so this affected every launch.

### Fix (shipped in the installed binary)
- `src/app.rs`:
  - `App::new` sets `minimize_pending: false` — the window is always visible at startup.
  - `finish_setup(...)` ignores its `_start_minimized` argument and forces
    `settings.start_minimized = false`.
  - `set_start_minimized(...)` always stores/sets `false`.
- `ui/main.slint`:
  - Removed the "Start minimized" `SwitchRow` from Settings → System.
  - Removed the "Launch Pane minimized in background…" `CheckRow` from the wizard.
- Existing configs are coerced back to `false` on launch; both the repo `.local/` and the
  installed `pane_settings.json` were also patched manually to `false`.
- **Do not reintroduce start-minimized until a tray icon + preload mode exist.**

### Verification
- `startmin_test.ps1` launches the binary with `start_minimized: true` and reports
  `ICONIC`/`VISIBLE`. With the fixed **release** binary:
  `HANDLE … ICONIC False VISIBLE True` — window opens visibly.
  (The old/stale debug binary still showed `ICONIC True`; debug was stale and is being
  rebuilt. Use `target\release\pane.exe` or a fresh debug build for tests.)

## Current build state
- Release binary + installer rebuilt and installed (`Pane 5.0.0`) with the resize-from-
  maximized fix, rounded window, theme flyout, dual-tone themes, solid mode, pin reorder and
  the Recycle Bin fixes. Installed exe is byte-identical to `release/pane.exe`
  (sha256 `64d16001…`).
- Startup poll: `ICONIC False VISIBLE True`.
- Unit tests: **21 passed, 0 failed**.
- Corner probe on the installed build: windowed `CORNER_PREF 2`, maximized `1`, restored `2`.
- Installed-build resize trace: max 1920x1032 → top drag 1920x832 → second top drag
  1920x732; client rect equals window rect at each step, content never clipped.
- Debug hook: `PANE_OPEN_SETTINGS=1` opens the Appearance page at startup (debug builds).

## Important current user state
- `.local/pane_settings.json` **and** the installed settings have `start_minimized: false`.
- User prefs (do not reset): `theme_preset: 0` (Obsidian), `dark: true`,
  `font_family: "Segoe UI"`, `view_mode: 0`, `selection_bar_mode: 1`,
  `.local/pane-state.txt` `show_inspector=false`.

## Previously completed (do not redo)
- Square window (`DWMWCP_DONOTROUND`, no `SetWindowRgn` — region caused resize bugs).
- Living themes (second accent tone, gradient accents, breathing aurora layers).
- Full-colour custom themes: accent + base pickers, two-tone bubbles.
- Refract integration: open/extract/compress archives via `--extract*` /
  `--compress-open`, context menu + selection dock + palette.
- Rename preserves the extension; **Rename (File Type)** = Shift+F2.
- Native draggable Recycle Bin overlay (restore/delete/empty/refresh).
- Recursive search, debounced and cancellable.
- Installer registers Folder/Directory/Drive in HKCU, Start Menu shortcut only
  (no desktop shortcut).
- Release `v5.0.0` assets: `pane.exe`, `Pane-setup-5.0.0.exe`.

## Gotchas for testing
- **Repo `.local/` settings ≠ installed settings.** The installed binary reads/writes
  beside its exe; dev runs from the repo root use `.local/`.
- `PrintWindow` hides the DWM border and window frame; use real `CopyFromScreen`
  captures when validating the window silhouette.
- `DwmGetWindowAttribute(DWMWA_BORDER_COLOR)` returns `0xFFFFFFFF` even when the border
  is suppressed — not a valid success check.
- Synthetic `click_ui.ps1` clicks are unreliable while a fullscreen game owns focus;
  prefer launching with `--tab` and real captures.
- Environment: Windows 11 120 DPI; helper scripts in `.local/` are gitignored.
- Build:
  `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1`
  (`--release` for release). Slint compile takes 5–9 min.
- Installer: `ISCC.exe installer/Pane.iss` → `release/Pane-setup-5.0.0.exe`.
- Root `issue*.png` screenshots: keep, they are gitignored but user-owned.

## Suggested next steps
1. Confirm with the user that the new presets and the Glass effects switch feel right.
2. If restore/delete fails for a specific item, inspect its `$I`/`$R` pair under
   `C:\$Recycle.Bin\<SID>` — restore refuses when the original path already exists.
3. If tray behavior is ever wanted, implement a real tray icon + preload first.
4. Feature work: run `cargo test`, rebuild both profiles, reinstall via Inno Setup.
