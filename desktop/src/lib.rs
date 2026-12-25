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
#[cfg(all(target_os = "macos", feature = "webview"))]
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
#[cfg(all(windows, feature = "webview"))]
mod title_bar;
#[cfg(any(windows, target_os = "macos"))]
mod webview;
#[cfg(any(windows, target_os = "macos"))]
mod workbench;

#[cfg(any(windows, target_os = "macos"))]
use std::path::PathBuf;

#[cfg(any(windows, target_os = "macos"))]
pub fn options() -> Result<(PathBuf, Option<u16>), String> {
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

#[cfg(all(feature = "webview", any(windows, target_os = "macos")))]
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    if webview::apply_pending_update()? {
        return Ok(());
    }
    let (directory, port) = options()?;
    webview::run(directory, port)
}

#[cfg(feature = "native-ui")]
pub use webview::native::{Client, reset};
