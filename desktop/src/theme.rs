use crate::services::Source;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ThemeColor {
    #[default]
    Monochrome,
    Green,
    Blue,
    Purple,
    Berry,
    Orange,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Appearance {
    #[default]
    System,
    Dark,
    Light,
}

#[cfg(any(target_os = "macos", test))]
impl Appearance {
    pub(super) const OPTIONS: [(Self, &str); 3] = [
        (Self::System, "跟随系统"),
        (Self::Dark, "深"),
        (Self::Light, "浅"),
    ];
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Theme {
    #[serde(default)]
    pub(super) language: Language,
    pub(super) color: ThemeColor,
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

#[cfg(any(target_os = "macos", test))]
impl ThemeColor {
    pub(super) const OPTIONS: [(Self, &str); 6] = [
        (Self::Monochrome, "黑白"),
        (Self::Green, "绿"),
        (Self::Blue, "蓝"),
        (Self::Purple, "紫色"),
        (Self::Berry, "莓红"),
        (Self::Orange, "橙"),
    ];
}

impl Theme {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice(&bytes)
                .map_err(|error| format!("主题设置读取失败：{error}"))?
            {
                SavedTheme::Current(theme) => Ok(theme),
                SavedTheme::Legacy(name) => {
                    use Appearance::{Dark, Light};
                    use ThemeColor::{Blue, Green, Orange};
                    let (color, appearance) = match name.as_str() {
                        "green-dark" => (Green, Dark),
                        "green-light" => (Green, Light),
                        "blue-dark" => (Blue, Dark),
                        "blue-light" => (Blue, Light),
                        "orange-dark" => (Orange, Dark),
                        "orange-light" => (Orange, Light),
                        _ => return Err(format!("主题设置读取失败：未知主题 {name}")),
                    };
                    Ok(Self {
                        color,
                        appearance,
                        ..Self::default()
                    })
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("主题设置读取失败：{error}")),
        }
    }

    pub(super) fn save(self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self).map_err(|error| error.to_string())?;
        recho_core::native::write_local_file(path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_legacy_preferences_load_and_round_trip() {
        use Appearance::{Dark, Light, System};
        use ThemeColor::{Blue, Green, Monochrome, Orange};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-theme.json");
        let default = Theme {
            color: Monochrome,
            appearance: System,
            request_layout: RequestLayout::SideBySide,
            language: Language::System,
            update_source: Source::Github,
        };
        assert_eq!(Theme::load(&path).unwrap(), default);

        for (legacy, color, appearance) in [
            ("green-dark", Green, Dark),
            ("green-light", Green, Light),
            ("blue-dark", Blue, Dark),
            ("blue-light", Blue, Light),
            ("orange-dark", Orange, Dark),
            ("orange-light", Orange, Light),
        ] {
            let expected = Theme {
                color,
                appearance,
                ..default
            };
            std::fs::write(&path, serde_json::to_vec(legacy).unwrap()).unwrap();
            assert_eq!(Theme::load(&path).unwrap(), expected);
            expected.save(&path).unwrap();
            assert_eq!(Theme::load(&path).unwrap(), expected);
        }

        for (color, _) in ThemeColor::OPTIONS {
            for (appearance, _) in Appearance::OPTIONS {
                let expected = Theme {
                    color,
                    appearance,
                    request_layout: RequestLayout::Stacked,
                    language: Language::English,
                    update_source: Source::Gitee,
                };
                expected.save(&path).unwrap();
                assert_eq!(Theme::load(&path).unwrap(), expected);
            }
        }
        std::fs::write(&path, r#"{"color":"monochrome","appearance":"system"}"#).unwrap();
        assert_eq!(Theme::load(&path).unwrap(), default);
    }
}
