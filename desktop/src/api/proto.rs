use super::*;
use crate::chrome::form_row;
use crate::settings::{btn, choice};
use gpui_kit::component::{WindowExt, dialog::DialogEntrance};

pub(super) struct Proto {
    client: Client,
    pub(super) pending: Option<u64>,
    specs: Value,
    id: Value,
    name: Entity<InputState>,
    source: Entity<TextareaState>,
    status: String,
}

impl Api {
    pub(super) fn open_proto(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| {
            let mut editor = Proto {
                client: self.client.clone(),
                pending: None,
                specs: Value::Null,
                id: Value::Null,
                name: cx.new(|cx| InputState::new(w, cx)),
                source: cx.new(|cx| TextareaState::new(w, cx).rows(12)),
                status: String::new(),
            };
            editor.show(&Value::Null, w, cx);
            editor.request(json!({"type":"list_specs"}));
            editor
        });
        self.proto = Some(editor.downgrade());
        w.open_dialog(cx, move |dialog, w, cx| {
            crate::chrome::style_dialog(dialog, w, cx, false)
                .centered()
                .width(px(600.))
                .entrance(DialogEntrance::None)
                .overlay(true)
                .title(tr("Protobuf 规范"))
                .child(editor.clone())
                .footer(
                    row()
                        .justify_end()
                        .child(btn("关闭").on_click(|_, w, cx| w.close_dialog(cx))),
                )
        });
    }
}

impl Proto {
    fn show(&mut self, spec: &Value, w: &mut Window, cx: &mut Context<Self>) {
        self.id = spec["id"].clone();
        self.name.update(cx, |s, cx| {
            s.set_value(
                spec["name"].as_str().unwrap_or("service.proto").to_owned(),
                w,
                cx,
            )
        });
        self.source.update(cx, |s, cx| {
            s.set_value(
                spec["source"]
                    .as_str()
                    .unwrap_or("syntax = \"proto3\";\n")
                    .to_owned(),
                w,
                cx,
            )
        });
        self.status.clear();
    }
    fn request(&mut self, action: Value) {
        let seq = self.client.id();
        self.pending = Some(seq);
        self.status = tr(if action["type"] == "save_spec" {
            "正在校验规范"
        } else {
            "正在读取"
        })
        .into();
        self.client
            .send(json!({"type":"record_workspace","request":seq,"action":action}));
    }
    pub(super) fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        self.pending = None;
        self.status = text(&msg["error"]).into();
        let data = &msg["data"];
        if data["spec"].is_object() {
            self.show(&data["spec"], w, cx);
        }
        if data["specs"].is_array() {
            self.specs = data["specs"].clone();
            if data["spec"].is_object() {
                self.status = tr("规范已保存").into()
            }
        }
        cx.notify();
    }
}

impl Render for Proto {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.pending.is_some();
        let mut options = vec![(String::new(), tr("新建 Protobuf").into())];
        options.extend(
            items(&self.specs)
                .iter()
                .map(|spec| (text(&spec["id"]).into(), text(&spec["name"]).into())),
        );
        let select = choice(
            "规范",
            text(&self.id),
            options,
            None,
            busy,
            cx,
            |v, id, w, cx| {
                if id == text(&v.id) {
                    return;
                }
                if id.is_empty() {
                    v.show(&Value::Null, w, cx)
                } else {
                    v.request(json!({"type":"read_spec","id":id}))
                }
            },
        );
        stack()
            .gap(px(6.))
            .text_size(crate::ui_font())
            .child(form_row("规范", select))
            .child(form_row(
                "名称",
                Input::new(&self.name)
                    .bg(Colors::new(w).surface)
                    .small()
                    .h(px(30.))
                    .aria_label(tr("名称"))
                    .disabled(busy),
            ))
            .child(form_row(
                "源码",
                Textarea::new(&self.source)
                    .bg(Colors::new(w).surface)
                    .w_full()
                    .h(px(215.))
                    .disabled(busy),
            ))
            .child(
                btn("校验并保存")
                    .w_full()
                    .on_click(cx.listener(|v, _, _, cx| {
                        let name = v.name.read(cx).value().to_string();
                        let source = v.source.read(cx).value().to_string();
                        v.request(
                            json!({"type":"save_spec","id":v.id,"name":name,"source":source}),
                        );
                        cx.notify()
                    }))
                    .disabled(busy),
            )
            .child(div().min_h(px(22.)).child(error_message(&self.status)))
    }
}

#[cfg(feature = "parity")]
impl Api {
    pub fn set_proto_source(&self, source: &'static str, w: &mut Window, cx: &mut App) {
        let editor = self.proto.as_ref().unwrap().upgrade().unwrap();
        assert!(editor.read(cx).pending.is_none());
        editor
            .read(cx)
            .source
            .clone()
            .update(cx, |v, cx| v.set_value(source, w, cx));
    }
    pub fn check_protocol(&self, scene: &str, source: &str, cx: &App) {
        let r = self.current();
        match scene {
            "websocket_proxy" | "websocket_direct" => {
                assert_eq!(r.draft["websocketUseProxy"], scene == "websocket_proxy");
                if scene == "websocket_proxy" {
                    assert!(r.fields.contains_key("websocketProxyURL"))
                }
            }
            "grpc_template" => {
                assert_eq!(
                    r.draft["grpcMethod"], "/Demo/Ping",
                    "{} {}",
                    self.notice, r.schema
                );
                assert_eq!(
                    serde_json::from_str::<Value>(text(&r.draft["body"])).unwrap(),
                    json!({"text":""})
                );
            }
            _ => {
                assert_eq!(r.draft["kind"], "grpc");
                let editor = self.proto.as_ref().unwrap().upgrade().unwrap();
                let v = editor.read(cx);
                assert!(v.pending.is_none());
                assert_eq!(v.source.read(cx).value().to_string(), source);
                assert_eq!(v.name.read(cx).value().to_string(), "service.proto");
                if scene == "protobuf_invalid" {
                    assert!(
                        v.id.is_null() && items(&v.specs).is_empty() && v.status.contains("400"),
                        "{}",
                        v.status
                    );
                } else {
                    assert_eq!(v.specs[0]["id"], v.id, "{}", v.status);
                    assert!(v.id.is_string(), "{}", v.status);
                    assert_eq!(
                        v.status,
                        if scene == "protobuf_saved" {
                            tr("规范已保存")
                        } else {
                            ""
                        }
                    );
                }
            }
        }
    }
}
