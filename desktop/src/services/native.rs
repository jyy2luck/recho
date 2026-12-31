//! In-process desktop services for the native workbench. No window or browser runtime.
use super::*;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

pub enum UiEvent {
    Json(Value),
    Detail(Box<CaptureDetail>),
    RuleDirectory {
        request: u64,
        directory: recho_core::native::RuleDirectory,
        data: Value,
    },
    Rows {
        group: String,
        replace: bool,
        rows: Vec<recho_core::native::Row>,
        removed: std::collections::BTreeSet<String>,
        consumed: Option<tokio::sync::oneshot::Sender<()>>,
    },
    Matches {
        request: u64,
        visible: Option<Vec<String>>,
        marked: Vec<String>,
        error: Option<String>,
    },
}

#[derive(Clone)]
pub(super) struct Events(mpsc::UnboundedSender<UiEvent>);
impl Events {
    pub(super) fn send(&self, value: Value) -> Result<(), mpsc::error::SendError<UiEvent>> {
        self.0.send(UiEvent::Json(value))
    }
}

#[derive(Clone)]
pub struct Client(Rc<Session>);

struct Session {
    directory: PathBuf,
    commands: mpsc::Sender<Command>,
    events: Events,
    updates: Option<mpsc::UnboundedSender<HostCommand>>,
    sequence: Cell<u64>,
    workspace: RefCell<Result<RuleWorkspace, String>>,
    presets: RefCell<SearchPresets>,
    spaces: RefCell<Spaces>,
    certificates: Arc<Mutex<crate::platform::CertificateWebState>>,
    loopback: bool,
}

fn report(events: &Events, message: impl Into<String>) {
    let _ = events.send(json!({"type":"error","message":message.into()}));
}

impl Client {
    pub fn start(
        directory: PathBuf,
        port: Option<u16>,
        loopback: bool,
    ) -> std::io::Result<(
        Self,
        mpsc::UnboundedReceiver<UiEvent>,
        thread::JoinHandle<()>,
    )> {
        let (commands, inbox) = mpsc::channel(64);
        let (events, receiver) = mpsc::unbounded_channel();
        let events = Events(events);
        let theme = Theme::load(&directory.join("desktop-theme.json")).unwrap_or_else(|e| {
            report(&events, e);
            Theme::default()
        });
        let workspace = RuleWorkspace::load(&directory.join("desktop-rule-workspace.json"));
        if let Err(e) = &workspace {
            report(&events, e);
        }
        let columns = std::fs::read(directory.join("desktop-capture-columns.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CaptureColumns>(&bytes).ok());
        let spaces = Spaces::new(directory.join("desktop-captures.json"));
        let _ = events.send(
            json!({"type":"preferences","theme":theme,"english":theme.language.english(),
            "directory":directory,"workspace":workspace.as_ref().ok(),"columns":columns,
            "loopback":loopback}),
        );
        let _ = events
            .send(json!({"type":"capture_spaces","spaces":spaces.items,"error":spaces.error}));
        let sender = events.clone();
        let worker =
            engine::start_session(directory.clone(), port, loopback, inbox, move |message| {
                let event = match message {
                    Message::Detail(data) => UiEvent::Detail(data),
                    Message::RuleDirectory {
                        request,
                        directory,
                        data,
                    } => UiEvent::RuleDirectory {
                        request,
                        directory,
                        data,
                    },
                    Message::Rows {
                        group,
                        replace,
                        rows,
                        removed,
                        consumed,
                    } => UiEvent::Rows {
                        group,
                        replace,
                        rows,
                        removed,
                        consumed,
                    },
                    Message::CaptureMatches {
                        request,
                        visible,
                        marked,
                        error,
                    } => UiEvent::Matches {
                        request,
                        visible,
                        marked,
                        error,
                    },
                    Message::Closed => UiEvent::Json(json!({"type":"closed"})),
                    other => match serde_json::to_value(other) {
                        Ok(value) => UiEvent::Json(value),
                        Err(e) => {
                            report(&sender, e.to_string());
                            return;
                        }
                    },
                };
                let _ = sender.0.send(event);
            })?;
        let session = Session {
            updates: (!loopback)
                .then(|| updates::start(events.clone(), commands.clone(), theme.update_source)),
            commands,
            events,
            sequence: Cell::new(0),
            workspace: RefCell::new(workspace),
            spaces: RefCell::new(spaces),
            presets: RefCell::new(SearchPresets::new(
                directory.join("desktop-search-presets.json"),
            )),
            directory,
            certificates: Default::default(),
            loopback,
        };
        let client = Self(Rc::new(session));
        client.send(json!({"type":"ready"}));
        Ok((client, receiver, worker))
    }

    pub fn id(&self) -> u64 {
        let id = self.0.sequence.get() + 1;
        self.0.sequence.set(id);
        id
    }

    pub fn draft(&self, kind: &str) -> Value {
        crate::composer::draft(kind)
    }

    pub async fn history_dates(&self) -> Result<Vec<recho_core::native::HistoryDay>, String> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.0.command(Command::HistoryDates { reply })?;
        result.await.map_err(|e| e.to_string())?
    }

    pub fn history(
        &self,
        date: Option<String>,
        query: String,
        conditions: recho_core::native::ConditionSet,
        quick: recho_core::native::QuickFilters,
    ) -> Result<mpsc::Receiver<Result<Vec<recho_core::native::Row>, String>>, String> {
        let (reply, batches) = mpsc::channel(2);
        self.0.command(Command::History {
            date,
            query,
            conditions,
            quick,
            reply,
        })?;
        Ok(batches)
    }

    pub fn filter_captures(
        &self,
        request: u64,
        ids: Vec<String>,
        conditions: recho_core::native::ConditionSet,
        highlights: recho_core::native::ConditionSet,
    ) {
        if let Err(e) = self.0.command(Command::FilterCaptures {
            request,
            ids,
            conditions,
            highlights,
            highlight: String::new(),
        }) {
            report(&self.0.events, e);
        }
    }
    pub fn detail(
        &self,
        request: u64,
        row: &recho_core::native::Row,
        phase: recho_core::native::Phase,
        offset: usize,
        encoded: bool,
    ) {
        if let Err(error) = self.0.command(Command::Detail {
            request,
            row: row.clone(),
            phase,
            offset,
            encoded,
            expanded: true,
        }) {
            let _ = self
                .0
                .events
                .send(json!({"type":"error","message":error,"request":request}));
        }
    }

    pub fn send(&self, value: Value) {
        let kind = value["type"].as_str().unwrap_or_default();
        let result = if let Ok(host) = serde_json::from_value::<HostCommand>(value.clone()) {
            self.0.host(host)
        } else {
            serde_json::from_value::<Command>(value.clone())
                .map_err(|e| format!("{kind}: {e}"))
                .and_then(|cmd| self.0.command(cmd))
        };
        if let Err(error) = result {
            let kind = match kind {
                "load_request" => "request_draft",
                "access_tokens"
                | "create_access_token"
                | "revoke_access_token"
                | "rename_access_token" => "access_tokens",
                "copy_access_token" => "access_token_copy",
                "toolbox_crypto" | "toolbox_media" => kind,
                "send_request" => "request_result",
                "save_script_templates" | "rule_directory" => "rule_workspace",
                "save_tool_settings" => "tool_settings",
                "window_close" => "close_failed",
                "collection" | "record_workspace" | "rule_workspace" | "library" | "mcp_config"
                | "tool_settings" | "certificate" | "test_sessions" | "network_query"
                | "semantic_diff" | "collection_runner" | "ai_inspector" | "rule_preview" => kind,
                _ => "error",
            };
            let _ = self
                .0
                .events
                .send(json!({"type":kind,"message":error,"error":error,
                "kind":value["kind"],"request":value["request"],"action":value["action"]}));
        }
    }
}

impl Session {
    fn command(&self, cmd: Command) -> Result<(), String> {
        if self.loopback
            && matches!(
                cmd,
                Command::SystemProxy { .. }
                    | Command::ProxyPreferences { .. }
                    | Command::Port { .. }
            )
        {
            return Err("隔离运行期间无法改变系统代理或监听端口".into());
        }
        if self.commands.capacity() <= 1 && !matches!(cmd, Command::Close) {
            return Err("抓包引擎忙，请重试".into());
        }
        self.commands.try_send(cmd).map_err(|e| e.to_string())
    }

    fn update(&self, edit: impl FnOnce(&mut RuleWorkspace)) -> Result<(), String> {
        let mut state = self.workspace.borrow_mut();
        let current = state.as_mut().map_err(|e| e.clone())?;
        let mut next = current.clone();
        edit(&mut next);
        next.save(&self.directory.join("desktop-rule-workspace.json"))?;
        *current = next;
        Ok(())
    }

    fn host(&self, cmd: HostCommand) -> Result<(), String> {
        use HostCommand::*;
        let publish = |data| self.events.send(data).map_err(|e| e.to_string());
        let ca = self.directory.join("certificates/ca.pem");
        match cmd {
            WindowClose {
                install_update: false,
            } => self.command(Command::Close),
            SettingsLocation { location } => crate::platform::open_default(match location {
                super::SettingsLocation::Data => self.directory.as_os_str(),
                super::SettingsLocation::Project => {
                    std::ffi::OsStr::new("https://github.com/jyy2luck/recho")
                }
            }),
            ProxyTerminal { port } => crate::platform::open_proxy_terminal(port, &ca),
            Theme { theme } => {
                theme.save(&self.directory.join("desktop-theme.json"))?;
                publish(json!({"type":"theme","theme":theme,"english":theme.language.english()}))
            }
            ClipboardWrite { text } => publish(json!({"type":"clipboard","text":text})),
            ClipboardRead { collection_id } => {
                let text = arboard::Clipboard::new()
                    .and_then(|mut c| c.get_text())
                    .map_err(|e| e.to_string())?;
                publish(json!({"type":"clipboard_read","text":text,"collection_id":collection_id}))
            }
            CaptureColumns { preferences } => {
                let bytes = serde_json::to_vec(&preferences).map_err(|e| e.to_string())?;
                recho_core::native::write_local_file(
                    &self.directory.join("desktop-capture-columns.json"),
                    &bytes,
                )
            }
            CaptureSpaces { spaces } => {
                let mut state = self.spaces.borrow_mut();
                if let Some(e) = &state.error {
                    return Err(e.clone());
                }
                state.items = spaces;
                state.save()
            }
            RuleDraft { key, draft } => self.update(|s| {
                if let Some(draft) = draft {
                    s.drafts.insert(key, draft);
                } else {
                    s.drafts.remove(&key);
                }
            }),
            RuleFolders { part, folders } => self.update(|s| match part {
                RuleFolderPart::Files => s.folders.files = folders,
                RuleFolderPart::Values => s.folders.values = folders,
                RuleFolderPart::Scripts => s.folders.scripts = folders,
                RuleFolderPart::ScriptRules => s.folders.script_rules = folders,
            }),
            RuleTreeOrder { part, order } => self.update(|s| {
                s.tree_order.insert(part, order);
            }),
            SaveScriptTemplates {
                request,
                library,
                created,
            } => {
                if let Some(id) = created {
                    library.validate_creation(&id)?;
                }
                self.update(|s| s.templates = library)?;
                publish(json!({"type":"rule_workspace","request":request}))
            }
            SearchPresets {
                action,
                name,
                next_name,
                conditions,
                text,
            } => publish(json!(
                self.presets
                    .borrow_mut()
                    .web_action(action, name, next_name, conditions, text)
            )),
            ToolboxCrypto { request, operation } => {
                let (result, error) = match toolbox_crypto::run(operation) {
                    Ok(data) => (Some(data), None),
                    Err(e) => (None, Some(e)),
                };
                publish(
                    json!({"type":"toolbox_crypto","request":request,"result":result,"error":error}),
                )
            }
            ToolboxMedia { request, action } => {
                let tx = self.events.clone();
                thread::Builder::new().spawn(move ||{
                    let (data,error)=match action.execute(){
                        Ok(data)=>(Some(data),None),Err(e)=>(None,Some(e)),
                    };
                    let _=tx.send(json!({"type":"toolbox_media","request":request,"data":data,"error":error}));
                }).map_err(|e|e.to_string())?;
                Ok(())
            }
            Certificate { action } => {
                let tx = self.events.clone();
                let certificates = self.certificates.clone();
                thread::Builder::new()
                    .spawn(move || {
                        let result = match certificates.lock() {
                            Ok(mut state) => state.perform(&ca, action),
                            Err(e) => json!({"type":"certificate","error":e.to_string()}),
                        };
                        let _ = tx.send(result);
                    })
                    .map_err(|e| e.to_string())?;
                Ok(())
            }
            WindowResize { width, height } => {
                publish(json!({"type":"window_resize","width":width,"height":height}))
            }
            RequestRestart => publish(json!({"type":"restart_requested"})),
            ResetApp => publish(json!({"type":"reset_requested"})),
            CheckUpdate { .. }
            | DownloadUpdate
            | WindowClose {
                install_update: true,
            } => self
                .updates
                .as_ref()
                .ok_or("隔离模式无法更新")?
                .send(cmd)
                .map_err(|e| e.to_string()),
        }
    }
}

pub fn reset(directory: &Path) -> Result<(), String> {
    local_data::reset(directory)
}
