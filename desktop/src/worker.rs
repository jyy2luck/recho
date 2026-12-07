use eframe::egui;
use recho_core::native::{
    CaptureBatch, CaptureMatches, ConditionSet, DesktopEngine, Detail, HistoryDeletePlan,
    HistoryDeletion, HistoryPage, LiveDetails, Phase, QuickFilters, Snapshot,
};
use serde_json::Value;
use std::{
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc, oneshot},
    task::JoinSet,
};

pub type RequestHandle = oneshot::Receiver<Result<Value, String>>;
pub type DetailHandle = oneshot::Receiver<Result<Detail, String>>;
pub type HistoryHandle = oneshot::Receiver<Result<HistoryPage, String>>;
pub type MatchHandle = oneshot::Receiver<Result<CaptureMatches, String>>;
pub type PortHandle = oneshot::Receiver<Result<u16, String>>;
pub type CloseHandle = oneshot::Receiver<Result<(), String>>;

struct DetailLoad {
    id: String,
    phase: Phase,
    reply: oneshot::Sender<Result<Detail, String>>,
}

#[derive(Default)]
struct SelectedDetails {
    pending: Mutex<[Option<DetailLoad>; 2]>,
    changed: Notify,
}
impl SelectedDetails {
    fn replace(&self, id: &str, phase: Phase) -> DetailHandle {
        let (reply, receive) = oneshot::channel();
        self.pending.lock().unwrap()[usize::from(phase == Phase::Response)] = Some(DetailLoad {
            id: id.into(),
            phase,
            reply,
        });
        self.changed.notify_one();
        receive
    }

    fn take(&self) -> [Option<DetailLoad>; 2] {
        std::mem::take(&mut *self.pending.lock().unwrap())
    }
}

struct FilterLoad {
    ids: Vec<String>,
    conditions: ConditionSet,
    highlights: ConditionSet,
    highlight: String,
    reply: oneshot::Sender<Result<CaptureMatches, String>>,
}

#[derive(Default)]
struct CaptureFilter {
    pending: Mutex<Option<FilterLoad>>,
    changed: Notify,
}

#[derive(Clone, Copy)]
pub enum PortChange {
    Suggest(u16),
    Apply(u16),
}

pub enum Command {
    Port(PortChange, oneshot::Sender<Result<u16, String>>),
    Configure {
        running: Option<bool>,
        intercept_tls: Option<bool>,
    },
    ArchiveCaptures(String),
    DiscardCaptures {
        group: String,
        ids: Option<Vec<String>>,
        close: bool,
    },
    PrepareHistoryDelete(HistoryDeletion),
    DeleteHistory(HistoryDeletePlan),
    ImportHar(PathBuf),
    ExportHar(PathBuf, Vec<String>),
    SystemProxy(bool),
    SystemProxyPreferences(crate::platform::ProxyPreferences),
    PrepareClose(oneshot::Sender<Result<(), String>>),
    Request {
        method: String,
        path: String,
        body: Value,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    ArchivedDetail {
        id: String,
        phase: Phase,
        reply: oneshot::Sender<Result<Detail, String>>,
    },
    History {
        offset: usize,
        date: Option<String>,
        conditions: ConditionSet,
        quick: QuickFilters,
        reply: oneshot::Sender<Result<HistoryPage, String>>,
    },
}

#[derive(Default)]
pub struct Inbox {
    pub ready: Option<Result<PathBuf, String>>,
    pub snapshot: Option<Snapshot>,
    pub captures: Option<CaptureBatch>,
    pub closed_captures: Vec<String>,
    pub history_changed: bool,
    pub history_delete_plan: Option<Result<HistoryDeletePlan, String>>,
    pub history_delete_finished: bool,
    pub error: Option<String>,
    pub breakpoints: Option<Value>,
    pub workspace_operations: Option<Value>,
    pub proxy_host: Option<Ipv4Addr>,
    pub system_proxy: Option<(bool, bool)>,
    pub proxy_preferences: Option<crate::platform::ProxyPreferences>,
    pub imported: Option<(String, String, usize)>,
    pub notice: Option<String>,
}
impl Inbox {
    fn captures(&mut self, next: CaptureBatch) {
        if let Some(pending) = &mut self.captures
            && pending.group == next.group
            && !next.replace
        {
            for id in &next.removed {
                pending.rows.remove(id);
            }
            for id in next.rows.keys() {
                pending.removed.remove(id);
            }
            pending.removed.extend(next.removed);
            pending.rows.extend(next.rows);
        } else {
            self.captures = Some(next);
        }
    }
}

pub struct Worker {
    pub inbox: Arc<Mutex<Inbox>>,
    live_details: Arc<OnceLock<LiveDetails>>,
    selected_details: Arc<SelectedDetails>,
    capture_filter: Arc<CaptureFilter>,
    commands: Option<mpsc::Sender<Command>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn start(directory: PathBuf, port: Option<u16>, ctx: egui::Context) -> Self {
        let (tx, mut rx) = mpsc::channel(8);
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let pending = inbox.clone();
        let live_details = Arc::new(OnceLock::new());
        let install_live_details = live_details.clone();
        let selected_details = Arc::new(SelectedDetails::default());
        let details = selected_details.clone();
        let capture_filter = Arc::new(CaptureFilter::default());
        let filter = capture_filter.clone();
        let thread = thread::spawn(move || {
            let publish = |update: &mut dyn FnMut(&mut Inbox)| {
                update(&mut pending.lock().unwrap());
                ctx.request_repaint();
            };
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    publish(&mut |inbox| inbox.ready = Some(Err(error.to_string())));
                    return;
                }
            };
            runtime.block_on(async {
                let mut system_proxy = crate::platform::ProxyOwner::new(&directory);
                let engine = match DesktopEngine::start(directory, port).await {
                    Ok(engine) => engine,
                    Err(error) => {
                        publish(&mut |inbox| inbox.ready = Some(Err(error.clone())));
                        return;
                    }
                };
                let _ = install_live_details.set(engine.live_details());
                if let Err(error) = system_proxy.recover(&engine).await {
                    publish(&mut |inbox| inbox.error = Some(error.clone()));
                }
                let mut proxy_state = (system_proxy.active(), system_proxy.pending());
                let mut proxy_host = engine.proxy_host();
                publish(&mut |inbox| {
                    inbox.proxy_host = Some(proxy_host);
                    inbox.system_proxy = Some(proxy_state);
                    inbox.proxy_preferences = Some(system_proxy.preferences());
                });
                publish(&mut |inbox| inbox.ready = Some(Ok(engine.ca_path())));
                if system_proxy.preferences().auto {
                    let state = engine.status().await;
                    if state.running && let Err(error) = system_proxy.enable_automatically(&engine, state.port).await {
                        publish(&mut |inbox| inbox.error = Some(error.clone()));
                    }
                }
                let mut capture_group = String::new();
                let mut status = None;
                let mut breakpoints = Value::Null;
                let mut workspace_operations = Value::Null;
                let mut requests = JoinSet::new();
                let mut filter_task = JoinSet::new();
                let engine = Arc::new(engine);
                let mut tick = tokio::time::interval(Duration::from_millis(300));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let address_period = Duration::from_secs(5);
                let mut address_tick = tokio::time::interval_at(tokio::time::Instant::now() + address_period, address_period);
                address_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        _ = tick.tick() => {},
                        _ = address_tick.tick() => {
                            let host = engine.proxy_host();
                            if host != proxy_host {
                                proxy_host = host;
                                publish(&mut |inbox| inbox.proxy_host = Some(host));
                            }
                        },
                        _ = requests.join_next(), if !requests.is_empty() => {},
                        _ = filter_task.join_next(), if !filter_task.is_empty() => {
                            ctx.request_repaint();
                        }
                        _ = details.changed.notified() => {
                            for load in details.take().into_iter().flatten() {
                                if !load.reply.is_closed() {
                                    let _ = load.reply.send(engine.detail(&load.id, load.phase));
                                    ctx.request_repaint();
                                }
                            }
                        }
                        _ = filter.changed.notified(), if filter_task.is_empty() => {
                            let pending = filter.pending.lock().unwrap().take();
                            if let Some(load) = pending && !load.reply.is_closed() {
                                let engine = engine.clone();
                                let ctx = ctx.clone();
                                filter_task.spawn_blocking(move || {
                                    let result = engine.filter_captures(
                                        &load.ids, &load.conditions, &load.highlights, &load.highlight,
                                    );
                                    let _ = load.reply.send(result);
                                    ctx.request_repaint();
                                });
                            }
                        }
                        command = rx.recv() => {
                            let Some(command) = command else { break };
                            let result = match command {
                                Command::Configure { running, intercept_tls } => {
                                    if running == Some(false) && system_proxy.pending() {
                                        match system_proxy.restore(&engine).await {
                                            Ok(()) => engine.configure(running, intercept_tls).await,
                                            Err(error) => Err(error),
                                        }
                                    } else {
                                        let was_running = engine.status().await.running;
                                        match engine.configure(running, intercept_tls).await {
                                            Ok(()) if running == Some(true) && !was_running && system_proxy.preferences().auto => {
                                                let port = engine.status().await.port;
                                                system_proxy.enable_automatically(&engine, port).await
                                            }
                                            result => result,
                                        }
                                    }
                                },
                                Command::ArchiveCaptures(group) => engine.archive_captures(&group, None).await.map(|(saved, skipped)| {
                                    publish(&mut |inbox| {
                                        inbox.history_changed |= saved > 0;
                                        inbox.notice = Some(match (saved, skipped) {
                                            (0, 0) => "当前没有可归档的捕获".into(),
                                            (0, skipped) => format!("没有新增归档，已跳过 {skipped} 条"),
                                            (saved, 0) => format!("已归档 {saved} 条，按 F4 查看"),
                                            (saved, skipped) => format!("已归档 {saved} 条，已跳过 {skipped} 条，按 F4 查看"),
                                        });
                                    });
                                }),
                                Command::DiscardCaptures { group, ids, close } => engine.discard_captures(&group, ids.as_deref()).map(|count| {
                                    publish(&mut |inbox| {
                                        if close {
                                            inbox.closed_captures.push(group.clone());
                                        } else {
                                            inbox.notice = Some(if ids.is_none() {
                                                "当前捕获已清空".into()
                                            } else {
                                                format!("已移除 {count} 条捕获记录")
                                            });
                                        }
                                    });
                                }),
                                Command::PrepareHistoryDelete(target) => {
                                    let mut result = Some(engine.prepare_history_delete(target));
                                    publish(&mut |inbox| inbox.history_delete_plan = result.take());
                                    Ok(())
                                }
                                Command::DeleteHistory(plan) => {
                                    let result = engine.delete_history(plan);
                                    publish(&mut |inbox| {
                                        inbox.history_changed = true;
                                        inbox.history_delete_finished = true;
                                        if let Ok(count) = &result {
                                            inbox.notice = Some(format!("已永久删除 {count} 条历史记录"));
                                        }
                                    });
                                    result.map(|_| ())
                                }
                                Command::ImportHar(path) => match engine.import_har(&path) {
                                    Ok((group, count)) => {
                                        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                                        publish(&mut |inbox| inbox.imported = Some((group.clone(), name.clone(), count)));
                                        Ok(())
                                    }
                                    Err(error) => Err(error),
                                },
                                Command::ExportHar(path, ids) => match engine.export_har(&path, &ids) {
                                    Ok(count) => {
                                        publish(&mut |inbox| inbox.notice = Some(format!("已导出 {count} 条 HAR 记录")));
                                        Ok(())
                                    }
                                    Err(error) => Err(error),
                                },
                                Command::Port(change, reply) => {
                                    let result = match change {
                                        PortChange::Suggest(previous) => engine.suggest_proxy_port(previous).await,
                                        PortChange::Apply(port) => {
                                            let enabled = system_proxy.active();
                                            match system_proxy.restore(&engine).await {
                                                Ok(()) => {
                                                    let mut result = engine.set_port(port).await;
                                                    let state = engine.status().await;
                                                    if enabled && state.running {
                                                        result = result.and(system_proxy.set(&engine, true, state.port).await);
                                                    }
                                                    result.map(|()| state.port)
                                                }
                                                Err(error) => Err(error),
                                            }
                                        }
                                    };
                                    let _ = reply.send(result);
                                    ctx.request_repaint();
                                    Ok(())
                                },
                                Command::SystemProxy(enabled) => {
                                    let state = engine.status().await;
                                    if enabled && !state.running {
                                        Err("请先启动调试".into())
                                    } else {
                                        let result = system_proxy.set(&engine, enabled, state.port).await;
                                        publish(&mut |inbox| inbox.proxy_preferences = Some(system_proxy.preferences()));
                                        result
                                    }
                                },
                                Command::SystemProxyPreferences(preferences) => {
                                    let result = system_proxy.set_preferences(&engine, preferences).await;
                                    publish(&mut |inbox| inbox.proxy_preferences = Some(system_proxy.preferences()));
                                    result
                                },
                                Command::PrepareClose(reply) => {
                                    let result = match system_proxy.restore(&engine).await {
                                        Ok(()) => {
                                            requests.shutdown().await;
                                            engine.prepare_close().await.map_err(|error| {
                                                format!("退出前保存抓包失败。再次关闭窗口可重试。{error}")
                                            })
                                        }
                                        Err(error) => Err(format!(
                                            "退出前恢复系统代理失败。请在连接设置中恢复后重试。{error}"
                                        )),
                                    };
                                    proxy_state = (system_proxy.active(), system_proxy.pending());
                                    publish(&mut |inbox| inbox.system_proxy = Some(proxy_state));
                                    let close = result.is_ok();
                                    let _ = reply.send(result);
                                    ctx.request_repaint();
                                    if close {
                                        break;
                                    }
                                    Ok(())
                                },
                                Command::Request { method, path, body, mut reply } => {
                                    if requests.len() >= 8 {
                                        let _ = reply.send(Err("同时运行的操作过多，请稍后重试".into()));
                                        ctx.request_repaint();
                                    } else {
                                        let engine = engine.clone();
                                        let ctx = ctx.clone();
                                        requests.spawn(async move {
                                            tokio::select! {
                                                result = engine.request(&method, &path, body) => {
                                                    let _ = reply.send(result);
                                                    ctx.request_repaint();
                                                },
                                                _ = reply.closed() => {},
                                            }
                                        });
                                    }
                                    Ok(())
                                }
                                Command::ArchivedDetail { id, phase, reply } => {
                                    if !reply.is_closed() {
                                        let _ = reply.send(engine.detail(&id, phase));
                                        ctx.request_repaint();
                                    }
                                    Ok(())
                                }
                                Command::History { offset, date, conditions, quick, reply } => {
                                    if !reply.is_closed() {
                                        let _ = reply.send(engine.filtered_desktop_history_page(date.as_deref(), offset, &conditions, &quick));
                                        ctx.request_repaint();
                                    }
                                    Ok(())
                                }
                            };
                            if let Err(error) = result {
                                pending.lock().unwrap().error = Some(error);
                                ctx.request_repaint();
                            }
                        }
                    }
                    let snapshot = engine.status().await;
                    let next_proxy_state = (system_proxy.active(), system_proxy.pending());
                    if proxy_state != next_proxy_state {
                        proxy_state = next_proxy_state;
                        publish(&mut |inbox| inbox.system_proxy = Some(proxy_state));
                    }
                    let next_status = (
                        snapshot.running,
                        snapshot.port,
                        snapshot.intercept_tls_configured,
                        (snapshot.history_error.clone(), snapshot.capture_evictions),
                        snapshot.group.clone(),
                        snapshot.incognito,
                        snapshot.auto_save_captures,
                        snapshot.live_capture_limit,
                        snapshot.capture_archive_interval_secs,
                        snapshot.enabled_list_filters.clone(),
                        snapshot.retention_days,
                        snapshot.history_expiration_revision,
                    );
                    let changed = status.as_ref() != Some(&next_status);
                    status = Some(next_status);
                    let captures = engine.capture_batch(&snapshot.group, capture_group != snapshot.group);
                    if captures.is_ok() {
                        capture_group.clone_from(&snapshot.group);
                    }
                    if changed || !matches!(&captures, Ok(None)) {
                        let mut inbox = pending.lock().unwrap();
                        if changed {
                            inbox.snapshot = Some(snapshot);
                        }
                        match captures {
                            Ok(Some(captures)) => inbox.captures(captures),
                            Ok(None) => {}
                            Err(error) => inbox.error = Some(error),
                        }
                        drop(inbox);
                        ctx.request_repaint();
                    }
                    let next_breakpoints = engine.pending_breakpoints();
                    if next_breakpoints != breakpoints {
                        breakpoints = next_breakpoints;
                        pending.lock().unwrap().breakpoints = Some(breakpoints.clone());
                        ctx.request_repaint();
                    }
                    let operations = engine.pending_workspace_operations();
                    if operations != workspace_operations {
                        workspace_operations = operations;
                        publish(&mut |inbox| inbox.workspace_operations = Some(workspace_operations.clone()));
                    }
                }
                filter_task.shutdown().await;
                requests.shutdown().await;
                if let Err(error) = system_proxy.restore(&engine).await {
                    eprintln!("Could not restore the system proxy before exit: {error}");
                }
                if let Some(engine) = Arc::into_inner(engine) {
                    engine.stop().await;
                }
            });
            runtime.shutdown_timeout(Duration::from_secs(2));
        });
        Self {
            inbox,
            live_details,
            selected_details,
            capture_filter,
            commands: Some(tx),
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) -> Result<(), String> {
        self.commands
            .as_ref()
            .ok_or("抓包引擎未运行")?
            .try_send(command)
            .map_err(|error| {
                match error {
                    mpsc::error::TrySendError::Full(_) => "操作队列已满，请稍后重试",
                    mpsc::error::TrySendError::Closed(_) => "抓包引擎未运行",
                }
                .into()
            })
    }

    pub fn request(
        &self,
        method: &str,
        path: impl Into<String>,
        body: Value,
    ) -> Result<RequestHandle, String> {
        let (reply, receive) = oneshot::channel();
        self.send(Command::Request {
            method: method.into(),
            path: path.into(),
            body,
            reply,
        })?;
        Ok(receive)
    }

    pub fn prepare_close(&self) -> Result<CloseHandle, String> {
        let (reply, receive) = oneshot::channel();
        self.send(Command::PrepareClose(reply))?;
        Ok(receive)
    }

    pub fn edit_port(&self, change: PortChange) -> Result<PortHandle, String> {
        let (reply, receive) = oneshot::channel();
        self.send(Command::Port(change, reply))?;
        Ok(receive)
    }

    pub fn detail(&self, id: String, phase: Phase) -> Result<DetailHandle, String> {
        let (reply, receive) = oneshot::channel();
        self.send(Command::ArchivedDetail { id, phase, reply })?;
        Ok(receive)
    }

    pub fn live_detail(&self, id: &str, phase: Phase) -> Option<Detail> {
        self.live_details.get()?.get(id, phase)
    }

    pub fn selected_detail(&self, id: &str, phase: Phase) -> Result<DetailHandle, String> {
        if self.commands.as_ref().is_none_or(mpsc::Sender::is_closed) {
            return Err("抓包引擎未运行".into());
        }
        Ok(self.selected_details.replace(id, phase))
    }

    pub fn filter_captures(
        &self,
        ids: Vec<String>,
        conditions: ConditionSet,
        highlights: ConditionSet,
        highlight: String,
    ) -> Result<MatchHandle, String> {
        if self.commands.as_ref().is_none_or(mpsc::Sender::is_closed) {
            return Err("抓包引擎未运行".into());
        }
        let (reply, receive) = oneshot::channel();
        *self.capture_filter.pending.lock().unwrap() = Some(FilterLoad {
            ids,
            conditions,
            highlights,
            highlight,
            reply,
        });
        self.capture_filter.changed.notify_one();
        Ok(receive)
    }

    pub fn history(
        &self,
        offset: usize,
        date: Option<String>,
        conditions: ConditionSet,
        quick: QuickFilters,
    ) -> Result<HistoryHandle, String> {
        let (reply, receive) = oneshot::channel();
        self.send(Command::History {
            offset,
            date,
            conditions,
            quick,
            reply,
        })?;
        Ok(receive)
    }

    pub fn stop(&mut self) {
        self.commands.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recho_core::native::Row;

    #[test]
    fn selected_details_only_queue_the_latest_phase() {
        let details = SelectedDetails::default();
        let mut stale = details.replace("old", Phase::Response);
        let _header = details.replace("latest", Phase::Request);
        let _body = details.replace("latest", Phase::Response);
        assert!(matches!(
            stale.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        for load in details.take() {
            assert_eq!(load.unwrap().id, "latest");
        }
    }

    #[test]
    fn capture_filter_updates_survive_a_full_command_queue() {
        let (send, _receive) = mpsc::channel(1);
        let worker = Worker {
            inbox: Arc::default(),
            live_details: Arc::default(),
            selected_details: Arc::default(),
            capture_filter: Arc::default(),
            commands: Some(send),
            thread: None,
        };
        worker.send(Command::SystemProxy(false)).unwrap();
        assert_eq!(
            worker.send(Command::SystemProxy(false)).unwrap_err(),
            "操作队列已满，请稍后重试"
        );
        let queue_filter = |id: &str| {
            worker
                .filter_captures(
                    vec![id.into()],
                    ConditionSet::default(),
                    ConditionSet::default(),
                    String::new(),
                )
                .unwrap()
        };
        let mut stale = queue_filter("first");
        let _latest = queue_filter("second");
        assert!(matches!(
            stale.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let filter = worker
            .capture_filter
            .pending
            .lock()
            .unwrap()
            .take()
            .unwrap();
        assert_eq!(filter.ids, ["second"]);
    }

    #[test]
    fn mailbox_preserves_unread_rows_and_replaces_them_on_clear() {
        let mut inbox = Inbox::default();
        let batch = |replace, rows, removed| CaptureBatch {
            group: "default".into(),
            replace,
            rows,
            removed,
        };
        let row = Row {
            live_id: None,
            id: "one".into(),
            history_id: None,
            history_date: None,
            method: "GET".into(),
            url: "http://localhost".into(),
            status: 200,
            duration_ms: 1,
            response_bytes: 0,
            host: "localhost".into(),
            application: "unknown".into(),
            application_path: None,
            server_ip: String::new(),
            protocol: "HTTP/1.1".into(),
            content_type: "text/plain".into(),
            websocket: false,
            binary: false,
            error: None,
            group: "default".into(),
            started_at: String::new(),
            incognito: false,
            list_matches: Default::default(),
            rule_hit: false,
        };
        let mut updated = row.clone();
        updated.status = 204;
        inbox.captures(batch(
            true,
            [(row.id.clone(), row)].into(),
            Default::default(),
        ));
        inbox.captures(batch(
            false,
            [(updated.id.clone(), updated.clone())].into(),
            Default::default(),
        ));
        assert_eq!(inbox.captures.as_ref().unwrap().rows["one"].status, 204);
        assert!(inbox.captures.as_ref().unwrap().replace);
        inbox.captures(batch(false, Default::default(), ["one".into()].into()));
        assert!(inbox.captures.as_ref().unwrap().rows.is_empty());
        assert!(inbox.captures.as_ref().unwrap().removed.contains("one"));
        inbox.captures(batch(
            false,
            [(updated.id.clone(), updated)].into(),
            Default::default(),
        ));
        assert!(inbox.captures.as_ref().unwrap().removed.is_empty());
        inbox.captures(batch(true, Default::default(), Default::default()));
        assert!(inbox.captures.unwrap().rows.is_empty());
    }
}
