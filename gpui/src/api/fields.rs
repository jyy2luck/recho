use super::drag::DragItem;
use super::*;
use gpui_kit::component::input::{Editor, EditorState};

pub(super) enum Field {
    Line(Entity<InputState>),
    Multi(Entity<TextareaState>),
    Code(Entity<EditorState>),
}

pub(super) fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

pub(super) fn row() -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap(px(8.))
        .min_w_0()
}
pub(super) fn stack() -> Div {
    div().flex().flex_col().gap(px(8.)).min_w_0().flex_none()
}

pub(super) fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    cx: &Context<Api>,
    handler: impl Fn(&mut Api, &mut Window, &mut Context<Api>) + 'static,
) -> Button {
    Button::new(id)
        .small()
        .label(tr(label))
        .on_click(cx.listener(move |this, _, w, cx| {
            handler(this, w, cx);
            cx.notify();
        }))
}

pub(super) fn action(
    label: &'static str,
    cx: &Context<Api>,
    handler: impl Fn(&mut Api) + 'static,
) -> Button {
    button(label, label, cx, move |this, _, _| handler(this))
}

fn query_string(fields: &Value) -> String {
    items(fields)
        .iter()
        .filter(|field| {
            field["enabled"] != false
                && (!text(&field["name"]).is_empty() || !text(&field["value"]).is_empty())
        })
        .map(|field| {
            if field["raw"].is_string()
                && field["originalName"] == field["name"]
                && field["originalValue"] == field["value"]
            {
                text(&field["raw"]).to_owned()
            } else {
                url::form_urlencoded::Serializer::new(String::new())
                    .append_pair(text(&field["name"]), text(&field["value"]))
                    .finish()
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

pub(super) fn sync_params(draft: &mut Value) {
    let query = text(&draft["url"])
        .split('#')
        .next()
        .unwrap_or_default()
        .split_once('?')
        .map_or("", |(_, q)| q);
    if draft["queryFields"].is_array() && query_string(&draft["queryFields"]) == query {
        return;
    }
    let fields:Vec<Value>=query.split('&').filter(|s|!s.is_empty()).filter_map(|raw|{
        let (k,v)=url::form_urlencoded::parse(raw.as_bytes()).next()?;
        Some(json!({"name":k,"value":v,"raw":raw,"originalName":k,"originalValue":v,"enabled":true}))
    }).collect();
    draft["queryFields"] = json!(fields);
}
fn sync_url(draft: &mut Value) {
    let url = text(&draft["url"]);
    let (part, suffix) = url.split_at(url.find('#').unwrap_or(url.len()));
    let base = part.split('?').next().unwrap_or_default();
    let query = query_string(&draft["queryFields"]);
    draft["url"] = json!(format!(
        "{base}{}{query}{suffix}",
        if query.is_empty() { "" } else { "?" }
    ));
}

impl Api {
    pub(super) fn data(&self) -> &Value {
        if let Some(s) = &self.sheet {
            &s.value
        } else {
            &self.current().draft
        }
    }
    pub(super) fn data_mut(&mut self) -> &mut Value {
        if let Some(s) = &mut self.sheet {
            &mut s.value
        } else {
            &mut self.requests[self.active].draft
        }
    }
    pub(super) fn get(&self, key: &str) -> &Value {
        if key.starts_with('/') {
            self.data().pointer(key).unwrap_or(&Value::Null)
        } else {
            &self.data()[key]
        }
    }
    pub(super) fn set(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let doc = self.data_mut();
        if key.starts_with('/') {
            let Some((path, last)) = key.rsplit_once('/') else {
                return;
            };
            if let Some(index) = path
                .strip_prefix("/queryFields/")
                .and_then(|s| s.parse::<usize>().ok())
            {
                if index == items(&doc["queryFields"]).len() {
                    if !doc["queryFields"].is_array() {
                        doc["queryFields"] = json!([])
                    }
                    doc["queryFields"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"enabled":true,"name":"","value":""}));
                }
            }
            if let Some(target) = doc.pointer_mut(path) {
                target[last] = value;
            }
        } else {
            doc[key] = value;
        }
        if key == "source"
            && self
                .sheet
                .as_ref()
                .is_some_and(|s| s.title == "导入分享脚本")
        {
            self.data_mut()["preview"] = Value::Null;
        }
        if self.sheet.is_none() {
            if key == "url" {
                if self.current().draft["kind"] == "http" {
                    sync_params(&mut self.edit().draft);
                    self.fields
                        .retain(|key, _| !key.starts_with("/queryFields/"));
                }
                self.edit().schema = Value::Null;
            } else if key.starts_with("/queryFields/") || key == "queryFields" {
                sync_url(&mut self.edit().draft);
                self.fields.remove("url");
            } else if key == "body" {
                self.edit().draft["bodyIncomplete"] = json!(false);
            } else if key == "protoRoot" {
                self.edit().schema = Value::Null;
            } else if matches!(key, "bodyMode" | "websocketMode") {
                self.fields.remove("body");
            }
        }
        self.changed(cx);
        if key == "url" && self.sheet.is_none() && self.current().draft["kind"] == "http" {
            let raw = text(&self.current().draft["url"]);
            if matches!(raw.split_whitespace().next(), Some("curl" | "curl.exe"))
                && raw.split_whitespace().nth(1).is_some()
            {
                self.workspace(
                    json!({"type":"parse_curl","text":raw}),
                    Pending::ParseCurl(self.current().version),
                );
            }
        }
    }

    pub(super) fn field(
        &mut self,
        key: &str,
        hint: &'static str,
        lines: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if !self.fields.contains_key(key) {
            let v = self.get(key);
            let val = if key == "redirectLimit" && v.is_null() {
                if self.get("followRedirects") == true {
                    "10".into()
                } else {
                    "0".into()
                }
            } else if key == "requestTimeout" && v.is_null() {
                "0".into()
            } else if v.is_number() {
                v.to_string()
            } else {
                text(v).to_owned()
            };
            let k = key.to_owned();
            let field = if lines == 1 {
                let masked = key.ends_with("authorizationSecret");
                let state = cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(masked)
                        .placeholder(tr(hint))
                        .default_value(val)
                });
                cx.subscribe(&state, move |this, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change)
                        && matches!(this.fields.get(&k),Some(Field::Line(s)) if *s==f)
                    {
                        let s = f.read(cx).value().to_string();
                        let value = match k.as_str() {
                            "requestTimeout" | "timeout" | "pingInterval" => {
                                s.parse::<f64>().map_or_else(|_| json!(-1), |n| json!(n))
                            }
                            "redirectLimit" => {
                                s.parse::<u64>().map_or_else(|_| json!(-1), |n| json!(n))
                            }
                            _ => Value::String(s),
                        };
                        this.set(&k, value, cx);
                    }
                })
                .detach();
                Field::Line(state)
            } else if matches!(
                key,
                "body" | "description" | "pythonScript" | "beforeScript" | "afterScript"
            ) {
                let language = match key {
                    "pythonScript" => "python",
                    "beforeScript" | "afterScript" => "javascript",
                    "description" => "markdown",
                    _ if self.get("kind") == "grpc"
                        || self.get("bodyMode") == "JSON"
                        || self.get("websocketMode") == "JSON" =>
                    {
                        "json"
                    }
                    _ if self.get("bodyMode") == "XML" || self.get("websocketMode") == "XML" => {
                        "xml"
                    }
                    _ => "plain",
                };
                let state = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(language)
                        .searchable(true)
                        .line_number(true)
                        .soft_wrap(true)
                        .default_value(val)
                });
                cx.subscribe(&state, move |this, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change)
                        && matches!(this.fields.get(&k), Some(Field::Code(s)) if *s==f)
                    {
                        this.set(&k, Value::String(f.read(cx).value().to_string()), cx);
                    }
                })
                .detach();
                Field::Code(state)
            } else {
                let state = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(lines)
                        .placeholder(tr(hint))
                        .default_value(val)
                });
                cx.subscribe(&state, move |this, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change)
                        && matches!(this.fields.get(&k),Some(Field::Multi(s)) if *s==f)
                    {
                        let s = f.read(cx).value().to_string();
                        this.set(&k, Value::String(s), cx);
                    }
                })
                .detach();
                Field::Multi(state)
            };
            self.fields.insert(key.to_owned(), field);
        }
        let el = div().flex_1().min_w_0();
        match &self.fields[key] {
            Field::Line(state) => el.child(Input::new(state).small()),
            Field::Code(state) => el
                .font_family(CODE)
                .child(Editor::new(state).w_full().h(px(lines as f32 * 20. + 16.))),
            Field::Multi(state) => el.font_family(CODE).child(
                Textarea::new(state)
                    .w_full()
                    .h(px(lines as f32 * 20. + 16.)),
            ),
        }
    }
    pub(super) fn labeled(
        &mut self,
        key: &str,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        row()
            .child(div().w(px(125.)).child(tr(label)))
            .child(self.field(key, label, 1, window, cx))
    }
    pub(super) fn check(
        &self,
        key: &str,
        label: &'static str,
        default: bool,
        cx: &Context<Self>,
    ) -> Checkbox {
        let checked = self.get(key).as_bool().unwrap_or(default);
        let k = key.to_owned();
        Checkbox::new(SharedString::from(k.clone()))
            .label(tr(label))
            .checked(checked)
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.set(&k, json!(checked), cx);
            }))
    }

    pub(super) fn choices(
        &self,
        key: &str,
        options: &[(&'static str, &'static str)],
        c: Colors,
        cx: &Context<Self>,
    ) -> Div {
        let value = self.get(key).as_str().unwrap_or(options[0].0);
        row()
            .flex_wrap()
            .children(options.iter().map(|&(id, label)| {
                let k = key.to_owned();
                div()
                    .id(SharedString::from(format!("{key}-{id}")))
                    .px(px(8.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .focusable()
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.chrome))
                    .focus_visible(move |s| s.bg(c.selected))
                    .when(value == id, |el| {
                        el.bg(c.selected).font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(tr(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set(&k, json!(id), cx);
                    }))
            }))
    }

    pub(super) fn pairs(
        &mut self,
        key: &'static str,
        files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut table = stack();
        let c = Colors::new(window);
        let count = items(self.get(key)).len();
        let query = key == "queryFields";
        for i in 0..count + usize::from(query) {
            let base = if key.starts_with('/') {
                format!("{key}/{i}")
            } else {
                format!("/{key}/{i}")
            };
            let name = self.field(&format!("{base}/name"), "名称", 1, window, cx);
            let value = self.field(&format!("{base}/value"), "值", 1, window, cx);
            table = table.child(
                row()
                    .id(("pair-row", i))
                    .when(key == "/entry/variables", |line| {
                        let drag = DragItem::variable(i, text(&self.get(key)[i]["name"]));
                        line.child(
                            div()
                                .id(("variable-drag", i))
                                .w(px(20.))
                                .text_color(c.muted)
                                .cursor_move()
                                .child("⠿")
                                .on_drag(drag, |payload, _, _, cx| cx.new(|_| payload.clone())),
                        )
                        .drag_over::<DragItem>(move |s, from, _, _| {
                            if from.kind == "variable" {
                                s.bg(c.selected)
                            } else {
                                s
                            }
                        })
                        .on_drop(cx.listener(
                            move |api, source: &DragItem, _, cx| {
                                if source.kind != "variable" {
                                    return;
                                }
                                let Some(from) = source.id.parse::<usize>().ok() else {
                                    return;
                                };
                                let mut values = items(api.get(key)).to_vec();
                                if from == i || from >= values.len() || i >= values.len() {
                                    return;
                                }
                                let value = values.remove(from);
                                values.insert(i, value);
                                api.fields
                                    .retain(|field, _| !field.starts_with("/entry/variables/"));
                                api.set(key, json!(values), cx);
                                cx.stop_propagation();
                            },
                        ))
                    })
                    .map(|e| {
                        if i == count {
                            e.child(crate::glyph("\u{e835}").text_color(c.muted))
                        } else {
                            e.child(self.check(
                                &format!("{base}/enabled"),
                                if query { "" } else { "启用" },
                                true,
                                cx,
                            ))
                        }
                    })
                    .child(name)
                    .child(value)
                    .when(files, |el| {
                        el.child(self.check(&format!("{base}/isFile"), "文件", false, cx))
                    })
                    .when(i < count, |el| {
                        el.child(
                            button(("remove-pair", i), "删除", cx, move |this, _, cx| {
                                let mut list = items(this.get(key)).to_vec();
                                if i >= list.len() {
                                    return;
                                }
                                list.remove(i);
                                this.fields.clear();
                                this.set(key, json!(list), cx);
                            })
                            .ghost(),
                        )
                    }),
            );
        }
        if query {
            return table;
        }
        table.child(row().child(button(
            "add-pair",
            "添加字段",
            cx,
            move |this, _, cx| {
                let mut list = items(this.get(key)).to_vec();
                list.push(json!({"enabled":true,"name":"","value":""}));
                this.set(key, json!(list), cx);
            },
        )))
    }

    pub(super) fn auth(
        &mut self,
        prefix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = format!("{prefix}authorizationType");
        let mut panel = stack().child(self.choices(
            &kind,
            &[
                ("Inherit", "继承集合授权"),
                ("无", "无"),
                ("Basic", "Basic"),
                ("Digest", "Digest"),
                ("Bearer", "Bearer"),
                ("API Key", "API Key"),
            ],
            Colors::new(window),
            cx,
        ));
        let auth = text(self.get(&kind)).to_owned();
        if matches!(auth.as_str(), "Inherit" | "无" | "") {
            return panel;
        }
        if auth != "Bearer" {
            panel = panel.child(self.labeled(
                &format!("{prefix}authorizationUser"),
                if auth == "API Key" {
                    "名称"
                } else {
                    "用户名"
                },
                window,
                cx,
            ));
        }
        panel = panel.child(self.labeled(
            &format!("{prefix}authorizationSecret"),
            if auth == "Bearer" {
                "Token"
            } else if auth == "API Key" {
                "值"
            } else {
                "密码"
            },
            window,
            cx,
        ));
        if auth == "API Key" {
            panel = panel.child(self.choices(
                &format!("{prefix}authorizationLocation"),
                &[("header", "请求头"), ("query", "查询参数")],
                Colors::new(window),
                cx,
            ));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{sync_params, sync_url};
    use serde_json::json;
    #[test]
    fn query_edits_keep_repeated_keys_original_encoding_and_fragment() {
        let mut d = json!({"url":"https://example.test/?a=1&a=x%20y&empty#part"});
        sync_params(&mut d);
        d["queryFields"][0]["value"] = json!("a+b");
        sync_url(&mut d);
        assert_eq!(d["url"], "https://example.test/?a=a%2Bb&a=x%20y&empty#part");
        d["queryFields"][1]["enabled"] = json!(false);
        sync_url(&mut d);
        sync_params(&mut d);
        assert_eq!(d["url"], "https://example.test/?a=a%2Bb&empty#part");
        assert_eq!(d["queryFields"][1]["enabled"], false);
    }
}
