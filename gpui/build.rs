fn main() {
    // The debug build of deeply nested GPUI element trees exceeds the MSVC default stack.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:16777216");
    }
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set("ProductName", "recho")
        .set("FileDescription", "recho")
        .set("OriginalFilename", "recho.exe")
        .set_icon("../desktop/assets/icons/recho.ico")
        .compile()
        .expect("failed to embed Recho's Windows icon");
}
