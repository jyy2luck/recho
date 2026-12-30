use crate::{
    Colors, Navigate, column, list_item,
    network_query::session_label,
    row_button,
    settings::{btn, choice},
    strip, tab, tab_bar,
    test_sessions::{open_json, virtual_rows},
    tr, tr_message,
};
use chrono::{DateTime, Local};
use gpui_kit::{
    component::{
        Disableable, WindowExt,
        button::ButtonVariants,
        input::{Input, InputState},
        list::ListItem,
    },
    prelude::FluentBuilder,
    *,
};
use recho_desktop::Client;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Messages,
    Tools,
    Stream,
    Usage,
    Original,
    Unassociated,
}

#[derive(Clone)]
struct Rate {
    currency: String,
    version: String,
    unit: u64,
    input: f64,
    output: f64,
}

impl Rate {
    fn cost(&self, usage: &Value) -> Option<f64> {
        let input = usage["inputTokens"].as_u64()?;
        let output = usage["outputTokens"].as_u64()?;
        let unit = self.unit as f64;
        let cost = (input as f64 / unit) * self.input + (output as f64 / unit) * self.output;
        cost.is_finite().then_some(cost)
    }
}

pub struct AiInspector {
    client: Client,
    sessions: Vec<Value>,
    session_id: String,
    result: Value,
    selected: usize,
    matching: Vec<usize>,
    view: View,
    streams_list: ListState,
    event_list: ListState,
    rates: HashMap<(String, String), Rate>,
    pending: Option<(u64, &'static str)>,
    error: String,
    copied: Option<Task<()>>,
}

impl EventEmitter<Navigate> for AiInspector {}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn milliseconds(value: &Value) -> String {
    value
        .as_f64()
        .filter(|time| time.is_finite() && *time >= 0.)
        .map_or_else(
            || tr("未知").into(),
            |time| {
                if time.fract() == 0. {
                    format!("{time:.0} ms")
                } else {
                    format!("{time:.1} ms")
                }
            },
        )
}

fn tokens(value: &Value) -> String {
    value
        .as_u64()
        .map_or_else(|| tr("未知").into(), |tokens| tokens.to_string())
}

fn display_model(stream: &Value) -> String {
    let model = stream["model"]
        .as_str()
        .filter(|model| !model.is_empty())
        .unwrap_or(tr("未知模型"));
    let provider = text(stream, "provider");
    if provider.is_empty() {
        model.to_owned()
    } else {
        format!("{provider} · {model}")
    }
}

fn rate_key(stream: &Value) -> Option<(String, String)> {
    let model = stream["model"].as_str().filter(|value| !value.is_empty())?;
    Some((text(stream, "provider").into(), model.into()))
}

fn local_time(value: &str) -> String {
    DateTime::parse_from_rfc3339(value).map_or_else(
        |_| value.to_owned(),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    )
}

fn input_context(stream: &Value) -> Vec<&Value> {
    items(&stream["messages"])
        .iter()
        .filter(|message| message["direction"] == "input")
        .collect()
}

fn input_key(stream: &Value) -> Option<&Value> {
    let key = &stream["inputKey"];
    (key.is_u64() || key.as_str().is_some_and(|key| !key.is_empty())).then_some(key)
}

fn context_additions(streams: &[Value], selected: usize) -> Option<Vec<&Value>> {
    let current = streams.get(selected)?;
    input_key(current)?;
    let previous = if let Some(id) = current["previousStreamId"].as_str() {
        streams.iter().find(|stream| stream["id"] == id)?
    } else {
        let conversation = current["conversationId"].as_str()?;
        let started = DateTime::parse_from_rfc3339(current["startedAt"].as_str()?).ok()?;
        streams
            .iter()
            .filter(|stream| {
                stream["provider"] == current["provider"]
                    && stream["conversationId"] == conversation
            })
            .filter_map(|stream| {
                let time = DateTime::parse_from_rfc3339(stream["startedAt"].as_str()?).ok()?;
                (time < started).then_some((time, stream))
            })
            .max_by_key(|(time, _)| *time)?
            .1
    };
    if previous["id"] == current["id"] {
        return None;
    }
    input_key(previous)?;
    let earlier = input_context(previous);
    let mut latest = input_context(current);
    if earlier.is_empty()
        || earlier.len() > latest.len()
        || earlier.iter().zip(&latest).any(|(a, b)| {
            a["role"] != b["role"] || !a["text"].is_string() || a["text"] != b["text"]
        })
    {
        return None;
    }
    Some(latest.split_off(earlier.len()))
}

impl AiInspector {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            sessions: Vec::new(),
            session_id: String::new(),
            result: Value::Null,
            selected: 0,
            matching: Vec::new(),
            view: View::Messages,
            streams_list: ListState::new(0, ListAlignment::Top, px(180.)),
            event_list: ListState::new(0, ListAlignment::Top, px(180.)),
            rates: HashMap::new(),
            pending: None,
            error: String::new(),
            copied: None,
        }
    }

    pub fn open(&mut self, session_id: Option<&str>, cx: &mut Context<Self>) {
        if let Some(id) = session_id {
            self.session_id = id.to_owned();
        }
        self.send("sessions", json!({}), cx);
    }

    fn send(&mut self, action: &'static str, input: Value, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            let request = self.client.id();
            self.pending = Some((request, action));
            self.error.clear();
            self.client.send(
                json!({"type":"ai_inspector","action":action,"request":request,"input":input}),
            );
            cx.notify();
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
                if !self
                    .sessions
                    .iter()
                    .any(|session| session["id"] == self.session_id)
                {
                    self.session_id.clear();
                }
            }
            "inspect" => {
                self.result = result;
                self.streams_list
                    .reset(items(&self.result["streams"]).len());
                self.select_invocation(0);
                if items(&self.result["streams"]).is_empty()
                    && !items(&self.result["unassociated"]).is_empty()
                {
                    self.select_view(View::Unassociated);
                }
            }
            "evidence" => cx.emit(Navigate("ai_inspector_evidence", result)),
            _ => {}
        }
        cx.notify();
    }

    fn selected_stream(&self) -> &Value {
        &self.result["streams"][self.selected]
    }

    fn select_invocation(&mut self, index: usize) {
        self.selected = index;
        self.matching = input_key(self.selected_stream())
            .map(|key| {
                items(&self.result["streams"])
                    .iter()
                    .enumerate()
                    .filter_map(|(index, stream)| (input_key(stream) == Some(key)).then_some(index))
                    .collect()
            })
            .unwrap_or_default();
        self.select_view(View::Messages);
    }

    fn entries(&self) -> &[Value] {
        let stream = self.selected_stream();
        items(match self.view {
            View::Messages => &stream["messages"],
            View::Tools => &stream["tools"],
            View::Stream => &stream["events"],
            View::Usage => &Value::Null,
            View::Original => &stream["recordIds"],
            View::Unassociated => &self.result["unassociated"],
        })
    }

    fn select_view(&mut self, view: View) {
        self.view = view;
        self.event_list.reset(if view == View::Usage {
            self.matching.len()
        } else {
            self.entries().len()
        });
    }

    fn evidence(&mut self, record_id: &str, cx: &mut Context<Self>) {
        self.send(
            "evidence",
            json!({"sessionId":self.result["session"]["id"],"recordId":record_id}),
            cx,
        );
    }

    fn copy_summary(&mut self, cx: &mut Context<Self>) {
        let session = self.result["session"]["id"]
            .as_str()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .map(|id| id.to_string());
        let data = json!({
            "sessionId": session,
            "invocation": recho_core::native::ai_stream_summary(self.selected_stream().clone()),
        });
        let json = serde_json::to_string_pretty(&data).unwrap_or_default();
        let prompt = format!(
            "{}\n\n{json}",
            tr(
                "请根据下列脱敏证据概括已观测到的延迟、用量和未完成事件。明确列出缺失的指标，避免推断未观测到的原因。"
            )
        );
        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
        self.copied = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(2))
                .await;
            let _ = view.update(cx, |s, cx| {
                s.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn edit_rate(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = rate_key(self.selected_stream()) else {
            return;
        };
        let saved = self.rates.get(&key).cloned();
        let view = cx.weak_entity();
        let values = saved.map_or_else(
            || {
                [
                    String::new(),
                    String::new(),
                    "1000000".into(),
                    String::new(),
                    String::new(),
                ]
            },
            |rate| {
                [
                    rate.currency,
                    rate.version,
                    rate.unit.to_string(),
                    rate.input.to_string(),
                    rate.output.to_string(),
                ]
            },
        );
        let rate = cx.new(|cx| RateEditor {
            fields: values.map(|value| cx.new(|cx| InputState::new(w, cx).default_value(value))),
            view,
            key,
            invalid: false,
        });
        w.open_dialog(cx, move |dialog, w, cx| {
            crate::chrome::style_dialog(dialog, w, cx, false)
                .centered()
                .width(px(440.))
                .title(tr("设置模型费率"))
                .child(rate.clone())
        });
    }

    fn cost(&self, stream: &Value) -> String {
        rate_key(stream)
            .and_then(|key| self.rates.get(&key))
            .and_then(|rate| {
                rate.cost(&stream["usage"])
                    .map(|cost| format!("{} {cost:.6}", rate.currency))
            })
            .unwrap_or_else(|| tr("未知").into())
    }

    fn invocation_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let stream = &self.result["streams"][index];
        let model = display_model(stream);
        let time = milliseconds(&stream["durationMs"]);
        let selected = self.view != View::Unassociated && self.selected == index;
        action_row(
            ("ai-invocation", index),
            format!("{model} {time}"),
            self.pending.is_some(),
            cx,
            move |s, _, cx| {
                s.select_invocation(index);
                cx.notify();
            },
        )
        .selected(selected)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().min_w_0().truncate().child(model))
                .child(
                    div()
                        .flex_none()
                        .text_color(if stream["complete"] == false {
                            c.bad
                        } else {
                            c.muted
                        })
                        .child(if stream["complete"] == false {
                            tr("流未完成").to_owned()
                        } else {
                            time
                        }),
                ),
        )
    }

    fn header(&self, stream: &Value, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(c.line)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(display_model(stream)),
                    )
                    .child(
                        div()
                            .text_color(c.muted)
                            .child(local_time(text(stream, "startedAt"))),
                    )
                    .when(stream["complete"] == false, |el| {
                        el.child(div().text_color(c.bad).child(tr("流未完成")))
                    })
                    .child(div().flex_1())
                    .child(
                        btn(if self.copied.is_some() {
                            "已复制"
                        } else {
                            "复制脱敏摘要提示词"
                        })
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, _, cx| s.copy_summary(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .text_color(c.muted)
                    .children(
                        [
                            ("总耗时", "durationMs"),
                            ("首字节", "firstByteMs"),
                            ("首段文本", "firstTextMs"),
                            ("首 Token", "firstTokenMs"),
                        ]
                        .map(|(label, key)| {
                            format!("{}  {}", tr(label), milliseconds(&stream[key]))
                        }),
                    ),
            )
            .when(!items(&stream["warnings"]).is_empty(), |el| {
                let warnings = stream["warnings"].clone();
                el.child(
                    btn("查看采集说明")
                        .on_click(move |_, w, cx| open_json("查看采集说明", &warnings, w, cx)),
                )
            })
    }

    fn usage(&self, stream: &Value, c: Colors, cx: &Context<Self>) -> Div {
        let quote = rate_key(stream).and_then(|key| self.rates.get(&key));
        let summary = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(format!(
                        "{}  {}",
                        tr("输入 Token"),
                        tokens(&stream["usage"]["inputTokens"])
                    ))
                    .child(format!(
                        "{}  {}",
                        tr("输出 Token"),
                        tokens(&stream["usage"]["outputTokens"])
                    ))
                    .child(format!("{}  {}", tr("估算费用"), self.cost(stream)))
                    .child(div().flex_1())
                    .child(
                        btn("设置模型费率")
                            .disabled(rate_key(stream).is_none())
                            .on_click(cx.listener(|s, _, w, cx| s.edit_rate(w, cx))),
                    ),
            )
            .when_some(quote, |el, rate| {
                el.child(div().text_color(c.muted).child(format!(
                    "{}  {}  ·  {}  {}  ·  {}  {} / {} {}  ·  {}  {} / {} {}",
                    tr("币种"),
                    rate.currency,
                    tr("费率版本"),
                    rate.version,
                    tr("输入单价"),
                    rate.input,
                    rate.unit,
                    "Token",
                    tr("输出单价"),
                    rate.output,
                    rate.unit,
                    "Token",
                )))
            });
        column()
            .child(summary)
            .child(strip(c).h(px(32.)).child(tr("相同输入的模型调用")))
            .when(self.matching.len() < 2, |el| {
                el.child(div().p(px(12.)).text_color(c.muted).child(tr(
                    if input_key(stream).is_some() {
                        "此会话中没有其他相同输入的调用。"
                    } else {
                        "输入证据不足，无法匹配模型调用。"
                    },
                )))
            })
            .when(self.matching.len() >= 2, |el| {
                el.child(virtual_rows(
                    &self.event_list,
                    list(
                        self.event_list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            let target = s.matching[index];
                            let stream = &s.result["streams"][target];
                            let model = display_model(stream);
                            let summary = format!(
                                "{}  ·  {} {} / {} {}  ·  {}",
                                milliseconds(&stream["durationMs"]),
                                tr("输入"),
                                tokens(&stream["usage"]["inputTokens"]),
                                tr("输出"),
                                tokens(&stream["usage"]["outputTokens"]),
                                s.cost(stream)
                            );
                            action_row(
                                ("ai-matching-model", index),
                                format!("{model} {summary}"),
                                s.pending.is_some(),
                                cx,
                                move |s, _, cx| {
                                    s.select_invocation(target);
                                    s.select_view(View::Usage);
                                    cx.notify();
                                },
                            )
                            .selected(target == s.selected)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().flex_1().min_w_0().truncate().child(model))
                                    .child(div().text_color(c.muted).child(summary)),
                            )
                            .into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn event_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let entry = &self.entries()[index];
        let original = self.view == View::Original;
        let record = if original {
            entry.as_str().unwrap_or_default()
        } else {
            text(entry, "recordId")
        };
        let label = match self.view {
            View::Messages => format!(
                "{}  ·  {}",
                tr(if entry["direction"] == "input" {
                    "输入"
                } else {
                    "输出"
                }),
                text(entry, "role")
            ),
            View::Tools => entry["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| text(entry, "id"))
                .to_owned(),
            View::Stream | View::Unassociated => text(entry, "kind").to_owned(),
            View::Original => record.to_owned(),
            View::Usage => unreachable!(),
        };
        let time = match self.view {
            View::Tools => format!(
                "{}  ·  {}",
                milliseconds(&entry["startedMs"]),
                milliseconds(&entry["durationMs"])
            ),
            View::Stream | View::Unassociated => milliseconds(&entry["elapsedMs"]),
            _ => String::new(),
        };
        let preview = match self.view {
            View::Tools => text(entry, "status"),
            View::Messages | View::Stream | View::Unassociated => text(entry, "text"),
            _ => "",
        };
        let record = record.to_owned();
        let open_record = record.clone();
        let result_record = text(entry, "resultRecordId").to_owned();
        let busy = self.pending.is_some();
        let raw = (!original && !record.is_empty()).then(|| {
            row_button(
                ("ai-open-original", index),
                "\u{e89e}",
                tr("原始报文").into(),
            )
            .disabled(busy)
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.evidence(&record, cx);
            }))
        });
        let result = (!result_record.is_empty()).then(|| {
            btn("工具结果原文")
                .disabled(busy)
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.evidence(&result_record, cx);
                }))
        });
        action_row(
            ("ai-evidence-row", index),
            format!("{label} {time}"),
            busy,
            cx,
            move |s, w, cx| {
                if original {
                    s.evidence(&open_record, cx);
                } else if let Some(value) = s.entries().get(index) {
                    open_json("查看已观测事件", value, w, cx);
                }
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .w_full()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .max_w(relative(0.65))
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(preview.to_owned()),
                )
                .child(div().flex_none().text_color(c.muted).child(time))
                .children(raw)
                .children(result),
        )
    }

    fn events(&self, c: Colors, cx: &Context<Self>) -> Div {
        let count = self.entries().len();
        let additions = (self.view == View::Messages)
            .then(|| context_additions(items(&self.result["streams"]), self.selected))
            .flatten();
        column()
            .when(self.view == View::Messages, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.muted)
                        .child(if let Some(added) = &additions {
                            format!("{}  {}", tr("本轮新增的已观测输入"), added.len())
                        } else {
                            tr("未观测到可对齐的上一轮上下文。").to_owned()
                        })
                        .when_some(
                            additions.filter(|items| !items.is_empty()),
                            |el, additions| {
                                let value = json!(additions);
                                el.child(btn("查看新增上下文").on_click(move |_, w, cx| {
                                    open_json("查看新增上下文", &value, w, cx)
                                }))
                            },
                        ),
                )
            })
            .when(count == 0, |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("此次选择没有可查看的观测记录。")),
                )
            })
            .when(count > 0, |el| {
                el.child(virtual_rows(
                    &self.event_list,
                    list(
                        self.event_list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.event_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn result_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let streams = items(&self.result["streams"]);
        let count = items(&self.result["unassociated"]).len();
        let missing = self.result["missingCount"].as_u64().unwrap_or_default();
        let skipped = self.result["skippedCount"].as_u64().unwrap_or_default();
        let sidebar = div()
            .flex()
            .flex_col()
            .min_w(px(145.))
            .w(px(280.))
            .max_w(relative(0.36))
            .min_h_0()
            .flex_none()
            .bg(c.side)
            .border_r_1()
            .border_color(c.line)
            .child(
                strip(c)
                    .h(px(34.))
                    .child(format!("{} ({})", tr("模型调用"), streams.len())),
            )
            .when(!streams.is_empty(), |el| {
                el.child(virtual_rows(
                    &self.streams_list,
                    list(
                        self.streams_list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.invocation_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
            .when(streams.is_empty(), |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("没有已识别的模型调用。")),
                )
            })
            .when(count > 0, |el| {
                el.child(
                    strip(c).h(px(40.)).child(
                        gpui_kit::component::button::Button::new("ai-unassociated")
                            .label(format!("{} ({count})", tr("未关联事件")))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.select_view(View::Unassociated);
                                cx.notify();
                            })),
                    ),
                )
            });
        let panel = if self.view == View::Unassociated {
            column()
                .child(
                    strip(c)
                        .h(px(34.))
                        .child(format!("{} ({count})", tr("未关联事件"))),
                )
                .child(div().flex_1().min_h_0().child(self.events(c, cx)))
        } else if let Some(stream) = streams.get(self.selected) {
            let tabs = [
                (View::Messages, "消息"),
                (View::Tools, "工具"),
                (View::Stream, "流"),
                (View::Usage, "用量"),
                (View::Original, "原文"),
            ]
            .map(|(view, label)| {
                tab(label, self.view == view).on_click(cx.listener(move |s, _, _, cx| {
                    s.select_view(view);
                    cx.notify();
                }))
            });
            column()
                .child(self.header(stream, c, cx))
                .child(
                    strip(c)
                        .h(px(34.))
                        .child(tab_bar("ai-inspector-detail", tabs)),
                )
                .child(div().flex_1().min_h_0().child(if self.view == View::Usage {
                    self.usage(stream, c, cx)
                } else {
                    self.events(c, cx)
                }))
        } else {
            column().child(
                div()
                    .p(px(12.))
                    .text_color(c.muted)
                    .child(tr("此会话中没有可显示的 AI 调试证据。")),
            )
        };
        column()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.line)
                    .text_color(c.muted)
                    .child(session_label(&self.result["session"]))
                    .when(missing > 0, |el| {
                        el.child(format!("{}  {missing}", tr("已无法读取的记录")))
                    })
                    .when(skipped > 0, |el| {
                        el.child(format!("{}  {skipped}", tr("已跳过的记录")))
                    })
                    .when(!items(&self.result["warnings"]).is_empty(), |el| {
                        let notes = self.result["warnings"].clone();
                        el.child(
                            btn("查看采集说明")
                                .on_click(move |_, w, cx| open_json("查看采集说明", &notes, w, cx)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(sidebar)
                    .child(div().flex_1().min_w_0().min_h_0().child(panel)),
            )
    }
}

fn action_row(
    id: impl Into<ElementId>,
    label: String,
    disabled: bool,
    cx: &Context<AiInspector>,
    click: impl Fn(&mut AiInspector, &mut Window, &mut Context<AiInspector>) + Clone + 'static,
) -> ListItem {
    let activate = click.clone();
    list_item(id)
        .px(px(12.))
        .disabled(disabled)
        .tab_index(0)
        .accessibility_label(label)
        .on_click(cx.listener(move |s, _, w, cx| click(s, w, cx)))
        .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
            if !disabled && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                activate(s, w, cx);
            }
        }))
}

impl Render for AiInspector {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let busy = self.pending.is_some();
        column()
            .bg(c.surface)
            .child(
                strip(c)
                    .h(px(42.))
                    .child(tr("测试会话"))
                    .child(choice(
                        "测试会话",
                        &self.session_id,
                        self.sessions
                            .iter()
                            .map(|session| (text(session, "id").into(), session_label(session)))
                            .collect(),
                        260.,
                        busy,
                        cx,
                        |s, id, _, cx| {
                            s.session_id = id.into();
                            cx.notify();
                        },
                    ))
                    .child(
                        btn("分析会话")
                            .primary()
                            .disabled(busy || self.session_id.is_empty())
                            .loading(self.pending.is_some_and(|(_, action)| action == "inspect"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.send("inspect", json!({"sessionId":s.session_id}), cx)
                            })),
                    ),
            )
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.bad)
                        .child(tr_message(&self.error).to_owned()),
                )
            })
            .child(div().flex_1().min_h_0().child(if self.result.is_null() {
                div()
                    .p(px(12.))
                    .text_color(c.muted)
                    .child(tr("选择测试会话以查看已捕获的模型调用。"))
            } else {
                self.result_view(c, cx)
            }))
    }
}

struct RateEditor {
    fields: [Entity<InputState>; 5],
    view: WeakEntity<AiInspector>,
    key: (String, String),
    invalid: bool,
}

impl RateEditor {
    fn read(&self, cx: &App) -> Option<Rate> {
        let [currency, version, unit, input, output] =
            self.fields.each_ref().map(|field| field.read(cx).value());
        let currency = currency.trim().to_ascii_uppercase();
        let version = version.trim().to_owned();
        let unit = unit.trim().parse::<u64>().ok().filter(|unit| *unit > 0)?;
        let price = |value: &str| {
            value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|price| price.is_finite() && *price >= 0.)
        };
        if currency.len() != 3
            || !currency.bytes().all(|c| c.is_ascii_uppercase())
            || version.is_empty()
        {
            return None;
        }
        Some(Rate {
            currency,
            version,
            unit,
            input: price(&input)?,
            output: price(&output)?,
        })
    }
}

impl Render for RateEditor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_color(c.muted)
                    .child(tr("费率在当前工作台使用，关闭 Recho 后清除。")),
            )
            .children(
                [
                    "币种",
                    "费率版本",
                    "每计费单位的 Token 数",
                    "输入单价",
                    "输出单价",
                ]
                .into_iter()
                .zip(&self.fields)
                .map(|(label, field)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(tr(label))
                        .child(Input::new(field).h(px(30.)).aria_label(tr(label)))
                }),
            )
            .when(self.invalid, |el| {
                el.child(
                    div()
                        .text_color(c.bad)
                        .child(tr("填写三字母币种、费率版本、正整数计费单位和非负单价。")),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(btn("取消").on_click(|_, w, cx| w.close_dialog(cx)))
                    .child(btn("保存").primary().on_click(cx.listener(|s, _, w, cx| {
                        let Some(rate) = s.read(cx) else {
                            s.invalid = true;
                            cx.notify();
                            return;
                        };
                        let _ = s.view.update(cx, |view, cx| {
                            view.rates.insert(s.key.clone(), rate);
                            cx.notify();
                        });
                        w.close_dialog(cx);
                    }))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Rate, context_additions};
    use serde_json::json;

    #[test]
    fn pricing_requires_both_observed_token_counts() {
        let rate = Rate {
            currency: "USD".into(),
            version: "1".into(),
            unit: 1000,
            input: 2.,
            output: 3.,
        };
        assert_eq!(
            rate.cost(&json!({"inputTokens":1000,"outputTokens":2000})),
            Some(8.)
        );
        assert_eq!(rate.cost(&json!({"inputTokens":1000})), None);
        assert_eq!(
            rate.cost(&json!({"inputTokens":0,"outputTokens":0})),
            Some(0.)
        );
    }

    #[test]
    fn context_growth_requires_an_observed_previous_prefix() {
        let first = json!({"id":"one","inputKey":0,"messages":[{"direction":"input","role":"user","text":"one"}]});
        let same = json!({"id":"two","previousStreamId":"one","inputKey":1,"messages":[
            {"direction":"input","role":"user","text":"one"},{"direction":"input","role":"user","text":"two"}]});
        assert_eq!(
            context_additions(&[first.clone(), same.clone()], 1)
                .unwrap()
                .len(),
            1
        );
        let mut unrelated = same;
        unrelated["previousStreamId"] = json!("unknown");
        assert!(context_additions(&[first, unrelated], 1).is_none());
    }
}
