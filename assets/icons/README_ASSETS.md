# Pane Visual Assets Pack (`assets/icons/`)

Contains **87 labelled icon pairs** (**174 files total**: crisp `.svg` vectors + 4× supersampled `.png` RGBA assets) covering every UI control, sidebar place, drive type, context menu action (including Cut scissors, Copy, Paste, Rename, Share, Delete), view mode, and frosted glass folder/file artwork for **Pane**.

## How to Use in Slint (`ui/*.slint`)
Extract this ZIP directly into `S:\Personal Code\Pane\assets\icons\` and reference any asset via `@image-url(...)`:
```slint
Image {
    source: @image-url("../assets/icons/04_context_menu_and_actions/action_cut_scissors.svg");
    width: 16px;
    height: 16px;
    image-fit: contain;
}
```

## Complete Labelled Asset Index
| Category | Asset ID | SVG Path | PNG Path | Size | UI Usage |
| :--- | :--- | :--- | :--- | :--- | :--- |
| Brand & Window | `pane_logo_obsidian` | `01_brand_and_window/pane_logo_obsidian.svg` | `01_brand_and_window/pane_logo_obsidian.png` | 128px | Top-left Pane brand logo in Dark Obsidian Glass mode (replaces old 3-line icon) |
| Brand & Window | `pane_logo_crystal` | `01_brand_and_window/pane_logo_crystal.svg` | `01_brand_and_window/pane_logo_crystal.png` | 128px | Top-left Pane brand logo in Light Crystal Glass mode |
| Brand & Window | `tab_new_plus` | `01_brand_and_window/tab_new_plus.svg` | `01_brand_and_window/tab_new_plus.png` | 64px | New tab '+' button in top tab strip |
| Brand & Window | `tab_close_x` | `01_brand_and_window/tab_close_x.svg` | `01_brand_and_window/tab_close_x.png` | 64px | Close tab '×' button |
| Brand & Window | `window_minimize` | `01_brand_and_window/window_minimize.svg` | `01_brand_and_window/window_minimize.png` | 64px | Windows 11 caption Minimize button |
| Brand & Window | `window_maximize` | `01_brand_and_window/window_maximize.svg` | `01_brand_and_window/window_maximize.png` | 64px | Windows 11 caption Maximize button |
| Brand & Window | `window_restore` | `01_brand_and_window/window_restore.svg` | `01_brand_and_window/window_restore.png` | 64px | Windows 11 caption Restore Down button |
| Brand & Window | `window_close` | `01_brand_and_window/window_close.svg` | `01_brand_and_window/window_close.png` | 64px | Windows 11 caption Close button |
| Navigation & Toolbar | `nav_back` | `02_navigation_and_toolbar/nav_back.svg` | `02_navigation_and_toolbar/nav_back.png` | 64px | Back history arrow button |
| Navigation & Toolbar | `nav_forward` | `02_navigation_and_toolbar/nav_forward.svg` | `02_navigation_and_toolbar/nav_forward.png` | 64px | Forward history arrow button |
| Navigation & Toolbar | `nav_up` | `02_navigation_and_toolbar/nav_up.svg` | `02_navigation_and_toolbar/nav_up.png` | 64px | Up to parent folder arrow button |
| Navigation & Toolbar | `nav_refresh` | `02_navigation_and_toolbar/nav_refresh.svg` | `02_navigation_and_toolbar/nav_refresh.png` | 64px | Rescan / refresh directory button |
| Navigation & Toolbar | `breadcrumb_chevron` | `02_navigation_and_toolbar/breadcrumb_chevron.svg` | `02_navigation_and_toolbar/breadcrumb_chevron.png` | 64px | Path breadcrumb separator chevron '>' |
| Navigation & Toolbar | `breadcrumb_copy_path` | `02_navigation_and_toolbar/breadcrumb_copy_path.svg` | `02_navigation_and_toolbar/breadcrumb_copy_path.png` | 64px | Copy current folder path icon inside breadcrumb pill |
| Navigation & Toolbar | `toolbar_new_plus` | `02_navigation_and_toolbar/toolbar_new_plus.svg` | `02_navigation_and_toolbar/toolbar_new_plus.png` | 64px | '+ New' dropdown button icon |
| Navigation & Toolbar | `toolbar_sort` | `02_navigation_and_toolbar/toolbar_sort.svg` | `02_navigation_and_toolbar/toolbar_sort.png` | 64px | 'Sort' dropdown button icon |
| Navigation & Toolbar | `toolbar_view` | `02_navigation_and_toolbar/toolbar_view.svg` | `02_navigation_and_toolbar/toolbar_view.png` | 64px | 'View' layout dropdown button icon |
| Navigation & Toolbar | `toolbar_scale_thermal` | `02_navigation_and_toolbar/toolbar_scale_thermal.svg` | `02_navigation_and_toolbar/toolbar_scale_thermal.png` | 64px | 'Scale: % of folder / Max sibling' thermal bars icon |
| Navigation & Toolbar | `toolbar_sidebar_toggle` | `02_navigation_and_toolbar/toolbar_sidebar_toggle.svg` | `02_navigation_and_toolbar/toolbar_sidebar_toggle.png` | 64px | Toggle left navigation sidebar button |
| Navigation & Toolbar | `toolbar_visibility_eye` | `02_navigation_and_toolbar/toolbar_visibility_eye.svg` | `02_navigation_and_toolbar/toolbar_visibility_eye.png` | 64px | Visibility & .paneignore modal toggle (Eye open) |
| Navigation & Toolbar | `toolbar_details_pane` | `02_navigation_and_toolbar/toolbar_details_pane.svg` | `02_navigation_and_toolbar/toolbar_details_pane.png` | 64px | Toggle right Details/Preview inspector pane |
| Navigation & Toolbar | `toolbar_theme_sun` | `02_navigation_and_toolbar/toolbar_theme_sun.svg` | `02_navigation_and_toolbar/toolbar_theme_sun.png` | 64px | Theme toggle icon (Sun for switching to Light Crystal Glass) |
| Navigation & Toolbar | `toolbar_theme_moon` | `02_navigation_and_toolbar/toolbar_theme_moon.svg` | `02_navigation_and_toolbar/toolbar_theme_moon.png` | 64px | Theme toggle icon (Moon for switching to Dark Obsidian Glass) |
| Navigation & Toolbar | `toolbar_settings_gear` | `02_navigation_and_toolbar/toolbar_settings_gear.svg` | `02_navigation_and_toolbar/toolbar_settings_gear.png` | 64px | Settings gear button (fixes duplicate sun bug) |
| Navigation & Toolbar | `search_magnifier` | `02_navigation_and_toolbar/search_magnifier.svg` | `02_navigation_and_toolbar/search_magnifier.png` | 64px | Search input magnifying glass icon |
| Navigation & Toolbar | `dropdown_caret` | `02_navigation_and_toolbar/dropdown_caret.svg` | `02_navigation_and_toolbar/dropdown_caret.png` | 64px | Compact downward caret for New/Sort/View/Scale buttons |
| Sidebar Places & Drives | `place_this_pc` | `03_sidebar_places_and_drives/place_this_pc.svg` | `03_sidebar_places_and_drives/place_this_pc.png` | 64px | This PC workstation monitor icon |
| Sidebar Places & Drives | `place_home` | `03_sidebar_places_and_drives/place_home.svg` | `03_sidebar_places_and_drives/place_home.png` | 64px | Quick Access: Home icon |
| Sidebar Places & Drives | `place_desktop` | `03_sidebar_places_and_drives/place_desktop.svg` | `03_sidebar_places_and_drives/place_desktop.png` | 64px | Quick Access: Desktop screen icon |
| Sidebar Places & Drives | `place_downloads` | `03_sidebar_places_and_drives/place_downloads.svg` | `03_sidebar_places_and_drives/place_downloads.png` | 64px | Quick Access: Downloads emerald/cyan tray arrow |
| Sidebar Places & Drives | `place_documents` | `03_sidebar_places_and_drives/place_documents.svg` | `03_sidebar_places_and_drives/place_documents.png` | 64px | Quick Access: Documents page icon |
| Sidebar Places & Drives | `place_pictures` | `03_sidebar_places_and_drives/place_pictures.svg` | `03_sidebar_places_and_drives/place_pictures.png` | 64px | Quick Access: Pictures landscape frame |
| Sidebar Places & Drives | `place_music` | `03_sidebar_places_and_drives/place_music.svg` | `03_sidebar_places_and_drives/place_music.png` | 64px | Quick Access: Music eighth-note icon |
| Sidebar Places & Drives | `place_videos` | `03_sidebar_places_and_drives/place_videos.svg` | `03_sidebar_places_and_drives/place_videos.png` | 64px | Quick Access: Videos filmstrip/play icon |
| Sidebar Places & Drives | `place_recycle_bin_empty` | `03_sidebar_places_and_drives/place_recycle_bin_empty.svg` | `03_sidebar_places_and_drives/place_recycle_bin_empty.png` | 64px | Quick Access: Recycle Bin (Empty translucent glass bin) |
| Sidebar Places & Drives | `place_recycle_bin_full` | `03_sidebar_places_and_drives/place_recycle_bin_full.svg` | `03_sidebar_places_and_drives/place_recycle_bin_full.png` | 64px | Quick Access: Recycle Bin (Full with glowing paper sheets) |
| Sidebar Places & Drives | `place_pin` | `03_sidebar_places_and_drives/place_pin.svg` | `03_sidebar_places_and_drives/place_pin.png` | 64px | Pin to Quick Access pushpin icon |
| Sidebar Places & Drives | `drive_os_windows` | `03_sidebar_places_and_drives/drive_os_windows.svg` | `03_sidebar_places_and_drives/drive_os_windows.png` | 64px | THIS PC: Windows OS System Drive (C:) icon |
| Sidebar Places & Drives | `drive_internal_ssd` | `03_sidebar_places_and_drives/drive_internal_ssd.svg` | `03_sidebar_places_and_drives/drive_internal_ssd.png` | 64px | THIS PC: Internal Storage Drive (D:, K:, S:) icon |
| Sidebar Places & Drives | `drive_external_usb` | `03_sidebar_places_and_drives/drive_external_usb.svg` | `03_sidebar_places_and_drives/drive_external_usb.png` | 64px | THIS PC: External Portable / exFAT Drive (F:) icon |
| Context Menu & Actions | `action_open` | `04_context_menu_and_actions/action_open.svg` | `04_context_menu_and_actions/action_open.png` | 64px | Context menu: Open action icon |
| Context Menu & Actions | `action_open_new_tab` | `04_context_menu_and_actions/action_open_new_tab.svg` | `04_context_menu_and_actions/action_open_new_tab.png` | 64px | Context menu: Open in new tab icon |
| Context Menu & Actions | `action_open_with` | `04_context_menu_and_actions/action_open_with.svg` | `04_context_menu_and_actions/action_open_with.png` | 64px | Context menu: Open with... external app launch icon |
| Context Menu & Actions | `action_cut_scissors` | `04_context_menu_and_actions/action_cut_scissors.svg` | `04_context_menu_and_actions/action_cut_scissors.png` | 64px | Cut action icon — crisp precision scissors |
| Context Menu & Actions | `action_copy` | `04_context_menu_and_actions/action_copy.svg` | `04_context_menu_and_actions/action_copy.png` | 64px | Copy action icon — dual overlapping frosted glass sheets |
| Context Menu & Actions | `action_paste` | `04_context_menu_and_actions/action_paste.svg` | `04_context_menu_and_actions/action_paste.png` | 64px | Paste action icon — clipboard with glass document |
| Context Menu & Actions | `action_rename` | `04_context_menu_and_actions/action_rename.svg` | `04_context_menu_and_actions/action_rename.png` | 64px | Rename action icon — text input box + edit pencil |
| Context Menu & Actions | `action_share` | `04_context_menu_and_actions/action_share.svg` | `04_context_menu_and_actions/action_share.png` | 64px | Share action icon — Windows 11 glass tray with upward share arrow |
| Context Menu & Actions | `action_delete_trash` | `04_context_menu_and_actions/action_delete_trash.svg` | `04_context_menu_and_actions/action_delete_trash.png` | 64px | Delete to Recycle Bin trash can icon |
| Context Menu & Actions | `action_delete_permanent` | `04_context_menu_and_actions/action_delete_permanent.svg` | `04_context_menu_and_actions/action_delete_permanent.png` | 64px | Delete permanently (Shift+Del) warning cross trash icon |
| Context Menu & Actions | `action_properties_info` | `04_context_menu_and_actions/action_properties_info.svg` | `04_context_menu_and_actions/action_properties_info.png` | 64px | Windows Properties info badge icon |
| Context Menu & Actions | `action_copy_path` | `04_context_menu_and_actions/action_copy_path.svg` | `04_context_menu_and_actions/action_copy_path.png` | 64px | Copy full path link/path icon |
| Context Menu & Actions | `action_open_terminal` | `04_context_menu_and_actions/action_open_terminal.svg` | `04_context_menu_and_actions/action_open_terminal.png` | 64px | Open Terminal Here ('>_') prompt icon |
| Context Menu & Actions | `action_paneignore` | `04_context_menu_and_actions/action_paneignore.svg` | `04_context_menu_and_actions/action_paneignore.png` | 64px | Add to .paneignore eye-slash shield icon |
| Context Menu & Actions | `action_new_folder` | `04_context_menu_and_actions/action_new_folder.svg` | `04_context_menu_and_actions/action_new_folder.png` | 64px | + New -> Folder icon |
| Context Menu & Actions | `action_new_file` | `04_context_menu_and_actions/action_new_file.svg` | `04_context_menu_and_actions/action_new_file.png` | 64px | + New -> Text / Empty File icon |
| Context Menu & Actions | `action_compress_zip` | `04_context_menu_and_actions/action_compress_zip.svg` | `04_context_menu_and_actions/action_compress_zip.png` | 64px | Compress to ZIP archive icon |
| Context Menu & Actions | `action_undo` | `04_context_menu_and_actions/action_undo.svg` | `04_context_menu_and_actions/action_undo.png` | 64px | Undo file operation (Ctrl+Z) icon |
| Context Menu & Actions | `action_redo` | `04_context_menu_and_actions/action_redo.svg` | `04_context_menu_and_actions/action_redo.png` | 64px | Redo file operation (Ctrl+Y) icon |
| Context Menu & Actions | `submenu_arrow_right` | `04_context_menu_and_actions/submenu_arrow_right.svg` | `04_context_menu_and_actions/submenu_arrow_right.png` | 64px | Cascading hover flyout right arrow '▸' |
| View Modes | `view_extra_large` | `05_view_modes/view_extra_large.svg` | `05_view_modes/view_extra_large.png` | 64px | View menu: Extra large icons (Ctrl+Shift+1) |
| View Modes | `view_large` | `05_view_modes/view_large.svg` | `05_view_modes/view_large.png` | 64px | View menu: Large icons (Ctrl+Shift+2) |
| View Modes | `view_medium` | `05_view_modes/view_medium.svg` | `05_view_modes/view_medium.png` | 64px | View menu: Medium icons (Ctrl+Shift+3) |
| View Modes | `view_small` | `05_view_modes/view_small.svg` | `05_view_modes/view_small.png` | 64px | View menu: Small icons (Ctrl+Shift+4) |
| View Modes | `view_list` | `05_view_modes/view_list.svg` | `05_view_modes/view_list.png` | 64px | View menu: List multi-column mode (Ctrl+Shift+5) |
| View Modes | `view_details` | `05_view_modes/view_details.svg` | `05_view_modes/view_details.png` | 64px | View menu: Details thermal table mode (Ctrl+Shift+6) |
| View Modes | `view_tiles` | `05_view_modes/view_tiles.svg` | `05_view_modes/view_tiles.png` | 64px | View menu: Tiles medium icon + metadata mode (Ctrl+Shift+7) |
| View Modes | `view_content` | `05_view_modes/view_content.svg` | `05_view_modes/view_content.png` | 64px | View menu: Content wide strip + full thermal bar mode (Ctrl+Shift+8) |
| Zoom & Status | `zoom_in` | `07_zoom_and_status/zoom_in.svg` | `07_zoom_and_status/zoom_in.png` | 64px | Bottom-right zoom '+' button |
| Zoom & Status | `zoom_out` | `07_zoom_and_status/zoom_out.svg` | `07_zoom_and_status/zoom_out.png` | 64px | Bottom-right zoom '-' button |
| Zoom & Status | `check_mark` | `07_zoom_and_status/check_mark.svg` | `07_zoom_and_status/check_mark.png` | 64px | Active selection checkmark in Sort/View/Scale menus and checkboxes |
| Folders & File Types | `folder_glass_default` | `06_folders_and_file_types/folder_glass_default.svg` | `06_folders_and_file_types/folder_glass_default.png` | 128px | Primary frosted glass directory artwork for all standard folders |
| Folders & File Types | `folder_glass_open` | `06_folders_and_file_types/folder_glass_open.svg` | `06_folders_and_file_types/folder_glass_open.png` | 128px | Open frosted glass folder artwork for expanded sidebar tree nodes |
| Folders & File Types | `folder_glass_hidden` | `06_folders_and_file_types/folder_glass_hidden.svg` | `06_folders_and_file_types/folder_glass_hidden.png` | 128px | Ghosted slate/amber frosted glass folder for hidden/system/dot directories |
| Folders & File Types | `folder_glass_symlink` | `06_folders_and_file_types/folder_glass_symlink.svg` | `06_folders_and_file_types/folder_glass_symlink.png` | 128px | Frosted glass folder with shortcut arrow badge for junctions/symlinks |
| Folders & File Types | `file_generic` | `06_folders_and_file_types/file_generic.svg` | `06_folders_and_file_types/file_generic.png` | 128px | Generic frosted glass file icon |
| Folders & File Types | `file_video_mkv_mp4` | `06_folders_and_file_types/file_video_mkv_mp4.svg` | `06_folders_and_file_types/file_video_mkv_mp4.png` | 128px | Video file icon (.mkv, .mp4, .avi, .webm) when thumbnail is pending |
| Folders & File Types | `file_audio_mp3_flac` | `06_folders_and_file_types/file_audio_mp3_flac.svg` | `06_folders_and_file_types/file_audio_mp3_flac.png` | 128px | Audio file icon (.mp3, .flac, .wav, .ogg) |
| Folders & File Types | `file_image_png_jpg` | `06_folders_and_file_types/file_image_png_jpg.svg` | `06_folders_and_file_types/file_image_png_jpg.png` | 128px | Image file icon (.png, .jpg, .webp, .svg) |
| Folders & File Types | `file_pdf` | `06_folders_and_file_types/file_pdf.svg` | `06_folders_and_file_types/file_pdf.png` | 128px | PDF document icon (.pdf) |
| Folders & File Types | `file_code_rs_py_js` | `06_folders_and_file_types/file_code_rs_py_js.svg` | `06_folders_and_file_types/file_code_rs_py_js.png` | 128px | Source code file icon (.rs, .py, .js, .ts, .slint, .cpp) |
| Folders & File Types | `file_web_html_css` | `06_folders_and_file_types/file_web_html_css.svg` | `06_folders_and_file_types/file_web_html_css.png` | 128px | Web markup/style file icon (.html, .css) |
| Folders & File Types | `file_archive_zip_7z` | `06_folders_and_file_types/file_archive_zip_7z.svg` | `06_folders_and_file_types/file_archive_zip_7z.png` | 128px | Archive crate icon (.zip, .7z, .rar, .tar, .gz) |
| Folders & File Types | `file_executable_exe_msi` | `06_folders_and_file_types/file_executable_exe_msi.svg` | `06_folders_and_file_types/file_executable_exe_msi.png` | 128px | Executable & installer icon (.exe, .msi, .bat, .ps1) |
| Folders & File Types | `file_text_md_txt` | `06_folders_and_file_types/file_text_md_txt.svg` | `06_folders_and_file_types/file_text_md_txt.png` | 128px | Text & Markdown document icon (.txt, .md, .log) |
| Folders & File Types | `file_config_json_toml` | `06_folders_and_file_types/file_config_json_toml.svg` | `06_folders_and_file_types/file_config_json_toml.png` | 128px | Configuration & lockfile icon (.toml, .json, .yaml, .lock) |
| Folders & File Types | `file_dll_sys` | `06_folders_and_file_types/file_dll_sys.svg` | `06_folders_and_file_types/file_dll_sys.png` | 128px | System library & driver icon (.dll, .sys, .ocx) |
