use crate::worker::MatchHandle;
use crate::{Recho, worker::RequestHandle};
use eframe::egui;
use recho_core::native::ConditionSet;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::PathBuf,
    time::{Duration, Instant},
};

pub(super) const LIVE_CAPTURE_LIMITS: [usize; 6] = [500, 1000, 1500, 2000, 2500, 3000];
pub(super) const CAPTURE_ARCHIVE_INTERVALS: [u64; 5] = [5, 10, 20, 30, 60];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Space {
    pub name: String,
    pub application: String,
    pub host: String,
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

impl Space {
    pub fn highlight_color(&self) -> &str {
        self.highlight_color.as_deref().unwrap_or("蓝色")
    }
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
            Self::Manual => "点击归档可保存当前捕获。超出上限的记录会自动归档。",
            Self::Automatic => "抓包期间分批保存到历史。",
            Self::Incognito => "新记录仅在本次会话可用，清空后无法找回。",
        }
    }

    pub(super) fn interval_label(self) -> &'static str {
        match self {
            Self::Incognito => "自动清理间隔",
            _ => "自动归档间隔",
        }
    }
}

pub(super) struct Spaces {
    path: PathBuf,
    pub group: String,
    pub incognito: bool,
    pub auto_save_captures: bool,
    pub live_capture_limit: usize,
    pub capture_archive_interval_secs: u64,
    pub items: BTreeMap<String, Space>,
    saved: BTreeMap<String, Space>,
    pub settings: Option<RequestHandle>,
    closing_group: Option<String>,
    save_at: Option<Instant>,
    pub error: Option<String>,
    match_job: Option<(MatchHandle, MatchUpdate)>,
    match_update: MatchUpdate,
    pub filter_draft: ConditionSet,
    pub filter_error: Option<String>,
    pub matches: Option<BTreeSet<String>>,
    pub marked: BTreeSet<String>,
}

impl Spaces {
    pub(super) fn save_mode(&self) -> CaptureSaveMode {
        if self.incognito {
            CaptureSaveMode::Incognito
        } else if self.auto_save_captures {
            CaptureSaveMode::Automatic
        } else {
            CaptureSaveMode::Manual
        }
    }
}

#[derive(Default)]
enum MatchUpdate {
    #[default]
    Idle,
    All,
    Rows(BTreeSet<String>),
}

impl MatchUpdate {
    fn changed(&mut self, rows: BTreeSet<String>) {
        match self {
            Self::Idle => *self = Self::Rows(rows),
            Self::Rows(pending) => pending.extend(rows),
            Self::All => {}
        }
    }

    fn apply(self, spaces: &mut Spaces, result: recho_core::native::CaptureMatches) {
        if let Self::Rows(rows) = self {
            if let Some(visible) = result.visible {
                let matches = spaces.matches.get_or_insert_with(BTreeSet::new);
                for id in &rows {
                    matches.remove(id);
                }
                matches.extend(visible);
            }
            for id in &rows {
                spaces.marked.remove(id);
            }
            spaces.marked.extend(result.marked);
        } else {
            spaces.matches = result.visible.map(|ids| ids.into_iter().collect());
            spaces.marked = result.marked.into_iter().collect();
        }
    }
}

#[cfg(test)]
#[test]
fn new_and_changed_rows_update_active_matches_without_reapplying_conditions() {
    let mut spaces = Spaces::new(PathBuf::new());
    spaces.matches = Some(["old".into(), "changed".into()].into_iter().collect());
    spaces.marked = ["old".into(), "changed".into()].into_iter().collect();
    let mut update = MatchUpdate::default();
    update.changed(["changed".into()].into_iter().collect());
    update.changed(["new".into()].into_iter().collect());
    update.apply(
        &mut spaces,
        recho_core::native::CaptureMatches {
            visible: Some(vec!["new".into()]),
            marked: vec!["new".into()],
        },
    );
    assert_eq!(spaces.matches.as_ref(), Some(&spaces.marked));
    assert_eq!(
        spaces.marked,
        ["new".into(), "old".into()].into_iter().collect()
    );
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
        Self {
            path,
            group: String::new(),
            incognito: false,
            auto_save_captures: false,
            live_capture_limit: 1500,
            capture_archive_interval_secs: 10,
            saved: items.clone(),
            items,
            settings: None,
            closing_group: None,
            save_at: None,
            error,
            match_job: None,
            match_update: MatchUpdate::Idle,
            filter_draft: ConditionSet::default(),
            filter_error: None,
            matches: None,
            marked: BTreeSet::new(),
        }
    }
    pub fn current(&self) -> Option<&Space> {
        self.items.get(&self.group)
    }
    fn save(&mut self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.items).map_err(|error| error.to_string())?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err("抓包工作区超过 4 MiB".into());
        }
        recho_core::native::write_local_file(&self.path, &bytes)
    }
    pub fn persist(&mut self, ctx: &egui::Context, flush: bool) {
        if self.saved == self.items || self.error.is_some() || self.group.is_empty() {
            return;
        }
        let due = *self
            .save_at
            .get_or_insert_with(|| Instant::now() + Duration::from_millis(400));
        if flush || due <= Instant::now() {
            match self.save() {
                Ok(()) => self.saved.clone_from(&self.items),
                Err(error) => self.error = Some(format!("保存抓包工作区失败：{error}")),
            }
            self.save_at = None;
        } else {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
    }
}

impl Recho {
    pub(super) fn remember_capture(&mut self) {
        if self.history_scope.is_some() || self.spaces.group.is_empty() {
            return;
        }
        let Some(space) = self.spaces.items.get_mut(&self.spaces.group) else {
            return;
        };
        space.application.clone_from(&self.app_filter);
        space.host.clone_from(&self.host_filter);
        space.protocol.clone_from(&self.quick_filters.protocol);
        space.version.clone_from(&self.quick_filters.version);
        space
            .content_type
            .clone_from(&self.quick_filters.content_type);
        space.status = self.quick_filters.status;
        space.sort = self.sort_column;
        space.descending = !self.ascending;
        space.selection = self
            .selection
            .iter()
            .filter(|id| {
                self.capture_positions
                    .get(*id)
                    .is_some_and(|&index| !self.rows[index].incognito)
            })
            .cloned()
            .collect();
        space.detail = self
            .selected
            .as_ref()
            .filter(|id| space.selection.contains(*id))
            .cloned();
    }

    pub(super) fn open_capture_space(&mut self, group: String) {
        if self.spaces.group == group {
            return;
        }
        self.remember_capture();
        if let Some(closed) = self.spaces.closing_group.take() {
            self.discard_closed_space(closed);
        }
        self.spaces.group = group;
        self.capture_positions.clear();
        self.rows.clear();
        self.visible.clear();
        self.spaces.match_job = None;
        self.spaces.match_update = MatchUpdate::Idle;
        self.spaces.matches = None;
        self.spaces.marked.clear();
        self.highlight_editor = None;
        let group = self.spaces.group.clone();
        let state = self
            .spaces
            .items
            .entry(group.clone())
            .or_insert_with(|| Space {
                name: if group == "default" {
                    "调试".into()
                } else {
                    "调试会话".into()
                },
                ..Space::default()
            })
            .clone();
        self.app_filter = state.application;
        self.host_filter = state.host;
        (self.quick_filters.protocol, self.quick_filters.version) = match state.protocol.as_str() {
            "HTTP1" | "HTTP2" | "HTTP3" => (String::new(), state.protocol),
            _ => (state.protocol, state.version),
        };
        self.quick_filters.content_type = state.content_type;
        self.quick_filters.status = state.status;
        self.sort_column = state.sort;
        self.ascending = !state.descending;
        self.spaces.filter_draft = state.conditions;
        self.spaces.filter_error = self.spaces.filter_draft.validate().err();
        if self.history_scope.is_none() {
            self.select(None);
            self.selection = state.selection;
            self.select_detail(state.detail);
        }
    }

    pub(super) fn rebuild_capture_rows(&mut self, changed: Option<BTreeSet<String>>) {
        if let Some(changed) = changed {
            self.spaces.match_update.changed(changed);
            self.submit_capture_match();
            self.refilter();
        } else {
            self.evaluate_conditions();
        }
        if self.history_scope.is_none() {
            self.selection
                .retain(|id| self.capture_positions.contains_key(id));
            if self
                .selected
                .as_ref()
                .is_some_and(|id| !self.selection.contains(id))
            {
                self.select_detail(self.selection.iter().next().cloned());
            }
        }
    }

    pub(super) fn evaluate_conditions(&mut self) {
        self.spaces.match_job = None;
        self.spaces.match_update = MatchUpdate::All;
        self.submit_capture_match();
        self.refilter();
    }

    fn submit_capture_match(&mut self) {
        let Some(space) = self.spaces.items.get(&self.spaces.group) else {
            return;
        };
        let filtering = space.conditions.active();
        let highlighting = space.highlights.active();
        if !highlighting {
            self.spaces.marked.clear();
        }
        if !filtering {
            self.spaces.matches = None;
        }
        if !filtering && !highlighting {
            self.spaces.match_update = MatchUpdate::Idle;
        } else if self.spaces.match_job.is_none() {
            let update = std::mem::take(&mut self.spaces.match_update);
            let ids = match &update {
                MatchUpdate::Idle => return,
                MatchUpdate::All => self.rows.iter().map(|row| row.id.clone()).collect(),
                MatchUpdate::Rows(ids) => ids.iter().cloned().collect(),
            };
            match self.worker.filter_captures(
                ids,
                space.conditions.clone(),
                space.highlights.clone(),
                space.highlight_color().into(),
            ) {
                Ok(reply) => self.spaces.match_job = Some((reply, update)),
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub(super) fn activate_capture(&mut self, group: String) {
        if self.spaces.settings.is_some()
            || self.spaces.closing_group.is_some()
            || group == self.spaces.group
        {
            return;
        }
        let expected = &self.spaces.group;
        match self.worker.request(
            "PATCH",
            "/settings",
            serde_json::json!({
                "captureGroup": group, "_expected": {"captureGroup": expected}
            }),
        ) {
            Ok(reply) => self.spaces.settings = Some(reply),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn new_capture_space(&mut self) {
        if self.spaces.settings.is_some() || self.spaces.closing_group.is_some() {
            return;
        }
        if self.spaces.items.len() >= 32 {
            self.error = Some("最多可保留 32 个调试标签".into());
            return;
        }
        let group = uuid::Uuid::new_v4().to_string();
        let name = format!("调试 {}", self.spaces.items.len() + 1);
        self.spaces.items.insert(
            group.clone(),
            Space {
                name,
                ..Space::default()
            },
        );
        self.activate_capture(group);
    }

    pub(super) fn close_capture_space(&mut self, group: &str) {
        if group == "default"
            || group.is_empty()
            || self.spaces.settings.is_some()
            || self.spaces.closing_group.is_some()
        {
            return;
        }
        if group == self.spaces.group {
            self.activate_capture("default".into());
            if self.spaces.settings.is_some() {
                self.spaces.closing_group = Some(group.into());
            }
        } else {
            self.discard_closed_space(group.into());
        }
    }

    fn discard_closed_space(&mut self, group: String) {
        self.send(crate::Command::DiscardCaptures {
            group,
            ids: None,
            close: true,
        });
    }

    pub(super) fn clear_capture_space(&mut self) {
        if self.ready && !self.spaces.group.is_empty() {
            self.send(crate::Command::DiscardCaptures {
                group: self.spaces.group.clone(),
                ids: None,
                close: false,
            });
        }
    }

    pub(super) fn hide_selection(&mut self) {
        if !self.selection.is_empty() {
            self.send(crate::Command::DiscardCaptures {
                group: self.spaces.group.clone(),
                ids: Some(self.selection.iter().cloned().collect()),
                close: false,
            });
        }
    }

    pub(super) fn can_archive_capture_space(&self) -> bool {
        self.ready
            && !self.spaces.incognito
            && self.spaces.settings.is_none()
            && self.rows.iter().any(|row| !row.incognito)
    }

    pub(super) fn archive_capture_space(&mut self) {
        if self.can_archive_capture_space() {
            self.send(crate::Command::ArchiveCaptures(self.spaces.group.clone()));
        }
    }

    pub(super) fn poll_capture_spaces(&mut self) {
        use tokio::sync::oneshot::error::TryRecvError;
        if let Some((job, _)) = &mut self.spaces.match_job {
            match job.try_recv() {
                Ok(Ok(matches)) => {
                    let (_, update) = self.spaces.match_job.take().unwrap();
                    update.apply(&mut self.spaces, matches);
                    self.refilter();
                }
                Ok(Err(error)) => {
                    self.spaces.match_job = None;
                    self.error = Some(error);
                }
                Err(TryRecvError::Empty) => {}
                Err(error) => {
                    self.spaces.match_job = None;
                    self.error = Some(error.to_string());
                }
            }
        }
        self.submit_capture_match();
        if let Some(reply) = &mut self.spaces.settings {
            match reply.try_recv() {
                Ok(result) => {
                    self.spaces.settings = None;
                    if let Err(error) = result {
                        self.spaces.closing_group = None;
                        self.error = Some(error);
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(error) => {
                    self.spaces.settings = None;
                    self.spaces.closing_group = None;
                    self.error = Some(error.to_string());
                }
            }
        }
    }
}
