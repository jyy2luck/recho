use super::drag::DragItem;
use super::*;
use gpui_kit::component::input::{EditorState, TextDecorationCollection};

pub(super) enum Field {
    Line(Entity<InputState>),
    Multi(Entity<TextareaState>),
    Code(
        Entity<EditorState>,
        Option<(Option<[Hsla; 4]>, TextDecorationCollection)>,
    ),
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

fn serialize_fields(fields: &Value, headers: bool) -> String {
    items(fields)
        .iter()
        .filter(|field| {
            field["enabled"] != false
                && (!text(&field["name"]).is_empty()
                    || !text(&field["value"]).is_empty()
                    || !text(&field["raw"]).is_empty())
        })
        .map(|field| {
            if field["raw"].is_string()
                && field["originalName"] == field["name"]
                && field["originalValue"] == field["value"]
            {
                text(&field["raw"]).to_owned()
            } else if headers {
                format!("{}: {}", text(&field["name"]), text(&field["value"]))
            } else {
                url::form_urlencoded::Serializer::new(String::new())
                    .append_pair(text(&field["name"]), text(&field["value"]))
                    .finish()
            }
        })
        .collect::<Vec<_>>()
        .join(if headers { "\r\n" } else { "&" })
}

fn request_host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| tr("未命名").into())
}

fn update_request_name(draft: &mut Value, url: &Value) -> bool {
    if draft["collectionEntryID"].is_string() || draft["name"] != request_host(text(&draft["url"]))
    {
        return false;
    }
    let next = request_host(text(url));
    if draft["name"] == next {
        return false;
    }
    draft["name"] = next.into();
    true
}

pub(super) fn sync_headers(draft: &mut Value) {
    let source = text(&draft["headers"])
        .lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if draft["headerFields"].is_array()
        && serialize_fields(&draft["headerFields"], true) == source.join("\r\n")
    {
        return;
    }
    let fields=source.into_iter().map(|raw|{
        let (name,value)=raw.match_indices(':').find(|(i,_)|*i>0).map_or((raw.trim(),""),|(i,_)|(raw[..i].trim(),raw[i+1..].trim()));
        json!({"name":name,"value":value,"originalName":name,"originalValue":value,"enabled":true,"raw":raw})
    }).collect::<Vec<_>>();
    draft["headerFields"] = Value::Array(fields);
}

pub(super) fn sync_params(draft: &mut Value) {
    let query = text(&draft["url"])
        .split('#')
        .next()
        .unwrap_or_default()
        .split_once('?')
        .map_or("", |(_, q)| q);
    if draft["queryFields"].is_array() && serialize_fields(&draft["queryFields"], false) == query {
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
    let query = serialize_fields(&draft["queryFields"], false);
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
        if key == "url"
            && self.sheet.is_none()
            && update_request_name(&mut self.edit().draft, &value)
        {
            self.fields().remove("name");
        }
        let doc = self.data_mut();
        if key.starts_with('/') {
            let Some((path, last)) = key.rsplit_once('/') else {
                return;
            };
            if let Some((field, row)) = path.trim_start_matches('/').split_once('/')
                && matches!(field, "queryFields" | "headerFields")
                && row.parse::<usize>().ok() == Some(items(&doc[field]).len())
            {
                if text(&value).is_empty() {
                    return;
                }
                if !doc[field].is_array() {
                    doc[field] = json!([])
                }
                doc[field]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"enabled":true,"name":"","value":""}));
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
                    self.fields()
                        .retain(|key, _| !key.starts_with("/queryFields/"));
                }
                self.edit().schema = Value::Null;
            } else if key.starts_with("/queryFields/") || key == "queryFields" {
                sync_url(&mut self.edit().draft);
                self.fields().remove("url");
            } else if key.starts_with("/headerFields/") || key == "headerFields" {
                self.edit().draft["headers"] = json!(serialize_fields(
                    &self.current().draft["headerFields"],
                    true
                ));
            } else if key == "body" {
                self.edit().draft["bodyIncomplete"] = json!(false);
            } else if key == "protoRoot" {
                self.edit().schema = Value::Null;
            } else if matches!(key, "bodyMode" | "websocketMode") {
                self.fields().remove("body");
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
        let protocol = matches!(text(self.get("kind")), "grpc" | "websocket" | "protobuf");
        let placeholder: SharedString = if let Some(index) = key
            .strip_prefix("/entry/variables/")
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(n, _)| n.parse::<usize>().ok())
        {
            format!("{} {}", tr(hint), index + 1).into()
        } else {
            tr(hint).into()
        };
        if !self.fields().contains_key(key) {
            let v = self.get(key);
            let val = if key == "redirectLimit" && v.is_null() {
                if self.get("followRedirects") == true {
                    "10".into()
                } else {
                    "0".into()
                }
            } else if key == "requestTimeout" && v.is_null() {
                "0".into()
            } else if protocol && v.is_number() {
                v.as_f64().unwrap().to_string()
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
                        .placeholder(placeholder.clone())
                        .default_value(val)
                });
                cx.subscribe(&state, move |this, f, e: &InputEvent, cx| {
                    if k == "url"
                        && matches!(e, InputEvent::PressEnter { .. })
                        && this.sheet.is_none()
                        && matches!(this.active_field(&k),Some(Field::Line(s)) if *s==f)
                        && matches!(text(&this.current().draft["kind"]), "http" | "rawHTTP")
                        && this.current().sending.is_none()
                    {
                        this.dispatch("send");
                        cx.notify();
                        return;
                    }
                    if matches!(e, InputEvent::Change)
                        && matches!(this.active_field(&k),Some(Field::Line(s)) if *s==f)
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
            } else if !protocol
                && matches!(
                    key,
                    "body" | "description" | "pythonScript" | "beforeScript" | "afterScript"
                )
            {
                let language = match key {
                    "pythonScript" => "python",
                    "beforeScript" | "afterScript" => "javascript",
                    "description" => "markdown",
                    _ if self.get("bodyMode") == "JSON" => "json",
                    _ if self.get("bodyMode") == "XML" => "xml",
                    _ => "plain",
                };
                let state = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .scroll_beyond_last_line(Some(1))
                        .language(language)
                        .searchable(true)
                        .line_number(true)
                        .active_line_only_when_focused(true)
                        .soft_wrap(true)
                        .default_value(val)
                });
                cx.subscribe(&state, move |this, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change)
                        && matches!(this.active_field(&k), Some(Field::Code(s, ..)) if *s==f)
                    {
                        if let Some(Field::Code(_, Some((palette, _)))) = this.fields().get_mut(&k)
                        {
                            *palette = None;
                        }
                        this.set(&k, Value::String(f.read(cx).value().to_string()), cx);
                    }
                })
                .detach();
                let highlight = (language == "json").then(|| {
                    state.update(cx, |editor, cx| {
                        (None, editor.create_decorations_collection(Vec::new(), cx))
                    })
                });
                Field::Code(state, highlight)
            } else {
                let state = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(lines)
                        .placeholder(tr(hint))
                        .default_value(val)
                });
                cx.subscribe(&state, move |this, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change)
                        && matches!(this.active_field(&k),Some(Field::Multi(s)) if *s==f)
                    {
                        let s = f.read(cx).value().to_string();
                        this.set(&k, Value::String(s), cx);
                    }
                })
                .detach();
                Field::Multi(state)
            };
            self.fields().insert(key.to_owned(), field);
        }
        let fill = matches!(
            key,
            "body" | "description" | "pythonScript" | "beforeScript" | "afterScript"
        );
        let el = div().flex_1().min_w_0();
        let surface = Colors::new(window).surface;
        let label = tr(match key {
            "url" if self.get("kind") == "rawHTTP" => "服务器 URL",
            "url" => "请求 URL",
            "timeout" => "超时（秒）",
            "pingInterval" => "Ping 间隔（秒）",
            "headers" => "请求头",
            "protoRoot" => "入口规范文件名（可选）",
            "subprotocols" => "子协议",
            "body" if protocol => "消息内容",
            _ if key.ends_with("/name") => "名称",
            _ if key.ends_with("/value") => "值",
            _ => hint,
        });
        let pair = key.starts_with("/queryFields/") || key.starts_with("/headerFields/");
        let field = self.fields().get_mut(key).unwrap();
        if let Field::Code(editor, Some((palette, marks))) = field {
            let colors = Colors::new(window);
            if *palette != Some(colors.json) {
                marks.set(
                    crate::rules::syntax(&editor.read(cx).value(), "json", colors),
                    cx,
                );
                *palette = Some(colors.json);
            }
        }
        let field = &*field;
        match field {
            Field::Line(s) if s.read(cx).presentation().placeholder() != &placeholder => {
                s.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
            }
            Field::Multi(s) if s.read(cx).presentation().placeholder() != &placeholder => {
                s.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
            }
            _ => {}
        }
        match field {
            Field::Line(state) => el.child(
                Input::new(state)
                    .small()
                    .bg(surface)
                    .h(px(if protocol { 30. } else { 26. }))
                    .when(pair, |e| {
                        e.text_size(crate::content_font())
                            .h(crate::content_font() + px(12.))
                    })
                    .aria_label(label)
                    .when(pair || key.starts_with("/entry/variables/"), |e| {
                        e.appearance(false).bordered(false).focus_bordered(true)
                    }),
            ),
            Field::Code(state, ..) => el
                .font_family(CODE)
                .when(fill, |el| el.min_h(px(90.)))
                .child(
                    crate::chrome::source_editor(state, Colors::new(window))
                        .aria_label(label)
                        .w_full()
                        .map(|e| {
                            if fill {
                                e.h(relative(1.))
                            } else {
                                e.h((crate::content_font() + px(8.)) * lines as f32 + px(16.))
                            }
                        }),
                ),
            Field::Multi(state) if protocol => el.child(
                Textarea::new(state)
                    .text_size(crate::content_font())
                    .aria_label(label)
                    .bg(surface)
                    .w_full()
                    .line_height(crate::content_font() + px(3.))
                    .h((crate::content_font() + px(3.)) * lines as f32 + px(12.)),
            ),
            Field::Multi(state) => el.font_family(CODE).child(
                Textarea::new(state)
                    .text_size(crate::content_font())
                    .aria_label(label)
                    .bg(surface)
                    .w_full()
                    .h((crate::content_font() + px(8.)) * lines as f32 + px(16.)),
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
        options: &'static [(&str, &str)],
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        use gpui_kit::component::radio::{Radio, RadioGroup};
        let value = self.get(key).as_str().unwrap_or(options[0].0);
        let key = key.to_owned();
        RadioGroup::horizontal(key.clone())
            .gap(px(8.))
            .selected_index(options.iter().position(|&(id, _)| id == value))
            .children(
                options
                    .iter()
                    .map(|&(id, label)| Radio::new(id).small().label(tr(label))),
            )
            .on_change(cx.listener(move |this, i: &usize, _, cx| {
                this.set(&key, json!(options[*i].0), cx);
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
        let env = key == "/entry/variables";
        let inline = matches!(key, "queryFields" | "headerFields");
        if env {
            table = table.gap_0();
        }
        if inline {
            table = table.gap_0();
            if key == "headerFields" {
                table = table.child(
                    row()
                        .h(px(26.))
                        .bg(c.chrome)
                        .font_weight(FontWeight::SEMIBOLD)
                        .border_b_1()
                        .border_color(c.line)
                        .child(div().w(px(40.)).text_center().child(tr("启用")))
                        .child(div().flex_1().child(tr("名称")))
                        .child(div().flex_1().child(tr("值")))
                        .child(div().w(px(40.))),
                );
            }
        }
        for i in 0..count + usize::from(inline) {
            let base = if key.starts_with('/') {
                format!("{key}/{i}")
            } else {
                format!("/{key}/{i}")
            };
            let name = self.field(
                &format!("{base}/name"),
                if inline && i < count { "" } else { "名称" },
                1,
                window,
                cx,
            );
            let value = self.field(
                &format!("{base}/value"),
                if inline && i < count { "" } else { "值" },
                1,
                window,
                cx,
            );
            table = table.child(
                row()
                    .id(("pair-row", i))
                    .when(key == "/entry/variables", |line| {
                        let drag = DragItem::variable(i, text(&self.get(key)[i]["name"]));
                        line.child(
                            div()
                                .id(("variable-drag", i))
                                .w(px(14.))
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
                                api.fields()
                                    .retain(|field, _| !field.starts_with("/entry/variables/"));
                                api.set(key, json!(values), cx);
                                cx.stop_propagation();
                            },
                        ))
                    })
                    .map(|e| {
                        if inline || env {
                            let enabled = format!("{base}/enabled");
                            let checked = self.get(&enabled) != false;
                            e.h(if env {
                                px(30.)
                            } else {
                                crate::content_font() + px(13.)
                            })
                            .border_b_1()
                            .border_color(c.line)
                            .hover(move |s| s.bg(c.hover))
                            .when(!checked, |e| e.text_color(c.muted))
                            .child(
                                div().w(px(40.)).flex().justify_center().child(
                                    Checkbox::new(SharedString::from(enabled.clone()))
                                        .accessibility_label(format!("{} {}", tr("启用"), i + 1))
                                        .checked(checked)
                                        .disabled(i == count)
                                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                            this.set(&enabled, json!(on), cx)
                                        })),
                                ),
                            )
                        } else {
                            e.child(self.check(&format!("{base}/enabled"), "启用", true, cx))
                        }
                    })
                    .child(name)
                    .child(value)
                    .when(files, |el| {
                        el.child(self.check(&format!("{base}/isFile"), "文件", false, cx))
                    })
                    .when(i < count || inline, |el| {
                        let remove = Button::new(("remove-pair", i))
                            .small()
                            .ghost()
                            .disabled(i == count)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let mut list = items(this.get(key)).to_vec();
                                if i >= list.len() {
                                    return;
                                }
                                list.remove(i);
                                let prefix = format!("/{}/", key.trim_start_matches('/'));
                                this.fields().retain(|field, _| !field.starts_with(&prefix));
                                this.set(key, json!(list), cx);
                                if inline {
                                    let next = format!("{prefix}{i}/name");
                                    this.field(&next, "名称", 1, w, cx);
                                    if let Some(Field::Line(s)) = this.fields().get(&next) {
                                        s.update(cx, |s, cx| s.focus(w, cx));
                                    }
                                }
                            }));
                        if inline || env {
                            el.child(
                                div().w(px(40.)).flex().justify_center().child(
                                    remove
                                        .size(px(26.))
                                        .tooltip(tr("删除"))
                                        .accessibility_label(format!("{} {}", tr("删除"), i + 1))
                                        .child(crate::glyph("\u{e872}")),
                                ),
                            )
                        } else {
                            el.child(remove.label(tr("删除")))
                        }
                    }),
            );
        }
        if inline || env {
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
                cx,
            ));
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{serialize_fields, sync_headers, sync_params, sync_url};
    #[test]
    fn url_edits_only_rename_independent_default_titles() {
        let mut draft = json!({"url":"http://old.test:3000/a","name":"old.test"});
        assert!(super::update_request_name(
            &mut draft,
            &json!("https://new.test/path?key=1")
        ));
        assert_eq!(draft["name"], "new.test");
        draft["name"] = json!("user title");
        assert!(!super::update_request_name(
            &mut draft,
            &json!("https://other.test")
        ));
        draft["name"] = json!("old.test");
        draft["collectionEntryID"] = json!("saved");
        assert!(!super::update_request_name(
            &mut draft,
            &json!("https://other.test")
        ));
        assert_eq!(draft["name"], "old.test");
    }
    #[test]
    fn header_rows_keep_duplicates_spacing_colons_and_disabled_values() {
        let mut draft = json!({"headers":"X-Tag:one\nX-Tag: two\r\n:path: /v1:2\r\n"});
        sync_headers(&mut draft);
        assert_eq!(draft["headerFields"][2]["name"], ":path");
        assert_eq!(draft["headerFields"][2]["value"], "/v1:2");
        draft["headerFields"][1]["enabled"] = json!(false);
        draft["headers"] = json!(serialize_fields(&draft["headerFields"], true));
        assert_eq!(draft["headers"], "X-Tag:one\r\n:path: /v1:2");
        sync_headers(&mut draft);
        assert_eq!(draft["headerFields"][1]["enabled"], false);
        draft["headerFields"][1]["enabled"] = json!(true);
        draft["headerFields"][1]["value"] = json!("updated");
        assert_eq!(
            serialize_fields(&draft["headerFields"], true),
            "X-Tag:one\r\nX-Tag: updated\r\n:path: /v1:2"
        );
    }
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
