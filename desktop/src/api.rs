use crate::{CODE, Client, Colors, Navigate, column, strip, tab, tr};
use gpui_kit::{
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        resizable::{h_resizable, resizable_panel, v_resizable},
    },
    prelude::FluentBuilder,
    *,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::Duration,
};

mod catalog;
mod drag;
mod editor;
mod fields;
mod menus;
mod overview;
mod performance;
mod proto;
use fields::*;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

const TYPES: [(&str, &str); 5] = [
    ("http", "HTTP"),
    ("rawHTTP", "HTTP 报文"),
    ("websocket", "WebSocket"),
    ("grpc", "gRPC"),
    ("protobuf", "Protobuf 规范"),
];

#[derive(Default)]
struct Request {
    tab: u64,
    preview: bool,
    fields: HashMap<String, Field>,
    script: &'static str,
    draft: Value,
    original: Value,
    private: bool,
    version: u64,
    delayed_save: bool,
    response: Value,
    history: VecDeque<Value>,
    sent: Value,
    panel: &'static str,
    result: &'static str,
    connected: bool,
    connecting: bool,
    schema: Value,
    call: Option<String>,
    streaming: bool,
    events: VecDeque<String>,
    sending: Option<u64>,
    error: String,
}

impl Request {
    fn new(tab: u64, mut draft: Value) -> Self {
        let panel = match text(&draft["kind"]) {
            "grpc" | "websocket" => "消息",
            "rawHTTP" | "protobuf" => "正文",
            _ => "参数",
        };
        if draft["kind"] == "http" {
            sync_params(&mut draft);
            sync_headers(&mut draft);
        }
        Self {
            tab,
            script: "beforeScript",
            original: draft.clone(),
            draft,
            panel,
            result: "响应体",
            ..Default::default()
        }
    }

    fn methods(&self) -> impl Iterator<Item = &Value> {
        items(&self.schema["services"])
            .iter()
            .flat_map(|s| items(&s["methods"]))
    }
    fn selected_method(&self) -> Option<&Value> {
        self.methods()
            .find(|m| m["path"] == self.draft["grpcMethod"])
    }

    fn event(&mut self, kind: &str, message: &str) {
        if self.events.len() == 100 {
            self.events.pop_front();
        }
        self.events.push_back(format!("{kind}\n{message}"));
    }
}

struct Sheet {
    title: &'static str,
    value: Value,
}

enum Pending {
    Ack,
    State,
    List,
    Draft,
    Saved(u64),
    Close,
    Open,
    Preview,
    Capture(Value),
    Import,
    Clipboard,
    Transfer(bool),
    Reset(u64),
    ParseCurl(u64),
    PreviewScript(String),
    SaveTemplate,
    Refresh,
    Moved(Value),
    Detail(&'static str),
    Variables,
    Copy,
    CopyDraft,
    CopyTemplate,
    CodeFormats,
    Code,
    Cookies,
    Schema,
    Start,
    Events(String),
    Finish,
    SaveSpec(u64),
}

pub(crate) struct Api {
    client: Client,
    rules: Option<Entity<crate::rules::Rules>>,
    requests: Vec<Request>,
    active: usize,
    show_document: bool,
    fields: HashMap<String, Field>,
    pending: HashMap<u64, (String, Pending)>,
    sheet: Option<Sheet>,
    catalog: Value,
    overview_offset: usize,
    recent_api: Value,
    proto: Option<WeakEntity<proto::Proto>>,
    sidebar: &'static str,
    folder: String,
    collapsed: HashSet<String>,
    catalog_search: Entity<InputState>,
    notice: String,
    error: bool,
}

impl EventEmitter<Navigate> for Api {}
impl Api {
    pub fn bind_rules(&mut self, rules: Entity<crate::rules::Rules>) {
        self.rules = Some(rules);
    }
    pub fn rail(
        &mut self,
        scroll: &ScrollHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sidebar_view(Colors::new(w), scroll, cx)
            .into_any_element()
    }

    #[cfg(feature = "parity")]
    pub fn verify_headers(&self, edited: bool) {
        let r = self.current();
        assert_eq!(r.panel, "请求头");
        let rows = items(&r.draft["headerFields"]);
        assert_eq!(rows.len(), if edited { 2 } else { 0 });
        assert!(
            r.fields
                .contains_key(&format!("/headerFields/{}/name", rows.len()))
        );
        if edited {
            assert_eq!(rows[0]["enabled"], false);
            assert_eq!(rows[0]["value"], "first");
            assert_eq!(r.draft["headers"], "X-Tag: v:2");
        }
    }
    #[cfg(feature = "parity")]
    pub fn fixture(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.catalog = json!({"folders":[{"id":"示例集合","name":"示例集合","parent":"","requests":[{"kind":"http","id":"sample-request","name":"未命名","method":"GET","url":"http://127.0.0.1/"}]}],"environments":[{"id":"global","name":"全局变量"},{"id":"sample-env","name":"测试环境"}]});
        self.folder = "示例集合".into();
        cx.notify();
    }

    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let catalog_search =
            cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索集合、文件夹和请求")));
        cx.subscribe(&catalog_search, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.observe_self(|this, cx| {
            if std::mem::take(&mut this.show_document) {
                cx.emit(Navigate("api_document", Value::Null));
            }
        })
        .detach();
        let mut api = Self {
            rules: None,
            requests: vec![],
            active: 0,
            show_document: false,
            fields: HashMap::new(),
            pending: HashMap::new(),
            sheet: None,
            catalog: Value::Null,
            overview_offset: 0,
            recent_api: Value::Null,
            proto: None,
            sidebar: "集合",
            folder: String::new(),
            collapsed: HashSet::new(),
            catalog_search,
            notice: String::new(),
            error: false,
            client,
        };
        api.reload();
        api
    }

    pub fn open(&mut self, page: &str, payload: Value, w: &mut Window, cx: &mut Context<Self>) {
        match page {
            "protobuf" => self.open_proto(w, cx),
            "clipboard" => self.import_clipboard(w, cx),
            "replay" => {
                let mut draft = self.client.draft("http");
                if let Some(source) = payload.as_object() {
                    draft.as_object_mut().unwrap().extend(source.clone());
                    self.push(draft, false);
                    if self.current().draft["bodyIncomplete"] == true {
                        self.status(tr("请补全捕获的请求正文"), true);
                    }
                }
            }
            "collections" => {
                self.sidebar = "集合";
            }
            "environments" => {
                self.sidebar = "环境";
            }
            "edit_request" => {
                let id = payload.as_str().unwrap_or_else(|| text(&payload["id"]));
                self.command(
                    json!({"type":"load_request","id":id}),
                    Pending::Capture(payload),
                );
            }
            kind if TYPES.iter().any(|(id, _)| *id == kind) => {
                let mut draft = self.client.draft(kind);
                draft["unsavedChanges"] = json!(true);
                draft["authorizationType"] = json!("无");
                draft["useCookies"] = json!(true);
                draft["followRedirects"] = json!(true);
                self.push(draft, false);
            }
            _ => {}
        }
        cx.notify();
    }

    fn fields(&mut self) -> &mut HashMap<String, Field> {
        if self.sheet.is_some() || self.requests.is_empty() {
            &mut self.fields
        } else {
            &mut self.edit().fields
        }
    }
    fn current(&self) -> &Request {
        &self.requests[self.active]
    }
    fn edit(&mut self) -> &mut Request {
        &mut self.requests[self.active]
    }
    fn id(&self) -> String {
        self.requests
            .get(self.active)
            .map(|r| text(&r.draft["id"]).to_owned())
            .unwrap_or_default()
    }
    fn index(&self, id: &str) -> Option<usize> {
        self.requests.iter().position(|r| r.draft["id"] == id)
    }

    fn status(&mut self, message: impl Into<String>, error: bool) {
        self.notice = message.into();
        self.error = error;
    }

    fn show(&mut self, title: &'static str, value: Value) {
        self.show_document = true;
        self.sheet = Some(Sheet { title, value });
        self.fields.clear();
        self.status("", false);
    }
    fn dismiss(&mut self) {
        self.sheet = None;
        self.fields.clear();
        self.status("", false);
    }
    fn activate(&mut self, i: usize) {
        self.dismiss();
        self.active = i;
        self.show_document = true;
    }
    fn push(&mut self, draft: Value, private: bool) {
        if let Some(i) = self.index(text(&draft["id"])) {
            self.activate(i);
            return;
        }
        let mut entry = Request::new(self.client.id(), draft);
        entry.private = private;
        self.requests.push(entry);
        self.activate(self.requests.len() - 1);
        self.persist();
    }
    fn pin_request(&mut self) {
        if std::mem::take(&mut self.edit().preview) {
            self.persist()
        }
    }
    fn persist(&mut self) {
        if self.current().private {
            return;
        }
        self.edit().delayed_save = false;
        let draft = &self.current().draft;
        self.workspace(json!({"type":"put_draft","draft":draft}), Pending::Draft);
    }
    fn flush_request(&mut self, i: usize) {
        let r = &mut self.requests[i];
        if r.private || !std::mem::take(&mut r.delayed_save) {
            return;
        }
        let id = text(&r.draft["id"]).to_owned();
        let msg = json!({"type":"record_workspace","action":{"type":"put_draft","draft":r.draft}});
        self.issue(&id, msg, Pending::Draft);
    }
    pub fn flush(&mut self) {
        for i in 0..self.requests.len() {
            if i != self.active {
                self.flush_request(i);
            }
        }
        if !self.requests.is_empty() {
            self.flush_request(self.active);
        }
    }
    fn replace_draft(&mut self, mut draft: Value, edited: bool, cx: &mut Context<Self>) {
        let old = self.current();
        draft["id"] = old.draft["id"].clone();
        if let Some(collection) = old.draft.get("collectionEntryID") {
            draft["collectionEntryID"] = collection.clone();
        } else if let Some(fields) = draft.as_object_mut() {
            fields.remove("collectionEntryID");
        }
        let mut request = Request::new(old.tab, draft);
        request.history = std::mem::take(&mut self.edit().history);
        request.original = std::mem::take(&mut self.edit().original);
        request.private = self.current().private;
        request.version = self.current().version + 1;
        *self.edit() = request;
        self.dismiss();
        if edited {
            self.changed(cx);
        } else {
            self.edit().draft["unsavedChanges"] = json!(false);
            self.persist();
        }
    }
    fn reset_request(&mut self, cx: &mut Context<Self>) {
        let original = self.current().original.clone();
        let edited = original["unsavedChanges"] == true;
        if edited && let Some(id) = original["collectionEntryID"].as_str() {
            self.collection(
                json!({"type":"open","id":id}),
                Pending::Reset(self.current().version),
            );
        } else {
            self.replace_draft(original, edited, cx);
        }
    }
    fn download(&mut self) {
        let id = self.current().draft["collectionEntryID"]
            .as_str()
            .map(|id| format!("collection:{id}"))
            .unwrap_or_else(|| self.id());
        self.workspace(json!({"type":"save_response","id":id}), Pending::Ack);
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.sheet.is_none() {
            let entry = self.edit();
            entry.preview = false;
            entry.version += 1;
            entry.draft["unsavedChanges"] = json!(true);
            let version = entry.version;
            let id = text(&entry.draft["id"]).to_owned();
            if !entry.private {
                entry.delayed_save = true;
                let delay = cx.background_executor().timer(Duration::from_millis(250));
                cx.spawn(async move |view, cx| {
                    delay.await;
                    let _ = view.update(cx, |this, _| {
                        if let Some(i) = this.index(&id)
                            && this.requests[i].version == version
                        {
                            this.flush_request(i);
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn remove(&mut self, i: usize) {
        let r = self.requests.remove(i);
        if r.connected || r.connecting {
            self.client.send(
                json!({"type":"composer_socket","id":r.draft["id"],"action":{"type":"disconnect"}}),
            );
        }
        if let Some(call) = r.call {
            self.workspace(
                json!({"type":"grpc_call","id":call,"action":"cancel"}),
                Pending::Ack,
            );
        }
        if let Some(request) = r.sending {
            self.client
                .send(json!({"type":"cancel_request","request":request}));
        }
        let count = self.requests.len();
        let next = if self.active > i {
            self.active - 1
        } else {
            self.active.min(count.saturating_sub(1))
        };
        if self.active == i {
            self.dismiss();
        }
        self.active = next;
    }
    fn close(&mut self) {
        if self.current().private || self.current().preview {
            self.remove(self.active);
        } else {
            self.edit().delayed_save = false;
            self.workspace(json!({"type":"close_draft","id":self.id()}), Pending::Close);
        }
    }
    fn issue(&mut self, id: &str, mut msg: Value, op: Pending) {
        let seq = self.client.id();
        msg["request"] = json!(seq);
        self.pending.insert(seq, (id.to_owned(), op));
        self.client.send(msg);
    }
    fn command(&mut self, msg: Value, op: Pending) {
        self.issue(&self.id(), msg, op);
    }
    fn workspace(&mut self, action: Value, op: Pending) {
        self.command(json!({"type":"record_workspace","action":action}), op);
    }
    fn collection(&mut self, action: Value, op: Pending) {
        self.command(json!({"type":"collection","action":action}), op);
    }
    fn list(&mut self) {
        self.collection(json!({"type":"list"}), Pending::List);
    }
    fn reload(&mut self) {
        self.workspace(json!({"type":"composer_state"}), Pending::State);
        self.list();
    }
    fn poll(&mut self, id: &str, call: &str, after: u64) {
        self.issue(id,json!({"type":"record_workspace","action":{"type":"grpc_call","action":"events","id":call,"after":after}}),Pending::Events(call.into()));
    }

    fn dispatch(&mut self, action: &str) {
        let draft = &self.current().draft;
        match text(&draft["kind"]) {
            "websocket"=>{
                let msg=json!({"type":"composer_socket","id":draft["id"],"action":{"type":action,"draft":draft}});
                if action=="connect"{self.edit().connecting=true;self.edit().events.clear();self.status(tr("正在连接"),false);}
                self.client.send(msg);
            }
            "grpc"=>match action{
                "schema"|"reflection"=>{
                    let request=self.edit();
                    request.schema=Value::Null;
                    request.draft["useReflection"]=json!(action=="reflection");
                    let draft=request.draft.clone();
                    self.workspace(json!({"type":"grpc_schema","draft":draft}),Pending::Schema);
                }
                "start"=>{
                    self.workspace(json!({"type":"grpc_start","draft":draft,"descriptor":self.current().schema["descriptorSet"]}),Pending::Start);
                }
                other=>self.workspace(json!({"type":"grpc_call","draft":draft,"id":self.current().call,"action":other}),
                    if other=="finish"{Pending::Finish}else{Pending::Ack}),
            },
            _=>{
                if let Some(request)=self.current().sending{
                    self.client.send(json!({"type":"cancel_request","request":request}));
                }else{
                    let request=self.client.id();
                    self.client.send(json!({"type":"send_request","draft":draft,"request":request}));
                    let entry=self.edit(); entry.sending=Some(request); entry.sent=entry.draft.clone();
                    entry.response=Value::Null;
                    entry.error.clear();
                    entry.result="响应体";
                }
            }
        }
    }

    fn reply(&mut self, msg: &Value, cx: &mut Context<Self>) {
        let kind = text(&msg["type"]);
        if kind == "composer_changed" {
            if msg["draft"].is_object() {
                self.push(msg["draft"].clone(), false);
            }
            self.reload();
            return;
        }
        if kind == "composer_socket" {
            let Some(i) = self.index(text(&msg["id"])) else {
                return;
            };
            let r = &mut self.requests[i];
            let event = text(&msg["event"]);
            r.connecting = false;
            if event == "closed" {
                r.connected = false;
            }
            if event == "connected" {
                r.connected = true;
            }
            r.event(event, text(&msg["text"]));
            if i == self.active && matches!(event, "connected" | "error" | "closed") {
                self.status(text(&msg["text"]), event == "error");
            }
            return;
        }
        let Some(seq) = msg["request"].as_u64() else {
            return;
        };
        if matches!(kind, "request_result" | "request_progress") {
            if let Some(r) = self.requests.iter_mut().find(|r| r.sending == Some(seq)) {
                if kind == "request_progress" {
                    r.response = msg["progress"].clone();
                    return;
                }
                r.sending = None;
                r.error = text(&msg["error"]).to_owned();
                r.response = msg["response"].clone();
                if r.response.is_object() {
                    if r.history.len() >= 20 {
                        r.history.pop_back();
                    }
                    let mut item = r.response.clone();
                    item["draft"] = r.sent.take();
                    r.history.push_front(item);
                }
            }
            return;
        }
        let Some((id, op)) = self.pending.remove(&seq) else {
            return;
        };
        let i = self.index(&id);
        if let Some(err) = msg["error"].as_str() {
            if matches!(op, Pending::Moved(_)) {
                // Preserve the editor and refresh the source tree before the user retries.
                self.list();
            }
            if matches!(op, Pending::Events(_))
                && let Some(i) = i
            {
                self.requests[i].call = None;
            }
            self.status(err, true);
            return;
        }
        let data = &msg["data"];
        match op {
            Pending::Ack | Pending::Draft => {}
            Pending::State => {
                let initial = self.requests.is_empty();
                for draft in items(&data["requests"]) {
                    if draft["id"].is_string() && self.index(text(&draft["id"])).is_none() {
                        let request = Request::new(self.client.id(), draft.clone());
                        cx.emit(Navigate("restore_request", json!(request.tab)));
                        self.requests.push(request);
                    }
                }
                if initial {
                    self.active = self.index(text(&data["active"])).unwrap_or_default();
                }
            }
            Pending::List => {
                self.catalog = data.clone();
                if !items(&data["folders"])
                    .iter()
                    .any(|f| f["id"] == self.folder)
                {
                    self.folder = text(&data["folders"][0]["id"]).to_owned();
                }
            }
            Pending::Moved(action) => self.moved(&action, data),
            Pending::Refresh => {
                self.dismiss();
                self.reload();
                self.status(tr("已保存"), false);
            }
            Pending::Detail(kind) => {
                let entry = &msg["entry"];
                self.show(kind, json!({"entry":entry,"expected":entry}));
            }
            Pending::Close => {
                if let Some(i) = i {
                    self.remove(i);
                }
            }
            Pending::Saved(version) | Pending::SaveSpec(version) => {
                if data["draft"]["collectionEntryID"].is_string() {
                    self.recent_api = data["draft"]["collectionEntryID"].clone();
                }
                if let Some(i) = i {
                    let r = &mut self.requests[i];
                    let edited = r.version != version;
                    if data["spec"].is_object() {
                        r.draft["specificationID"] = data["spec"]["id"].clone();
                        if !edited {
                            r.draft["name"] = data["spec"]["name"].clone();
                            r.draft["unsavedChanges"] = json!(false);
                        }
                    } else if edited {
                        r.draft["collectionEntryID"] = data["draft"]["collectionEntryID"].clone();
                    } else {
                        r.draft = data["draft"].clone();
                    }
                    r.private = false;
                    if !edited {
                        r.fields.clear();
                        r.original = r.draft.clone();
                    }
                    if self.active == i {
                        self.dismiss();
                        self.persist();
                    }
                }
                self.list();
                self.status(tr("已保存"), false);
            }
            Pending::Open | Pending::Preview => {
                let preview = matches!(op, Pending::Preview);
                self.list();
                if let Some(i) = self
                    .requests
                    .iter()
                    .position(|r| r.draft["collectionEntryID"] == data["id"])
                {
                    let pin = self.requests[i].preview && !preview;
                    self.activate(i);
                    if pin {
                        self.pin_request();
                    }
                } else {
                    let mut draft = data["request"].clone();
                    draft["id"] = self.client.draft(text(&draft["kind"]))["id"].clone();
                    draft["collectionEntryID"] = data["id"].clone();
                    let mut entry = Request::new(self.client.id(), draft);
                    entry.preview = preview;
                    self.requests.push(entry);
                    self.activate(self.requests.len() - 1);
                    if !preview {
                        self.persist()
                    }
                }
            }
            Pending::Capture(row) => {
                let source = &msg["draft"];
                let mut draft = self.client.draft("http");
                for key in ["method", "url"] {
                    if row[key].is_string() {
                        draft[key] = row[key].clone();
                    }
                }
                if row["host"].is_string() {
                    draft["name"] = row["host"].clone();
                }
                if matches!(text(&row["protocol"]), "HTTP/2" | "HTTP/3") {
                    draft["protocolVersion"] = row["protocol"].clone();
                }
                draft["headers"] = source["headers"].clone();
                draft["body"] = source["body"].clone();
                draft["unsavedChanges"] = json!(true);
                draft["authorizationType"] = json!("无");
                if source["base64"] == true {
                    draft["bodyMode"] = json!("Base64");
                }
                if source["notice"].is_string() {
                    draft["bodyIncomplete"] = json!(true);
                }
                if row["incognito"] == true {
                    draft["autoSaveHistory"] = json!(false);
                }
                self.push(draft, row["incognito"] == true);
                if let Some(note) = source["notice"].as_str() {
                    self.status(note, true);
                }
            }
            Pending::Clipboard => self.push(data["draft"].clone(), false),
            Pending::Transfer(importing) => {
                if importing {
                    self.reload();
                }
                self.status(
                    if importing {
                        tr("已导入")
                    } else {
                        tr("已导出")
                    },
                    false,
                );
            }
            Pending::Import => {
                if self.sheet.as_ref().is_some_and(|s| s.title == "导入请求") {
                    if i == Some(self.active) && self.data()["replace"] == true {
                        self.replace_draft(data["draft"].clone(), true, cx);
                    } else {
                        self.push(data["draft"].clone(), false);
                    }
                }
            }
            Pending::Reset(version) => {
                if i == Some(self.active) && self.current().version == version {
                    self.replace_draft(data["request"].clone(), false, cx);
                }
            }
            Pending::ParseCurl(version) => {
                if let Some(i) = i
                    && self.requests[i].version == version
                {
                    let draft = &mut self.requests[i].draft;
                    if let (Some(draft), Some(fields)) = (draft.as_object_mut(), data.as_object()) {
                        draft.extend(fields.clone());
                        draft.remove("queryFields");
                        draft.remove("headerFields");
                    }
                    sync_params(draft);
                    sync_headers(draft);
                    self.requests[i].fields.clear();
                    self.requests[i].version += 1;
                    self.requests[i].delayed_save = true;
                    self.flush_request(i);
                }
            }
            Pending::SaveTemplate => {
                if i == Some(self.active)
                    && self.sheet.as_ref().is_some_and(|s| s.title == "保存为模板")
                {
                    self.dismiss();
                    self.status(tr("已保存模板"), false);
                }
            }
            Pending::PreviewScript(source) => {
                if i == Some(self.active)
                    && let Some(sheet) = &mut self.sheet
                    && sheet.title == "导入分享脚本"
                    && sheet.value["source"] == source
                {
                    sheet.value["preview"] = data.clone();
                }
            }
            Pending::Variables => self.show("请求变量", data.clone()),
            Pending::CopyDraft => {
                cx.write_to_clipboard(ClipboardItem::new_string(pretty(&data["request"])));
                self.status(tr("已复制"), false);
            }
            Pending::CopyTemplate => {
                if items(&data["missing"]).is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        text(&data["command"]).to_owned(),
                    ));
                    self.status(tr("已复制"), false);
                } else {
                    self.show("复制模板", data.clone());
                }
            }
            Pending::Copy => {
                if let Some(text) = data["text"].as_str() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
                    self.status(tr("已复制"), false);
                }
            }
            Pending::CodeFormats => self.show("生成代码", json!({"formats":data})),
            Pending::Code => self.show("代码预览", data.clone()),
            Pending::Cookies => self.show("Cookie", data.clone()),
            Pending::Schema => {
                if let Some(i) = i {
                    self.requests[i].schema = data.clone();
                    self.status("服务定义已加载", false);
                }
            }
            Pending::Start => {
                let call = text(&data["id"]);
                if let Some(i) = i {
                    let r = &mut self.requests[i];
                    r.call = Some(call.into());
                    r.streaming = data["method"]["clientStreaming"] == true;
                    r.events.clear();
                    self.poll(&id, call, 0);
                } else {
                    self.workspace(
                        json!({"type":"grpc_call","id":call,"action":"cancel"}),
                        Pending::Ack,
                    );
                }
            }
            Pending::Finish => {
                if let Some(i) = i {
                    self.requests[i].streaming = false;
                }
            }
            Pending::Events(call) => {
                let Some(i) = i else {
                    return;
                };
                let r = &mut self.requests[i];
                if r.call.as_ref() != Some(&call) {
                    return;
                }
                for event in items(&data["events"]) {
                    r.event(text(&event["kind"]), &pretty(&event["value"]));
                }
                if data["completed"] == true {
                    r.call = None;
                    r.event("gRPC", &format!("{} {}", tr("调用已结束"), data["code"]));
                } else {
                    let after = data["sequence"].as_u64().unwrap_or_default();
                    let delay = cx.background_executor().timer(Duration::from_millis(300));
                    cx.spawn(async move |view, cx| {
                        delay.await;
                        let _ = view.update(cx, |this, _| {
                            if this.requests.iter().any(|r| r.call.as_ref() == Some(&call)) {
                                this.poll(&id, &call, after);
                            }
                        });
                    })
                    .detach();
                }
            }
        }
    }

    pub fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(seq) = msg["request"].as_u64()
            && let Some(proto) = self.proto.as_ref().and_then(WeakEntity::upgrade)
            && proto.read(cx).pending == Some(seq)
        {
            proto.update(cx, |v, cx| v.receive(msg, w, cx));
            return;
        }
        if matches!(text(&msg["type"]), "composer_changed" | "composer_socket")
            || msg["request"].as_u64().is_some_and(|n| {
                self.pending.contains_key(&n) || self.requests.iter().any(|r| r.sending == Some(n))
            })
        {
            self.reply(msg, cx);
            cx.notify();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn curl_collection_and_draft_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let (client, mut events, worker) =
            Client::start(directory.path().into(), Some(0), true).unwrap();
        let command = async |events: &mut tokio::sync::mpsc::UnboundedReceiver<
            recho_desktop::UiEvent,
        >,
                             kind: &str,
                             action: Value|
               -> Value {
            let seq = client.id();
            client.send(json!({"type":kind,"request":seq,"action":action}));
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let recho_desktop::UiEvent::Json(event) = events.recv().await.unwrap() else {
                        continue;
                    };
                    assert_ne!(event["type"], "error", "{event}");
                    if event["request"] == seq {
                        assert!(event["error"].is_null(), "{event}");
                        return event["data"].clone();
                    }
                }
            })
            .await
            .unwrap()
        };
        let data=command(&mut events,"record_workspace",json!({"type":"parse_request","format":"curl","text":"curl -X POST http://127.0.0.1:8021/test -d a=1"})).await;
        let d = &data["draft"];
        assert_eq!(d["method"], "POST");
        command(
            &mut events,
            "collection",
            json!({"type":"create_folder","name":"示例集合"}),
        )
        .await;
        let catalog = command(&mut events, "collection", json!({"type":"list"})).await;
        let folder = catalog["folders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "示例集合")
            .unwrap();
        let saved=command(&mut events,"record_workspace",json!({"type":"save_api","draft":d,"name":"测试接口","folder":folder["id"],"new_copy":false})).await;
        let id = &saved["draft"]["collectionEntryID"];
        assert!(id.is_string(), "{saved}");
        let opened = command(&mut events, "collection", json!({"type":"open","id":id})).await;
        assert_eq!(&opened["id"], id);
        assert_eq!(opened["request"]["url"], d["url"]);
        assert_eq!(opened["request"]["name"], "测试接口");
        command(
            &mut events,
            "record_workspace",
            json!({"type":"put_draft","draft":saved["draft"]}),
        )
        .await;
        let restored = command(
            &mut events,
            "record_workspace",
            json!({"type":"composer_state"}),
        )
        .await;
        assert_eq!(restored["active"], saved["draft"]["id"]);
        assert!(
            items(&restored["requests"])
                .iter()
                .any(|d| &d["collectionEntryID"] == id)
        );
        command(
            &mut events,
            "record_workspace",
            json!({"type":"close_draft","id":restored["active"]}),
        )
        .await;
        let after = command(
            &mut events,
            "record_workspace",
            json!({"type":"composer_state"}),
        )
        .await;
        assert!(
            !items(&after["requests"])
                .iter()
                .any(|d| d["id"] == restored["active"])
        );
        client.send(json!({"type":"window_close"}));
        worker.join().unwrap();
    }
}
