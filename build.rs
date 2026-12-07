fn main() {
    slint_build::compile("ui/main.slint").expect("failed to compile Slint UI");

    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        // Primary executable icon: Obsidian glass folder (dark theme brand).
        res.set_icon_with_id("assets/ico/Pane-Glass-Folder-Obsidian.ico", "1");
        res.set_icon_with_id("assets/ico/Pane-Glass-Folder.ico", "2");
        res.set("ProductName", "Pane");
        res.set("FileDescription", "Pane — high-speed Windows file manager");
        res.set("CompanyName", "Pane Project");
        res.set("LegalCopyright", "MIT License");
        res.set("OriginalFilename", "pane.exe");
        res.compile().expect("failed to compile Windows resources");
    }

    println!("cargo:rerun-if-changed=ui/main.slint");
    println!("cargo:rerun-if-changed=ui/theme.slint");
    println!("cargo:rerun-if-changed=ui/components");
    println!("cargo:rerun-if-changed=assets");
}
