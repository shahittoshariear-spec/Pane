//! Application state, navigation, selection, drag-and-drop, previews, and the
//! Slint wiring.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::default_manager::{self, HotkeyHook};
use crate::format::{format_bytes, format_count, format_exact_bytes, format_time, percent};
use crate::fs::drives::{DRIVE_CDROM, DRIVE_REMOVABLE, DriveInfo, QuickAccess};
use crate::fs::scanner::{self, FsEntry, ScanError, natural_name_cmp};
use crate::fs::sizer::{DEFAULT_WORKERS, SizeCache, SizeEvent, SizePool, SizeScope};
use crate::fs::visibility::{self, IgnoreRules, VisibilitySettings};
use crate::fs::watcher::{DirWatcher, watch_directory};
use crate::fs::{add_ignore_pattern, display_name, enumerate_drives, quick_access, send_to_folder};
use crate::ops;
use crate::platform;
use crate::preview::{self, Preview};
use crate::recycle;
use crate::session::{SessionState, TabSession};
use crate::settings::{CustomTheme, Settings, clamp_column, settings_path};
use crate::ui::thermal_color::{thermal_color, thermal_tier, thermal_tier_index};
use crate::{
    BreakdownRow, CommandRow, Crumb, CrumbMenuRow, DriveRow, FileRow, HistoryRow, IgnoreRow,
    MainWindow, PaneTheme, RecycleRow, SidebarItem, TabRow, ThemeEntry,
};

const REFRESH_DRIVES: Duration = Duration::from_secs(60);
const TOAST_LIFETIME: Duration = Duration::from_secs(9);
const RECYCLE_BIN_PATH: &str = "shell:RecycleBinFolder";

#[derive(Clone)]
struct InspectChild {
    path: PathBuf,
    name: String,
    is_folder: bool,
    direct_size: u64,
}

#[derive(Clone, Debug)]
enum UndoAction {
    /// `original` is the pre-operation path, `current` the post-operation path.
    Move {
        original: PathBuf,
        current: PathBuf,
    },
    Create {
        path: PathBuf,
        kind: i32,
    },
}

enum UiEvent {
    Listed {
        generation: u64,
        path: PathBuf,
        result: Result<Vec<FsEntry>, ScanError>,
        elapsed_ms: u128,
    },
    Searched {
        generation: u64,
        root: PathBuf,
        needle: String,
        entries: Vec<FsEntry>,
    },
    InspectChildren {
        generation: u64,
        folder: PathBuf,
        items: Vec<InspectChild>,
    },
    Preview {
        generation: u64,
        preview: Preview,
    },
    Thumbnails {
        generation: u64,
        items: Vec<(PathBuf, u32, u32, Vec<u8>)>,
    },
    OperationDone {
        message: Result<String, String>,
        refresh: bool,
        undo: Vec<UndoAction>,
        highlight: Vec<PathBuf>,
    },
    DropDone {
        dest: PathBuf,
        pairs: Vec<(PathBuf, PathBuf)>,
        copy: bool,
    },
}

struct Tab {
    path: PathBuf,
    search: String,
    /// Full listing saved while a search is active; the visible `entries`
    /// become the filtered/recursive result set until the query is cleared.
    search_base: Option<Vec<FsEntry>>,
    search_generation: u64,
    search_cancel: Arc<AtomicBool>,
    history: Vec<PathBuf>,
    history_index: usize,
    entries: Vec<FsEntry>,
    entry_index: HashMap<PathBuf, usize>,
    sizes: HashMap<PathBuf, u64>,
    selected: HashSet<PathBuf>,
    anchor: Option<PathBuf>,
    cursor: Option<PathBuf>,
    sort_column: i32,
    sort_ascending: bool,
    generation: u64,
    cancel: Arc<AtomicBool>,
    watcher: Option<DirWatcher>,
    ignore: IgnoreRules,
    view_entries: Vec<usize>,
    view_rows: Vec<FileRow>,
    /// Snapshot model kept alive per tab. Switching tabs rebinds this model
    /// instead of cloning every row on the UI thread.
    model: Rc<VecModel<FileRow>>,
    view_ready: bool,
    loading: bool,
    error: Option<String>,
    scan_ms: u128,
    scan_pending: bool,
    /// Cached status-bar aggregates; selection changes must not re-walk the
    /// whole folder three times per click.
    special_count: usize,
    pending_sizes: usize,
}

impl Tab {
    fn new(path: PathBuf) -> Self {
        Self {
            ignore: IgnoreRules::load_for(&path),
            path,
            search: String::new(),
            search_base: None,
            search_generation: 0,
            search_cancel: Arc::new(AtomicBool::new(false)),
            history: Vec::new(),
            history_index: 0,
            entries: Vec::new(),
            entry_index: HashMap::new(),
            sizes: HashMap::new(),
            selected: HashSet::new(),
            anchor: None,
            cursor: None,
            sort_column: 0,
            sort_ascending: true,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            watcher: None,
            view_entries: Vec::new(),
            view_rows: Vec::new(),
            model: Rc::new(VecModel::<FileRow>::default()),
            view_ready: false,
            loading: false,
            error: None,
            scan_ms: 0,
            scan_pending: false,
            special_count: 0,
            pending_sizes: 0,
        }
    }

    fn entry_size(&self, entry: &FsEntry) -> u64 {
        if entry.is_dir {
            self.sizes.get(&entry.path).copied().unwrap_or(0)
        } else {
            entry.size
        }
    }
}

enum UpdateMode {
    Full,
    Live,
}

pub struct App {
    ui: MainWindow,
    tabs: Vec<Tab>,
    active: usize,
    filters: VisibilitySettings,
    settings: Settings,
    clipboard: Vec<PathBuf>,
    clipboard_cut: bool,

    event_tx: Sender<UiEvent>,
    event_rx: Receiver<UiEvent>,
    size_rx: Receiver<SizeEvent>,
    size_pool: Arc<SizePool>,
    size_cache: Arc<SizeCache>,
    watch_tx: Sender<PathBuf>,
    watch_rx: Receiver<PathBuf>,
    forward_rx: Option<Receiver<Option<PathBuf>>>,

    quick: Vec<QuickAccess>,
    drives: Vec<DriveInfo>,
    commands: Vec<CommandRow>,
    last_drive_refresh: Instant,
    last_clipboard_check: Instant,
    last_clipboard_sequence: u32,

    tabs_model: Rc<VecModel<TabRow>>,
    crumbs_model: Rc<VecModel<Crumb>>,
    quick_model: Rc<VecModel<SidebarItem>>,
    drives_model: Rc<VecModel<DriveRow>>,
    breakdown_model: Rc<VecModel<BreakdownRow>>,
    crumb_menu_model: Rc<VecModel<CrumbMenuRow>>,
    palette_model: Rc<VecModel<CommandRow>>,
    ignore_model: Rc<VecModel<IgnoreRow>>,
    recycle_items: Vec<recycle::RecycleItem>,
    recycle_model: Rc<VecModel<RecycleRow>>,
    /// Selected bin items keyed by `$R` payload path, so the selection survives
    /// filtering, sorting, and refreshes (display indices would not).
    recycle_selected: HashSet<PathBuf>,
    recycle_anchor: Option<PathBuf>,
    /// Display rows mapped back to `recycle_items` indices after filter+sort.
    recycle_view: Vec<usize>,
    recycle_sort_column: i32,
    recycle_sort_ascending: bool,
    recycle_filter: String,
    /// Restore queue paused at a name-conflict dialog.
    recycle_restore_queue: VecDeque<recycle::RecycleItem>,
    recycle_pending_conflict: Option<recycle::RecycleItem>,
    history_model: Rc<VecModel<HistoryRow>>,
    /// Closed-tab stack for Ctrl+Shift+T (paths only; tabs rescan on reopen).
    closed_tabs: Vec<PathBuf>,
    /// Search refinement chips: kind/date/size, Explorer-style. Session-only.
    search_kind: i32,
    search_date: i32,
    search_size: i32,
    /// Select this path once the rebuild after a navigation lands on it.
    pending_reveal_path: Option<PathBuf>,
    geometry_applied: bool,
    geometry_candidate: Option<((i32, i32, i32, i32, bool), Instant)>,

    relative_scale: bool,
    show_inspector: bool,
    view_mode: i32,
    ui_zoom: f32,
    details_width: f32,
    content_tick: i32,
    thumb_cache: HashMap<PathBuf, slint::Image>,
    thumb_inflight: HashSet<PathBuf>,
    thumb_failed: HashSet<PathBuf>,
    backdrop_rgba: Option<(u32, u32, Vec<u8>)>,
    hwnd: Option<windows::Win32::Foundation::HWND>,

    timer: Option<slint::Timer>,
    /// Debounced settings flush for high-frequency paths (Ctrl+Wheel zoom /
    /// view-mode steps): `Some(at)` = dirty since `at`, written by the pump
    /// once the burst pauses instead of sync-writing JSON on every notch.
    settings_save_at: Option<Instant>,
    /// Folder-size progress arrives from 4 workers; coalesce UI rebuilds to
    /// ~11/s instead of rebuilding every row on every 16ms pump tick.
    live_rebuild_pending: bool,
    last_live_rebuild: Instant,
    last_window_maximized: bool,
    toast: Option<(String, Instant, bool)>,
    inspector_gen: u64,
    inspector_cancel: Arc<AtomicBool>,
    inspect_children: Vec<InspectChild>,
    inspect_sizes: HashMap<PathBuf, u64>,
    inspect_folder: Option<PathBuf>,
    preview_gen: u64,
    preview_cancel: Arc<AtomicBool>,
    preview_path: Option<PathBuf>,
    rename_target: Option<PathBuf>,
    rename_keep_extension: bool,
    new_item_kind: i32,
    reveal_pending: i32,
    drag_select_base: HashSet<PathBuf>,
    drag_select_previous: HashSet<PathBuf>,
    drag_select_last_indices: Vec<usize>,
    drag_select_viewport: f32,
    copied_flash: HashSet<PathBuf>,
    pasted_flash: HashSet<PathBuf>,
    renamed_flash: HashSet<PathBuf>,
    deleting: HashSet<PathBuf>,
    copied_flash_until: Option<Instant>,
    pasted_flash_until: Option<Instant>,
    renamed_flash_until: Option<Instant>,
    rename_error_path: Option<PathBuf>,
    rename_error_until: Option<Instant>,

    undo_stack: Vec<UndoAction>,
    redo_stack: Vec<UndoAction>,

    win_e_hook: Option<HotkeyHook>,
    minimize_pending: bool,
    startup_revealed: bool,
    last_hwnd_check: Instant,
    last_session_save: Instant,
    trim_at: Option<Instant>,
}

// UI-thread handle used by the deferred model-refresh closure. The closure
// itself captures nothing, so `slint::invoke_from_event_loop` receives a
// `Send` callback and we still use `try_borrow_mut()` on the real App.
thread_local! {
    static UI_APP_HANDLE: RefCell<Option<Rc<RefCell<App>>>> = RefCell::new(None);
}

/// One deferred filter/rescan per UI frame; model mutations never run inside a
/// checkbox or .paneignore item callback.
static FILTER_REFRESH_PENDING: AtomicBool = AtomicBool::new(false);

/// Globally unique scan IDs. Per-tab counters collide when two tabs are opened
/// (both start at 0/1), which used to route a scan result to the wrong tab and
/// leave new tabs looking empty.
static NEXT_SCAN_GENERATION: AtomicU64 = AtomicU64::new(1);

fn schedule_filter_refresh() {
    if FILTER_REFRESH_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        FILTER_REFRESH_PENDING.store(false, Ordering::SeqCst);
        let handled = UI_APP_HANDLE.with(|slot| {
            let borrow = slot.borrow();
            let Some(app) = borrow.as_ref() else {
                return false;
            };
            match app.try_borrow_mut() {
                Ok(mut app) => {
                    app.flush_filter_refresh();
                    true
                }
                Err(_) => false,
            }
        });
        if !handled {
            // The App was still borrowed by a live callback; the 80ms pump
            // retries from its UI-thread timer instead of spinning here.
            FILTER_REFRESH_PENDING.store(true, Ordering::SeqCst);
        }
    });
}

pub fn run(
    ui: MainWindow,
    initial_path: PathBuf,
    explicit_path: bool,
    tab_paths: Vec<PathBuf>,
    forward_rx: Option<Receiver<Option<PathBuf>>>,
) -> anyhow::Result<()> {
    let ui_handle = ui.as_weak().upgrade().expect("UI handle");
    let app = Rc::new(RefCell::new(App::new(
        ui,
        initial_path,
        explicit_path,
        tab_paths,
        forward_rx,
    )));
    UI_APP_HANDLE.with(|slot| {
        *slot.borrow_mut() = Some(app.clone());
    });
    install_callbacks(&app);

    app.borrow_mut().post_start();

    // Explicitly show the frame before the first event-loop tick. This is the
    // last line of defence against a taskbar-only launch: even if a deferred
    // reveal or a restored "start minimized" state misfires, the window has
    // already been presented.
    ui_handle.show()?;

    // Theme, icon and saved geometry go on *before* the event loop presents
    // the first frame. Deferring them to a polling thread painted a white,
    // default-sized frame first and then visibly jumped to the saved rect.
    app.borrow_mut().early_window_setup();
    // Slint's default close behavior only hides the window. Persist state and
    // explicitly quit the event loop so closing the caption button, Alt+F4, or
    // WM_CLOSE always terminates Pane.
    {
        let weak = Rc::downgrade(&app);
        ui_handle.window().on_close_requested(move || {
            if let Some(app) = weak.upgrade() {
                let mut app = app.borrow_mut();
                app.capture_window_geometry();
                app.save_session();
                app.save_settings();
            }
            let _ = slint::quit_event_loop();
            // Some winit paths keep the loop alive after the last window is
            // hidden; exiting here guarantees the process ends immediately.
            std::process::exit(0)
        });
    }

    app.borrow_mut().post_start();

    // Fail-safe startup reveal: winit shows the frame only after the first
    // present, so raise Pane as soon as the HWND exists. This closes the race
    // where the window could linger behind other apps on the very first launch.
    {
        let start_minimized = app.borrow().minimize_pending;
        let dark = app.borrow().settings.dark;
        // Saved rect captured up front so the reveal thread can put the
        // window where the user left it *before* its first presented frame,
        // instead of flashing the default size/position first.
        let (geo_x, geo_y, geo_w, geo_h, geo_maximized, geo_usable) = {
            let settings = &app.borrow().settings;
            (
                settings.window_x,
                settings.window_y,
                settings.window_width,
                settings.window_height,
                settings.window_maximized,
                settings.window_width >= 480
                    && settings.window_height >= 360
                    && platform::geometry_on_visible_monitor(
                        settings.window_x,
                        settings.window_y,
                        settings.window_width,
                        settings.window_height,
                    ),
            )
        };
        thread::Builder::new()
            .name("pane-startup-reveal".into())
            .spawn(move || {
                for _ in 0..800 {
                    if let Some(hwnd) = platform::main_hwnd() {
                        platform::apply_theme(Some(hwnd), dark);
                        if start_minimized {
                            // Give the window its first present/taskbar entry,
                            // then minimize so it can always be restored.
                            platform::reveal(Some(hwnd), false);
                            platform::minimize(Some(hwnd));
                        } else {
                            platform::reveal(Some(hwnd), true);
                            if geo_usable {
                                platform::apply_window_geometry(
                                    Some(hwnd),
                                    geo_x,
                                    geo_y,
                                    geo_w,
                                    geo_h,
                                    geo_maximized,
                                );
                            }
                        }
                        break;
                    }
                    thread::sleep(Duration::from_millis(25));
                }
            })
            .ok();
    }

    let weak = Rc::downgrade(&app);
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(16),
        move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().poll();
            }
        },
    );
    app.borrow_mut().timer = Some(timer);

    let result = ui_handle.run();
    app.borrow().save_session();
    app.borrow().save_settings();
    result?;
    // Background sizing/preview workers must never keep a closed app alive.
    std::process::exit(0);
}

impl App {
    fn new(
        ui: MainWindow,
        initial_path: PathBuf,
        explicit_path: bool,
        tab_paths: Vec<PathBuf>,
        forward_rx: Option<Receiver<Option<PathBuf>>>,
    ) -> Self {
        let (event_tx, event_rx) = unbounded();
        let (size_tx, size_rx) = unbounded();
        let (watch_tx, watch_rx) = unbounded();
        let size_cache = Arc::new(SizeCache::default());
        let size_pool = Arc::new(SizePool::new(
            size_tx.clone(),
            size_cache.clone(),
            DEFAULT_WORKERS,
        ));

        let quick = quick_access();
        let drives = enumerate_drives();
        let initial = normalize_path(&initial_path, &home_dir());
        let saved = SessionState::load();
        let settings = Settings::load();
        let restore_session = !explicit_path && tab_paths.is_empty();

        let mut tabs = Vec::new();
        if !tab_paths.is_empty() {
            for path in &tab_paths {
                let path = normalize_path(path, &initial);
                if path.is_dir() {
                    let mut tab = Tab::new(path.clone());
                    tab.history = vec![path];
                    tabs.push(tab);
                }
            }
        } else if restore_session {
            for tab_state in &saved.tabs {
                if !tab_state.path.is_dir() {
                    continue;
                }
                let mut tab = Tab::new(tab_state.path.clone());
                tab.history = vec![tab_state.path.clone()];
                tab.sort_column = tab_state.sort_column;
                tab.sort_ascending = tab_state.sort_ascending;
                tabs.push(tab);
            }
        }
        if tabs.is_empty() {
            let mut tab = Tab::new(initial.clone());
            tab.history = vec![initial];
            tabs.push(tab);
        }
        let active = if restore_session {
            saved.active.min(tabs.len() - 1)
        } else {
            0
        };
        let initial_view = settings
            .folder_views
            .get(&tabs[active].path)
            .copied()
            .unwrap_or(settings.view_mode)
            .clamp(0, 7);

        let entries_model = tabs[active].model.clone();
        let tabs_model = Rc::new(VecModel::<TabRow>::default());
        let crumbs_model = Rc::new(VecModel::<Crumb>::default());
        let quick_model = Rc::new(VecModel::<SidebarItem>::default());
        let drives_model = Rc::new(VecModel::<DriveRow>::default());
        let breakdown_model = Rc::new(VecModel::<BreakdownRow>::default());
        let crumb_menu_model = Rc::new(VecModel::<CrumbMenuRow>::default());
        let palette_model = Rc::new(VecModel::<CommandRow>::default());
        let ignore_model = Rc::new(VecModel::<IgnoreRow>::default());
        let recycle_model = Rc::new(VecModel::<RecycleRow>::default());
        let history_model = Rc::new(VecModel::<HistoryRow>::default());

        ui.set_entries(ModelRc::new(entries_model.clone()));
        ui.set_tabs(ModelRc::new(tabs_model.clone()));
        ui.set_crumbs(ModelRc::new(crumbs_model.clone()));
        ui.set_quick_items(ModelRc::new(quick_model.clone()));
        ui.set_drive_items(ModelRc::new(drives_model.clone()));
        ui.set_breakdown_items(ModelRc::new(breakdown_model.clone()));
        ui.set_crumb_menu_items(ModelRc::new(crumb_menu_model.clone()));
        ui.set_palette_items(ModelRc::new(palette_model.clone()));
        ui.set_ignore_patterns(ModelRc::new(ignore_model.clone()));
        ui.set_recycle_items(ModelRc::new(recycle_model.clone()));
        ui.set_history_items(ModelRc::new(history_model.clone()));

        let commands = command_list();
        ui.set_commands(ModelRc::new(VecModel::from(commands.clone())));

        let win_e_hook = if settings.win_e_hotkey {
            default_manager::start_win_e_hook()
        } else {
            None
        };

        let mut app = Self {
            ui,
            tabs,
            active,
            filters: VisibilitySettings {
                show_hidden: saved.show_hidden,
                show_system: saved.show_system,
                show_dotfiles: saved.show_dotfiles,
            },
            settings: settings.clone(),
            clipboard: Vec::new(),
            clipboard_cut: false,
            event_tx,
            event_rx,
            size_rx,
            size_pool,
            size_cache,
            watch_tx,
            watch_rx,
            forward_rx,
            quick,
            drives,
            commands,
            last_drive_refresh: Instant::now(),
            last_clipboard_check: Instant::now(),
            last_clipboard_sequence: platform::clipboard_sequence(),
            tabs_model,
            crumbs_model,
            quick_model,
            drives_model,
            breakdown_model,
            crumb_menu_model,
            palette_model,
            ignore_model,
            recycle_items: Vec::new(),
            recycle_model,
            recycle_selected: HashSet::new(),
            recycle_anchor: None,
            recycle_view: Vec::new(),
            recycle_sort_column: 2,
            recycle_sort_ascending: false,
            recycle_filter: String::new(),
            recycle_restore_queue: VecDeque::new(),
            recycle_pending_conflict: None,
            history_model,
            closed_tabs: Vec::new(),
            search_kind: 0,
            search_date: 0,
            search_size: 0,
            pending_reveal_path: None,
            geometry_applied: false,
            geometry_candidate: None,
            relative_scale: saved.relative_scale,
            show_inspector: saved.show_inspector,
            view_mode: initial_view,
            ui_zoom: settings.ui_zoom.clamp(0.85, 1.5),
            details_width: settings.details_width.clamp(240.0, 500.0),
            content_tick: 0,
            thumb_cache: HashMap::new(),
            thumb_inflight: HashSet::new(),
            thumb_failed: HashSet::new(),
            backdrop_rgba: None,
            hwnd: None,
            timer: None,
            settings_save_at: None,
            live_rebuild_pending: false,
            last_live_rebuild: Instant::now(),
            last_window_maximized: false,
            toast: None,
            inspector_gen: 0,
            inspector_cancel: Arc::new(AtomicBool::new(false)),
            inspect_children: Vec::new(),
            inspect_sizes: HashMap::new(),
            inspect_folder: None,
            preview_gen: 0,
            preview_cancel: Arc::new(AtomicBool::new(false)),
            preview_path: None,
            rename_target: None,
            rename_keep_extension: true,
            new_item_kind: 0,
            reveal_pending: -1,
            drag_select_base: HashSet::new(),
            drag_select_previous: HashSet::new(),
            drag_select_last_indices: Vec::new(),
            drag_select_viewport: 1.0,
            copied_flash: HashSet::new(),
            pasted_flash: HashSet::new(),
            renamed_flash: HashSet::new(),
            deleting: HashSet::new(),
            copied_flash_until: None,
            pasted_flash_until: None,
            renamed_flash_until: None,
            rename_error_path: None,
            rename_error_until: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            win_e_hook,
            // Background launch without a tray icon made Pane invisible on
            // startup. Always reveal the window until a real tray/preload mode
            // exists; the persisted flag is kept for settings compatibility.
            minimize_pending: false,
            startup_revealed: false,
            last_hwnd_check: Instant::now() - Duration::from_secs(1),
            last_session_save: Instant::now(),
            trim_at: None,
        };

        app.ui.global::<PaneTheme>().set_dark(app.settings.dark);
        app.ui
            .global::<PaneTheme>()
            .set_glass_enabled(app.settings.glass_effects);
        app.ui
            .global::<PaneTheme>()
            .set_preset(app.settings.theme_preset);
        app.ui
            .global::<PaneTheme>()
            .set_custom_accent(parse_theme_color(&app.settings.custom_accent));
        app.ui
            .global::<PaneTheme>()
            .set_custom_base(parse_theme_color(&app.settings.custom_base));
        app.ui
            .global::<PaneTheme>()
            .set_custom_base_preset(app.settings.custom_base_preset);
        app.ui
            .global::<PaneTheme>()
            .set_font_family(app.settings.font_family.as_str().into());
        app.ui
            .global::<PaneTheme>()
            .set_text_scale(app.settings.text_scale);
        app.ui.global::<PaneTheme>().set_animation_scale(
            if platform::system_animations_enabled() {
                1.0
            } else {
                0.0
            },
        );
        app.ui.global::<PaneTheme>().set_ui_zoom(app.ui_zoom);
        app.ui.set_view_mode(app.view_mode);
        app.ui.set_details_width(app.details_width);

        app.ui.set_sidebar_mode(app.settings.sidebar_mode);
        app.ui.set_sidebar_width(app.settings.sidebar_width);
        app.ui
            .set_row_height(if app.settings.comfortable { 36.0 } else { 28.0 });
        app.ui.set_col_name(app.settings.columns[0]);
        app.ui.set_col_size(app.settings.columns[1]);
        app.ui.set_col_share(app.settings.columns[2]);
        app.ui.set_col_flags(app.settings.columns[3]);
        app.ui.set_col_type(app.settings.columns[4]);
        app.ui.set_col_modified(app.settings.columns[5]);
        app.ui.set_win_e_enabled(app.settings.win_e_hotkey);
        app.ui.set_start_minimized(app.settings.start_minimized);
        app.ui.set_show_extensions(app.settings.show_extensions);
        app.ui.set_recycle_sort_column(app.recycle_sort_column);
        app.ui
            .set_recycle_sort_ascending(app.recycle_sort_ascending);
        app.ui
            .set_default_manager_enabled(default_manager::is_registered());
        app.ui.set_first_run_open(!app.settings.first_run_completed);
        app.ui.set_wizard_dark(app.settings.dark);
        app.ui.set_wizard_sidebar_mode(app.settings.sidebar_mode);
        app.ui
            .set_wizard_default_manager(app.settings.default_manager);
        app.ui
            .set_wizard_start_minimized(app.settings.start_minimized);
        app.ui
            .set_palette_items(ModelRc::new(VecModel::from(app.commands.clone())));
        // The wallpaper gives a stable Apple-style vibrancy layer even when a
        // fullscreen game makes the screen capture black; fall back to the
        // captured desktop when the wallpaper is a solid color or unreadable.
        app.backdrop_rgba =
            platform::capture_wallpaper_backdrop().or_else(platform::capture_desktop_backdrop);
        app.apply_backdrop(app.settings.dark);
        app.push_models();
        app.push_custom_themes();
        app.push_chrome();
        app
    }

    fn post_start(&mut self) {
        self.ui.set_show_inspector(self.show_inspector);
        self.navigate_to(self.tabs[self.active].path.clone(), true);

        // Restored/CLI tabs should already have snapshots before the user
        // clicks them. Each inactive tab scans into its own model; the active
        // tab was already started by navigate_to above.
        let active = self.active;
        for index in 0..self.tabs.len() {
            if index != active {
                self.begin_scan_for(index, true);
            }
        }

        // Show the shell immediately. Entrance motion lives on the content
        // layer; the window itself is never hidden behind a delayed timer.
        self.ui.set_app_ready(true);

        // Debug-only state hook for UI verification without synthetic clicks.
        #[cfg(debug_assertions)]
        if std::env::var_os("PANE_OPEN_RECYCLE").is_some() {
            self.open_recycle_bin();
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("PANE_OPEN_SETTINGS").is_some() {
            self.open_settings();
        }
    }

    fn save_session(&self) {
        let state = SessionState {
            dark: self.settings.dark,
            relative_scale: self.relative_scale,
            show_inspector: self.show_inspector,
            show_hidden: self.filters.show_hidden,
            show_system: self.filters.show_system,
            show_dotfiles: self.filters.show_dotfiles,
            active: self.active,
            tabs: self
                .tabs
                .iter()
                .map(|tab| TabSession {
                    path: tab.path.clone(),
                    sort_column: tab.sort_column,
                    sort_ascending: tab.sort_ascending,
                })
                .collect(),
        };
        let _ = state.save();
    }

    fn save_settings(&self) {
        let _ = self.settings.save();
    }

    // ── Chrome / models ───────────────────────────────────────────────────

    fn push_models(&mut self) {
        let current = self.tabs[self.active].path.clone();
        let mut quick: Vec<SidebarItem> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for item in &self.quick {
            if self
                .settings
                .hidden_quick
                .iter()
                .any(|hidden| hidden == &item.path)
            {
                continue;
            }
            if !seen.insert(item.path.clone()) {
                continue;
            }
            quick.push(SidebarItem {
                label: item.label.into(),
                path: item.path.to_string_lossy().as_ref().into(),
                is_dir: true,
                pinned: false,
                current: item.path == current,
                icon: match item.label {
                    "Home" => "home",
                    "Desktop" => "desktop",
                    "Downloads" => "downloads",
                    "Documents" => "documents",
                    "Pictures" => "pictures",
                    "Music" => "music",
                    "Videos" => "videos",
                    _ => "folder",
                }
                .into(),
                removable: true,
                pin_index: -1,
            });
        }
        let pins = self.visible_quick_pins();
        for (index, pin) in pins.iter().enumerate() {
            quick.push(SidebarItem {
                label: display_name(pin).into(),
                path: pin.to_string_lossy().as_ref().into(),
                is_dir: pin.is_dir(),
                pinned: true,
                current: *pin == current,
                icon: if pin.is_dir() {
                    "folder".into()
                } else {
                    "file".into()
                },
                removable: true,
                pin_index: index as i32,
            });
        }
        self.ui.set_pin_count(pins.len() as i32);
        quick.push(SidebarItem {
            label: "Recycle Bin".into(),
            path: RECYCLE_BIN_PATH.into(),
            is_dir: false,
            pinned: false,
            current: false,
            icon: "recycle".into(),
            removable: false,
            pin_index: -1,
        });
        self.quick_model.set_vec(quick);

        let drives: Vec<DriveRow> = self
            .drives
            .iter()
            .map(|drive| {
                let used = drive.used_fraction() * 100.0;
                let capacity = if drive.total_bytes == 0 {
                    drive.kind_label().to_string()
                } else {
                    format!(
                        "{} free of {} · {}",
                        format_bytes(drive.free_bytes),
                        format_bytes(drive.total_bytes),
                        if drive.filesystem.is_empty() {
                            drive.kind_label()
                        } else {
                            &drive.filesystem
                        }
                    )
                };
                DriveRow {
                    label: format!("{} ({}:)", drive.label, drive.letter).into(),
                    letter: format!("{}:", drive.letter).into(),
                    path: drive.path.to_string_lossy().as_ref().into(),
                    used_percent: used as f32,
                    capacity_text: capacity.into(),
                    bar_color: thermal_color(used as f32),
                    current: current.starts_with(&drive.path),
                    icon: if drive.letter == 'C' {
                        "drive-os"
                    } else if drive.drive_type == DRIVE_REMOVABLE {
                        "drive-usb"
                    } else if drive.drive_type == DRIVE_CDROM {
                        "drive"
                    } else {
                        "drive-ssd"
                    }
                    .into(),
                    ejectable: matches!(drive.drive_type, DRIVE_REMOVABLE | DRIVE_CDROM),
                }
            })
            .collect();
        self.drives_model.set_vec(drives);
    }

    fn push_tabs_model(&mut self) {
        let active = self.active;
        let rows: Vec<TabRow> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| TabRow {
                title: tab_title(&tab.path).into(),
                path: tab.path.to_string_lossy().as_ref().into(),
                active: index == active,
                loading: tab.loading,
            })
            .collect();
        self.tabs_model.set_vec(rows);
    }

    fn push_crumbs_model(&mut self) {
        let path = self.tabs[self.active].path.clone();
        let crumbs = crumbs_for(&path);
        self.crumbs_model.set_vec(crumbs);
        self.ui.set_search_placeholder(
            format!("Search \"{}\"...", display_name(&path))
                .as_str()
                .into(),
        );
    }

    fn push_chrome(&mut self) {
        self.push_tabs_model();
        self.push_crumbs_model();

        let (
            path,
            can_back,
            can_forward,
            can_up,
            loading,
            loading_text,
            sort_column,
            sort_ascending,
            search,
        ) = {
            let tab = &self.tabs[self.active];
            (
                tab.path.to_string_lossy().to_string(),
                tab.history_index > 0,
                tab.history_index + 1 < tab.history.len(),
                tab.path.parent().is_some(),
                tab.loading,
                if tab.loading {
                    format!("Scanning {}…", tab.path.display())
                } else {
                    String::new()
                },
                tab.sort_column,
                tab.sort_ascending,
                tab.search.clone(),
            )
        };

        self.ui.set_current_path(path.as_str().into());
        self.ui.set_can_back(can_back);
        self.ui.set_can_forward(can_forward);
        self.ui.set_can_up(can_up);
        self.ui.set_loading(loading);
        self.ui.set_loading_text(loading_text.as_str().into());
        self.ui.set_show_inspector(self.show_inspector);
        self.ui.set_relative_scale(self.relative_scale);
        self.ui.set_show_hidden(self.filters.show_hidden);
        self.ui.set_show_system(self.filters.show_system);
        self.ui.set_show_dotfiles(self.filters.show_dotfiles);
        self.ui.set_sort_column(sort_column);
        self.ui.set_sort_ascending(sort_ascending);
        self.ui
            .set_clipboard_has_items(!self.clipboard.is_empty() || platform::clipboard_has_files());
        self.ui.set_clipboard_is_cut(self.clipboard_cut);
        self.ui.set_sidebar_mode(self.settings.sidebar_mode);
        self.ui.set_sidebar_width(self.settings.sidebar_width);
        self.ui.set_row_height(if self.settings.comfortable {
            36.0
        } else {
            28.0
        });
        self.ui.set_col_name(self.settings.columns[0]);
        self.ui.set_col_size(self.settings.columns[1]);
        self.ui.set_col_share(self.settings.columns[2]);
        self.ui.set_col_flags(self.settings.columns[3]);
        self.ui.set_col_type(self.settings.columns[4]);
        self.ui.set_col_modified(self.settings.columns[5]);
        self.ui.set_view_mode(self.view_mode);
        self.ui.set_details_width(self.details_width);
        self.ui
            .set_selection_bar_mode(self.settings.selection_bar_mode);
        self.ui.global::<PaneTheme>().set_ui_zoom(self.ui_zoom);
        self.ui.set_can_undo(!self.undo_stack.is_empty());
        self.ui.set_can_redo(!self.redo_stack.is_empty());
        self.ui.set_start_minimized(self.settings.start_minimized);
        self.ui.set_win_e_enabled(self.settings.win_e_hotkey);
        if self.ui.get_search_text() != search.as_str() {
            self.ui.set_search_text(search.as_str().into());
        }
        self.push_toast_text();
        self.push_stats();
    }

    fn push_toast(&mut self, message: String, is_error: bool) {
        self.toast = Some((message, Instant::now(), is_error));
        self.push_toast_text();
    }

    fn set_error(&mut self, message: String) {
        self.push_toast(message, true);
    }

    fn set_info(&mut self, message: String) {
        self.push_toast(message, false);
    }

    fn push_toast_text(&mut self) {
        if let Some((message, _, is_error)) = &self.toast {
            self.ui.set_toast_text(message.as_str().into());
            self.ui.set_toast_error(*is_error);
        } else if let Some(message) = &self.tabs[self.active].error {
            self.ui.set_toast_text(message.as_str().into());
            self.ui.set_toast_error(true);
        } else {
            self.ui.set_toast_text("".into());
        }
    }

    fn push_stats(&mut self) {
        let tab = &self.tabs[self.active];
        let total = tab.view_rows.len();
        let mut selected_count = 0usize;
        let mut selected_bytes = 0u64;
        for entry_index in &tab.view_entries {
            let entry = &tab.entries[*entry_index];
            if tab.selected.contains(&entry.path) {
                selected_count += 1;
                selected_bytes = selected_bytes.saturating_add(tab.entry_size(entry));
            }
        }
        let special = tab.special_count;
        let pending = tab.pending_sizes;

        let mut left = format_count(total, "item");
        if selected_count > 0 {
            left.push_str(&format!(
                "  ·  {} selected ({})",
                selected_count,
                format_bytes(selected_bytes)
            ));
        }
        if special > 0 {
            left.push_str(&format!("  ·  {special} hidden/system surfaced"));
        }
        if !tab.search.is_empty() {
            left.push_str(&format!("  ·  search \"{}\" in subfolders", tab.search));
        }

        let mut right = if tab.scan_ms > 0 {
            format!("{} ms scan", tab.scan_ms)
        } else if tab.scan_pending {
            String::from("scanning")
        } else {
            String::from("sub-ms scan")
        };
        if pending > 0 {
            right.push_str(&format!("  ·  {pending} folders sizing"));
        }
        if tab.error.is_some() {
            right.push_str("  ·  read error");
        }

        self.ui.set_status_left(left.into());
        self.ui.set_status_right(right.into());
        self.ui.set_selected_count(selected_count as i32);
        let selected_archive = tab.selected.len() == 1
            && tab
                .selected
                .iter()
                .next()
                .and_then(|path| path.file_name())
                .and_then(|name| name.to_str())
                .is_some_and(is_archive_name);
        self.ui.set_selected_is_archive(selected_archive);
    }

    // ── Navigation ────────────────────────────────────────────────────────

    /// Handles the address bar text the same way Explorer does: existing
    /// folders navigate, existing files open with their shell association, and
    /// anything else is treated as an app name, URL, or shell command.
    fn navigate_input(&mut self, input: String) {
        let raw = input.trim();
        if raw.is_empty() {
            self.push_chrome();
            return;
        }
        let expanded = expand_env_vars(raw);
        // Strip surrounding quotes for path checks, but keep the original text
        // for `launch`, which understands quoted program + arguments.
        let path_text = expanded.trim().trim_matches('"').trim();
        let current = self.tabs[self.active].path.clone();
        let candidate = normalize_path(Path::new(path_text), &current);
        if candidate.is_dir() {
            self.navigate_to(candidate, true);
            self.ui.invoke_grab_key_focus();
            return;
        }
        if candidate.is_file() {
            ops::open_in_shell(&candidate);
            self.ui.invoke_grab_key_focus();
            return;
        }
        if expanded.starts_with("shell:") {
            if expanded.eq_ignore_ascii_case(RECYCLE_BIN_PATH) {
                self.open_recycle_bin();
            } else {
                ops::open_shell_namespace(&expanded);
            }
            self.ui.invoke_grab_key_focus();
            return;
        }
        match ops::launch(&expanded) {
            Ok(()) => {
                // Keep the breadcrumb visible on the current folder while the
                // launched app comes to the foreground.
                self.push_chrome();
            }
            Err(error) => {
                self.set_error(format!("{error}: {expanded}"));
            }
        }
        self.ui.invoke_grab_key_focus();
    }

    fn navigate_to(&mut self, path: PathBuf, push_history: bool) {
        if self.rename_target.is_some() {
            self.cancel_rename();
        }
        let current = self.tabs[self.active].path.clone();
        let path = normalize_path(&path, &current);
        if !path.is_dir() {
            if path.is_file() {
                ops::open_in_shell(&path);
                return;
            }
            self.set_error(format!("The path does not exist: {}", path.display()));
            self.push_chrome();
            return;
        }
        // A pending reveal only survives navigation to its own folder;
        // wandering elsewhere must not resurrect it later.
        if let Some(target) = &self.pending_reveal_path {
            if target.parent() != Some(path.as_path()) {
                self.pending_reveal_path = None;
            }
        }
        // Search refinements reset with the query, like Explorer.
        if self.search_kind != 0 || self.search_date != 0 || self.search_size != 0 {
            self.search_kind = 0;
            self.search_date = 0;
            self.search_size = 0;
            self.ui.set_search_kind(0);
            self.ui.set_search_date(0);
            self.ui.set_search_size(0);
        }

        {
            let tab = &mut self.tabs[self.active];
            if push_history && tab.history.get(tab.history_index) != Some(&path) {
                tab.history.truncate(tab.history_index + 1);
                tab.history.push(path.clone());
                tab.history_index = tab.history.len() - 1;
            }
            tab.path = path.clone();
            tab.search.clear();
            tab.search_cancel.store(true, Ordering::Relaxed);
            tab.search_generation = 0;
            tab.search_base = None;
            tab.error = None;
            tab.selected.clear();
            tab.anchor = None;
            tab.cursor = None;
            // Keep the previous folder's rows on screen until the new scan
            // lands (Explorer does the same). Clearing the model here blanked
            // the page for a frame and made every navigation feel ragged.
            // handle_listed fully replaces entries/index/rows on arrival.
            tab.sizes.clear();
            tab.ignore = IgnoreRules::load_for(&path);
            tab.scan_ms = 0;
            if let Some(watcher) = tab.watcher.take() {
                thread::spawn(move || drop(watcher));
            }
            tab.view_ready = false;
        }
        // Bind the active tab's own model; a brand-new tab must not keep the
        // previous tab's snapshot on screen.
        let model = self.tabs[self.active].model.clone();
        self.ui.set_entries(ModelRc::new(model));
        self.ui.set_search_text("".into());
        // Unselect the retained rows so the old folder does not flash a stale
        // selection while the new scan is in flight.
        self.refresh_selection_visuals();
        self.bump_content();
        self.ui
            .set_address_text(path.to_string_lossy().as_ref().into());
        self.apply_view_for_active_path();
        self.begin_scan(false);
        self.refresh_ignore_model();
        self.push_models();
        self.push_chrome();
        self.sync_drag_data();
        self.refresh_inspector(true);
    }

    fn begin_scan(&mut self, clear_entries: bool) {
        self.begin_scan_for(self.active, clear_entries);
    }

    /// Starts (or restarts) a tab's scan. Inactive tabs scan into their own
    /// cached model so a later switch is instant instead of showing a blank
    /// folder until a fresh filesystem scan returns.
    fn begin_scan_for(&mut self, tab_index: usize, clear_entries: bool) {
        let Some(tab) = self.tabs.get_mut(tab_index) else {
            return;
        };
        tab.cancel.store(true, Ordering::Relaxed);
        tab.cancel = Arc::new(AtomicBool::new(false));
        tab.generation = NEXT_SCAN_GENERATION.fetch_add(1, Ordering::Relaxed);
        tab.loading = true;
        tab.scan_pending = true;
        if clear_entries {
            tab.entries.clear();
            tab.entry_index.clear();
            tab.view_entries.clear();
            tab.view_rows.clear();
            tab.view_ready = false;
            tab.model.set_vec(Vec::new());
        }
        let generation = tab.generation;
        let path = tab.path.clone();
        let tx = self.event_tx.clone();
        thread::Builder::new()
            .name("pane-scan".into())
            .spawn(move || {
                let started = Instant::now();
                let result = scanner::scan_directory(&path);
                let _ = tx.send(UiEvent::Listed {
                    generation,
                    path,
                    result,
                    elapsed_ms: started.elapsed().as_millis(),
                });
            })
            .ok();
        if tab_index == self.active {
            self.ui.set_loading(true);
        }
        self.push_tabs_model();
    }

    fn handle_listed(
        &mut self,
        generation: u64,
        path: PathBuf,
        result: Result<Vec<FsEntry>, ScanError>,
        elapsed_ms: u128,
    ) {
        let Some(tab_index) = self
            .tabs
            .iter()
            .position(|tab| tab.generation == generation)
        else {
            return;
        };
        {
            let tab = &mut self.tabs[tab_index];
            tab.loading = false;
            tab.scan_pending = false;
            tab.scan_ms = elapsed_ms;
            tab.path = path;
            match result {
                Ok(entries) => {
                    tab.error = None;
                    tab.search_base = None;
                    tab.entry_index = entries
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| (entry.path.clone(), index))
                        .collect();
                    tab.entries = entries;
                    tab.selected
                        .retain(|selected| tab.entry_index.contains_key(selected));
                }
                Err(error) => {
                    tab.error = Some(error.user_message());
                    tab.search_base = None;
                    tab.entries.clear();
                    tab.entry_index.clear();
                    tab.selected.clear();
                }
            }
        }
        if !self.tabs[tab_index].search.is_empty() {
            self.refresh_search_entries(tab_index);
        }
        if tab_index == self.active {
            self.last_live_rebuild = Instant::now();
            self.live_rebuild_pending = false;
            self.rebuild_view(UpdateMode::Full);
            if self.tabs[tab_index].search.is_empty() {
                self.start_sizes_for_tab(tab_index);
            }
            self.start_watcher(tab_index);
            self.push_models();
            self.push_chrome();
            self.sync_drag_data();
            self.refresh_inspector(true);
            self.refresh_ignore_model();
            // No second content pulse here: navigate_to already started the
            // single transition, and watcher/refresh rescans should land
            // without dipping the whole page again.
            self.request_thumbnails();
            self.trim_at = Some(Instant::now() + Duration::from_secs(4));
        } else {
            // A scan that finished after the user switched away: build the
            // cached snapshot now so the next tab switch is a pure model bind.
            // Build it even for an empty folder so it is not mistaken for an
            // unscanned tab and rescanned on every switch.
            self.rebuild_view_for(tab_index, UpdateMode::Full);
        }
        self.push_tabs_model();
    }

    fn start_watcher(&mut self, tab_index: usize) {
        if tab_index != self.active {
            return;
        }
        let path = self.tabs[tab_index].path.clone();
        if let Some(old) = self.tabs[tab_index].watcher.take() {
            thread::spawn(move || drop(old));
        }
        if let Some(watcher) = watch_directory(&path, self.watch_tx.clone()) {
            self.tabs[tab_index].watcher = Some(watcher);
        }
    }

    fn start_sizes_for_tab(&mut self, tab_index: usize) {
        let (folders, generation, cancel) = {
            let tab = &self.tabs[tab_index];
            let folders: Vec<PathBuf> = tab
                .entries
                .iter()
                .filter(|entry| {
                    entry.is_dir && !entry.is_reparse && !tab.sizes.contains_key(&entry.path)
                })
                .map(|entry| entry.path.clone())
                .collect();
            (folders, tab.generation, tab.cancel.clone())
        };
        for folder in folders {
            self.size_pool
                .submit(folder, SizeScope::Bars(generation), cancel.clone());
        }
    }

    fn handle_watch(&mut self, path: PathBuf) {
        self.size_cache.invalidate(&path);
        let matching_active = self.tabs[self.active].path == path;
        if matching_active {
            // Recompute folder bars after an external change instead of keeping
            // stale cached sizes that would no longer be re-submitted.
            self.tabs[self.active].sizes.clear();
            self.begin_scan(false);
        }
    }

    fn go_back(&mut self) {
        let (index, path) = {
            let tab = &self.tabs[self.active];
            if tab.history_index == 0 {
                return;
            }
            let index = tab.history_index - 1;
            (index, tab.history[index].clone())
        };
        self.tabs[self.active].history_index = index;
        self.navigate_to(path, false);
        self.tabs[self.active].history_index = index;
    }

    fn go_forward(&mut self) {
        let (index, path) = {
            let tab = &self.tabs[self.active];
            if tab.history_index + 1 >= tab.history.len() {
                return;
            }
            let index = tab.history_index + 1;
            (index, tab.history[index].clone())
        };
        self.tabs[self.active].history_index = index;
        self.navigate_to(path, false);
        self.tabs[self.active].history_index = index;
    }

    fn go_up(&mut self) {
        let path = {
            let tab = &self.tabs[self.active];
            match tab.path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                _ => return,
            }
        };
        self.navigate_to(path, true);
    }

    fn refresh(&mut self) {
        self.size_cache.invalidate(&self.tabs[self.active].path);
        self.tabs[self.active].sizes.clear();
        // An explicit refresh is also the retry path for failed shell thumbs.
        self.thumb_failed.clear();
        self.begin_scan(false);
    }

    // ── Tabs ──────────────────────────────────────────────────────────────

    fn new_tab(&mut self, path: Option<PathBuf>) {
        let path = path.unwrap_or_else(|| self.tabs[self.active].path.clone());
        let mut tab = Tab::new(path.clone());
        tab.history = vec![path.clone()];
        tab.history_index = 0;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.navigate_to(path, true);
        self.push_chrome();
    }

    fn close_tab(&mut self, index: i32) {
        let index = if index < 0 {
            self.active
        } else {
            index as usize
        };
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.close_window();
            return;
        }
        if let Some(watcher) = self.tabs[index].watcher.take() {
            thread::spawn(move || drop(watcher));
        }
        self.tabs[index].cancel.store(true, Ordering::Relaxed);
        // Remember the closed tab so Ctrl+Shift+T can bring it back.
        let closed_path = self.tabs[index].path.clone();
        self.tabs.remove(index);
        self.closed_tabs.push(closed_path);
        if self.closed_tabs.len() > 25 {
            self.closed_tabs.remove(0);
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
        self.restore_active_tab();
    }

    /// Reopens the most recently closed tab (Ctrl+Shift+T), skipping entries
    /// whose folders no longer exist.
    fn reopen_closed_tab(&mut self) {
        while let Some(path) = self.closed_tabs.pop() {
            if path.is_dir() {
                self.set_info(format!("Reopened {}", path.display()));
                self.new_tab(Some(path));
                return;
            }
        }
        self.set_error("No closed tabs to reopen.".into());
    }

    fn select_tab(&mut self, index: i32) {
        if index < 0 || index as usize >= self.tabs.len() {
            return;
        }
        let index = index as usize;
        if index == self.active {
            return;
        }
        if let Some(watcher) = self.tabs[self.active].watcher.take() {
            thread::spawn(move || drop(watcher));
        }
        self.active = index;
        self.restore_active_tab();
    }

    fn cycle_tab(&mut self, delta: i32) {
        let len = self.tabs.len() as i32;
        if len <= 1 {
            return;
        }
        let index = (self.active as i32 + delta).rem_euclid(len);
        self.select_tab(index);
    }

    /// Closes the native frame, with an event-loop fallback for the short race
    /// before HWND discovery. Without the fallback a caption/tab close during
    /// a cold start could look like a dead button.
    fn close_window(&mut self) {
        if self.hwnd.is_none() {
            self.hwnd = platform::main_hwnd();
        }
        self.capture_window_geometry();
        self.save_settings();
        if self.hwnd.is_some() {
            platform::close(self.hwnd);
        } else {
            let _ = slint::quit_event_loop();
        }
    }

    /// Persists the current window rectangle (or the maximized flag, keeping
    /// the last restore rectangle intact).
    fn capture_window_geometry(&mut self) {
        let Some(geo) = platform::window_geometry(self.hwnd) else {
            return;
        };
        if geo.iconic {
            return;
        }
        if geo.maximized {
            self.settings.window_maximized = true;
        } else {
            self.settings.window_x = geo.x;
            self.settings.window_y = geo.y;
            self.settings.window_width = geo.width;
            self.settings.window_height = geo.height;
            self.settings.window_maximized = false;
        }
    }

    /// One-shot native setup run synchronously after `show()` but before the
    /// event loop's first present: DWM theme/backdrop, taskbar icon, the
    /// forwarding subclass and the saved window rect all land before the
    /// first frame exists, so launch shows the final window exactly once.
    /// The startup-reveal thread and the pump remain as fallbacks.
    fn early_window_setup(&mut self) {
        // The HWND is usually created by the event loop's first iteration,
        // so this only wins when `show()` created it synchronously. The
        // startup thread and the pump's discovery apply the same setup
        // within a tick of creation otherwise.
        self.hwnd = platform::main_hwnd();
        let Some(hwnd) = self.hwnd else {
            return;
        };
        platform::apply_theme(Some(hwnd), self.settings.dark);
        platform::set_window_icon(Some(hwnd), self.settings.dark);
        platform::install_single_instance_forwarder(Some(hwnd));
        platform::reveal(Some(hwnd), true);
        self.startup_revealed = true;
        // Applies the saved rect/maximized flag when present (and marks
        // geometry_applied so the pump does not move the window again).
        self.poll_window_geometry();
        platform::sync_client_size(Some(hwnd));
        let maximized = platform::is_maximized(Some(hwnd));
        self.last_window_maximized = maximized;
        self.ui.set_window_maximized(maximized);
    }

    /// Marks settings dirty for the pump to flush after a burst (wheel zoom,
    /// view-mode steps) instead of writing the JSON file on every notch.
    fn save_settings_soon(&mut self) {
        self.settings_save_at = Some(Instant::now());
    }

    /// Applies the saved geometry once (before the first poll tick settles)
    /// and debounces later moves/resizes into settings, so dragging the
    /// window does not rewrite the JSON file on every frame.
    fn poll_window_geometry(&mut self) {
        if !self.geometry_applied {
            self.geometry_applied = true;
            let settings = &self.settings;
            if settings.window_width >= 480
                && settings.window_height >= 360
                && platform::geometry_on_visible_monitor(
                    settings.window_x,
                    settings.window_y,
                    settings.window_width,
                    settings.window_height,
                )
            {
                platform::apply_window_geometry(
                    self.hwnd,
                    settings.window_x,
                    settings.window_y,
                    settings.window_width,
                    settings.window_height,
                    settings.window_maximized,
                );
            }
        }
        let Some(geo) = platform::window_geometry(self.hwnd) else {
            return;
        };
        if geo.iconic {
            self.geometry_candidate = None;
            return;
        }
        let key = (geo.x, geo.y, geo.width, geo.height, geo.maximized);
        let saved = (
            self.settings.window_x,
            self.settings.window_y,
            self.settings.window_width,
            self.settings.window_height,
            self.settings.window_maximized,
        );
        // While maximized the live rect describes the work area; only the
        // flag is meaningful for the comparison.
        let unchanged = if geo.maximized {
            saved.4 && saved.2 >= 480
        } else {
            key == saved
        };
        if unchanged {
            self.geometry_candidate = None;
            return;
        }
        match self.geometry_candidate {
            Some((seen, since)) if seen == key => {
                if since.elapsed() >= Duration::from_millis(900) {
                    self.geometry_candidate = None;
                    self.capture_window_geometry();
                    self.save_settings();
                }
            }
            _ => self.geometry_candidate = Some((key, Instant::now())),
        }
    }

    fn restore_active_tab(&mut self) {
        // Instant tab switch: bind the tab's own cached VecModel. No disk scan
        // and no row cloning on the UI thread.
        self.apply_view_for_active_path();
        let model = self.tabs[self.active].model.clone();
        self.ui.set_entries(ModelRc::new(model));
        self.push_models();
        self.push_chrome();
        let (needs_scan, needs_view) = {
            let tab = &self.tabs[self.active];
            // A tab can have a valid entry snapshot while its bound model is
            // empty (for example a scan that completed during a fast switch).
            // Re-derive the rows so a restored tab never opens blank.
            let empty_snapshot_mismatch =
                tab.view_ready && tab.model.row_count() != tab.view_rows.len();
            (
                // `view_ready` distinguishes a genuinely empty scanned folder
                // from a tab that has never loaded. Entry count alone made empty
                // folders rescan on every switch.
                !tab.view_ready && !tab.loading && tab.error.is_none(),
                empty_snapshot_mismatch || (!tab.view_ready && !tab.entries.is_empty()),
            )
        };
        if needs_scan {
            self.begin_scan(true);
        } else {
            if needs_view {
                // Entries were cached while the tab was inactive; build the
                // model from memory only (never touches the disk).
                self.rebuild_view_for(self.active, UpdateMode::Full);
            }
            self.start_watcher(self.active);
            self.start_sizes_for_tab(self.active);
        }
        self.refresh_ignore_model();
        self.sync_drag_data();
        self.refresh_inspector(true);
        self.bump_content();
        self.request_thumbnails();
    }

    // ── View modes / zoom ─────────────────────────────────────────────────

    fn bump_content(&mut self) {
        self.content_tick = self.content_tick.wrapping_add(1);
        self.ui.set_content_tick(self.content_tick);
    }

    fn set_view_mode(&mut self, mode: i32) {
        let mode = mode.clamp(0, 7);
        let path = self.tabs[self.active].path.clone();
        self.view_mode = mode;
        // Isolate the choice to the active folder. The global mode remains the
        // fallback for folders the user has never customized.
        self.settings.folder_views.insert(path, mode);
        self.settings.view_mode = mode;
        self.ui.set_view_mode(mode);
        self.save_settings_soon();
        self.bump_content();
        self.request_thumbnails();
        self.ui.invoke_grab_key_focus();
    }

    fn cycle_selection_bar(&mut self) {
        self.settings.selection_bar_mode = (self.settings.selection_bar_mode + 1) % 3;
        self.ui
            .set_selection_bar_mode(self.settings.selection_bar_mode);
        self.save_settings();
        self.set_info(
            match self.settings.selection_bar_mode {
                0 => "Selection toolbar: full labels",
                1 => "Selection toolbar: icons only",
                _ => "Selection toolbar hidden (restore it in Settings)",
            }
            .into(),
        );
        self.ui.invoke_grab_key_focus();
    }

    fn clear_selection(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        if self.rename_target.is_some() {
            self.cancel_rename();
        }
        {
            let tab = &mut self.tabs[self.active];
            tab.selected.clear();
            tab.anchor = None;
            tab.cursor = None;
        }
        self.reveal_pending = -1;
        self.sync_selection_ui();
        self.refresh_inspector(true);
    }

    fn apply_view_for_active_path(&mut self) {
        let path = self.tabs[self.active].path.clone();
        let mode = self
            .settings
            .folder_views
            .get(&path)
            .copied()
            .unwrap_or(self.settings.view_mode)
            .clamp(0, 7);
        self.view_mode = mode;
        self.ui.set_view_mode(mode);
    }

    fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(0.85, 1.5);
        self.ui_zoom = zoom;
        self.settings.ui_zoom = zoom;
        self.ui.global::<PaneTheme>().set_ui_zoom(zoom);
        self.save_settings_soon();
        self.ui.invoke_grab_key_focus();
    }

    fn wheel_step(&mut self, delta: f32) {
        if (1..=4).contains(&self.view_mode) {
            // Ctrl+Wheel over icon views walks XL → Large → Medium → Small.
            let direction = if delta < 0.0 { -1 } else { 1 };
            self.set_view_mode(self.view_mode + direction);
        } else {
            // Other views use the wheel as a live UI zoom.
            let step = if delta < 0.0 { 0.05 } else { -0.05 };
            self.set_zoom(self.ui_zoom + step);
        }
    }

    fn commit_details_width(&mut self, width: f32) {
        self.details_width = width.clamp(240.0, 500.0);
        self.settings.details_width = self.details_width;
        self.ui.set_details_width(self.details_width);
        self.save_settings();
        self.ui.invoke_grab_key_focus();
    }

    fn request_thumbnails(&mut self) {
        // Every view mode can show a media preview, including the details list
        // (small 18px thumbnails beside the filename).
        if self.thumb_cache.len() > 256 {
            self.thumb_cache.clear();
            self.thumb_failed.clear();
        }
        let (generation, paths): (u64, Vec<PathBuf>) = {
            let tab = &self.tabs[self.active];
            let paths: Vec<PathBuf> = tab
                .view_entries
                .iter()
                .filter_map(|&index| {
                    let entry = &tab.entries[index];
                    (!entry.is_dir
                        && (preview::is_media_path(&entry.path)
                            || preview::is_shell_icon_path(&entry.path)))
                    .then(|| entry.path.clone())
                })
                .filter(|path| {
                    !self.thumb_cache.contains_key(path)
                        && !self.thumb_inflight.contains(path)
                        && !self.thumb_failed.contains(path)
                })
                .take(96)
                .collect();
            (tab.generation, paths)
        };
        if paths.is_empty() {
            return;
        }
        for path in &paths {
            self.thumb_inflight.insert(path.clone());
        }
        let tx = self.event_tx.clone();
        thread::Builder::new()
            .name("pane-thumbs".into())
            .spawn(move || {
                let mut items = Vec::new();
                for path in paths {
                    // Media gets a thumbnail; executables & friends get the
                    // file's own shell icon. The two sets are disjoint, so a
                    // single cache keyed by path serves both.
                    let loaded = if preview::is_media_path(&path) {
                        preview::load_grid_thumbnail(&path)
                    } else {
                        preview::load_shell_icon(&path)
                    };
                    match loaded {
                        Some((width, height, rgba)) => items.push((path, width, height, rgba)),
                        None => items.push((path, 0, 0, Vec::new())),
                    }
                }
                let _ = tx.send(UiEvent::Thumbnails { generation, items });
            })
            .ok();
    }

    fn handle_thumbnails(&mut self, generation: u64, items: Vec<(PathBuf, u32, u32, Vec<u8>)>) {
        if generation != self.tabs[self.active].generation {
            for (path, _, _, _) in &items {
                self.thumb_inflight.remove(path);
            }
            // A thumbnail shared by two tabs may have been skipped while the
            // other tab's request was in flight. Re-queue it for the tab that is
            // visible now instead of leaving that card without a preview.
            self.request_thumbnails();
            return;
        }
        if items.is_empty() {
            return;
        }
        let mut loaded_any = false;
        for (path, width, height, rgba) in items {
            self.thumb_inflight.remove(&path);
            if width == 0 || height == 0 {
                // Remember failures separately so they are not retried on every
                // live update, while still allowing an explicit refresh to retry.
                self.thumb_failed.insert(path);
                continue;
            }
            self.thumb_failed.remove(&path);
            if self.thumb_cache.contains_key(&path) {
                continue;
            }
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &rgba, width, height,
            );
            self.thumb_cache
                .insert(path, slint::Image::from_rgba8(buffer));
            loaded_any = true;
        }
        if loaded_any {
            self.rebuild_view(UpdateMode::Live);
            // More than 96 thumbnails can be needed for a large image folder.
            self.request_thumbnails();
        }
    }

    // ── View building ─────────────────────────────────────────────────────

    fn rebuild_view(&mut self, mode: UpdateMode) {
        self.rebuild_view_for(self.active, mode);
    }

    fn rebuild_view_for(&mut self, tab_index: usize, mode: UpdateMode) {
        let settings = self.filters;
        let relative = self.relative_scale;
        let show_extensions = self.settings.show_extensions;
        let mut rows_out: Vec<FileRow> = Vec::new();
        let mut indices_out: Vec<usize> = Vec::new();
        let same_structure;
        let mut changed: Vec<(usize, FileRow)> = Vec::new();
        let thumbs = &self.thumb_cache;
        let cut_paths: HashSet<PathBuf> = if self.clipboard_cut {
            self.clipboard.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let copied_flash = self.copied_flash.clone();
        let pasted_flash = self.pasted_flash.clone();
        let renamed_flash = self.renamed_flash.clone();
        let deleting = self.deleting.clone();
        let rename_target = self.rename_target.clone();
        let rename_error_path = self.rename_error_path.clone();

        {
            let tab = &mut self.tabs[tab_index];
            let root_path = tab.path.clone();
            let entries = &tab.entries;
            let sizes = &tab.sizes;
            let selected = &tab.selected;
            let needle = tab.search.to_lowercase();
            let mut indices: Vec<usize> = (0..entries.len())
                .filter(|&index| {
                    let entry = &entries[index];
                    visibility::entry_visible(entry, &tab.ignore, &settings)
                        && (needle.is_empty()
                            || entry.name.to_lowercase().contains(needle.as_str()))
                })
                .collect();

            let size_of = |index: usize| -> u64 {
                let entry = &entries[index];
                if entry.is_dir {
                    sizes.get(&entry.path).copied().unwrap_or(0)
                } else {
                    entry.size
                }
            };
            let badges_of = |entry: &FsEntry| -> String { entry.attribute_badges().join(" · ") };
            let type_of = |entry: &FsEntry| -> String {
                if entry.is_dir && !entry.is_reparse {
                    "File folder".into()
                } else if entry.is_dir {
                    "Junction".into()
                } else {
                    match Path::new(&entry.name).extension() {
                        Some(extension) if !extension.is_empty() => {
                            format!("{} file", extension.to_string_lossy().to_uppercase())
                        }
                        _ => "File".into(),
                    }
                }
            };

            indices.sort_by(|&left, &right| {
                let a = &entries[left];
                let b = &entries[right];
                if a.is_dir != b.is_dir {
                    return if a.is_dir {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Greater
                    };
                }
                let ordering = match tab.sort_column {
                    1 | 2 => size_of(left)
                        .cmp(&size_of(right))
                        .then_with(|| natural_name_cmp(&a.name, &b.name)),
                    3 => badges_of(a)
                        .cmp(&badges_of(b))
                        .then_with(|| natural_name_cmp(&a.name, &b.name)),
                    4 => a
                        .modified
                        .cmp(&b.modified)
                        .then_with(|| natural_name_cmp(&a.name, &b.name)),
                    5 => type_of(a)
                        .cmp(&type_of(b))
                        .then_with(|| natural_name_cmp(&a.name, &b.name)),
                    _ => natural_name_cmp(&a.name, &b.name),
                };
                if tab.sort_ascending {
                    ordering
                } else {
                    ordering.reverse()
                }
            });

            let total_bytes: u64 = indices.iter().map(|&index| size_of(index)).sum();
            let max_folder: u64 = indices
                .iter()
                .filter(|&&index| entries[index].is_dir)
                .map(|&index| sizes.get(&entries[index].path).copied().unwrap_or(0))
                .max()
                .unwrap_or(0);

            for &index in &indices {
                let entry = &entries[index];
                let known = if entry.is_dir {
                    sizes.contains_key(&entry.path)
                } else {
                    true
                };
                let size = size_of(index);
                let bar = if entry.is_dir && known && size > 0 {
                    let denominator = if relative {
                        max_folder.max(1)
                    } else {
                        total_bytes.max(1)
                    };
                    (size as f64 / denominator as f64 * 100.0) as f32
                } else {
                    0.0
                };
                let share_text = if entry.is_dir {
                    if known && size > 0 {
                        let denominator = if relative {
                            max_folder.max(1)
                        } else {
                            total_bytes.max(1)
                        };
                        percent(size as f64 / denominator as f64 * 100.0)
                    } else if known {
                        "0%".to_string()
                    } else {
                        "…".to_string()
                    }
                } else {
                    String::new()
                };
                let ext = if entry.is_dir {
                    String::new()
                } else {
                    Path::new(&entry.name)
                        .extension()
                        .map(|extension| {
                            extension
                                .to_string_lossy()
                                .chars()
                                .take(4)
                                .collect::<String>()
                                .to_uppercase()
                        })
                        .unwrap_or_default()
                };
                let kind = if entry.is_dir && !entry.is_reparse {
                    "folder"
                } else if entry.is_dir {
                    "junction"
                } else {
                    "file"
                };
                // Nested search hits show their leaf name first with the
                // parent path in parentheses, so long relative paths can never
                // hide the filename inside the elided Name column.
                let leaf_name = display_leaf_name(entry, show_extensions);
                let display_name = entry
                    .path
                    .strip_prefix(&root_path)
                    .ok()
                    .filter(|relative| relative.components().count() > 1)
                    .map(|relative| {
                        let parent = relative
                            .parent()
                            .map(|parent| parent.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        if parent.is_empty() {
                            leaf_name.clone()
                        } else {
                            format!("{leaf_name}  ({parent})")
                        }
                    })
                    .unwrap_or_else(|| leaf_name.clone());
                let cached_image = thumbs.get(&entry.path);
                let is_shell_icon = !entry.is_dir && preview::is_shell_icon_path(&entry.path);
                let row = FileRow {
                    name: display_name.as_str().into(),
                    path: entry.path.to_string_lossy().as_ref().into(),
                    is_archive: is_archive_name(&entry.name),
                    size_text: if entry.is_dir && !known {
                        "…".into()
                    } else {
                        format_bytes(size).into()
                    },
                    share_text: share_text.into(),
                    modified_text: format_time(entry.modified).into(),
                    type_text: type_of(entry).into(),
                    ext: ext.into(),
                    badges: badges_of(entry).into(),
                    kind: kind.into(),
                    is_folder: entry.is_dir,
                    is_hidden: entry.is_hidden,
                    is_system: entry.is_system,
                    is_dotfile: entry.is_dotfile,
                    is_reparse: entry.is_reparse,
                    selected: selected.contains(&entry.path),
                    bar_percent: bar,
                    bar_color: thermal_color(bar),
                    thermal_tier: thermal_tier_index(bar),
                    has_thumb: !is_shell_icon && cached_image.is_some(),
                    thumb: if is_shell_icon {
                        slint::Image::default()
                    } else {
                        cached_image.cloned().unwrap_or_default()
                    },
                    has_icon: is_shell_icon && cached_image.is_some(),
                    icon: if is_shell_icon {
                        cached_image.cloned().unwrap_or_default()
                    } else {
                        slint::Image::default()
                    },
                    is_cut: cut_paths.contains(&entry.path),
                    just_copied: copied_flash.contains(&entry.path),
                    just_pasted: pasted_flash.contains(&entry.path),
                    is_deleting: deleting.contains(&entry.path),
                    is_renaming: rename_target.as_ref() == Some(&entry.path),
                    rename_error: rename_error_path.as_ref() == Some(&entry.path),
                    just_renamed: renamed_flash.contains(&entry.path),
                    is_drop_target: false,
                };
                rows_out.push(row);
                indices_out.push(index);
            }

            let old_rows_len = tab.view_rows.len();
            same_structure = old_rows_len == rows_out.len()
                && tab
                    .view_rows
                    .iter()
                    .zip(rows_out.iter())
                    .all(|(old, new)| old.name == new.name && old.is_folder == new.is_folder);

            if let UpdateMode::Live = mode {
                if same_structure {
                    for (position, new_row) in rows_out.iter().enumerate() {
                        if !rows_equal(&tab.view_rows[position], new_row) {
                            changed.push((position, new_row.clone()));
                        }
                    }
                }
            }

            tab.view_entries = indices_out;
            tab.special_count = tab
                .view_entries
                .iter()
                .filter(|&&index| {
                    let entry = &entries[index];
                    entry.is_hidden || entry.is_system || entry.is_dotfile || entry.is_reparse
                })
                .count();
            tab.pending_sizes = tab
                .view_entries
                .iter()
                .filter(|&&index| {
                    let entry = &entries[index];
                    entry.is_dir && !entry.is_reparse && !sizes.contains_key(&entry.path)
                })
                .count();
            tab.view_rows = rows_out.clone();
            tab.view_ready = true;
        }

        let model = self.tabs[tab_index].model.clone();
        match mode {
            UpdateMode::Full => model.set_vec(rows_out),
            UpdateMode::Live => {
                if same_structure {
                    for (index, row) in changed {
                        model.set_row_data(index, row);
                    }
                } else {
                    model.set_vec(rows_out);
                }
            }
        }

        self.consume_pending_reveal(tab_index);

        if tab_index == self.active {
            self.push_stats();
        }
    }

    /// Selects and scrolls to the path queued by "Open file location" once
    /// the post-navigation rebuild has landed on its folder.
    fn consume_pending_reveal(&mut self, tab_index: usize) {
        if tab_index != self.active {
            return;
        }
        let Some(target) = self.pending_reveal_path.clone() else {
            return;
        };
        let Some(parent) = target.parent().map(Path::to_path_buf) else {
            self.pending_reveal_path = None;
            return;
        };
        let position = {
            let tab = &self.tabs[tab_index];
            if tab.path != parent {
                return;
            }
            tab.view_entries.iter().position(|&entry_index| {
                tab.entries
                    .get(entry_index)
                    .is_some_and(|entry| entry.path == target)
            })
        };
        self.pending_reveal_path = None;
        if let Some(position) = position {
            {
                let tab = &mut self.tabs[tab_index];
                tab.selected.clear();
                tab.selected.insert(target.clone());
                tab.anchor = Some(target.clone());
                tab.cursor = Some(target);
            }
            self.reveal_pending = position as i32;
            self.sync_selection_ui();
        }
    }

    fn sync_drag_data(&self) {
        let paths = self.selected_paths();
        let mut transfer = slint::DataTransfer::default();
        if !paths.is_empty() {
            transfer.set_file_paths(paths.iter());
        }
        self.ui.set_drag_data(transfer);
    }

    // ── Selection ─────────────────────────────────────────────────────────

    fn select_row(&mut self, index: i32, ctrl: bool, shift: bool) {
        // Clicking or navigating away from an inline edit first dismisses it.
        if self.rename_target.is_some() {
            self.cancel_rename();
        }
        match index {
            -1 => self.select_all(),
            -2 => self.open_row(-2),
            -3 => self.move_selection(-1, shift),
            -4 => self.move_selection(1, shift),
            _ => self.click_row(index as usize, ctrl, shift),
        }
        self.sync_selection_ui();
    }

    fn click_row(&mut self, index: usize, ctrl: bool, shift: bool) {
        let tab = &mut self.tabs[self.active];
        let Some(entry_index) = tab.view_entries.get(index).copied() else {
            return;
        };
        let Some(entry) = tab.entries.get(entry_index) else {
            return;
        };
        let path = entry.path.clone();
        let anchor = tab.anchor.clone();

        if shift {
            if let Some(anchor_path) = anchor {
                let anchor_index = tab.view_entries.iter().position(|&entry_index| {
                    tab.entries
                        .get(entry_index)
                        .is_some_and(|entry| entry.path == anchor_path)
                });
                if let Some(anchor_index) = anchor_index {
                    let (start, end) = if anchor_index <= index {
                        (anchor_index, index)
                    } else {
                        (index, anchor_index)
                    };
                    // Only clone the paths inside the extended range; never
                    // materialise the whole view on every shift-click.
                    let range: Vec<PathBuf> = tab.view_entries[start..=end]
                        .iter()
                        .filter_map(|&entry_index| tab.entries.get(entry_index))
                        .map(|entry| entry.path.clone())
                        .collect();
                    if !ctrl {
                        tab.selected.clear();
                    }
                    tab.selected.extend(range);
                }
            } else {
                tab.selected.clear();
                tab.selected.insert(path.clone());
                tab.anchor = Some(path.clone());
            }
        } else if ctrl {
            if tab.selected.contains(&path) {
                tab.selected.remove(&path);
            } else {
                tab.selected.insert(path.clone());
            }
            tab.anchor = Some(path.clone());
        } else {
            tab.selected.clear();
            tab.selected.insert(path.clone());
            tab.anchor = Some(path.clone());
        }
        tab.cursor = Some(path);
    }

    fn select_all(&mut self) {
        let tab = &mut self.tabs[self.active];
        tab.selected = tab
            .view_entries
            .iter()
            .map(|&index| tab.entries[index].path.clone())
            .collect();
        if let Some(&first) = tab.view_entries.first() {
            tab.cursor = Some(tab.entries[first].path.clone());
        }
        self.reveal_pending = -1;
    }

    fn move_selection(&mut self, delta: i32, extend: bool) {
        let tab = &self.tabs[self.active];
        if tab.view_entries.is_empty() {
            return;
        }
        let current = tab
            .cursor
            .as_ref()
            .and_then(|cursor| {
                tab.view_entries.iter().position(|&entry_index| {
                    tab.entries
                        .get(entry_index)
                        .is_some_and(|entry| &entry.path == cursor)
                })
            })
            .map(|index| index as i32)
            .unwrap_or(if delta > 0 { -1 } else { 0 });
        let next = (current + delta).clamp(0, tab.view_entries.len() as i32 - 1) as usize;
        let Some(target) = tab
            .view_entries
            .get(next)
            .and_then(|&entry_index| tab.entries.get(entry_index))
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let anchor_index = if extend {
            tab.anchor
                .as_ref()
                .and_then(|anchor| {
                    tab.view_entries.iter().position(|&entry_index| {
                        tab.entries
                            .get(entry_index)
                            .is_some_and(|entry| &entry.path == anchor)
                    })
                })
                .unwrap_or(next)
        } else {
            next
        };
        let range: Vec<PathBuf> = if extend {
            let (start, end) = if anchor_index <= next {
                (anchor_index, next)
            } else {
                (next, anchor_index)
            };
            tab.view_entries[start..=end]
                .iter()
                .filter_map(|&entry_index| tab.entries.get(entry_index))
                .map(|entry| entry.path.clone())
                .collect()
        } else {
            vec![target.clone()]
        };
        let tab = &mut self.tabs[self.active];
        tab.selected.clear();
        tab.selected.extend(range);
        if extend {
            if tab.anchor.is_none() {
                tab.anchor = Some(target.clone());
            }
        } else {
            tab.anchor = Some(target.clone());
        }
        tab.cursor = Some(target);
        self.reveal_pending = next as i32;
    }

    fn sync_selection_ui(&mut self) {
        // Fast path: only flip the selected flag on the rows whose state
        // actually changed. The old code rebuilt every formatted row and
        // re-sorted the folder on every Ctrl-click, which made multi-select
        // and marquee drags stutter on large folders.
        self.refresh_selection_visuals();
        self.push_stats();
        self.refresh_inspector(false);
        self.sync_drag_data();
        if self.reveal_pending >= 0 {
            self.ui.set_reveal_index(self.reveal_pending);
            self.reveal_pending = -1;
        }
        self.ui.invoke_grab_key_focus();
    }

    /// Fast path for rubber-band selection: update only the visible rows whose
    /// selected flag changed. The full filter/sort/format rebuild is too heavy
    /// to run on every pointer move and was the source of drag-selection lag.
    fn refresh_selection_visuals(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        let mut changed: Vec<(usize, FileRow)> = Vec::new();
        {
            let tab = &mut self.tabs[self.active];
            let selected = &tab.selected;
            let entries = &tab.entries;
            let view_entries = &tab.view_entries;
            let rows = &mut tab.view_rows;
            for (position, &entry_index) in view_entries.iter().enumerate() {
                let Some(entry) = entries.get(entry_index) else {
                    continue;
                };
                let wanted = selected.contains(&entry.path);
                if let Some(row) = rows.get_mut(position) {
                    if row.selected != wanted {
                        row.selected = wanted;
                        changed.push((position, row.clone()));
                    }
                }
            }
        }
        let model = self.tabs[self.active].model.clone();
        for (position, row) in changed {
            model.set_row_data(position, row);
        }
        // Selection count drives the floating toolbar; defer the full status-bar
        // recomputation (which walks every entry) until the drag ends.
        self.ui
            .set_selected_count(self.tabs[self.active].selected.len() as i32);
    }

    /// Fast path for cut/copy/paste/delete/rename state: update only the
    /// transient flags on already-built rows. No filtering, sorting, or string
    /// formatting runs on the UI thread, so these actions stay responsive even
    /// in folders with tens of thousands of entries.
    fn refresh_transient_flags(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        let cut_paths: HashSet<PathBuf> = if self.clipboard_cut {
            self.clipboard.iter().cloned().collect()
        } else {
            HashSet::new()
        };
        let copied = &self.copied_flash;
        let pasted = &self.pasted_flash;
        let renamed = &self.renamed_flash;
        let deleting = &self.deleting;
        let rename_target = self.rename_target.as_ref();
        let rename_error = self.rename_error_path.as_ref();
        let mut changed: Vec<(usize, FileRow)> = Vec::new();
        {
            let tab = &mut self.tabs[self.active];
            let entries = &tab.entries;
            let view_entries = &tab.view_entries;
            let rows = &mut tab.view_rows;
            for (position, &entry_index) in view_entries.iter().enumerate() {
                let Some(entry) = entries.get(entry_index) else {
                    continue;
                };
                let Some(row) = rows.get_mut(position) else {
                    continue;
                };
                let is_cut = cut_paths.contains(&entry.path);
                let just_copied = copied.contains(&entry.path);
                let just_pasted = pasted.contains(&entry.path);
                let is_deleting = deleting.contains(&entry.path);
                let is_renaming = rename_target == Some(&entry.path);
                let rename_error_flag = rename_error == Some(&entry.path);
                let just_renamed = renamed.contains(&entry.path);
                if row.is_cut != is_cut
                    || row.just_copied != just_copied
                    || row.just_pasted != just_pasted
                    || row.is_deleting != is_deleting
                    || row.is_renaming != is_renaming
                    || row.rename_error != rename_error_flag
                    || row.just_renamed != just_renamed
                {
                    row.is_cut = is_cut;
                    row.just_copied = just_copied;
                    row.just_pasted = just_pasted;
                    row.is_deleting = is_deleting;
                    row.is_renaming = is_renaming;
                    row.rename_error = rename_error_flag;
                    row.just_renamed = just_renamed;
                    changed.push((position, row.clone()));
                }
            }
        }
        let model = self.tabs[self.active].model.clone();
        for (position, row) in changed {
            model.set_row_data(position, row);
        }
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.tabs[self.active].selected.iter().cloned().collect()
    }

    fn selection_drag_start(
        &mut self,
        x: f32,
        y: f32,
        ctrl: bool,
        _shift: bool,
        scroll: f32,
        viewport_width: f32,
    ) {
        if self.tabs.is_empty() {
            return;
        }
        self.drag_select_viewport = viewport_width.max(1.0);
        self.drag_select_base = if ctrl {
            self.tabs[self.active].selected.clone()
        } else {
            HashSet::new()
        };
        self.drag_select_previous.clear();
        self.drag_select_last_indices.clear();
        if !ctrl {
            let tab = &mut self.tabs[self.active];
            tab.selected.clear();
            tab.anchor = None;
            tab.cursor = None;
            self.refresh_selection_visuals();
        }
        self.selection_drag_update(x, y, scroll);
    }

    fn selection_drag_update(&mut self, x: f32, y: f32, scroll: f32) {
        if self.tabs.is_empty() {
            return;
        }
        // The UI stores both ends; normalize here without depending on which
        // pointer event arrived first.
        let start_x = self.ui.get_selection_start_x();
        let start_y = self.ui.get_selection_start_y();
        let min_x = start_x.min(x);
        let max_x = start_x.max(x);
        let min_y = start_y.min(y);
        let max_y = start_y.max(y);

        let indices = self.selection_indices(
            min_x,
            min_y,
            max_x,
            max_y,
            scroll,
            self.drag_select_viewport,
        );
        // Pointer events can arrive several times inside the same grid cell.
        // Nothing changes until the marquee crosses into a new cell.
        if indices == self.drag_select_last_indices {
            return;
        }
        self.drag_select_last_indices.clone_from(&indices);
        let (first_path, last_path) = {
            let tab = &self.tabs[self.active];
            let path_at = |index: usize| {
                tab.view_entries
                    .get(index)
                    .and_then(|&entry| tab.entries.get(entry))
                    .map(|entry| entry.path.clone())
            };
            (
                indices.first().and_then(|&index| path_at(index)),
                indices.last().and_then(|&index| path_at(index)),
            )
        };
        let mut selected = self.tabs[self.active].selected.clone();
        // Remove the previous marquee footprint, then add the new one. The
        // control-held base selection is never removed, matching Explorer.
        for path in self.drag_select_previous.drain() {
            selected.remove(&path);
        }
        let mut marquee: HashSet<PathBuf> = HashSet::with_capacity(indices.len());
        {
            let tab = &self.tabs[self.active];
            for &index in &indices {
                if let Some(&entry) = tab.view_entries.get(index) {
                    if let Some(entry) = tab.entries.get(entry) {
                        marquee.insert(entry.path.clone());
                    }
                }
            }
        }
        for path in &marquee {
            selected.insert(path.clone());
        }
        self.drag_select_previous = marquee;
        if selected == self.tabs[self.active].selected {
            return;
        }
        {
            let tab = &mut self.tabs[self.active];
            tab.selected = selected;
            if let Some(first) = first_path {
                tab.anchor = Some(first);
            } else if self.drag_select_base.is_empty() {
                tab.anchor = None;
            }
            if let Some(last) = last_path {
                tab.cursor = Some(last);
            } else if self.drag_select_base.is_empty() {
                tab.cursor = None;
            }
        }
        self.refresh_selection_visuals();
    }

    fn selection_drag_end(&mut self) {
        self.drag_select_base.clear();
        self.drag_select_previous.clear();
        self.drag_select_last_indices.clear();
        self.push_stats();
        self.sync_drag_data();
        self.refresh_inspector(false);
        self.ui.invoke_grab_key_focus();
    }

    fn selection_indices(
        &self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        scroll: f32,
        viewport_width: f32,
    ) -> Vec<usize> {
        let tab = &self.tabs[self.active];
        let len = tab.view_entries.len();
        if len == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let content_y1 = y1 - scroll;
        let content_y2 = y2 - scroll;
        match self.view_mode {
            0 | 5 | 7 => {
                let row_height = match self.view_mode {
                    5 => 26.0,
                    7 => 64.0,
                    _ => {
                        if self.settings.comfortable {
                            36.0
                        } else {
                            28.0
                        }
                    }
                } * self.ui_zoom;
                if row_height <= 0.0 || content_y2 < 0.0 {
                    return out;
                }
                let start = (content_y1.max(0.0) / row_height).floor() as usize;
                let end = (content_y2 / row_height).floor() as usize;
                for index in start..=end.min(len - 1) {
                    out.push(index);
                }
            }
            mode @ (1 | 2 | 3 | 4 | 6) => {
                let (card_width, card_height, padding, spacing) = match mode {
                    1 => (186.0, 176.0, 16.0, 12.0),
                    2 => (158.0, 154.0, 16.0, 12.0),
                    3 => (126.0, 132.0, 16.0, 12.0),
                    4 => (90.0, 98.0, 12.0, 8.0),
                    _ => (240.0, 56.0, 14.0, 10.0),
                };
                let card_width = card_width * self.ui_zoom;
                let card_height = card_height * self.ui_zoom;
                let padding = padding * self.ui_zoom;
                let spacing = spacing * self.ui_zoom;
                if x2 < padding || content_y2 < padding {
                    return out;
                }
                let columns =
                    (((viewport_width - 2.0 * padding + spacing) / (card_width + spacing)).floor()
                        as usize)
                        .max(1);
                let col_start =
                    (((x1 - padding).max(0.0)) / (card_width + spacing)).floor() as usize;
                let col_end = (((x2 - padding).max(0.0)) / (card_width + spacing)).floor() as usize;
                if col_start >= columns {
                    return out;
                }
                let col_end = col_end.min(columns - 1);
                let row_start =
                    (((content_y1 - padding).max(0.0)) / (card_height + spacing)).floor() as usize;
                let row_end =
                    (((content_y2 - padding).max(0.0)) / (card_height + spacing)).floor() as usize;
                'rows: for row in row_start..=row_end {
                    for col in col_start..=col_end {
                        let index = row * columns + col;
                        if index >= len {
                            break 'rows;
                        }
                        out.push(index);
                    }
                }
            }
            _ => {}
        }
        out
    }

    fn view_entry(&self, index: usize) -> Option<&FsEntry> {
        let tab = &self.tabs[self.active];
        tab.view_entries
            .get(index)
            .and_then(|&entry_index| tab.entries.get(entry_index))
    }

    fn cursor_view_index(&self) -> Option<usize> {
        let tab = &self.tabs[self.active];
        let cursor = tab.cursor.as_ref()?;
        tab.view_entries
            .iter()
            .position(|&index| &tab.entries[index].path == cursor)
    }

    // ── Open / operate ────────────────────────────────────────────────────

    fn open_row(&mut self, index: i32) {
        let position = if index == -2 || index == -5 {
            self.cursor_view_index()
                .or_else(|| {
                    let tab = &self.tabs[self.active];
                    tab.view_entries.iter().position(|&entry_index| {
                        tab.selected.contains(&tab.entries[entry_index].path)
                    })
                })
                .or(if self.tabs[self.active].view_entries.is_empty() {
                    None
                } else {
                    Some(0)
                })
        } else {
            Some(index as usize)
        };
        let Some(position) = position else {
            return;
        };
        let target = self
            .view_entry(position)
            .map(|entry| (entry.path.clone(), entry.is_dir));
        let Some((path, is_dir)) = target else {
            return;
        };
        if is_dir {
            if index == -5 {
                self.new_tab(Some(path));
            } else {
                self.navigate_to(path, true);
            }
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_archive_name)
        {
            // Archives open in Refract by default so the two Rust apps feel
            // like one shell.
            match launch_refract(&[path.to_string_lossy().into_owned()]) {
                Ok(()) => self.ui.invoke_grab_key_focus(),
                Err(_) => {
                    ops::open_in_shell(&path);
                    self.ui.invoke_grab_key_focus();
                }
            }
        } else {
            ops::open_in_shell(&path);
            self.ui.invoke_grab_key_focus();
        }
    }

    fn open_row_new_tab(&mut self, index: i32) {
        let target = self
            .view_entry(index as usize)
            .map(|entry| (entry.path.clone(), entry.is_dir));
        let Some((path, is_dir)) = target else {
            return;
        };
        if is_dir {
            self.new_tab(Some(path));
        } else {
            ops::open_in_shell(&path);
        }
    }

    fn copy_selection(&mut self, cut: bool) {
        let selected = self.selected_paths();
        if selected.is_empty() {
            self.set_error("Select one or more items first.".into());
            return;
        }
        let windows_ok = platform::set_clipboard_files(&selected, cut);
        if windows_ok {
            self.last_clipboard_sequence = platform::clipboard_sequence();
        }
        let count = selected.len();
        self.clipboard = selected;
        self.clipboard_cut = cut;
        self.copied_flash = if cut {
            HashSet::new()
        } else {
            self.clipboard.iter().cloned().collect()
        };
        self.copied_flash_until = if cut {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(250))
        };
        self.ui.set_clipboard_has_items(true);
        self.ui.set_clipboard_is_cut(cut);
        // Cut cards dim immediately; copied cards flash an accent border.
        self.refresh_transient_flags();
        self.set_info(if windows_ok {
            format!(
                "{} {count} item(s) to the Windows clipboard",
                if cut { "Cut" } else { "Copied" }
            )
        } else {
            format!(
                "{} {count} item(s) inside Pane (Windows clipboard busy)",
                if cut { "Cut" } else { "Copied" }
            )
        });
        self.ui.invoke_grab_key_focus();
    }

    fn cancel_clipboard(&mut self) {
        self.clipboard.clear();
        self.clipboard_cut = false;
        self.copied_flash.clear();
        self.copied_flash_until = None;
        self.ui.set_clipboard_has_items(false);
        self.ui.set_clipboard_is_cut(false);
        self.refresh_transient_flags();
        self.set_info("Cut cancelled".into());
        self.ui.invoke_grab_key_focus();
    }

    fn paste(&mut self) {
        let (paths, cut) = if self.clipboard.is_empty() {
            // Pane can also paste files copied in Explorer or another manager.
            (platform::clipboard_files(), false)
        } else {
            (self.clipboard.clone(), self.clipboard_cut)
        };
        if paths.is_empty() {
            self.set_error("The clipboard has no files to paste.".into());
            return;
        }
        let dest = self.tabs[self.active].path.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let result = ops::paste_paths(&paths, &dest, cut);
            let (message, undo, highlight) = match result {
                Ok(pairs) => {
                    let message = if cut {
                        format!("Moved {} item(s) to {}", pairs.len(), dest.display())
                    } else {
                        format!("Copied {} item(s) to {}", pairs.len(), dest.display())
                    };
                    let undo = if cut {
                        pairs
                            .iter()
                            .map(|(source, target)| UndoAction::Move {
                                original: source.clone(),
                                current: target.clone(),
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let highlight = pairs.iter().map(|(_, target)| target.clone()).collect();
                    (Ok(message), undo, highlight)
                }
                Err(error) => (Err(error), Vec::new(), Vec::new()),
            };
            let _ = tx.send(UiEvent::OperationDone {
                message,
                refresh: true,
                undo,
                highlight,
            });
        });
    }

    fn delete_selection(&mut self, permanent: bool) {
        let selected = self.selected_paths();
        if selected.is_empty() {
            self.set_error("Select one or more items first.".into());
            self.ui.invoke_grab_key_focus();
            return;
        }
        let tx = self.event_tx.clone();
        // Fade and shrink the cards first, then remove them in the background.
        self.deleting = selected.iter().cloned().collect();
        self.refresh_transient_flags();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(160));
            let message = if permanent {
                ops::delete_permanently(&selected)
                    .map(|count| format!("Permanently deleted {count} item(s)"))
            } else {
                ops::recycle_paths(&selected)
                    .map(|_| format!("Moved {} item(s) to the Recycle Bin", selected.len()))
            };
            let _ = tx.send(UiEvent::OperationDone {
                message,
                refresh: true,
                undo: Vec::new(),
                highlight: Vec::new(),
            });
        });
    }

    fn compress_selection(&mut self) {
        let selected = self.selected_paths();
        if selected.is_empty() {
            self.set_error("Select one or more items to compress.".into());
            self.ui.invoke_grab_key_focus();
            return;
        }
        let dest = self.tabs[self.active].path.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let message = ops::compress_to_zip(&selected, &dest).map(|path| {
                format!(
                    "Created {}",
                    path.file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| "ZIP archive".into())
                )
            });
            let _ = tx.send(UiEvent::OperationDone {
                message,
                refresh: true,
                undo: Vec::new(),
                highlight: Vec::new(),
            });
        });
        self.ui.invoke_grab_key_focus();
    }

    fn extract_selection(&mut self) {
        let selected = self.selected_paths();
        let Some(archive) = selected.into_iter().find(|path| {
            path.extension()
                .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("zip"))
        }) else {
            self.set_error("Select a .zip archive to extract.".into());
            self.ui.invoke_grab_key_focus();
            return;
        };
        let dest = self.tabs[self.active].path.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let message = ops::extract_zip(&archive, &dest).map(|path| {
                format!(
                    "Extracted to {}",
                    path.file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| "the current folder".into())
                )
            });
            let _ = tx.send(UiEvent::OperationDone {
                message,
                refresh: true,
                undo: Vec::new(),
                highlight: Vec::new(),
            });
        });
        self.ui.invoke_grab_key_focus();
    }

    fn create_shortcuts_selection(&mut self) {
        let selected = self.selected_paths();
        if selected.is_empty() {
            self.set_error("Select one or more items first.".into());
            self.ui.invoke_grab_key_focus();
            return;
        }
        let dest = self.tabs[self.active].path.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let message = ops::create_shortcuts(&selected, &dest)
                .map(|count| format!("Created {count} shortcut(s)"));
            let _ = tx.send(UiEvent::OperationDone {
                message,
                refresh: true,
                undo: Vec::new(),
                highlight: Vec::new(),
            });
        });
        self.ui.invoke_grab_key_focus();
    }

    fn send_selection_to(&mut self, which: String) {
        let selected = self.selected_paths();
        if selected.is_empty() {
            self.set_error("Select one or more items first.".into());
            self.ui.invoke_grab_key_focus();
            return;
        }
        let label = match which.as_str() {
            "desktop" => "Desktop",
            "documents" => "Documents",
            "downloads" => "Downloads",
            "pictures" => "Pictures",
            "music" => "Music",
            "videos" => "Videos",
            _ => "the selected folder",
        };
        let Some(dest) = send_to_folder(&which) else {
            self.set_error("That Windows folder is not available.".into());
            self.ui.invoke_grab_key_focus();
            return;
        };
        let refresh = dest == self.tabs[self.active].path;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let message = ops::paste_paths(&selected, &dest, false)
                .map(|pairs| format!("Sent {} item(s) to {label}", pairs.len()));
            let _ = tx.send(UiEvent::OperationDone {
                message,
                refresh,
                undo: Vec::new(),
                highlight: Vec::new(),
            });
        });
        self.ui.invoke_grab_key_focus();
    }

    fn start_rename(&mut self) {
        self.begin_rename(false);
    }

    fn start_rename_with_type(&mut self) {
        self.begin_rename(true);
    }

    fn begin_rename(&mut self, include_type: bool) {
        let selected = self.selected_paths();
        let Some(path) = selected.first().cloned() else {
            self.set_error("Select an item to rename.".into());
            self.ui.invoke_grab_key_focus();
            return;
        };
        let is_file = path.is_file();
        let name = if include_type || !is_file {
            path.file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        } else {
            path.file_stem()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        self.rename_keep_extension = !include_type && is_file;
        self.rename_target = Some(path);
        self.rename_error_path = None;
        self.rename_error_until = None;
        self.renamed_flash.clear();
        self.renamed_flash_until = None;
        self.ui.set_rename_error(false);
        self.ui.set_rename_text(name.into());
        self.ui.set_rename_open(true);
        self.refresh_transient_flags();
    }

    fn submit_rename(&mut self, name: String) {
        let Some(target) = self.rename_target.take() else {
            self.ui.set_rename_open(false);
            return;
        };
        // "Rename" edits only the stem so the file type cannot be lost by an
        // accidental full-name replacement. "Rename (File Type)" opts into the
        // old behaviour explicitly.
        let name = if self.rename_keep_extension {
            if let Some(extension) = target.extension() {
                let extension = extension.to_string_lossy();
                let suffix = format!(".{extension}");
                if name.to_lowercase().ends_with(&suffix.to_lowercase()) {
                    name
                } else {
                    format!("{name}{suffix}")
                }
            } else {
                name
            }
        } else {
            name
        };
        match ops::rename_path(&target, &name) {
            Ok(new_path) => {
                {
                    let tab = &mut self.tabs[self.active];
                    if tab.selected.remove(&target) {
                        tab.selected.insert(new_path.clone());
                    }
                    if tab.anchor.as_ref() == Some(&target) {
                        tab.anchor = Some(new_path.clone());
                    }
                    if tab.cursor.as_ref() == Some(&target) {
                        tab.cursor = Some(new_path.clone());
                    }
                }
                self.size_cache.invalidate(&target);
                self.push_undo(UndoAction::Move {
                    original: target,
                    current: new_path.clone(),
                });
                self.ui.set_rename_open(false);
                self.rename_error_path = None;
                self.rename_error_until = None;
                self.ui.set_rename_error(false);
                self.renamed_flash.clear();
                self.renamed_flash.insert(new_path.clone());
                self.renamed_flash_until = Some(Instant::now() + Duration::from_millis(260));
                self.refresh_transient_flags();
                self.set_info(format!("Renamed to {name}"));
                self.refresh();
                self.sync_drag_data();
            }
            Err(error) => {
                self.rename_target = Some(target.clone());
                self.rename_error_path = Some(target);
                self.rename_error_until = Some(Instant::now() + Duration::from_millis(420));
                self.ui.set_rename_error(true);
                self.refresh_transient_flags();
                self.set_error(error);
            }
        }
        self.ui.invoke_grab_key_focus();
    }

    fn cancel_rename(&mut self) {
        self.rename_target = None;
        self.rename_keep_extension = true;
        self.rename_error_path = None;
        self.rename_error_until = None;
        self.ui.set_rename_error(false);
        self.ui.set_rename_open(false);
        self.refresh_transient_flags();
        self.ui.invoke_grab_key_focus();
    }

    fn begin_new_item(&mut self, kind: i32) {
        if kind == 2 {
            let dir = self.tabs[self.active].path.clone();
            match ops::create_paneignore(&dir) {
                Ok(path) => {
                    self.push_undo(UndoAction::Create {
                        path: path.clone(),
                        kind: 2,
                    });
                    self.refresh();
                    self.set_info(format!("Created {}", path.display()));
                }
                Err(error) => self.set_error(error),
            }
            self.ui.invoke_grab_key_focus();
            return;
        }
        self.new_item_kind = kind;
        let (title, default_name) = if kind == 1 {
            ("New text file", "New file.txt")
        } else {
            ("New folder", "New folder")
        };
        self.ui.set_new_item_title(title.into());
        self.ui.set_new_item_text(default_name.into());
        self.ui.set_new_item_open(true);
    }

    fn submit_new_item(&mut self, name: String) {
        let dir = self.tabs[self.active].path.clone();
        let kind = self.new_item_kind;
        let result = if kind == 1 {
            ops::create_file(&dir, &name)
        } else {
            ops::create_folder(&dir, &name)
        };
        match result {
            Ok(path) => {
                self.ui.set_new_item_open(false);
                self.size_cache.invalidate(&dir);
                self.push_undo(UndoAction::Create {
                    path: path.clone(),
                    kind,
                });
                self.pasted_flash.clear();
                self.pasted_flash.insert(path.clone());
                self.pasted_flash_until = Some(Instant::now() + Duration::from_millis(450));
                self.set_info(format!("Created {}", path.display()));
                self.refresh();
            }
            Err(error) => self.set_error(error),
        }
        self.ui.invoke_grab_key_focus();
    }

    fn cancel_new_item(&mut self) {
        self.ui.set_new_item_open(false);
        self.ui.invoke_grab_key_focus();
    }

    fn add_to_paneignore(&mut self, pattern: String) {
        let dir = self.tabs[self.active].path.clone();
        match add_ignore_pattern(&dir, &pattern) {
            Ok(file) => {
                // Never touch the entries/ignore VecModels inside this UI
                // callback: reset row focus, close popovers, and let the event
                // loop rebuild the list with try_borrow_mut().
                self.reset_row_transient_state();
                schedule_filter_refresh();
                self.set_info(format!("Added {pattern} to {}", file.display()));
            }
            Err(error) => self.set_error(format!("Could not write .paneignore: {error}")),
        }
    }

    fn remove_ignore(&mut self, pattern: String) {
        let dir = self.tabs[self.active].path.clone();
        match visibility::remove_ignore_pattern(&dir, &pattern) {
            Ok(()) => {
                self.reset_row_transient_state();
                schedule_filter_refresh();
                self.set_info(format!("Removed {pattern} from .paneignore"));
            }
            Err(error) => self.set_error(format!("Could not edit .paneignore: {error}")),
        }
    }

    fn refresh_ignore_model(&mut self) {
        let dir = self.tabs[self.active].path.clone();
        let rows: Vec<IgnoreRow> = visibility::local_patterns(&dir)
            .into_iter()
            .map(|pattern| IgnoreRow {
                pattern: pattern.into(),
            })
            .collect();
        self.ignore_model.set_vec(rows);
    }

    // ── Inspector / preview ───────────────────────────────────────────────

    fn clear_inspector(&mut self) {
        self.ui.set_inspector_title("".into());
        self.ui.set_inspector_subtitle("".into());
        self.ui.set_inspector_path("".into());
        self.ui.set_inspector_size("".into());
        self.ui.set_inspector_modified("".into());
        self.ui.set_inspector_created("".into());
        self.ui.set_inspector_accessed("".into());
        self.ui.set_inspector_attributes("".into());
        self.ui.set_inspector_type("".into());
        self.ui.set_inspector_bytes("".into());
        self.ui.set_inspector_children("".into());
        self.ui.set_inspector_is_folder(false);
        self.ui.set_inspector_share_text("".into());
        self.ui.set_inspector_bar_percent(0.0);
        self.clear_preview();
    }

    fn refresh_inspector(&mut self, restart_breakdown: bool) {
        // The inspector only needs the count and aggregate size for a
        // multi-selection; materialising and sorting the whole selection made
        // every Ctrl-click progressively more expensive.
        let (selected_count, single_path) = {
            let tab = &self.tabs[self.active];
            (
                tab.selected.len(),
                if tab.selected.len() == 1 {
                    tab.selected.iter().next().cloned()
                } else {
                    None
                },
            )
        };
        if selected_count == 0 {
            self.clear_inspector();
            if self.inspect_folder.is_some() || restart_breakdown {
                self.start_inspect(None);
            }
            return;
        }
        if selected_count > 1 {
            let (total, found) = {
                let tab = &self.tabs[self.active];
                let mut total = 0u64;
                let mut found = 0usize;
                for path in &tab.selected {
                    if let Some(index) = tab.entry_index.get(path) {
                        total = total.saturating_add(tab.entry_size(&tab.entries[*index]));
                        found += 1;
                    }
                }
                (total, found)
            };
            self.clear_preview();
            self.ui
                .set_inspector_title(format!("{selected_count} items selected").as_str().into());
            self.ui.set_inspector_subtitle("Multiple selection".into());
            self.ui.set_inspector_path("".into());
            self.ui.set_inspector_size(
                if found > 0 {
                    format_bytes(total)
                } else {
                    "Calculating…".into()
                }
                .as_str()
                .into(),
            );
            self.ui.set_inspector_bytes("".into());
            self.ui.set_inspector_modified("".into());
            self.ui.set_inspector_created("".into());
            self.ui.set_inspector_accessed("".into());
            self.ui.set_inspector_attributes("".into());
            self.ui.set_inspector_type("Selection".into());
            self.ui.set_inspector_is_folder(false);
            self.ui.set_inspector_children("".into());
            if self.inspect_folder.is_some() || restart_breakdown {
                self.start_inspect(None);
            }
            return;
        }

        let Some(path) = single_path else {
            return;
        };
        let (entry, size, total_bytes, max_folder) = {
            let tab = &self.tabs[self.active];
            let Some(index) = tab.entry_index.get(&path) else {
                return;
            };
            let entry = tab.entries[*index].clone();
            let size = tab.entry_size(&entry);
            // Only folder shares need the full-folder totals. File clicks skip
            // this O(n) walk entirely so single selection stays instant.
            let (total, max_folder) = if entry.is_dir {
                let total: u64 = tab
                    .view_entries
                    .iter()
                    .map(|&entry_index| tab.entry_size(&tab.entries[entry_index]))
                    .sum();
                let max_folder = tab
                    .view_entries
                    .iter()
                    .filter(|&&entry_index| tab.entries[entry_index].is_dir)
                    .map(|&entry_index| {
                        tab.sizes
                            .get(&tab.entries[entry_index].path)
                            .copied()
                            .unwrap_or(0)
                    })
                    .max()
                    .unwrap_or(0);
                (total, max_folder)
            } else {
                (0, 0)
            };
            (entry, size, total, max_folder)
        };

        let kind = if entry.is_dir && !entry.is_reparse {
            "Folder"
        } else if entry.is_dir {
            "Junction / reparse point"
        } else {
            "File"
        };
        let flags = entry.attribute_flags();
        let attributes = if flags.is_empty() {
            "NORMAL".to_string()
        } else {
            flags.join(" · ")
        };
        let known = !entry.is_dir || self.tabs[self.active].sizes.contains_key(&path);
        let total_text = if entry.is_dir {
            if known {
                format_bytes(size)
            } else {
                "Calculating in background…".into()
            }
        } else {
            format_bytes(size)
        };

        self.ui.set_inspector_title(entry.name.as_str().into());
        self.ui.set_inspector_subtitle(kind.into());
        self.ui
            .set_inspector_path(entry.path.to_string_lossy().as_ref().into());
        self.ui.set_inspector_size(total_text.into());
        self.ui.set_inspector_bytes(
            if known {
                format_exact_bytes(size)
            } else {
                String::new()
            }
            .as_str()
            .into(),
        );
        self.ui
            .set_inspector_modified(format_time(entry.modified).into());
        self.ui
            .set_inspector_created(format_time(entry.created).into());
        self.ui
            .set_inspector_accessed(format_time(entry.accessed).into());
        self.ui.set_inspector_type(kind.into());
        self.ui.set_inspector_attributes(attributes.into());
        self.ui.set_inspector_is_folder(entry.is_dir);

        if entry.is_dir {
            self.clear_preview();
            let denominator = if self.relative_scale {
                max_folder.max(1)
            } else {
                total_bytes.max(1)
            };
            let share = if known && size > 0 {
                size as f64 / denominator as f64 * 100.0
            } else {
                0.0
            };
            let share_text = if known {
                format!(
                    "{} · {} · {}",
                    format_bytes(size),
                    percent(share),
                    thermal_tier(share as f32)
                )
            } else {
                "Calculating…".to_string()
            };
            self.ui.set_inspector_share_text(share_text.as_str().into());
            self.ui.set_inspector_bar_percent(share as f32);
            self.ui.set_inspector_bar_color(thermal_color(share as f32));
            let same_folder = self.inspect_folder.as_ref() == Some(&path);
            if restart_breakdown || !same_folder {
                self.start_inspect(Some(path.clone()));
            }
        } else {
            self.ui.set_inspector_share_text("".into());
            self.ui.set_inspector_bar_percent(0.0);
            self.ui.set_inspector_children("".into());
            if self.inspect_folder.is_some() || restart_breakdown {
                self.start_inspect(None);
            }
            if self.preview_path.as_ref() != Some(&path) || restart_breakdown {
                self.start_preview(path.clone());
            }
        }
    }

    fn start_inspect(&mut self, folder: Option<PathBuf>) {
        self.inspector_cancel.store(true, Ordering::Relaxed);
        self.inspector_gen = self.inspector_gen.wrapping_add(1);
        let generation = self.inspector_gen;
        self.inspector_cancel = Arc::new(AtomicBool::new(false));
        self.inspect_children.clear();
        self.inspect_sizes.clear();
        self.inspect_folder = folder.clone();
        self.breakdown_model.set_vec(Vec::new());
        self.ui.set_inspector_children("".into());

        let Some(folder) = folder else {
            return;
        };
        let cancel = self.inspector_cancel.clone();
        let tx = self.event_tx.clone();
        let pool = self.size_pool.clone();
        thread::Builder::new()
            .name("pane-inspect".into())
            .spawn(move || {
                let Ok(entries) = scanner::scan_directory(&folder) else {
                    return;
                };
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let mut items = Vec::new();
                for entry in entries {
                    if entry.is_reparse {
                        continue;
                    }
                    items.push(InspectChild {
                        path: entry.path.clone(),
                        name: entry.name.clone(),
                        is_folder: entry.is_dir,
                        direct_size: if entry.is_dir { 0 } else { entry.size },
                    });
                }
                let _ = tx.send(UiEvent::InspectChildren {
                    generation,
                    folder: folder.clone(),
                    items: items.clone(),
                });
                for item in items.iter().filter(|item| item.is_folder) {
                    pool.submit(
                        item.path.clone(),
                        SizeScope::Inspect(generation),
                        cancel.clone(),
                    );
                }
            })
            .ok();
    }

    fn handle_inspect_children(&mut self, generation: u64, items: Vec<InspectChild>) {
        if generation != self.inspector_gen {
            return;
        }
        let folders = items.iter().filter(|item| item.is_folder).count();
        let files = items.len() - folders;
        self.ui.set_inspector_children(
            format!("{folders} folders · {files} files · immediate children")
                .as_str()
                .into(),
        );
        self.inspect_children = items;
        self.rebuild_breakdown();
    }

    fn rebuild_breakdown(&mut self) {
        let mut rows: Vec<(String, u64, bool)> = self
            .inspect_children
            .iter()
            .map(|child| {
                let size = if child.is_folder {
                    self.inspect_sizes
                        .get(&child.path)
                        .copied()
                        .unwrap_or(child.direct_size)
                } else {
                    child.direct_size
                };
                (child.name.clone(), size, child.is_folder)
            })
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        rows.truncate(8);
        let max = rows.first().map(|row| row.1).unwrap_or(0).max(1);
        let model_rows: Vec<BreakdownRow> = rows
            .iter()
            .map(|(name, size, is_folder)| {
                let share = *size as f64 / max as f64 * 100.0;
                BreakdownRow {
                    name: name.as_str().into(),
                    size_text: if *size == 0 && *is_folder {
                        "…".into()
                    } else {
                        format_bytes(*size).into()
                    },
                    percent: share as f32,
                    is_folder: *is_folder,
                    bar_color: thermal_color(share as f32),
                }
            })
            .collect();
        self.breakdown_model.set_vec(model_rows);
    }

    fn clear_preview(&mut self) {
        self.preview_path = None;
        self.preview_cancel.store(true, Ordering::Relaxed);
        self.ui.set_preview_kind(0);
        self.ui.set_preview_text("".into());
        self.ui.set_preview_image(slint::Image::default());
    }

    fn start_preview(&mut self, path: PathBuf) {
        self.preview_cancel.store(true, Ordering::Relaxed);
        self.preview_gen = self.preview_gen.wrapping_add(1);
        let generation = self.preview_gen;
        self.preview_cancel = Arc::new(AtomicBool::new(false));
        self.preview_path = Some(path.clone());
        self.ui.set_preview_kind(3);
        self.ui.set_preview_text("".into());
        self.ui.set_preview_image(slint::Image::default());

        let cancel = self.preview_cancel.clone();
        let tx = self.event_tx.clone();
        thread::Builder::new()
            .name("pane-preview".into())
            .spawn(move || {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let preview = preview::load(&path, false);
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(UiEvent::Preview {
                    generation,
                    preview,
                });
            })
            .ok();
    }

    fn handle_preview(&mut self, generation: u64, preview: Preview) {
        if generation != self.preview_gen {
            return;
        }
        match preview {
            Preview::None => {
                self.ui.set_preview_kind(0);
            }
            Preview::Text(text) => {
                self.ui.set_preview_kind(1);
                self.ui.set_preview_text(text.as_str().into());
            }
            Preview::Image {
                width,
                height,
                rgba,
            } => {
                let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &rgba, width, height,
                );
                self.ui.set_preview_image(slint::Image::from_rgba8(buffer));
                self.ui.set_preview_kind(2);
            }
            Preview::Message(message) => {
                self.ui.set_preview_kind(4);
                self.ui.set_preview_text(message.as_str().into());
            }
        }
    }

    // ── Undo / redo ───────────────────────────────────────────────────────

    fn push_undo(&mut self, action: UndoAction) {
        self.undo_stack.push(action);
        self.redo_stack.clear();
        self.push_undo_state();
    }

    fn push_undo_state(&self) {
        self.ui.set_can_undo(!self.undo_stack.is_empty());
        self.ui.set_can_redo(!self.redo_stack.is_empty());
    }

    fn undo(&mut self) {
        let Some(action) = self.undo_stack.pop() else {
            return;
        };
        match apply_undo(&action, true) {
            Ok(()) => {
                self.redo_stack.push(action);
                self.set_info("Undone".into());
            }
            Err(error) => {
                self.undo_stack.push(action);
                self.set_error(error);
            }
        }
        self.push_undo_state();
        self.refresh();
    }

    fn redo(&mut self) {
        let Some(action) = self.redo_stack.pop() else {
            return;
        };
        match apply_undo(&action, false) {
            Ok(()) => {
                self.undo_stack.push(action);
                self.set_info("Redone".into());
            }
            Err(error) => {
                self.redo_stack.push(action);
                self.set_error(error);
            }
        }
        self.push_undo_state();
        self.refresh();
    }

    // ── Quick Access pins ─────────────────────────────────────────────────

    /// Whether a path currently has a visible row in Quick Access, whether it
    /// comes from a known folder or from the user's pins.
    fn quick_visible_path(&self, path: &Path) -> bool {
        if self.quick.iter().any(|item| item.path == path) {
            return !self.settings.hidden_quick.iter().any(|item| item == path);
        }
        self.settings.pins.iter().any(|pin| pin == path)
    }

    fn pin_selection(&mut self) {
        let selected = self.selected_paths();
        if selected.is_empty() {
            return;
        }
        let all_visible = selected.iter().all(|path| self.quick_visible_path(path));
        if all_visible {
            for path in &selected {
                let builtin = self.quick.iter().any(|item| item.path == *path);
                self.settings.remove_quick(path, builtin);
            }
            self.set_info(format!(
                "Removed {} item(s) from Quick Access",
                selected.len()
            ));
        } else {
            let mut added = 0usize;
            for path in selected.iter() {
                if !self.quick_visible_path(path) {
                    self.settings.add_pin(path.clone());
                    added += 1;
                }
            }
            self.set_info(format!("Pinned {added} item(s) to Quick Access"));
        }
        self.save_settings();
        self.push_models();
        self.ui.invoke_grab_key_focus();
    }

    fn pin_path(&mut self, path: String) {
        let path = PathBuf::from(path);
        if self.quick_visible_path(&path) {
            self.set_info("Already in Quick Access".into());
            self.ui.invoke_grab_key_focus();
            return;
        }
        self.settings.add_pin(path);
        self.save_settings();
        self.push_models();
        self.set_info("Pinned to Quick Access".into());
    }

    fn unpin_path(&mut self, path: String) {
        let path = PathBuf::from(path);
        let builtin = self.quick.iter().any(|item| item.path == path);
        self.settings.remove_quick(&path, builtin);
        self.save_settings();
        self.push_models();
        self.set_info("Unpinned from Quick Access".into());
    }

    fn move_pin(&mut self, path: String, delta: i32) {
        self.settings.move_pin(Path::new(&path), delta);
        self.save_settings();
        self.push_models();
    }

    /// Pins actually rendered in Quick Access, in display order.
    fn visible_quick_pins(&self) -> Vec<PathBuf> {
        let mut seen: HashSet<PathBuf> = self.quick.iter().map(|item| item.path.clone()).collect();
        let mut out = Vec::new();
        for pin in &self.settings.pins {
            if seen.insert(pin.clone()) {
                out.push(pin.clone());
            }
        }
        out
    }

    fn reorder_pins(&mut self, from: i32, to: i32) {
        let mut displayed = self.visible_quick_pins();
        let len = displayed.len();
        if len < 2 {
            return;
        }
        let from = from.clamp(0, len as i32 - 1) as usize;
        let to = to.clamp(0, len as i32 - 1) as usize;
        if from == to {
            return;
        }
        let moved = displayed.remove(from);
        displayed.insert(to, moved);
        // Keep pins that are not rendered (duplicates of built-in rows) intact.
        let displayed_set: HashSet<&PathBuf> = displayed.iter().collect();
        let mut hidden: Vec<PathBuf> = self
            .settings
            .pins
            .iter()
            .filter(|pin| !displayed_set.contains(pin))
            .cloned()
            .collect();
        displayed.append(&mut hidden);
        self.settings.pins = displayed;
        self.save_settings();
        self.push_models();
    }

    fn remove_quick(&mut self, path: String) {
        if path == RECYCLE_BIN_PATH {
            return;
        }
        let path = PathBuf::from(path);
        let builtin = self.quick.iter().any(|item| item.path == path);
        self.settings.remove_quick(&path, builtin);
        self.save_settings();
        self.push_models();
        self.set_info("Removed from Quick Access".into());
        self.ui.invoke_grab_key_focus();
    }

    // ── Drag and drop ─────────────────────────────────────────────────────

    fn can_drop(&self, dest: &str, data: &slint::DataTransfer) -> bool {
        let dest = PathBuf::from(dest);
        if !dest.is_dir() {
            return false;
        }
        let Ok(paths) = data.file_paths() else {
            return false;
        };
        let mut any = false;
        for source in paths {
            any = true;
            if source == dest {
                return false;
            }
            // A folder can never be moved into itself or one of its children.
            // `starts_with` already excludes file sources, so no extra
            // filesystem metadata call is needed for every dragged item.
            if dest.starts_with(&source) {
                return false;
            }
            if source.parent() == Some(dest.as_path()) {
                return false;
            }
        }
        any
    }

    fn perform_drop(&mut self, dest: String, data: slint::DataTransfer, copy: bool) {
        let dest = PathBuf::from(dest);
        let Ok(paths) = data.file_paths() else {
            return;
        };
        let sources: Vec<PathBuf> = paths.map(Path::to_path_buf).collect();
        if sources.is_empty() {
            return;
        }
        let tx = self.event_tx.clone();
        let dest_clone = dest.clone();
        thread::spawn(move || {
            // Drag/move semantics come from the drop action itself. The old
            // copy-then-wait-for-drag-finished handshake never completed because
            // the UI never raised drag-finished, leaving duplicated originals.
            let result = ops::paste_paths(&sources, &dest_clone, !copy);
            match result {
                Ok(pairs) => {
                    let _ = tx.send(UiEvent::DropDone {
                        dest: dest_clone,
                        pairs,
                        copy,
                    });
                }
                Err(error) => {
                    let _ = tx.send(UiEvent::OperationDone {
                        message: Err(error),
                        // A drop can move some sources before a later one fails.
                        refresh: true,
                        undo: Vec::new(),
                        highlight: Vec::new(),
                    });
                }
            }
        });
    }

    fn resolve_path(&self, name: &str) -> String {
        let path = Path::new(name);
        if path.is_absolute() {
            return name.to_string();
        }
        let path = self.tabs[self.active].path.join(path);
        path.to_string_lossy().to_string()
    }

    /// Tab-completes the current address against the filesystem.
    fn complete_address(&self, input: &str) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return input.to_string();
        }
        let ends_with_separator = trimmed.ends_with('\\') || trimmed.ends_with('/');
        let path = PathBuf::from(trimmed);
        let (dir, prefix) = if ends_with_separator {
            (path, String::new())
        } else if path.is_dir() {
            return input.to_string();
        } else {
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => (
                    if parent.as_os_str().is_empty() {
                        PathBuf::from(".")
                    } else {
                        parent.to_path_buf()
                    },
                    name.to_string_lossy().to_string(),
                ),
                _ => return input.to_string(),
            }
        };
        let Ok(entries) = scanner::scan_directory(&dir) else {
            return input.to_string();
        };
        let prefix_lower = prefix.to_lowercase();
        let mut matches: Vec<String> = entries
            .into_iter()
            .filter(|entry| entry.name.to_lowercase().starts_with(&prefix_lower))
            .map(|entry| entry.name)
            .collect();
        if matches.is_empty() {
            return input.to_string();
        }
        matches.sort_by(|a, b| natural_name_cmp(a, b));
        let chosen = if matches.len() == 1 {
            matches[0].clone()
        } else {
            let mut common = matches[0].clone();
            for candidate in &matches[1..] {
                common = common_prefix(&common, candidate);
                if common.is_empty() {
                    break;
                }
            }
            if common.len() <= prefix.len() {
                return input.to_string();
            }
            common
        };
        dir.join(chosen).to_string_lossy().to_string()
    }

    fn can_pin(&self, data: &slint::DataTransfer) -> bool {
        data.has_file_paths()
    }

    fn pin_transfer(&mut self, data: slint::DataTransfer) {
        let Ok(paths) = data.file_paths() else {
            return;
        };
        let mut added = 0usize;
        for path in paths {
            let path = path.to_path_buf();
            if !self.quick_visible_path(&path) {
                // add_pin also clears a stale hidden_quick mark, so a folder
                // removed earlier becomes visible again when dropped back in.
                self.settings.add_pin(path);
                added += 1;
            }
        }
        if added > 0 {
            self.save_settings();
            self.push_models();
            self.set_info(format!("Pinned {added} item(s) to Quick Access"));
        }
    }

    // ── Theme / visibility / layout ───────────────────────────────────────

    fn toggle_theme(&mut self) {
        self.settings.dark = !self.settings.dark;
        self.ui.global::<PaneTheme>().set_dark(self.settings.dark);
        platform::apply_theme(self.hwnd, self.settings.dark);
        platform::set_window_icon(self.hwnd, self.settings.dark);
        self.apply_backdrop(self.settings.dark);
        self.save_settings();
    }

    /// Re-grades the captured blur into the theme's glass palette while keeping
    /// the wallpaper's hue. Dark mode compresses it to a soft, desaturated
    /// charcoal; light mode lifts it into a bright, low-saturation frost.
    fn apply_backdrop(&mut self, dark: bool) {
        let Some((width, height, pixels)) = &self.backdrop_rgba else {
            return;
        };
        let mut rgba = Vec::with_capacity(pixels.len());
        for pixel in pixels.chunks_exact(4) {
            let [red, green, blue] = grade_backdrop(pixel[0], pixel[1], pixel[2], dark);
            rgba.extend_from_slice(&[red, green, blue, 255]);
        }
        let buffer =
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, *width, *height);
        self.ui.set_backdrop(slint::Image::from_rgba8(buffer));
    }

    fn toggle_scale(&mut self) {
        self.relative_scale = !self.relative_scale;
        self.ui.set_relative_scale(self.relative_scale);
        self.rebuild_view(UpdateMode::Live);
        self.refresh_inspector(false);
        self.ui.invoke_grab_key_focus();
    }

    fn toggle_inspector(&mut self) {
        self.show_inspector = !self.show_inspector;
        self.ui.set_show_inspector(self.show_inspector);
        if self.show_inspector {
            self.refresh_inspector(false);
        }
    }

    fn set_show_extensions(&mut self, enabled: bool) {
        self.settings.show_extensions = enabled;
        self.ui.set_show_extensions(enabled);
        self.save_settings();
        // Inactive tabs rebuild from their cached entries on next switch.
        for tab in &mut self.tabs {
            tab.view_ready = false;
        }
        self.rebuild_view(UpdateMode::Full);
        self.ui.invoke_grab_key_focus();
    }

    fn toggle_density(&mut self) {
        self.settings.comfortable = !self.settings.comfortable;
        self.ui.set_row_height(if self.settings.comfortable {
            36.0
        } else {
            28.0
        });
        self.save_settings();
        self.ui.invoke_grab_key_focus();
    }

    fn cycle_sidebar(&mut self) {
        self.settings.sidebar_mode = (self.settings.sidebar_mode + 1) % 3;
        self.ui.set_sidebar_mode(self.settings.sidebar_mode);
        self.save_settings();
        self.ui.invoke_grab_key_focus();
    }

    fn set_sidebar_mode(&mut self, mode: i32) {
        self.settings.sidebar_mode = mode.clamp(0, 2);
        self.ui.set_sidebar_mode(self.settings.sidebar_mode);
        self.save_settings();
    }

    fn commit_sidebar_width(&mut self, width: f32) {
        self.settings.sidebar_width = width.clamp(170.0, 380.0);
        self.ui.set_sidebar_width(self.settings.sidebar_width);
        self.save_settings();
    }

    fn commit_column_widths(
        &mut self,
        name: f32,
        size: f32,
        share: f32,
        flags: f32,
        kind: f32,
        modified: f32,
    ) {
        self.settings.columns = [
            clamp_column(0, name),
            clamp_column(1, size),
            clamp_column(2, share),
            clamp_column(3, flags),
            clamp_column(4, kind),
            clamp_column(5, modified),
        ];
        self.save_settings();
    }

    fn toggle_visibility(&mut self, which: i32) {
        match which {
            0 => self.filters.show_hidden = !self.filters.show_hidden,
            1 => self.filters.show_system = !self.filters.show_system,
            2 => self.filters.show_dotfiles = !self.filters.show_dotfiles,
            _ => return,
        }
        // Invalidate row focus and popovers before the model changes.
        self.reset_row_transient_state();
        self.ui.set_show_hidden(self.filters.show_hidden);
        self.ui.set_show_system(self.filters.show_system);
        self.ui.set_show_dotfiles(self.filters.show_dotfiles);
        schedule_filter_refresh();
    }

    /// Reset every transient row reference so a model rebuild cannot observe a
    /// stale selection, hover, or open row-level popover.
    fn reset_row_transient_state(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        {
            let tab = &mut self.tabs[self.active];
            tab.selected.clear();
            tab.anchor = None;
            tab.cursor = None;
        }
        self.reveal_pending = -1;
        self.ui.set_selected_index(-1);
        self.ui.set_hovered_index(-1);
        self.ui.invoke_dismiss_row_popovers();
    }

    /// Runs from the Slint event loop (never from a checkbox callback) and
    /// rebuilds the visible list + ignore rules in one coalesced pass.
    fn flush_filter_refresh(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        {
            let tab = &mut self.tabs[self.active];
            tab.ignore = IgnoreRules::load_for(&tab.path);
        }
        self.ui.set_selected_index(-1);
        self.ui.set_hovered_index(-1);
        self.ui.invoke_dismiss_row_popovers();
        self.reveal_pending = -1;
        self.rebuild_view(UpdateMode::Full);
        self.refresh_ignore_model();
        self.sync_drag_data();
        self.refresh_inspector(true);
    }

    fn dismiss_toast(&mut self) {
        self.toast = None;
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.error = None;
        }
        self.ui.set_toast_text("".into());
    }

    // ── Settings / system integration ─────────────────────────────────────

    fn open_settings(&mut self) {
        self.ui
            .set_default_manager_enabled(default_manager::is_registered());
        self.ui.set_win_e_enabled(self.settings.win_e_hotkey);
        self.ui.set_start_minimized(self.settings.start_minimized);
        self.ui.set_settings_open(true);
    }

    fn close_settings(&mut self) {
        self.ui.set_settings_open(false);
        self.ui.invoke_grab_key_focus();
    }

    fn push_custom_themes(&mut self) {
        let themes = self
            .settings
            .custom_themes
            .iter()
            .map(|theme| ThemeEntry {
                name: theme.name.as_str().into(),
                accent: parse_theme_color(&theme.accent),
                base: parse_theme_color(&theme.base),
                base_preset: theme.base_preset,
            })
            .collect::<Vec<_>>();
        self.ui
            .set_custom_themes(slint::ModelRc::new(slint::VecModel::from(themes)));
    }

    fn apply_theme_preset(&mut self, preset: i32) {
        let preset = preset.clamp(0, 8);
        self.settings.theme_preset = preset;
        self.ui.global::<PaneTheme>().set_preset(preset);
        self.save_settings();
    }

    fn set_glass_enabled(&mut self, enabled: bool) {
        self.settings.glass_effects = enabled;
        self.ui.global::<PaneTheme>().set_glass_enabled(enabled);
        self.save_settings();
        self.set_info(
            if enabled {
                "Glass effects enabled"
            } else {
                "Solid theme enabled"
            }
            .into(),
        );
    }

    fn apply_custom_theme(&mut self, index: i32) {
        let Some(theme) = self
            .settings
            .custom_themes
            .get(index.max(0) as usize)
            .cloned()
        else {
            return;
        };
        self.settings.theme_preset = 6;
        self.settings.custom_accent = theme.accent.clone();
        self.settings.custom_base = theme.base.clone();
        self.settings.custom_base_preset = theme.base_preset;
        let accent = parse_theme_color(&theme.accent);
        let base = parse_theme_color(&theme.base);
        let global = self.ui.global::<PaneTheme>();
        global.set_preset(6);
        global.set_custom_accent(accent);
        global.set_custom_base(base);
        global.set_custom_base_preset(theme.base_preset);
        self.save_settings();
    }

    fn create_custom_theme(
        &mut self,
        name: slint::SharedString,
        accent: slint::Color,
        base: slint::Color,
    ) {
        let name = name.trim();
        if name.is_empty() {
            self.set_error("Give the custom theme a name first.".into());
            return;
        }
        let name: String = name.chars().take(40).collect();
        let accent = color_to_hex(accent);
        let base = color_to_hex(base);
        if let Some(existing) = self
            .settings
            .custom_themes
            .iter_mut()
            .find(|theme| theme.name.eq_ignore_ascii_case(&name))
        {
            existing.accent = accent.clone();
            existing.base = base.clone();
            existing.base_preset = 0;
        } else {
            if self.settings.custom_themes.len() >= 32 {
                self.set_error("Custom theme limit reached (32).".into());
                return;
            }
            self.settings.custom_themes.push(CustomTheme {
                name: name.clone(),
                accent: accent.clone(),
                base: base.clone(),
                base_preset: 0,
            });
        }
        self.settings.theme_preset = 6;
        self.settings.custom_accent = accent.clone();
        self.settings.custom_base = base.clone();
        self.settings.custom_base_preset = 0;
        let global = self.ui.global::<PaneTheme>();
        global.set_preset(6);
        global.set_custom_accent(parse_theme_color(&accent));
        global.set_custom_base(parse_theme_color(&base));
        global.set_custom_base_preset(0);
        self.push_custom_themes();
        self.save_settings();
        self.set_info(format!("Saved theme \"{name}\"."));
    }

    fn delete_custom_theme(&mut self, index: i32) {
        let index = index.max(0) as usize;
        if index < self.settings.custom_themes.len() {
            let removed = self.settings.custom_themes.remove(index);
            self.push_custom_themes();
            self.save_settings();
            self.set_info(format!("Removed theme \"{}\".", removed.name));
        }
    }

    fn set_font_family(&mut self, family: slint::SharedString) {
        let family = family.trim();
        if family.is_empty() {
            return;
        }
        self.settings.font_family = family.to_string();
        self.ui.global::<PaneTheme>().set_font_family(family.into());
        self.save_settings();
    }

    fn set_text_scale(&mut self, scale: f32) {
        let scale = scale.clamp(0.85, 1.30);
        self.settings.text_scale = scale;
        self.ui.global::<PaneTheme>().set_text_scale(scale);
        self.save_settings();
    }

    fn set_selection_bar_mode(&mut self, mode: i32) {
        self.settings.selection_bar_mode = mode.clamp(0, 2);
        self.ui
            .set_selection_bar_mode(self.settings.selection_bar_mode);
        self.save_settings();
    }

    fn set_default_manager(&mut self, enabled: bool) {
        let result = if enabled {
            default_manager::register()
        } else {
            default_manager::unregister()
        };
        match result {
            Ok(()) => {
                self.settings.default_manager = enabled;
                self.save_settings();
                self.ui.set_default_manager_enabled(enabled);
                self.set_info(if enabled {
                    "Pane is now the default handler for folders and drives.".into()
                } else {
                    "Windows File Explorer restored as the default handler.".into()
                });
            }
            Err(error) => {
                self.ui.set_default_manager_enabled(!enabled);
                self.set_error(format!("Windows integration failed: {error}"));
            }
        }
    }

    fn set_win_e(&mut self, enabled: bool) {
        self.settings.win_e_hotkey = enabled;
        if enabled {
            if self.win_e_hook.is_none() {
                self.win_e_hook = default_manager::start_win_e_hook();
            }
        } else {
            self.win_e_hook = None;
        }
        self.ui.set_win_e_enabled(enabled);
        self.save_settings();
        self.set_info(if enabled {
            "Win+E will open Pane while it is running.".into()
        } else {
            "Win+E interception disabled.".into()
        });
    }

    fn set_start_minimized(&mut self, _enabled: bool) {
        // No tray icon yet: keep Pane visible so it can never launch into an
        // invisible minimized state.
        self.settings.start_minimized = false;
        self.ui.set_start_minimized(false);
        self.save_settings();
    }

    fn restore_explorer(&mut self) {
        match default_manager::unregister() {
            Ok(()) => {
                self.settings.default_manager = false;
                self.settings.win_e_hotkey = false;
                self.win_e_hook = None;
                self.ui.set_default_manager_enabled(false);
                self.ui.set_win_e_enabled(false);
                self.save_settings();
                self.set_info("Windows File Explorer restored as default.".into());
            }
            Err(error) => self.set_error(format!("Could not restore Explorer: {error}")),
        }
    }

    fn finish_setup(
        &mut self,
        dark: bool,
        sidebar_mode: i32,
        default_manager_enabled: bool,
        _start_minimized: bool,
        win_e: bool,
    ) {
        self.settings.dark = dark;
        self.ui.global::<PaneTheme>().set_dark(dark);
        platform::apply_theme(self.hwnd, dark);
        platform::set_window_icon(self.hwnd, dark);
        self.apply_backdrop(dark);
        self.settings.sidebar_mode = sidebar_mode.clamp(0, 2);
        self.ui.set_sidebar_mode(self.settings.sidebar_mode);
        self.settings.start_minimized = false;
        self.ui.set_start_minimized(false);
        self.settings.first_run_completed = true;

        let mut registered = false;
        if default_manager_enabled {
            match default_manager::register() {
                Ok(()) => registered = true,
                Err(error) => self.set_error(format!("Windows integration failed: {error}")),
            }
        } else {
            let _ = default_manager::unregister();
        }
        self.settings.default_manager = registered;
        self.ui.set_default_manager_enabled(registered);

        self.settings.win_e_hotkey = win_e;
        if win_e && self.win_e_hook.is_none() {
            self.win_e_hook = default_manager::start_win_e_hook();
        } else if !win_e {
            self.win_e_hook = None;
        }
        self.ui.set_win_e_enabled(win_e);

        self.save_settings();
        self.ui.set_first_run_open(false);
        self.push_chrome();
        if registered {
            self.set_info("Setup complete — Pane is ready.".into());
        }
    }

    fn open_visibility(&mut self) {
        self.refresh_ignore_model();
        self.ui.set_visibility_open(true);
    }

    fn close_visibility(&mut self) {
        self.ui.set_visibility_open(false);
        self.ui.invoke_grab_key_focus();
    }

    // ── Command palette ───────────────────────────────────────────────────

    fn open_palette(&mut self) {
        self.ui.set_palette_filter("".into());
        self.palette_model.set_vec(self.commands.clone());
        self.ui.set_palette_open(true);
    }

    fn close_palette(&mut self) {
        self.ui.set_palette_open(false);
        self.ui.invoke_grab_key_focus();
    }

    fn palette_filter_changed(&mut self, filter: String) {
        let needle = filter.to_lowercase();
        let rows: Vec<CommandRow> = self
            .commands
            .iter()
            .filter(|command| {
                needle.is_empty()
                    || command.label.to_lowercase().contains(&needle)
                    || command.id.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        self.palette_model.set_vec(rows);
        self.ui.set_palette_filter(filter.as_str().into());
    }

    fn execute_command(&mut self, id: String) {
        match id.as_str() {
            "new-folder" => self.begin_new_item(0),
            "new-file" => self.begin_new_item(1),
            "new-paneignore" => self.begin_new_item(2),
            "cut" => self.copy_selection(true),
            "copy" => self.copy_selection(false),
            "paste" => self.paste(),
            "rename" => self.start_rename(),
            "delete" => self.delete_selection(false),
            "delete-permanent" => self.delete_selection(true),
            "properties" => self.open_properties_selection(),
            "terminal" => self.open_terminal_current(),
            "copy-path" => self.copy_path(),
            "pin" => self.pin_selection(),
            "refresh" => self.refresh(),
            "toggle-theme" => self.toggle_theme(),
            "toggle-inspector" => self.toggle_inspector(),
            "toggle-density" => self.toggle_density(),
            "cycle-sidebar" => self.cycle_sidebar(),
            "visibility" => self.open_visibility(),
            "settings" => self.open_settings(),
            "refract-open" => self.open_selection_in_refract(),
            "refract-extract" => self.extract_selection_with_refract(2),
            "refract-compress" => self.compress_selection_with_refract(),
            "undo" => self.undo(),
            "redo" => self.redo(),
            "sort-name" => self.apply_sort(0, true),
            "sort-size" => self.apply_sort(1, false),
            "sort-date" => self.apply_sort(4, false),
            "view-details" => self.set_view_mode(0),
            "view-large-icons" => self.set_view_mode(2),
            "view-xl-icons" => self.set_view_mode(1),
            "view-tiles" => self.set_view_mode(6),
            "zoom-reset" => self.set_zoom(1.0),
            "next-tab" => self.cycle_tab(1),
            "new-tab" => self.new_tab(None),
            "close-tab" => self.close_tab(-1),
            "go-up" => self.go_up(),
            "open-settings" => self.open_settings(),
            "export-report" => self.export_report(),
            "reopen-closed-tab" => self.reopen_closed_tab(),
            "recycle-bin" => self.open_recycle_bin(),
            "toggle-extensions" => {
                let enabled = !self.settings.show_extensions;
                self.set_show_extensions(enabled);
            }
            "next-theme" => {
                let next = (self.settings.theme_preset + 1) % 9;
                self.apply_theme_preset(next);
            }
            _ => {}
        }
    }

    // ── Breadcrumb dropdown ───────────────────────────────────────────────

    // ── Back/Forward history dropdowns (Explorer right-click parity) ─────

    /// Builds the history list for the Back (direction -1) or Forward (+1)
    /// button menu, nearest entries first, mirroring Explorer.
    fn open_history_menu(&mut self, direction: i32, x: f32, y: f32) {
        let rows: Vec<HistoryRow> = {
            let tab = &self.tabs[self.active];
            let mut positions: Vec<usize> = if direction < 0 {
                (0..tab.history_index).rev().collect()
            } else {
                ((tab.history_index + 1)..tab.history.len()).collect()
            };
            if direction < 0 {
                // `rev()` on the range above already yields nearest-first;
                // keep the sort stable for very long histories.
                positions.sort_unstable_by(|a, b| b.cmp(a));
            }
            positions
                .into_iter()
                .take(24)
                .map(|position| {
                    let path = &tab.history[position];
                    HistoryRow {
                        label: path.to_string_lossy().as_ref().into(),
                        path: path.to_string_lossy().as_ref().into(),
                        position: position as i32,
                        current: position == tab.history_index,
                    }
                })
                .collect()
        };
        self.history_model.set_vec(rows);
        self.ui.set_history_menu_x(x);
        self.ui.set_history_menu_y(y);
        self.ui.set_history_menu_direction(direction);
    }

    fn history_jump(&mut self, position: i32) {
        if position < 0 {
            return;
        }
        let position = position as usize;
        let tab = &self.tabs[self.active];
        if position >= tab.history.len() {
            return;
        }
        let path = tab.history[position].clone();
        self.tabs[self.active].history_index = position;
        self.navigate_to(path, false);
        self.tabs[self.active].history_index = position;
    }

    fn open_crumb_menu(&mut self, index: i32, x: f32, y: f32) {
        let crumbs = {
            let path = self.tabs[self.active].path.clone();
            crumbs_for(&path)
        };
        let Some(crumb) = crumbs.get(index.max(0) as usize) else {
            return;
        };
        let base = PathBuf::from(crumb.path.as_str());
        let rows: Vec<CrumbMenuRow> = scanner::scan_subdirectories(&base)
            .unwrap_or_default()
            .into_iter()
            .take(200)
            .map(|entry| CrumbMenuRow {
                label: entry.name.as_str().into(),
                path: entry.path.to_string_lossy().as_ref().into(),
            })
            .collect();
        self.crumb_menu_model.set_vec(rows);
        self.ui.set_crumb_menu_x(x);
        self.ui.set_crumb_menu_y(y);
    }

    fn select_crumb_menu(&mut self, path: String) {
        self.navigate_to(PathBuf::from(path), true);
    }

    // ── Search ────────────────────────────────────────────────────────────

    fn search_changed(&mut self, text: String) {
        if self.rename_target.is_some() {
            self.cancel_rename();
        }
        // Drive the placeholder from the live edit buffer immediately. Waiting
        // for the next poll tick let the typed query paint on top of the ghost
        // "Search …" label for a frame.
        self.ui.set_search_text(text.as_str().into());
        let active = self.active;
        if text.trim().is_empty() {
            self.stop_search(active);
        } else {
            self.tabs[active].search = text;
            self.refresh_search_entries(active);
        }
        self.rebuild_view(UpdateMode::Full);
        self.sync_drag_data();
        // Filtering can surface media rows beyond the first thumbnail batch.
        self.request_thumbnails();
    }

    /// Cancels any in-flight recursive search and restores the directory
    /// listing captured when the query started.
    fn stop_search(&mut self, tab_index: usize) {
        let Some(tab) = self.tabs.get_mut(tab_index) else {
            return;
        };
        tab.search.clear();
        tab.search_generation = 0;
        tab.search_cancel.store(true, Ordering::Relaxed);
        tab.search_cancel = Arc::new(AtomicBool::new(false));
        if let Some(base) = tab.search_base.take() {
            tab.entry_index = base
                .iter()
                .enumerate()
                .map(|(index, entry)| (entry.path.clone(), index))
                .collect();
            tab.entries = base;
            tab.selected
                .retain(|selected| tab.entry_index.contains_key(selected));
        }
    }

    /// Shows top-level matches immediately, then starts a debounced recursive
    /// walk so nested files/folders appear as soon as it finishes.
    fn refresh_search_entries(&mut self, tab_index: usize) {
        let tx = self.event_tx.clone();
        let filters = self.filters;
        let (kind, date_filter, size_filter) =
            (self.search_kind, self.search_date, self.search_size);
        let (root, needle, generation, cancel) = {
            let Some(tab) = self.tabs.get_mut(tab_index) else {
                return;
            };
            if tab.search_base.is_none() {
                tab.search_base = Some(std::mem::take(&mut tab.entries));
                tab.entry_index.clear();
                tab.selected.clear();
            }
            let needle = tab.search.to_lowercase();
            let filtered: Vec<FsEntry> = tab
                .search_base
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .filter(|entry| {
                    entry.name.to_lowercase().contains(needle.as_str())
                        && search_entry_matches(entry, kind, date_filter, size_filter)
                })
                .cloned()
                .collect();
            tab.entry_index = filtered
                .iter()
                .enumerate()
                .map(|(index, entry)| (entry.path.clone(), index))
                .collect();
            tab.entries = filtered;
            tab.selected
                .retain(|selected| tab.entry_index.contains_key(selected));
            tab.search_cancel.store(true, Ordering::Relaxed);
            let cancel = Arc::new(AtomicBool::new(false));
            tab.search_cancel = cancel.clone();
            let generation = NEXT_SCAN_GENERATION.fetch_add(1, Ordering::Relaxed);
            tab.search_generation = generation;
            (tab.path.clone(), needle, generation, cancel)
        };
        let _ = thread::Builder::new()
            .name("pane-search".into())
            .spawn(move || {
                // Debounce: typing another character cancels this walk before
                // it touches the disk.
                thread::sleep(Duration::from_millis(150));
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let entries = scanner::search_recursive(&root, &needle, &cancel, filters, 2000);
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(UiEvent::Searched {
                        generation,
                        root,
                        needle,
                        entries,
                    });
                }
            });
    }

    fn handle_searched(
        &mut self,
        generation: u64,
        root: PathBuf,
        needle: String,
        entries: Vec<FsEntry>,
    ) {
        let Some(tab_index) = self.tabs.iter().position(|tab| {
            tab.search_generation == generation
                && tab.path == root
                && tab.search.to_lowercase() == needle
        }) else {
            return;
        };
        let (kind, date_filter, size_filter) =
            (self.search_kind, self.search_date, self.search_size);
        let entries: Vec<FsEntry> = entries
            .into_iter()
            .filter(|entry| search_entry_matches(entry, kind, date_filter, size_filter))
            .collect();
        {
            let tab = &mut self.tabs[tab_index];
            tab.entry_index = entries
                .iter()
                .enumerate()
                .map(|(index, entry)| (entry.path.clone(), index))
                .collect();
            tab.entries = entries;
            tab.selected
                .retain(|selected| tab.entry_index.contains_key(selected));
        }
        if tab_index == self.active {
            self.rebuild_view(UpdateMode::Full);
            self.push_models();
            self.push_chrome();
            self.sync_drag_data();
            self.request_thumbnails();
            self.bump_content();
        } else {
            self.rebuild_view_for(tab_index, UpdateMode::Full);
        }
    }

    fn clear_search(&mut self) {
        let active = self.active;
        self.search_kind = 0;
        self.search_date = 0;
        self.search_size = 0;
        self.ui.set_search_kind(0);
        self.ui.set_search_date(0);
        self.ui.set_search_size(0);
        self.stop_search(active);
        self.ui.set_search_text("".into());
        self.rebuild_view(UpdateMode::Full);
        self.sync_drag_data();
        self.request_thumbnails();
        self.ui.invoke_grab_key_focus();
    }

    // ── File commands ─────────────────────────────────────────────────────

    /// Explorer-style search refinement chips (kind / date / size).
    fn set_search_filter(&mut self, which: i32, value: i32) {
        match which {
            0 => {
                self.search_kind = value.clamp(0, 3);
                self.ui.set_search_kind(self.search_kind);
            }
            1 => {
                self.search_date = value.clamp(0, 4);
                self.ui.set_search_date(self.search_date);
            }
            2 => {
                self.search_size = value.clamp(0, 3);
                self.ui.set_search_size(self.search_size);
            }
            _ => return,
        }
        if !self.tabs[self.active].search.trim().is_empty() {
            self.refresh_search_entries(self.active);
            self.rebuild_view(UpdateMode::Full);
            self.sync_drag_data();
            self.request_thumbnails();
        }
    }

    /// Opens the folder that contains a shortcut's target (Explorer's
    /// "Open file location"), selecting the target when it is a file.
    fn open_file_location(&mut self) {
        let Some(path) = self.selected_paths().into_iter().next() else {
            self.set_error("Select a shortcut first.".into());
            return;
        };
        let Some(target) = ops::resolve_shortcut(&path) else {
            self.set_error(format!(
                "Could not resolve the target of {}",
                path.display()
            ));
            return;
        };
        if target.is_dir() {
            self.navigate_to(target, true);
        } else if let Some(parent) = target.parent().map(Path::to_path_buf) {
            self.pending_reveal_path = Some(target);
            self.navigate_to(parent, true);
        } else {
            ops::open_in_shell(&target);
        }
    }

    fn open_properties_selection(&mut self) {
        let path = self
            .selected_paths()
            .into_iter()
            .next()
            .unwrap_or_else(|| self.tabs[self.active].path.clone());
        ops::open_properties(&path);
    }

    fn open_with_selection(&mut self) {
        if let Some(path) = self.selected_paths().into_iter().next() {
            ops::open_with(&path);
        }
        self.ui.invoke_grab_key_focus();
    }

    fn open_terminal_current(&mut self) {
        let path = self.tabs[self.active].path.clone();
        ops::open_terminal(&path);
    }

    fn open_terminal_path(&mut self, path: String) {
        let path = PathBuf::from(path);
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or(path)
        };
        ops::open_terminal(&dir);
    }

    // ── Refract archive integration ────────────────────────────────

    fn open_selection_in_refract(&mut self) {
        let Some(path) = self.selected_paths().into_iter().next() else {
            self.set_error("Select an archive first.".into());
            return;
        };
        match launch_refract(&[path.to_string_lossy().into_owned()]) {
            Ok(()) => self.ui.invoke_grab_key_focus(),
            Err(error) => self.set_error(error),
        }
    }

    fn extract_selection_with_refract(&mut self, mode: i32) {
        let Some(path) = self.selected_paths().into_iter().next() else {
            self.set_error("Select an archive first.".into());
            return;
        };
        let flag = match mode {
            0 => "--extract-here",
            1 => "--extract-to",
            _ => "--extract",
        };
        match launch_refract(&[flag.to_string(), path.to_string_lossy().into_owned()]) {
            Ok(()) => self.ui.invoke_grab_key_focus(),
            Err(error) => self.set_error(error),
        }
    }

    fn compress_selection_with_refract(&mut self) {
        let Some(path) = self.selected_paths().into_iter().next() else {
            self.set_error("Select a file or folder first.".into());
            return;
        };
        match launch_refract(&[
            "--compress-open".to_string(),
            path.to_string_lossy().into_owned(),
        ]) {
            Ok(()) => self.ui.invoke_grab_key_focus(),
            Err(error) => self.set_error(error),
        }
    }

    // ── Native Recycle Bin ───────────────────────────────────────

    fn open_recycle_bin(&mut self) {
        // Each opening starts clean, like navigating to the bin in Explorer:
        // no stale selection, anchor, or filter from the previous visit.
        self.recycle_selected.clear();
        self.recycle_anchor = None;
        self.recycle_filter.clear();
        self.ui.set_recycle_filter("".into());
        self.refresh_recycle_bin();
        self.ui.set_recycle_open(true);
    }

    fn refresh_recycle_bin(&mut self) {
        self.recycle_items = recycle::list();
        self.rebuild_recycle_view();
    }

    /// Display order after the panel filter and column sort. Columns:
    /// 0 name, 1 original location, 2 date deleted, 3 size, 4 type.
    fn recycle_compute_view(&self) -> Vec<usize> {
        let needle = self.recycle_filter.trim().to_lowercase();
        let mut view: Vec<usize> = self
            .recycle_items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                needle.is_empty()
                    || item.name.to_lowercase().contains(&needle)
                    || item
                        .original
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&needle)
            })
            .map(|(index, _)| index)
            .collect();
        let column = self.recycle_sort_column;
        let ascending = self.recycle_sort_ascending;
        let items = &self.recycle_items;
        view.sort_by(|&a, &b| {
            let (left, right) = (&items[a], &items[b]);
            let ordering = match column {
                0 => left
                    .name
                    .to_lowercase()
                    .cmp(&right.name.to_lowercase())
                    .then_with(|| left.original.cmp(&right.original)),
                1 => left
                    .original
                    .to_string_lossy()
                    .to_lowercase()
                    .cmp(&right.original.to_string_lossy().to_lowercase()),
                3 => left
                    .size
                    .cmp(&right.size)
                    .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase())),
                4 => recycle::type_label(left)
                    .cmp(&recycle::type_label(right))
                    .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase())),
                _ => left.deleted.cmp(&right.deleted),
            };
            if ascending {
                ordering
            } else {
                ordering.reverse()
            }
        });
        view
    }

    fn rebuild_recycle_view(&mut self) {
        let present: HashSet<PathBuf> = self
            .recycle_items
            .iter()
            .map(|item| item.data.clone())
            .collect();
        self.recycle_selected.retain(|path| present.contains(path));
        if self
            .recycle_anchor
            .as_ref()
            .is_some_and(|anchor| !present.contains(anchor))
        {
            self.recycle_anchor = None;
        }
        self.recycle_view = self.recycle_compute_view();
        let rows: Vec<RecycleRow> = self
            .recycle_view
            .iter()
            .map(|&index| {
                let item = &self.recycle_items[index];
                RecycleRow {
                    name: item.name.as_str().into(),
                    original: item.original.to_string_lossy().as_ref().into(),
                    size_text: format_bytes(item.size).into(),
                    deleted_text: item
                        .deleted
                        .map(|time| format_time(Some(time)))
                        .unwrap_or_default()
                        .into(),
                    type_text: recycle::type_label(item).as_str().into(),
                    is_folder: item.is_dir,
                    selected: self.recycle_selected.contains(&item.data),
                }
            })
            .collect();
        self.recycle_model.set_vec(rows);
        let total: u64 = self.recycle_items.iter().map(|item| item.size).sum();
        let mut summary = if self.recycle_items.is_empty() {
            "Recycle Bin is empty.".to_string()
        } else {
            format!(
                "{} item(s) · {}",
                self.recycle_items.len(),
                format_bytes(total)
            )
        };
        if !self.recycle_filter.trim().is_empty()
            && self.recycle_view.len() != self.recycle_items.len()
        {
            summary.push_str(&format!(" · {} shown", self.recycle_view.len()));
        }
        self.ui.set_recycle_summary(summary.as_str().into());
        let selected: Vec<&recycle::RecycleItem> = self
            .recycle_items
            .iter()
            .filter(|item| self.recycle_selected.contains(&item.data))
            .collect();
        let selected_size: u64 = selected.iter().map(|item| item.size).sum();
        self.ui.set_recycle_selected_count(selected.len() as i32);
        self.ui.set_recycle_selected_text(
            if selected.is_empty() {
                String::new()
            } else {
                format!(
                    "{} selected · {}",
                    selected.len(),
                    format_bytes(selected_size)
                )
            }
            .into(),
        );
    }

    fn recycle_item_at_display(&self, display: i32) -> Option<recycle::RecycleItem> {
        if display < 0 {
            return None;
        }
        self.recycle_view
            .get(display as usize)
            .map(|&index| self.recycle_items[index].clone())
    }

    fn recycle_select(&mut self, display: i32, ctrl: bool, shift: bool) {
        let Some(item) = self.recycle_item_at_display(display) else {
            return;
        };
        if shift {
            let anchor_pos = self.recycle_anchor.as_ref().and_then(|anchor| {
                self.recycle_view
                    .iter()
                    .position(|&index| self.recycle_items[index].data == *anchor)
            });
            if let Some(anchor_pos) = anchor_pos {
                if !ctrl {
                    self.recycle_selected.clear();
                }
                let lo = anchor_pos.min(display as usize);
                let hi = anchor_pos.max(display as usize);
                for position in lo..=hi {
                    if let Some(&index) = self.recycle_view.get(position) {
                        self.recycle_selected
                            .insert(self.recycle_items[index].data.clone());
                    }
                }
                self.rebuild_recycle_view();
                return;
            }
        }
        if ctrl {
            if !self.recycle_selected.remove(&item.data) {
                self.recycle_selected.insert(item.data.clone());
            }
        } else {
            self.recycle_selected.clear();
            self.recycle_selected.insert(item.data.clone());
        }
        self.recycle_anchor = Some(item.data);
        self.rebuild_recycle_view();
    }

    fn recycle_set_all_selected(&mut self, all: bool) {
        if all {
            for &index in &self.recycle_view {
                self.recycle_selected
                    .insert(self.recycle_items[index].data.clone());
            }
        } else {
            self.recycle_selected.clear();
        }
        self.rebuild_recycle_view();
    }

    fn recycle_sort(&mut self, column: i32) {
        if column == self.recycle_sort_column {
            self.recycle_sort_ascending = !self.recycle_sort_ascending;
        } else {
            self.recycle_sort_column = column.clamp(0, 4);
            // Dates read newest-first by default; everything else A→Z.
            self.recycle_sort_ascending = column != 2;
        }
        self.ui.set_recycle_sort_column(self.recycle_sort_column);
        self.ui
            .set_recycle_sort_ascending(self.recycle_sort_ascending);
        self.rebuild_recycle_view();
    }

    fn recycle_filter_changed(&mut self, text: String) {
        self.recycle_filter = text;
        self.rebuild_recycle_view();
    }

    fn queue_recycle_restore(&mut self, items: Vec<recycle::RecycleItem>) {
        if items.is_empty() {
            return;
        }
        self.recycle_restore_queue = items.into_iter().collect();
        self.pump_recycle_restore();
    }

    /// Restores queued items in order, pausing at the first name conflict so
    /// the UI can ask Keep both / Replace / Skip (Explorer parity).
    fn pump_recycle_restore(&mut self) {
        let mut restored = 0usize;
        while let Some(item) = self.recycle_restore_queue.front().cloned() {
            if item.original.exists() {
                self.recycle_pending_conflict = Some(item.clone());
                self.ui.set_recycle_conflict_name(item.name.as_str().into());
                self.ui
                    .set_recycle_conflict_original(item.original.to_string_lossy().as_ref().into());
                self.ui.set_recycle_conflict_open(true);
                return;
            }
            self.recycle_restore_queue.pop_front();
            match recycle::restore(&item, recycle::RestoreMode::KeepBoth) {
                Ok(_) => restored += 1,
                Err(error) => {
                    self.set_error(error);
                    self.recycle_restore_queue.clear();
                    self.refresh_recycle_bin();
                    return;
                }
            }
        }
        if restored > 0 {
            self.set_info(format!("Restored {restored} item(s)"));
        }
        self.refresh_recycle_bin();
        self.refresh();
    }

    fn recycle_restore_conflict(&mut self, mode: i32) {
        self.ui.set_recycle_conflict_open(false);
        let Some(item) = self.recycle_pending_conflict.take() else {
            return;
        };
        if self
            .recycle_restore_queue
            .front()
            .is_some_and(|front| front.data == item.data)
        {
            self.recycle_restore_queue.pop_front();
        }
        if mode == 2 {
            // Skip: keep the existing item and continue with the queue.
            self.pump_recycle_restore();
            return;
        }
        let restore_mode = if mode == 1 {
            recycle::RestoreMode::Replace
        } else {
            recycle::RestoreMode::KeepBoth
        };
        match recycle::restore(&item, restore_mode) {
            Ok(restored_path) => {
                self.set_info(format!("Restored {}", restored_path.display()));
                self.pump_recycle_restore();
            }
            Err(error) => {
                self.set_error(error);
                self.recycle_restore_queue.clear();
                self.refresh_recycle_bin();
            }
        }
    }

    fn restore_recycle_item(&mut self, index: i32) {
        let Some(item) = self.recycle_item_at_display(index) else {
            return;
        };
        self.queue_recycle_restore(vec![item]);
    }

    fn recycle_restore_selected(&mut self) {
        let items: Vec<recycle::RecycleItem> = self
            .recycle_items
            .iter()
            .filter(|item| self.recycle_selected.contains(&item.data))
            .cloned()
            .collect();
        if items.is_empty() {
            self.set_error("Select an item to restore.".into());
            return;
        }
        self.queue_recycle_restore(items);
    }

    fn restore_all_recycle_items(&mut self) {
        if self.recycle_items.is_empty() {
            return;
        }
        let items = self.recycle_items.clone();
        self.queue_recycle_restore(items);
    }

    fn delete_recycle_item(&mut self, index: i32) {
        let Some(item) = self.recycle_item_at_display(index) else {
            return;
        };
        match recycle::delete_forever(&item) {
            Ok(()) => {
                self.recycle_selected.remove(&item.data);
                self.set_info(format!("Deleted {} permanently", item.name));
                self.refresh_recycle_bin();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn recycle_delete_selected(&mut self) {
        let items: Vec<recycle::RecycleItem> = self
            .recycle_items
            .iter()
            .filter(|item| self.recycle_selected.contains(&item.data))
            .cloned()
            .collect();
        if items.is_empty() {
            self.set_error("Select an item to delete.".into());
            return;
        }
        let mut deleted = 0usize;
        let mut first_error: Option<String> = None;
        for item in &items {
            match recycle::delete_forever(item) {
                Ok(()) => deleted += 1,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        self.recycle_selected.clear();
        self.refresh_recycle_bin();
        if deleted > 0 {
            self.set_info(format!("Deleted {deleted} item(s) permanently"));
        }
        if let Some(error) = first_error {
            self.set_error(error);
        }
    }

    fn empty_recycle_bin(&mut self) {
        match recycle::empty() {
            Ok(()) => {
                self.recycle_selected.clear();
                self.recycle_anchor = None;
                self.recycle_restore_queue.clear();
                self.recycle_pending_conflict = None;
                self.ui.set_recycle_conflict_open(false);
                self.set_info("Recycle Bin emptied".into());
                self.refresh_recycle_bin();
                self.refresh();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn recycle_open_original(&mut self, index: i32) {
        let Some(item) = self.recycle_item_at_display(index) else {
            return;
        };
        let Some(parent) = item.original.parent().map(Path::to_path_buf) else {
            self.set_error("The original location is unavailable.".into());
            return;
        };
        if !parent.is_dir() {
            self.set_error(format!(
                "The original folder no longer exists: {}",
                parent.display()
            ));
            return;
        }
        self.ui.set_recycle_open(false);
        self.navigate_to(parent, true);
    }

    fn recycle_properties(&mut self, index: i32) {
        if let Some(item) = self.recycle_item_at_display(index) {
            ops::open_properties(&item.data);
        }
    }

    fn recycle_copy_path(&mut self, index: i32) {
        if let Some(item) = self.recycle_item_at_display(index) {
            self.copy_text(item.original.to_string_lossy().into_owned());
        }
    }

    fn properties_path(&mut self, path: String) {
        ops::open_properties(Path::new(&path));
    }

    fn eject_drive_path(&mut self, path: String) {
        match ops::eject_drive(Path::new(&path)) {
            Ok(()) => {
                self.set_info(format!("Ejected {path}"));
                self.drives = enumerate_drives();
                self.push_models();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn copy_path(&mut self) {
        let selected = self.selected_paths();
        let text = if selected.is_empty() {
            self.tabs[self.active].path.to_string_lossy().to_string()
        } else {
            selected
                .iter()
                .map(|path| path.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("\r\n")
        };
        self.copy_text(text);
    }

    fn copy_text(&mut self, text: String) {
        if platform::set_clipboard_text(&text) {
            self.set_info("Copied to clipboard".into());
        } else {
            self.set_error("Could not access the Windows clipboard.".into());
        }
        self.ui.invoke_grab_key_focus();
    }

    fn export_report(&mut self) {
        let selected = self.selected_paths();
        let folder = selected
            .into_iter()
            .next()
            .unwrap_or_else(|| self.tabs[self.active].path.clone());
        let folder = if folder.is_dir() {
            folder
        } else {
            self.tabs[self.active].path.clone()
        };
        let mut rows: Vec<(String, u64, bool)> = Vec::new();
        if self.inspect_folder.as_ref() == Some(&folder) && !self.inspect_children.is_empty() {
            for child in &self.inspect_children {
                let size = if child.is_folder {
                    self.inspect_sizes
                        .get(&child.path)
                        .copied()
                        .unwrap_or(child.direct_size)
                } else {
                    child.direct_size
                };
                rows.push((child.name.clone(), size, child.is_folder));
            }
        } else if let Ok(entries) = scanner::scan_directory(&folder) {
            for entry in entries {
                rows.push((entry.name.clone(), entry.size, entry.is_dir));
            }
        }
        if rows.is_empty() {
            self.set_error("There is nothing to export for this folder.".into());
            return;
        }
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        let total: u64 = rows.iter().map(|row| row.1).sum();
        let mut csv = String::from("name,bytes,type,share_percent\n");
        for (name, size, is_folder) in &rows {
            let escaped = name.replace('"', "\"\"");
            let share = if total > 0 {
                *size as f64 / total as f64 * 100.0
            } else {
                0.0
            };
            csv.push_str(&format!(
                "\"{escaped}\",{size},{},{share:.2}\n",
                if *is_folder { "folder" } else { "file" }
            ));
        }
        let base = settings_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".local"));
        let reports = base.join("reports");
        let _ = std::fs::create_dir_all(&reports);
        let file = reports.join(format!(
            "{}-size-report.csv",
            sanitize_filename(&display_name(&folder))
        ));
        match std::fs::write(&file, csv) {
            Ok(()) => self.set_info(format!("Exported size report to {}", file.display())),
            Err(error) => self.set_error(format!("Could not write report: {error}")),
        }
    }

    fn apply_sort(&mut self, column: i32, ascending: bool) {
        {
            let tab = &mut self.tabs[self.active];
            tab.sort_column = column;
            tab.sort_ascending = ascending;
        }
        self.ui.set_sort_column(column);
        self.ui.set_sort_ascending(ascending);
        self.rebuild_view(UpdateMode::Full);
        self.request_thumbnails();
        self.ui.invoke_grab_key_focus();
    }

    // ── Sidebar ───────────────────────────────────────────────────────────

    fn sidebar_open(&mut self, path: String, new_tab: bool) {
        #[cfg(debug_assertions)]
        eprintln!("sidebar_open: {path}");
        if path == RECYCLE_BIN_PATH {
            self.open_recycle_bin();
            return;
        }
        if path.starts_with("shell:") {
            ops::open_shell_namespace(&path);
            return;
        }
        let path = PathBuf::from(path);
        if path.is_dir() {
            if new_tab {
                self.new_tab(Some(path));
            } else {
                self.navigate_to(path, true);
            }
        } else {
            ops::open_in_shell(&path);
        }
    }

    // ── Context menus ─────────────────────────────────────────────────────

    fn request_context(&mut self, index: i32, x: f32, y: f32) {
        if index >= 0 {
            let path = self
                .view_entry(index as usize)
                .map(|entry| entry.path.clone());
            let already_selected = path
                .as_ref()
                .map(|path| self.tabs[self.active].selected.contains(path))
                .unwrap_or(false);
            // The row's own pointer handler normally selects it first. Repeat the
            // selection here so context actions can never run against an empty
            // selection if that UI callback was skipped.
            if !already_selected {
                self.select_row(index, false, false);
            }
        }
        let pinned = self
            .view_entry(index.max(0) as usize)
            .map(|entry| self.quick_visible_path(&entry.path))
            .unwrap_or(false);
        self.ui.set_ctx_pinned(pinned);
        self.ui.invoke_show_context_menu(index, x, y);
    }

    fn request_background_context(&mut self, x: f32, y: f32) {
        self.ui.set_ctx_pinned(false);
        self.ui.invoke_show_background_menu(x, y);
    }

    // ── Events / polling ──────────────────────────────────────────────────

    fn poll(&mut self) {
        // Fallback for a deferred filter refresh whose event-loop dispatch was
        // rejected or whose App borrow was still live.
        if FILTER_REFRESH_PENDING.swap(false, Ordering::SeqCst) {
            self.flush_filter_refresh();
        }

        // Transient visual flags: copied flash, pasted entrance, rename error.
        let now = Instant::now();
        let mut flags_changed = false;
        if self.copied_flash_until.is_some_and(|until| now >= until) {
            self.copied_flash_until = None;
            self.copied_flash.clear();
            flags_changed = true;
        }
        if self.pasted_flash_until.is_some_and(|until| now >= until) {
            self.pasted_flash_until = None;
            self.pasted_flash.clear();
            flags_changed = true;
        }
        if self.renamed_flash_until.is_some_and(|until| now >= until) {
            self.renamed_flash_until = None;
            self.renamed_flash.clear();
            flags_changed = true;
        }
        if self.rename_error_until.is_some_and(|until| now >= until) {
            self.rename_error_until = None;
            self.rename_error_path = None;
            self.ui.set_rename_error(false);
            flags_changed = true;
        }
        if flags_changed && !self.tabs.is_empty() {
            self.refresh_transient_flags();
        }

        // Keep Paste availability and the internal cut/copy buffer honest when
        // another app (Explorer, a screenshot tool, text copy) owns the Windows
        // clipboard. Reading CF_HDROP only happens after the sequence changes.
        if self.last_clipboard_check.elapsed() > Duration::from_millis(450) {
            self.last_clipboard_check = Instant::now();
            let sequence = platform::clipboard_sequence();
            if sequence != self.last_clipboard_sequence {
                self.last_clipboard_sequence = sequence;
                if !self.clipboard.is_empty() {
                    self.clipboard.clear();
                    self.clipboard_cut = false;
                    self.ui.set_clipboard_is_cut(false);
                    if !self.tabs.is_empty() {
                        self.rebuild_view(UpdateMode::Live);
                    }
                }
                let has_files = platform::clipboard_has_files();
                if self.ui.get_clipboard_has_items() != has_files {
                    self.ui.set_clipboard_has_items(has_files);
                }
            }
        }

        // Keep the native handle in sync without enumerating every top-level
        // window on each pump tick. Once found, the HWND is validated with the
        // cheap IsWindow call and only re-discovered if winit recreated it.
        // Until the HWND exists, retry discovery on every pump tick so the
        // theme/geometry land within ~16ms of window creation instead of
        // up to 400ms (and several default-sized frames) later.
        if self.hwnd.is_none() || self.last_hwnd_check.elapsed() > Duration::from_millis(400) {
            self.last_hwnd_check = Instant::now();
            if self.hwnd.is_none() || !platform::is_window(self.hwnd) {
                if let Some(hwnd) = platform::main_hwnd() {
                    self.hwnd = Some(hwnd);
                    platform::apply_theme(self.hwnd, self.settings.dark);
                    platform::set_window_icon(self.hwnd, self.settings.dark);
                    platform::install_single_instance_forwarder(self.hwnd);
                }
            }
            if let Some(hwnd) = self.hwnd {
                let maximized = platform::is_maximized(Some(hwnd));
                if maximized != self.last_window_maximized {
                    self.last_window_maximized = maximized;
                    self.ui.set_window_maximized(maximized);
                }
                // Maximizing/restoring through winit can reintroduce the native
                // caption bits; keep the frame visually borderless.
                platform::enforce_frameless(hwnd);
                // Safety net for native resize loops that swallow WM_SIZE.
                platform::sync_client_size(Some(hwnd));
                if !self.startup_revealed {
                    self.startup_revealed = true;
                    if self.minimize_pending {
                        platform::reveal(Some(hwnd), false);
                        platform::minimize(Some(hwnd));
                        self.minimize_pending = false;
                    } else {
                        platform::reveal(Some(hwnd), true);
                    }
                } else if self.minimize_pending {
                    platform::reveal(Some(hwnd), false);
                    platform::minimize(Some(hwnd));
                    self.minimize_pending = false;
                }
                // After the startup reveal (which restores the window), put
                // the frame back where the user left it last session.
                self.poll_window_geometry();
            }
        }

        // Paths forwarded by a second pane.exe process: activate the existing
        // window and open each one in its own tab.
        loop {
            let request = {
                let Some(forward_rx) = self.forward_rx.as_ref() else {
                    break;
                };
                match forward_rx.try_recv() {
                    Ok(request) => request,
                    Err(_) => break,
                }
            };
            match request {
                Some(path) if path.is_dir() => self.new_tab(Some(path)),
                Some(path) if path.is_file() => ops::open_in_shell(&path),
                Some(path) => self.set_error(format!(
                    "The forwarded path does not exist: {}",
                    path.display()
                )),
                None => {}
            }
            platform::focus(self.hwnd);
        }

        let mut live_dirty = false;
        let mut inspect_dirty = false;
        let active_generation = self.tabs[self.active].generation;
        loop {
            match self.size_rx.try_recv() {
                Ok(event) => match event {
                    SizeEvent::Progress { scope, path, bytes }
                    | SizeEvent::Done { scope, path, bytes } => match scope {
                        SizeScope::Bars(generation) => {
                            if let Some(tab) = self
                                .tabs
                                .iter_mut()
                                .find(|tab| tab.generation == generation)
                            {
                                let entry = tab.sizes.entry(path.clone()).or_insert(0);
                                if bytes > *entry {
                                    *entry = bytes;
                                }
                                if active_generation == generation {
                                    live_dirty = true;
                                }
                            }
                        }
                        SizeScope::Inspect(generation) => {
                            if generation == self.inspector_gen {
                                let entry = self.inspect_sizes.entry(path.clone()).or_insert(0);
                                if bytes > *entry {
                                    *entry = bytes;
                                    inspect_dirty = true;
                                }
                            }
                        }
                    },
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }

        loop {
            match self.event_rx.try_recv() {
                Ok(UiEvent::Listed {
                    generation,
                    path,
                    result,
                    elapsed_ms,
                }) => self.handle_listed(generation, path, result, elapsed_ms),
                Ok(UiEvent::Searched {
                    generation,
                    root,
                    needle,
                    entries,
                }) => self.handle_searched(generation, root, needle, entries),
                Ok(UiEvent::InspectChildren {
                    generation,
                    folder,
                    items,
                }) => {
                    if self.inspect_folder.as_ref() == Some(&folder) {
                        self.handle_inspect_children(generation, items);
                    }
                }
                Ok(UiEvent::Preview {
                    generation,
                    preview,
                }) => self.handle_preview(generation, preview),
                Ok(UiEvent::Thumbnails { generation, items }) => {
                    self.handle_thumbnails(generation, items)
                }
                Ok(UiEvent::OperationDone {
                    message,
                    refresh,
                    undo,
                    highlight,
                }) => {
                    let message = message;
                    match message {
                        Ok(message) => self.set_info(message),
                        Err(error) => self.set_error(error),
                    }
                    if !undo.is_empty() {
                        for action in undo {
                            self.undo_stack.push(action);
                        }
                        self.redo_stack.clear();
                        self.push_undo_state();
                    }
                    self.deleting.clear();
                    if !highlight.is_empty() {
                        self.pasted_flash = highlight.into_iter().collect();
                        self.pasted_flash_until = Some(Instant::now() + Duration::from_millis(450));
                        if self.clipboard_cut {
                            self.clipboard.clear();
                            self.clipboard_cut = false;
                            self.ui.set_clipboard_has_items(false);
                            self.ui.set_clipboard_is_cut(false);
                        }
                    }
                    if refresh {
                        self.refresh();
                    }
                }
                Ok(UiEvent::DropDone { dest, pairs, copy }) => {
                    if copy {
                        self.set_info(format!("Copied {} item(s)", pairs.len()));
                    } else {
                        for (source, target) in &pairs {
                            self.undo_stack.push(UndoAction::Move {
                                original: source.clone(),
                                current: target.clone(),
                            });
                        }
                        self.redo_stack.clear();
                        self.push_undo_state();
                        self.set_info(format!("Moved {} item(s)", pairs.len()));
                    }
                    if pairs.is_empty() {
                        continue;
                    }
                    let active_path = self.tabs[self.active].path.clone();
                    // A move removes the source, and a copy into the current
                    // folder adds an item: both need the active view refreshed.
                    if !copy || dest == active_path {
                        self.refresh();
                    }
                    if dest != active_path {
                        if let Some(index) = self.tabs.iter().position(|tab| tab.path == dest) {
                            self.begin_scan_for(index, false);
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }

        loop {
            match self.watch_rx.try_recv() {
                Ok(path) => self.handle_watch(path),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }

        if live_dirty {
            self.live_rebuild_pending = true;
        }
        // Size progress streams in continuously while sizing; rebuilding
        // every row 60x/s is what made navigation feel ragged. Coalesce to
        // ~11 rebuilds/s — still smooth for the 240ms bar animations.
        if self.live_rebuild_pending
            && self.last_live_rebuild.elapsed() >= Duration::from_millis(90)
        {
            self.live_rebuild_pending = false;
            self.last_live_rebuild = Instant::now();
            self.rebuild_view(UpdateMode::Live);
            self.refresh_inspector(false);
        }
        if inspect_dirty {
            self.rebuild_breakdown();
        }

        if let Some(at) = self.settings_save_at {
            if at.elapsed() >= Duration::from_millis(600) {
                self.settings_save_at = None;
                self.save_settings();
            }
        }

        if let Some((_, at, _)) = &self.toast {
            if at.elapsed() > TOAST_LIFETIME {
                self.toast = None;
                self.push_toast_text();
            }
        }

        if let Some(at) = self.trim_at {
            if Instant::now() >= at {
                self.trim_at = None;
                platform::trim_working_set_if_needed();
            }
        }

        if self.last_drive_refresh.elapsed() > REFRESH_DRIVES {
            self.last_drive_refresh = Instant::now();
            self.drives = enumerate_drives();
            self.push_models();
        }

        if self.last_session_save.elapsed() > Duration::from_secs(10) {
            self.last_session_save = Instant::now();
            self.save_session();
        }
    }
}

/// Applies an undo (`reverse = true`) or redo operation.
fn apply_undo(action: &UndoAction, reverse: bool) -> Result<(), String> {
    match action {
        UndoAction::Move { original, current } => {
            if reverse {
                ops::move_back(current, original)
            } else {
                ops::move_back(original, current)
            }
        }
        UndoAction::Create { path, kind } => {
            if reverse {
                ops::remove_created(path)
            } else {
                let parent = path
                    .parent()
                    .ok_or_else(|| "The parent folder is unavailable.".to_string())?;
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                match kind {
                    2 => ops::create_paneignore(parent).map(|_| ()),
                    1 => ops::create_file(parent, &name).map(|_| ()),
                    _ => ops::create_folder(parent, &name).map(|_| ()),
                }
            }
        }
    }
}

/// Leaf name as shown in listings. With extensions hidden (Explorer's
/// "Hide extensions for known file types"), files lose their final
/// extension; folders, dotfiles, and extensionless names stay intact.
/// The full name remains available to rename, paths, and the inspector.
fn display_leaf_name(entry: &FsEntry, show_extensions: bool) -> String {
    if show_extensions || entry.is_dir {
        return entry.name.clone();
    }
    match entry.name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < entry.name.len() => entry.name[..dot].to_string(),
        _ => entry.name.clone(),
    }
}

/// Explorer search refinement predicates. `kind`: 0 all, 1 folders,
/// 2 files, 3 compressed folders. `date_filter`: 0 any, 1 today, 2 this
/// week, 3 this month, 4 older. `size_filter`: 0 any, 1 under 1 MB,
/// 2 1 MB–100 MB, 3 over 100 MB (files only; folder sizes are estimates).
fn search_entry_matches(entry: &FsEntry, kind: i32, date_filter: i32, size_filter: i32) -> bool {
    match kind {
        1 if !entry.is_dir => return false,
        2 if entry.is_dir => return false,
        3 if entry.is_dir || !is_archive_name(&entry.name) => return false,
        _ => {}
    }
    if date_filter > 0 {
        let Some(modified) = entry.modified else {
            return false;
        };
        let today = chrono::Local::now().date_naive();
        let day: chrono::NaiveDate = chrono::DateTime::<chrono::Local>::from(modified).date_naive();
        let matches = match date_filter {
            1 => day == today,
            2 => day >= today - chrono::Duration::days(7),
            3 => day >= today - chrono::Duration::days(30),
            _ => day < today - chrono::Duration::days(30),
        };
        if !matches {
            return false;
        }
    }
    if size_filter > 0 && !entry.is_dir {
        const MB: u64 = 1024 * 1024;
        let matches = match size_filter {
            1 => entry.size < MB,
            2 => entry.size >= MB && entry.size <= 100 * MB,
            _ => entry.size > 100 * MB,
        };
        if !matches {
            return false;
        }
    }
    true
}

fn is_archive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".zst", ".tzst", ".xz", ".txz", ".lz4",
        ".bz2", ".br", ".cab",
    ]
    .iter()
    .any(|extension| lower.ends_with(extension))
}

fn refract_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("REFRACT_EXE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("refract.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join(r"Programs\Refract\refract.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(program_files) = std::env::var_os("PROGRAMFILES") {
        let candidate = PathBuf::from(program_files).join(r"Refract\refract.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("refract.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn launch_refract(args: &[String]) -> Result<(), String> {
    let executable = refract_executable()
        .ok_or_else(|| "Refract was not found. Install Refract or set REFRACT_EXE.".to_string())?;
    std::process::Command::new(executable)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not launch Refract: {error}"))
}

fn command_list() -> Vec<CommandRow> {
    let rows: [(&str, &str, &str); 43] = [
        ("new-folder", "New folder", "Ctrl+Shift+N"),
        ("new-file", "New text file", "Ctrl+N"),
        ("new-paneignore", "New .paneignore", ""),
        ("cut", "Cut", "Ctrl+X"),
        ("copy", "Copy", "Ctrl+C"),
        ("paste", "Paste", "Ctrl+V"),
        ("rename", "Rename", "F2"),
        ("delete", "Delete to Recycle Bin", "Del"),
        ("delete-permanent", "Delete permanently", "Shift+Del"),
        ("properties", "Windows Properties", "Alt+Enter"),
        ("terminal", "Open Terminal Here", ""),
        ("copy-path", "Copy full path", "Ctrl+Shift+C"),
        ("pin", "Pin selection to Quick Access", ""),
        ("refresh", "Rescan folder", "F5"),
        ("toggle-theme", "Toggle light / dark theme", ""),
        ("toggle-inspector", "Toggle details inspector", "Alt+P"),
        ("toggle-density", "Toggle row density", ""),
        ("cycle-sidebar", "Cycle sidebar layout", "Ctrl+B"),
        ("visibility", "Visibility & .paneignore", ""),
        ("settings", "Settings & system integration", ""),
        ("undo", "Undo", "Ctrl+Z"),
        ("redo", "Redo", "Ctrl+Y"),
        ("sort-name", "Sort by name", ""),
        ("sort-size", "Sort by size", ""),
        ("sort-date", "Sort by date modified", ""),
        ("view-details", "View: Details", "Ctrl+Shift+6"),
        ("view-large-icons", "View: Large icons", "Ctrl+Shift+2"),
        ("view-xl-icons", "View: Extra large icons", "Ctrl+Shift+1"),
        ("view-tiles", "View: Tiles", "Ctrl+Shift+7"),
        ("zoom-reset", "Reset UI zoom to 100%", "Ctrl+0"),
        ("next-tab", "Next tab", "Ctrl+Tab"),
        ("close-tab", "Close tab", "Ctrl+W"),
        ("export-report", "Export folder size report", ""),
        ("new-tab", "New tab", "Ctrl+T"),
        ("go-up", "Go up one folder", "Alt+Up"),
        ("open-settings", "Open settings", ""),
        ("refract-open", "Open selected archive in Refract", ""),
        (
            "refract-extract",
            "Extract selected archive with Refract",
            "",
        ),
        ("refract-compress", "Compress selection with Refract", ""),
        ("reopen-closed-tab", "Reopen closed tab", "Ctrl+Shift+T"),
        ("recycle-bin", "Open Recycle Bin", ""),
        ("toggle-extensions", "Toggle file extensions", ""),
        ("next-theme", "Next theme preset", ""),
    ];
    rows.iter()
        .map(|(id, label, shortcut)| CommandRow {
            id: (*id).into(),
            label: (*label).into(),
            shortcut: (*shortcut).into(),
        })
        .collect()
}

// ── Callback installation ─────────────────────────────────────────────────

fn install_callbacks(app: &Rc<RefCell<App>>) {
    let ui = app.borrow().ui.as_weak().upgrade().expect("UI alive");

    {
        let weak = Rc::downgrade(app);
        ui.on_navigate(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().navigate_input(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_go_back(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().go_back();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_go_forward(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().go_forward();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_go_up(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().go_up();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_refresh(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().refresh();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_new_tab(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().new_tab(None);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_close_tab(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().close_tab(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_select_tab(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().select_tab(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cycle_tab(move |delta| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().cycle_tab(delta);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_new_tab_at(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().new_tab(Some(PathBuf::from(path.as_str())));
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_select_row(move |index, ctrl, shift| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().select_row(index, ctrl, shift);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_row(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_row(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_row_new_tab(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_row_new_tab(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_selection_drag_start(move |x, y, ctrl, shift, scroll, width| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut()
                    .selection_drag_start(x, y, ctrl, shift, scroll, width);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_selection_drag_update(move |x, y, scroll| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().selection_drag_update(x, y, scroll);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_selection_drag_end(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().selection_drag_end();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_sort_by(move |column| {
            if let Some(app) = weak.upgrade() {
                let mut app = app.borrow_mut();
                let ascending = {
                    let active = app.active;
                    let tab = &mut app.tabs[active];
                    if tab.sort_column == column {
                        tab.sort_ascending = !tab.sort_ascending;
                    } else {
                        tab.sort_column = column;
                        tab.sort_ascending = true;
                    }
                    tab.sort_ascending
                };
                app.ui.set_sort_column(column);
                app.ui.set_sort_ascending(ascending);
                app.rebuild_view(UpdateMode::Full);
                app.request_thumbnails();
                app.ui.invoke_grab_key_focus();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_apply_sort(move |column, ascending| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().apply_sort(column, ascending);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_view_mode_changed(move |mode| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_view_mode(mode);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_zoom_changed(move |zoom| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_zoom(zoom);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_wheel_step(move |delta| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().wheel_step(delta);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_commit_details_width(move |width| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().commit_details_width(width);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_scale(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().toggle_scale();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_theme(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().toggle_theme();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_inspector(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().toggle_inspector();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_density(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().toggle_density();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cycle_selection_bar(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().cycle_selection_bar();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_clear_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().clear_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cycle_sidebar(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().cycle_sidebar();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_sidebar_mode(move |mode| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_sidebar_mode(mode);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_commit_sidebar_width(move |width| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().commit_sidebar_width(width);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_commit_column_widths(move |name, size, share, flags, kind, modified| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut()
                    .commit_column_widths(name, size, share, flags, kind, modified);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_visibility(move |which| {
            if let Some(app) = weak.upgrade() {
                if let Ok(mut app) = app.try_borrow_mut() {
                    app.toggle_visibility(which);
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_add_ignore(move |pattern| {
            if let Some(app) = weak.upgrade() {
                if let Ok(mut app) = app.try_borrow_mut() {
                    app.add_to_paneignore(pattern.to_string());
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_add_ignore_path(move |path| {
            if let Some(app) = weak.upgrade() {
                if let Ok(mut app) = app.try_borrow_mut() {
                    // Search results display `name (parent)`; the ignore rule
                    // must still use the real leaf name.
                    let path = Path::new(path.as_str());
                    let pattern = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    app.add_to_paneignore(pattern);
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_remove_ignore(move |pattern| {
            if let Some(app) = weak.upgrade() {
                if let Ok(mut app) = app.try_borrow_mut() {
                    app.remove_ignore(pattern.to_string());
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_copy_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().copy_selection(false);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cut_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().copy_selection(true);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cancel_clipboard(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().cancel_clipboard();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_paste(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().paste();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_delete_selection(move |permanent| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().delete_selection(permanent);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_compress_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().compress_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_extract_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().extract_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_create_shortcuts_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().create_shortcuts_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_send_selection(move |which| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().send_selection_to(which.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_rename_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().start_rename();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_rename_selection_with_type(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().start_rename_with_type();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_in_refract(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_selection_in_refract();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_extract_with_refract(move |mode| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().extract_selection_with_refract(mode);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_compress_with_refract(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().compress_selection_with_refract();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_close(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow().ui.set_recycle_open(false);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_refresh(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().refresh_recycle_bin();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_restore(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().restore_recycle_item(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_delete(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().delete_recycle_item(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_empty(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().empty_recycle_bin();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_select(move |index, ctrl, shift| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_select(index, ctrl, shift);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_set_all_selected(move |all| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_set_all_selected(all);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_sort(move |column| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_sort(column);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_filter_changed(move |text| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_filter_changed(text.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_restore_selected(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_restore_selected();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_restore_all(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().restore_all_recycle_items();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_delete_selected(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_delete_selected();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_restore_conflict(move |mode| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_restore_conflict(mode);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_open_original(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_open_original(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_properties(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_properties(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_recycle_copy_path(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().recycle_copy_path(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_search_filter(move |which, value| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_search_filter(which, value);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_show_extensions(move |enabled| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_show_extensions(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_reopen_closed_tab(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().reopen_closed_tab();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_history_menu(move |direction, x, y| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_history_menu(direction, x, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_history_jump(move |position| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().history_jump(position);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_file_location(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_file_location();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eject_drive_path(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().eject_drive_path(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_new_item(move |kind| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().begin_new_item(kind);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_properties(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_properties_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_with(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_with_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_terminal(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_terminal_current();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_copy_path(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().copy_path();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_pin_selection(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().pin_selection();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_pin_path(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().pin_path(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_unpin_path(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().unpin_path(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_move_pin(move |path, delta| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().move_pin(path.to_string(), delta);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_reorder_pin(move |from, to| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().reorder_pins(from, to);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_remove_quick(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().remove_quick(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_submit_rename(move |name| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().submit_rename(name.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cancel_rename(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().cancel_rename();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_submit_new_item(move |name| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().submit_new_item(name.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_cancel_new_item(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().cancel_new_item();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_dismiss_toast(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().dismiss_toast();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_crumb_menu(move |index, x, y| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_crumb_menu(index, x, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_select_crumb_menu(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().select_crumb_menu(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_search_changed(move |text| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().search_changed(text.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_clear_search(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().clear_search();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_export_report(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().export_report();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_undo(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().undo();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_redo(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().redo();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_settings(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_settings();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_close_settings(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().close_settings();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_apply_theme_preset(move |preset| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().apply_theme_preset(preset);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_glass_enabled(move |enabled| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_glass_enabled(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_apply_custom_theme(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().apply_custom_theme(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_create_custom_theme(move |name, accent, base| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().create_custom_theme(name, accent, base);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_delete_custom_theme(move |index| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().delete_custom_theme(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_font_family(move |family| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_font_family(family);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_text_scale(move |scale| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_text_scale(scale);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_selection_bar_mode(move |mode| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_selection_bar_mode(mode);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_visibility(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_visibility();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_close_visibility(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().close_visibility();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_palette(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_palette();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_close_palette(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().close_palette();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_palette_filter_changed(move |filter| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().palette_filter_changed(filter.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_execute_command(move |id| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().execute_command(id.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_finish_setup(
            move |dark, sidebar_mode, default_manager, start_minimized, win_e| {
                if let Some(app) = weak.upgrade() {
                    app.borrow_mut().finish_setup(
                        dark,
                        sidebar_mode,
                        default_manager,
                        start_minimized,
                        win_e,
                    );
                }
            },
        );
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_default_manager(move |enabled| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_default_manager(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_win_e(move |enabled| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_win_e(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_start_minimized(move |enabled| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().set_start_minimized(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_restore_explorer(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().restore_explorer();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_request_context(move |index, x, y| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().request_context(index, x, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_request_background_context(move |x, y| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().request_background_context(x, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_sidebar_open(move |path, new_tab| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().sidebar_open(path.to_string(), new_tab);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_copy_text(move |text| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().copy_text(text.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_open_terminal_path(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().open_terminal_path(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_properties_path(move |path| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().properties_path(path.to_string());
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_can_drop_on(move |dest, data| {
            if let Some(app) = weak.upgrade() {
                app.borrow().can_drop(dest.as_str(), &data)
            } else {
                false
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_perform_drop(move |dest, data, copy| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().perform_drop(dest.to_string(), data, copy);
            }
        });
    }

    {
        let weak = Rc::downgrade(app);
        ui.on_resolve_path(move |name| {
            if let Some(app) = weak.upgrade() {
                app.borrow().resolve_path(name.as_str()).into()
            } else {
                name
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_complete_address(move |input| {
            if let Some(app) = weak.upgrade() {
                app.borrow().complete_address(input.as_str()).into()
            } else {
                input
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_can_pin(move |data| {
            if let Some(app) = weak.upgrade() {
                app.borrow().can_pin(&data)
            } else {
                false
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_pin_transfer(move |data| {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().pin_transfer(data);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_window_minimize(move || {
            if let Some(app) = weak.upgrade() {
                let hwnd = app.borrow().hwnd;
                platform::minimize(hwnd);
                platform::trim_working_set();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_window_toggle_maximize(move || {
            if let Some(app) = weak.upgrade() {
                let app = app.borrow();
                platform::toggle_maximize(app.hwnd);
                app.ui
                    .set_window_maximized(platform::is_maximized(app.hwnd));
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_window_close(move || {
            if let Some(app) = weak.upgrade() {
                app.borrow_mut().close_window();
            }
        });
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────

fn rows_equal(left: &FileRow, right: &FileRow) -> bool {
    left.name == right.name
        && left.size_text == right.size_text
        && left.share_text == right.share_text
        && left.modified_text == right.modified_text
        && left.type_text == right.type_text
        && left.ext == right.ext
        && left.badges == right.badges
        && left.kind == right.kind
        && left.is_folder == right.is_folder
        && left.is_hidden == right.is_hidden
        && left.is_system == right.is_system
        && left.is_dotfile == right.is_dotfile
        && left.is_reparse == right.is_reparse
        && left.selected == right.selected
        && left.bar_color == right.bar_color
        && left.thermal_tier == right.thermal_tier
        && left.has_thumb == right.has_thumb
        && left.thumb == right.thumb
        && left.has_icon == right.has_icon
        && left.icon == right.icon
        && (left.bar_percent - right.bar_percent).abs() < f32::EPSILON
        && left.is_cut == right.is_cut
        && left.just_copied == right.just_copied
        && left.just_pasted == right.just_pasted
        && left.is_deleting == right.is_deleting
        && left.is_renaming == right.is_renaming
        && left.rename_error == right.rename_error
        && left.just_renamed == right.just_renamed
        && left.is_drop_target == right.is_drop_target
}

fn tab_title(path: &Path) -> String {
    let name = display_name(path);
    if name.is_empty() { "Pane".into() } else { name }
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

/// Maps a captured luminance value onto the theme's frosted-glass palette.
/// The darkest possible pixel still lands on a deep navy/ice tone, which keeps
/// arbitrary desktop windows from producing black blotches behind the glass.
fn parse_theme_color(value: &str) -> slint::Color {
    let hex = value.trim().trim_start_matches('#');
    let expand = |text: &str| u8::from_str_radix(text, 16).unwrap_or(0);
    let (red, green, blue) = match hex.len() {
        3 => {
            let bytes: Vec<u8> = hex
                .chars()
                .map(|character| {
                    let single = character.to_string();
                    expand(&format!("{single}{single}"))
                })
                .collect();
            (bytes[0], bytes[1], bytes[2])
        }
        6 | 8 => (expand(&hex[0..2]), expand(&hex[2..4]), expand(&hex[4..6])),
        _ => (10, 132, 255),
    };
    slint::Color::from_argb_u8(255, red, green, blue)
}

fn color_to_hex(color: slint::Color) -> String {
    let color = color.to_argb_u8();
    format!("#{:02X}{:02X}{:02X}", color.red, color.green, color.blue)
}

fn grade_backdrop(red: u8, green: u8, blue: u8, dark: bool) -> [u8; 3] {
    let red = red as f32;
    let green = green as f32;
    let blue = blue as f32;
    let luma = red * 0.2126 + green * 0.7152 + blue * 0.0722;
    if dark {
        // Lift the shadows and exaggerate the wallpaper's existing color so the
        // frost reads as Apple vibrancy rather than flat charcoal. The slightly
        // lower base keeps the material obsidian while the stronger channel mix
        // lets the desktop hue glow through the smoke.
        let level = (luma / 255.0).powf(0.50);
        let base = 22.0 + level * 148.0;
        let mix = 0.68;
        let saturated = |channel: f32| luma + (channel - luma) * 1.65;
        [
            (base * (1.0 - mix) + (10.0 + saturated(red) * 0.86) * mix) as u8,
            (base * (1.0 - mix) + (10.0 + saturated(green) * 0.86) * mix) as u8,
            (base * (1.0 - mix) + (10.0 + saturated(blue) * 0.86) * mix) as u8,
        ]
    } else {
        // High-key, low-saturation wallpaper blur for the light frost.
        let level = (luma / 255.0).powf(0.55);
        let base = 205.0 + level * 45.0;
        let mix = 0.40;
        let saturated = |channel: f32| luma + (channel - luma) * 1.25;
        [
            (base * (1.0 - mix) + (205.0 + saturated(red) * 0.20) * mix) as u8,
            (base * (1.0 - mix) + (205.0 + saturated(green) * 0.20) * mix) as u8,
            (base * (1.0 - mix) + (205.0 + saturated(blue) * 0.20) * mix) as u8,
        ]
    }
}

fn normalize_path(path: &Path, current: &Path) -> PathBuf {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        current.join(path)
    };
    let canonical = std::fs::canonicalize(&candidate).unwrap_or(candidate);
    let text = canonical.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    PathBuf::from(text.as_ref())
}

/// Expands `%VAR%` references typed into the address bar.
fn expand_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        if name.is_empty() {
            out.push('%');
            rest = after;
            continue;
        }
        match std::env::var(name) {
            Ok(value) => out.push_str(&value),
            Err(_) => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn crumbs_for(path: &Path) -> Vec<Crumb> {
    let mut ancestors: Vec<&Path> = path.ancestors().collect();
    ancestors.reverse();
    let length = ancestors.len();

    // Deep paths collapse their earliest middle segments into a single "…"
    // crumb so the frosted pathway pill can never overflow into `+ New`.
    if length > 4 {
        let last_start = length - 2;
        let mut rows = Vec::with_capacity(4);
        rows.push(Crumb {
            label: display_name(ancestors[0]).into(),
            path: ancestors[0].to_string_lossy().as_ref().into(),
            is_last: false,
        });
        let hidden = ancestors[last_start - 1];
        rows.push(Crumb {
            label: "…".into(),
            path: hidden.to_string_lossy().as_ref().into(),
            is_last: false,
        });
        for ancestor in &ancestors[last_start..] {
            rows.push(Crumb {
                label: display_name(ancestor).into(),
                path: ancestor.to_string_lossy().as_ref().into(),
                is_last: false,
            });
        }
        if let Some(last) = rows.last_mut() {
            last.is_last = true;
        }
        return rows;
    }

    ancestors
        .into_iter()
        .enumerate()
        .map(|(index, ancestor)| Crumb {
            label: display_name(ancestor).into(),
            path: ancestor.to_string_lossy().as_ref().into(),
            is_last: index + 1 == length,
        })
        .collect()
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.trim_matches('_').is_empty() {
        "folder".into()
    } else {
        cleaned
    }
}

fn common_prefix(left: &str, right: &str) -> String {
    let mut out = String::new();
    for (a, b) in left.chars().zip(right.chars()) {
        if a.to_lowercase().eq(b.to_lowercase()) {
            out.push(a);
        } else {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn entry(name: &str, is_dir: bool, size: u64) -> FsEntry {
        FsEntry {
            name: name.to_string(),
            path: PathBuf::from(name),
            size,
            is_dir,
            is_hidden: false,
            is_system: false,
            is_reparse: false,
            is_readonly: false,
            is_dotfile: false,
            attributes: 0,
            created: None,
            modified: Some(SystemTime::now()),
            accessed: None,
        }
    }

    #[test]
    fn hidden_extensions_strip_only_the_final_suffix() {
        assert_eq!(
            display_leaf_name(&entry("notes.txt", false, 1), false),
            "notes"
        );
        assert_eq!(
            display_leaf_name(&entry("archive.tar.gz", false, 1), false),
            "archive.tar"
        );
        assert_eq!(
            display_leaf_name(&entry(".gitignore", false, 1), false),
            ".gitignore"
        );
        assert_eq!(
            display_leaf_name(&entry("LICENSE", false, 1), false),
            "LICENSE"
        );
        assert_eq!(
            display_leaf_name(&entry("Photos", true, 1), false),
            "Photos"
        );
        assert_eq!(
            display_leaf_name(&entry("notes.txt", false, 1), true),
            "notes.txt"
        );
    }

    #[test]
    fn search_filters_match_kind_and_size() {
        let file = entry("notes.txt", false, 10);
        let folder = entry("Photos", true, 0);
        let archive = entry("backup.zip", false, 5 * 1024 * 1024);
        assert!(search_entry_matches(&file, 0, 0, 0));
        assert!(!search_entry_matches(&file, 1, 0, 0));
        assert!(search_entry_matches(&folder, 1, 0, 0));
        assert!(!search_entry_matches(&folder, 2, 0, 0));
        assert!(search_entry_matches(&archive, 3, 0, 0));
        assert!(!search_entry_matches(&file, 3, 0, 0));
        assert!(search_entry_matches(&file, 0, 0, 1));
        assert!(!search_entry_matches(&file, 0, 0, 3));
        assert!(search_entry_matches(&archive, 0, 0, 2));
        // Folder sizes are estimates, so the size filter must not hide them.
        assert!(search_entry_matches(&folder, 0, 0, 3));
        // Modified just now: today/week/month match, older does not.
        assert!(search_entry_matches(&file, 0, 1, 0));
        assert!(search_entry_matches(&file, 0, 2, 0));
        assert!(search_entry_matches(&file, 0, 3, 0));
        assert!(!search_entry_matches(&file, 0, 4, 0));
    }
}
