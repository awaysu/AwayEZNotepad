// Windows: embed the program icon and version information in the exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "AwayEZNotepad")
            .set("FileDescription", "AwayEZNotepad")
            .set("CompanyName", "Awaysu")
            .set("LegalCopyright", "Copyright (c) 2026 Chih-Wei Su (Awaysu)");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon resource not embedded: {e}");
        }
    }
}
