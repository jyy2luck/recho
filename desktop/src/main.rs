#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("--mcp") {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())
            .and_then(|runtime| runtime.block_on(recho_core::run(true)));
        if let Err(error) = result {
            eprintln!("MCP: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }

    #[cfg(any(windows, target_os = "macos"))]
    {
        recho_desktop::run()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("The recho desktop app requires Windows or macOS".into())
    }
}
