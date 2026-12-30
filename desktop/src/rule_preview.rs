use crate::{
    Colors, Navigate, column, list_item,
    network_query::session_label,
    settings::{btn, choice, confirm},
    strip, tab, tab_bar,
    test_sessions::{open_json, virtual_rows},
    tr, tr_message,
};
use chrono::{DateTime, Local};
use gpui_kit::{
    component::{
        Disableable,
        button::ButtonVariants,
        input::{Editor, EditorState, Input, InputEvent, InputState},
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
    Draft,
    Candidates,
    Steps,
    Headers,
    Body,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Hit,
    Overlap,
    Conflict,
    Skipped,
}

impl Filter {
    fn matches(self, record: &Value) -> bool {
        match self {
            Self::All => true,
            Self::Hit => record["hit"] == true,
            Self::Overlap => record["overlap"] == true,
            Self::Conflict => record["conflict"] == true,
            Self::Skipped => !items(&record["skippedReasons"]).is_empty(),
        }
    }
}

pub struct RulePreview {
    client: Client,
    source: Entity<EditorState>,
    name: Entity<InputState>,
    saved: Value,
    loaded_draft: bool,
    sessions: Vec<Value>,
    session_id: String,
    result: Value,
    preview_input: Value,
    response_editors: [Entity<EditorState>; 2],
    phase: &'static str,
    view: View,
    filter: Filter,
    candidates: Vec<usize>,
    selected: usize,
    candidate_list: ListState,
    steps_list: ListState,
    active: Value,
    expires: Option<Task<()>>,
    pending: Option<(u64, &'static str)>,
    submitted: Value,
    error: String,
    feedback: &'static str,
}

impl EventEmitter<Navigate> for RulePreview {}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn expiry_label(value: &str) -> String {
    DateTime::parse_from_rfc3339(value).map_or_else(
        |_| value.to_owned(),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    )
}

fn same_draft(left: &Value, right: &Value) -> bool {
    text(left, "source") == text(right, "source")
        && text(left, "sourceName") == text(right, "sourceName")
}

fn preview_is_current(last: &Value, draft: &Value, session_id: &str) -> bool {
    !last.is_null() && last["sessionId"] == session_id && same_draft(last, draft)
}

fn message_value(message: &Value, view: View) -> String {
    if message.is_null() {
        return tr("报文不可用").into();
    }
    if view == View::Body && message["bodyEncoding"] == "binary" {
        return tr("二进制正文").into();
    }
    let part = &message[if view == View::Headers {
        "headers"
    } else {
        "body"
    }];
    match part {
        Value::String(value) => value.clone(),
        Value::Null => tr(if view == View::Headers {
            "头部信息不可用"
        } else {
            "正文不可用"
        })
        .into(),
        _ => serde_json::to_string_pretty(part).unwrap_or_default(),
    }
}

fn skip_reason(reason: &str) -> &str {
    tr_message(match reason {
        "cannotSimulate" => "无法完成离线试算",
        "requestBodyNeededForMatch" => "缺少匹配所需的请求正文",
        "displayScript" | "script" => "跳过脚本执行",
        "breakpoint" => "跳过断点",
        "localFile" => "跳过本地文件读取",
        "hostRouting" => "跳过主机路由",
        "upstreamNotReplayed" => "未重放上游请求",
        "delay" => "跳过延时",
        "requestBodyUnavailable" => "请求正文不可用",
        "responseBodyUnavailable" => "响应正文不可用",
        "captureUnavailable" | "originalRequestUnavailable" | "originalResponseUnavailable" => {
            "原始报文不可用"
        }
        _ => reason,
    })
}

impl RulePreview {
    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = cx.new(|cx| {
            EditorState::new(w, cx)
                .language("rules")
                .searchable(true)
                .line_number(true)
                .soft_wrap(true)
                .scroll_beyond_last_line(Some(1))
        });
        let name = cx.new(|cx| InputState::new(w, cx));
        for subscription in [
            cx.subscribe(&source, |s, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    s.feedback = "";
                    cx.notify();
                }
            }),
            cx.subscribe(&name, |s, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    s.feedback = "";
                    cx.notify();
                }
            }),
        ] {
            subscription.detach();
        }
        Self {
            client,
            source,
            name,
            saved: Value::Null,
            loaded_draft: false,
            sessions: Vec::new(),
            session_id: String::new(),
            result: Value::Null,
            preview_input: Value::Null,
            response_editors: std::array::from_fn(|_| {
                cx.new(|cx| {
                    EditorState::new(w, cx)
                        .language("text")
                        .line_number(true)
                        .searchable(true)
                        .soft_wrap(true)
                })
            }),
            phase: "response",
            view: View::Draft,
            filter: Filter::All,
            candidates: Vec::new(),
            selected: 0,
            candidate_list: ListState::new(0, ListAlignment::Top, px(180.)),
            steps_list: ListState::new(0, ListAlignment::Top, px(180.)),
            active: Value::Null,
            expires: None,
            pending: None,
            submitted: Value::Null,
            error: String::new(),
            feedback: "",
        }
    }

    pub fn open(&mut self, incoming: Value, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(session_id) = incoming.as_str() {
            self.session_id = session_id.to_owned();
        }
        if incoming["source"].is_string() {
            let current = self.draft(cx);
            if !text(&current, "source").is_empty()
                && !same_draft(&current, &self.saved)
                && !same_draft(&current, &incoming)
            {
                let view = cx.weak_entity();
                confirm(
                    "载入规则草稿",
                    tr("载入当前规则会替换预览工作台中尚未保存的草稿。").into(),
                    "载入规则草稿",
                    false,
                    w,
                    cx,
                    move |w, cx| {
                        let _ = view.update(cx, |s, cx| s.set_draft(&incoming, w, cx));
                    },
                );
            } else {
                self.set_draft(&incoming, w, cx);
            }
        }
        self.send("sessions", json!({}), cx);
    }

    fn draft(&self, cx: &App) -> Value {
        json!({"source":self.source.read(cx).value().as_ref(),"sourceName":self.name.read(cx).value().trim()})
    }

    fn set_draft(&mut self, draft: &Value, w: &mut Window, cx: &mut Context<Self>) {
        self.source.update(cx, |source, cx| {
            source.set_value(text(draft, "source"), w, cx)
        });
        self.name.update(cx, |name, cx| {
            name.set_value(text(draft, "sourceName"), w, cx)
        });
        self.view = View::Draft;
        cx.notify();
    }

    fn send(&mut self, action: &'static str, input: Value, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            let request = self.client.id();
            self.pending = Some((request, action));
            if action != "status" {
                self.error.clear();
                self.feedback = "";
            }
            self.submitted = input.clone();
            self.client.send(
                json!({"type":"rule_preview","request":request,"action":action,"input":input}),
            );
            cx.notify();
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let mut input = self.draft(cx);
        if self.session_id.is_empty() || text(&input, "source").trim().is_empty() {
            return;
        }
        input["sessionId"] = json!(self.session_id);
        self.send("run", input, cx);
    }

    fn can_enable(&self, cx: &App) -> bool {
        self.pending.is_none()
            && self.active.is_null()
            && self.result["previewId"].is_string()
            && self.result["canEnable"] != false
            && preview_is_current(&self.preview_input, &self.draft(cx), &self.session_id)
    }

    fn enable(&self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_enable(cx) {
            return;
        }
        let id = text(&self.result, "previewId").to_owned();
        let name = text(&self.preview_input, "sourceName");
        let name = if name.is_empty() {
            tr("规则草稿")
        } else {
            name
        };
        let message = format!(
            "{}\n{}  {}  ·  {}  {}\n\n{}",
            name,
            tr("命中"),
            self.result["hitCount"],
            tr("跳过"),
            self.result["skippedCount"],
            tr("确认后，草稿将在实时抓包中启用 5 分钟。到期后自动移除此临时规则。"),
        );
        let view = cx.weak_entity();
        confirm(
            "临时启用 5 分钟",
            message,
            "临时启用 5 分钟",
            false,
            w,
            cx,
            move |_, cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.can_enable(cx) && s.result["previewId"] == id {
                        s.send("enable", json!({"previewId":id}), cx);
                    }
                });
            },
        );
    }

    fn active_status(&mut self, mut result: Value, cx: &mut Context<Self>) {
        self.active = result["active"].take();
        self.expires = self.active["remainingSeconds"].as_u64().map(|seconds| {
            cx.spawn(async move |view, cx| {
                let mut delay = seconds.max(1);
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(delay))
                        .await;
                    let command = view.update(cx, |s, cx| {
                        if s.pending.is_some() {
                            return false;
                        }
                        s.send("status", json!({}), cx);
                        true
                    });
                    if !matches!(command, Ok(false)) {
                        break;
                    }
                    delay = 1;
                }
            })
        });
    }

    pub fn receive(&mut self, mut message: Value, w: &mut Window, cx: &mut Context<Self>) {
        let Some((request, action)) = self.pending else {
            return;
        };
        if message["request"] != request {
            return;
        }
        self.pending = None;
        let submitted = std::mem::take(&mut self.submitted);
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
                if !self
                    .sessions
                    .iter()
                    .any(|session| session["id"] == self.session_id)
                {
                    self.session_id.clear();
                }
                self.send("status", json!({}), cx);
            }
            "status" | "enable" | "rollback" => {
                self.active_status(result, cx);
                if action == "status" && !self.loaded_draft {
                    self.loaded_draft = true;
                    self.send("load_draft", json!({}), cx);
                }
            }
            "load_draft" => {
                if result["source"].is_string() && same_draft(&self.draft(cx), &Value::Null) {
                    self.set_draft(&result, w, cx);
                }
                self.saved = result;
            }
            "save_draft" => {
                self.saved = submitted;
                self.feedback = "已保存";
            }
            "run" => {
                self.result = result;
                self.preview_input = submitted;
                self.select_filter(Filter::All);
                self.view = View::Candidates;
            }
            "evidence" => cx.emit(Navigate("rule_preview_evidence", result)),
            _ => {}
        }
        cx.notify();
    }

    fn records(&self) -> &[Value] {
        items(&self.result["records"])
    }

    fn select_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.candidates = self
            .records()
            .iter()
            .enumerate()
            .filter_map(|(index, record)| filter.matches(record).then_some(index))
            .collect();
        self.candidate_list.reset(self.candidates.len());
    }

    fn record(&self) -> &Value {
        &self.result["records"][self.selected]
    }

    fn select_record(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.phase = "response";
        self.steps_list.reset(items(&self.record()["steps"]).len());
        self.view = View::Steps;
        cx.notify();
    }

    fn select_detail(
        &mut self,
        phase: &'static str,
        view: View,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.phase = phase;
        self.view = view;
        if matches!(view, View::Headers | View::Body) {
            let record = self.record();
            let values =
                ["original", "preview"].map(|side| message_value(&record[side][phase], view));
            for (editor, value) in self.response_editors.iter().zip(values) {
                editor.update(cx, |editor, cx| editor.set_value(value, w, cx));
            }
        }
        cx.notify();
    }

    fn evidence(&mut self, cx: &mut Context<Self>) {
        self.send(
            "evidence",
            json!({"sessionId":self.preview_input["sessionId"],"recordId":self.record()["id"]}),
            cx,
        );
    }

    fn controls(&self, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        let draft = self.draft(cx);
        let stale = self.result["previewId"].is_string()
            && !preview_is_current(&self.preview_input, &draft, &self.session_id);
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
                    .items_end()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(field(
                        "测试会话",
                        choice(
                            "测试会话",
                            &self.session_id,
                            self.sessions
                                .iter()
                                .map(|session| (text(session, "id").into(), session_label(session)))
                                .collect(),
                            255.,
                            busy,
                            cx,
                            |s, id, _, cx| {
                                s.session_id = id.into();
                                cx.notify();
                            },
                        ),
                    ))
                    .child(field(
                        "草稿名称",
                        Input::new(&self.name)
                            .h(px(30.))
                            .w(px(180.))
                            .aria_label(tr("草稿名称"))
                            .disabled(busy),
                    ))
                    .child(
                        btn("保存草稿")
                            .h(px(30.))
                            .disabled(busy || same_draft(&draft, &self.saved))
                            .on_click(
                                cx.listener(|s, _, _, cx| s.send("save_draft", s.draft(cx), cx)),
                            ),
                    )
                    .child(
                        btn("离线预览规则")
                            .primary()
                            .h(px(30.))
                            .disabled(
                                busy || self.session_id.is_empty()
                                    || text(&draft, "source").trim().is_empty(),
                            )
                            .loading(self.pending.is_some_and(|(_, action)| action == "run"))
                            .on_click(cx.listener(|s, _, _, cx| s.run(cx))),
                    )
                    .child(
                        btn("临时启用 5 分钟")
                            .h(px(30.))
                            .disabled(!self.can_enable(cx))
                            .on_click(cx.listener(|s, _, w, cx| s.enable(w, cx))),
                    ),
            )
            .when(stale, |el| {
                el.child(
                    div()
                        .text_color(c.muted)
                        .child(tr("草稿或会话已更改。重新预览后可临时启用。")),
                )
            })
            .when(!self.active.is_null(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_color(c.focus).child(tr(
                            if self.active["suspended"] == true {
                                "临时规则已暂停"
                            } else {
                                "临时规则生效中"
                            },
                        )))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(text(&self.active, "name").to_owned()),
                        )
                        .child(div().text_color(c.muted).child(format!(
                            "{}  {}",
                            tr("到期时间"),
                            expiry_label(text(&self.active, "expiresAt"))
                        )))
                        .child(btn("撤销临时规则").disabled(busy).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.send("rollback", json!({"id":s.active["id"]}), cx);
                            },
                        ))),
                )
            })
    }

    fn preview_summary(&self, c: Colors) -> Div {
        let scope = text(&self.preview_input, "sessionId");
        let scope = self
            .sessions
            .iter()
            .find(|session| session["id"] == scope)
            .map_or_else(|| scope.to_owned(), session_label);
        let count = |key| self.result[key].as_u64().unwrap_or_default();
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(10.))
            .px(px(12.))
            .py(px(7.))
            .text_color(c.muted)
            .border_b_1()
            .border_color(c.line)
            .child(scope)
            .children(
                [
                    ("会话请求", "total"),
                    ("已评估", "evaluatedCount"),
                    ("命中", "hitCount"),
                    ("重叠", "overlapCount"),
                    ("冲突", "conflictCount"),
                    ("跳过", "skippedCount"),
                ]
                .map(|(label, key)| format!("{}  {}", tr(label), count(key))),
            )
            .when(count("missingCount") > 0, |el| {
                el.child(format!(
                    "{}  {}",
                    tr("已无法读取的记录"),
                    count("missingCount")
                ))
            })
            .when(count("omittedRecordCount") > 0, |el| {
                el.child(format!(
                    "{}  {}",
                    tr("未列出的报告行"),
                    count("omittedRecordCount")
                ))
            })
    }

    fn result_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let tabs = [
            (Filter::All, "所有报告行"),
            (Filter::Hit, "命中"),
            (Filter::Overlap, "重叠"),
            (Filter::Conflict, "冲突"),
            (Filter::Skipped, "跳过"),
        ]
        .map(|(filter, label)| {
            tab(label, filter == self.filter).on_click(cx.listener(move |s, _, _, cx| {
                s.select_filter(filter);
                cx.notify();
            }))
        });
        column()
            .child(self.preview_summary(c))
            .child(strip(c).h(px(34.)).child(tab_bar("preview-filters", tabs)))
            .when(self.candidates.is_empty(), |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("当前筛选下没有预览记录。")),
                )
            })
            .when(!self.candidates.is_empty(), |el| {
                el.child(virtual_rows(
                    &self.candidate_list,
                    list(
                        self.candidate_list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.candidate_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn candidate_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let candidate = self.candidates[index];
        let record = &self.records()[candidate];
        let request = format!("{}  {}", text(record, "method"), text(record, "url"));
        let label = [
            (record["hit"] == true, "命中"),
            (record["overlap"] == true, "重叠"),
            (record["conflict"] == true, "冲突"),
            (!items(&record["skippedReasons"]).is_empty(), "跳过"),
        ]
        .into_iter()
        .filter_map(|(show, label)| show.then(|| tr(label)))
        .collect::<Vec<_>>()
        .join(" · ");
        action_row(
            ("rule-preview-candidate", candidate),
            format!("{request} {label}"),
            cx,
            move |s, _, cx| s.select_record(candidate, cx),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().min_w_0().flex_1().truncate().child(request))
                .child(
                    div()
                        .flex_none()
                        .text_color(if record["conflict"] == true {
                            c.bad
                        } else {
                            c.muted
                        })
                        .child(label),
                ),
        )
    }

    fn step_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let step = &self.record()["steps"][index];
        let name = step["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| text(step, "rule"));
        let phase = tr_message(match text(step, "phase") {
            "request" => "请求",
            "response" => "响应",
            "match" => "匹配",
            other => other,
        });
        let state = tr(if step["state"] == "applied" {
            "已应用"
        } else {
            "已匹配"
        });
        let parts = items(
            &step[if step["state"] == "applied" {
                "parts"
            } else {
                "operations"
            }],
        )
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
        let label = format!("{}  {name}", index + 1);
        action_row(
            ("rule-preview-step", index),
            format!("{label} {phase} {state} {parts}"),
            cx,
            move |s, w, cx| open_json("查看规则执行步骤", &s.record()["steps"][index], w, cx),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(format!("{phase}  ·  {state}  {parts}")),
                ),
        )
    }

    fn detail_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let record = self.record();
        let tabs = [
            (View::Steps, "执行步骤"),
            (View::Headers, "头部信息"),
            (View::Body, "正文"),
        ]
        .map(|(view, label)| {
            tab(label, self.view == view)
                .on_click(cx.listener(move |s, _, w, cx| s.select_detail(s.phase, view, w, cx)))
        });
        let phase_tabs = [("request", "请求"), ("response", "响应")].map(|(phase, label)| {
            tab(label, self.phase == phase)
                .on_click(cx.listener(move |s, _, w, cx| s.select_detail(phase, s.view, w, cx)))
        });
        let skipped = items(&record["skippedReasons"])
            .iter()
            .filter_map(Value::as_str)
            .map(skip_reason)
            .collect::<Vec<_>>()
            .join(" · ");
        let steps = items(&record["steps"]).len();
        let conflicts = items(&record["conflictFields"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        let statuses =
            ["original", "preview"].map(|side| record[side]["response"]["status"].as_u64());
        column()
            .child(self.preview_summary(c))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(btn("返回请求列表").on_click(cx.listener(|s, _, _, cx| {
                        s.view = View::Candidates;
                        cx.notify();
                    })))
                    .child(div().flex_1().min_w_0().truncate().child(format!(
                        "{}  {}",
                        text(record, "method"),
                        text(record, "url")
                    )))
                    .child(
                        btn("原始报文")
                            .disabled(self.pending.is_some() || !record["id"].is_string())
                            .on_click(cx.listener(|s, _, _, cx| s.evidence(cx))),
                    )
                    .when(
                        record["changes"].is_object() || !items(&record["changes"]).is_empty(),
                        |el| {
                            el.child(btn("查看规则改动").on_click(cx.listener(|s, _, w, cx| {
                                open_json("查看规则改动", &s.record()["changes"], w, cx)
                            })))
                        },
                    ),
            )
            .when(
                self.view == View::Steps && statuses.iter().any(Option::is_some),
                |el| {
                    let [original, preview] = statuses
                        .map(|code| code.map_or_else(|| "—".into(), |code| code.to_string()));
                    el.child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .text_color(c.muted)
                            .child(format!(
                                "{} {original}  ·  {} {preview}",
                                tr("原始状态码"),
                                tr("预览状态码")
                            )),
                    )
                },
            )
            .when(!conflicts.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.bad)
                        .child(format!("{}  {conflicts}", tr("互相覆盖的字段"))),
                )
            })
            .when(!skipped.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.bad)
                        .child(skipped),
                )
            })
            .child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("rule-preview-detail", tabs))
                    .child(div().flex_1())
                    .when(self.view != View::Steps, |el| {
                        el.child(tab_bar("rule-preview-message-phase", phase_tabs))
                    }),
            )
            .when(self.view == View::Steps, |el| {
                el.when(steps > 0, |el| {
                    el.child(virtual_rows(
                        &self.steps_list,
                        list(
                            self.steps_list.clone(),
                            cx.processor(move |s, index, _, cx| {
                                s.step_row(index, c, cx).into_any_element()
                            }),
                        )
                        .size_full(),
                    ))
                })
                .when(steps == 0, |el| {
                    el.child(
                        div()
                            .p(px(12.))
                            .text_color(c.muted)
                            .child(tr("此请求没有可展示的规则执行步骤。")),
                    )
                })
            })
            .when(self.view != View::Steps, |el| {
                el.child(
                    div().flex().flex_1().min_h_0().children(
                        [("original", "原始"), ("preview", "预览")]
                            .into_iter()
                            .zip(&self.response_editors)
                            .map(|((side, label), editor)| {
                                let message = &record[side][self.phase];
                                let info = if self.phase == "request" {
                                    format!("{} {}", text(message, "method"), text(message, "url"))
                                        .trim()
                                        .to_owned()
                                } else {
                                    message["status"]
                                        .as_u64()
                                        .map_or_else(|| "—".into(), |status| status.to_string())
                                };
                                column()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .border_r_1()
                                    .border_color(c.line)
                                    .child(
                                        strip(c)
                                            .h(px(32.))
                                            .child(tr(label))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(c.muted)
                                                    .child(info),
                                            )
                                            .when(
                                                message["bodyTruncated"] == true
                                                    && self.view == View::Body,
                                                |el| {
                                                    el.child(
                                                        div()
                                                            .text_color(c.bad)
                                                            .child(tr("正文截断")),
                                                    )
                                                },
                                            )
                                            .when(
                                                message["headersTruncated"] == true
                                                    && self.view == View::Headers,
                                                |el| {
                                                    el.child(
                                                        div()
                                                            .text_color(c.bad)
                                                            .child(tr("头部信息截断")),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        div().flex_1().min_h_0().child(
                                            Editor::new(editor)
                                                .readonly(true)
                                                .bg(c.surface)
                                                .h(relative(1.))
                                                .aria_label(tr(label)),
                                        ),
                                    )
                            }),
                    ),
                )
            })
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
    cx: &Context<RulePreview>,
    click: impl Fn(&mut RulePreview, &mut Window, &mut Context<RulePreview>) + Clone + 'static,
) -> ListItem {
    let activate = click.clone();
    list_item(id)
        .px(px(12.))
        .tab_index(0)
        .accessibility_label(label)
        .on_click(cx.listener(move |s, _, w, cx| click(s, w, cx)))
        .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                activate(s, w, cx);
            }
        }))
}

impl Render for RulePreview {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let tabs = [(View::Draft, "规则草稿"), (View::Candidates, "预览结果")]
            .into_iter()
            .filter(|(view, _)| *view == View::Draft || !self.result.is_null())
            .map(|(view, label)| {
                tab(label, (view == View::Draft) == (self.view == View::Draft)).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.view = view;
                        cx.notify();
                    }),
                )
            });
        column()
            .bg(c.surface)
            .child(self.controls(c, cx))
            .child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("rule-preview-workbench", tabs)),
            )
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.bad)
                        .child(tr_message(&self.error).to_owned()),
                )
            })
            .when(!self.feedback.is_empty() && self.error.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.ok)
                        .child(tr(self.feedback)),
                )
            })
            .child(
                div().flex_1().min_h_0().child(match self.view {
                    View::Draft => column()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(8.))
                                .text_color(c.muted)
                                .child(tr("离线试算仅使用所选会话中已观测的流量。")),
                        )
                        .child(
                            div().flex_1().min_h_0().child(
                                Editor::new(&self.source)
                                    .h(relative(1.))
                                    .bg(c.surface)
                                    .readonly(self.pending.is_some())
                                    .aria_label(tr("规则草稿")),
                            ),
                        ),
                    View::Candidates => self.result_view(c, cx),
                    View::Steps | View::Headers | View::Body => self.detail_view(c, cx),
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::preview_is_current;
    use serde_json::json;

    #[test]
    fn activation_requires_the_previewed_draft_and_session() {
        let preview =
            json!({"source":"example.test statusCode://500","sourceName":"Error","sessionId":"A"});
        let draft = json!({"source":"example.test statusCode://500","sourceName":"Error"});
        assert!(preview_is_current(&preview, &draft, "A"));
        assert!(!preview_is_current(&preview, &draft, "B"));
        assert!(!preview_is_current(
            &preview,
            &json!({"source":"example.test statusCode://404","sourceName":"Error"}),
            "A"
        ));
    }
}
