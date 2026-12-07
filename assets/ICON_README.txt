PANE — Front-View Windows Icon Pack
===================================

Included Folders:
- ico/  : Multi-resolution Windows .ico files (16x16, 20x20, 24x24, 32x32, 40x40, 48x48, 64x64, 128x128, 256x256)
- png/  : Transparent PNG assets at 16, 24, 32, 48, 64, 128, and 256px (for eframe/egui window icon & UI)
- svg/  : Clean scalable vector SVG source files
- Pane-Taskbar-Preview.png : Visual comparison on Dark and Light Windows 11 taskbars

Rust / Windows Integration Quick Reference:
1. Executable & Taskbar Icon (build.rs via `winres` or `embed-resource`):
   ```rust
   // Cargo.toml -> [build-dependencies] winres = "0.1"
   fn main() {
       if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
           winres::WindowsResource::new()
               .set_icon("assets/Pane-Glass-Folder.ico")
               .compile()
               .unwrap();
       }
   }
   ```
2. Runtime Window / Alt+Tab Icon (`eframe::NativeOptions`):
   Load `png/Pane-Glass-Folder_64x64.png` (or `256x256`) into `egui::IconData` (`rgba`, `width`, `height`).
