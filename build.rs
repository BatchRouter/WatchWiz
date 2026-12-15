fn main() {
    println!("cargo:rerun-if-changed=assets/watchwiz.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/watchwiz.ico")
            .set("CompanyName", "BatchRouter")
            .set("ProductName", "WatchWiz")
            .set("FileDescription", "Live filesystem change monitoring")
            .set("OriginalFilename", "watchwiz.exe")
            .compile_for("watchwiz")
            .expect("compile the WatchWiz Windows icon resource");
    }
}
