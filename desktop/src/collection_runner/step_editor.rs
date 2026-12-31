use super::{
    CollectionRunner, View, btn, choice, confirm, field, items, open_json, text, tr, tr_message,
};
use gpui_kit::{
    component::{
        WindowExt,
        button::ButtonVariants,
        checkbox::Checkbox,
        input::{Input, InputState, Textarea, TextareaState},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use serde_json::{Value, json};

struct StepEditor {
    runner: WeakEntity<CollectionRunner>,
    plan: Value,
    position: usize,
    selection: String,
    path: Entity<InputState>,
    name: Entity<InputState>,
    op: String,
    kind: String,
    value: Entity<TextareaState>,
    dependencies: Vec<Value>,
    error: String,
    proposed: bool,
}

fn assertion(field: &str, op: &str, kind: &str, value: &str) -> Result<Value, String> {
    let mut result = json!({"field":field,"op":op});
    match kind {
        "variable" => result["variable"] = json!(value.trim()),
        "string" => result["expected"] = json!(value),
        _ => {
            result["expected"] = serde_json::from_str(value)
                .map_err(|_| tr("请输入有效的 JSON 值，文本可选择字符串。").to_owned())?
        }
    }
    Ok(result)
}

impl CollectionRunner {
    pub(super) fn edit_step(&mut self, position: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(plan) = self.read_plan(cx) else {
            return;
        };
        let step = &plan["steps"][position];
        if !step.is_object() || step != &self.plan["steps"][position] {
            self.error = "请先在计划 JSON 中检查步骤。".into();
            cx.notify();
            return;
        }
        let runner = cx.weak_entity();
        let proposed = self.proposal["assertion"].is_object();
        let editor = cx.new(|cx| {
            let mut editor = StepEditor {
                runner,
                position,
                proposed,
                dependencies: items(&plan["steps"][position]["dependsOn"]).to_vec(),
                plan,
                selection: "assertions".into(),
                op: String::new(),
                kind: String::new(),
                error: String::new(),
                path: cx.new(|cx| InputState::new(w, cx)),
                name: cx.new(|cx| InputState::new(w, cx)),
                value: cx.new(|cx| TextareaState::new(w, cx).rows(3)),
            };
            editor.fill(&self.proposal["assertion"], w, cx);
            editor
        });
        w.open_dialog(cx, move |dialog, w, cx| {
            crate::chrome::style_dialog(dialog, w, cx, false)
                .centered()
                .width(px(480.).min(w.viewport_size().width - px(32.)))
                .title(tr(if proposed {
                    "从差异添加断言"
                } else {
                    "步骤配置"
                }))
                .on_ok(|_, _, _| false)
                .child(editor.clone())
        });
    }

    pub(super) fn apply_plan(&mut self, plan: Value, w: &mut Window, cx: &mut Context<Self>) {
        let source = serde_json::to_string_pretty(&plan).unwrap();
        self.editor
            .update(cx, |editor, cx| editor.set_value(source, w, cx));
        self.plan = plan;
        self.proposal = Value::Null;
        self.report = Value::Null;
        self.step = None;
        self.error.clear();
        self.change_view(View::Steps, cx);
        self.feedback = "已更新计划，导出后可重复运行。";
    }
}

impl StepEditor {
    fn step(&self) -> &Value {
        &self.plan["steps"][self.position]
    }

    fn fill(&mut self, entry: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let path = entry["field"]
            .as_str()
            .or(entry["path"].as_str())
            .unwrap_or(if self.selection.starts_with("extract") {
                "/json/"
            } else {
                "status"
            });
        let op = entry["op"].as_str().unwrap_or("equals");
        let (kind, value) = if let Some(v) = entry["variable"].as_str() {
            ("variable", v.to_owned())
        } else if let Some(v) = entry["expected"].as_str() {
            ("string", v.to_owned())
        } else {
            (
                "json",
                entry.get("expected").map_or_else(
                    || {
                        if op == "exists" {
                            "true".into()
                        } else {
                            "200".into()
                        }
                    },
                    Value::to_string,
                ),
            )
        };
        self.op = op.into();
        self.kind = kind.into();
        self.error.clear();
        self.path
            .update(cx, |v, cx| v.set_value(path.to_owned(), w, cx));
        self.name.update(cx, |v, cx| {
            v.set_value(text(entry, "name").to_owned(), w, cx)
        });
        self.value.update(cx, |v, cx| v.set_value(value, w, cx));
    }

    fn updated(&self, remove: bool, cx: &App) -> Result<Value, String> {
        let mut plan = self.plan.clone();
        let step = &mut plan["steps"][self.position];
        if self.selection == "dependsOn" {
            step["dependsOn"] = json!(self.dependencies);
        } else {
            let (key, index) = self
                .selection
                .split_once('/')
                .map_or((self.selection.as_str(), None), |(key, id)| {
                    (key, id.parse::<usize>().ok())
                });
            if step.get(key).is_none() {
                step[key] = json!([]);
            }
            let rows = step[key]
                .as_array_mut()
                .ok_or("请先在计划 JSON 中检查步骤。")?;
            if remove {
                rows.remove(index.unwrap());
            } else {
                let path = self.path.read(cx).value();
                let rule = if key == "extract" {
                    json!({"name":self.name.read(cx).value().trim(),"path":path.trim()})
                } else {
                    assertion(
                        path.trim(),
                        &self.op,
                        &self.kind,
                        &self.value.read(cx).value(),
                    )?
                };
                if let Some(index) = index {
                    rows[index] = rule;
                } else {
                    rows.push(rule);
                }
            }
        }
        recho_desktop::validate_collection_plan(&plan)?;
        Ok(plan)
    }

    fn save(&mut self, remove: bool, w: &mut Window, cx: &mut Context<Self>) {
        match self.updated(remove, cx) {
            Ok(plan) => {
                let _ = self
                    .runner
                    .update(cx, |runner, cx| runner.apply_plan(plan, w, cx));
                w.close_dialog(cx);
            }
            Err(error) => {
                self.error = error;
                cx.notify();
            }
        }
    }

    fn dependencies(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(self.position == 0, |el| {
                el.child(tr("第一步没有可选依赖。"))
            })
            .children(
                items(&self.plan["steps"])
                    .iter()
                    .take(self.position)
                    .enumerate()
                    .map(|(i, step)| {
                        let id = step["id"].clone();
                        let label =
                            format!("{}  {}  ·  {}", i + 1, text(step, "name"), text(step, "id"));
                        Checkbox::new(("runner-dependency", i))
                            .checked(self.dependencies.contains(&id))
                            .label(label.clone())
                            .accessibility_label(label)
                            .on_change(cx.listener(move |s, checked, _, cx| {
                                s.dependencies.retain(|v| v != &id);
                                if *checked {
                                    s.dependencies.push(id.clone());
                                }
                                cx.notify();
                            }))
                    }),
            )
    }
}

impl Render for StepEditor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = crate::Colors::new(w);
        let mut choices = vec![
            ("assertions".into(), tr("新增断言").into()),
            ("extract".into(), tr("新增提取").into()),
            ("dependsOn".into(), tr("步骤依赖").into()),
        ];
        for (key, label, property) in [("assertions", "断言", "field"), ("extract", "提取", "name")]
        {
            for (i, entry) in items(&self.step()[key]).iter().enumerate() {
                choices.push((
                    format!("{key}/{i}"),
                    format!("{} {}  ·  {}", tr(label), i + 1, text(entry, property)),
                ));
            }
        }
        let extract = self.selection.starts_with("extract");
        let labels = |entries: &[(&str, &'static str)]| {
            entries
                .iter()
                .map(|(v, l)| (v.to_string(), tr(l).to_owned()))
                .collect()
        };
        let form = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().truncate().child(format!(
                        "{}  {}",
                        self.position + 1,
                        text(self.step(), "name")
                    )))
                    .child(btn("查看步骤 JSON").on_click(
                        cx.listener(|s, _, w, cx| open_json("步骤配置", s.step(), w, cx)),
                    )),
            )
            .when(!self.proposed, |el| {
                el.child(choice(
                    "编辑项目",
                    &self.selection,
                    choices,
                    None,
                    false,
                    cx,
                    |s, id, w, cx| {
                        s.selection = id.into();
                        let value = id
                            .split_once('/')
                            .map(|(key, i)| s.step()[key][i.parse::<usize>().unwrap()].clone())
                            .unwrap_or_default();
                        s.fill(&value, w, cx);
                    },
                ))
            })
            .when_else(
                self.selection == "dependsOn",
                |el| el.child(self.dependencies(cx)),
                |el| {
                    let label = if extract {
                        "响应 JSON 路径"
                    } else {
                        "断言字段"
                    };
                    el.child(field(
                        label,
                        Input::new(&self.path).aria_label(tr(label)).h(px(30.)),
                    ))
                    .child(div().text_color(c.muted).child(if extract {
                        "/json/orderId"
                    } else {
                        "status  ·  durationMs  ·  /json/code"
                    }))
                    .when_else(
                        extract,
                        |el| {
                            el.child(field(
                                "变量名",
                                Input::new(&self.name).aria_label(tr("变量名")).h(px(30.)),
                            ))
                        },
                        |el| {
                            el.child(field(
                                "比较方式",
                                choice(
                                    "比较方式",
                                    &self.op,
                                    labels(&[
                                        ("equals", "等于"),
                                        ("notEquals", "不等于"),
                                        ("lessThan", "小于"),
                                        ("lessOrEqual", "小于等于"),
                                        ("greaterThan", "大于"),
                                        ("greaterOrEqual", "大于等于"),
                                        ("exists", "是否存在"),
                                        ("type", "类型"),
                                    ]),
                                    None,
                                    false,
                                    cx,
                                    |s, id, w, cx| {
                                        s.op = id.into();
                                        if s.kind != "variable" && id == "exists" {
                                            s.kind = "json".into();
                                            s.value.update(cx, |v, cx| v.set_value("true", w, cx));
                                        } else if s.kind != "variable" && id == "type" {
                                            s.kind = "string".into();
                                            s.value
                                                .update(cx, |v, cx| v.set_value("string", w, cx));
                                        }
                                    },
                                ),
                            ))
                            .child(field(
                                "期望值来源",
                                choice(
                                    "期望值来源",
                                    &self.kind,
                                    labels(&[
                                        ("json", "JSON 值"),
                                        ("string", "字符串"),
                                        ("variable", "变量"),
                                    ]),
                                    None,
                                    false,
                                    cx,
                                    |s, id, _, _| s.kind = id.into(),
                                ),
                            ))
                            .child(field(
                                "期望值",
                                Textarea::new(&self.value)
                                    .aria_label(tr("期望值"))
                                    .h(px(68.)),
                            ))
                            .child(div().text_color(c.muted).child(tr(match self.op.as_str() {
                                _ if self.kind == "variable" => "填写变量名，无需双花括号。",
                                "exists" => "存在填 true，缺失填 false。",
                                "type" => "字符串类型名，如 number、string 或 null。",
                                _ if self.kind == "string" => "直接填写文本，无需引号。",
                                _ => "JSON 值可填写数字、布尔值、null、数组或对象。",
                            })))
                        },
                    )
                },
            );
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .id("runner-step-form")
                    .max_h(w.viewport_size().height * 0.55)
                    .overflow_y_scrollbar()
                    .child(form),
            )
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(c.bad)
                        .child(tr_message(&self.error).to_owned()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.selection.contains('/'), |el| {
                        el.child(btn("删除").on_click(cx.listener(|_, _, w, cx| {
                            let view = cx.weak_entity();
                            confirm(
                                "删除配置",
                                tr("从当前步骤删除这条配置？").into(),
                                "删除",
                                true,
                                w,
                                cx,
                                move |w, cx| {
                                    let view = view.clone();
                                    w.defer(cx, move |w, cx| {
                                        let _ = view.update(cx, |s, cx| s.save(true, w, cx));
                                    });
                                },
                            );
                        })))
                    })
                    .child(div().flex_1())
                    .child(btn("取消").on_click(|_, w, cx| w.close_dialog(cx)))
                    .child(
                        btn("保存到计划")
                            .primary()
                            .on_click(cx.listener(|s, _, w, cx| s.save(false, w, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::assertion;
    use serde_json::json;
    #[test]
    fn visual_assertion_keeps_null_numeric_string_and_variable_distinct() {
        let make = |kind, value| assertion("/json/id", "equals", kind, value).unwrap();
        assert_eq!(make("string", "0")["expected"], "0");
        assert_eq!(make("json", "0")["expected"], 0);
        assert_eq!(make("json", "null").get("expected"), Some(&json!(null)));
        let variable = make("variable", "id");
        assert!(variable.get("expected").is_none());
        assert_eq!(variable["variable"], "id");
        assert!(assertion("status", "equals", "json", "oops").is_err());
    }
}
