#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(any(windows, target_os = "macos"))]
mod body;
#[cfg(any(windows, target_os = "macos"))]
mod capture_spaces;
#[cfg(any(windows, target_os = "macos"))]
mod composer;
#[cfg(any(windows, target_os = "macos"))]
mod files;
#[cfg(any(windows, target_os = "macos"))]
mod library_ui;
#[cfg(any(windows, target_os = "macos"))]
mod mcp_ui;
#[cfg(target_os = "macos")]
mod native_menu;
#[cfg(any(windows, target_os = "macos"))]
mod platform;
#[cfg(any(windows, target_os = "macos"))]
mod rules_ui;
#[cfg(any(windows, target_os = "macos"))]
mod search_presets;
#[cfg(any(windows, target_os = "macos"))]
mod sharing;
#[cfg(any(windows, target_os = "macos"))]
mod theme;
#[cfg(windows)]
mod title_bar;
#[cfg(any(windows, target_os = "macos"))]
mod webview;
#[cfg(any(windows, target_os = "macos"))]
mod workbench;

#[cfg(any(windows, target_os = "macos"))]
use std::path::PathBuf;

#[cfg(any(windows, target_os = "macos"))]
fn options() -> Result<(PathBuf, Option<u16>), String> {
    let directory = if let Some(directory) = std::env::var_os("RECHO_DATA_DIR") {
        PathBuf::from(directory)
    } else {
        let base = std::env::var_os(if cfg!(windows) {
            "LOCALAPPDATA"
        } else {
            "HOME"
        })
        .ok_or("Set RECHO_DATA_DIR to an absolute user data directory")?;
        PathBuf::from(base).join(if cfg!(target_os = "macos") {
            "Library/Application Support/recho"
        } else {
            "recho"
        })
    };
    if !directory.is_absolute() {
        return Err("RECHO_DATA_DIR must be absolute".into());
    }
    let port = std::env::var("RECHO_PROXY_PORT")
        .ok()
        .map(|value| {
            value
                .parse::<u16>()
                .map_err(|_| "RECHO_PROXY_PORT must be 0–65535".to_string())
        })
        .transpose()?;
    Ok((directory, port))
}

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
        if webview::apply_pending_update()? {
            return Ok(());
        }
        let (directory, port) = options()?;
        webview::run(directory, port)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("The recho desktop app requires Windows or macOS".into())
    }
}
