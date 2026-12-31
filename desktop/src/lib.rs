#[cfg(any(windows, target_os = "macos"))]
mod body;
#[cfg(any(windows, target_os = "macos"))]
pub use body::hex_row;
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
#[cfg(any(windows, target_os = "macos"))]
mod platform;
#[cfg(any(windows, target_os = "macos"))]
mod rules_ui;
#[cfg(any(windows, target_os = "macos"))]
mod search_presets;
#[cfg(any(windows, target_os = "macos"))]
mod services;
#[cfg(any(windows, target_os = "macos"))]
mod sharing;
#[cfg(any(windows, target_os = "macos"))]
mod theme;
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

pub use services::{
    BodyPreview, CaptureDetail, OriginalMessage, apply_pending_update,
    native::{Client, UiEvent, reset},
    rule_tree_revision, run_collection_ci, validate_collection_plan,
};
