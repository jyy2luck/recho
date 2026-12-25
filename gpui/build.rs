fn main() {
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../desktop/assets/icons/recho.ico")
        .compile()
        .expect("failed to embed Recho's Windows icon");
}
