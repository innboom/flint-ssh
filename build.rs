fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    slint_build::compile("ui/app.slint").expect("Slint build failed");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = tauri_winres::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "FlintSSH");
        res.set(
            "FileDescription",
            "FlintSSH - Native SSH, SFTP & AI Operations Workbench",
        );
        res.set("OriginalFilename", "flint-ssh.exe");
        res.compile()
            .expect("Failed to embed Windows application icon resource");
    }
}
