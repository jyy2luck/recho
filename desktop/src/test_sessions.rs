use crate::{
    Colors, Navigate, column,
    inspector::{BodyAction, Inspector},
    list_item, row_button,
    settings::{btn, confirm},
    strip, tab, tab_bar, tr, tr_message,
};
use gpui_kit::{
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Editor, EditorState, Input, InputState, Textarea, TextareaState},
        list::ListItem,
        scroll::Scrollbar,
        tree::{TreeEvent, TreeItem, TreeState, tree},
    },
    prelude::FluentBuilder,
    *,
};
use recho_core::native::{Phase, Row};
use recho_desktop::{CaptureDetail, Client};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const FIELDS: [(&str, &str); 5] = [
    ("project", "测试项目"),
    ("version", "测试版本"),
    ("device", "设备"),
    ("environment", "环境"),
    ("testCase", "测试用例"),
];

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn local_time(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value).map_or_else(
        |_| value.to_owned(),
        |time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    )
}

fn session_tree(sessions: &[Value], collapsed: &HashSet<String>) -> Vec<TreeItem> {
    fn branch(rows: &[&Value], depth: usize, collapsed: &HashSet<String>) -> Vec<TreeItem> {
        let keys = ["project", "version", "testCase"];
        if depth == keys.len() {
            return rows
                .iter()
                .map(|row| {
                    let label = format!(
                        "{}  {}",
                        local_time(text(row, "startedAt")),
                        text(row, "device")
                    );
                    TreeItem::new(text(row, "id").to_owned(), label)
                })
                .collect();
        }
        let key = keys[depth];
        rows.chunk_by(|a, b| text(a, key) == text(b, key))
            .map(|group| {
                let path = keys[..=depth]
                    .iter()
                    .map(|key| text(group[0], key))
                    .collect::<Vec<_>>();
                let id = json!(path).to_string();
                let expanded = !collapsed.contains(&id);
                TreeItem::new(id, text(group[0], key).to_owned())
                    .expanded(expanded)
                    .children(branch(group, depth + 1, collapsed))
            })
            .collect()
    }
    let mut rows = sessions.iter().collect::<Vec<_>>();
    rows.sort_by_key(|row| ["project", "version", "testCase"].map(|key| text(row, key)));
    branch(&rows, 0, collapsed)
}

pub struct TestSessions {
    client: Client,
    fields: [Entity<InputState>; 5],
    start_notes: Entity<TextareaState>,
    notes: Entity<TextareaState>,
    note_drafts: HashMap<String, String>,
    sessions: Vec<Value>,
    records: Vec<Value>,
    selected: Option<String>,
    tree: Entity<TreeState>,
    collapsed: HashSet<String>,
    records_list: ListState,
    missing: u64,
    pending: Option<(u64, &'static str)>,
    evidence: Option<Entity<Evidence>>,
    capture_running: bool,
    incognito: bool,
    error: String,
    saved: bool,
}

impl EventEmitter<Navigate> for TestSessions {}

impl TestSessions {
    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        cx.subscribe(&tree, |s: &mut Self, _, event: &TreeEvent, _| match event {
            TreeEvent::Expanded(id) => {
                s.collapsed.remove(id.as_ref());
            }
            TreeEvent::Collapsed(id) => {
                s.collapsed.insert(id.to_string());
            }
        })
        .detach();
        Self {
            client,
            fields: std::array::from_fn(|_| cx.new(|cx| InputState::new(w, cx))),
            start_notes: cx.new(|cx| TextareaState::new(w, cx).rows(3)),
            notes: cx.new(|cx| TextareaState::new(w, cx).rows(2)),
            note_drafts: HashMap::new(),
            sessions: Vec::new(),
            records: Vec::new(),
            selected: None,
            tree,
            collapsed: HashSet::new(),
            records_list: ListState::new(0, ListAlignment::Top, px(180.)),
            missing: 0,
            pending: None,
            evidence: None,
            capture_running: false,
            incognito: false,
            error: String::new(),
            saved: false,
        }
    }

    pub fn status(&mut self, status: &Value, cx: &mut Context<Self>) {
        let running = status["running"] == true;
        let incognito = status["incognito"] == true;
        if self.capture_running != running || self.incognito != incognito {
            self.capture_running = running;
            self.incognito = incognito;
            cx.notify();
        }
    }

    fn send(&mut self, action: &'static str, input: Value, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            let request = self.client.id();
            self.pending = Some((request, action));
            self.error.clear();
            self.saved = false;
            self.client.send(
                json!({"type":"test_sessions","request":request,"action":action,"input":input}),
            );
            cx.notify();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.send("list", json!({}), cx);
    }

    fn refresh_records(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = &self.selected {
            self.send("records", json!({"id":id}), cx);
        }
    }

    fn select(&mut self, selected: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.selected != selected {
            if let Some(session) = self.current() {
                let content = self.notes.read(cx).value();
                if content.as_ref() != text(session, "notes") {
                    self.note_drafts
                        .insert(text(session, "id").to_owned(), content.to_string());
                } else {
                    let id = text(session, "id").to_owned();
                    self.note_drafts.remove(&id);
                }
            }
            self.selected = selected;
            if self.selected.is_none() {
                self.tree
                    .update(cx, |tree, cx| tree.set_selected_index(None, cx));
            }
            self.records.clear();
            self.records_list.reset(0);
            self.missing = 0;
            let content = self.current().map_or("", |session| {
                self.note_drafts
                    .get(text(session, "id"))
                    .map_or(text(session, "notes"), String::as_str)
            });
            self.notes.update(cx, |s, cx| s.set_value(content, w, cx));
        }
        self.refresh_records(cx);
        cx.notify();
    }

    fn current(&self) -> Option<&Value> {
        let id = self.selected.as_deref()?;
        self.sessions.iter().find(|s| s["id"] == id)
    }

    fn store(&mut self, session: &Value) {
        if let Some(existing) = self.sessions.iter_mut().find(|s| s["id"] == session["id"]) {
            *existing = session.clone();
        } else {
            self.sessions.insert(0, session.clone());
        }
    }

    pub fn receive(&mut self, message: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let Some((request, action)) = self.pending else {
            return;
        };
        if message["request"] != request {
            return;
        }
        self.pending = None;
        let result = &message["result"];
        if let Some(error) = message["error"]
            .as_str()
            .or_else(|| message["message"].as_str())
        {
            self.error = error.to_owned();
            cx.notify();
            return;
        }
        match action {
            "list" => {
                self.sessions = items(result).to_vec();
                if self.selected.is_some() && self.current().is_none() {
                    self.select(None, w, cx);
                } else {
                    self.refresh_records(cx);
                }
            }
            "start" | "stop" | "attach" | "update" if result["id"].is_string() => {
                self.store(result);
                self.select(result["id"].as_str().map(str::to_owned), w, cx);
                if action == "start" {
                    self.start_notes.update(cx, |s, cx| s.set_value("", w, cx));
                }
                if matches!(action, "stop" | "update") {
                    self.note_drafts.remove(text(result, "id"));
                    self.notes
                        .update(cx, |s, cx| s.set_value(text(result, "notes"), w, cx));
                    self.saved = action == "update";
                }
            }
            "records" => {
                if result["session"]["id"].as_str() == self.selected.as_deref()
                    && self.selected.is_some()
                {
                    self.store(&result["session"]);
                    self.missing = result["missingCount"].as_u64().unwrap_or_default();
                    let old_count = self.records.len();
                    self.records = items(&result["records"]).to_vec();
                    if old_count != self.records.len() {
                        self.records_list.reset(self.records.len());
                    }
                }
            }
            "evidence" => match serde_json::from_value::<Row>(result.clone()) {
                Ok(row) if !row.id.is_empty() => self.show_evidence(row, w, cx),
                _ => self.error = tr("无法读取会话原始报文").to_owned(),
            },
            "export" | "save_attachment" => self.saved = result["saved"] == true,
            _ => {}
        }
        if matches!(action, "list" | "start") {
            let nodes = session_tree(&self.sessions, &self.collapsed);
            self.tree.update(cx, |tree, cx| {
                tree.set_items(nodes, cx);
                let index = self
                    .selected
                    .as_ref()
                    .and_then(|id| tree.index_of(&id.clone().into()));
                tree.set_selected_index(index, cx);
                if action == "start"
                    && let Some(id) = &self.selected
                {
                    tree.set_selected_item(Some(&TreeItem::new(id.clone(), "")), cx);
                }
            });
        }
        cx.notify();
    }

    pub(super) fn show_evidence(&mut self, row: Row, w: &mut Window, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let evidence = cx.new(|cx| Evidence::new(client, row, cx));
        self.evidence = Some(evidence.clone());
        w.open_dialog(cx, move |dialog, w, cx| {
            crate::chrome::workspace_dialog(dialog, "原始报文", w, cx)
                .width(px(920.).min(w.viewport_size().width - px(48.)))
                .child(
                    div()
                        .h(px(600.).min(w.viewport_size().height * 0.70))
                        .child(evidence.clone()),
                )
        });
    }

    pub fn expects_detail(&self, request: u64, cx: &App) -> bool {
        self.evidence
            .as_ref()
            .is_some_and(|v| v.read(cx).request == request)
    }

    pub fn apply_detail(&mut self, detail: Box<CaptureDetail>, cx: &mut Context<Self>) {
        if let Some(evidence) = &self.evidence {
            evidence.update(cx, |v, cx| {
                v.detail = Some(detail);
                v.present(cx);
            });
        }
    }

    pub fn detail_error(&mut self, message: &str, cx: &mut Context<Self>) {
        if let Some(evidence) = &self.evidence {
            evidence.update(cx, |v, cx| {
                v.error = message.to_owned();
                v.present(cx);
            });
        }
    }

    fn form(&self, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .max_w(px(640.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("新建测试会话")),
            )
            .child(
                div()
                    .text_color(c.muted)
                    .child(tr(if !self.capture_running {
                        "启动调试后可记录当前捕获页的请求。"
                    } else if self.incognito {
                        "会话记录当前捕获页的请求。本次为无痕会话，重启后不会保留。"
                    } else {
                        "会话记录当前捕获页的请求，直到停止记录。"
                    })),
            )
            .child(div().flex().flex_wrap().gap(px(12.)).children(
                FIELDS.iter().zip(&self.fields).map(|((_, label), input)| {
                    div()
                        .flex_1()
                        .min_w(px(145.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(tr(label))
                        .child(
                            Input::new(input)
                                .h(px(30.))
                                .aria_label(tr(label))
                                .disabled(busy),
                        )
                }),
            ))
            .child(
                div().flex().flex_col().gap(px(4.)).child(tr("备注")).child(
                    Textarea::new(&self.start_notes)
                        .h(px(70.))
                        .aria_label(tr("备注"))
                        .disabled(busy),
                ),
            )
            .child(div().flex().justify_end().child(if self.capture_running {
                btn("开始记录")
                    .primary()
                    .h(px(30.))
                    .disabled(busy)
                    .loading(self.pending.is_some_and(|(_, action)| action == "start"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        let mut input = json!({"notes":s.start_notes.read(cx).value().as_ref()});
                        for ((key, _), field) in FIELDS.iter().zip(&s.fields) {
                            input[*key] = json!(field.read(cx).value().trim());
                        }
                        s.send("start", input, cx);
                    }))
            } else {
                btn("启动调试").primary().h(px(30.)).on_click(
                    cx.listener(|s, _, _, _| {
                        s.client.send(json!({"type":"capture","running":true}))
                    }),
                )
            }))
    }

    fn session_directory(&self, c: Colors, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let busy = self.pending.is_some();
        tree(&self.tree, move |index, entry, _, _, cx| {
            let id = entry.item().id.clone();
            let item = crate::list_row(index)
                .pl(px(6. + entry.depth() as f32 * 14.))
                .pr(px(8.))
                .py_0()
                .cursor_pointer();
            let mut label = entry.item().label.to_string();
            if entry.is_folder() {
                if label.is_empty() {
                    label = tr(["未指定项目", "未指定版本", "未指定用例"][entry.depth()]).into();
                }
                return item.accessibility_label(label.clone()).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(crate::folder_icon(entry.is_expanded()))
                        .child(crate::SidebarLabel(label)),
                );
            }
            let owner = view.upgrade().unwrap();
            let session = owner
                .read(cx)
                .sessions
                .iter()
                .find(|s| s["id"] == id.as_ref());
            let active = session.is_some_and(|s| s["stoppedAt"].is_null());
            let count = session
                .and_then(|s| s["recordCount"].as_u64())
                .unwrap_or_default();
            let activate = move |w: &mut Window, cx: &mut App| {
                owner.update(cx, |s, cx| {
                    if s.pending.is_none() {
                        s.select(Some(id.to_string()), w, cx);
                    }
                });
            };
            let key = activate.clone();
            item.tab_index(0)
                .disabled(busy)
                .accessibility_label(label.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(crate::SidebarLabel(label)))
                        .child(
                            div()
                                .text_color(if active { c.focus } else { c.muted })
                                .child(if active {
                                    tr("记录中").to_owned()
                                } else {
                                    count.to_string()
                                }),
                        ),
                )
                .on_key_down(move |e, w, cx| {
                    if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        key(w, cx);
                    }
                })
                .on_click(move |_, w, cx| activate(w, cx))
        })
        .flex_1()
        .min_h_0()
    }

    fn record_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let record = &self.records[index];
        let record_id = text(record, "id").to_owned();
        let status = record["status"].as_u64().filter(|code| *code != 0);
        let label = format!("{} {}", text(record, "method"), text(record, "url"));
        let result = if record["pending"] == true {
            tr("未完成").to_owned()
        } else {
            let status = status.map_or_else(|| "—".to_owned(), |code| code.to_string());
            record["durationMs"]
                .as_u64()
                .map_or_else(|| status.clone(), |ms| format!("{status} · {ms} ms"))
        };
        let key_id = record_id.clone();
        list_item(("session-record", index))
            .px(px(12.))
            .disabled(self.pending.is_some())
            .tab_index(0)
            .accessibility_label(format!("{label} {result}"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(
                        div()
                            .flex_none()
                            .text_color(if status.is_some_and(|code| code >= 400) {
                                c.bad
                            } else {
                                c.muted
                            })
                            .child(result),
                    ),
            )
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
                if s.pending.is_none() && matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    s.send("evidence", json!({"id":s.selected,"recordId":key_id}), cx);
                }
            }))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.send(
                    "evidence",
                    json!({"id":s.selected,"recordId":record_id}),
                    cx,
                );
            }))
    }

    fn session(&self, session: &Value, c: Colors, cx: &Context<Self>) -> Div {
        let active = session["stoppedAt"].is_null();
        let busy = self.pending.is_some();
        let header = div().flex().flex_col().gap(px(8.)).p(px(12.)).border_b_1().border_color(c.line)
            .child(
                div().flex().items_center().gap(px(8.)).flex_wrap()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(text(session, "testCase").to_owned()))
                    .child(div().text_color(if active { c.focus } else { c.muted })
                        .child(tr(if active { "记录中" } else { "已停止" })))
                    .when(session["incognito"] == true, |el| {
                        el.child(div().text_color(c.muted).child(tr("无痕模式")))
                    }),
            )
            .child(
                div().flex().flex_wrap().gap(px(12.)).text_color(c.muted)
                    .children(
                        FIELDS[..4].iter().map(|(key, label)| (tr(label), text(session, key).to_owned()))
                            .chain([("开始时间", "startedAt"), ("结束时间", "stoppedAt")].map(|(label, key)| {
                                (tr(label), local_time(text(session, key)))
                            }))
                            .filter(|(_, content)| !content.is_empty())
                            .map(|(label, content)| format!("{label}  {content}")),
                    ),
            )
            .child(
                div().flex().items_end().gap(px(8.))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(tr("备注"))
                            .child(Textarea::new(&self.notes).h(px(52.)).aria_label(tr("备注")).disabled(busy)),
                    )
                    .child(btn("保存备注").disabled(busy).on_click(cx.listener(|s, _, _, cx| {
                        let notes = s.notes.read(cx).value();
                        s.send("update", json!({"id":s.selected,"notes":notes.as_ref()}), cx);
                    }))),
            )
            .child(
                div().flex().items_center().flex_wrap().gap(px(8.))
                    .when(active, |el| el.child(btn("停止记录").primary().disabled(busy)
                        .on_click(cx.listener(|s, _, _, cx| {
                            let notes = s.notes.read(cx).value();
                            s.send("stop", json!({"id":s.selected,"notes":notes.as_ref()}), cx);
                        }))))
                    .child(btn("添加截图").disabled(busy).on_click(cx.listener(|s, _, _, cx| {
                        s.send("attach", json!({"id":s.selected}), cx);
                    })))
                    .child(btn("查询流量").disabled(busy).on_click(cx.listener(|s, _, _, cx| {
                        cx.emit(Navigate("network_query", json!(s.selected)));
                    })))
                    .child(btn("对比会话").disabled(busy).on_click(cx.listener(|s, _, _, cx| {
                        cx.emit(Navigate("semantic_diff", json!(s.selected)));
                    })))
                    .child(btn("AI 应用调试").disabled(busy).on_click(cx.listener(|s, _, _, cx| {
                        cx.emit(Navigate("ai_inspector", json!(s.selected)));
                    })))
                    .child(btn("规则沙盒").disabled(busy).on_click(cx.listener(|s, _, _, cx| {
                        cx.emit(Navigate("rule_preview", json!(s.selected)));
                    })))
                    .child(btn("导出脱敏报告").disabled(busy || active).on_click(cx.listener(|_, _, w, cx| {
                        let view = cx.weak_entity();
                        confirm(
                            "导出脱敏报告",
                            tr("仅导出所选会话的时间和请求状态等元数据。报告不包含地址、报文、备注和截图。").into(),
                            "导出", false, w, cx,
                            move |_, cx| {
                                let _ = view.update(cx, |s, cx| s.send("export", json!({"id":s.selected}), cx));
                            },
                        );
                    })))
                    .children([("rules", "规则快照"), ("assertionResults", "断言结果")].map(|(key, label)| {
                        let value = session[key].clone();
                        btn(label).disabled(value.is_null() || value.as_array().is_some_and(Vec::is_empty))
                            .on_click(move |_, w, cx| open_json(label, &value, w, cx))
                    })),
            )
            .when(!items(&session["evidence"]).is_empty(), |el| {
                el.child(div().flex().items_center().flex_wrap().gap(px(8.)).children(
                    items(&session["evidence"]).iter().map(|attachment| {
                        let id = text(attachment, "id").to_owned();
                        let name = text(attachment, "name").to_owned();
                        Button::new(SharedString::from(format!("save-screenshot-{id}")))
                            .ghost().small().h(px(26.)).max_w(px(215.))
                            .child(div().truncate().child(name.clone()))
                            .tooltip(format!("{} {name}", tr("保存截图")))
                            .accessibility_label(format!("{} {name}", tr("保存截图")))
                            .disabled(busy)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.send("save_attachment", json!({"id":s.selected,"attachmentId":id}), cx);
                            }))
                    }),
                ))
            });
        let count = session["recordCount"].as_u64().unwrap_or_default();
        column()
            .bg(c.surface)
            .child(header)
            .child(
                strip(c)
                    .h(px(32.))
                    .child(format!("{}  {count}", tr("请求记录")))
                    .when(self.missing > 0, |el| {
                        el.child(div().text_color(c.bad).child(format!(
                            "{}  {}",
                            tr("已无法读取的记录"),
                            self.missing
                        )))
                    })
                    .child(div().flex_1())
                    .child(
                        row_button("refresh-records", "\u{e5d5}", tr("刷新").into())
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, _, cx| s.refresh_records(cx))),
                    ),
            )
            .when(self.records.is_empty(), |el| {
                el.child(div().p(px(12.)).text_color(c.muted).child(tr(
                    if self.pending.is_some_and(|(_, action)| action == "records") {
                        "正在读取…"
                    } else {
                        "此会话没有可查看的请求。"
                    },
                )))
            })
            .when(!self.records.is_empty(), |el| {
                el.child(virtual_rows(
                    &self.records_list,
                    list(
                        self.records_list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.record_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }
}

pub(super) fn virtual_rows(state: &ListState, rows: impl IntoElement) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(rows)
        .child(
            div()
                .absolute()
                .inset_0()
                .child(Scrollbar::vertical(state).viewport_from_layout()),
        )
}

impl Render for TestSessions {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let busy = self.pending.is_some();
        let sidebar = div()
            .flex()
            .flex_col()
            .w(px(260.))
            .max_w(relative(0.38))
            .min_w(px(145.))
            .flex_none()
            .min_h_0()
            .bg(c.side)
            .border_r_1()
            .border_color(c.line)
            .child(
                strip(c)
                    .h(px(36.))
                    .child(tr("测试会话"))
                    .child(div().flex_1())
                    .child(
                        row_button("refresh-sessions", "\u{e5d5}", tr("刷新").into())
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
                    )
                    .child(
                        row_button("new-session", "\u{e145}", tr("新建测试会话").into())
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, w, cx| s.select(None, w, cx))),
                    ),
            )
            .when(self.sessions.is_empty(), |el| {
                el.child(div().p(px(12.)).text_color(c.muted).child(tr(if busy {
                    "正在读取…"
                } else {
                    "还没有测试会话。"
                })))
            })
            .when(!self.sessions.is_empty(), |el| {
                el.child(self.session_directory(c, cx))
            });
        column()
            .bg(c.surface)
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.bad)
                        .child(tr_message(&self.error).to_owned()),
                )
            })
            .when(self.saved, |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.ok)
                        .child(tr("已保存")),
                )
            })
            .child(
                div().flex().flex_1().min_h_0().child(sidebar).child(
                    div().flex_1().min_w_0().min_h_0().child(
                        if let Some(session) = self.current() {
                            self.session(session, c, cx)
                        } else {
                            self.form(c, cx)
                        },
                    ),
                ),
            )
    }
}

pub(super) fn open_json(label: &'static str, value: &Value, w: &mut Window, cx: &mut App) {
    let value = serde_json::to_string_pretty(value).unwrap_or_default();
    let editor = cx.new(|cx| {
        EditorState::new(w, cx)
            .language("json")
            .default_value(value)
    });
    w.open_dialog(cx, move |dialog, w, cx| {
        crate::chrome::workspace_dialog(dialog, label, w, cx)
            .width(px(820.).min(w.viewport_size().width - px(48.)))
            .child(
                Editor::new(&editor)
                    .readonly(true)
                    .aria_label(tr(label))
                    .h(px(510.).min(w.viewport_size().height * 0.66)),
            )
    });
}

struct Evidence {
    client: Client,
    row: Row,
    response: bool,
    headers: bool,
    hex: bool,
    request: u64,
    detail: Option<Box<CaptureDetail>>,
    inspector: Entity<Inspector>,
    error: String,
}

impl Evidence {
    fn new(client: Client, row: Row, cx: &mut Context<Self>) -> Self {
        let inspector = cx.new(|_| {
            let mut view = Inspector::default();
            view.archived = true;
            view
        });
        cx.subscribe(
            &inspector,
            |s: &mut Self, view, action: &BodyAction, cx| match action.0 {
                "hex" => {
                    s.hex = !s.hex;
                    s.headers = false;
                    s.read(cx);
                }
                "copy" => {
                    let body = view.read(cx).body.clone();
                    cx.write_to_clipboard(ClipboardItem::new_string(body));
                    view.update(cx, |v, cx| v.copied(usize::MAX, cx));
                }
                _ => {}
            },
        )
        .detach();
        let mut result = Self {
            client,
            row,
            response: true,
            headers: false,
            hex: false,
            request: 0,
            detail: None,
            inspector,
            error: String::new(),
        };
        result.read(cx);
        result
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.request = self.client.id();
        self.detail = None;
        self.error.clear();
        self.client.detail(
            self.request,
            &self.row,
            if self.response {
                Phase::Response
            } else {
                Phase::Request
            },
            0,
            self.hex,
        );
        self.present(cx);
    }

    fn present(&self, cx: &mut Context<Self>) {
        let (content, notice) = match &self.detail {
            None if !self.error.is_empty() => ("", self.error.as_str()),
            None => ("", tr("正在读取…")),
            Some(detail) if self.headers => (detail.original.raw_head.as_str(), ""),
            Some(detail) => detail.original.preview.as_ref().map_or(
                ("", tr("无法读取会话原始报文")),
                |preview| {
                    (
                        preview.body.as_str(),
                        preview.notice.as_deref().unwrap_or_default(),
                    )
                },
            ),
        };
        self.inspector.update(cx, |view, cx| {
            view.url = self.row.url.clone();
            view.response = self.response;
            view.hex = !self.headers
                && (self.hex
                    || self
                        .detail
                        .as_ref()
                        .and_then(|detail| detail.original.preview.as_ref())
                        .is_some_and(|preview| preview.body_kind == "hex"));
            view.load(
                String::new(),
                content.as_bytes().to_vec(),
                notice.to_owned(),
            );
            cx.notify();
        });
        cx.notify();
    }
}

impl Render for Evidence {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let tabs = [(false, "请求"), (true, "响应")].map(|(response, label)| {
            tab(label, self.response == response).on_click(cx.listener(move |s, _, _, cx| {
                if s.response != response {
                    s.response = response;
                    s.read(cx);
                }
            }))
        });
        column()
            .child(
                strip(c).child(
                    div()
                        .truncate()
                        .child(format!("{} {}", self.row.method, self.row.url)),
                ),
            )
            .child(
                strip(c)
                    .h(px(32.))
                    .child(tab_bar("session-evidence-phase", tabs))
                    .child(div().flex_1())
                    .child(
                        btn(if self.headers {
                            "查看正文"
                        } else {
                            "查看报文头"
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.headers = !s.headers;
                            s.present(cx);
                        })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.inspector.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::{HashSet, json, session_tree};

    #[test]
    fn session_tree_keeps_runs_distinct_and_groups_by_full_path() {
        let rows = [
            json!({"id":"new","project":"A/B","version":"C","testCase":"Home"}),
            json!({"id":"other","project":"A","version":"B/C","testCase":"Home"}),
            json!({"id":"old","project":"A/B","version":"C","testCase":"Home"}),
        ];
        let roots = session_tree(&rows, &HashSet::new());
        assert_eq!(roots.len(), 2);
        assert_ne!(roots[0].children[0].id, roots[1].children[0].id);
        let runs = &roots[1].children[0].children[0].children;
        assert_eq!(runs[0].id.as_ref(), "new");
        assert_eq!(runs[1].id.as_ref(), "old");
    }
}
