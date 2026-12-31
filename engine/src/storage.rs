use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, functions::FunctionFlags, params, types::ValueRef};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use crate::wire::{Capture, Headers, Result};

#[path = "capture_codec.rs"]
mod capture_codec;
#[path = "capture_persistence.rs"]
mod capture_persistence;
#[path = "capture_query.rs"]
pub(crate) mod capture_query;
#[path = "desktop_history.rs"]
pub(crate) mod desktop_history;
#[path = "network_query.rs"]
pub(crate) mod network_query;
#[path = "semantic_diff.rs"]
pub(crate) mod semantic_diff;
#[path = "test_sessions.rs"]
mod test_sessions;
pub(crate) use capture_persistence::MAX_RECORDS as MAX_PENDING_CAPTURE_RECORDS;
use capture_persistence::PendingCaptures;

pub(crate) const HISTORY_DATABASE: &str = "capture-history.sqlite";
const HISTORY_BODIES: &str = "capture-bodies";
const CAPTURE_BODY_PHASES: [&str; 4] = [
    "request",
    "response",
    "original-request",
    "original-response",
];
const CAPTURE_DETAIL_JOIN: &str =
    "LEFT JOIN capture_details ON capture_details.session_id = sessions.id";
const CAPTURE_DOCUMENT: &str = "capture_document(sessions.document, capture_details.previews, capture_details.codec, capture_details.original_len)";

fn restore_capture_document(
    context: &rusqlite::functions::Context<'_>,
) -> rusqlite::Result<String> {
    let document: String = context.get(0)?;
    if matches!(context.get_raw(1), ValueRef::Null) {
        return Ok(document);
    }
    let bytes = capture_codec::unpack(
        context.get(2)?,
        context.get(1)?,
        context.get(3)?,
        capture_persistence::MAX_SUMMARY_BYTES,
    )
    .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))?;
    let mut session: Session = serde_json::from_str(&document)
        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))?;
    (
        session.request_body,
        session.response_body,
        session.original_request.body_preview,
        session.original_response.body_preview,
    ) = serde_json::from_slice(&bytes)
        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))?;
    serde_json::to_string(&session)
        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
}

pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
pub(super) fn retention_cutoff(days: u32) -> Option<String> {
    if days == 0 {
        return None;
    }
    Utc::now()
        .checked_sub_days(chrono::Days::new(u64::from(days)))
        .map(|cutoff| cutoff.to_rfc3339_opts(SecondsFormat::Millis, true))
}
pub fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    #[cfg(windows)]
    private_windows_path(path)?;
    Ok(())
}
pub fn private_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    #[cfg(windows)]
    private_windows_path(path)?;
    Ok(())
}

#[cfg(windows)]
fn private_windows_path(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SE_FILE_OBJECT,
                SetNamedSecurityInfoW,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
            PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };
    // Owner Rights follows the file's owner; inherited ACLs cannot expose tokens or CA keys.
    let sddl: Vec<u16> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)\0"
        .encode_utf16()
        .collect();
    let mut name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut descriptor = std::ptr::null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut acl = std::ptr::null_mut();
        let mut present = 0;
        let mut defaulted = 0;
        let result =
            if GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) == 0 {
                Err(std::io::Error::last_os_error())
            } else {
                let status = SetNamedSecurityInfoW(
                    name.as_mut_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    acl,
                    std::ptr::null_mut(),
                );
                if status == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::from_raw_os_error(status as i32))
                }
            };
        LocalFree(descriptor);
        result?;
    }
    Ok(())
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let temporary = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        private_file(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OriginalMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_encoding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_complete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_notice: Option<String>,
    #[serde(skip)]
    pub receiving: Option<usize>,
}

impl OriginalMessage {
    fn is_empty(&self) -> bool {
        self.start_line.is_none()
            && self.headers.is_none()
            && self.body_preview.is_none()
            && self.body_complete.is_none()
    }

    pub(crate) fn size(&self) -> usize {
        [
            &self.start_line,
            &self.headers,
            &self.body_preview,
            &self.body_encoding,
        ]
        .into_iter()
        .flatten()
        .map(String::len)
        .sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseFrameTiming {
    /// Exclusive end offset in the identity-coded response body.
    pub end: usize,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub source: String,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub request_headers: String,
    pub response_headers: String,
    pub request_body: String,
    pub response_body: String,
    #[serde(default, skip_serializing_if = "OriginalMessage::is_empty")]
    pub(crate) original_request: OriginalMessage,
    #[serde(default, skip_serializing_if = "OriginalMessage::is_empty")]
    pub(crate) original_response: OriginalMessage,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_finished_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_started_at: Option<String>,
    /// First non-empty streamed body chunk observed by capture, measured from Recording start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_first_byte_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub response_frame_timings: Vec<ResponseFrameTiming>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub response_frame_timings_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_finished_at: Option<String>,
    pub duration: u64,
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_warning: Option<String>,
    pub tls: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_decrypted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<crate::application::Application>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) application_hint: Option<String>,
    #[serde(default, rename = "serverIP", skip_serializing_if = "Option::is_none")]
    pub server_ip: Option<String>,
    #[serde(default, rename = "clientIP", skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub har_creator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub har_sizes: Option<[Option<usize>; 3]>,
    #[serde(skip)]
    pub(crate) pending: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interceptors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_sources: Vec<crate::text_rules::Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_changes: Vec<crate::rules::RuleChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matched_rules: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grpc_messages: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub request_trailers: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub response_trailers: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_response_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub websocket_frames: Vec<crate::websocket::Frame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub script_logs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub protocol: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub capture_group: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incognito: bool,
    #[serde(skip)]
    pub(crate) auto_save: bool,
    #[serde(skip)]
    pub(crate) test_session_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body_complete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_body_complete: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub capture_list_matches: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_list_filter_error: Option<String>,
}

impl Session {
    pub(crate) fn application_label(&self) -> Option<&str> {
        self.application
            .as_ref()
            .map(|app| app.name.as_str())
            .or_else(|| {
                if self.source == "proxy" {
                    self.application_hint.as_deref().or_else(|| {
                        crate::application::infer_client(
                            self.original_request
                                .headers
                                .as_deref()
                                .unwrap_or(&self.request_headers),
                        )
                    })
                } else {
                    None
                }
            })
    }

    fn body_complete_mut(&mut self, index: usize) -> &mut Option<bool> {
        match index {
            0 => &mut self.request_body_complete,
            1 => &mut self.response_body_complete,
            2 => &mut self.original_request.body_complete,
            _ => &mut self.original_response.body_complete,
        }
    }
}

pub struct History {
    db: Connection,
    pub sessions: Vec<Session>,
    epoch: Uuid,
    pub revision: u64,
    pub(crate) history_expiration_revision: u64,
    session_revisions: BTreeMap<String, u64>,
    live_ids: BTreeMap<String, (String, u64)>,
    pub(crate) capture_evictions: BTreeMap<String, usize>,
    next_live_ids: BTreeMap<String, u64>,
    inflight_captures: BTreeSet<String>,
    original_reads: BTreeMap<String, tokio::sync::oneshot::Sender<()>>,
    protected_live_ids: BTreeSet<String>,
    pub capture_list_filters: crate::capture_filters::Filters,
    limit: usize,
    pub error: Option<String>,
    pub(crate) directory: PathBuf,
    incognito: bool,
    auto_save_captures: bool,
    live_capture_limit: usize,
    capture_archive_interval_secs: u64,
    capture_group: String,
    retention_days: u32,
    history_storage_mib: u32,
    full_limit: usize,
    volatile_bodies: BTreeMap<(String, String), Arc<[u8]>>,
    volatile_body_bytes: usize,
    desktop_updates: Option<desktop_history::CaptureUpdates>,
    pending_captures: Option<PendingCaptures>,
    test_sessions: test_sessions::TestSessions,
    report_server: crate::settings::ReportServer,
    report_since: String,
    reports: VecDeque<String>,
    pub(crate) report_ready: Arc<tokio::sync::Notify>,
    report_cancel: tokio_util::sync::CancellationToken,
    pub(crate) live_details: crate::native::LiveDetails,
    // Drop the temporary directory after both SQLite connections have closed.
    pub(crate) temporary: Option<tempfile::TempDir>,
}
impl History {
    pub fn open(directory: &Path, limit: usize) -> Result<Self> {
        private_dir(directory)?;
        let path = directory.join(HISTORY_DATABASE);
        let db = Connection::open(&path)?;
        private_file(&path)?;
        db.execute_batch(
            "PRAGMA auto_vacuum=INCREMENTAL;
             PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                started_at TEXT NOT NULL,
                document TEXT NOT NULL,
                archived INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS sessions_started_at ON sessions(started_at DESC);",
        )?;
        Self::initialize_history_ids(&db)?;
        test_sessions::initialize(&db)?;
        network_query::initialize(&db)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS capture_bodies (
                session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                phase TEXT NOT NULL,
                body BLOB NOT NULL,
                codec INTEGER NOT NULL,
                original_len INTEGER NOT NULL,
                PRIMARY KEY(session_id, phase)
             );
             CREATE TABLE IF NOT EXISTS capture_details (
                session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
                summary TEXT NOT NULL,
                previews BLOB NOT NULL,
                codec INTEGER NOT NULL,
                original_len INTEGER NOT NULL
             );",
        )?;
        db.create_scalar_function(
            "capture_document",
            4,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            restore_capture_document,
        )?;
        let history = Self {
            db,
            sessions: vec![],
            epoch: Uuid::new_v4(),
            revision: 0,
            history_expiration_revision: 0,
            session_revisions: BTreeMap::new(),
            live_ids: BTreeMap::new(),
            capture_evictions: BTreeMap::new(),
            next_live_ids: BTreeMap::new(),
            inflight_captures: BTreeSet::new(),
            original_reads: BTreeMap::new(),
            protected_live_ids: BTreeSet::new(),
            capture_list_filters: crate::capture_filters::Filters::load(directory)?,
            limit,
            error: None,
            directory: directory.to_path_buf(),
            incognito: false,
            auto_save_captures: false,
            live_capture_limit: 1500,
            capture_archive_interval_secs: 10,
            capture_group: "default".into(),
            retention_days: 0,
            history_storage_mib: crate::settings::Settings::default().history_storage_mib,
            full_limit: 16 * 1024 * 1024,
            volatile_bodies: BTreeMap::new(),
            volatile_body_bytes: 0,
            desktop_updates: None,
            pending_captures: None,
            test_sessions: Default::default(),
            report_server: Default::default(),
            report_since: String::new(),
            reports: VecDeque::new(),
            report_ready: Arc::new(tokio::sync::Notify::new()),
            report_cancel: tokio_util::sync::CancellationToken::new(),
            live_details: Default::default(),
            temporary: None,
        };
        private_dir(&directory.join(HISTORY_BODIES))?;
        // The live buffer belongs to this engine run. Saved records remain
        // available through page/search/get, without replaying them as live.
        Ok(history)
    }
    #[cfg(test)]
    pub fn page(&self, offset: usize, limit: usize) -> Result<Vec<Session>> {
        self.search(offset, limit, "")
    }
    pub fn search(&self, offset: usize, limit: usize, query: &str) -> Result<Vec<Session>> {
        self.map_search(offset, limit, query, None, |mut session| {
            session.rule_sources.clear();
            session
        })
    }
    pub fn map_search<T>(
        &self,
        offset: usize,
        limit: usize,
        query: &str,
        group: Option<&str>,
        mut project: impl FnMut(Session) -> T,
    ) -> Result<Vec<T>> {
        // shortcut: substring search scans saved previews; use an FTS index if large histories stall capture.
        let mut statement = self.db.prepare(&format!(
            "SELECT {CAPTURE_DOCUMENT} FROM sessions {CAPTURE_DETAIL_JOIN}
             WHERE (?1 = '' OR instr(lower({CAPTURE_DOCUMENT}), lower(?1)) > 0)
               AND (?4 IS NULL OR COALESCE(NULLIF(json_extract(sessions.document, '$.captureGroup'), ''), 'default') = ?4)
             ORDER BY started_at DESC, sessions.rowid DESC LIMIT ?2 OFFSET ?3",
        ))?;
        let mut rows = statement.query(params![query, limit as i64, offset as i64, group])?;
        let mut result = Vec::with_capacity(limit);
        while let Some(row) = rows.next()? {
            let document = row.get_ref(0)?.as_str().map_err(crate::wire::Error::bad)?;
            result.push(project(serde_json::from_str(document)?));
        }
        Ok(result)
    }
    pub fn insert(&mut self, session: &Session) {
        self.trim_live_record_pressure();
        if let Some(pending) = &mut self.pending_captures
            && pending
                .stage(&mut session.clone(), [None; 4], false)
                .is_err()
        {
            self.error = Some("抓包缓存已满，部分新记录未进入实时列表".into());
            return;
        }
        if self.pending_captures.is_none()
            && let Err(error) = self.prune()
        {
            self.error = Some(format!("Cannot apply retention policy: {error}"));
        }
        self.revision += 1;
        self.session_revisions
            .insert(session.id.clone(), self.revision);
        self.assign_live_id(&session.id, &session.capture_group);
        self.sessions.insert(0, session.clone());
        if self.desktop_updates.is_some() {
            // Live records remain searchable after leaving the preview cache.
            self.sessions.truncate(self.limit);
        } else {
            for removed in self.sessions.drain(self.limit.min(self.sessions.len())..) {
                self.session_revisions.remove(&removed.id);
                self.original_reads.remove(&removed.id);
                self.live_ids.remove(&removed.id);
            }
        }
        if session.incognito {
            self.publish_capture(session);
            return;
        }
        if self.pending_captures.is_some() {
            self.publish_capture(session);
            return;
        }
        if let Err(error) = self.db.execute(
            "INSERT INTO sessions(id, started_at, document) VALUES (?, ?, ?)",
            params![
                session.id,
                session.started_at,
                serde_json::to_string(session).unwrap()
            ],
        ) {
            self.error = Some(format!("Cannot save request history: {error}"));
        } else {
            self.publish_capture(session);
        }
    }
    pub fn save(&mut self, session: &Session) {
        self.save_update(session, false);
    }
    fn save_update(&mut self, session: &Session, preview_only: bool) {
        if self.pending_captures.is_some() {
            self.save_desktop(&mut session.clone(), [None; 4], preview_only);
            return;
        }
        if let Some(item) = self.sessions.iter_mut().find(|s| s.id == session.id) {
            *item = session.clone();
            self.revision += 1;
            self.session_revisions
                .insert(session.id.clone(), self.revision);
        }
        if session.incognito {
            if self.session_revisions.contains_key(&session.id) {
                self.publish_capture(session);
            }
            return;
        }
        if let Err(error) = self.db.execute(
            "UPDATE sessions SET document = ? WHERE id = ?",
            params![serde_json::to_string(session).unwrap(), session.id],
        ) {
            self.error = Some(format!("Cannot save request history: {error}"));
        } else if self.desktop_updates.is_some() {
            match self.is_archived(&session.id) {
                Ok(Some(false)) => self.publish_capture(session),
                Ok(_) => {}
                Err(error) => self.error = Some(format!("Cannot read capture status: {error}")),
            }
        }
    }
    pub fn clear_live(&mut self) {
        if self.desktop_updates.is_some() {
            self.discard_captures(None, None);
            return;
        }
        self.live_ids.clear();
        self.next_live_ids.clear();
        self.original_reads.clear();
        self.inflight_captures.clear();
        self.protected_live_ids.clear();
        self.sessions.clear();
        self.revision += 1;
        self.session_revisions.clear();
        self.volatile_bodies.clear();
        self.volatile_body_bytes = 0;
        self.live_details.clear();
        self.reset_capture_updates();
    }
    pub fn clear_group(&mut self, group: &str) {
        if self.desktop_updates.is_some() {
            self.discard_captures(Some(group), None);
            return;
        }
        self.sessions.retain(|session| {
            let remove = session.capture_group == group
                || (group == "default" && session.capture_group.is_empty());
            if remove {
                self.live_details.remove(&session.id);
                self.session_revisions.remove(&session.id);
                self.original_reads.remove(&session.id);
                self.live_ids.remove(&session.id);
            }
            !remove
        });
        Self::retain_volatile_bodies(
            &mut self.volatile_bodies,
            &mut self.volatile_body_bytes,
            |id| self.session_revisions.contains_key(id),
        );
        self.revision += 1;
        self.reset_capture_updates();
    }
    pub(crate) fn discard_captures(
        &mut self,
        group: Option<&str>,
        ids: Option<&[String]>,
    ) -> usize {
        let removed: Vec<_> = self
            .live_ids
            .iter()
            .filter(|(id, (current, _))| {
                group.is_none_or(|group| current == group) && ids.is_none_or(|ids| ids.contains(id))
            })
            .map(|(id, _)| id.clone())
            .collect();
        let count = removed.len();
        if count > 0 {
            if let Some(pending) = &mut self.pending_captures {
                pending.invalidate_writes();
            }
            self.forget_captures(removed);
        }
        if ids.is_none() {
            if let Some(group) = group {
                self.capture_evictions.remove(group);
                self.restart_live_ids(group);
            } else {
                self.capture_evictions.clear();
                self.next_live_ids.clear();
            }
        }
        count
    }
    pub fn import_records(
        &mut self,
        items: Vec<(Session, Option<Vec<u8>>, Option<Vec<u8>>)>,
    ) -> Result<()> {
        let mut written = Vec::new();
        let result = (|| -> Result<()> {
            for (row, request, response) in &items {
                for (phase, body) in [("request", request), ("response", response)] {
                    if let Some(body) = body {
                        let path = self.body_path(&row.id, phase);
                        atomic_write(&path, body)?;
                        written.push(path);
                    }
                }
            }
            let txn = self.db.transaction()?;
            for (row, _, _) in &items {
                txn.execute(
                    "INSERT INTO sessions(id, started_at, document) VALUES (?, ?, ?)",
                    params![row.id, row.started_at, serde_json::to_string(row)?],
                )?;
            }
            txn.commit()?;
            Ok(())
        })();
        if result.is_err() {
            for path in written {
                let _ = fs::remove_file(path);
            }
        } else if self.desktop_updates.is_some() {
            for (session, _, _) in &items {
                self.revision += 1;
                self.session_revisions
                    .insert(session.id.clone(), self.revision);
                self.assign_live_id(&session.id, &session.capture_group);
            }
            self.reset_capture_updates();
        }
        result
    }
    pub fn clear(&mut self) -> Result<()> {
        if let Some(pending) = &mut self.pending_captures {
            pending.invalidate_writes();
        }
        self.db.execute_batch("DELETE FROM sessions; PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        if let Some(pending) = &mut self.pending_captures {
            pending.clear();
        }
        self.live_details.clear();
        self.sessions.clear();
        self.revision += 1;
        self.session_revisions.clear();
        self.live_ids.clear();
        self.next_live_ids.clear();
        self.capture_evictions.clear();
        self.original_reads.clear();
        self.inflight_captures.clear();
        self.protected_live_ids.clear();
        self.volatile_bodies.clear();
        self.volatile_body_bytes = 0;
        self.reset_capture_updates();
        for entry in fs::read_dir(self.directory.join(HISTORY_BODIES))? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                fs::remove_file(entry.path())?;
            }
        }
        self.error = None;
        Ok(())
    }
    pub fn configure(
        &mut self,
        settings: &crate::settings::Settings,
        full_limit: usize,
    ) -> Result<()> {
        let entering_incognito = settings.incognito && !self.incognito;
        self.incognito = settings.incognito;
        self.auto_save_captures = settings.auto_save_captures;
        self.live_capture_limit = settings.live_capture_limit;
        self.capture_archive_interval_secs = settings.capture_archive_interval_secs;
        self.capture_group = settings.capture_group.clone();
        self.retention_days = settings.retention_days;
        self.history_storage_mib = settings.history_storage_mib;
        self.full_limit = full_limit;
        let changed_report = self.report_server != settings.report_server;
        if changed_report {
            self.report_server = settings.report_server.clone();
            self.report_since = now();
        }
        if changed_report || entering_incognito {
            self.reports.clear();
            self.report_cancel.cancel();
            self.report_cancel = tokio_util::sync::CancellationToken::new();
        }
        if self.pending_captures.is_none() {
            self.prune()
        } else {
            Ok(())
        }
    }
    pub fn cursor(&self) -> String {
        format!("{}:{}", self.epoch, self.revision)
    }

    fn enqueue_reports(&mut self, sessions: Vec<&Session>) {
        if self.incognito || !self.report_server.enabled {
            return;
        }
        let pattern = self.report_server.host_pattern.to_ascii_lowercase();
        for session in sessions {
            if session.incognito
                || session.pending
                || session.test_session_only
                || session.source != "proxy"
                || session.method == "CONNECT"
                || session.started_at <= self.report_since
            {
                continue;
            }
            let matches = url::Url::parse(&session.url)
                .ok()
                .and_then(|url| {
                    url.host_str()
                        .map(|host| crate::rules::wildcard(&pattern, &host.to_ascii_lowercase()))
                })
                .unwrap_or(false);
            if !matches {
                continue;
            }
            if self.reports.len() == 1000 {
                self.error = Some("报告队列已满，新增报告未发送".into());
                break;
            }
            self.reports.push_back(session.id.clone());
            self.report_ready.notify_one();
        }
    }

    pub(crate) fn next_report(
        &mut self,
    ) -> Result<Option<(String, Vec<u8>, tokio_util::sync::CancellationToken)>> {
        let before = retention_cutoff(self.retention_days);
        while let Some(id) = self.reports.pop_front() {
            let exists: bool = self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 AND (?2 IS NULL OR started_at >= ?2))",
                params![&id, &before],
                |row| row.get(0),
            )?;
            if exists {
                let bytes = crate::native::har_bytes(
                    self,
                    &[id],
                    self.full_limit,
                    self.report_server.include_bodies,
                )?;
                return Ok(Some((
                    self.report_server.endpoint.clone(),
                    bytes,
                    self.report_cancel.clone(),
                )));
            }
        }
        Ok(None)
    }
    pub fn cursor_revision(&self, cursor: &str) -> Option<u64> {
        let (epoch, revision) = cursor.split_once(':')?;
        let revision = revision.parse::<u64>().ok()?;
        (Uuid::parse_str(epoch).ok()? == self.epoch && revision <= self.revision)
            .then_some(revision)
    }
    pub fn sessions_since(&self, revision: u64) -> Vec<&Session> {
        self.sessions
            .iter()
            .filter(|s| self.session_revisions.get(&s.id).copied().unwrap_or(0) > revision)
            .collect()
    }
    pub fn prune(&mut self) -> Result<()> {
        let Some(before) = retention_cutoff(self.retention_days) else {
            return Ok(());
        };
        let ids = {
            let mut statement = self
                .db
                .prepare("SELECT id FROM sessions WHERE started_at < ?")?;
            statement
                .query_map([&before], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for id in ids {
            self.delete(&id)?;
        }
        Ok(())
    }
    pub fn delete(&mut self, id: &str) -> Result<()> {
        if let Some(pending) = &mut self.pending_captures {
            pending.invalidate_writes();
        }
        Self::remove_body_files(&self.directory, id)?;
        self.db.execute("DELETE FROM sessions WHERE id=?", [id])?;
        self.forget_captures(vec![id.to_owned()]);
        Ok(())
    }
    fn remove_body_files(directory: &Path, id: &str) -> Result<()> {
        if id.contains('/') || id.contains('\\') {
            return Err(crate::wire::Error::bad("Invalid history ID"));
        }
        for phase in CAPTURE_BODY_PHASES {
            match fs::remove_file(Self::body_file_path(directory, id, phase)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
    fn forget_captures(&mut self, ids: Vec<String>) {
        if !ids.is_empty() {
            self.reset_capture_updates();
        }
        if let Some(pending) = &mut self.pending_captures {
            for id in &ids {
                pending.remove(id);
            }
        }
        self.remove_live_rows(ids);
    }

    fn remove_live_rows(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let removed: std::collections::BTreeSet<_> = ids.into_iter().collect();
        self.sessions.retain(|s| !removed.contains(&s.id));
        self.drop_volatile_bodies(&removed);
        for id in removed {
            self.live_details.remove(&id);
            self.original_reads.remove(&id);
            self.inflight_captures.remove(&id);
            self.protected_live_ids.remove(&id);
            self.session_revisions.remove(&id);
            if let Some((group, _)) = self.live_ids.remove(&id) {
                self.remove_capture_update(id, group);
            }
        }
        self.revision += 1;
    }
    pub fn get(&self, id: &str) -> Result<Option<Session>> {
        if let Some(session) = self.sessions.iter().find(|s| s.id == id) {
            return Ok(Some(session.clone()));
        }
        if let Some(entry) = self
            .pending_captures
            .as_ref()
            .and_then(|pending| pending.entries.get(id))
        {
            return Ok(Some(entry.session.clone()));
        }
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT {CAPTURE_DOCUMENT} FROM sessions {CAPTURE_DETAIL_JOIN} WHERE sessions.id = ?"
        ))?;
        let mut rows = statement.query([id])?;
        rows.next()?
            .map(|row| -> Result<Session> { Ok(serde_json::from_str(&row.get::<_, String>(0)?)?) })
            .transpose()
    }
    fn body_path(&self, id: &str, phase: &str) -> PathBuf {
        Self::body_file_path(&self.directory, id, phase)
    }
    fn body_file_path(directory: &Path, id: &str, phase: &str) -> PathBuf {
        directory
            .join(HISTORY_BODIES)
            .join(format!("{id}-{phase}.bin"))
    }
    pub fn body(&self, id: &str, phase: &str) -> Result<(Vec<u8>, Headers)> {
        if !["request", "response"].contains(&phase) {
            return Err(crate::wire::Error::bad("phase must be request or response"));
        }
        let session = self
            .get(id)?
            .ok_or_else(|| crate::wire::Error::new(404, "History record not found"))?;
        self.session_body(&session, phase == "response")
    }

    pub(super) fn session_body(
        &self,
        session: &Session,
        response: bool,
    ) -> Result<(Vec<u8>, Headers)> {
        let (complete, headers) = if response {
            (session.response_body_complete, &session.response_headers)
        } else {
            (session.request_body_complete, &session.request_headers)
        };
        if complete != Some(true) {
            return Err(crate::wire::Error::new(
                409,
                "A complete body is unavailable for this record",
            ));
        }
        let data = self.body_bytes(&session.id, usize::from(response), session.incognito)?;
        let headers = crate::wire::parse_headers(headers)?;
        Ok((data, headers))
    }

    pub(crate) fn original_body(
        &self,
        session: &Session,
        response: bool,
    ) -> Result<Option<Vec<u8>>> {
        let original = if response {
            &session.original_response
        } else {
            &session.original_request
        };
        (original.body_complete == Some(true))
            .then(|| self.body_bytes(&session.id, 2 + usize::from(response), session.incognito))
            .transpose()
    }

    pub(crate) fn body_size(
        &self,
        session: &Session,
        response: bool,
        original: bool,
    ) -> Result<usize> {
        let index = 2 * usize::from(original) + usize::from(response);
        let phase = CAPTURE_BODY_PHASES[index];
        let id = &session.id;
        if let Some(body) = self
            .pending_captures
            .as_ref()
            .and_then(|pending| pending.entries.get(id))
            .and_then(|entry| entry.bodies[index].as_ref())
        {
            return Ok(body.len());
        }
        if session.incognito {
            return self
                .volatile_bodies
                .get(&(id.clone(), phase.into()))
                .map(|body| body.len())
                .ok_or_else(|| crate::wire::Error::new(404, "Incognito body has expired"));
        }
        if let Some(size) = self
            .db
            .query_row(
                "SELECT original_len FROM capture_bodies WHERE session_id = ?1 AND phase = ?2",
                params![id, phase],
                |row| row.get(0),
            )
            .optional()?
        {
            return Ok(size);
        }
        usize::try_from(fs::metadata(self.body_path(id, phase))?.len())
            .map_err(crate::wire::Error::bad)
    }

    fn body_bytes(&self, id: &str, index: usize, incognito: bool) -> Result<Vec<u8>> {
        let phase = CAPTURE_BODY_PHASES[index];
        if let Some(body) = self
            .pending_captures
            .as_ref()
            .and_then(|pending| pending.entries.get(id))
            .and_then(|entry| entry.bodies[index].as_ref())
        {
            return Ok(body.load()?.into_owned());
        }
        if incognito {
            return self
                .volatile_bodies
                .get(&(id.into(), phase.into()))
                .map(|body| body.to_vec())
                .ok_or_else(|| crate::wire::Error::new(404, "Incognito body has expired"));
        }
        Self::stored_body_bytes(&self.db, &self.directory, id, phase)
    }

    fn stored_body_bytes(
        db: &Connection,
        directory: &Path,
        id: &str,
        phase: &str,
    ) -> Result<Vec<u8>> {
        if let Some((body, codec, original_len)) = db
            .query_row(
                "SELECT body, codec, original_len FROM capture_bodies WHERE session_id = ?1 AND phase = ?2",
                params![id, phase],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
        {
            return Ok(capture_codec::unpack(
                codec,
                body,
                original_len,
                capture_persistence::MAX_BODY_BYTES,
            )?);
        }
        Ok(fs::read(Self::body_file_path(directory, id, phase))?)
    }
    fn archive(&mut self, session: &Session, phase: &str, capture: &Capture) -> Result<bool> {
        // A deleted in-flight record must not resurrect a file when it completes.
        if self.get(&session.id)?.is_none() {
            return Ok(false);
        }
        let complete = capture.length == capture.archive().len();
        if session.incognito {
            let key = (session.id.clone(), phase.into());
            if let Some(old) = self.volatile_bodies.remove(&key) {
                self.volatile_body_bytes -= old.len();
            }
            self.volatile_bodies
                .insert(key, Arc::from(capture.archive()));
            self.volatile_body_bytes += capture.archive().len();
            Self::retain_volatile_bodies(
                &mut self.volatile_bodies,
                &mut self.volatile_body_bytes,
                |id| self.session_revisions.contains_key(id),
            );
        } else {
            atomic_write(&self.body_path(&session.id, phase), capture.archive())?;
        }
        Ok(complete)
    }

    pub(crate) fn begin_original(
        &mut self,
        id: &str,
    ) -> Option<(tokio::sync::oneshot::Receiver<()>, usize)> {
        if !self.live_ids.contains_key(id) {
            return None;
        }
        // Dropping the sender on deletion cancels a read even while the origin is idle.
        if self.original_reads.len() >= 8 {
            self.save_original(
                id,
                None,
                Some("后台采集已满，未捕获原始正文。"),
                &Headers::new(),
            );
            return None;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.original_reads.insert(id.to_owned(), tx);
        self.original_progress(id, 0);
        Some((rx, self.full_limit))
    }

    pub(crate) fn original_progress(&mut self, id: &str, received: usize) {
        if self.desktop_updates.is_none() || !self.original_reads.contains_key(id) {
            return;
        }
        if let Ok(Some(mut session)) = self.get(id) {
            session.original_response.receiving = Some(received);
            self.publish_capture(&session);
        }
    }

    fn save_original(
        &mut self,
        id: &str,
        body: Option<&Capture>,
        notice: Option<&str>,
        headers: &Headers,
    ) {
        if !self.live_ids.contains_key(id) {
            return;
        }
        let mut session = match self.get(id) {
            Ok(Some(session)) => session,
            Ok(None) => return,
            Err(err) => {
                self.error = Some(err.to_string());
                return;
            }
        };
        let original = &mut session.original_response;
        original.receiving = None;
        original.body_complete = Some(false);
        original.body_notice = notice.map(str::to_owned);
        original.body_preview = body.map(|body| body.preview(headers));
        original.body_encoding = headers
            .get("content-encoding")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let complete = body.filter(|_| notice.is_none());
        if self.pending_captures.is_some() {
            self.save_desktop(&mut session, [None, None, None, complete], false);
        } else {
            self.archive_originals(&mut session, [None, complete]);
            self.save(&session);
        }
    }

    pub(crate) fn finish_original(
        &mut self,
        id: &str,
        body: &Capture,
        notice: Option<&str>,
        headers: &Headers,
    ) {
        if self.original_reads.remove(id).is_some() {
            self.save_original(id, Some(body), notice, headers);
        }
    }

    fn archive_originals(&mut self, session: &mut Session, captures: [Option<&Capture>; 2]) {
        for (index, capture) in captures.into_iter().enumerate() {
            if let Some(capture) = capture {
                match self.archive(session, CAPTURE_BODY_PHASES[2 + index], capture) {
                    Ok(complete) => *session.body_complete_mut(2 + index) = Some(complete),
                    Err(error) => {
                        self.error = Some(format!("Cannot archive original body: {error}"))
                    }
                }
            }
        }
    }
    fn drop_volatile_bodies(&mut self, removed: &std::collections::BTreeSet<String>) {
        Self::retain_volatile_bodies(
            &mut self.volatile_bodies,
            &mut self.volatile_body_bytes,
            |id| !removed.contains(id),
        );
    }
    fn retain_volatile_bodies(
        bodies: &mut BTreeMap<(String, String), Arc<[u8]>>,
        total: &mut usize,
        mut keep: impl FnMut(&str) -> bool,
    ) {
        bodies.retain(|(id, _), bytes| {
            let keep = keep(id);
            if !keep {
                *total -= bytes.len();
            }
            keep
        });
    }
    pub fn checkpoint(&self) {
        let _ = self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

const MAX_SSE_TIMING_BYTES: usize = 1024 * 1024;
const MAX_SSE_FRAME_TIMINGS: usize = 256;

#[derive(Default)]
struct SseTiming {
    pending_cr_ms: Option<u64>,
    line_has_content: bool,
    frame_has_content: bool,
}

impl SseTiming {
    fn line_end(&mut self, session: &mut Session, end: usize, elapsed_ms: u64) {
        if !self.line_has_content && self.frame_has_content {
            if session.response_frame_timings.len() == MAX_SSE_FRAME_TIMINGS {
                session.response_frame_timings_truncated = true;
            } else {
                session
                    .response_frame_timings
                    .push(ResponseFrameTiming { end, elapsed_ms });
            }
            self.frame_has_content = false;
        }
        self.line_has_content = false;
    }

    fn observe(&mut self, session: &mut Session, byte: u8, end: usize, elapsed_ms: u64) {
        if let Some(cr_ms) = self.pending_cr_ms.take() {
            if byte == b'\n' {
                self.line_end(session, end, elapsed_ms);
                return;
            }
            self.line_end(session, end - 1, cr_ms);
        }
        match byte {
            b'\r' => self.pending_cr_ms = Some(elapsed_ms),
            b'\n' => self.line_end(session, end, elapsed_ms),
            _ => {
                self.line_has_content = true;
                self.frame_has_content = true;
            }
        }
    }
}

fn is_identity_coding(headers: &Headers) -> bool {
    headers.get("content-encoding").is_none_or(|encoding| {
        encoding.as_str().is_some_and(|value| {
            let value = value.trim();
            value.is_empty() || value.eq_ignore_ascii_case("identity")
        })
    })
}

pub struct Recording {
    pub(crate) display: Option<(Arc<crate::rules::Rules>, Vec<crate::rules::Rule>)>,
    pub session: Session,
    history: Arc<Mutex<History>>,
    began: Instant,
    last_preview: Instant,
    desktop: bool,
    pub request: Capture,
    pub response: Capture,
    sse_timing: Option<SseTiming>,
    original_bodies: [Option<Capture>; 2],
    pub request_headers: Headers,
    pub response_headers: Headers,
    pub receiving_request: bool,
    finished: bool,
    suppressed: bool,
    capture_list_filters: Vec<crate::capture_filters::Filter>,
    filter_body_limit: usize,
}
impl Recording {
    pub fn remember_original(
        &mut self,
        request: bool,
        start_line: Option<String>,
        headers: Option<String>,
        body: Option<(&[u8], &Headers)>,
    ) {
        if self.suppressed {
            return;
        }
        let index = usize::from(!request);
        let original = if request {
            &mut self.session.original_request
        } else {
            &mut self.session.original_response
        };
        if original.start_line.is_none() {
            original.start_line = start_line;
        }
        if original.headers.is_none() {
            original.headers = headers;
        }
        if let Some((bytes, headers)) = body
            && original.body_preview.is_none()
        {
            let mut capture = Capture::with_archive(self.request.limit, self.filter_body_limit);
            capture.add(bytes);
            original.body_preview = Some(capture.preview(headers));
            original.body_complete = None;
            original.body_encoding = headers
                .get("content-encoding")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            self.original_bodies[index] = Some(capture);
        }
    }

    pub fn mark_original_body_unavailable(&mut self, request: bool) {
        if self.suppressed {
            return;
        }
        let original = if request {
            &mut self.session.original_request
        } else {
            &mut self.session.original_response
        };
        if original.body_preview.is_none() {
            original.body_complete = Some(false);
        }
    }

    pub fn rule_logs(&mut self, shared: &mut serde_json::Value) {
        for context in shared
            .as_object_mut()
            .into_iter()
            .flat_map(|v| v.values_mut())
        {
            if let Some(serde_json::Value::String(log)) =
                context.as_object_mut().and_then(|v| v.remove("_console"))
            {
                if !log.is_empty() {
                    self.session.script_logs.push(log);
                }
            }
        }
    }
    pub fn intercepted_by(&mut self, kind: &str) {
        if !self.session.interceptors.iter().any(|v| v == kind) {
            self.session.interceptors.push(kind.into());
        }
    }

    pub fn new_hidden(
        history: Arc<Mutex<History>>,
        source: &str,
        method: &str,
        url: &str,
        headers: Headers,
        preview: usize,
        suppressed: bool,
    ) -> Self {
        Self::new_hidden_for_application(
            history, source, method, url, headers, preview, suppressed, None,
        )
    }
    pub fn new_hidden_for_application(
        history: Arc<Mutex<History>>,
        source: &str,
        method: &str,
        url: &str,
        headers: Headers,
        preview: usize,
        suppressed: bool,
        application: Option<crate::application::Application>,
    ) -> Self {
        let id = Uuid::new_v4().to_string();
        let (
            incognito,
            auto_save,
            test_session_only,
            capture_group,
            full_limit,
            desktop,
            capture_list_filters,
        ) = {
            let mut history = history.lock().unwrap();
            let scoped = !suppressed && history.add_test_session_record(&id);
            (
                history.incognito,
                !history.incognito && (history.auto_save_captures || scoped),
                scoped && !history.auto_save_captures,
                history.capture_group.clone(),
                history.full_limit,
                history.pending_captures.is_some(),
                history
                    .capture_list_filters
                    .items
                    .iter()
                    .filter(|f| f.enabled)
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        };
        let request_headers = crate::wire::header_text(&headers);
        let application_hint = if application.is_none() && source == "proxy" {
            crate::application::infer_client(&request_headers).map(str::to_owned)
        } else {
            None
        };
        let session = Session {
            id,
            source: source.into(),
            method: method.into(),
            url: url.into(),
            status: 0,
            request_headers,
            response_headers: String::new(),
            request_body: String::new(),
            response_body: String::new(),
            original_request: OriginalMessage::default(),
            original_response: OriginalMessage::default(),
            started_at: now(),
            request_finished_at: None,
            response_started_at: None,
            response_first_byte_ms: None,
            response_frame_timings: Vec::new(),
            response_frame_timings_truncated: false,
            response_finished_at: None,
            duration: 0,
            request_bytes: 0,
            response_bytes: 0,
            error: None,
            tls: url.starts_with("https:"),
            certificate_warning: None,
            tls_decrypted: (source == "proxy" && method == "CONNECT").then_some(false),
            application,
            application_hint,
            server_ip: None,
            client_ip: None,
            client_port: None,
            server_port: None,
            connection_id: None,
            stream_id: None,
            proxy: None,
            client_protocol: None,
            har_creator: None,
            har_sizes: None,
            pending: true,
            interceptors: vec![],
            rule_sources: vec![],
            rule_changes: vec![],
            matched_rules: vec![],
            notes: String::new(),
            grpc_messages: vec![],
            request_trailers: String::new(),
            response_trailers: String::new(),
            raw_response_base64: None,
            websocket_frames: vec![],
            script_logs: vec![],
            tests: vec![],
            variables: None,
            protocol: String::new(),
            incognito,
            auto_save,
            test_session_only,
            capture_group,
            request_body_complete: None,
            response_body_complete: None,
            capture_list_matches: capture_list_filters
                .iter()
                .map(|f| (f.id.clone(), false))
                .collect(),
            capture_list_filter_error: None,
        };
        if !suppressed {
            let mut store = history.lock().unwrap();
            store.insert(&session);
            if desktop && store.live_ids.contains_key(&session.id) {
                store.inflight_captures.insert(session.id.clone());
            }
        }
        Self {
            session,
            history,
            display: None,
            began: Instant::now(),
            last_preview: Instant::now(),
            desktop,
            request: Capture::with_archive(preview, full_limit),
            response: Capture::with_archive(preview, full_limit),
            sse_timing: None,
            original_bodies: [None, None],
            request_headers: headers,
            response_headers: Headers::new(),
            receiving_request: false,
            finished: false,
            suppressed,
            capture_list_filters,
            filter_body_limit: full_limit,
        }
    }

    pub fn match_list_filters(&mut self) -> bool {
        let filters = std::mem::take(&mut self.capture_list_filters);
        if filters.is_empty() {
            return false;
        }
        // Match complete archived bytes, never a possibly valid but truncated preview.
        let body = if filters.iter().any(|f| f.url == self.session.url) {
            let decoded = if self.request.length == self.request.archive().len() {
                crate::wire::decoded(
                    self.request.archive(),
                    &self.request_headers,
                    self.filter_body_limit,
                )
            } else {
                Err(crate::wire::Error::bad(
                    "Capture list filter requires the complete request body; archive limit exceeded",
                ))
            };
            match decoded {
                Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
                Err(error) => {
                    self.session.capture_list_filter_error = Some(error.message);
                    None
                }
            }
        } else {
            None
        };
        self.session.capture_list_matches = filters
            .iter()
            .map(|f| (f.id.clone(), f.matches(&self.session.url, body.as_ref())))
            .collect();
        true
    }
    pub(crate) fn enable_sse_timing(&mut self, original_headers: &Headers) {
        if !self.suppressed
            && self
                .response_headers
                .get("content-type")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|mime| {
                    mime.split(';')
                        .next()
                        .unwrap()
                        .trim()
                        .eq_ignore_ascii_case("text/event-stream")
                })
            && is_identity_coding(original_headers)
            && is_identity_coding(&self.response_headers)
        {
            self.sse_timing = Some(SseTiming::default());
        }
    }

    pub(crate) fn observe_response_data(&mut self, bytes: &[u8]) -> bool {
        let offset = self.response.length;
        let elapsed_ms =
            (!bytes.is_empty() && !self.suppressed && (offset == 0 || self.sse_timing.is_some()))
                .then(|| self.began.elapsed().as_millis() as u64);
        self.response.add(bytes);
        let Some(elapsed_ms) = elapsed_ms else {
            return false;
        };
        if offset == 0 {
            self.session.response_first_byte_ms = Some(elapsed_ms);
        }
        let Some(mut timing) = self.sse_timing.take() else {
            return false;
        };
        let had_frames = !self.session.response_frame_timings.is_empty();
        let retained = self.response.archive();
        let end = retained.len().min(MAX_SSE_TIMING_BYTES);
        if let Some(bytes) = retained.get(offset..end) {
            for (index, byte) in bytes.iter().enumerate() {
                timing.observe(&mut self.session, *byte, offset + index + 1, elapsed_ms);
                if self.session.response_frame_timings_truncated {
                    break;
                }
            }
        }
        // shortcut: time the retained first 1 MiB or 256 frames, raise these bounds if long sessions need more samples.
        self.session.response_frame_timings_truncated |= end < self.response.length;
        if !self.session.response_frame_timings_truncated {
            self.sse_timing = Some(timing);
        }
        offset == 0 || !had_frames && !self.session.response_frame_timings.is_empty()
    }

    pub fn replace_response(&mut self, mut response: crate::wire::ResponseData) -> Result<()> {
        let bytes = response
            .binary_body
            .take()
            .unwrap_or_else(|| response.body.take().unwrap_or_default().into_bytes());
        response.headers.remove("content-encoding");
        response.headers.insert(
            "content-length".into(),
            serde_json::json!(bytes.len().to_string()),
        );
        self.response.reset(&bytes);
        self.sse_timing = None;
        self.session.response_frame_timings.clear();
        self.session.response_frame_timings_truncated = false;
        self.response_headers = response.headers;
        self.session.status = response.status;
        self.session.response_headers = crate::wire::header_text(&self.response_headers);
        self.session.response_body = self.response.preview(&self.response_headers);
        self.session.response_bytes = bytes.len();
        if !self.suppressed {
            let mut history = self.history.lock().unwrap();
            let [original_request, original_response] =
                self.original_bodies.each_ref().map(Option::as_ref);
            if self.desktop {
                history.save_desktop(
                    &mut self.session,
                    [
                        None,
                        Some(&self.response),
                        original_request,
                        original_response,
                    ],
                    false,
                );
            } else {
                self.session.response_body_complete =
                    Some(history.archive(&self.session, "response", &self.response)?);
                history.archive_originals(&mut self.session, [original_request, original_response]);
                history.save(&self.session);
            }
        }
        Ok(())
    }
    pub fn publish_preview(&mut self, first_protocol_response: bool) {
        if !self.desktop
            || self.suppressed
            || self.finished
            || (!first_protocol_response
                && self.last_preview.elapsed() < std::time::Duration::from_millis(500))
        {
            return;
        }
        self.last_preview = Instant::now();
        self.session.request_body = self.request.preview(&self.request_headers);
        self.session.response_body = self.response.preview(&self.response_headers);
        self.update_grpc_messages();
        self.publish_stream();
    }

    pub fn publish(&mut self) {
        self.publish_update(false);
    }

    pub fn finish_request(&mut self) {
        self.session.request_finished_at.get_or_insert_with(now);
    }

    pub fn start_response(&mut self) {
        if self.desktop
            && !self.suppressed
            && !self.receiving_request
            && self.request.length == self.request.archive().len()
            && let Some((rules, selected)) = &mut self.display
        {
            let mut requests = Vec::new();
            for rule in selected.iter_mut() {
                if let Some(request) = rule.take_display_request() {
                    requests.push(request);
                }
            }
            if !requests.is_empty() {
                self.history.lock().unwrap().live_details.schedule_display(
                    &self.session,
                    rules.clone(),
                    requests,
                    self.request.archive(),
                    None,
                    self.filter_body_limit,
                );
            }
            selected.retain(|r| r.display_only());
        }
        self.session.response_started_at.get_or_insert_with(now);
    }

    pub fn set_server_address(&mut self, address: std::net::SocketAddr) {
        self.session.server_ip = Some(address.ip().to_string());
        self.session.server_port = Some(address.port());
    }

    pub fn publish_stream(&mut self) {
        self.publish_update(true);
    }

    fn publish_update(&mut self, preview_only: bool) {
        if !self.suppressed {
            self.session.duration = self.began.elapsed().as_millis() as u64;
            self.session.request_bytes = self.request.length;
            self.session.response_bytes = self.response.length;
            self.history
                .lock()
                .unwrap()
                .save_update(&self.session, preview_only);
        }
    }

    fn update_grpc_messages(&mut self) {
        self.session.grpc_messages = crate::grpc::messages(
            self.request.archive(),
            &self.request_headers,
            "request",
            self.request.archive().len().max(1024),
        );
        self.session.grpc_messages.extend(crate::grpc::messages(
            self.response.archive(),
            &self.response_headers,
            "response",
            self.response.archive().len().max(1024),
        ));
    }
    pub fn finish(&mut self, error: Option<String>) -> Session {
        if !self.finished {
            if error.is_none() {
                self.match_list_filters();
                if let Some(mut timing) = self.sse_timing.take()
                    && let Some(cr_ms) = timing.pending_cr_ms.take()
                {
                    timing.line_end(&mut self.session, self.response.length, cr_ms);
                }
            }
            self.finished = true;
            self.session.pending = false;
            if error.is_none() && self.session.status != 0 {
                self.start_response();
                self.session.response_finished_at = Some(now());
            }
            self.session.duration = self.began.elapsed().as_millis() as u64;
            self.session.request_bytes = self.request.length;
            self.session.response_bytes = self.response.length;
            if self.session.method != "CONNECT" {
                self.session.request_body = self.request.preview(&self.request_headers);
                self.session.response_body = self.response.preview(&self.response_headers);
            }
            self.update_grpc_messages();
            self.session.error = error;
            let mut history = self.history.lock().unwrap();
            if self.suppressed {
                return self.session.clone();
            }
            history.inflight_captures.remove(&self.session.id);
            if self.desktop && self.session.method != "CONNECT" {
                if self.receiving_request {
                    self.session.request_body_complete = Some(false);
                }
                if self.session.error.is_some() && self.session.response_body_complete.is_none() {
                    self.session.response_body_complete = Some(false);
                }
            }
            if self.desktop && self.session.method != "CONNECT" {
                let request = (!self.receiving_request).then_some(&self.request);
                let response = self.session.error.is_none().then_some(&self.response);
                let [original_request, original_response] = &self.original_bodies;
                if let Some((rules, selected)) = self.display.take()
                    && !selected.is_empty()
                    && let (Some(req), Some(res)) = (request, response)
                    && req.length == req.archive().len()
                    && res.length == res.archive().len()
                {
                    history.live_details.schedule_display(
                        &self.session,
                        rules,
                        selected,
                        req.archive(),
                        Some(res.archive()),
                        self.filter_body_limit,
                    );
                }
                history.save_desktop(
                    &mut self.session,
                    [
                        request,
                        response,
                        original_request.as_ref(),
                        original_response.as_ref(),
                    ],
                    false,
                );
                return self.session.clone();
            }
            if self.session.method != "CONNECT" {
                if !self.desktop || !self.receiving_request {
                    match history.archive(&self.session, "request", &self.request) {
                        Ok(value) => self.session.request_body_complete = Some(value),
                        Err(error) => {
                            history.error = Some(format!("Cannot archive request body: {error}"))
                        }
                    }
                }
                if !self.desktop || self.session.error.is_none() {
                    match history.archive(&self.session, "response", &self.response) {
                        Ok(value) => self.session.response_body_complete = Some(value),
                        Err(error) => {
                            history.error = Some(format!("Cannot archive response body: {error}"))
                        }
                    }
                }
                history.archive_originals(
                    &mut self.session,
                    self.original_bodies.each_ref().map(Option::as_ref),
                );
            }
            history.save(&self.session);
        }
        self.session.clone()
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        self.finish(Some(
            "Client disconnected before the request completed".into(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sse_timing_is_bounded_and_does_not_scan_encoded_responses() {
        let directory = tempfile::tempdir().unwrap();
        let history = Arc::new(Mutex::new(History::open(directory.path(), 200).unwrap()));
        let capture = || {
            Recording::new_hidden(
                history.clone(),
                "proxy",
                "GET",
                "http://example.test/events",
                Headers::new(),
                64,
                false,
            )
        };
        let mut record = capture();
        let headers = Headers::from([(
            "content-type".into(),
            json!("Text/Event-Stream; charset=utf-8"),
        )]);
        record.response_headers = headers.clone();
        record.enable_sse_timing(&headers);
        let sample = b"data: hello\n\n";
        let body = sample.repeat(MAX_SSE_FRAME_TIMINGS + 1);
        assert!(record.observe_response_data(&body));
        assert!(record.session.response_first_byte_ms.is_some());
        assert_eq!(
            record.session.response_frame_timings.len(),
            MAX_SSE_FRAME_TIMINGS
        );
        assert_eq!(
            record.session.response_frame_timings.last().unwrap().end,
            MAX_SSE_FRAME_TIMINGS * sample.len()
        );
        assert!(record.session.response_frame_timings_truncated);

        let mut encoded = capture();
        encoded.response_headers = headers.clone();
        let mut original = headers;
        original.insert("content-encoding".into(), json!("gzip"));
        encoded.enable_sse_timing(&original);
        assert!(!encoded.observe_response_data(sample));
        assert!(encoded.session.response_first_byte_ms.is_some());
        assert!(encoded.session.response_frame_timings.is_empty());
        assert!(!encoded.session.response_frame_timings_truncated);

        let legacy = serde_json::to_value(Session::default()).unwrap();
        assert!(legacy.get("responseFirstByteMs").is_none());
        assert!(legacy.get("responseFrameTimings").is_none());
        let legacy: Session = serde_json::from_value(legacy).unwrap();
        assert!(
            legacy.response_first_byte_ms.is_none() && legacy.response_frame_timings.is_empty()
        );
    }

    #[test]
    fn rule_sources_survive_reopen_and_stay_in_capture_details() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path(), 200).unwrap();
        let mut session = Session {
            id: "rule-hit".into(),
            started_at: now(),
            ..Default::default()
        };
        history.insert(&session);
        let sources = json!([{"file":"开发", "line":3, "text":"example.test statusCode://201"}]);
        session.rule_sources = serde_json::from_value(sources.clone()).unwrap();
        history.save(&session);
        assert_eq!(
            history.find_capture(&session.id, true).unwrap().unwrap()["ruleSources"],
            sources
        );
        assert!(
            history.search_captures("", true).unwrap()[0]
                .get("ruleSources")
                .is_none()
        );
        drop(history);
        let history = History::open(directory.path(), 200).unwrap();
        assert_eq!(
            json!(history.get(&session.id).unwrap().unwrap())["ruleSources"],
            sources
        );
        assert!(
            json!(history.page(0, 1).unwrap()[0])
                .get("ruleSources")
                .is_none()
        );
    }

    #[test]
    fn capture_list_filters_snapshot_activation_and_match_complete_json_only() {
        const URL: &str = "http://test.api-shoulei-ssl.xunlei.com/flowhub/v1/slots:batchGet?client_id=Xp6vsxz_7IYVw2BB";
        let dir = tempfile::tempdir().unwrap();
        let history = Arc::new(Mutex::new(History::open(dir.path(), 200).unwrap()));
        let record = |url: &str| {
            Recording::new_hidden(
                history.clone(),
                "proxy",
                "POST",
                url,
                Headers::new(),
                8,
                false,
            )
        };
        let mut before = record(URL);
        let filter = history
            .lock()
            .unwrap()
            .capture_list_filters
            .update(
                "POST",
                None,
                json!({"url":URL,"body":{"member":"id","equals":"Activity-Center-anzhuo"}}),
            )
            .unwrap();
        let id = filter["id"].as_str().unwrap();
        before.request.add(br#"{"id":"Activity-Center-anzhuo"}"#);
        assert!(before.finish(None).capture_list_matches.is_empty());
        let mut saved_id = String::new();
        for (url, body, expected) in [
            (URL, r#"{"id":"Activity-Center-anzhuo"}"#, true),
            (
                URL,
                " { \"other\": 1, \"id\": \"Activity-Center-anzhuo\" } ",
                true,
            ),
            (URL, r#"{"id":"activity-center-anzhuo"}"#, false),
            (URL, r#"{"id":1}"#, false),
            (URL, r#"{"id":null}"#, false),
            (URL, r#"{"other":"Activity-Center-anzhuo"}"#, false),
            (URL, r#"[{"id":"Activity-Center-anzhuo"}]"#, false),
            (URL, r#"{"id":"Activity-Center-anzhuo"} garbage"#, false),
            (URL, "not json", false),
            (URL, "", false),
            (
                "https://test.api-shoulei-ssl.xunlei.com/flowhub/v1/slots:batchGet?client_id=Xp6vsxz_7IYVw2BB",
                r#"{"id":"Activity-Center-anzhuo"}"#,
                false,
            ),
            (
                "http://test.api-shoulei-ssl.xunlei.com/flowhub/v1/other?client_id=Xp6vsxz_7IYVw2BB",
                r#"{"id":"Activity-Center-anzhuo"}"#,
                false,
            ),
            (
                "http://test.api-shoulei-ssl.xunlei.com/flowhub/v1/slots:batchGet?client_id=other",
                r#"{"id":"Activity-Center-anzhuo"}"#,
                false,
            ),
        ] {
            let mut current = record(url);
            current.request.add(body.as_bytes());
            let saved = current.finish(None);
            assert_eq!(saved.capture_list_matches[id], expected, "{url} {body}");
            if expected {
                saved_id = saved.id;
            }
        }
        let mut truncated = record(URL);
        truncated.request = Capture::with_archive(8, 31);
        truncated
            .request
            .add(br#"{"id":"Activity-Center-anzhuo"}   invalid"#);
        assert!(!truncated.finish(None).capture_list_matches[id]);
        assert!(truncated.session.capture_list_filter_error.is_some());
        history
            .lock()
            .unwrap()
            .capture_list_filters
            .update("PATCH", Some(id), json!({"enabled":false}))
            .unwrap();
        let mut disabled = record(URL);
        assert!(disabled.finish(None).capture_list_matches.is_empty());
        let reopened = History::open(dir.path(), 200).unwrap();
        assert!(!reopened.capture_list_filters.items[0].enabled);
        assert!(
            reopened
                .get(&saved_id)
                .unwrap()
                .unwrap()
                .capture_list_matches[id]
        );
    }

    #[test]
    fn saved_history_can_be_updated_and_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_DATABASE);
        let mut history = History::open(dir.path(), 200).unwrap();
        assert!(path.is_file());
        let document = json!({"id":"legacy", "source":"composer", "method":"POST", "url":"https://example.test/", "status":201, "requestHeaders":"X-Old: yes", "responseHeaders":"", "requestBody":"旧请求", "responseBody":"旧响应", "startedAt":"2026-11-12T00:00:00.000Z", "duration":10, "requestBytes":9, "responseBytes":9, "error":null, "tls":true});
        history
            .db
            .execute(
                "INSERT INTO sessions(id, started_at, document) VALUES (?, ?, ?)",
                params!["legacy", "2026-11-12T00:00:00.000Z", document.to_string()],
            )
            .unwrap();
        assert_eq!(
            serde_json::to_value(&history.get("legacy").unwrap().unwrap()).unwrap(),
            document
        );
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(history.sessions.is_empty());
        let mut changed = history.get("legacy").unwrap().unwrap();
        assert!(changed.rule_sources.is_empty());
        changed.response_body = "updated".into();
        history.save(&changed);
        assert_eq!(history.page(0, 200).unwrap()[0].response_body, "updated");
        history.clear().unwrap();
        assert!(history.page(0, 200).unwrap().is_empty());
        assert_eq!(
            fs::metadata(dir.path().join(format!("{HISTORY_DATABASE}-wal")))
                .unwrap()
                .len(),
            0
        );
    }
}
