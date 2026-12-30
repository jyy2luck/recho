use crate::services::Source;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Appearance {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Language {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en-US")]
    English,
}

impl Language {
    pub(super) fn english(self) -> bool {
        match self {
            Self::English => true,
            Self::Chinese => false,
            Self::System => {
                #[cfg(windows)]
                {
                    // The low ten bits identify the primary Windows language.
                    unsafe {
                        windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff != 4
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    !objc2_foundation::NSLocale::preferredLanguages()
                        .firstObject()
                        .is_some_and(|language| language.to_string().starts_with("zh"))
                }
                #[cfg(not(any(windows, target_os = "macos")))]
                true
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Theme {
    #[serde(default)]
    pub(super) language: Language,
    #[serde(rename = "color", skip_serializing)]
    pub(super) old_color: Option<String>,
    pub(super) ui_font: Option<String>,
    pub(super) list_font: Option<String>,
    pub(super) content_font: Option<String>,
    pub(super) light_theme: Option<String>,
    pub(super) dark_theme: Option<String>,
    pub(super) appearance: Appearance,
    #[serde(default)]
    pub(super) request_layout: RequestLayout,
    #[serde(default)]
    pub(super) update_source: Source,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum RequestLayout {
    #[default]
    SideBySide,
    Stacked,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedTheme {
    Current(Theme),
    Legacy(String),
}

impl Theme {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice(&bytes)
                .map_err(|error| format!("主题设置读取失败：{error}"))?
            {
                SavedTheme::Current(mut theme) => {
                    if theme.old_color.take().is_some() {
                        theme.appearance = Appearance::System;
                    }
                    Ok(theme)
                }
                SavedTheme::Legacy(_name) => Ok(Self::default()),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("主题设置读取失败：{error}")),
        }
    }

    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self).map_err(|error| error.to_string())?;
        recho_core::native::write_local_file(path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_legacy_preferences_load_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-theme.json");
        for old in [r#""green-dark""#, r#"{"color":"blue","appearance":"dark"}"#] {
            std::fs::write(&path, old).unwrap();
            assert_eq!(Theme::load(&path).unwrap(), Theme::default());
        }
        let current = Theme {
            dark_theme: Some("Tokyo Night".into()),
            ui_font: Some("15".into()),
            list_font: Some("18".into()),
            content_font: Some("22".into()),
            appearance: Appearance::Dark,
            language: Language::English,
            ..Default::default()
        };
        current.save(&path).unwrap();
        assert_eq!(Theme::load(&path).unwrap(), current);
    }
}
