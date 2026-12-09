# Pane

Pane is a high-speed, ultra-light Windows file manager intended to replace Windows File
Explorer. It is built with **Rust + Slint**, talks to the Win32/NT filesystem APIs
directly, and ships a two-tier Apple-style liquid-glass UI with the Pane visual asset-pack icons.

**Release binary:** `target\release\pane.exe` (v5.0, release build verified 2026-12-06)

```text
┌─────────────────────────────────────────────────────────────────────────────────────┐
│ ▣ Pane │ [tabs…] +                                               —   ▢   ✕          │ 36px
│ ← → ↑ ↻  [💻 This PC › S: › … › Pane ›]  +New Sort View Scale │◫ 👁 ⧉ ☾ ⚙│ [Search "Pane"…] │ 40px
├──────────────────┬─────────────────────────────────────────────────┬────────────────┤
│ THIS PC (bars)   │ Name   Size Share Attributes Type Date modified│ Details        │
│ Quick Access + 📌 │ ▓▓▓ thermal glass folder bars ▓▓▓               │ glass preview  │
│ pins · Recycle Bin│ …virtualized rows, 6 compact resizable columns… │ + CSV report   │
├──────────────────┴─────────────────────────────────────────────────┴────────────────┤
│ 142 items · 3 selected (12.4 GB) · 9 hidden/system surfaced · % of folder · 4 ms scan│
└─────────────────────────────────────────────────────────────────────────────────────┘
```

## What is implemented

### Shell chrome

- **Two-tier 36px + 40px glass header.** Row 1 is the tab/brand strip; row 2 unifies
  navigation, the pathway pill, compact icon-only dropdown buttons, icon toggles, and search.
  Brand art is a crisp `16×16px` mark; each horizontal tab is content-sized
  (`115–190px × 28px`, `6px` radius) with a `14px` folder icon, `12px` elided label, in-row
  `18×18px` close target with a centered `9px × 9px` glyph, and a `2px` bottom accent inset
  `10px`. The `+` new-tab control is a centered `26×26px` pill with a `12px` glyph, sharing the
  brand's vertical centerline. The New/Sort/View/Scale controls are
  centered `48×30px` glass pills (15px icon + 9px caret) that open **in-scene** frosted cards
  instead of native popup windows, so their 130ms entrance and hover feedback never wait on
  a secondary HWND; every toolbar toggle is `30×30px` with a centered `15px` icon. A floating
  selection dock is anchored bottom-center over the file area while items are selected, with
  Open, Cut, Copy, Paste, Rename, Delete, and Properties actions. It auto-fits its inner layout
  (zero dead space) as a `44px` pill with uniform `32×32px` icon-only buttons, full-name +
  shortcut tooltips, and `18px` dividers inside `6px` spacer wrappers so no hairline ever
  touches a button rim. Its visibility mode toggles between icons and hidden (persisted and
  also available in Settings), and it never shifts or obscures folder cards. Open with and
  permanent delete remain on the context menu and their shortcuts. Every action also remains
  on right-click menus and `Ctrl+X/C/V/Z/Y`, `F2`, `Delete`, `Alt+Enter`.
- **Compact glass context menu and toast pill.** The right-click menu auto-fits both axes to
  its content (`260–340px` wide, `30px` rows, `8px` row radius, `14px` icons, `12.5px` labels,
  `11px` shortcut hints at 50% opacity, and 1px group hairlines with 4px breathing room), so
  no label truncates and no dead band remains below the last item. Toasts are centered `38px`
  glass pills that auto-size to the status icon, message, and a strictly centered `24×24px`
  dismiss target with a `10px × 10px` `×`.
- **Theme picker on every right-click menu.** File, background, and sidebar menus all carry a `Theme — <preset> · Dark/Light` entry that names the live theme. Hovering opens a 248px flyout whose rows show two-tone colour swatches computed for the current light/dark mode, a check on the active preset, a light/dark switch row, a Glass effects toggle, the first saved custom themes with their own swatches, and a shortcut into Appearance settings. Selecting a preset saves immediately.
- **Zero-lag per-tab snapshots.** Every `Tab` owns its own `Rc<VecModel<FileRow>>` plus
  cached entries, sort/filter state, sizes, and selection. Switching or closing a tab only
  rebinds that model (no disk scan, no row rebuild, no string cloning on the UI thread);
  scans that finish while a tab is inactive build its model in the background event pump.
  A watcher refresh only resizes folders whose size is not already cached.
- **Custom caption + tabs** with Frameless Win32 window handling, Aero Snap, double-click
  maximize, and uniform `38×30px` Windows 11 caption buttons drawn with centered `12×12px`
  crisp vector glyphs (Minimize, Maximize/Restore, Close with `#E81123` hover). The `16×16`
  brand mark renders the real `Pane-Glass-Folder-Obsidian` (dark) /
  `Pane-Glass-Folder` (light) artwork with `image-fit: contain`.
- **Fail-safe startup visibility.** The shell content starts at opacity `1.0` (no delayed
  visibility gate), the window is explicitly shown before the first event-loop tick, and a
  short-lived launch thread plus the 16ms event pump call Win32 `ShowWindow(SW_SHOWNORMAL)` +
  `SetForegroundWindow` as soon as the HWND exists, so Pane cannot disappear behind other
  windows on first launch. A versioned per-session mutex (`Pane.SingleInstance.v5`) plus
  `WM_COPYDATA` forwarding makes a second `pane.exe` open its target path in a new tab of
  the existing window and raise it. Forwarding uses `SendMessageTimeoutW` with
  `SMTO_ABORTIFHUNG`, so a stale or hung older instance can never swallow a fresh launch;
  if the target does not answer, a new window starts instead. Settings schema v3 resets the
  legacy `start_minimized` flag once, and opening a folder (`pane.exe <path>`) or a requested
  tab always surfaces the window.
- **Frosted browser tabs** with a 1px specular rim, a restrained `#FFFFFF1F` active glass
  fill and `#FFFFFF24` rim instead of a full cyan box outline, animated hover/active
  transitions, a content-sized layout, an in-row `18×18px` close target with a centered `9px`
  glyph, and an animated `#0A84FF` bottom accent inset `10px`. New tabs keep the 160ms
  scale/fade entrance. Mouse drags are forwarded to the marquee rather than the tab scroller,
  so tab clicks and the `×` respond immediately.
- **Windows 11 Fluent Motion + monitor-matched pacing:** startup and navigation reveal
  (`180ms` fade, `y: 6px → 0`), row/header/sidebar hover and selection (`120ms`), thermal
  bars (`240ms` width, `220ms` color), accordion sidebars and details pane (`200ms`), new
  tabs (`160ms` scale/fade-in), dropdown/modal/context popovers (`110–150ms`, scale
  `0.96 → 1.0`), floating selection toolbar motion, hover-info-card fade/scale, and animated
  drag-target highlights, all on `cubic-bezier(0.2, 0, 0, 1)` and automatically bypassed when
  Windows Reduced Motion disables client-area animations. Slint's winit frame throttle asks
  the active monitor for its refresh rate, so these transitions are paced at 120 Hz/144 Hz/
  240 Hz instead of a fixed 60 Hz — Pane only has to keep each frame cheap.
- **Zero-hitch selection, drag & menu choreography.** Ctrl/shift selection and marquee drags
  now update only the rows whose `selected` bit changed (one model row per click, not a full
  re-format/re-sort), and marquee pointer moves that stay inside the same card are coalesced.
  Cut/copy/delete/rename visual states use a flag-only fast path, per-card animated drop
  shadows are gone (replaced by accent borders + the selection badge), the entire static
  backdrop is cached in one renderer layer, and floating panels use one `18px` shadow instead
  of animated blur. Popup windows, context menus, and the command palette therefore stay
  smooth while scrolling and hovering.
- **Per-Monitor V2 DPI awareness** is enabled before the HWND exists; UI zoom (`85–150%`)
  scales row heights, cards, and file text live.
- **Compact command pills:** `+ New`, `Sort`, `View`, and `Scale` are icon-only glass
  dropdowns: centered `48×30px` pills (15px primary icon + 9px caret, 9/8px side padding) so
  icons and carets never touch the pill border or neighbouring buttons. Every toolbar toggle
  is `30×30px` with its `15px` icon centered on both axes, a 120ms hover fill, a 0.92 inner
  scale, and a 1px pressed offset. Hover tooltips carry the full action name; no truncated
  `...` labels remain. The theme button shows a moon in Obsidian Dark and a sun in Frosted
  Light; Settings uses a distinct 8-tooth cog.
- **Left-packed glass pathway pill:** a static `This PC` anchor, per-level breadcrumb
  segments with `horizontal-stretch: 0`, 4px spacing and interactive `›` sibling dropdowns,
  click-empty-space (or `Alt+D` / `Ctrl+L`) raw-path editing, `Tab` autocompletion, and a
  right-aligned copy-path button. Clicking any empty part of the pill enters edit mode, and
  the typed text behaves like Explorer: existing folders navigate, files open with their
  shell association, `%USERPROFILE%`-style variables expand, and app names (`notepad`),
  URLs, `shell:` namespaces, and quoted program + arguments launch through `ShellExecuteEx`.
  Paths deeper than four levels collapse their earliest middle segments into a single
  `… ›` crumb, the pill clips at its own bounds, and the anchor/copy button hide on narrow
  windows, so text can never collide with `+ New`. Double-click the active crumb to edit.
  The dedicated 210px frosted search pill is flush with the pathway bar; its placeholder and
  `TextInput` both fill the full pill height with vertical centering, so glyphs stay on the
  horizontal axis. `Ctrl+F` focuses it and `Esc` clears it. While a query is active, an Explorer-style filter row (Kind / Date modified / Size chips) refines both the instant top-level matches and the recursive results. Queries filter the current listing
  instantly, then a debounced cancellable walk searches every subfolder and replaces the
  results; nested hits render as `name (relative parent)` so the leaf name stays readable.
- **Compact left-aligned columns:** `Name 260px`, `Size 84px`, `Share 72px`,
  `Attributes 84px`, `Type 112px`, `Date modified 136px`. `Name` no longer stretches to the
  far right. Every header uses identical `12.5px` `Segoe UI Variable Text` at weight 600 and
  owns its width plus a 1px right-edge splitter with strict minima
  (`180 / 75 / 68 / 75 / 95 / 125px`) and positive-delta resizing, so a drag can never
  invert, collapse a label into `...`, or push columns off-screen. When the viewport is
  narrower than the six columns, a clean horizontal pan bar scrolls header and rows
  together.
- **All icons are pixel-snapped Slint SVG `<Path>` vectors** (`24×24` viewbox, 1.75px
  rounded strokes, 16px toolbar/sidebar render size), modeled on Segoe Fluent Icons. No
  emoji/PUA glyphs are used anywhere in `.slint` UI strings, so no `□` tofu boxes appear.
  Typography defaults to `Segoe UI Variable Text`.
- **Apple-style liquid glass + frameless window:** `platform::enforce_frameless` strips the
  `WS_CAPTION`/`WS_SYSMENU` bits and disables DWM non-client rendering, so Windows can never
  paint its native minimize/maximize/close glyphs behind the custom titlebar (the gray
  duplicate icons that appeared when maximized). It is re-applied on startup, theme changes,
  maximize/restore, and the 400ms HWND pump. `main::translucent_selector` keeps the winit
  swapchain alpha-composited, and `platform::apply_obsidian_glass` requests
  `DWMSBT_TRANSIENTWINDOW` with Mica/legacy/Win10 fallbacks. The visible frost is a live
  in-scene **wallpaper vibrancy** layer: `capture_wallpaper_backdrop` reads the current
  Windows wallpaper, crops the central 72%, downscales it to 192px, box-blurs each RGB
  channel, and `grade_backdrop` lifts shadows, boosts saturation, and compresses the result
  into a soft Apple-style blue-gray glow. A pre-show GDI desktop capture remains as the
  fallback when the wallpaper is a solid color or unreadable. `GlassTokens` uses neutral
  10–55% alpha surfaces, Apple system blue (`#0A84FF` dark / `#007AFF` light), SF-style text
  (`#F5F5F7` / `#1D1D1F`), `#FFFFFF1F` rims, and `#1C1C1EEB` overlay glass. The backdrop is
  rendered live instead of cached, so wallpaper changes and theme regrades are always visible.

### View modes

| Mode | Shortcut | Layout |
| --- | --- | --- |
| Details | `Ctrl+Shift+6` | Tabular rows with thermal bars and resizable columns |
| Extra large icons | `Ctrl+Shift+1` | 186×176 cells with 112×92 frosted squircles and 48px artwork |
| Large icons | `Ctrl+Shift+2` | 158×154 cells with 96×80 squircles and 42px artwork |
| Medium icons | `Ctrl+Shift+3` | 126×132 cells with 76×64 squircles and 38px artwork |
| Small icons | `Ctrl+Shift+4` | 90×98 cells with 64×56 squircles and 28px artwork |
| List | `Ctrl+Shift+5` | Virtualized single-column 26px rows |
| Tiles | `Ctrl+Shift+7` | 240×56 rich horizontal cards |
| Content | `Ctrl+Shift+8` | 64px full-width rich rows |

Image files (`.png`, `.jpg`, `.ico`, `.webp`, `.bmp`, `.gif`, `.tiff`) and videos
(`.mp4`, `.mkv`, `.mov`, `.avi`, `.wmv`, `.webm`, `.mpg`, `.mpeg`, `.m4v`, `.flv`, `.3gp`)
receive asynchronous Windows shell thumbnails in every view, including a small 18px preview in
the Details list. Grid thumbnails are decoded at 224×140 and cached up to 256 RGBA entries inside the
45–75 MB working-set budget; failed files fall back to the type-specific glass file icon from the
visual asset pack. Videos
use a 16:9 filmstrip card with sprocket perforations and a play affordance when a shell frame
is available. Icon grids are top-left aligned (`cross-axis-line-alignment: start`) and share
the viewport width so cards never float in the vertical center.

View choices are isolated per folder. Changing Details/Large/Medium/Small/List/Tiles/Content
only updates the active folder and is persisted in `pane_settings.json` under `folder_views`;
tabs and the surrounding chrome are untouched.

All eight modes use the **Pane Visual Assets Pack** (`assets/icons/`): frosted glass folder
artwork (default, hidden, symlink), type-specific file artwork for images, video, audio,
PDF, code, web, archives, executables, text, config, and DLLs, plus the full toolbar,
sidebar, drive, view-mode, and context-action icon set. Shell thumbnails still take
precedence for images and videos.

### Sidebar

- **Navigation order matches Explorer:** `THIS PC` drives are pinned to the top-left, followed
  by the customizable `QUICK ACCESS` list. The old `FOLDERS` tree section is removed, freeing
  the lower half of the sidebar for additional pinned folders.
- The `QUICK ACCESS` header has a pin button that adds the current folder. Right-click any
  Quick Access entry for **Remove from Quick Access**; built-in folders are hidden through a
  persisted `hidden_quick` list, while custom entries are removed from `pins`. Re-pinning a
  folder restores it.
- **Recycle Bin** is always available at the bottom of Quick Access and opens
  Pane's native Recycle Bin panel (see File operations). Right-clicking a
  drive in the sidebar adds **Eject** for removable/optical media next to
  Open and Properties.
- Three modes with a snappier 170ms width animation: **Expanded**, **Compact 52px icon rail**
  (hover tooltips), and **Fully hidden** (edge button restores).
- Drag-to-resize handle clamped to `170–380px`; the width animation is disabled while
  dragging so the splitter tracks the pointer 1:1. Mode and width persist.
- Quick Access supports pinning **folders and files**, unpinning, reordering up/down, and
  drag-and-drop onto the Quick Access header to pin. Pins persist in
  `.local/pane_settings.json`.
- Active Quick Access items and the current drive use a luminous glass fill, a 1px accent
  border, a top specular sheen, and a 3px glowing left accent bar. A drive stays highlighted
  while the active folder is anywhere on that volume.
- This PC drives show thermal capacity bars anchored strictly at `x: 0`, so usage fills
  left-to-right instead of growing out from the middle of the track.

### Thermal storage spectrum

Rust computes a smooth six-tier spectrum in `src/ui/thermal_color.rs`:

| Tier | Share | Color |
| --- | --- | --- |
| 1 | 0–5% | Emerald `#10B981` |
| 2 | 5–15% | Teal `#06B6D4` |
| 3 | 15–30% | Sky Blue `#3B82F6` |
| 4 | 30–50% | Indigo `#6366F1` |
| 5 | 50–75% | Amber `#F59E0B` |
| 6 | 75–100% | Crimson `#EF4444` |

The same palette drives folder-row bars, drive capacity bars, inspector thermal share, and
sub-allocation breakdown bars. Bars render as translucent luminous glass with a vertical
sheen, a 1px glowing top highlight, and a solid thermal leading edge, with `240ms`
`cubic-bezier(0.2, 0, 0, 1)` width animation and `220ms` ease-out color morphing. Bars
scale by **% of current directory** or **largest sibling** via either the status-bar pill
or the **Scale ▾** menu.

### Rows, hover, and selection

- Hovering a row paints a frosted glass highlight (`#ffffff0f` dark), with 1px top and
  bottom hairlines (`#ffffff1c`). After a 360ms hover delay, a glass info card shows the
  item's name, type, size, modified date, attributes, and full path, mirroring Explorer's
  hover details without opening the inspector.
- Selecting a row applies a luminous cyan glass fill (`#38bdf824`), a `#38bdf866` border,
  and a 3px glowing left accent bar. Icon cards, tiles, chips, and content rows share the
  same visual language. Clicking blank viewport space deselects everything.
- **Double-clicking an item's name** starts a focused, in-place `TextInput` over the filename
  in every one of the eight view modes; double-clicking the icon/preview still opens it.
  A valid commit flashes an emerald success border, an invalid name flashes red and plays a
  damped `-4 → +4 → -2 → 0px` shake, and clicking elsewhere or pressing `Esc` cancels.
  `F2`, `Alt+Enter`, and the context-menu Rename item remain available.
- Selection transitions paint a cyan glass fill, a `#38bdf899` accent border, and a 3px
  glowing left accent bar; grid cards also scale a corner selection badge from `0.6 → 1.0`.
  Multi-select and marquee updates touch only the rows whose state changed, so a 120 Hz
  pointer stream never triggers a full folder re-format.

### File operations

- Cut / Copy / Paste with conflict-safe names, `Ctrl+Z` / `Ctrl+Y` undo-redo for rename,
  move, new folder, new file, and drag-move operations. Copy/Cut publishes real `CF_HDROP`
  file data plus the Windows `Preferred DropEffect`, so clipboard contents paste into Explorer
  and other file managers; Pane can also paste files copied from Explorer.
- The contextual selection dock exposes Open, Cut, Copy, Paste, Rename, Delete, and
  Properties as uniform icon-only `32×32px` buttons in a `44px` auto-fit pill anchored
  bottom-center over the file view, with frosted hover tooltips that carry the action name
  and shortcut. Its `18px` group dividers sit inside `6px` spacer wrappers so they never
  clip a button rim. It animates in after a selection (`y` slide + fade, 180ms) and stays
  hidden during rubber-band dragging so the viewport never shifts under the pointer. Open
  with and permanent delete remain available in the context menu and via shortcuts.
- Delete sends items to the **Recycle Bin** through a COM-initialized shell operation;
  `Shift+Del` permanently deletes. Native **Windows Properties** dialog via
  `ShellExecuteExW` (`Alt+Enter`).
- **Compress to ZIP** uses the Windows `Compress-Archive` cmdlet and creates a unique archive
  name in the active folder; **Extract here** unpacks a selected `.zip` beside the archive.
  **Create shortcut** writes real `.lnk` files through `WScript.Shell`, and **Send to** copies
  the selection to Desktop, Documents, or Downloads.
- **Rubber-band multi-selection** works from blank space in Details, List, Content, icon, and
  tile views. It uses the active view's scroll offset and card/row geometry, supports Ctrl-drag
  additive selection, and draws the translucent accent selection rectangle. Pointer moves now
  update only the rows whose selected flag changed; the heavy filter/sort/format rebuild and
  full status recomputation are deferred until release, keeping drag selection smooth.
- Context menus are now **in-window glass overlays**, not separate popup windows, so
  pointer movement can never dismiss them and every row's click reaches its action. They
  open at the click point, clamp to the window, scroll when tall, and close on an outside
  click or Escape. The old silver top hairline is gone. Right-click menus include Open,
  Open in new tab, Folder view, Send to, Open with, Cut/Copy/Paste, Rename, Delete,
  Delete permanently, Compress to ZIP, Extract here, Create shortcut, Pin, Copy path,
  Terminal, `.paneignore`, rescan, visibility toggles, and Properties.
- **Open Terminal Here** launches `wt.exe -d <path>` and falls back to PowerShell.
- **Copy full path** copies the selected item path; `Ctrl+Shift+C` falls back to the current
  folder when nothing is selected.
- Right-click menus for items and empty backgrounds include Open / Open in new tab, native
  **Open with…**, cut/copy/paste, rename, recycle/permanent delete, pin/unpin, copy path,
  terminal, `.paneignore`, compress/extract/shortcut, send-to, rescan, visibility toggles, and
  Windows Properties. The sidebar menu adds Quick Access removal and pin reordering.
- **Drag and drop** between rows, breadcrumbs, tabs, drives, and Quick Access using Slint
  native `DragArea`/`DropArea`; in-app moves update the undo stack. Folder cards/rows,
  sidebar places, drives, tabs, and breadcrumb segments animate an accent drop highlight
  while an accepted file drag hovers over them.

- **Native Recycle Bin panel.** Clicking Recycle Bin in Quick Access (or typing `shell:RecycleBinFolder` in the address bar) opens a draggable, Explorer-style bin: command toolbar (Restore, Restore all, Delete, Empty bin), a filter box, and a sortable table (Name, Original location, Type, Size, Date deleted) with checkbox multi-selection (Ctrl/Shift-click, header select-all). Single-click selects — it never restores — double-click restores, and right-click offers Restore, Delete permanently, Open original folder, Copy original path, and Properties. Permanent deletes and Empty bin ask first; restoring over an existing file pauses with Keep both / Replace / Skip. The panel remembers its dragged position (double-click the header to recentre), and `Esc` unwinds menu → dialog → panel. Shortcut files also gain **Open file location**, and removable drives in the sidebar gain Explorer's **Eject**.

### Details inspector and previews

- Hide/show with the toolbar Details button or `Alt+P`; the pane collapses to `0px` and
  expands to its saved width with a `200ms` animated accordion.
- A 5px left-edge drag handle resizes the pane between `240–500px` (animation paused while
  dragging). Dragging left widens the pane, dragging right narrows it, and the width
  persists in `pane_settings.json`.
- Exact byte count (`11,703,828,480 bytes` style), Created / Modified / Accessed times, and
  full NTFS flags (`ARCHIVE`, `HIDDEN`, `SYSTEM`, `READONLY`, `REPARSE_POINT`, …).
- **Text/code preview** for the first 4 KB of source, config, log, and dotfiles; **image
  thumbnails** (PNG/JPEG/ICO/WebP/BMP/GIF/TIFF) decoded asynchronously through the Windows
  shell thumbnail API.
- Folder view shows thermal share, immediate children counts, top sub-allocations, and an
  **Export size report** action writing CSV to `.local/reports/`.

### Visibility

- Hidden, system, dotfile, and reparse-point entries are visible by default with badges.
- The **Visibility & `.paneignore` drawer** toggles attribute classes and lists/adds/
  removes glob rules in the current folder’s `.paneignore`.
- **Crash fix:** toggling any visibility class (or adding/removing a `.paneignore` glob)
  first resets `selected-index = -1`, `hovered-index = -1`, clears the row selection/anchor/
  cursor, and closes every row-level popover. The filter/rescan is then dispatched through
  `slint::invoke_from_event_loop` behind an atomic pending flag and a `try_borrow_mut()`
  guard, so no checkbox callback ever mutates a `VecModel` while a selection or `RefCell`
  borrow is live. The list rebuilds smoothly in one coalesced pass.

### Keyboard

`Ctrl+T` new tab · `Ctrl+W` close tab · `Ctrl+Tab` cycle · `Ctrl+F` search ·
`Alt+D` / `Ctrl+L` address · `Ctrl+B` cycle sidebar · `F5` rescan · `Alt+Up` up ·
`Alt+Left/Right` history · `Enter` open · `Ctrl+Enter` open in new tab ·
`Backspace` up · `F2` rename · `Del` recycle · `Shift+Del` permanent ·
`Ctrl+Shift+N` new folder · `Ctrl+N` new file · `Ctrl+Z/Y` undo/redo ·
`Ctrl+Shift+C` copy path · `Alt+Enter` properties · `Alt+P` details ·
`Ctrl+K` / `Ctrl+P` command palette · `Ctrl+Shift+1..8` Explorer view modes ·
`Ctrl+Plus` / `Ctrl+Minus` UI zoom · `Ctrl+0` reset zoom · `Ctrl+Wheel` step views/zoom ·
`Ctrl+Shift+T` reopen closed tab · `Ctrl+E` focus search (alias of `Ctrl+F`).
Right-clicking the Back/Forward buttons opens the tab's navigation history
(Explorer parity); the View menu and Settings → Layout can hide known file
extensions like Explorer's Folder Options.

## Build, test, and run

All build outputs, Cargo registry/cache, and temporary files stay inside this repository
when using the scripts (`CARGO_HOME=<repo>/.cargo`, `target-dir=target`, temp in `.local`).

```powershell
.\scripts\build.ps1              # debug build
.\scripts\build.ps1 --release    # optimized build (LTO, panic=abort, strip)
.\scripts\run.ps1                # run target\debug\pane.exe
.\scripts\bench.ps1              # optional telemetry harness
```

Plain Cargo also works and uses the existing cache:

```powershell
cargo build --release
cargo test
target\release\pane.exe
```

The default build compiles both renderers. FemtoVG is selected first; if the GPU driver
cannot create a surface, Pane falls back to the bundled software renderer instead of
vanishing into the taskbar:

```toml
slint = { version = "1.19", default-features = false,
          features = ["backend-winit", "compat-1-18", "std"] }
# pkg features: default = ["renderer-femtovg", "renderer-software"]
```

### Memory budget

The Release-mode working-set target is now **45–75 MB** (still less than half of a
typical Explorer window at ~145 MB). The extra headroom keeps crisp high-DPI RGBA icons,
shell thumbnails (256 cached), layered glass surfaces, and GPU animation state resident so
buffers are not starved or paged out mid-animation. `platform::trim_working_set_if_needed`
only invokes `SetProcessWorkingSetSizeEx` when the process exceeds the 75 MB cap; minimize
still performs an explicit trim. The old `< 35 MB` cap is retired.

The software renderer can also be forced explicitly:

```powershell
target\release\pane.exe --renderer software
```

### CLI

```text
pane.exe [path]                  Open Pane at a directory (defaults to the user's home).
pane.exe --tab <path> ...        Open one or more extra tabs (repeatable; skips session restore).
pane.exe --renderer <name>       Renderer: femtovg (preferred) or software (bundled fallback).
pane.exe --bench [path]          Headless scanner benchmark; prints timing + working set.
pane.exe --version               Print version.
```

Pane is single-instance per session: launching `pane.exe <path>` while it is already
running forwards the path over `WM_COPYDATA`, opens it in a new tab of the existing window,
and raises that window.

## Installer and default file manager

`scripts/install_pane.ps1` builds/copies `pane.exe` plus `assets/ico`, can create Start
Menu / Desktop shortcuts, and can register Pane for folder opens. It is portable by
default (`-InstallDir .local\install`).

```powershell
.\scripts\install_pane.ps1 -Build
.\scripts\install_pane.ps1 -Build -Shortcuts
.\scripts\install_pane.ps1 -Uninstall
```

Runtime integration is also available in the **First-Run Setup Wizard** and
**Settings → System Integration**:

- `HKCU\Software\Classes\Folder\shell\open\command`
- `HKCU\Software\Classes\Directory\shell\open\command`
- `HKCU\Software\Classes\Drive\shell\open\command`

All writes are HKCU-only, need no elevation, and are reversible with
**Restore Windows File Explorer as default**. The optional Win+E interception uses a
low-level keyboard hook while Pane is running and stops when disabled or when Pane exits.

Windows icon resources:

- Resource id **1 / primary executable + Dark taskbar icon:** `Pane-Glass-Folder-Obsidian.ico`
- Resource id **2 / Light taskbar icon:** `Pane-Glass-Folder.ico`

Both are embedded by `build.rs`; the Slint titlebar brand mark and `WM_SETICON` swap at
runtime with the theme.

## Portable state

| File | Contents |
| --- | --- |
| `.local/pane_settings.json` | Theme, sidebar mode/width, six column widths (Name, Size, Share, Attributes, Type, Date modified), global view fallback, per-folder `folder_views`, UI zoom, details-pane width, Quick Access pins, density, first-run, integration toggles |
| `.local/pane-state.txt` | Tabs, active tab, per-tab sort, inspector/scale/visibility filters |
| `.local/reports/` | Folder size CSV exports |

Override paths with `PANE_SETTINGS_FILE` and `PANE_STATE_FILE`. In a portable install the
files live beside `pane.exe`.

## Architecture

```text
Pane/
├── build.rs                 slint-build UI compilation + winres .ico embedding (Obsidian primary)
├── Cargo.toml               Rust 2024; slim Slint features; LTO/fat, panic=abort, strip
├── assets/
│   ├── ico/                 Glass Folder (light + obsidian) app icons
│   ├── png/                 runtime icon sizes
│   └── svg/                 source vectors
├── scripts/
│   ├── build.ps1 / build.sh self-contained build helpers (local CARGO_HOME)
│   ├── run.ps1
│   ├── bench.ps1            optional scanner/window telemetry
│   └── install_pane.ps1     install, shortcuts, HKCU default-manager registration
├── ui/
│   ├── main.slint           two-tier glass chrome, layered folder/file artwork, all eight
│   │                        Explorer view modes, Fluent motion, previews, palette, wizard
│   └── theme.slint          Light "Frosted Glass" / Dark "Obsidian Glass" tokens, glass
│                            gradient brushes, row hover/selection colors, UI zoom
└── src/
    ├── main.rs              entry point, Per-Monitor V2 DPI setup, CLI, renderer selection
    ├── app.rs               tabs, selection, view modes/zoom, undo/redo, drag-drop, previews,
    │                        deferred visibility/.paneignore model refresh
    ├── bench.rs             headless scanner benchmark + telemetry
    ├── default_manager.rs   HKCU registration + optional Win+E hook
    ├── format.rs            byte/count/date/exact-byte formatting
    ├── ops.rs               copy/move/rename/delete/properties/terminal operations
    ├── platform.rs          HWND tracking, DPI + animation queries, DWM Acrylic/Mica, icon swap,
    │                        clipboard, conditional 75 MB working-set trim
    ├── preview.rs           text previews + shell thumbnails (full and 224×140 grid cards)
    ├── session.rs           portable tab/sort session state
    ├── settings.rs          portable JSON chrome/pin/integration settings, six column widths
    ├── ui/
    │   ├── mod.rs
    │   └── thermal_color.rs six-tier thermal spectrum + interpolation
    └── fs/
        ├── mod.rs
        ├── scanner.rs       FindFirstFileExW large-fetch enumeration + NTFS metadata
        ├── drives.rs        drive capacity + known-folder Quick Access
        ├── visibility.rs    .paneignore glob engine + attribute filters
        ├── sizer.rs         async recursive folder sizing + LRU cache
        └── watcher.rs       ReadDirectoryChangesW live refresh
```

### Filesystem and memory design

- Enumeration uses `FindFirstFileExW` with `FindExInfoBasic` and
  `FIND_FIRST_EX_LARGE_FETCH`; all entries are surfaced and annotated.
- Sizing runs on a worker pool off the UI thread, skips reparse points, streams partial
  totals, and caches by `(volume_serial, file_id, mtime)`.
- File rows no longer store a full path string per row; selection, opening, and drop
  targets resolve through the tab’s entry index. Details and Content use `ListView`
  virtualization; icon/list/tile modes use a responsive `FlexboxLayout` flow with capped
  asynchronous thumbnails (`224 × 140`, max 96 in-flight per view, 256 RGBA thumbnails cached).
- UI updates are coalesced in the 80ms event pump with per-row dirty diffing.
- Visibility toggles and `.paneignore` edits are model-safe: transient row focus is reset
  first, the update is posted through `slint::invoke_from_event_loop`, and an atomic pending
  flag plus `try_borrow_mut()` guarantee the `VecModel` is never mutated inside a Slint UI
  callback. The 80ms pump is a fallback if the event-loop dispatch is rejected.
- After a scan settles, `SetProcessWorkingSetSizeEx` runs only if the process is above the
  75 MB soft cap; minimize also trims. The Release target is 45–75 MB.
- Release profile: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`,
  `strip = true`.

## Performance telemetry (last measured run)

Measured on Windows 11 build 26200, Ryzen 7 5700X, 1920×1032, using an earlier release build.
The v4.0 startup/glass/tab-caching pass did **not** run GUI, screenshot, or benchmark probes,
so launch and working-set numbers below are historical reference values rather than new
measurements.

| Metric | Target | Last measured (historical) | Windows Explorer |
| --- | --- | --- | --- |
| Directory listing (19 entries) | < 5 ms | 0.089 ms best / 0.103 ms avg | 80–300 ms |
| Headless scanner working set | — | 8.9 MB | — |
| Cold launch to visible window | < 50 ms | 802 ms (FemtoVG + NVIDIA GL) | 0.9–1.5 s |
| Working set after 2 s | **45–75 MB** | 115.1 MB before trim | 80–160 MB |
| Working set after idle trim | **45–75 MB** | 0.6 MB | 80–160 MB |
| Task Manager private WS after trim | **45–75 MB** | 0.3 MB | — |
| Private commit | — | 158.7 MB | — |
| Summed Explorer working set (reference) | — | 353.8 MB | — |

The 45–75 MB budget is a soft Release target. Private commit remains high because the
NVIDIA OpenGL driver keeps large allocations for FemtoVG; a `renderer-software` build
avoids that GL footprint and was historically ~32 MB total working set. Re-measure on the
deployment machine if exact current numbers are required.

## Milestone status

- [x] M0 — Self-contained workspace, local Cargo cache, README governance.
- [x] M1 — Rust + Slint scaffold, winres icons, theme tokens.
- [x] M2 — NT scanner, reparse guards, async sizing, LRU cache, watcher.
- [x] M3 — `.paneignore` glob engine and visibility filters.
- [x] M4 — Full Slint UI: tabs, breadcrumbs, sidebar/tree/drives, virtualized list.
- [x] M5 — Release benchmark pass and renderer profiles.
- [x] M6 — Interaction polish: drag-and-drop, selection, context menus, keyboard map.
- [x] v2.0 Phase 1 — Obsidian primary icon, vector-only Fluent icons, Segoe Variable text.
- [x] v2.0 Phase 2 — Glass pathway bar, search box, aligned/resizable columns, sidebar
      modes, drag-resize, Quick Access pinning.
- [x] v2.0 Phase 3 — Six-tier thermal spectrum across rows, drives, inspector, breakdowns.
- [x] v2.0 Phase 4 — Command bar, undo/redo, Recycle Bin + permanent delete, native
      properties, terminal, path copy, DnD, previews, `.paneignore` drawer, palette.
- [x] v2.0 Phase 5 — First-run wizard, HKCU default-manager registration, Win+E hook,
      installer script, RAM trimming, release build.
- [x] v3.1 — Per-Monitor V2 DPI + live UI zoom, all eight Explorer view modes with
      Ctrl+Shift shortcuts and Ctrl+Wheel, Fluent motion (startup/navigation/dropdowns/
      thermal bars/accordion panes), resizable details pane, clean animated tabs, Sort/View/
      Bar Scale dropdowns, glass chrome pass, thumbnail cards, unclipped status bar.
- [x] v3.2 — Focused visual/layout/stability overhaul: model-safe visibility and
      `.paneignore` toggles, compact six-column layout with positive-delta 8px splitters and
      horizontal pan, 38px + 44px two-tier glass header with the action row removed, brand
      artwork in the tab strip, left-packed breadcrumb pill, compact dropdown/toggle/search
      cluster, layered glass theme, color-coded file badges, multi-layer folder art in all
      eight modes, 200ms `240–500px` details pane, expanded 60–120 fps motion, and the
      45–75 MB working-set target.
- [x] v4.0 — True frosted-glass + zero-lag pass: fail-safe first-launch reveal with
      `ShowWindow`/`SetForegroundWindow`, single-instance `WM_COPYDATA` tab forwarding,
      Windows 11 Acrylic (`DWMSBT_TRANSIENTWINDOW`) with Mica/Win10 fallbacks, fully
      translucent glass surface tokens, per-tab cached `VecModel` snapshots for instant
      tab switch/close, 42px top bar with fixed-width dropdowns, deep-path `…` elision,
      46×36px crisp caption glyphs, left-anchored drive/progress bars, distinct moon/sun
      and cog icons, 12.5px column headers, compact column defaults, and a clean
      `cargo build --release` with zero warnings.
- [x] v5.0 — Interaction and utility pass: versioned single-instance mutex with
      `SendMessageTimeoutW` forwarding fallback, explicit pre-loop window show, settings v3
      startup-minimized reset, topmost tab close hit target, full-height search input,
      contextual selection toolbar, hover Folder view / Send to flyouts, Compress to ZIP,
      Extract here, Create shortcut, Send to, and a brighter low-contrast frosted backdrop
      without black blotches.
    - [x] v5.1 — Explorer parity pass: theme swatch flyout on file/background/
          sidebar right-click menus naming the live preset + mode, modern
          Recycle Bin (draggable panel, sortable table, multi-select restore/
          delete, filter, confirmations, Keep both/Replace/Skip conflicts),
          search Kind/Date/Size filter chips, hide-extensions option, Back/
          Forward history menus, Ctrl+Shift+T reopen-closed-tab, Open file
          location for shortcuts, drive Eject, and persisted window geometry.

## Known follow-ups

- Virtualize the icon/tile/list `FlexboxLayout` flows for folders with tens of thousands of
  entries; Details and Content are already virtualized.
- Remaining Explorer gaps: expandable folder tree in the sidebar, Group by,
  a choose-columns picker (Created/Accessed), multi-file batch rename, and
  browsing inside zip archives without extracting.
- Re-measure final private commit on the deployment machine; the FemtoVG/OpenGL driver
  footprint is host-specific.
- Optional elevated MFT path (`FSCTL_ENUM_USN_DATA`) for whole-volume sizing.
- Snap Layouts flyout on maximize hover.
- Explorer shell-extension context-menu entries (Pane currently ships its own menu).
- UI smoke tests through a Slint headless harness.

## Changelog

- **2026-12-09 — Explorer parity: theme everywhere, modern Recycle Bin, search filters.**
  Right-click menus for files, empty space, and sidebar items now carry
  `Theme — <preset> · Dark/Light` with a two-tone swatch flyout (active-preset
  check, mode switch, glass toggle, saved custom themes, Appearance shortcut).
  The Recycle Bin became a draggable Explorer-style panel: sortable/filterable
  table, checkbox multi-selection, Restore/Restore all/Delete/Empty toolbar,
  row context menu (Open original folder, Copy path, Properties), double-click
  to restore, confirmation dialogs, and Keep both / Replace / Skip restore
  conflicts. Also added search Kind/Date/Size chips, hide-extensions (View
  menu + Settings → Layout), Back/Forward right-click history menus,
  Ctrl+Shift+T reopen-closed-tab, Open file location for `.lnk` files, drive
  Eject, Ctrl+E search focus, and persisted window geometry. Bin listing now
  enumerates local drives only, skips orphaned `$I` records, clears read-only
  payloads before permanent delete, and restores across volumes when needed.
  Tests: 29 passed.

- **2026-12-08 — Fix clipped content and dead resize grips after leaving full screen.** A
  top-edge drag from a maximized window restored the window rect but left winit's client
  rect pinned to the monitor work area (`WM_NCCALCSIZE` maximized branch), so the top of the
  scene was cut and Slint's resize hit zones no longer matched the frame until restart. Pane
  now intercepts `WM_NCCALCSIZE` so the client area always equals the window, uses native
  `WM_NCHITTEST` edge detection for the 8px resize border, re-delivers the final client size
  on `WM_EXITSIZEMOVE`, and only touches DWM when the maximize state actually changes.
  Consecutive edge resizes now work (1920x1032 max → 1920x832 → 1920x732) with the titlebar
  and content intact.

- **2026-12-08 — Native rounded window, theme flyout, safer maximize transitions.** The
  window now uses DWMWCP_ROUND while windowed or snapped and switches to square
  (DWMWCP_DONOTROUND) when maximized, matching Explorer; the DWM border stays suppressed so
  no square outline leaks through. Maximize/restore no longer rewrites the window style
  mid-transition (attribute-only updates), which keeps drag-resize stable right after
  leaving full screen, and corners/border are re-asserted on every size/DPI change. The
  background right-click menu gains a **Theme** flyout listing every preset (including
  Emerald Gold and Celestial Star) plus a **Glass effects** toggle.

- **2026-12-08 — Dual-tone themes and a solid (glass-free) mode.** Added two living presets,
  **Emerald Gold** and **Celestial Star**, where a second partner accent drives gradients,
  aurora sweeps, selection states and the wash so the theme reads as two colours instead of
  one. Added a **Glass effects** switch in Appearance: turning it off swaps every glass token
  for an opaque solid ramp (canvas, chrome, cards, popovers, surfaces), hides the captured
  desktop layer, and boosts the accent wash so solid themes stay vivid. The preference is
  persisted as `glass_effects` in settings.

- **2026-12-08 — Square glass edge, draggable pins, reliable Recycle Bin.** Removed the
  root glass rim whose 14px radius drew rounded arcs over the square window, and let the
  titlebar/command-bar sheen bleed to the frame edge so no 1px strip reads as an outline.
  The square corner preference and suppressed DWM border are re-asserted on `WM_SIZE` and
  DPI changes, so the frame stays clean during and after manual resizes. Quick Access pins
  can be dragged up/down to reorder them; the order persists in settings and a normal click
  still navigates. The Recycle Bin panel entrance is timer-driven instead of relying on
  element init ordering, so it always opens visibly.

- **2026-12-08 — Start-minimized removed; Pane always opens visibly.** The option made
  launches look like a crash: Pane has no tray icon, so a minimized start left only a
  taskbar entry. Startup now ignores `start_minimized`, the first-run wizard and System
  settings no longer offer it, and existing configs are forced back to `false`.

- **2026-12-08 — Square edges, Refract everywhere, resilient minimize, draggable Recycle Bin.**
  Switched the window to `DWMWCP_DONOTROUND` and removed the custom window region so manual
  resizing is stable and the square frame matches Windows. Archives now open in Refract on
  double-click, from the selection dock, command palette and context menu. Start-minimized now
  reveals the window before `SW_SHOWMINIMIZED` so the taskbar entry is always restorable, and
  the Recycle Bin became a modern draggable glass panel with an entrance animation, hover rows
  and a grip header.

- **2026-12-07 — Living themes, Refract integration, native Recycle Bin, and safe rename.**
  Added a second luminous accent tone, gradient tab/selection accents and two slow-breathing
  aurora layers so every preset and custom theme has depth. The window is clipped to a
  rounded region for a guaranteed clean silhouette. Rename now preserves the file type by
  default, with a separate **Rename (File Type)** command (Shift+F2). The context menu gains
  **Open in Refract**, **Extract here/to/… (Refract)** and **Compress with Refract…** using
  Refract's `--extract*` / `--compress-open` verbs. Clicking Recycle Bin now opens Pane's own
  bin overlay with restore, permanent delete, empty and refresh instead of launching Explorer.
  A per-user Inno Setup installer registers Pane for Folder/Directory/Drive, creates only a
  Start Menu shortcut, and the release assets are `pane.exe` + `Pane-setup-5.0.0.exe`.

- **2026-12-07 — Work-area maximize, recursive search, full-colour themes, and clean glass edges.**
  Maximizing now clamps to the monitor work area via `WM_GETMINMAXINFO`, so the taskbar
  stays visible; the window no longer forces `WS_POPUP` and keeps winit's framed styles for
  snap. Custom themes now expose full HSV colour bubbles for both the accent and the overall
  glass tint, persisted as `custom_base`/`base` with legacy themes falling back to their
  accent. Removed the edge-touching titlebar and command-bar specular rims so the rounded
  corners carry no grey outline. Fixed selection-dock glyphs drifting 8px inside their hover
  pill (hidden fallback icons no longer consume layout space), made search text hide its
  placeholder immediately, and added debounced, cancellable recursive subfolder search with
  `name (parent path)` result labels. Verification: 21 passing tests plus live captures of
  restored/maximized frames, recursive `cargo` results, the theme pickers, and the clean
  rounded glass edges.

- **2026-12-07 — Borderless rounded glass frame.** Added
  `platform::suppress_window_border`, which sets `DWMWA_BORDER_COLOR` to
  `DWMWA_COLOR_NONE` and re-asserts it at startup, on theme changes, after
  frame-style rewrites, and on maximize/restore. DWM's square 1px window border
  no longer draws over the rounded Obsidian corners or across the top glass rim
  above the titlebar. Verification: debug and release builds; live desktop
  captures at 100% scale show clean rounded corners on all four edges and no
  stray top-edge line. All 20 unit tests pass.

- **2026-12-07 — Resize-safe shell and theme-wide accent spreading.** The details
  inspector now auto-hides below 1000px and the search pill below 980px, so the
  `800x600` minimum keeps the file grid and command bar intact instead of
  overlapping panes. Folder artwork now uses a neutral glass base with a live
  accent tint, and the brand, tab, sidebar, drive, and section icons plus the
  full-window glass wash follow the selected preset or custom accent. Verification:
  debug builds plus visual resizes from `800x600` to `1400x900` and dark/light
  accent sweeps.

- **2026-12-06 — Apple liquid-glass theme, caption de-duplication, and dock/menu polish.**
  Added `platform::enforce_frameless` to strip native caption styles and disable DWM
  non-client rendering, eliminating the gray duplicate minimize/maximize/close glyphs when
  a window is maximized or snapped. Replaced the blue-slate token set with an Apple-style
  neutral glass palette: `#0A84FF`/`#007AFF` accent, `#F5F5F7`/`#1D1D1F` text,
  `#FFFFFF1F` rims, and `#1C1C1EEB` overlay glass, with 10–55% alpha chrome so the desktop
  contributes real color. Added a wallpaper-based vibrancy backdrop (central 72% crop,
  192px downscale, per-channel box blur, saturation/contrast grade) with a desktop-capture
  fallback, and removed the backdrop cache so the image actually renders. Rebuilt the
  selection dock as a centered 44px pill with transparent 32×32 actions and 18px hairline
  dividers in 8px wrappers; widened the context menu to `260–340px` so no label truncates;
  and replaced the full-width toast with a centered 38px glass pill. Removed the stray
  titlebar dividers that clipped into the caption area. Verification: plain
  `cargo build --release` — zero errors.

- **2026-12-06 — Obsidian glass transparency, content-sized chrome, and floater fixes.**
  Enabled a true alpha-composited winit swapchain in `main.rs` via
  `BackendSelector::with_winit_window_attributes_hook(|attrs| attrs.with_transparent(true))`
  (new `unstable-winit-030` Slint feature), and renamed the DWM acrylic routine to
  `platform::apply_obsidian_glass`. Replaced every navy-tinted surface token with neutral
  carbon/obsidian glass: `canvas-tint` `#06070AA6`, `chrome-glass` `#090B108C`,
  `glass-border` `#FFFFFF18`, `glass-border-highlight` `#FFFFFF2E`, `accent-border`
  `#38BDF888`, and `overlay-glass` `#080A0FE8`, with matching light-frost values. Rebuilt the
  top tabs as
  content-sized horizontal pills (`115–190px × 28px`, 14px icon, 12px elided label, 18×18
  close, 2px/10px-inset accent) under a 36px titlebar with a 26×26 new-tab button. Moved the
  selection dock to the bottom-center of the file area, bound its width to its layout, and
  normalized actions to 30×30 with 18px dividers inside 6px wrappers. Compacted the right-click
  menu to 28px rows and auto-fitted `190–235px` width / content height with 3px-margin
  hairlines. Rebuilt the toast as a content-sized 34px centered pill with a status icon and a
  centered 22×22 dismiss target. Verification: plain `cargo build --release` after the pass.

- **2026-12-06 — Phase 1 alignment, GlassTokens, and 120 Hz interaction pass.** Retuned the
  shell to the phase-1 geometry: a `38px` tab/brand strip (16px mark, 30px bounded tabs with
  in-row 20×20 close targets, 2px/10px-inset active accent, 28×28 new-tab, 38×30 caption
  buttons) and a `40px` command row (30×30 navigation pills spaced 4px, 30px pathway pill
  with 10px chevrons and 24×24 edit/copy, 48×30 dropdown pills, 30×30 toggles spaced 5px,
  210×30 search pill). Grid squircles now anchor their thermal bar flush to the card's
  bottom edge, and the floating selection bar is strictly icon-only (`34×32px` actions,
  12/10px count padding, 1px group dividers, full action+shortcut tooltips). Added the
  `GlassTokens` material global (canvas/chrome/card/hover/selected/rim/accent/overlay) and
  native `apply_glass_backdrop` with DWM Acrylic → Mica → Win10 acrylic fallbacks, applied
  at startup and on every theme toggle. The root Window is transparent with a cached in-scene
  frost fallback. Rename is now a focused in-place `TextInput` in all five item surfaces with
  emerald success flash, damped error shake, and 120ms entrance. Performance: clicks and
  marquee drags update only changed rows; transient cut/copy/delete/rename flags use a
  flag-only model pass; empty marquee moves/indices are coalesced; per-card animated drop
  shadows were removed; static backdrop layers are cached in one renderer layer; overlay
  shadows are a single 18px pass; HWND polling no longer enumerates windows every 400ms; and
  the event pump runs at 16ms. Slint's winit frame throttle already follows the active
  monitor's refresh rate (120/144/240 Hz). Verification: `cargo check` after every edit pass
  and plain `cargo build --release` at completion — zero errors, release binary rebuilt in
  `4m 07s`.

- **2026-12-06 — v5.0 toolbar geometry, compact glass cards, icon-only selection bar, reactive
  animation pass, and startup fail-safe.** Rebuilt `IconButton`, `MenuButton`, `SelectionAction`,
  and `CaptionButton` around explicit centered icons: New is a `32×32px` square, dropdowns are
  `46×32px` centered icon+caret pills, every toggle is `32×32px`, and window/caption glyphs are
  centered on both axes. Rewrote grid cards as compact centered squircles (112×92 down to
  64×56) with 48–28px artwork, in-card thermal bars, centered labels, and an animated corner
  selection badge. The floating selection bar now keeps its `{count} selected` readout in every
  mode, uses uniform `34×32px` icon-only buttons with grouped 1px dividers, and shows full
  action+shortcut tooltips. Added cut/copy/paste/delete/rename visual state to all five view
  types, animated toast entrances, search focus glow + clear-button entrance, drive/folder bar
  grow-in, a proper damped rename-error shake, a native drag-image ghost, and drag-source dimming
  with stronger drop-target scale/border feedback. Marquee selection now receives mouse drags
  because view scrollers no longer steal them; the context menu, command palette, inspector,
  visibility sheet, and sidebar scrollers likewise no longer swallow clicks as mouse pans.
  Right-clicking a selected item preserves a multi-selection, and Paste now tracks the real
  Windows clipboard sequence so files copied in Explorer enable it and external clipboard
  changes invalidate Pane's internal cut/copy buffer. Quick Access keeps the requested
  This PC → Quick Access order, adds a visible pin-current-folder button, and Recycle Bin
  remains a non-removable Quick Access row. Startup
  now falls back to the bundled software renderer if FemtoVG/OpenGL cannot create a surface, and
  fatal errors are written to `%LOCALAPPDATA%\Pane\pane_diagnostics.log` and shown in a dialog
  instead of silently removing Pane from the taskbar. Glass tokens were brightened, the backdrop
  capture is blurred harder and lifted into a cyan/indigo tint wash (removing the dark blotch),
  and chrome now gets a specular gradient sheen. Build and tests verified; no GUI probes were run.

- **2026-12-06 — v5.0 selection UX, drag performance, drop feedback, rename, and toolbar clarity.**
  Replaced the layout-shifting selection strip with a floating glass toolbar that never moves
  rows under the pointer; it supports full labels, icons-only, and hidden modes (persisted in
  settings and cycled from the toolbar or Settings). Top command pills are now icon-only with
  native hover tooltips, removing truncated `...` labels. Blank viewport clicks clear the
  selection. Rubber-band selection now updates only changed row visuals and defers full status
  recomputation until release, eliminating the drag lag. Added animated drop-target highlights
  on file/folder cards, sidebar places, drives, tabs, and breadcrumbs, plus drop support on
  drives. Double-clicking an item's name now starts rename while double-clicking its icon or
  preview still opens it. Build and tests verified; no GUI probes were run.

- **2026-12-05 — v5.0 context-menu interaction, hover info, drive highlight, and asset-pack pass.**
  Replaced the file/folder context-menu PopupWindow with an in-window glass overlay. Menus
  now open exactly at the click point, stay open while the pointer moves, scroll when taller
  than the window, and route every row click to its action; the menu's separate silver top
  hairline was removed. This fixes New text file, Create folder, Open with, Cut/Copy/Delete,
  Rename, and the other menu commands that previously lost their click. Added a 360ms
  Explorer-style hover info card (name, type, size, modified, attributes, full path), a
  current-drive highlight matching Quick Access, and removed the redundant top-right
  “Folder View” badge. Integrated the Pane Visual Assets Pack under `assets/icons/` for the
  toolbar, navigation, sidebar places, drives, view modes, context actions, and all folder/
  file artwork. Build and tests verified; no GUI probes were run.

- **2026-12-05 — v5.0 startup, tab-close, search, selection-toolbar, and utility pass.**
  Fixed taskbar-only launches by explicitly showing the window before the event loop and by
  versioning the single-instance mutex (`Pane.SingleInstance.v5`) so a stale older instance
  cannot swallow a fresh launch. Forwarding now uses `SendMessageTimeoutW` with
  `SMTO_ABORTIFHUNG`; if the existing frame does not answer, a new window starts. Settings
  schema v3 resets a legacy `start_minimized` flag once. The tab close target is now a
  topmost 20×20 hit area outside the content layout and drop target, so the `×` works on
  every tab. The search placeholder and `TextInput` fill the pill height with vertical
  centering. Added a contextual selection toolbar (Open, Open with, Cut, Copy, Paste, Rename,
  Delete, Delete permanently, Properties), hover Folder view and Send to flyouts, Compress to
  ZIP, Extract here, Create shortcut, and Send to. Context “Copy full path” now copies the
  clicked item rather than the folder. Reworked the glass backdrop grading into a narrow
  cool-slate band and reduced its opacity, removing the left-center black blotch while
  preserving frosted depth. Build and tests verified; no GUI probes were run.

- **2026-12-05 — v5 file-action, rubber-band selection, and grid-origin fix.**
  Fixed context-menu actions against empty selections by re-asserting the clicked row in the
  backend before showing the menu, and added visible Cut/Copy feedback. Cut/Copy now writes
  `CF_HDROP` plus `Preferred DropEffect` to the Windows clipboard, Paste can read files copied
  from Explorer, and clipboard sequence changes discard stale internal selections. Recycle Bin
  deletes now initialize the COM apartment on their worker thread. Added Explorer-style
  rubber-band selection for every inner view using the active scroll offset, row heights, and
  card geometry; Ctrl-drag adds to the existing selection. Grid rows are now wrapped in a
  top-aligned `VerticalLayout` with `alignment: start`, fixing the remaining vertical centering.
  Added the reference selected-card cyan glow.

- **2026-12-05 — v5 reference prototype aesthetic pass.**
  Matched the `pane_three_js_windows_11_frosted_glass_reference_prototype.html` surface
  hierarchy: 64% chrome, 58% sidebar, 52% viewport, 6% white glass pills, 86% popovers,
  9% subtle borders and 22% specular rims in Obsidian Dark, with the corresponding Crystal
  Light values. Rebuilt icon grids around top-aligned 16:9 preview cards: folder glass artwork
  with an in-card thermal strip, frosted file badges, real 224×140 shell thumbnails, and video
  filmstrip sprockets with a play button. Grids explicitly start at the top-left and share the
  viewport width. Added isolated per-folder view persistence and a titlebar “Folder View:”
  badge. Breadcrumb edit mode now dismisses on any blank body/sidebar/list click, tab switch,
  or Escape. Added a 12px specular shell rim, ambient amber orb tint, 12px hero popovers, and
  click-outside dismissal matching the prototype.

- **2026-12-05 — v4.0 Explorer view-mode parity pass.**
  Rebuilt the non-details views around the layout each Explorer mode actually needs. Small icons
  is now a true compact icon grid (82×94 cards with a small folder/file mark and centered label),
  not a horizontal chip list. List is now a virtualized single-column `ListView` with 26px rows,
  subtle separators, right-aligned size/share, and the same hover/selection/drag targets as the
  other views. Tiles now gives its name/type column `horizontal-stretch: 1` and clips its card,
  so long names elide instead of pushing the share label outside the card; content rows are also
  clipped. Wrapping icon/tile grids now force `content-width: self.visible-width` and
  `height: self.preferred-height`, keeping the wrap width tied to the viewport and giving the
  scroll view a reliable content height. Removed the now-unused chip-card implementation.
  Verification: `cargo build --release` clean; no GUI, screenshot, or benchmark probes were run.

- **2026-12-05 — v4.0 regression sweep: view layout, tab snapshots, drag/drop, Quick Access, and startup.**
  Fixed the icon/list/tile/content layouts by explicitly setting `flex-wrap`, so cards flow into
  multiple rows instead of collapsing into one unreadable line. Reworked drag-and-drop to use
  the drop action directly: moves now move (with undo entries), copies copy, and the old
  copy-then-wait-for-`drag-finished` path that duplicated originals is gone. Restored and
  CLI-opened tabs now prefetch their snapshots in the background; `view_ready` distinguishes an
  empty folder from an unscanned tab so empty folders no longer rescan on every switch. Unified
  Quick Access visibility: pinning/removing known folders and custom pins can no longer create
  invisible duplicates, dragging a removed built-in back clears `hidden_quick`, and the row
  context menu reflects built-ins correctly. Failed thumbnails are cached separately and retried
  on refresh, while search/sort/tab switches re-queue missing previews. Centered the search and
  address inputs with explicit heights instead of relying on `TextInput` fill alignment, and
  gave the sidebar, details, preview, and palette scroll views explicit viewport sizes. Removed
  the background window watchdog that could terminate Pane on its own, cleared stale mutex
  last-error state, and made HWND discovery choose the largest titled frame so startup reveal,
  theming, and single-instance forwarding always target the real window. The pre-show desktop
  capture is smaller and blurred harder, its luminance grading keeps the darkest region on a
  cool slate instead of near-black, the vignette is restrained, and the chrome layers are more
  translucent. Verification: `cargo test --release` — 19 passed; `cargo build --release` and
  `cargo fmt --all -- --check` clean; no GUI, screenshot, or benchmark probes were run.

- **2026-12-05 — v4.0 navigation, view, context-menu, animation, and glass-theme overhaul.**
  Rebuilt the sidebar order to `THIS PC` first and `QUICK ACCESS` second, deleted the
  useless `FOLDERS` tree entirely (UI and backend), added a pin-current-folder button,
  persisted Quick Access removals (`hidden_quick`) for both built-in folders and custom
  pins, and added a Recycle Bin shortcut backed by `shell:RecycleBinFolder`. Fixed every
  icon/list/tile/content view by giving the scroll containers an explicit viewport size,
  added Windows shell thumbnails for videos and small/list chips alongside images, and
  routed them through the same cached/inflight pipeline. Added **Open with…** to the item
  context menu together with the existing Explorer-style actions. Added a richer glass
  theme: an opaque designed base gradient, a lower-opacity graded blur capture, ambient
  cyan/indigo/emerald auroras, a diagonal glass reflection, a center vignette, panel
  sheens, and stronger specular rims. Motion is snappier and more reactive: sidebar/item
  press scales, icon/tile hover lifts, animated tab colors, 130ms popovers, 150ms content
  reveals, and 170ms sidebar/details accordions.

- **2026-12-05 — v4.0 tab-isolation, search-alignment, and frosted-theme polish.**
  Fixed new tabs rendering empty: per-tab scan counters collided (each tab started at
  generation 0/1), so `handle_listed` could route a fresh scan result to the wrong tab.
  Scan generations are now globally unique via an atomic counter, fixing folder lists,
  folder-size events, and thumbnail routing across any number of tabs. Centered the search
  pill typography by making its inner layout fill the pill and giving the placeholder and
  `TextInput` full height with vertical centering. Replaced the raw screenshot backdrop
  with a color-graded luminance map: the capture is blurred harder and mapped onto a
  deep-navy-to-slate (dark) or ice-to-white (light) ramp, so dark windows/terminal regions
  can no longer produce black blotches. Added cyan/indigo/emerald ambient aurora gradients,
  a center vignette, top sheens on the sidebar/details panels, brighter glass rims, and
  slightly lifted text contrast for a richer, less flat glass theme.

- **2026-12-05 — Pane v4.0 true frosted glass, zero-lag tabs, startup/UI bug-fix pass.**
  Fixed first-launch invisibility by showing the shell at full opacity immediately, then
  calling `ShowWindow(SW_SHOWNORMAL)` + `SetForegroundWindow` from a launch watcher and the
  80ms pump as soon as the HWND appears; `find_process_window` now also finds hidden frames.
  Added a named-mutex single-instance guard that forwards paths to the running window over
  `WM_COPYDATA`, opens them as tabs, and raises the window. Switched the DWM backdrop to
  `DWMSBT_TRANSIENTWINDOW` (Acrylic) with Mica `2`, legacy `1029`, and Windows 10
  `SetWindowCompositionAttribute` fallbacks, and rewrote the theme tokens as translucent
  `#0b101bcc` / `#111827b8` / `#0f172ac4` / `#1e293b99` glass layers so the desktop blurs
  through. Gave every tab its own cached `Rc<VecModel<FileRow>>`: tab switch/close now just
  rebinds the model (no disk scan or row rebuild), and scans completing in an inactive tab
  build their snapshot in the background. Fixed the 42px top bar by fixing
  `+ New / Sort / View / Scale` to 78/76/78/82px with `horizontal-stretch: 0`, shrinking
  search to 220px, clipping the breadcrumb pill, and collapsing deep paths to `… ›`.
  Replaced caption shapes with 46×36px buttons and 10×10px 1px-stroke glyphs, added
  Maximize/Restore state sync, anchored drive/inspector/breakdown bars at `x: 0`, replaced
  the sun-like Settings icon with a distinct 8-tooth cog, cleaned the eye vector, swapped
  the dark-mode theme glyph to a moon, normalized headers to 12.5px/600 with 1px splitters,
  and compacted default columns to `260 / 84 / 72 / 84 / 112 / 136px`. Final verification:
  `cargo build --release` finished successfully in 2m56s with zero warnings; no GUI,
  screenshot, or benchmark probes were run.
- **2026-12-05 — v4.0 startup-visibility follow-up (minimized taskbar-only launch).**
  Found that a v1 `pane_settings.json` with `"start_minimized": true` made Pane create a
  minimized taskbar entry, while the window watchdog treated the minimized HWND as gone
  (`GetWindowRect` reports `-32000, -32000`) and exited after 800ms. The watchdog now finds
  minimized/hidden frames through `GetWindowPlacement`, prefers the `Pane` window title over
  geometry/class heuristics, tolerates transient frame recreation for up to four seconds,
  and settings schema v2 resets the stale v1 minimized flag once so the next launch opens
  visibly.
- **2026-12-05 — v4.0 interaction, address-bar, and visible-frost pass.**
  Fixed the tab close `×` by moving the tab-body `TouchArea` below the close target so the
  20×20 button receives clicks instead of being swallowed. Right-aligned the copy-path
  button by making the pathway layout span the full pill width. Made the address bar
  Explorer-like: a full-pill background touch target enters edit mode, the edit field
  autofocuses, and typed text navigates folders, opens files, expands `%VAR%` environment
  references, or launches app names, URLs, `shell:` namespaces, and quoted commands via
  `ShellExecuteEx`. Because wgpu's GL surface reports only `Opaque` composite alpha on
  Windows, DWM acrylic can never show through the shipped FemtoVG renderer; added a
  pre-show GDI desktop capture that is downscaled, box-blurred, and rendered as an
  in-scene frosted backdrop beneath the translucent glass tokens, so the blur is now
  actually visible.

- **2026-12-04 — Pane v3.2 visual, layout, and stability overhaul.**
  Fixed the `Visibility & .paneignore` crash by resetting `selected-index`/`hovered-index`
  and row selection/popovers before filtering, then dispatching the model rebuild through
  `slint::invoke_from_event_loop` behind an atomic pending flag and `try_borrow_mut()`.
  Replaced the three-row header with a 38px tab/brand strip and a 44px unified navigation
  row; deleted the Cut/Copy/Paste/Rename/Delete/Properties/Undo/Redo action bar (actions
  remain on context menus and shortcuts). Added the actual 20×20 Obsidian/Light glass-folder
  brand artwork, frosted tabs, a left-packed `This PC` breadcrumb pill with 4px segment
  spacing, compact `+ New / Sort / View / Scale` pills, one inline strip of 16px icon
  toggles, and a flush 250px glass search pill. Compacted the columns to
  `300 / 90 / 78 / 88 / 120 / 145px`, removed Name stretch, gave every header an explicit
  `col-width`, 8px right-edge splitter, strict minima, and positive-delta resizing, and added
  a synchronized horizontal pan bar for narrow viewports. Added a 200ms collapsible
  `240–500px` details pane. Introduced layered glass gradients/specular rims across tabs,
  pills, popovers, sidebar selection, and modals; luminous cyan row selection with a 3px
  accent bar; frosted hover hairlines; thermal-bar sheens and 280ms sweeps; multi-layer
  folder marks and extension-colored file badges in all eight view modes; refreshed eye and
  panel vectors; and 180ms navigation reveals, 120ms interaction transitions, 160ms tab
  scale/fade-in, and 150ms popover springs. Raised the Release working-set target to 45–75 MB and
  made post-scan trimming conditional on exceeding 75 MB. Final verification:
  `cargo build --release` finished successfully in 3m10s with zero errors (one non-blocking
  unused-doc-comment warning); no GUI, screenshot, or benchmark probes were run.
- **2026-12-04 — Pane v3.1 fluid-motion, DPI, view-mode and glass-chrome pass.**
  Per-Monitor V2 DPI awareness before window creation; Windows 11 typographic scale and
  generous hit targets; live `ui-zoom` (`85–150%`) with `Ctrl+Plus/Minus/0`, status-bar
  stepper, and `Ctrl+Wheel`; all eight Explorer layouts (Details, XL/Large/Medium/Small
  icons, List, Tiles, Content) with `Ctrl+Shift+1..8`; async shell thumbnails in card views;
  Fluent `animate` physics for startup, navigation reveals, thermal bars, sidebar/details
  accordions, dropdown popups, tabs, hover, and press; OS animation setting respected;
  DWM Mica/Acrylic calls plus translucent glass chrome; clean browser tabs without the
  stray dot/jammed close glyph; single `Sort ▾` / `View ▾` / `Bar Scale ▾` command menus;
  resizable `240–520px` hideable details pane; 28px status bar with 4px bottom padding and
  zoom readout. Release build: `cargo build --release` succeeded (2m58s, incremental).
- **2026-12-04 — Pane v2.0 complete overhaul.** Vector Fluent icon system (no tofu
  glyphs), frosted-glass pathway bar + instant search, aligned resizable columns, three
  sidebar modes with drag-resize and folder/file pinning, six-tier thermal storage bars,
  Fluent command bar, undo/redo, permanent delete, native Windows Properties, drag-and-
  drop across rows/crumbs/tabs/Quick Access, file and image previews, folder CSV reports,
  visibility/`.paneignore` drawer, command palette, first-run wizard, HKCU default-manager
  registration with Win+E interception, PowerShell installer, slim Slint renderer
  features, working-set trimming, deterministic window close.
- 2026-12-04 — Frameless caption hardening, theme icon swaps, portable session state.
- 2026-12-04 — Initial workspace scaffold and M0–M5 implementation.
