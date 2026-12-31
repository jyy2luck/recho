mod step_editor;

use crate::{
    Colors, Navigate, column, list_item,
    network_query::session_label,
    semantic_diff::value_preview,
    settings::{btn, choice, confirm},
    strip, tab, tab_bar,
    test_sessions::{open_json, virtual_rows},
    tr, tr_message,
};
use gpui_kit::{
    component::{
        Disableable,
        button::ButtonVariants,
        input::{Editor, EditorState, InputEvent},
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
    Steps,
    Editor,
    Report,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Detail {
    #[default]
    Assertions,
    Extracts,
    Events,
}

impl Detail {
    fn key(self) -> &'static str {
        match self {
            Self::Assertions => "assertions",
            Self::Extracts => "extracts",
            Self::Events => "events",
        }
    }
}

pub struct CollectionRunner {
    client: Client,
    catalog: Value,
    sessions: Vec<Value>,
    collection: String,
    environment: Option<String>,
    session: String,
    environment_set: bool,
    editor: Entity<EditorState>,
    baseline: String,
    plan: Value,
    proposal: Value,
    report: Value,
    report_environment: Option<String>,
    view: View,
    detail: Detail,
    row: usize,
    step: Option<usize>,
    list: ListState,
    pending: Option<(u64, &'static str)>,
    error: String,
    feedback: &'static str,
}

impl EventEmitter<Navigate> for CollectionRunner {}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn options(values: &[Value]) -> impl Iterator<Item = (String, String)> + '_ {
    values
        .iter()
        .map(|value| (text(value, "id").into(), text(value, "name").into()))
}

fn counts(value: &Value) -> String {
    format!(
        "{} {}  ·  {} {}  ·  {} {}",
        value["passedCount"].as_u64().unwrap_or_default(),
        tr("通过"),
        value["failedCount"].as_u64().unwrap_or_default(),
        tr("失败"),
        value["skippedCount"].as_u64().unwrap_or_default(),
        tr("已跳过"),
    )
}

fn step_state(step: &Value, c: Colors) -> (&'static str, Hsla) {
    match text(step, "state") {
        "passed" => (tr("通过"), c.ok),
        "skipped" => (tr("已跳过"), c.muted),
        _ => (tr("失败"), c.bad),
    }
}

impl CollectionRunner {
    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(w, cx)
                .language("json")
                .line_number(true)
                .searchable(true)
        });
        cx.subscribe(&editor, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.error.clear();
                view.feedback = "";
                cx.notify();
            }
        })
        .detach();
        Self {
            client,
            catalog: Value::Null,
            sessions: Vec::new(),
            collection: String::new(),
            environment: None,
            session: String::new(),
            environment_set: false,
            editor,
            baseline: String::new(),
            plan: Value::Null,
            proposal: Value::Null,
            report: Value::Null,
            report_environment: None,
            view: View::Steps,
            detail: Detail::Assertions,
            row: 0,
            step: None,
            list: ListState::new(0, ListAlignment::Top, px(180.)),
            pending: None,
            error: String::new(),
            feedback: "",
        }
    }

    pub fn open(&mut self, payload: Value, cx: &mut Context<Self>) {
        if payload["assertion"].is_object() {
            if self.pending.is_some() {
                self.error = "请在当前操作完成后重新添加断言。".into();
                cx.notify();
                return;
            }
            self.proposal = payload;
            if !self.editor.read(cx).value().trim().is_empty() {
                let Some(plan) = self.read_plan(cx) else {
                    self.view = View::Editor;
                    return;
                };
                self.plan = plan;
            } else {
                self.plan = Value::Null;
            }
            self.view = View::Steps;
            self.sync_list();
        } else if let Some(collection) = payload.as_str() {
            self.collection = collection.to_owned();
        }
        self.send("catalog", json!({}), cx);
    }

    fn send(&mut self, action: &'static str, input: Value, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            let request = self.client.id();
            self.pending = Some((request, action));
            self.error.clear();
            self.feedback = "";
            self.client.send(
                json!({"type":"collection_runner","action":action,"request":request,"input":input}),
            );
            cx.notify();
        }
    }

    fn load(&mut self, from_file: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !from_file && self.collection.is_empty() {
            return;
        }
        let (action, label, input) = if from_file {
            ("import_plan", "导入运行计划", json!({}))
        } else {
            (
                "prepare",
                "载入集合步骤",
                json!({"collectionId":self.collection}),
            )
        };
        if self.editor.read(cx).value().trim() == self.baseline.trim() {
            self.send(action, input, cx);
        } else {
            let view = cx.weak_entity();
            confirm(
                label,
                tr("载入会替换当前编辑的运行计划。").into(),
                label,
                false,
                w,
                cx,
                move |_, cx| {
                    let _ = view.update(cx, |s, cx| s.send(action, input.clone(), cx));
                },
            );
        }
    }

    fn read_plan(&mut self, cx: &mut Context<Self>) -> Option<Value> {
        let source = self.editor.read(cx).value();
        if source.trim().is_empty() {
            self.error = "请先载入集合或输入运行计划。".into();
            cx.notify();
            return None;
        }
        match serde_json::from_str::<Value>(source.as_ref()) {
            Ok(plan) if plan.is_object() => {
                self.error.clear();
                Some(plan)
            }
            Ok(_) => {
                self.error = "运行计划须为 JSON 对象。".into();
                cx.notify();
                None
            }
            Err(error) => {
                self.error = error.to_string();
                cx.notify();
                None
            }
        }
    }

    fn environment_name(&self) -> Option<&str> {
        items(&self.catalog["environments"])
            .iter()
            .find(|value| value["id"].as_str() == self.environment.as_deref())
            .map(|value| text(value, "name"))
    }

    fn run(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.read_plan(cx) else {
            return;
        };
        let count = items(&plan["steps"]).len();
        let rows = plan["dataset"].as_array().map_or(1, Vec::len);
        let message = format!(
            "{}\n{}  {}\n{}  {rows}  ·  {}  {count}\n\n{}",
            text(&plan, "name"),
            tr("环境"),
            self.environment_name().unwrap_or_else(|| tr("不使用环境")),
            tr("数据行"),
            tr("步骤"),
            tr("运行计划会发送请求。请确认所选环境和测试数据允许执行这些操作。"),
        );
        let mut input = json!({"plan":plan,"environmentId":self.environment});
        if !self.session.is_empty() {
            input["sessionId"] = json!(self.session);
        }
        let view = cx.weak_entity();
        confirm(
            "运行集合",
            message,
            "运行集合",
            false,
            w,
            cx,
            move |_, cx| {
                let _ = view.update(cx, |s, cx| s.send("run", input.clone(), cx));
            },
        );
    }

    pub fn receive(&mut self, mut message: Value, w: &mut Window, cx: &mut Context<Self>) {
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
            "catalog" => {
                self.catalog = result;
                if !items(&self.catalog["collections"])
                    .iter()
                    .any(|value| value["id"] == self.collection)
                {
                    self.collection.clear();
                }
                if !self.environment_set {
                    self.environment = self.catalog["activeEnvironmentId"]
                        .as_str()
                        .map(str::to_owned);
                    self.environment_set = true;
                }
                if !items(&self.catalog["environments"])
                    .iter()
                    .any(|value| value["id"].as_str() == self.environment.as_deref())
                {
                    self.environment = None;
                }
                self.send("sessions", json!({}), cx);
            }
            "sessions" => {
                self.sessions = result
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|session| session["stoppedAt"].is_null())
                    .cloned()
                    .collect();
                if !self
                    .sessions
                    .iter()
                    .any(|session| session["id"] == self.session)
                {
                    self.session.clear();
                }
            }
            "prepare" | "import_plan" if result["steps"].is_array() => {
                if action == "import_plan" {
                    self.collection.clear();
                }
                self.baseline = serde_json::to_string_pretty(&result).unwrap_or_default();
                self.editor.update(cx, |editor, cx| {
                    editor.set_value(self.baseline.clone(), w, cx)
                });
                self.plan = result;
                self.change_view(View::Steps, cx);
            }
            "from_capture" => {
                let mut plan = if self.editor.read(cx).value().trim().is_empty() {
                    json!({"version":1,"name":tr("会话回归"),"steps":[],"dataset":[{}]})
                } else {
                    let Some(plan) = self.read_plan(cx) else {
                        return;
                    };
                    plan
                };
                let Some(steps) = plan["steps"].as_array_mut() else {
                    self.error = "请先在计划 JSON 中检查步骤。".into();
                    cx.notify();
                    return;
                };
                steps.push(json!({"id":uuid::Uuid::new_v4().to_string(),
                    "name":format!("{} {}",text(&result,"method"),text(&result,"name")),
                    "draft":result,"assertions":[self.proposal["assertion"]]}));
                match recho_desktop::validate_collection_plan(&plan) {
                    Ok(()) => self.apply_plan(plan, w, cx),
                    Err(error) => self.error = error,
                }
            }
            "validate" => self.feedback = "运行计划有效",
            "run" => {
                self.report = result;
                self.report_environment = self.environment_name().map(str::to_owned);
                self.row = 0;
                self.step = None;
                self.change_view(View::Report, cx);
            }
            "evidence" => cx.emit(Navigate("collection_runner_evidence", result)),
            "export_plan" | "export_report" if result["saved"] == true => self.feedback = "已保存",
            _ => {}
        }
        cx.notify();
    }

    fn row_steps(&self) -> &[Value] {
        items(&self.report["rows"][self.row]["steps"])
    }

    fn report_step(&self) -> Option<&Value> {
        self.step.and_then(|index| self.row_steps().get(index))
    }

    fn sync_list(&self) {
        self.list.reset(match self.view {
            View::Steps => items(&self.plan["steps"]).len(),
            View::Editor => 0,
            View::Report => self.report_step().map_or_else(
                || self.row_steps().len(),
                |step| items(&step[self.detail.key()]).len(),
            ),
        });
    }

    fn change_view(&mut self, view: View, cx: &mut Context<Self>) {
        if view == View::Steps && self.view != View::Steps {
            if self.editor.read(cx).value().trim().is_empty() {
                self.plan = Value::Null;
            } else {
                let Some(plan) = self.read_plan(cx) else {
                    return;
                };
                self.plan = plan;
            }
        }
        self.view = view;
        self.sync_list();
        cx.notify();
    }

    fn controls(&self, c: Colors, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        let editor_empty = self.editor.read(cx).value().trim().is_empty();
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
                        "集合",
                        choice(
                            "集合",
                            &self.collection,
                            options(items(&self.catalog["collections"])).collect(),
                            224.,
                            busy,
                            cx,
                            |s, id, _, cx| {
                                s.collection = id.into();
                                cx.notify();
                            },
                        ),
                    ))
                    .child(field(
                        "环境",
                        choice(
                            "环境",
                            self.environment.as_deref().unwrap_or_default(),
                            std::iter::once((String::new(), tr("不使用环境").into()))
                                .chain(options(items(&self.catalog["environments"])))
                                .collect(),
                            172.,
                            busy,
                            cx,
                            |s, id, _, cx| {
                                s.environment = (!id.is_empty()).then(|| id.to_owned());
                                cx.notify();
                            },
                        ),
                    ))
                    .child(field(
                        "保存结果到会话",
                        choice(
                            "保存结果到会话",
                            &self.session,
                            std::iter::once((String::new(), tr("不关联会话").into()))
                                .chain(self.sessions.iter().map(|session| {
                                    (text(session, "id").into(), session_label(session))
                                }))
                                .collect(),
                            208.,
                            busy,
                            cx,
                            |s, id, _, cx| {
                                s.session = id.into();
                                cx.notify();
                            },
                        ),
                    ))
                    .child(
                        btn("载入集合步骤")
                            .h(px(30.))
                            .disabled(busy || self.collection.is_empty())
                            .on_click(cx.listener(|s, _, w, cx| s.load(false, w, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        btn("导入运行计划")
                            .h(px(30.))
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, w, cx| s.load(true, w, cx))),
                    )
                    .child(
                        btn("检查运行计划")
                            .h(px(30.))
                            .disabled(busy || editor_empty)
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(plan) = s.read_plan(cx) {
                                    s.send("validate", json!({"plan":plan}), cx);
                                }
                            })),
                    )
                    .child(
                        btn("导出运行计划")
                            .h(px(30.))
                            .disabled(busy || editor_empty)
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(plan) = s.read_plan(cx) {
                                    s.send("export_plan", json!({"plan":plan}), cx);
                                }
                            })),
                    )
                    .child(
                        btn("运行集合")
                            .primary()
                            .h(px(30.))
                            .disabled(busy || editor_empty)
                            .loading(self.pending.is_some_and(|(_, action)| action == "run"))
                            .on_click(cx.listener(|s, _, w, cx| s.run(w, cx))),
                    ),
            )
    }

    fn proposal_bar(&self, c: Colors, cx: &Context<Self>) -> Div {
        let assertion = &self.proposal["assertion"];
        let busy = self.pending.is_some();
        div().flex().flex_wrap().items_center().gap(px(8.)).p(px(8.))
            .child(div().text_color(c.focus).max_w(relative(0.48)).truncate()
                .child(format!("{}  {}  {}  {}",tr("待添加断言"),text(assertion,"field"),
                    text(assertion,"op"),value_preview(&assertion["expected"],true))))
            .child(btn("查看断言").on_click(cx.listener(|s,_,w,cx|open_json("查看断言",&s.proposal["assertion"],w,cx))))
            .child(tr("选择下方步骤添加断言，或载入集合。"))
            .when(self.proposal["canCopy"] == true, |el| el.child(
                btn("从 B 新建步骤").disabled(busy).on_click(cx.listener(|s,_,w,cx| {
                    let view=cx.weak_entity();
                    let input=json!({"id":s.proposal["sessionId"],"recordId":s.proposal["recordId"]});
                    confirm("从 B 新建步骤",tr("请求的地址、请求头和正文可能包含凭证，将与断言一起写入计划。请在导出和运行前检查。").into(),
                        "添加到计划",false,w,cx,move |_,cx| {
                            let _=view.update(cx,|s,cx|s.send("from_capture",input.clone(),cx));
                        });
                }))))
            .child(btn("取消").disabled(busy).on_click(cx.listener(|s,_,_,cx|{
                s.proposal=Value::Null;cx.notify();
            })))
    }

    fn plan_steps(&self, c: Colors, cx: &Context<Self>) -> Div {
        let steps = items(&self.plan["steps"]).len();
        let rows = self.plan["dataset"].as_array().map_or(1, Vec::len);
        column()
            .child(
                strip(c)
                    .h(px(34.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(text(&self.plan, "name").to_owned()),
                    )
                    .when(steps > 0, |el| {
                        el.child(div().text_color(c.muted).child(format!(
                            "{} {steps}  ·  {} {rows}",
                            tr("步骤"),
                            tr("数据行")
                        )))
                    })
                    .child(
                        btn("编辑运行计划")
                            .on_click(cx.listener(|s, _, _, cx| s.change_view(View::Editor, cx))),
                    ),
            )
            .when(self.proposal.is_object(), |el| {
                el.child(self.proposal_bar(c, cx))
            })
            .when(steps == 0, |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("载入集合查看请求顺序，或在计划编辑器中输入运行计划。")),
                )
            })
            .when(steps > 0, |el| {
                el.child(virtual_rows(
                    &self.list,
                    list(
                        self.list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.plan_step(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn plan_step(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let step = &self.plan["steps"][index];
        let name = format!("{}  {}", index + 1, text(step, "name"));
        let draft = &step["draft"];
        let request = if !draft.is_null() {
            format!("{}  {}", text(draft, "method"), text(draft, "url"))
        } else {
            format!("{}  {}", tr("使用前一步请求"), text(step, "sourceStep"))
        };
        let rules = format!(
            "{} {}  ·  {} {}",
            tr("提取"),
            items(&step["extract"]).len(),
            tr("断言"),
            items(&step["assertions"]).len()
        );
        action_row(
            ("runner-plan-step", index),
            format!("{name} {request} {rules}"),
            cx,
            move |s, w, cx| s.edit_step(index, w, cx),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .child(div().min_w_0().max_w(relative(0.42)).truncate().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(request),
                )
                .child(div().flex_none().text_color(c.muted).child(rules))
                .child(
                    div()
                        .text_color(c.focus)
                        .child(tr(if self.proposal.is_object() {
                            "添加断言"
                        } else {
                            "编辑"
                        })),
                ),
        )
    }

    fn plan_editor(&self, c: Colors, cx: &Context<Self>) -> Div {
        column()
            .child(
                strip(c).h(px(34.)).child(div().flex_1())
                    .child(btn("查看运行计划示例")
                        .on_click(|_, w, cx| open_json("查看运行计划示例", &example(), w, cx)))
                    .child(btn("复制 AI 草案提示词").on_click(cx.listener(|s, _, _, cx| {
                        let plan = serde_json::to_string_pretty(&example()).unwrap_or_default();
                        let prompt = format!("{}\n\n{plan}", tr("根据我另行提供的接口定义，为 Recho 集合运行起草 JSON 计划。参考示例的字段和顺序，给出变量提取、依赖关系、断言、数据行及适用的埋点检查。避免猜测接口路径或预期值，先列出需要我确认的信息。我会在 Recho 中检查并编辑草案。"));
                        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
                        s.feedback = "已复制";
                        cx.notify();
                    }))),
            )
            .child(
                div().flex_1().min_h_0().child(
                    Editor::new(&self.editor)
                        .bg(c.surface)
                        .h(relative(1.))
                        .aria_label(tr("计划 JSON"))
                        .readonly(self.pending.is_some()),
                ),
            )
    }

    fn report(&self, c: Colors, cx: &Context<Self>) -> Div {
        let rows = items(&self.report["rows"]);
        let row_title = |index: usize| {
            let state = if rows[index]["passed"] == true {
                "通过"
            } else {
                "失败"
            };
            format!("{} {}  ·  {}", tr("数据行"), index + 1, tr(state))
        };
        let title = text(&self.report, "name").to_owned();
        let attached = self.report["sessionId"].as_str();
        let report = column()
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .max_w(relative(0.5))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(if self.report["passed"] == true {
                                c.ok
                            } else {
                                c.bad
                            })
                            .child(counts(&self.report)),
                    )
                    .child(div().text_color(c.muted).child(format!(
                            "{}  {}",
                            tr("环境"),
                            self.report_environment
                                .as_deref()
                                .unwrap_or_else(|| tr("不使用环境"))
                        )))
                    .when(attached.is_some(), |el| {
                        el.child(div().text_color(c.muted).child(tr("结果已关联测试会话")))
                    })
                    .child(div().flex_1())
                    .child(
                        btn("导出脱敏报告")
                            .disabled(self.pending.is_some())
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.send("export_report", json!({"report":s.report}), cx)
                            })),
                    ),
            )
            .when(self.report["attachmentWarning"].is_string(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.bad)
                        .child(tr_message(text(&self.report, "attachmentWarning")).to_owned()),
                )
            });
        if let Some(step) = self.report_step() {
            return report.child(self.report_details(step, c, cx));
        }
        let count = self.row_steps().len();
        report
            .child(
                strip(c).h(px(34.)).child(choice(
                    "数据行",
                    &self.row.to_string(),
                    (0..rows.len())
                        .map(|index| (index.to_string(), row_title(index)))
                        .collect(),
                    135.,
                    self.pending.is_some(),
                    cx,
                    |s, id, _, cx| {
                        if let Ok(index) = id.parse() {
                            s.row = index;
                            s.step = None;
                            s.sync_list();
                            cx.notify();
                        }
                    },
                )),
            )
            .when(count == 0, |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("这次运行没有步骤结果。")),
                )
            })
            .when(count > 0, |el| {
                el.child(virtual_rows(
                    &self.list,
                    list(
                        self.list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.report_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn report_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let step = &self.row_steps()[index];
        let (state, color) = step_state(step, c);
        let name = format!("{}  {}", index + 1, text(step, "name"));
        let mut status = step["status"]
            .as_u64()
            .map_or_else(String::new, |status| format!("{status}"));
        if let Some(duration) = step["durationMs"].as_f64() {
            status.push_str(&format!("  ·  {duration:.0} ms"));
        }
        action_row(
            ("runner-result-step", index),
            format!("{name} {state} {status}"),
            cx,
            move |s, _, cx| {
                s.step = Some(index);
                s.detail = Detail::Assertions;
                s.sync_list();
                cx.notify();
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(div().text_color(c.muted).child(status))
                .child(div().text_color(color).child(state)),
        )
    }

    fn report_details(&self, step: &Value, c: Colors, cx: &Context<Self>) -> Div {
        let (state, color) = step_state(step, c);
        let record_id = text(step, "recordId").to_owned();
        let tabs = [
            (Detail::Assertions, "断言"),
            (Detail::Extracts, "提取"),
            (Detail::Events, "埋点结果"),
        ]
        .map(|(detail, label)| {
            tab(label, self.detail == detail).on_click(cx.listener(move |s, _, _, cx| {
                s.detail = detail;
                s.sync_list();
                cx.notify();
            }))
        });
        let count = items(&step[self.detail.key()]).len();
        column()
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(btn("返回运行步骤").on_click(cx.listener(|s, _, _, cx| {
                        s.step = None;
                        s.sync_list();
                        cx.notify();
                    })))
                    .child(format!(
                        "{} {}  ·  {}",
                        tr("数据行"),
                        self.row + 1,
                        text(step, "name")
                    ))
                    .child(div().text_color(color).child(state))
                    .when(!record_id.is_empty(), |el| {
                        el.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(c.muted)
                                .child(record_id.clone()),
                        )
                        .child(
                            btn("原始报文")
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.send("evidence", json!({"recordId":record_id}), cx);
                                })),
                        )
                    }),
            )
            .when(self.detail == Detail::Events, |el| {
                let mut earlier = std::collections::BTreeSet::new();
                for event in items(&step["events"]) {
                    earlier.extend(event["stepIndex"].as_u64());
                    earlier.extend(
                        items(&event["stepIndices"])
                            .iter()
                            .filter_map(Value::as_u64),
                    );
                }
                earlier.remove(&(self.step.unwrap() as u64 + 1));
                el.when(!earlier.is_empty(), |el| {
                    el.child(div().flex().flex_wrap().gap(px(8.)).px(px(12.)).children(
                        earlier.into_iter().filter_map(|n| {
                            let id = self.row_steps().get(n.checked_sub(1)? as usize)?["recordId"]
                                .as_str()?
                                .to_owned();
                            let label = format!("{} {n} · {}", tr("步骤"), tr("原始报文"));
                            Some(
                                gpui_kit::component::button::Button::new((
                                    "event-source",
                                    n as usize,
                                ))
                                .label(label.clone())
                                .accessibility_label(label)
                                .h(px(26.))
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        s.send("evidence", json!({"recordId":id}), cx)
                                    },
                                )),
                            )
                        }),
                    ))
                })
            })
            .when(step["error"].is_string(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(c.bad)
                        .child(tr_message(text(step, "error")).to_owned()),
                )
            })
            .child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("runner-step-detail", tabs)),
            )
            .when(count == 0, |el| {
                el.child(
                    div()
                        .p(px(12.))
                        .text_color(c.muted)
                        .child(tr("这一步没有此类结果。")),
                )
            })
            .when(count > 0, |el| {
                el.child(virtual_rows(
                    &self.list,
                    list(
                        self.list.clone(),
                        cx.processor(move |s, index, _, cx| {
                            s.detail_row(index, c, cx).into_any_element()
                        }),
                    )
                    .size_full(),
                ))
            })
    }

    fn detail_row(&self, index: usize, c: Colors, cx: &Context<Self>) -> ListItem {
        let key = self.detail.key();
        let value = &self.report_step().unwrap()[key][index];
        let (name, summary, success) = match self.detail {
            Detail::Assertions => (
                text(value, "field").to_owned(),
                format!(
                    "{} {}  ·  {} {}",
                    tr("期望"),
                    value_preview(&value["expected"], value.get("expected").is_some()),
                    tr("实际"),
                    value_preview(&value["actual"], value["actualPresent"] == true)
                ),
                value["passed"].as_bool(),
            ),
            Detail::Extracts => (
                format!("{}  {}", text(value, "name"), text(value, "path")),
                value_preview(&value["value"], value["present"] == true),
                value["passed"].as_bool(),
            ),
            Detail::Events => (
                format!(
                    "{}  {}  {}",
                    text(value, "event"),
                    text(value, "pointer"),
                    value["stepIndex"]
                        .as_u64()
                        .map_or(String::new(), |n| format!("{} {n}", tr("步骤")))
                ),
                format!(
                    "{} {}  ·  {} {}",
                    tr("期望"),
                    value_preview(&value["expected"], value.get("expected").is_some()),
                    tr("实际"),
                    value_preview(&value["actual"], value.get("actual").is_some())
                ),
                value["passed"].as_bool(),
            ),
        };
        let (state, color) = match success {
            Some(true) => (tr("通过"), c.ok),
            Some(false) => (tr("失败"), c.bad),
            None => (tr("已跳过"), c.muted),
        };
        action_row(
            ("runner-step-result", index),
            format!("{name} {summary} {state}"),
            cx,
            move |s, w, cx| {
                if let Some(step) = s.report_step() {
                    open_json("查看结果值", &step[key][index], w, cx);
                }
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(c.muted)
                        .child(summary),
                )
                .child(div().flex_none().text_color(color).child(state)),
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
    cx: &Context<CollectionRunner>,
    action: impl Fn(&mut CollectionRunner, &mut Window, &mut Context<CollectionRunner>)
    + Clone
    + 'static,
) -> ListItem {
    let activate = action.clone();
    list_item(id)
        .px(px(12.))
        .tab_index(0)
        .accessibility_label(label)
        .on_click(cx.listener(move |s, _, w, cx| action(s, w, cx)))
        .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                activate(s, w, cx);
            }
        }))
}

impl Render for CollectionRunner {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let tabs = [
            (View::Steps, "步骤"),
            (View::Editor, "计划 JSON"),
            (View::Report, "运行报告"),
        ]
        .into_iter()
        .filter(|(view, _)| *view != View::Report || !self.report.is_null())
        .map(|(view, label)| {
            tab(label, self.view == view).on_click(cx.listener(move |s, _, _, cx| {
                if s.view != view {
                    s.change_view(view, cx);
                }
            }))
        });
        column()
            .bg(c.surface)
            .child(self.controls(c, cx))
            .child(
                strip(c)
                    .h(px(34.))
                    .child(tab_bar("collection-runner-tabs", tabs)),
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
            .child(div().flex_1().min_h_0().child(match self.view {
                View::Steps => self.plan_steps(c, cx),
                View::Editor => self.plan_editor(c, cx),
                View::Report => self.report(c, cx),
            }))
    }
}

fn example() -> Value {
    json!({
        "version":1,
        "name":"Order regression",
        "steps":[
            {"id":"create","name":"Create test order",
             "draft":{"kind":"http","method":"POST","url":"http://127.0.0.1:8080/orders","bodyMode":"JSON","body":"{\"productId\":\"{{productId}}\"}"},
             "extract":[{"name":"orderId","path":"/orderId"}],
             "assertions":[{"field":"status","op":"equals","expected":200}]},
            {"id":"retrieve","name":"Read test order","dependsOn":["create"],
             "draft":{"kind":"http","method":"GET","url":"http://127.0.0.1:8080/orders/{{orderId}}"},
             "assertions":[{"field":"/status","op":"equals","expected":"CREATED"},
                           {"field":"/orderId","op":"equals","variable":"orderId"}]},
            {"id":"tracking","name":"Validate tracking events","dependsOn":["retrieve"],
             "draft":{"kind":"http","method":"GET","url":"http://127.0.0.1:8080/events"},
             "tracking":{"eventsPointer":"/events","eventNamePointer":"/name","rules":[
                {"event":"page_show","count":1,"groupBy":"/instanceId"},
                {"event":"button_click","fields":[{"pointer":"/button_id","type":"string"}]}
             ]}}
        ],
        "dataset":[{"productId":"T1001"}]
    })
}
