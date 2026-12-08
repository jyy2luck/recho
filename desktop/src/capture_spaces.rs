use recho_core::native::ConditionSet;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::PathBuf,
};

pub(super) const LIVE_CAPTURE_LIMITS: [usize; 6] = [500, 1000, 1500, 2000, 2500, 3000];
pub(super) const CAPTURE_ARCHIVE_INTERVALS: [u64; 5] = [5, 10, 20, 30, 60];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Space {
    pub name: String,
    #[serde(alias = "application", deserialize_with = "deserialize_selection")]
    pub applications: BTreeSet<String>,
    #[serde(alias = "host", deserialize_with = "deserialize_selection")]
    pub hosts: BTreeSet<String>,
    pub devices: BTreeSet<String>,
    pub protocol: String,
    pub version: String,
    pub content_type: String,
    pub status: u16,
    pub selection: BTreeSet<String>,
    pub detail: Option<String>,
    pub descending: bool,
    pub sort: usize,
    pub conditions: ConditionSet,
    pub preset: Option<String>,
    pub highlights: ConditionSet,
    pub highlight_color: Option<String>,
}

fn deserialize_selection<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeSet<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Hosts {
        Multiple(BTreeSet<String>),
        Single(String),
    }
    Ok(match Hosts::deserialize(deserializer)? {
        Hosts::Multiple(hosts) => hosts,
        Hosts::Single(host) if host.is_empty() => BTreeSet::new(),
        Hosts::Single(host) => BTreeSet::from([host]),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureSaveMode {
    Manual,
    Automatic,
    Incognito,
}

impl CaptureSaveMode {
    pub(super) const ALL: [Self; 3] = [Self::Manual, Self::Automatic, Self::Incognito];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Manual => "手动归档",
            Self::Automatic => "自动归档",
            Self::Incognito => "无痕抓包",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Manual => "点击归档按钮才会保存当前捕获。超限时清理最旧的已完成记录。",
            Self::Automatic => "抓包期间分批保存到历史。",
            Self::Incognito => "实时抓包记录仅保存在内存中，不归档到磁盘。",
        }
    }
}

pub(super) struct Spaces {
    path: PathBuf,
    pub items: BTreeMap<String, Space>,
    pub error: Option<String>,
}

impl Spaces {
    pub fn new(path: PathBuf) -> Self {
        let result = (|| -> Result<BTreeMap<String, Space>, String> {
            let file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(BTreeMap::new());
                }
                Err(error) => return Err(error.to_string()),
            };
            let mut data = Vec::new();
            file.take(4 * 1024 * 1024 + 1)
                .read_to_end(&mut data)
                .map_err(|error| error.to_string())?;
            if data.len() > 4 * 1024 * 1024 {
                return Err("抓包工作区超过 4 MiB".into());
            }
            serde_json::from_slice(&data).map_err(|error| error.to_string())
        })();
        let (items, error) = match result {
            Ok(items) => (items, None),
            Err(error) => (
                BTreeMap::new(),
                Some(format!("读取抓包工作区失败，原文件已保留：{error}")),
            ),
        };
        Self { path, items, error }
    }

    pub(super) fn save(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.items).map_err(|error| error.to_string())?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err("抓包工作区超过 4 MiB".into());
        }
        recho_core::native::write_local_file(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_spaces_restore_legacy_and_multiple_hosts() {
        let applications: Space = serde_json::from_str(r#"{"application":"curl"}"#).unwrap();
        assert_eq!(applications.applications, BTreeSet::from(["curl".into()]));
        let multiple: Space =
            serde_json::from_str(r#"{"applications":["curl","Python"],"devices":["本机"]}"#)
                .unwrap();
        assert_eq!(multiple.applications.len(), 2);
        assert_eq!(multiple.devices, BTreeSet::from(["本机".into()]));
        let legacy: Space = serde_json::from_str(r#"{"host":"old.test"}"#).unwrap();
        assert_eq!(legacy.hosts, BTreeSet::from(["old.test".into()]));
        let current: Space =
            serde_json::from_str(r#"{"hosts":["one.test","two.test","one.test"]}"#).unwrap();
        assert_eq!(
            serde_json::to_value(current).unwrap()["hosts"],
            serde_json::json!(["one.test", "two.test"])
        );
        let cleared: Space = serde_json::from_str(r#"{"host":""}"#).unwrap();
        assert!(cleared.hosts.is_empty());
    }
}
