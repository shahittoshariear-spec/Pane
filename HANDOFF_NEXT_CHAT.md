# Pane — Handoff for the next chat

## Project
- **Pane 5.0.0** — native Windows file manager built with Rust + Slint.
- Project root: `S:\Personal Code\Pane`
- Source: `src/`, `ui/main.slint`, `ui/theme.slint`, `assets/`, `scripts/`
- Build bins: `target/debug/pane.exe`, `target/release/pane.exe`

## Completed in this session
### Window, search, and theme pass
- **Taskbar while maximized:** removed the forced `WS_POPUP` style and added a
  `WM_GETMINMAXINFO` handler to the existing forwarder subclass in
  `src/platform.rs`. Maximized Pane now clamps to the monitor work area
  (`0,0 1920x1032` on this machine) instead of overhanging the screen
  (`-7,-7 1934x1094`), and the taskbar stays visible. Snapping still works.
- **Clean rounded edges:** removed the full-bleed `glass-highlight` rims at the
  titlebar and command-bar tops. The window edge now shows only the DWM-rounded
  acrylic glass; no gray line above the search pill or on the corner diagonals.
- **Selection dock centering:** `SelectionAction` now positions its asset icon
  absolutely. The hidden `Glyph` fallback and hidden label previously consumed
  layout width, pushing the visible icon ~8 px right of its hover pill.
- **Search placeholder & recursive search:** `search_changed` now sets
  `search_text` immediately, so the typed query no longer paints over the ghost
  placeholder. Search now performs a debounced, cancellable depth-first walk
  (`scanner::search_recursive`) and shows nested hits as `name  (parent path)`.
  Top-level matches appear instantly from the cached listing; recursive results
  replace them when the worker returns. Reparse points are skipped and the walk
  is capped at 2,000 hits / 250,000 entries.
- **Custom themes:** replaced the fixed accent swatches with two full HSV
  `ColorPicker`s (accent + overall theme). `CustomTheme`/settings now persist a
  `base` colour and `PaneTheme.custom-base` drives `theme-wash`; legacy records
  without `base` fall back to their accent. The theme list shows a two-tone
  bubble (base behind accent).
- **Verification:** live `cargo` search returned nested `Downloads\...` hits with
  no placeholder overlap; theme pickers rendered hue strips + SV squares with
  correct blue hue/knob positions; maximized capture showed the taskbar outside
  a `1920x1032` window; focused corner captures were free of gray rims.

### Rounded frame / DWM border fix
- Both root issue screenshots were traced to the **same root cause**: Windows 11
  draws a 1px DWM window border along the rectangular window frame. Because Pane
  is `no-frame` and disables non-client rendering, that border stayed square while
  the glass content was clipped to rounded corners.
- Added `platform::suppress_window_border` in `src/platform.rs`, which sets
  `DWMWA_BORDER_COLOR` (34) to `DWMWA_COLOR_NONE` (`0xFFFFFFFE`).
- Re-asserted the attribute from `apply_theme`, from `enforce_frameless` when the
  window style is rewritten, and from `toggle_maximize` after ShowWindow.
- Removed the square corner outlines (issue 1) and the gray top-edge rim/strokes
  above the titlebar glass (issue 2) without touching any Slint token or wash.
- Verification method: `SLINT_SCALE_FACTOR=0.8` (yields a true 100% UI at this
  machine's 120 DPI window) plus a real `CopyFromScreen` capture of the frame,
  compared against the pre-fix release binary. The pre/post pixel diff is a solid
  1px line around the entire window rect; the post-fix capture has clean rounded
  corners on all four edges. `PrintWindow` alone does not show this DWM border,
  so real desktop captures are required for this check.

### Previous pass (retained)
#### Responsive resize / layout
- Selection dock now clamps to the real file viewport and compacts gracefully:
  - `< 430px`: hides Open and tightens spacing.
  - `< 380px`: hides Properties.
  - `< 320px`: hides the selected-count label.
  - `< 260px`: hides the dock-hide button.
- Added `file-viewport-width` in `MainWindow`.
- The inspector now auto-hides below **1000px** via `inspector-visible`.
- The search pill hides below **980px**.
- Minimum window remains `800x600`; a resize sweep from `800x600` to `1400x900` produced no stderr and no pane overlap.
- Selection bar still fits at 832 logical width.

#### Theme spreading
- Added `assets/icons/06_folders_and_file_types/folder_glass_neutral.svg`.
- `FileArtwork` in `ui/main.slint` now layers a neutral folder base plus a live
  `colorize: PaneTheme.accent` overlay, so normal folders follow the active accent.
  Hidden/symlink folders keep their semantic artwork.
- Tinted to the theme:
  - Titlebar brand folder (accent wash overlay)
  - Tab folder icons
  - Sidebar Quick Access icons
  - Rail icons
  - Drive icons
  - Sidebar “THIS PC” section icon
- `PaneTheme.theme-wash` in `ui/theme.slint` is now
  `accent.with-alpha(dark ? 0.15 : 0.10)`, so the whole background glass follows
  the selected preset/custom accent. Custom themes now override this with
  `custom-base.with-alpha(dark ? 0.20 : 0.13)`.
- **Do not reduce the Obsidian wash** — the user’s current screenshots show and use
  the blue Obsidian background. An experimental 0.06 Obsidian-only wash was reverted.
- README changelog has a 2026-12-07 entry for this pass.

## Current build state
- Debug and release binaries were rebuilt after all fixes in this pass.
- `cargo test` passes: 21 passed, 0 failed (includes the new recursive-search test).
- Last successful commands:
  - `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1`
  - `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1 --release`
- Builds are Slint-compiled; `target/release/pane.exe --version` prints `Pane 5.0.0`.
- No Pane process is currently running.

## Issues reported by the user (FIXED)
Four screenshots are in the project root. **Do not delete them.**

1. `issue 1_Corners have square outlines over the rounded corners.png`
   - Fixed by `DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE` (see above).

2. `issue_2 gray outlines at the top of the top vertical bar.png`
   - Fixed by the same change plus removing the titlebar/command-bar top rims;
     the remaining gray line above the search pill was the edge-touching sheen.

3. `issue_1 item selection box icons are not properly centered or highlighted.png`
   - Fixed by absolute icon placement in `SelectionAction` (see above).

4. `issue_2 searching writes on the gray text looking ugly, and does not search
   foldersfiles in folders etc. but only the folder user is in.png`
   - Fixed by the immediate `search_text` update and recursive search (see above).

## Important current user state
- `.local/pane_settings.json` currently has:
  - `theme_preset: 0` (Obsidian)
  - `dark: true`
  - `font_family: "Segoe UI"`
  - `view_mode: 0` (Details for current folder)
  - `selection_bar_mode: 1`
- `.local/pane-state.txt` has `show_inspector=false`.
- **Do not reset these preferences.** The user is actively using the Obsidian theme.
- The old `.local/pane_settings.backup` (Honey settings) was removed as temporary
  test state.

## Validation screenshots kept in `screenshots/`
- `ui-final-832.png`
- `ui-final-832-selected.png`
- `ui-final-1400.png`
- `ui-final-1400-details.png`
- `ui-light-832.png`

These show the completed responsive/theme pass in Honey/light modes. Current user
screenshots are the two root issue PNGs in Obsidian.

## Gotchas for testing
- The second monitor may disappear/sleep. If Pane is placed at `X=1940`, it can end
  up off-screen, and `PrintWindow` then returns blank/partial frames. This is a
  capture/positioning artifact, not an app render bug.
- `PrintWindow` does **not** include the DWM 1px window border, so it cannot
  validate frame/corner fixes. Use a real `CopyFromScreen` capture with 3px of
  padding around `GetWindowRect`.
- On this machine `GetDpiForWindow` reports 120 while both monitors report 96.
  `SLINT_SCALE_FACTOR=0.8` produces a compact capture; use `1.0` when matching
  the user's 1400×880 screenshots exactly (the PowerShell window-rect helper may
  still report virtualized 1750×1100 sizes on the first placement).
- Direct `PostMessage`/`SendInput` toolbar clicks are unreliable here while a
  fullscreen game owns the screen; they can silently miss or the game can
  minimize Pane. Verify UI states with a temporary debug-only env hook (e.g. the
  `PANE_OPEN_SETTINGS` hook used during this pass was removed again) and real
  captures rather than relying on synthetic clicks.
- `DwmGetWindowAttribute(DWMWA_BORDER_COLOR)` reports `0xFFFFFFFF` even when the
  border is visually suppressed, so do not use it as the success check.
- Safer test command on the primary monitor:
  `.\scripts\capture_ui.ps1 -Scale 1.25 -X 100 -Y 40 -Width 1040 -Height 1000 -Name test`
- Reposition without relaunching:
  `.\scripts\place_window.ps1 -X 100 -Y 40 -Width 1040 -Height 1000 -Capture test`
- Run debug build:
  `target\debug\pane.exe --tab "$env:USERPROFILE"`
- Build after fixes:
  `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1`
  `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1 --release`

## Suggested next steps
1. Ask the user to confirm taskbar visibility, nested search, the two theme
   colour bubbles, selection-dock centering, and the corner rim in Obsidian.
2. If search feels slow on a large volume, tune the debounce (150ms), result cap
   (2,000), or scanned-entry cap (250,000) in `App::refresh_search_entries` /
   `scanner::search_recursive`.
3. Keep the `WM_GETMINMAXINFO` subclass path in sync if window creation changes.
4. Next feature work: run `cargo test` and rebuild both profiles.
