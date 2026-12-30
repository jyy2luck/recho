use super::*;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;

#[derive(Default)]
pub(super) struct DebugPanel {
    deferred: BTreeSet<String>,
    pub queue: Value,
    active: Option<Breakpoint>,
    streams: BTreeMap<Option<String>, LogStream>,
    poll: Option<Task<()>>,
    runtime: Option<(String, Entity<InputState>)>,
    pub import: Option<Import>,
}

#[derive(Default)]
struct LogStream {
    logs: Value,
    revision: u64,
    pending: Option<u64>,
    error: Option<String>,
}

impl DebugPanel {
    fn receive(&mut self, msg: &Value) -> Option<bool> {
        let request = msg["request"].as_u64()?;
        let stream = self
            .streams
            .values_mut()
            .find(|s| s.pending == Some(request))?;
        stream.pending = None;
        if let Some(error) = msg["error"].as_str() {
            stream.error = Some(error.to_owned());
            return Some(true);
        }
        let data = &msg["data"];
        if let Some(rev) = data["revision"].as_u64() {
            stream.revision = rev;
        }
        let changed = data["logs"].is_array() && data["logs"] != stream.logs;
        if changed {
            stream.logs = data["logs"].clone();
        }
        Some(changed)
    }
}

pub(super) struct Import {
    values: bool,
    folder: Option<String>,
    files: Value,
    preview: Value,
    choices: Value,
    changed: bool,
}

struct Breakpoint {
    source: Value,
    primary: Entity<InputState>,
    url: Entity<InputState>,
    headers: Entity<TextareaState>,
    body: Option<Entity<TextareaState>>,
}

fn header_text(value: &Value) -> String {
    let mut lines = Vec::new();
    if let Some(headers) = value.as_object() {
        for (key, values) in headers {
            let entries = values
                .as_array()
                .map_or(std::slice::from_ref(values), Vec::as_slice);
            for item in entries {
                lines.push(format!("{key}: {}", text(item)));
            }
        }
    }
    lines.join("\n")
}
fn textarea(value: &str, w: &mut Window, cx: &mut Context<Rules>) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(w, cx)
            .rows(6)
            .default_value(value.to_owned())
    })
}

fn edited_message(
    original: &Value,
    primary: &str,
    url: &str,
    headers: &str,
    body: Option<&str>,
) -> Result<Value, &'static str> {
    let phase = text(&original["phase"]);
    let entry = &original[phase];
    let mut edit = if phase == "request" {
        if primary.trim().is_empty() || url.trim().is_empty() {
            return Err("请输入请求方法和 URL");
        }
        json!({"method":primary,"url":url})
    } else {
        let code = primary
            .parse::<u16>()
            .ok()
            .filter(|n| (100..=599).contains(n))
            .ok_or("状态码无效")?;
        json!({"status":code})
    };
    let changed = if phase == "request" {
        entry["method"] != primary || entry["url"] != url
    } else {
        entry["status"] != edit["status"]
    };
    if headers != header_text(&entry["headers"]) {
        edit["headers"] = json!(headers);
    }
    if let Some(body) = body
        && Some(body) != entry["bodyBase64"].as_str().or(entry["body"].as_str())
    {
        edit["body"] = json!(body);
    }
    if !changed && edit["headers"].is_null() && edit["body"].is_null() {
        return Ok(Value::Null);
    }
    Ok(edit)
}

impl Rules {
    pub(super) fn load_runtime(&mut self) {
        self.request(json!({"type":"script_runtime"}), |r, data, w, cx| {
            let exe = text(&data["executable"]);
            r.debug.runtime = Some((exe.into(), input(exe, w, cx)));
        });
    }

    pub(super) fn save_runtime(&mut self, cx: &App) {
        let Some((expected, field)) = &self.debug.runtime else {
            return;
        };
        let path = field.read(cx).value();
        if path.trim().is_empty() {
            self.error = tr("请输入 Python 命令或可执行文件路径。").into();
            return;
        }
        self.request(
            json!({"type":"script_runtime","executable":path.trim(),"expected":expected}),
            |r, _, _, cx| {
                r.show_doc(cx);
                r.notice = tr("已保存").into();
            },
        );
    }

    fn refresh_logs(&mut self) {
        for (id, stream) in &mut self.debug.streams {
            if stream.pending.is_some() || stream.error.is_some() {
                continue;
            }
            let request = self.client.id();
            stream.pending = Some(request);
            self.client.send(json!({"type":"rule_workspace","request":request,"action":{"type":"script_logs","since":stream.revision,"value_id":id}}));
        }
    }

    pub(super) fn receive_logs(&mut self, msg: &Value, cx: &mut Context<Self>) -> bool {
        let Some(changed) = self.debug.receive(msg) else {
            return false;
        };
        if changed {
            cx.notify();
        }
        true
    }

    pub(crate) fn watch_scripts(&mut self, selected: [Option<Page>; 2], cx: &mut Context<Self>) {
        let visible = selected
            .into_iter()
            .flatten()
            .filter_map(|page| match page {
                Page::Document(tab) => self
                    .docs
                    .iter()
                    .find(|doc| doc.tab == tab)?
                    .script_id()
                    .map(|id| Some(id.to_owned())),
                Page::Rules if self.page == "script_logs" => Some(None),
                _ => None,
            })
            .collect::<Vec<_>>();
        self.debug.streams.retain(|id, _| visible.contains(id));
        if visible.is_empty() {
            self.debug.poll = None;
            return;
        }
        for id in visible {
            self.debug.streams.entry(id).or_default();
        }
        if self.debug.poll.is_some() {
            return;
        }
        self.refresh_logs();
        self.debug.poll = Some(cx.spawn(async move |view, cx| {
            loop {
                let Ok(interval) = view.update(cx, |r, _| {
                    if r.debug.streams.keys().any(Option::is_some) {
                        250
                    } else {
                        1500
                    }
                }) else {
                    break;
                };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(interval))
                    .await;
                if view.update(cx, |r, _| r.refresh_logs()).is_err() {
                    break;
                }
            }
        }));
    }

    pub(super) fn debug_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let back = button(cx, "返回规则", |r, _, cx| r.show_doc(cx));
        if self.page == "script_runtime" {
            return column()
                .child(controls(c).child(tr("Python 环境")).child(back))
                .when_some(self.debug.runtime.as_ref(), |el, (_, field)| {
                    el.child(
                        flow()
                            .p(px(16.))
                            .child(tr("Python 3 可执行文件"))
                            .child(
                                div().flex_1().min_w(px(160.)).max_w(px(360.)).child(
                                    Input::new(field)
                                        .small()
                                        .bg(c.surface)
                                        .aria_label(tr("Python 3 可执行文件")),
                                ),
                            )
                            .child(
                                button(cx, "保存", |r, _, cx| r.save_runtime(cx))
                                    .disabled(self.pending.is_some()),
                            ),
                    )
                });
        }
        column()
            .child(controls(c).child(tr("脚本日志")).child(back).child(button(
                cx,
                "刷新",
                |r, _, _| {
                    if let Some(stream) = r.debug.streams.get_mut(&None) {
                        stream.error = None;
                    }
                    r.refresh_logs();
                },
            )))
            .child(self.log_body(None, c))
    }

    pub(super) fn log_body(&self, id: Option<&str>, c: Colors) -> impl IntoElement + use<> {
        let stream = self.debug.streams.get(&id.map(str::to_owned));
        let logs = stream.map_or(&[][..], |stream| items(&stream.logs));
        let mut view = div()
            .id("script-logs")
            .flex_1()
            .min_h_0()
            .px(px(8.))
            .py(px(6.))
            .overflow_y_scrollbar();
        if let Some(error) = stream.and_then(|s| s.error.as_ref()) {
            view = view.child(div().text_color(c.bad).child(tr_message(error).to_owned()));
        } else if logs.is_empty() {
            view = view.child(div().text_color(c.muted).child(tr("暂无脚本日志")));
        }
        for log in logs {
            view = view
                .child(div().text_color(c.muted).child(format!(
                    "{} · {} · {}",
                    text(&log["timestamp"]),
                    tr(if log["phase"] == "response" {
                        "响应"
                    } else {
                        "请求"
                    }),
                    text(&log["url"])
                )))
                .child(
                    div()
                        .font_family(CODE)
                        .mb(px(12.))
                        .when(log["error"] == true, |s| s.text_color(c.bad))
                        .child(text(&log["text"]).to_owned()),
                );
        }
        view
    }

    pub(super) fn next_breakpoint(&mut self, cx: &mut Context<Self>) {
        let queue = items(&self.debug.queue);
        self.debug
            .deferred
            .retain(|id| queue.iter().any(|e| text(&e["id"]) == id));
        if self.pending.is_some()
            || self.debug.active.is_some()
            || self.debug.import.is_some()
            || self.confirm.is_some()
            || self.tree.prompt.is_some()
        {
            return;
        }
        let Some(entry) = queue
            .iter()
            .filter(|e| e["id"].is_string() && !self.debug.deferred.contains(text(&e["id"])))
            .min_by_key(|e| text(&e["expiresAt"]))
        else {
            return;
        };
        let id = entry["id"].clone();
        self.page = "breakpoints".into();
        self.help = None;
        self.load_breakpoint(id);
        cx.emit(Navigate("rules_document", Value::Null));
    }

    fn load_breakpoint(&mut self, id: Value) {
        self.debug.deferred.insert(text(&id).into());
        self.request(
            json!({"type":"breakpoint","id":id}),
            move |r, data, w, cx| {
                let phase = text(&data["phase"]);
                let entry = &data[phase];
                let body = entry["bodyBase64"]
                    .as_str()
                    .or(entry["body"].as_str())
                    .filter(|v| v.len() <= 256 * 1024)
                    .map(|v| textarea(v, w, cx));
                let primary = if phase == "request" {
                    text(&entry["method"]).to_owned()
                } else {
                    entry["status"].as_u64().unwrap_or(200).to_string()
                };
                let mut source = data.clone();
                source["id"] = id;
                r.debug.active = Some(Breakpoint {
                    source,
                    body,
                    primary: input(&primary, w, cx),
                    url: input(text(&entry["url"]), w, cx),
                    headers: textarea(&header_text(&entry["headers"]), w, cx),
                });
            },
        );
    }

    fn resolve(&mut self, discard: bool, cx: &App) {
        let Some(b) = &self.debug.active else { return };
        let message = if discard {
            Value::Null
        } else {
            let body = b.body.as_ref().map(|e| e.read(cx).value());
            match edited_message(
                &b.source,
                &b.primary.read(cx).value(),
                &b.url.read(cx).value(),
                &b.headers.read(cx).value(),
                body.as_deref(),
            ) {
                Ok(value) => value,
                Err(msg) => {
                    self.error = tr(msg).into();
                    return;
                }
            }
        };
        self.request(
            json!({"type":"resolve","id":b.source["id"],"drop":discard,"message":message}),
            |r, _, _, cx| {
                r.debug.active = None;
                r.next_breakpoint(cx);
            },
        );
    }

    pub(super) fn breakpoint_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let mut root = column().child(self.features(c, cx));
        let mut list = div()
            .id("breakpoint-queue")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p(px(16.));
        if let Some(b) = &self.debug.active {
            let phase = text(&b.source["phase"]);
            let active = items(&self.debug.queue)
                .iter()
                .any(|entry| entry["id"] == b.source["id"]);
            let busy = self.pending.is_some() || !active;
            let request = phase == "request";
            root = root.child(
                controls(c)
                    .child(button(cx, "稍后处理", |r, _, cx| {
                        r.debug.active = None;
                        r.next_breakpoint(cx);
                    }))
                    .child(button(cx, "中止", |r, _, cx| r.resolve(true, cx)).disabled(busy))
                    .child(button(cx, "继续", |r, _, cx| r.resolve(false, cx)).disabled(busy))
                    .when(!active, |el| {
                        el.child(tr("断点已失效，请求已结束、取消或超时。"))
                    }),
            );
            let primary = tr(if request { "方法" } else { "状态码" });
            list = list
                .child(
                    flow()
                        .child(primary)
                        .child(
                            div().w(px(110.)).child(
                                Input::new(&b.primary)
                                    .small()
                                    .bg(c.surface)
                                    .aria_label(primary),
                            ),
                        )
                        .when(request, |el| {
                            el.child("URL").child(
                                div().flex_1().child(
                                    Input::new(&b.url).small().bg(c.surface).aria_label("URL"),
                                ),
                            )
                        }),
                )
                .child(tr("消息头"))
                .child(
                    Textarea::new(&b.headers)
                        .aria_label(tr("消息头"))
                        .h(px(144.)),
                );
            let label = tr(if b.source[phase]["bodyBase64"].is_null() {
                "正文"
            } else {
                "Base64 正文"
            });
            if let Some(body) = &b.body {
                list = list
                    .child(label)
                    .child(Textarea::new(body).aria_label(label).h(px(264.)));
            } else {
                list = list.child(button(cx, "替换完整正文", |r, w, cx| {
                    if let Some(active) = &mut r.debug.active {
                        active.body = Some(textarea("", w, cx));
                    }
                }));
            }
        } else {
            for (i, item) in items(&self.debug.queue).iter().enumerate() {
                let id = item["id"].clone();
                list = list.child(
                    controls(c)
                        .child(text(&item["phase"]).to_owned())
                        .child(text(&item["request"]["method"]).to_owned())
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .child(text(&item["request"]["url"]).to_owned()),
                        )
                        .child(text(&item["expiresAt"]).to_owned())
                        .child(
                            Button::new(("breakpoint", i))
                                .small()
                                .label(tr("处理"))
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(move |r, _, _, cx| {
                                    r.load_breakpoint(id.clone());
                                    cx.notify();
                                })),
                        ),
                );
            }
            if items(&self.debug.queue).is_empty() {
                list = list.child(tr("暂无待处理断点"));
            }
        }
        root.child(list)
    }

    pub(super) fn start_import(&mut self, values: bool, group: String) {
        // Called by a sidebar action which can be outside the active workbench tab.
        self.request(json!({"type":"clear_import"}), move |r, _, _, cx| {
            r.show_doc(cx);
            r.debug.import = Some(Import {
                values,
                folder: (!group.is_empty()).then_some(group),
                files: Value::Null,
                preview: Value::Null,
                choices: json!({}),
                changed: false,
            });
        });
    }
    fn inspect(&mut self, apply: bool) {
        let Some(import) = &self.debug.import else {
            return;
        };
        let expected = apply.then(|| import.preview["expected"].clone());
        self.request(json!({"type":"import","choices":import.choices,"expected":expected,"folder":import.folder,"values_only":import.values}),move|r,data,_,_|{
            if apply{
                r.debug.import=None;r.notice=tr("已导入规则与 Values").into();r.sync();
            }else if let Some(import)=&mut r.debug.import{
                import.preview=data.clone();
                import.changed=false;
            }
        });
    }

    pub(super) fn import_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let import = self.debug.import.as_ref().unwrap();
        let busy = self.pending.is_some();
        let mut files = controls(c);
        for (values, key, label) in [
            (false, "rules", "规则文件或 Recho 导出包"),
            (true, "values", "Values 文件"),
        ] {
            if import.values && !values {
                continue;
            }
            let present = import.files[key].is_string();
            let name = text(&import.files[key]);
            files = files.child(Button::new(label).small().disabled(busy)
                .map(|button| if present {
                    let remove = tr("移除{0}").replace("{0}", name);
                    button.label(name.to_owned()).child(glyph("\u{e5cd}")).tooltip(remove.clone()).accessibility_label(remove)
                } else {
                    button.label(tr(label))
                })
                .on_click(cx.listener(move |r, _, _, cx| {
                    r.request(json!({"type":if present{"remove_import"}else{"pick_import"},"values":values}), |r, data, _, _| {
                        if let Some(import) = &mut r.debug.import {
                            import.files = data.clone();
                            import.preview = Value::Null;
                            import.choices = json!({});
                        }
                    });
                    cx.notify();
                })));
        }
        let mut view = div()
            .id("rule-preview")
            .min_h_0()
            .flex_1()
            .overflow_y_scrollbar()
            .p(px(16.));
        let preview = &import.preview;
        let mut ready =
            preview["canImport"] == true && !import.changed && !preview["expected"].is_null();
        if !preview.is_null() {
            view = view.child(format!(
                "{} {} · {} {}",
                preview["counts"]["files"],
                tr("份规则文件"),
                preview["counts"]["values"],
                tr("个 Values")
            ));
        }
        for (i, conflict) in items(&preview["conflicts"]).iter().enumerate() {
            let key = text(&conflict["key"]);
            ready &= !import.choices[key].is_null();
            let id = key.to_owned();
            let options = [("keep", "保留现有"), ("replace", "替换现有")];
            view = view.child(
                controls(c).child(text(&conflict["name"]).to_owned()).child(
                    RadioGroup::horizontal(("import-conflict", i))
                        .gap(px(8.))
                        .disabled(busy)
                        .selected_index(options.iter().position(|(v, _)| import.choices[key] == *v))
                        .children(
                            options.map(|(v, label)| Radio::new((v, i)).small().label(tr(label))),
                        )
                        .on_change(cx.listener(move |r, index: &usize, _, cx| {
                            if let Some(import) = &mut r.debug.import {
                                import.choices[&id] = json!(options[*index].0);
                                import.changed = true;
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        for item in items(&preview["diagnostics"]) {
            view = view.child(div().text_color(c.bad).child(format!(
                "{}:{}  {}",
                text(&item["file"]),
                item["line"],
                tr_message(text(&item["message"]))
            )));
        }
        if import.changed {
            view = view.child(tr("冲突选择已更改，请重新预览导入。"));
        }
        column().child(files).child(view).child(
            controls(c)
                .child(button(cx, "取消", |r, _, _| r.debug.import = None).disabled(busy))
                .child(
                    button(cx, "预览导入", |r, _, _| r.inspect(false))
                        .disabled(busy || import.files.is_null()),
                )
                .child(button(cx, "导入", |r, _, _| r.inspect(true)).disabled(busy || !ready)),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::{DebugPanel, Value, edited_message, json};
    #[test]
    fn unedited_binary_and_repeated_headers_are_preserved() {
        let response = json!({"phase":"response","response":{"status":200,"headers":{"set-cookie":["a","b"]},"bodyBase64":"AAAB"}});
        let headers = "set-cookie: a\nset-cookie: b";
        assert_eq!(
            edited_message(&response, "200", "", headers, None).unwrap(),
            Value::Null
        );
        assert_eq!(
            edited_message(&response, "201", "", headers, Some("AAAB")).unwrap(),
            json!({"status":201})
        );
        assert!(edited_message(&response, "600", "", headers, None).is_err());
    }

    #[test]
    fn script_replies_follow_their_request_even_after_a_tab_closes() {
        let mut panel = DebugPanel::default();
        let a = Some("left".to_owned());
        let b = Some("right".to_owned());
        panel.streams.entry(a.clone()).or_default().pending = Some(40);
        panel.streams.entry(b.clone()).or_default().pending = Some(41);
        let reply = |id| json!({"request":id,"data":{"revision":7,"logs":[{"text":"right"}]}});
        assert_eq!(panel.receive(&reply(41)), Some(true));
        assert_eq!(panel.streams[&b].logs[0]["text"], "right");
        assert!(panel.streams[&a].logs.is_null());
        panel.streams.remove(&a);
        assert_eq!(panel.receive(&reply(40)), None);
        assert_eq!(panel.streams[&b].revision, 7);
    }
}
