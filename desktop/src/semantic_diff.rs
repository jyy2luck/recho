use crate::{
    Colors, Navigate, column, list_item,
    network_query::session_label,
    settings::{btn, choice, confirm},
    strip, tab, tab_bar,
    test_sessions::{open_json, virtual_rows},
    tr, tr_message,
};
use gpui_kit::{
    component::{
        Disableable,
        button::ButtonVariants,
        input::{Input, InputState, Textarea, TextareaState},
        list::ListItem,
    },
    prelude::FluentBuilder,
    *,
};
use recho_desktop::Client;
use serde_json::{Value, json};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Groups,
    Rules,
    Pairs,
    Body,
    Headers,
}

pub struct SemanticDiff {
    client: Client,
    sessions: Vec<Value>,
    selected_sessions: [String; 2],
    pair_pointer: Entity<InputState>,
    pair_side: String,
    hosts: [Entity<InputState>; 2],
    pairing_settings: bool,
    detail_settings: bool,
    ignore_paths: Entity<TextareaState>,
    array_keys: Entity<TextareaState>,
    protobuf_schema: Entity<TextareaState>,
    protobuf_type: Entity<InputState>,
    compare: Value,
    detail: Value,
    view: View,
    group: usize,
    selected_records: [String; 2],
    phase: &'static str,
    list: ListState,
    groups_list: ListState,
    pending: Option<(u64, &'static str)>,
    error: String,
}

impl EventEmitter<Navigate> for SemanticDiff {}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn response_assertion(detail: &Value, change: &Value) -> Option<Value> {
    if detail["format"] != "json"
        || detail["phase"] != "response"
        || detail["rightBodyComplete"] != true
        || change["rightValueTruncated"] == true
    {
        return None;
    }
    let path = change["rightPath"]
        .as_str()
        .or_else(|| change["path"].as_str())?;
    let field = format!("/json{path}");
    if change["rightPresent"] == true {
        Some(json!({"field":field,"op":"equals","expected":change.get("right")?}))
    } else if change["leftPath"].is_null() && change["rightPresent"] == false {
        Some(json!({"field":field,"op":"exists","expected":false}))
    } else {
        None
    }
}

fn group_name(group: &Value) -> String {
    format!(
        "{}  {}{}",
        text(group, "method"),
        text(group, "host"),
        text(group, "path")
    )
}

fn comparison_session_label(session: &Value) -> String {
    [
        session_label(session),
        text(session, "device").to_owned(),
        text(session, "environment").to_owned(),
    ]
    .into_iter()
    .filter(|label| !label.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

fn group_observations(group: &Value) -> String {
    items(&group["kinds"])
        .iter()
        .filter_map(|kind| {
            Some(tr(match kind.as_str()? {
                "added" => "新增",
                "missing" => "未观测到",
                "count" => "次数变化",
                "status" => "状态变化",
                "slower" => "变慢",
                "faster" => "变快",
                _ => return None,
            }))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn side_summary(group: &Value, side: usize) -> String {
    let (side, count, statuses, avg) = if side == 0 {
        ("A", "leftCount", "leftStatuses", "leftAvgMs")
    } else {
        ("B", "rightCount", "rightStatuses", "rightAvgMs")
    };
    let statuses = items(&group[statuses])
        .iter()
        .filter_map(Value::as_u64)
        .map(|status| status.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let avg = group[avg]
        .as_f64()
        .map_or_else(|| "—".into(), |avg| format!("{avg:.1} ms"));
    let status = if statuses.is_empty() {
        "—"
    } else {
        statuses.as_str()
    };
    format!(
        "{side}  {} {}  ·  {status}  ·  {} {avg}",
        group[count],
        tr("次请求"),
        tr("平均")
    )
}

fn record_label(row: &Value) -> String {
    let id = row["historyId"]
        .as_u64()
        .or(row["liveId"].as_u64())
        .map_or_else(|| text(row, "id").to_owned(), |number| format!("#{number}"));
    let status = row["status"]
        .as_u64()
        .filter(|status| *status != 0)
        .map_or_else(|| "—".into(), |status| status.to_string());
    format!(
        "{id}  {} {}  ·  {status}",
        text(row, "method"),
        text(row, "url")
    )
}

fn short_id(value: &str) -> &str {
    &value[..value.floor_char_boundary(value.len().min(8))]
}

pub(super) fn value_preview(value: &Value, present: bool) -> String {
    if !present {
        return tr("字段缺失").to_owned();
    }
    match value {
        Value::String(value) if value.len() > 96 => {
            format!("{}…", json!(&value[..value.floor_char_boundary(96)]))
        }
        Value::Object(value) if !value.is_empty() => "{…}".into(),
        Value::Array(value) if !value.is_empty() => "[…]".into(),
        _ => value.to_string(),
    }
}

impl SemanticDiff {
    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            client,
            sessions: Vec::new(),
            selected_sessions: Default::default(),
            pair_pointer: cx.new(|cx| InputState::new(w, cx).placeholder("/data/id")),
            pair_side: "response".into(),
            hosts: std::array::from_fn(|_| cx.new(|cx| InputState::new(w, cx))),
            pairing_settings: false,
            detail_settings: false,
            ignore_paths: cx.new(|cx| {
                TextareaState::new(w, cx)
                    .rows(3)
                    .placeholder("/meta/timestamp")
            }),
            array_keys: cx.new(|cx| {
                TextareaState::new(w, cx)
                    .rows(3)
                    .placeholder(r#"{"/data/items":"id"}"#)
            }),
            protobuf_schema: cx.new(|cx| TextareaState::new(w, cx).rows(4)),
            protobuf_type: cx.new(|cx| InputState::new(w, cx).placeholder("example.Product")),
            compare: Value::Null,
            detail: Value::Null,
            view: View::Groups,
            group: 0,
            selected_records: Default::default(),
            phase: "response",
            list: ListState::new(0, ListAlignment::Top, px(180.)),
            groups_list: ListState::new(0, ListAlignment::Top, px(180.)),
            pending: None,
            error: String::new(),
        }
    }

    pub fn open(&mut self, session: Option<&str>, cx: &mut Context<Self>) {
        if let Some(session) = session {
            if session != self.selected_sessions[0] {
                self.compare = Value::Null;
                self.detail = Value::Null;
                self.view = View::Groups;
            }
            self.selected_sessions[0] = session.to_owned();
            if self.selected_sessions[1] == session {
                self.selected_sessions[1].clear();
            }
        }
        self.send("sessions", json!({}), cx);
    }

    fn send(&mut self, action: &'static str, input: Value, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            let request = self.client.id();
            self.pending = Some((request, action));
            self.error.clear();
            self.client.send(
                json!({"type":"semantic_diff","request":request,"action":action,"input":input}),
            );
            cx.notify();
        }
    }

    fn can_compare(&self) -> bool {
        self.selected_sessions.iter().all(|id| !id.is_empty())
            && self.selected_sessions[0] != self.selected_sessions[1]
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if !self.can_compare() {
            return;
        }
        let [left, right] = self.hosts.each_ref().map(|host| host.read(cx).value());
        let [left, right] = [left.trim(), right.trim()];
        if left.is_empty() != right.is_empty() {
            self.error = "请输入 A 和 B 的主机名。".into();
            cx.notify();
            return;
        }
        let mut input = json!({
            "leftSessionId":self.selected_sessions[0],
            "rightSessionId":self.selected_sessions[1],
            "pairSide":self.pair_side,
        });
        if !left.is_empty() {
            input["hostMappings"] = json!([{"leftHost":left,"rightHost":right}]);
        }
        let pointer = self.pair_pointer.read(cx).value();
        if !pointer.trim().is_empty() {
            input["pairBy"] = json!(pointer.trim());
        }
        self.send("compare", input, cx);
    }

    fn swap(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.selected_sessions.swap(0, 1);
        let [left, right] = self.hosts.each_ref().map(|host| host.read(cx).value());
        self.hosts[0].update(cx, |host, cx| host.set_value(right, w, cx));
        self.hosts[1].update(cx, |host, cx| host.set_value(left, w, cx));
        self.run(cx);
    }

    fn scope(&self, side: usize) -> &str {
        text(
            &self.compare[if side == 0 { "left" } else { "right" }],
            "id",
        )
    }

    fn open_evidence(&mut self, side: usize, cx: &mut Context<Self>) {
        self.send(
            "evidence",
            json!({"sessionId":self.scope(side),"recordId":self.selected_records[side]}),
            cx,
        );
    }

    fn propose(&self, assertion: Value, cx: &mut Context<Self>) {
        cx.emit(Navigate(
            "collection_runner",
            json!({
                "sessionId":self.scope(1), "recordId":self.selected_records[1],
                "canCopy":self.compare["right"]["incognito"] == false, "assertion":assertion,
            }),
        ));
    }

    fn pool_button(&self, cx: &Context<Self>) -> Option<gpui_kit::component::button::Button> {
        let public = ["left", "right"]
            .into_iter()
            .all(|side| self.compare[side]["incognito"] == false);
        let pair = self.selected_records.iter().all(|id| !id.is_empty())
            && self.selected_records[0] != self.selected_records[1];
        (public && pair).then(|| {
            btn("在对比池并排查看")
                .disabled(self.pending.is_some())
                .on_click(cx.listener(|s, _, _, cx| {
                    s.client.send(
                    json!({"type":"save_records","kind":"compare_now","ids":s.selected_records}),
                );
                    cx.emit(Navigate("library", json!("compare")));
                }))
        })
    }

    fn message_input(&self, cx: &App) -> Result<Value, &'static str> {
        let paths = self.ignore_paths.read(cx).value();
        let array_keys = self.array_keys.read(cx).value();
        let protobuf = self.protobuf_schema.read(cx).value();
        let protobuf_type = self.protobuf_type.read(cx).value();
        let mut input = json!({
            "leftSessionId":self.scope(0),
            "rightSessionId":self.scope(1),
            "leftRecordId":self.selected_records[0],
            "rightRecordId":self.selected_records[1],
            "phase":self.phase,
            "ignorePaths":paths.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>(),
        });
        if !array_keys.trim().is_empty() {
            input["arrayKeys"] = serde_json::from_str::<Value>(array_keys.trim())
                .ok()
                .filter(Value::is_object)
                .ok_or("数组键须为 JSON 对象。")?;
        }
        if !protobuf.trim().is_empty() {
            let mut schema = if protobuf.trim_start().starts_with('{') {
                serde_json::from_str::<Value>(protobuf.trim())
                    .ok()
                    .filter(Value::is_object)
                    .ok_or("Protobuf 描述符须为 JSON 对象。")?
            } else {
                json!({"sources":[{"name":"capture.proto","source":protobuf.as_ref()}],"root":"capture.proto"})
            };
            if !protobuf_type.trim().is_empty() {
                schema["message"] = json!(protobuf_type.trim());
            }
            input["protobufSchema"] = schema;
        }
        Ok(input)
    }

    fn request_detail(&mut self, cx: &mut Context<Self>) {
        if self.selected_records.iter().any(String::is_empty) {
            return;
        }
        match self.message_input(cx) {
            Ok(input) => self.send("detail", input, cx),
            Err(error) => {
                self.error = error.into();
                cx.notify();
            }
        }
    }

    pub fn receive(&mut self, mut message: Value, cx: &mut Context<Self>) {
        let Some((request, action)) = self.pending else {
            return;
        };
        if message["request"] != request {
            return;
        }
        self.pending = None;
        if let Some(error) = message["error"]
            .as_str()
            .or_else(|| message["message"].as_str())
        {
            self.error = error.to_owned();
            cx.notify();
            return;
        }
        let result = message["result"].take();
        match action {
            "sessions" => {
                self.sessions = serde_json::from_value(result).unwrap_or_default();
                for id in &mut self.selected_sessions {
                    if !self.sessions.iter().any(|session| session["id"] == *id) {
                        id.clear();
                    }
                }
            }
            "count_assertion" => self.run(cx),
            "compare" => {
                self.compare = result;
                self.detail = Value::Null;
                self.selected_records = Default::default();
                self.groups_list.reset(items(&self.compare["groups"]).len());
                self.view = View::Groups;
            }
            "detail" => {
                self.detail = result;
                let view = if self.view == View::Headers {
                    View::Headers
                } else {
                    View::Body
                };
                self.select_view(view);
            }
            "evidence" => cx.emit(Navigate("semantic_diff_evidence", result)),
            _ => {}
        }
        cx.notify();
    }

    fn current_group(&self) -> &Value {
        &self.compare["groups"][self.group]
    }

    fn select_group(&mut self, group: usize, cx: &mut Context<Self>) {
        self.group = group;
        self.detail = Value::Null;
        self.selected_records = ["leftRecords", "rightRecords"].map(|key| {
            let records = items(&self.current_group()[key]);
            if records.len() == 1 {
                text(&records[0], "id").to_owned()
            } else {
                String::new()
            }
        });
        self.select_view(View::Pairs);
        cx.notify();
    }

    fn select_pair(&mut self, index: usize, cx: &mut Context<Self>) {
        let pair = &self.current_group()["pairs"][index];
        self.selected_records = ["leftId", "rightId"].map(|key| text(pair, key).to_owned());
        self.request_detail(cx);
    }

    fn select_view(&mut self, view: View) {
        self.view = view;
        self.list.reset(
            items(match view {
                View::Groups => return,
                View::Rules => &self.compare["ruleDiff"]["changes"],
                View::Pairs => &self.current_group()["pairs"],
                View::Body => &self.detail["changes"],
                View::Headers => &self.detail["headerChanges"],
            })
            .len(),
        );
    }

    fn controls(&self, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        let session_options = self
            .sessions
            .iter()
            .map(|value| {
                (
                    text(value, "id").to_owned(),
                    comparison_session_label(value),
                )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .border_b_1()
            .border_color(c.line)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(8.))
                    .children(
                        ["会话 A", "会话 B"]
                            .into_iter()
                            .enumerate()
                            .map(|(side, label)| {
                                field(
                                    label,
                                    choice(
                                        label,
                                        &self.selected_sessions[side],
                                        session_options.clone(),
                                        248.,
                                        busy,
                                        cx,
                                        move |s, id, _, cx| {
                                            if s.selected_sessions[side] != id {
                                                s.compare = Value::Null;
                                                s.detail = Value::Null;
                                                s.view = View::Groups;
                                            }
                                            s.selected_sessions[side] = id.into();
                                            cx.notify();
                                        },
                                    ),
                                )
                            }),
                    )
                    .child(
                        btn("交换")
                            .h(px(30.))
                            .disabled(busy || !self.can_compare())
                            .on_click(cx.listener(|s, _, w, cx| s.swap(w, cx))),
                    )
                    .child(
                        btn("配对设置")
                            .h(px(30.))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.pairing_settings = !s.pairing_settings;
                                cx.notify();
                            })),
                    )
                    .child(
                        btn("运行对比")
                            .primary()
                            .h(px(30.))
                            .disabled(busy || !self.can_compare())
                            .loading(self.pending.is_some_and(|(_, action)| action == "compare"))
                            .on_click(cx.listener(|s, _, _, cx| s.run(cx))),
                    ),
            )
            .when(self.pairing_settings, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(8.))
                        .child(field(
                            "业务 ID 路径",
                            Input::new(&self.pair_pointer)
                                .h(px(30.))
                                .w(px(176.))
                                .aria_label(tr("业务 ID 路径"))
                                .disabled(busy),
                        ))
                        .child(field(
                            "配对字段来源",
                            choice(
                                "配对字段来源",
                                &self.pair_side,
                                [("response", "响应"), ("request", "请求")]
                                    .map(|(key, label)| (key.into(), tr(label).into()))
                                    .to_vec(),
                                100.,
                                busy,
                                cx,
                                |s, side, _, cx| {
                                    s.pair_side = side.into();
                                    cx.notify();
                                },
                            ),
                        ))
                        .children(
                            ["A 的主机名", "B 的主机名"]
                                .into_iter()
                                .zip(&self.hosts)
                                .map(|(label, host)| {
                                    field(
                                        label,
                                        Input::new(host)
                                            .h(px(30.))
                                            .w(px(136.))
                                            .aria_label(tr(label))
                                            .disabled(busy),
                                    )
                                }),
                        ),
                )
            })
    }

    fn overview(&self, c: Colors, cx: &Context<Self>) -> Div {
        let groups = items(&self.compare["groups"]);
        let metadata = |side, missing| {
            let session = &self.compare[side];
            let count = session["recordCount"].as_u64().unwrap_or_default();
            let missing = self.compare[missing].as_u64().unwrap_or_default();
            let suffix = if missing > 0 {
                format!("  ·  {} {missing}", tr("已无法读取的记录"))
            } else {
                String::new()
            };
            format!(
                "{}  ·  {count} {}{suffix}",
                comparison_session_label(session),
                tr("次请求")
            )
        };
        column()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(12.))
                    .py(px(8.))
                    .text_color(c.muted)
                    .child(format!("A  {}", metadata("left", "leftMissingCount")))
                    .child(format!("B  {}", metadata("right", "rightMissingCount"))),
            )
            .child(
                strip(c)
                    .h(px(32.))
                    .child(format!("{} ({})", tr("接口"), groups.len()))
                    .when(
                        groups.iter().any(|g| g["expectedCount"].is_number()),
                        |el| {
                            let failed =
                                groups.iter().filter(|g| g["countPassed"] == false).count();
                            let passed = groups.iter().filter(|g| g["countPassed"] == true).count();
                            let pending = groups
                                .iter()
                                .filter(|g| {
                                    g["expectedCount"].is_number() && g["countPassed"].is_null()
                                })
                                .count();
                            el.child(
                                div()
                                    .text_color(if failed > 0 { c.bad } else { c.muted })
                                    .child(format!(
                                        "{}  {} {passed}  ·  {} {failed}  ·  {} {pending}",
                                        tr("次数断言"),
                                        tr("通过"),
                                        tr("失败"),
                                        tr("待确认")
                                    )),
                            )
                        },
                    )
                    .child(div().flex_1())
                    .when_else(
                        self.compare["ruleDiff"].is_object(),
                        |el| {
                            el.child(
                                btn("规则快照差异")
                                    .label(format!(
                                        "{} ({})",
                                        tr("规则快照差异"),
                                        items(&self.compare["ruleDiff"]["changes"]).len()
                                    ))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.select_view(View::Rules);
                                        cx.notify();
                                    })),
                            )
                        },
                        |el| el.child(div().text_color(c.muted).child(tr("缺少规则快照"))),
                    ),
            )
            .when(groups.is_empty(), |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("会话中没有可对比的请求。")),
                )
            })
            .when(!groups.is_empty(), |el| {
                el.child(virtual_rows(
                    &self.groups_list,
                    list(
                        self.groups_list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.group_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn group_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let group = &self.compare["groups"][index];
        let name = group_name(group);
        let observations = group_observations(group);
        let summary = format!("{}  |  {}", side_summary(group, 0), side_summary(group, 1));
        action_row(
            ("semantic-group", index),
            format!("{name} {observations} {summary}"),
            self.pending.is_some(),
            cx,
            move |s, _, cx| s.select_group(index, cx),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(summary),
                )
                .when(!observations.is_empty(), |el| {
                    el.child(div().flex_none().text_color(c.focus).child(observations))
                })
                .when_some(group["expectedCount"].as_u64(), |el, expected| {
                    let (label, color) = match group["countPassed"].as_bool() {
                        Some(true) => ("通过", c.ok),
                        Some(false) => ("失败", c.bad),
                        None => ("待确认", c.muted),
                    };
                    el.child(div().flex_none().text_color(color).child(format!(
                        "{} {expected} · {}",
                        tr("次数断言"),
                        tr(label)
                    )))
                }),
        )
    }

    fn count_assertion(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let group = self.current_group();
        let remove = group["expectedCount"].is_number();
        let input = json!({"id":self.scope(0),"host":group["baselineHost"],"method":group["method"],
            "path":group["path"],"count":group["leftCount"],"remove":remove});
        let label = if remove {
            "移除次数断言"
        } else {
            "保存 A 的次数断言"
        };
        let description = if remove {
            "移除后，再用 A 对比时将不再检查此接口的次数。"
        } else {
            "下次选此会话为 A 时，自动检查 B 的请求次数是否相同。"
        };
        let message = format!(
            "{}  ·  {} {}\n{}",
            group_name(group),
            group["expectedCount"]
                .as_u64()
                .or(group["leftCount"].as_u64())
                .unwrap_or_default(),
            tr("次请求"),
            tr(description)
        );
        let view = cx.weak_entity();
        confirm(label, message, label, remove, w, cx, move |_, cx| {
            let _ = view.update(cx, |s, cx| s.send("count_assertion", input.clone(), cx));
        });
    }

    fn pairs(&self, c: Colors, cx: &Context<Self>) -> Div {
        let group = self.current_group();
        let busy = self.pending.is_some();
        let count = items(&group["pairs"]).len();
        let saved = group["expectedCount"].is_number();
        let private_path = group["leftCount"] == 0
            && self.compare["right"]["incognito"] == true
            && self.compare["left"]["incognito"] != true;
        let can_save = self.compare["left"]["stoppedAt"].is_string()
            && self.compare["leftMissingCount"] == 0
            && !private_path;
        let selected_b = items(&group["rightRecords"])
            .iter()
            .find(|r| r["id"] == self.selected_records[1] && r["pending"] != true);
        let skipped = group["pairingSkipped"].as_u64().unwrap_or_default();
        column()
            .child(
                strip(c)
                    .h(px(34.))
                    .child(btn("返回接口列表").disabled(busy).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.select_view(View::Groups);
                            cx.notify();
                        },
                    )))
                    .child(div().min_w_0().truncate().child(group_name(group))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(6.))
                    .text_color(c.muted)
                    .child(side_summary(group, 0))
                    .child(side_summary(group, 1))
                    .child(btn(if saved { "移除次数断言" } else { "保存 A 的次数断言" })
                        .disabled(busy || (!saved && !can_save))
                        .on_click(cx.listener(|s,_,w,cx|s.count_assertion(w,cx)))) ,
            )
            .when(group["ambiguous"] == true, |el| {
                el.child(div().px(px(12.)).py(px(6.)).text_color(c.bad).child(tr(
                    "部分请求无法唯一配对。可分别查看原始记录或手动选择 A 和 B。",
                )))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .child(
                        div().flex().flex_wrap().items_end().gap(px(8.)).children(
                            ["A 记录", "B 记录"]
                                .into_iter()
                                .enumerate()
                                .map(|(side, label)| {
                                    field(
                                        label,
                                        choice(
                                            label,
                                            &self.selected_records[side],
                                            items(
                                                &group[if side == 0 {
                                                    "leftRecords"
                                                } else {
                                                    "rightRecords"
                                                }],
                                            )
                                            .iter()
                                            .map(|row| (text(row, "id").into(), record_label(row)))
                                            .collect(),
                                            240.,
                                            busy,
                                            cx,
                                            move |s, id, _, cx| {
                                                s.selected_records[side] = id.into();
                                                cx.notify();
                                            },
                                        ),
                                    )
                                }),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(self.raw_buttons(cx))
                            .children(self.pool_button(cx))
                            .when_some(selected_b, |el, row| {
                                el.when_some(row["status"].as_u64().filter(|s| *s > 0), |el,status| {
                                    el.child(btn("断言 B 状态码").disabled(busy).on_click(cx.listener(move |s,_,_,cx| {
                                        s.propose(json!({"field":"status","op":"equals","expected":status}),cx)
                                    })))
                                }).when_some(row["durationMs"].as_u64(), |el,ms| {
                                    el.child(btn("以 B 耗时为上限").disabled(busy).on_click(cx.listener(move |s,_,_,cx| {
                                        s.propose(json!({"field":"durationMs","op":"lessOrEqual","expected":ms}),cx)
                                    })))
                                })
                            })
                            .child(
                                btn("查看两条记录的差异")
                                    .primary()
                                    .disabled(
                                        busy || self.selected_records.iter().any(String::is_empty),
                                    )
                                    .on_click(cx.listener(|s, _, _, cx| s.request_detail(cx))),
                            ),
                    ),
            )
            .child(
                strip(c)
                    .h(px(32.))
                    .child(format!("{} ({count})", tr("已配对请求")))
                    .when(skipped > 0, |el| {
                        el.child(
                            div()
                                .text_color(c.bad)
                                .child(format!("{} ({skipped})", tr("配对字段不可用"))),
                        )
                    }),
            )
            .when(count == 0, |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("没有自动配对的请求。")),
                )
            })
            .when(count > 0, |el| {
                el.child(virtual_rows(
                    &self.list,
                    list(
                        self.list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            let pair = &s.current_group()["pairs"][index];
                            let records = format!(
                                "A {}  ·  B {}",
                                short_id(text(pair, "leftId")),
                                short_id(text(pair, "rightId"))
                            );
                            let key = pair
                                .get("key")
                                .filter(|key| !key.is_null())
                                .map(Value::to_string);
                            action_row(
                                ("semantic-pair", index),
                                records.clone(),
                                s.pending.is_some(),
                                cx,
                                move |s, _, cx| s.select_pair(index, cx),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(records)
                                    .when_some(key, |el, key| {
                                        el.child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(c.muted)
                                                .child(key),
                                        )
                                    }),
                            )
                            .into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn raw_buttons(&self, cx: &Context<Self>) -> [gpui_kit::component::button::Button; 2] {
        ["查看 A 原始报文", "查看 B 原始报文"].map(|label| {
            let side = usize::from(label == "查看 B 原始报文");
            btn(label)
                .disabled(self.pending.is_some() || self.selected_records[side].is_empty())
                .on_click(cx.listener(move |s, _, _, cx| s.open_evidence(side, cx)))
        })
    }

    fn details(&self, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        let changes = items(&self.detail["changes"]).len();
        let headers = items(&self.detail["headerChanges"]).len();
        let current_count = if self.view == View::Headers {
            headers
        } else {
            changes
        };
        let binary_changes = self.detail["binary"]["differentBytes"]
            .as_u64()
            .unwrap_or_default();
        let format = match text(&self.detail, "format") {
            "protobuf" => "Protobuf",
            "json" => "JSON",
            "text" => "文本",
            "binary" => "字节差异",
            _ => "正文不可用",
        };
        let phase = [("request", "请求"), ("response", "响应")].map(|(key, label)| {
            tab(label, self.detail["phase"] == key).on_click(cx.listener(move |s, _, _, cx| {
                if s.pending.is_none() && s.detail["phase"] != key {
                    s.phase = key;
                    s.request_detail(cx);
                }
            }))
        });
        let tabs = [
            (View::Body, "正文差异"),
            (View::Headers, "请求与响应头差异"),
        ]
        .map(|(view, label)| {
            tab(label, view == self.view).on_click(cx.listener(move |s, _, _, cx| {
                s.select_view(view);
                cx.notify();
            }))
        });
        column()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(btn("返回请求配对").disabled(busy).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.select_view(View::Pairs);
                            cx.notify();
                        },
                    )))
                    .children(self.raw_buttons(cx))
                    .children(self.pool_button(cx))
                    .child(btn("正文比较选项").on_click(cx.listener(|s, _, _, cx| {
                        s.detail_settings = !s.detail_settings;
                        cx.notify();
                    })))
                    .child(tab_bar("semantic-phase", phase)),
            )
            .when(self.detail_settings, |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .border_b_1()
                        .border_color(c.line)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    field(
                                        "忽略字段路径，每行一条",
                                        Textarea::new(&self.ignore_paths)
                                            .h(px(62.))
                                            .aria_label(tr("忽略字段路径，每行一条"))
                                            .disabled(busy),
                                    )
                                    .flex_1()
                                    .min_w(px(176.)),
                                )
                                .child(
                                    field(
                                        "数组键（JSON）",
                                        Textarea::new(&self.array_keys)
                                            .h(px(62.))
                                            .aria_label(tr("数组键（JSON）"))
                                            .disabled(busy),
                                    )
                                    .flex_1()
                                    .min_w(px(176.)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    field(
                                        "Protobuf 定义或描述符 JSON",
                                        Textarea::new(&self.protobuf_schema)
                                            .h(px(74.))
                                            .aria_label(tr("Protobuf 定义或描述符 JSON"))
                                            .disabled(busy),
                                    )
                                    .flex_1()
                                    .min_w(px(220.)),
                                )
                                .child(
                                    field(
                                        "Protobuf 消息类型",
                                        Input::new(&self.protobuf_type)
                                            .h(px(30.))
                                            .aria_label(tr("Protobuf 消息类型"))
                                            .disabled(busy),
                                    )
                                    .w(px(168.)),
                                ),
                        )
                        .child(
                            div().flex().justify_end().child(
                                btn("应用比较选项")
                                    .primary()
                                    .disabled(busy)
                                    .on_click(cx.listener(|s, _, _, cx| s.request_detail(cx))),
                            ),
                        ),
                )
            })
            .child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("semantic-content", tabs))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(c.muted)
                            .child(if self.view == View::Headers {
                                format!("{} ({headers})", tr("请求与响应头差异"))
                            } else if self.detail["binary"].is_object() {
                                format!("{} ({binary_changes})", tr(format))
                            } else {
                                format!("{} ({changes})", tr(format))
                            }),
                    )
                    .when(self.detail["partial"] == true, |el| {
                        el.child(div().text_color(c.bad).child(tr("报文不完整")))
                    }),
            )
            .when(!items(&self.detail["ignoredPaths"]).is_empty(), |el| {
                let ignored = self.detail["ignoredPaths"].clone();
                el.child(
                    div().px(px(12.)).py(px(6.)).child(
                        btn("已忽略的字段路径").on_click(move |_, w, cx| {
                            open_json("已忽略的字段路径", &ignored, w, cx)
                        }),
                    ),
                )
            })
            .when(
                !items(&self.detail["notes"]).is_empty() || self.detail["binary"].is_object(),
                |el| {
                    let notes =
                        json!({ "notes":self.detail["notes"], "binary":self.detail["binary"] });
                    el.child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .child(btn("查看比较说明").on_click(move |_, w, cx| {
                                open_json("查看比较说明", &notes, w, cx)
                            })),
                    )
                },
            )
            .when(current_count == 0, |el| {
                el.child(div().p(px(12.)).text_color(c.muted).child(
                    if self.view == View::Body && binary_changes > 0 {
                        format!("{} {binary_changes}", tr("不同字节数"))
                    } else {
                        tr(if self.detail["partial"] == true {
                            "无法确认完整差异。"
                        } else {
                            "没有差异"
                        })
                        .to_owned()
                    },
                ))
            })
            .when(current_count > 0, |el| {
                el.child(virtual_rows(
                    &self.list,
                    list(
                        self.list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.change_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn change_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let section = if self.view == View::Headers {
            "headerChanges"
        } else {
            "changes"
        };
        let change = if self.view == View::Rules {
            &self.compare["ruleDiff"][section][index]
        } else {
            &self.detail[section][index]
        };
        let path = if self.view == View::Headers {
            text(change, "name")
        } else {
            text(change, "path")
        };
        let path = if path.is_empty() { "/" } else { path }.to_owned();
        let left = value_preview(&change["left"], change["leftPresent"] == true);
        let right = value_preview(&change["right"], change["rightPresent"] == true);
        let (kind, color) = match text(change, "kind") {
            "added" => ("新增", c.ok),
            "removed" => ("移除", c.bad),
            _ => ("已更改", c.focus),
        };
        action_row(
            ("semantic-change", index),
            format!("{path}, A {left}, B {right}"),
            false,
            cx,
            move |s, w, cx| {
                let source = if s.view == View::Rules {
                    &s.compare["ruleDiff"]
                } else {
                    &s.detail
                };
                open_json("查看字段差异", &source[section][index], w, cx);
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().min_w_0().flex_1().truncate().child(path))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(c.muted)
                        .child(format!("A  {left}")),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(c.muted)
                        .child(format!("B  {right}")),
                )
                .child(div().flex_none().text_color(color).child(tr(kind)))
                .when(self.view == View::Body, |el| {
                    el.when_some(response_assertion(&self.detail, change), |el, assertion| {
                        el.child(
                            gpui_kit::component::button::Button::new(("diff-assert", index))
                                .label(tr("用 B 生成断言"))
                                .accessibility_label(tr("用 B 生成断言"))
                                .h(px(26.))
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    s.propose(assertion.clone(), cx);
                                })),
                        )
                    })
                }),
        )
    }
}

fn field(label: &'static str, input: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(tr(label))
        .child(input)
}

fn action_row(
    id: impl Into<ElementId>,
    label: String,
    disabled: bool,
    cx: &Context<SemanticDiff>,
    action: impl Fn(&mut SemanticDiff, &mut Window, &mut Context<SemanticDiff>) + Clone + 'static,
) -> ListItem {
    let activate = action.clone();
    list_item(id)
        .px(px(12.))
        .tab_index(0)
        .disabled(disabled)
        .accessibility_label(label)
        .on_click(cx.listener(move |s, _, w, cx| action(s, w, cx)))
        .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
            if !disabled && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                activate(s, w, cx);
            }
        }))
}

impl Render for SemanticDiff {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        column()
            .bg(c.surface)
            .child(self.controls(c, cx))
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.bad)
                        .child(tr_message(&self.error).to_owned()),
                )
            })
            .when(
                self.pending.is_some_and(|(_, action)| action == "detail"),
                |el| {
                    el.child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .text_color(c.muted)
                            .child(tr("正在读取…")),
                    )
                },
            )
            .child(
                div().flex_1().min_h_0().child(match self.view {
                    View::Groups if self.compare.is_null() => div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr(if self.sessions.len() < 2 {
                            "记录两次测试会话后可运行对比。"
                        } else {
                            "选择 A 和 B 两次会话以运行对比。"
                        })),
                    View::Groups => self.overview(c, cx),
                    View::Rules => column()
                        .child(
                            strip(c)
                                .h(px(34.))
                                .child(btn("返回接口列表").on_click(cx.listener(|s, _, _, cx| {
                                    s.select_view(View::Groups);
                                    cx.notify();
                                })))
                                .child(tr("规则快照差异"))
                                .when(self.compare["ruleDiff"]["partial"] == true, |el| {
                                    el.child(div().text_color(c.bad).child(tr("仅显示部分差异")))
                                }),
                        )
                        .when_else(
                            items(&self.compare["ruleDiff"]["changes"]).is_empty(),
                            |el| el.child(div().p(px(12.)).child(tr("没有差异"))),
                            |el| {
                                el.child(virtual_rows(
                                    &self.list,
                                    list(
                                        self.list.clone(),
                                        cx.processor(move |s, i, _, cx| {
                                            s.change_row(i, c, cx).into_any_element()
                                        }),
                                    )
                                    .size_full(),
                                ))
                            },
                        ),
                    View::Pairs => self.pairs(c, cx),
                    View::Body | View::Headers => self.details(c, cx),
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{response_assertion, value_preview};

    #[test]
    fn semantic_diff_generates_typed_response_assertions_only_for_complete_values() {
        let mut detail = json!({"format":"json","phase":"response","rightBodyComplete":true});
        let mut change =
            json!({"path":"/items/no","rightPath":"/items/1/id","right":null,"rightPresent":true});
        let value = response_assertion(&detail, &change).unwrap();
        assert_eq!(
            value,
            json!({"field":"/json/items/1/id","op":"equals","expected":null})
        );
        change["rightValueTruncated"] = json!(true);
        assert!(response_assertion(&detail, &change).is_none());
        change = json!({"path":"/code","rightPresent":false});
        assert_eq!(
            response_assertion(&detail, &change).unwrap(),
            json!({"field":"/json/code","op":"exists","expected":false})
        );
        change["leftPath"] = json!("/items/1");
        assert!(response_assertion(&detail, &change).is_none());
        detail["phase"] = json!("request");
        assert!(
            response_assertion(
                &detail,
                &json!({"path":"/id","rightPresent":true,"right":0})
            )
            .is_none()
        );
    }
    use serde_json::json;

    #[test]
    fn displays_distinct_scalar_values_and_missing_fields() {
        assert_eq!(value_preview(&json!(0), true), "0");
        assert_eq!(value_preview(&json!("0"), true), r#""0""#);
        assert_eq!(value_preview(&json!(null), true), "null");
        assert_ne!(value_preview(&json!(null), false), "null");
    }
}
