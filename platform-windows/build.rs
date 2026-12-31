fn main() {
    #[cfg(windows)]
    {
        embed_windows_resources();
    }
}

#[cfg(windows)]
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }

    let app_ico = "../assets/icons/bornoflow.ico";
    let tray_bn_ico = "../assets/icons/tray_bn.ico";
    let tray_en_ico = "../assets/icons/tray_en.ico";

    println!("cargo:rerun-if-changed={app_ico}");
    println!("cargo:rerun-if-changed={tray_bn_ico}");
    println!("cargo:rerun-if-changed={tray_en_ico}");

    let mut res = winresource::WindowsResource::new();
    // Resource ID 1: main executable / Explorer / Taskbar / Settings window icon.
    res.set_icon_with_id(app_ico, "1");
    // Resource ID 2 & 3: embedded tray status variants (BN active / EN muted).
    if std::path::Path::new(tray_bn_ico).exists() {
        res.set_icon_with_id(tray_bn_ico, "2");
    }
    if std::path::Path::new(tray_en_ico).exists() {
        res.set_icon_with_id(tray_en_ico, "3");
    }
    res.set("CompanyName", "Benojir");
    res.set("LegalCopyright", "Copyright (c) 2026 Benojir");
    res.set("ProductName", "BornoFlow");
    res.set("FileDescription", "BornoFlow - Smart Offline Bengali Keyboard");
    res.set("FileVersion", "1.0.1");
    res.set("ProductVersion", "1.0.1");
    res.set("OriginalFilename", "bornoflow.exe");
    res.compile().expect("failed to compile Windows icon and version resources");
}
