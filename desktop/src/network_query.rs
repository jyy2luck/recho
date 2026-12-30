use crate::{
    Colors, Navigate, column, list_item,
    settings::{btn, choice, confirm},
    strip, tab_bar, tr, tr_message,
};
use chrono::{DateTime, Local, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use gpui_kit::{
    component::{
        Disableable, Selectable, Sizable, WindowExt,
        button::ButtonVariants,
        input::{Input, InputEvent, InputState},
        list::ListItem,
        scroll::Scrollbar,
        switch::Switch,
        tab::Tab,
    },
    prelude::FluentBuilder,
    *,
};
use recho_desktop::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

const RANGES: [(&str, &str); 5] = [
    ("session", "整个会话"),
    ("10", "最近 10 分钟"),
    ("30", "最近 30 分钟"),
    ("60", "最近 60 分钟"),
    ("custom", "自定义时间"),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    host: String,
    method: String,
    path: String,
    count: u64,
    avg_duration_ms: f64,
    max_duration_ms: u64,
    record_ids: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct QueryResult {
    records: Vec<Value>,
    pending_records: Vec<Value>,
    groups: Vec<Group>,
    unknown_records: Vec<Value>,
    skipped_bodies: Vec<Value>,
    missing_count: u64,
    since: Option<String>,
    until: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Results,
    Pending,
    Unknown,
    Skipped,
}

#[derive(Clone, Copy)]
enum ResultRow {
    Group(usize),
    Request(usize),
    Pending(usize),
    Unknown(usize),
    Skipped(usize),
}

impl QueryResult {
    fn record(&self, row: ResultRow) -> &Value {
        match row {
            ResultRow::Request(row) => &self.records[row],
            ResultRow::Pending(row) => &self.pending_records[row],
            ResultRow::Unknown(row) => &self.unknown_records[row],
            _ => unreachable!(),
        }
    }
}

pub struct NetworkQuery {
    client: Client,
    expression: Entity<InputState>,
    since: Entity<InputState>,
    until: Entity<InputState>,
    min_calls: Entity<InputState>,
    min_avg: Entity<InputState>,
    sessions: Vec<Value>,
    session_id: String,
    range: String,
    aggregate: bool,
    favorites: Vec<Value>,
    favorite_id: String,
    pending: Option<(u64, &'static str)>,
    requested_scope: Value,
    result_scope: Value,
    result: Option<QueryResult>,
    indexes: HashMap<String, ResultRow>,
    view: View,
    rows: Vec<ResultRow>,
    list: ListState,
    error: String,
    feedback: &'static str,
}

impl EventEmitter<Navigate> for NetworkQuery {}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub(super) fn session_label(session: &Value) -> String {
    ["project", "version", "testCase", "startedAt"]
        .map(|key| {
            let value = text(session, key);
            if key == "startedAt" {
                local_time(value)
            } else {
                value.to_owned()
            }
        })
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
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

fn boundary(value: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M")
                .ok()?
                .and_local_timezone(Local)
                .single()
                .map(|time| time.with_timezone(&Utc))
        })
        .map(|time| time.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

impl NetworkQuery {
    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let expression = cx.new(|cx| InputState::new(w, cx).placeholder("status >= 400"));
        cx.subscribe(&expression, |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && !s.session_id.is_empty() {
                s.run(cx);
            }
        })
        .detach();
        Self {
            client,
            expression,
            since: cx.new(|cx| InputState::new(w, cx).placeholder("YYYY-MM-DD HH:mm")),
            until: cx.new(|cx| InputState::new(w, cx).placeholder("YYYY-MM-DD HH:mm")),
            min_calls: cx.new(|cx| InputState::new(w, cx).placeholder("5")),
            min_avg: cx.new(|cx| InputState::new(w, cx).placeholder("1000")),
            sessions: Vec::new(),
            session_id: String::new(),
            range: "session".into(),
            aggregate: false,
            favorites: Vec::new(),
            favorite_id: String::new(),
            pending: None,
            requested_scope: Value::Null,
            result_scope: Value::Null,
            result: None,
            indexes: HashMap::new(),
            view: View::Results,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(180.)),
            error: String::new(),
            feedback: "",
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
                json!({"type":"network_query","request":request,"action":action,"input":input}),
            );
            cx.notify();
        }
    }

    fn filters(&self, cx: &App) -> Result<Value, &'static str> {
        let mut input = json!({
            "expression":self.expression.read(cx).value().trim(),
            "aggregate":self.aggregate,
        });
        if self.range == "custom" {
            let since = self.since.read(cx).value();
            let until = self.until.read(cx).value();
            if since.trim().is_empty() && until.trim().is_empty() {
                return Err("请输入至少一个时间边界。");
            }
            if !since.trim().is_empty() {
                input["since"] = json!(boundary(since.trim()).ok_or("请输入有效的开始时间。")?);
            }
            if !until.trim().is_empty() {
                input["until"] = json!(boundary(until.trim()).ok_or("请输入有效的结束时间。")?);
            }
        } else if let Ok(minutes) = self.range.parse::<u64>() {
            input["minutes"] = json!(minutes);
        }
        if self.aggregate {
            let calls = self.min_calls.read(cx).value();
            if !calls.trim().is_empty() {
                input["minCalls"] = json!(
                    calls
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|count| *count >= 0)
                        .ok_or("请求次数须为非负整数。")?
                );
            }
            let avg = self.min_avg.read(cx).value();
            if !avg.trim().is_empty() {
                input["minAverageMs"] = json!(
                    avg.trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|ms| ms.is_finite() && *ms >= 0.)
                        .ok_or("平均耗时须为非负数。")?
                );
            }
        }
        Ok(input)
    }

    fn with_filters(
        &mut self,
        cx: &mut Context<Self>,
        handle: impl FnOnce(&mut Self, Value, &mut Context<Self>),
    ) {
        self.feedback = "";
        match self.filters(cx) {
            Ok(filters) => handle(self, filters, cx),
            Err(error) => {
                self.error = error.into();
                cx.notify();
            }
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.session_id.is_empty() {
            return;
        }
        self.with_filters(cx, |s, mut input, cx| {
            input["sessionId"] = json!(s.session_id);
            s.requested_scope = input.clone();
            s.send("run", input, cx);
        });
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
                if !self.sessions.iter().any(|s| s["id"] == self.session_id) {
                    self.session_id.clear();
                }
                self.send("favorites", json!({}), cx);
            }
            "favorites" => {
                self.favorites = serde_json::from_value(result).unwrap_or_default();
                if !self.favorites.iter().any(|s| s["id"] == self.favorite_id) {
                    self.favorite_id.clear();
                }
            }
            "run" => match serde_json::from_value::<QueryResult>(result) {
                Ok(result) => {
                    self.result_scope = std::mem::take(&mut self.requested_scope);
                    self.indexes = [
                        (
                            &result.records,
                            ResultRow::Request as fn(usize) -> ResultRow,
                        ),
                        (&result.pending_records, ResultRow::Pending),
                        (&result.unknown_records, ResultRow::Unknown),
                    ]
                    .into_iter()
                    .flat_map(|(rows, kind)| {
                        rows.iter()
                            .enumerate()
                            .map(move |(index, row)| (text(row, "id").to_owned(), kind(index)))
                    })
                    .collect();
                    self.result = Some(result);
                    self.select_view(View::Results);
                }
                Err(error) => self.error = error.to_string(),
            },
            "validate" if result["valid"] == true => self.feedback = "查询语法有效",
            "evidence" => cx.emit(Navigate("network_query_evidence", result)),
            "save_favorite" | "delete_favorite" => {
                self.favorite_id = text(&result, "id").to_owned();
                self.feedback = if action == "save_favorite" {
                    "已收藏查询"
                } else {
                    "已删除收藏"
                };
                self.send("favorites", json!({}), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn select_view(&mut self, view: View) {
        self.view = view;
        let Some(result) = &self.result else { return };
        let (len, row): (_, fn(usize) -> ResultRow) = match view {
            View::Results if self.result_scope["aggregate"] == true => {
                (result.groups.len(), ResultRow::Group)
            }
            View::Results => (result.records.len(), ResultRow::Request),
            View::Pending => (result.pending_records.len(), ResultRow::Pending),
            View::Unknown => (result.unknown_records.len(), ResultRow::Unknown),
            View::Skipped => (result.skipped_bodies.len(), ResultRow::Skipped),
        };
        self.rows = (0..len).map(row).collect();
        self.list.reset(len);
    }

    fn expand(&mut self, row: usize, group: usize, cx: &mut Context<Self>) {
        let start = row + 1;
        let expanded = self.rows[start..]
            .iter()
            .take_while(|item| matches!(item, ResultRow::Request(_)))
            .count();
        let mut replacement = Vec::new();
        if expanded == 0
            && let Some(result) = &self.result
        {
            replacement.extend(result.groups[group].record_ids.iter().filter_map(|id| {
                match self.indexes.get(id) {
                    Some(ResultRow::Request(index)) => Some(*index),
                    _ => None,
                }
            }));
            replacement.sort_by_key(|index| {
                std::cmp::Reverse(result.records[*index]["durationMs"].as_u64())
            });
        }
        self.list.splice(start..start + expanded, replacement.len());
        self.rows.splice(
            start..start + expanded,
            replacement.into_iter().map(ResultRow::Request),
        );
        cx.notify();
    }

    fn evidence(&mut self, id: &str, cx: &mut Context<Self>) {
        self.send(
            "evidence",
            json!({"sessionId":self.result_scope["sessionId"],"recordId":id}),
            cx,
        );
    }

    fn load_favorite(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.favorite_id = id.to_owned();
        if let Some(favorite) = self.favorites.iter().find(|favorite| favorite["id"] == id) {
            if let Some(id) = favorite["sessionId"].as_str() {
                self.session_id = self
                    .sessions
                    .iter()
                    .any(|s| s["id"] == id)
                    .then(|| id.to_owned())
                    .unwrap_or_default();
            }
            let minutes = favorite["minutes"].as_i64();
            let anchored_start = DateTime::parse_from_rfc3339(text(favorite, "until"))
                .ok()
                .zip(minutes)
                .and_then(|(until, minutes)| until.checked_sub_signed(TimeDelta::minutes(minutes)))
                .map(|since| since.to_rfc3339());
            self.range = if favorite["since"].is_string() || favorite["until"].is_string() {
                "custom".into()
            } else if let Some(minutes) = minutes {
                minutes.to_string()
            } else {
                "session".into()
            };
            self.aggregate = favorite["aggregate"] == true;
            for (input, key) in [
                (&self.expression, "expression"),
                (&self.since, "since"),
                (&self.until, "until"),
                (&self.min_calls, "minCalls"),
                (&self.min_avg, "minAverageMs"),
            ] {
                let value = if key == "since"
                    && let Some(since) = &anchored_start
                {
                    since.clone()
                } else if favorite[key].is_number() {
                    favorite[key].to_string()
                } else {
                    text(favorite, key).into()
                };
                input.update(cx, |s, cx| s.set_value(value, w, cx));
            }
        }
        self.error.clear();
        self.feedback = "";
        cx.notify();
    }

    fn save_favorite(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.with_filters(cx, |s, mut filters, cx| {
            let private = s
                .sessions
                .iter()
                .any(|session| session["id"] == s.session_id && session["incognito"] == true);
            if !private && !s.session_id.is_empty() {
                filters["sessionId"] = json!(s.session_id);
            }
            let name = cx.new(|cx| InputState::new(w, cx));
            let view = cx.weak_entity();
            w.open_dialog(cx, move |dialog, w, cx| {
                let input = name.clone();
                let view = view.clone();
                let filters = filters.clone();
                crate::chrome::style_dialog(dialog, w, cx, false)
                    .centered()
                    .width(px(400.))
                    .title(tr("收藏查询"))
                    .child(field(
                        "收藏名称",
                        Input::new(&input).h(px(30.)).aria_label(tr("收藏名称")),
                    ))
                    .when(private, |el| {
                        el.child(tr("无痕会话仅收藏查询条件和时间范围。"))
                    })
                    .footer(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(btn("取消").on_click(|_, w, cx| w.close_dialog(cx)))
                            .child(btn("保存").primary().on_click(move |_, w, cx| {
                                let value = input.read(cx).value();
                                let name = value.trim();
                                if !name.is_empty() {
                                    let mut request = filters.clone();
                                    request["name"] = json!(name);
                                    w.close_dialog(cx);
                                    let _ = view
                                        .update(cx, |v, cx| v.send("save_favorite", request, cx));
                                }
                            })),
                    )
            });
        });
    }

    fn controls(&self, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        let mut ranges = RANGES
            .map(|(id, label)| (id.into(), tr(label).into()))
            .to_vec();
        if !RANGES.iter().any(|(id, _)| *id == self.range) {
            ranges.push((
                self.range.clone(),
                format!("{} {} min", tr("最近时间范围"), self.range),
            ));
        }
        let select = div().flex().flex_wrap().items_end().gap(px(8.));
        let switches = div().flex().flex_wrap().items_center().gap(px(8.));
        let input = |label, input: &Entity<InputState>| {
            Input::new(input)
                .h(px(30.))
                .aria_label(tr(label))
                .disabled(busy)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .border_b_1()
            .border_color(c.line)
            .child(
                select
                    .child(field(
                        "测试会话",
                        choice(
                            "测试会话",
                            &self.session_id,
                            self.sessions
                                .iter()
                                .map(|s| (text(s, "id").into(), session_label(s)))
                                .collect(),
                            282.,
                            busy,
                            cx,
                            |s, id, _, cx| {
                                s.session_id = id.into();
                                cx.notify();
                            },
                        ),
                    ))
                    .child(field(
                        "查询时间范围",
                        choice(
                            "查询时间范围",
                            &self.range,
                            ranges,
                            145.,
                            busy,
                            cx,
                            |s, id, _, cx| {
                                s.range = id.into();
                                cx.notify();
                            },
                        ),
                    ))
                    .child(field(
                        "收藏查询",
                        choice(
                            "收藏查询",
                            &self.favorite_id,
                            std::iter::once((String::new(), tr("当前查询").into()))
                                .chain(
                                    self.favorites
                                        .iter()
                                        .map(|f| (text(f, "id").into(), text(f, "name").into())),
                                )
                                .collect(),
                            168.,
                            busy,
                            cx,
                            |s, id, w, cx| s.load_favorite(id, w, cx),
                        ),
                    ))
                    .when(!self.favorite_id.is_empty(), |el| {
                        el.child(
                            btn("删除收藏")
                                .h(px(30.))
                                .disabled(busy)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    let Some(favorite) =
                                        s.favorites.iter().find(|f| f["id"] == s.favorite_id)
                                    else {
                                        return;
                                    };
                                    let view = cx.weak_entity();
                                    let id = s.favorite_id.clone();
                                    confirm(
                                        "删除收藏",
                                        text(favorite, "name").into(),
                                        "删除",
                                        true,
                                        w,
                                        cx,
                                        move |_, cx| {
                                            let _ = view.update(cx, |s, cx| {
                                                s.send("delete_favorite", json!({"id":id}), cx)
                                            });
                                        },
                                    );
                                })),
                        )
                    }),
            )
            .when(self.range == "custom", |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(8.))
                        .child(field(
                            "开始时间",
                            input("开始时间", &self.since).w(px(174.)),
                        ))
                        .child(field(
                            "结束时间",
                            input("结束时间", &self.until).w(px(174.)),
                        )),
                )
            })
            .child(field(
                "查询条件",
                input("查询条件", &self.expression).w_full(),
            ))
            .child(
                switches
                    .child(
                        Switch::new("group-by-endpoint")
                            .small()
                            .label(tr("按接口聚合"))
                            .color(c.focus)
                            .checked(self.aggregate)
                            .disabled(busy)
                            .on_change(cx.listener(|s, enabled: &bool, _, cx| {
                                s.aggregate = *enabled;
                                cx.notify();
                            })),
                    )
                    .when(self.aggregate, |el| {
                        el.child(field(
                            "请求次数大于",
                            input("请求次数大于", &self.min_calls).w(px(104.)),
                        ))
                        .child(field(
                            "平均耗时大于 (ms)",
                            input("平均耗时大于 (ms)", &self.min_avg).w(px(130.)),
                        ))
                    })
                    .child(div().flex_1()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        btn("检查语法")
                            .h(px(30.))
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.with_filters(cx, |s, input, cx| s.send("validate", input, cx));
                            })),
                    )
                    .child(
                        btn("收藏查询")
                            .h(px(30.))
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, w, cx| s.save_favorite(w, cx))),
                    )
                    .child(
                        btn("运行查询")
                            .primary()
                            .h(px(30.))
                            .disabled(busy || self.session_id.is_empty())
                            .loading(self.pending.is_some_and(|(_, action)| action == "run"))
                            .on_click(cx.listener(|s, _, _, cx| s.run(cx))),
                    ),
            )
    }

    fn results(&self, result: &QueryResult, c: Colors, cx: &Context<Self>) -> Div {
        let aggregate = self.result_scope["aggregate"] == true;
        let (label, count) = if aggregate {
            ("接口", result.groups.len())
        } else {
            ("匹配请求", result.records.len())
        };
        let tabs = [
            (View::Results, label, count),
            (View::Pending, "未完成", result.pending_records.len()),
            (View::Unknown, "无法判定", result.unknown_records.len()),
            (View::Skipped, "已跳过正文", result.skipped_bodies.len()),
        ]
        .into_iter()
        .filter(|(view, _, count)| matches!(view, View::Results | View::Pending) || *count > 0)
        .map(|(view, label, count)| {
            Tab::new()
                .label(format!("{} ({count})", tr(label)))
                .selected(view == self.view)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.view != view {
                        s.select_view(view);
                        cx.notify();
                    }
                }))
        });
        let from = result.since.as_deref().map(local_time);
        let until = result.until.as_deref().map(local_time);
        let source = if self.result_scope["minutes"].is_number() {
            format!(
                "{} {} min",
                tr("最近时间范围"),
                self.result_scope["minutes"]
            )
        } else {
            tr(if self.result_scope["since"].is_string() {
                "自定义时间"
            } else {
                "整个会话"
            })
            .to_owned()
        };
        let session = self
            .sessions
            .iter()
            .find(|s| s["id"] == self.result_scope["sessionId"])
            .map_or_else(
                || text(&self.result_scope, "sessionId").to_owned(),
                session_label,
            );
        column()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(7.))
                    .text_color(c.muted)
                    .child(session)
                    .child(source)
                    .when(from.is_some() || until.is_some(), |el| {
                        el.child(format!(
                            "{} – {}",
                            from.as_deref().unwrap_or("—"),
                            until.as_deref().unwrap_or("—")
                        ))
                    })
                    .when(result.missing_count > 0, |el| {
                        el.child(div().text_color(c.bad).child(format!(
                            "{}  {}",
                            tr("已无法读取的记录"),
                            result.missing_count
                        )))
                    }),
            )
            .child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("network-query-results", tabs)),
            )
            .when(self.rows.is_empty(), |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr(match self.view {
                            View::Results => "没有匹配当前查询的记录。",
                            View::Pending => "没有匹配范围内的未完成请求。",
                            View::Unknown | View::Skipped => "没有无法判定的请求。",
                        })),
                )
            })
            .when(!self.rows.is_empty(), |el| {
                el.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(
                            list(
                                self.list.clone(),
                                cx.processor(move |s, index, _, cx| {
                                    s.row(index, c, cx).into_any_element()
                                }),
                            )
                            .size_full(),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(Scrollbar::vertical(&self.list).viewport_from_layout()),
                        ),
                )
            })
    }

    fn row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let result = self.result.as_ref().unwrap();
        let entry = self.rows[index];
        let (label, suffix, indented, record_id) = match entry {
            ResultRow::Group(group) => {
                let group = &result.groups[group];
                (
                    format!("{}  {}{}", group.method, group.host, group.path),
                    format!(
                        "{} {}  ·  {} {:.1} ms  ·  {} {} ms",
                        group.count,
                        tr("次请求"),
                        tr("平均"),
                        group.avg_duration_ms,
                        tr("最大"),
                        group.max_duration_ms
                    ),
                    false,
                    "",
                )
            }
            ResultRow::Skipped(row) => {
                let skipped = &result.skipped_bodies[row];
                let id = text(skipped, "id");
                let label = self.indexes.get(id).map_or_else(
                    || id.to_owned(),
                    |entry| {
                        let record = result.record(*entry);
                        format!("{}  {}", text(record, "method"), text(record, "url"))
                    },
                );
                (
                    label,
                    tr_message(text(skipped, "reason")).to_owned(),
                    false,
                    id,
                )
            }
            _ => {
                let record = result.record(entry);
                let display = match text(record, "lifecycle") {
                    "pending" => tr("未完成").into(),
                    "failed" => tr("请求失败").into(),
                    "unknown" => tr("无法判定").into(),
                    _ => format!("{}  ·  {} ms", record["status"], record["durationMs"]),
                };
                (
                    format!("{}  {}", text(record, "method"), text(record, "url")),
                    display,
                    self.result_scope["aggregate"] == true && self.view == View::Results,
                    text(record, "id"),
                )
            }
        };
        let record_id = record_id.to_owned();
        let activate = move |s: &mut Self, cx: &mut Context<Self>| match entry {
            ResultRow::Group(group) => s.expand(index, group, cx),
            _ => s.evidence(&record_id, cx),
        };
        let key_activate = activate.clone();
        list_item(("network-query-row", index))
            .tab_index(0)
            .px(px(12.))
            .disabled(self.pending.is_some())
            .accessibility_label(format!("{label} {suffix}"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(indented, |el| el.pl(px(20.)))
                    .when(matches!(entry, ResultRow::Group(_)), |el| {
                        el.child(crate::disclosure_icon(matches!(
                            self.rows.get(index + 1),
                            Some(ResultRow::Request(_))
                        )))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(div().flex_none().text_color(c.muted).child(suffix)),
            )
            .on_click(cx.listener(move |s, _, _, cx| activate(s, cx)))
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
                if s.pending.is_none() && matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    key_activate(s, cx);
                }
            }))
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

impl Render for NetworkQuery {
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
            .when(!self.feedback.is_empty() && self.error.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(5.))
                        .text_color(c.ok)
                        .child(tr(self.feedback)),
                )
            })
            .child(if let Some(result) = &self.result {
                div().flex_1().min_h_0().child(self.results(result, c, cx))
            } else {
                div()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .text_color(c.muted)
                    .when(self.sessions.is_empty() && self.pending.is_none(), |el| {
                        el.child(tr("先记录测试会话，再查询其中的请求。")).child(
                            btn("测试会话").on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(Navigate("test_sessions", Value::Null))
                            })),
                        )
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::boundary;

    #[test]
    fn custom_query_boundary_keeps_offset_and_subsecond_precision() {
        assert_eq!(
            boundary("2026-12-30T08:00:00.125+08:00").as_deref(),
            Some("2026-12-30T00:00:00.125Z")
        );
        assert_eq!(boundary("2026-02-30 08:00"), None);
    }
}
