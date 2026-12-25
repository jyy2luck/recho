use super::*;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};

fn readable(value: &Value) -> String {
    if value.is_null() {
        String::new()
    } else if let Some(s) = value.as_str() {
        s.to_owned()
    } else {
        pretty(value)
    }
}

impl Api {
    pub(crate) fn current_tab(&self) -> crate::Page {
        self.requests
            .get(self.active)
            .map_or(crate::Page::Api, |r| crate::Page::Request(r.tab))
    }
    pub(crate) fn tab_item(&self, tab: u64) -> Option<crate::DocTab> {
        let r = self.requests.iter().find(|r| r.tab == tab)?;
        let name = text(&r.draft["name"]);
        let url = text(&r.draft["url"])
            .split(['?', '#'])
            .next()
            .unwrap_or_default();
        Some(crate::DocTab {
            label: if name.is_empty() {
                tr("未命名")
            } else {
                name
            }
            .into(),
            detail: if url.is_empty() {
                String::new()
            } else {
                format!("  {}  {url}", text(&r.draft["method"]))
            },
            dirty: r.draft["unsavedChanges"] == true,
            preview: r.preview,
            kind: if r.draft["collectionEntryID"].is_string() {
                "collections"
            } else {
                ""
            },
        })
    }
    pub(crate) fn tab_action(&mut self, tab: u64, close: bool, pin: bool, cx: &mut Context<Self>) {
        let Some(i) = self.requests.iter().position(|r| r.tab == tab) else {
            return;
        };
        if self.active != i {
            self.dismiss();
            self.active = i;
        }
        if pin {
            self.pin_request();
        }
        if close {
            if self.current().private {
                self.show("关闭请求", json!({}))
            } else {
                self.close()
            }
        }
        cx.notify();
    }
    pub(crate) fn pane(&mut self, tab: u64, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(i) = self.requests.iter().position(|r| r.tab == tab) else {
            return div().into_any_element();
        };
        if i == self.active {
            return self.render(w, cx).into_any_element();
        }
        // An unfocused split keeps its own editor entities, without the focused pane's sheet.
        let active = std::mem::replace(&mut self.active, i);
        let sheet = self.sheet.take();
        let view = self.front(Colors::new(w), w, cx);
        self.sheet = sheet;
        self.active = active;
        view.into_any_element()
    }
    fn request_bar(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut bar = strip(c).h(px(38.)).border_b_0();
        if self.current().draft["kind"] == "http" {
            let weak = cx.weak_entity();
            bar = bar.child(
                Button::new("method")
                    .small()
                    .w(px(85.))
                    .h(px(26.))
                    .label(text(&self.current().draft["method"]).to_owned())
                    .child(crate::glyph("\u{e5c5}"))
                    .dropdown_menu(move |mut m, _, _| {
                        for method in [
                            "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE",
                            "CONNECT",
                        ] {
                            let v = weak.clone();
                            m = m.item(PopupMenuItem::new(method).on_click(move |_, _, cx| {
                                let _ =
                                    v.update(cx, |this, cx| this.set("method", json!(method), cx));
                            }));
                        }
                        m
                    }),
            );
        }
        bar.child(self.field("url", "https://example.com/", 1, w, cx))
            .child(
                action(
                    if self.current().sending.is_some() {
                        "取消"
                    } else {
                        "发送"
                    },
                    cx,
                    |this| this.dispatch("send"),
                )
                .primary(),
            )
    }

    fn top_bar(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let http = matches!(text(&self.current().draft["kind"]), "http" | "rawHTTP");
        let weak = cx.weak_entity();
        let mut envs = vec![(Value::Null, tr("无环境").to_owned())];
        envs.extend(
            items(&self.catalog["environments"])
                .iter()
                .filter(|e| e["id"] != "global")
                .map(|e| (e["id"].clone(), text(&e["name"]).to_owned())),
        );
        let selected = envs
            .iter()
            .find(|(id, _)| id == &self.catalog["active"])
            .map_or(tr("无环境"), |(_, name)| name.as_str())
            .to_owned();
        let env = Button::new("env")
            .small()
            .label(selected)
            .dropdown_menu(move |mut m, _, _| {
                for (id, label) in &envs {
                    let v = weak.clone();
                    let id = id.clone();
                    m = m.item(PopupMenuItem::new(label.clone()).on_click(move |_, _, cx| {
                        let _ = v.update(cx, |this, _| {
                            this.collection(
                                json!({"type":"select_environment","id":id}),
                                Pending::Refresh,
                            )
                        });
                    }));
                }
                m
            });
        let weak = cx.weak_entity();
        let request = self.current();
        let busy = request.sending.is_some()
            || request.connected
            || request.connecting
            || request.call.is_some();
        let dirty = request.draft["unsavedChanges"] == true;
        let empty = text(&request.draft["url"]).trim().is_empty();
        let no_export = request.draft["kind"] != "http" || empty;
        let downloadable = request.response["downloadable"] == true;
        let actions = Button::new("request-actions")
            .small()
            .label(tr("请求操作"))
            .dropdown_menu(move |mut menu, _, _| {
                let mut titles = vec![];
                if http {
                    titles.extend(["下载","重置","清除","导入报文","导入 cURL","导出 cURL","生成代码","管理 Cookie",""]);
                }
                titles.extend(["复制请求 JSON","导入请求 JSON","另存 API","","关闭"]);
                for title in titles {
                    if title.is_empty() { menu = menu.separator(); continue; }
                    let disabled = match title {
                        "下载" => busy || !downloadable,
                        "重置" => busy || !dirty,
                        "导出 cURL" | "生成代码" => busy || no_export,
                        "管理 Cookie" => empty,
                        "复制请求 JSON" | "关闭" => false,
                        _ => busy,
                    };
                    let v = weak.clone();
                    menu = menu.item(PopupMenuItem::new(tr(title)).disabled(disabled).on_click(move |_, _, cx| {
                        let _ = v.update(cx, |this, cx| {
                            match title {
                                "另存 API" => this.save(true),
                                "下载" => this.download(),
                                "重置" => this.reset_request(cx),
                                "清除" => this.show("清除请求内容", json!({})),
                                "管理 Cookie" => this.workspace(json!({"type":"cookie_jar","url":this.current().draft["url"]}), Pending::Cookies),
                                "导入报文" | "导入 cURL" | "导入请求 JSON" => {
                                    let format = match title {"导入报文"=>"raw", "导入 cURL"=>"curl", _=>"json"};
                                    this.show("导入请求",json!({"format":format,"replace":true}));
                                }
                                "复制请求 JSON" => cx.write_to_clipboard(ClipboardItem::new_string(pretty(&this.current().draft))),
                                "导出 cURL" => this.workspace(json!({"type":"copy_curl","draft":this.current().draft}),Pending::Copy),
                                "生成代码" => this.workspace(json!({"type":"request_code_formats"}),Pending::CodeFormats),
                                "关闭" => {
                                    if this.current().draft["unsavedChanges"] == true || this.current().private {
                                        this.show("关闭请求", json!({}));
                                    } else {
                                        this.close();
                                    }
                                }
                                _ => {}
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        let name = self.field("name", "名称", 1, w, cx);
        strip(c)
            .border_b_0()
            .child(if http {
                name
            } else {
                div().w(px(205.)).child(name)
            })
            .when(http, |el| {
                el.child(
                    Button::new("request-history")
                        .small()
                        .ghost()
                        .tooltip(tr("请求记录"))
                        .child(crate::glyph("\u{e889}"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.edit().result = "历史";
                            cx.notify()
                        })),
                )
            })
            .child(tr("环境"))
            .child(env)
            .when(http, |el| {
                el.child(action("请求变量", cx, |this| {
                    this.workspace(
                        json!({"type":"inspect_variables","draft":this.current().draft}),
                        Pending::Variables,
                    )
                }))
            })
            .child(button("env-manager", "管理环境", cx, |_, _, cx| {
                cx.emit(Navigate("environments", Value::Null))
            }))
            .child(action("保存", cx, |this| this.save(false)))
            .child(actions)
    }

    fn protocol_view(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let grpc = self.data()["kind"] == "grpc";
        let line = |key: &'static str, field: Div| {
            row()
                .child(div().w(relative(0.35)).child(tr(key)))
                .child(field)
        };
        let mut body = stack()
            .p(px(12.))
            .child(line(
                if grpc {
                    "gRPC 服务 URL"
                } else {
                    "WebSocket URL"
                },
                self.field("url", "", 1, w, cx),
            ))
            .child(line(
                if grpc {
                    "元数据（每行一条）"
                } else {
                    "请求头"
                },
                self.field("headers", "", 3, w, cx),
            ));
        if grpc {
            body = body
                .child(line("超时（秒）", self.field("timeout", "30", 1, w, cx)))
                .child(line(
                    "校验 TLS 证书",
                    div().child(self.check("verifyTLS", "", true, cx)),
                ))
                .child(self.grpc(w, cx));
            let mut actions = row();
            if self.current().call.is_some() {
                if self.current().streaming {
                    actions = actions
                        .child(action("发送消息", cx, |this| this.dispatch("send")))
                        .child(action("结束请求流", cx, |this| {
                            this.dispatch("finish")
                        }));
                }
                actions = actions.child(action("取消调用", cx, |this| this.dispatch("cancel")));
            } else {
                actions = actions.child(
                    action("发起调用", cx, |this| this.dispatch("start"))
                        .primary()
                        .disabled(
                            self.current().schema.is_null()
                                || text(&self.current().draft["grpcMethod"]).is_empty()
                                || self.pending.values().any(|(id, op)| {
                                    matches!(op, Pending::Start) && id == &self.id()
                                }),
                        ),
                );
            }
            body = body.child(actions);
        } else {
            let connected = self.current().connected;
            body = body
                .child(line("子协议", self.field("subprotocols", "", 1, w, cx)))
                .child(line("超时（秒）", self.field("timeout", "30", 1, w, cx)))
                .child(line(
                    "Ping 间隔（秒）",
                    self.field("pingInterval", "30", 1, w, cx),
                ))
                .child(line(
                    "使用代理",
                    div().child(self.check("websocketUseProxy", "", false, cx)),
                ))
                .when(self.data()["websocketUseProxy"] == true, |el| {
                    el.child(line(
                        "代理地址",
                        self.field("websocketProxyURL", "", 1, w, cx),
                    ))
                })
                .child(line(
                    "消息类型",
                    self.choices(
                        "websocketMode",
                        &[
                            ("Text", "文本"),
                            ("JSON", "JSON"),
                            ("XML", "XML"),
                            ("Base64", "Base64"),
                            ("Hex", "Hex"),
                        ],
                        c,
                        cx,
                    ),
                ))
                .child(line("消息", self.field("body", "", 5, w, cx)))
                .child(
                    row()
                        .child(
                            action(
                                if connected { "断开连接" } else { "连接" },
                                cx,
                                move |this| {
                                    this.dispatch(if connected { "disconnect" } else { "connect" })
                                },
                            )
                            .disabled(self.current().connecting)
                            .primary(),
                        )
                        .child(
                            action("发送", cx, |this| this.dispatch("send")).disabled(!connected),
                        ),
                );
        }
        if !self.current().events.is_empty() {
            body = body.child(div().h(px(300.)).child(self.result_view(c, cx)));
        }
        column().child(
            div()
                .id("protocol-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
    }
    fn request_view(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let kind = text(&self.current().draft["kind"]).to_owned();
        let panels: &[&str] = match kind.as_str() {
            "rawHTTP" => &["正文", "脚本", "授权", "文档", "设置"],
            _ => &["参数", "正文", "请求头", "脚本", "授权", "文档", "设置"],
        };
        let selected = self.current().panel;
        let tabs = strip(c)
            .h(px(30.))
            .pt(px(3.))
            .bg(c.chrome)
            .px(px(4.))
            .gap(px(4.))
            .children(panels.iter().map(|&title| {
                let count = match title {
                    "参数" => text(&self.current().draft["url"])
                        .split('#')
                        .next()
                        .and_then(|s| s.split_once('?'))
                        .map_or(0, |(_, s)| s.split('&').filter(|s| !s.is_empty()).count()),
                    "请求头" => text(&self.current().draft["headers"])
                        .lines()
                        .filter(|s| !s.is_empty())
                        .count(),
                    _ => 0,
                };
                tab(
                    if title == "正文" {
                        if kind == "rawHTTP" {
                            "请求"
                        } else {
                            "请求体"
                        }
                    } else {
                        title
                    },
                    selected == title,
                    c,
                )
                .when(count > 0, |e| e.child(format!(" ({count})")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit().panel = title;
                    cx.notify();
                }))
            }));
        let editor = match selected {
            "文档" => stack()
                .child(row().flex_wrap()
                    .child("Markdown")
                    .child(action("预览 Markdown",cx,|this|this.show("预览 Markdown",this.data()["description"].clone())))
                    .child(button("copy-document","复制 Markdown",cx,|this,_,cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text(&this.data()["description"]).to_owned()));
                    }))
                    .child(action("下载 Markdown",cx,|this|this.workspace(json!({"type":"save_documentation","source":text(&this.data()["description"])}),Pending::Ack))))
                .child(self.field("description","使用 Markdown 编写 API 文档",16,w,cx)),
            "参数" => self.pairs("queryFields", false, w, cx),
            "请求头" => self.pairs("headerFields",false,w,cx),
            "元数据" => stack().child(self.field("headers", "名称: 值", 9, w, cx)),
            "授权" => self.auth("", w, cx),
            "脚本" => self.scripts(c, w, cx),
            "设置" => self.options(&kind, c, w, cx),
            "正文" if kind == "rawHTTP" => {
                stack().child(tr("HTTP/1.1 报文")).child(self.field("body", "HTTP 报文", 10, w, cx))
            }
            _ => self.body(c, w, cx),
        };
        column().child(tabs).child(
            div()
                .id("request-options")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .p(px(12.))
                .when(matches!(selected, "参数" | "请求头"), |e| e.p(px(8.)))
                .child(editor),
        )
    }

    fn scripts(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let python = self.data()["scriptLanguage"] != "javascript";
        let field = if python {
            "pythonScript"
        } else {
            self.current().script
        };
        let mut controls = row()
            .flex_wrap()
            .child(self.check("scriptEnabled", "启用脚本", false, cx))
            .child(self.choices(
                "scriptLanguage",
                &[("python", "Python"), ("javascript", "JavaScript")],
                c,
                cx,
            ));
        if !python {
            controls = controls.children(
                [("beforeScript", "请求前"), ("afterScript", "响应后")].map(|(key, label)| {
                    button(key, label, cx, move |this, _, _| this.edit().script = key)
                        .when(field != key, |b| b.ghost())
                }),
            );
        }
        stack().child(controls).child(self.field(field,if python{"Python"}else{"JavaScript"},11,w,cx))
            .child(row().flex_wrap()
                .child(button("script-help","脚本语法帮助",cx,|_,_,cx|cx.emit(Navigate("script_help",Value::Null))))
                .child(button("script-templates","脚本模板",cx,move|this,_,_|this.show("脚本模板",json!({"field":field}))))
                .child(action("保存为模板",cx,move |this|this.show("保存为模板",json!({"field":field,"name":this.current().draft["name"]})))
                    .disabled(text(&self.data()[field]).trim().is_empty()))
                .child(button("script-load","导入脚本文件",cx,move |this,_,cx|this.pick_source(field,cx)))
                .child(button("script-copy","复制脚本源码",cx,move |this,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(text(&this.data()[field]).to_owned())))))
            .child(row().flex_wrap().child(action("复制分享脚本",cx,|this|this.workspace(json!({"type":"copy_script","draft":this.current().draft}),Pending::Copy)))
                .child(action("导入分享脚本",cx,|this|this.show("导入分享脚本",json!({}))))
                .child(action("保存脚本",cx,move |this|this.workspace(json!({"type":"save_script","draft":this.current().draft,"field":field}),Pending::Ack)))
                .child(action("在 VS Code 中打开",cx,move |this|this.workspace(json!({"type":"open_script_in_vscode","draft":this.current().draft,"field":field}),Pending::Ack))))
    }

    fn pick_source(&mut self, field: &'static str, cx: &mut Context<Self>) {
        let open = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择文件").into()),
        });
        let id = self.id();
        let version = self.current().version;
        cx.spawn(async move |view, cx| {
            let result = async {
                let paths = open
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                let Some(path) = paths.and_then(|mut files| files.pop()) else {
                    return Ok::<_, String>(None);
                };
                if field == "bodyFile" {
                    return Ok(Some((field, path.to_string_lossy().into_owned())));
                }
                cx.background_spawn(async move {
                    use std::io::Read;
                    let mut source = String::new();
                    let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
                    file.take(128 * 1024 + 1)
                        .read_to_string(&mut source)
                        .map_err(|e| e.to_string())?;
                    if source.len() > 128 * 1024 {
                        return Err(tr("脚本文件超过 128 KiB").into());
                    }
                    let target = match path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "py" => "pythonScript",
                        "js" if field == "pythonScript" => "beforeScript",
                        _ => field,
                    };
                    Ok(Some((target, source)))
                })
                .await
            }
            .await;
            let _ = view.update(cx, |this, cx| {
                if this.id() != id || this.sheet.is_some() || this.current().version != version {
                    return;
                }
                match result {
                    Ok(Some((field, source))) => {
                        if field != "bodyFile" {
                            this.edit().draft["scriptLanguage"] =
                                json!(if field == "pythonScript" {
                                    "python"
                                } else {
                                    "javascript"
                                });
                            if field != "pythonScript" {
                                this.edit().script = field;
                            }
                        }
                        this.fields().remove(field);
                        this.set(field, json!(source), cx);
                    }
                    Ok(None) => {}
                    Err(error) => this.status(error, true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn grpc(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut panel = stack().child(
            row()
                .child(self.field("protoRoot", "入口规范文件名（可选）", 1, w, cx))
                .child(action("加载本地规范", cx, |this| {
                    this.dispatch("schema")
                }))
                .child(action("服务反射", cx, |this| {
                    this.dispatch("reflection")
                })),
        );
        let mut methods = row().flex_wrap();
        for method in items(&self.current().schema["services"])
            .iter()
            .flat_map(|s| items(&s["methods"]))
        {
            let path = text(&method["path"]).to_owned();
            methods = methods.child(
                Button::new(SharedString::from(path.clone()))
                    .small()
                    .label(path.clone())
                    .when(self.current().draft["grpcMethod"] != path, |b| b.ghost())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set("grpcMethod", json!(path), cx)),
                    ),
            );
        }
        if !self.current().schema.is_null() {
            panel = panel.child(methods);
        }
        panel.child(self.field("body", "JSON", 8, w, cx))
    }

    fn body(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut panel = stack().child(self.choices(
            "bodyMode",
            &[
                ("文本", "文本"),
                ("JSON", "JSON"),
                ("XML", "XML"),
                ("Base64", "Base64"),
                ("表单 URL 编码", "表单 URL 编码"),
                ("Multipart", "Multipart"),
                ("文件", "文件"),
            ],
            c,
            cx,
        ));
        match text(&self.data()["bodyMode"]) {
            "表单 URL 编码" | "Multipart" => {
                panel = panel.child(self.pairs(
                    "bodyFields",
                    self.data()["bodyMode"] == "Multipart",
                    w,
                    cx,
                ))
            }
            "文件" => {
                panel = panel
                    .child(self.labeled("bodyFile", "本地文件路径", w, cx))
                    .child(
                        row().child(button("pick-body", "选择文件", cx, |this, _, cx| {
                            this.pick_source("bodyFile", cx)
                        })),
                    )
                    .child(self.labeled("bodyMIME", "MIME", w, cx))
            }
            _ => panel = panel.child(self.field("body", "请求体", 9, w, cx)),
        }
        panel
    }

    fn options(&mut self, kind: &str, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut panel = stack().child(self.check("verifyTLS", "校验 TLS 证书", true, cx));
        if kind == "rawHTTP" {
            return panel
                .child(self.check("autoSaveHistory", "自动存储到历史", true, cx))
                .child(self.labeled("timeout", "超时（秒）", w, cx));
        }
        if kind == "http" {
            panel = panel
                .child(self.choices(
                    "protocolVersion",
                    &[
                        ("AUTO", "自动"),
                        ("HTTP/1.1", "HTTP/1.1"),
                        ("HTTP/2", "HTTP/2"),
                        ("HTTP/3", "HTTP/3"),
                    ],
                    c,
                    cx,
                ))
                .child(self.labeled("requestTimeout", "总超时（秒）", w, cx))
                .child(self.labeled("redirectLimit", "最大重定向次数", w, cx))
                .child(self.check(
                    "includeRequestID",
                    "添加 X-Recho-Request-ID 请求标识",
                    false,
                    cx,
                ))
                .child(self.check("omitEmptyQueryEquals", "空查询参数省略等号", false, cx));
        }
        panel = panel.child(self.choices(
            "proxyMode",
            &[
                ("inherit", "跟随 Recho"),
                ("direct", "直连"),
                ("custom", "自定义"),
            ],
            c,
            cx,
        ));
        if self.data()["proxyMode"] == "custom" {
            panel = panel.child(self.labeled("httpProxy", "代理地址", w, cx));
        }
        panel
            .child(self.check("autoSaveHistory", "自动保存到历史记录", true, cx))
            .child(
                row()
                    .child(self.check("useCookies", "使用 Cookie", false, cx))
                    .child(action("Cookie", cx, |this| {
                        this.workspace(
                            json!({"type":"cookie_jar","url":this.current().draft["url"]}),
                            Pending::Cookies,
                        )
                    })),
            )
    }

    fn result_view(&self, c: Colors, cx: &Context<Self>) -> Div {
        let r = self.current();
        let response = &r.response;
        let protocol = matches!(text(&r.draft["kind"]), "grpc" | "websocket");
        if !protocol
            && response.is_null()
            && r.error.is_empty()
            && r.result != "历史"
            && r.sending.is_none()
        {
            return column()
                .p(px(8.))
                .text_color(c.muted)
                .child(tr("尚未收到响应"));
        }
        let mut panel = strip(c).px(px(6.)).gap(px(4.));
        let mut content = stack().p(px(12.));
        if protocol {
            panel = panel
                .child(tr("消息"))
                .child(div().flex_1())
                .child(action("清空", cx, |this| this.edit().events.clear()).ghost());
            content = content.children(r.events.iter().rev().map(|e| {
                div()
                    .font_family(CODE)
                    .border_b_1()
                    .border_color(c.line)
                    .pb(px(8.))
                    .child(e.clone())
            }));
        } else {
            let status = response["status"].as_u64().unwrap_or_default();
            panel = panel
                .children(
                    ["响应头", "响应体", "请求", "性能", "测试", "日志", "历史"].map(|label| {
                        tab(label, r.result == label, c).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.edit().result = label;
                                cx.notify();
                            },
                        ))
                    }),
                )
                .child(div().flex_1())
                .when(status != 0, |el| {
                    el.child(
                        div()
                            .text_color(if status >= 400 { c.bad } else { c.ok })
                            .child(format!(
                                "{status}  {} ms",
                                response["duration"].as_u64().unwrap_or(0)
                            )),
                    )
                });
            if !r.error.is_empty() {
                content = content.child(div().text_color(c.bad).child(r.error.clone()));
            }
            if let Some(err) = response["error"].as_str() {
                content = content.child(div().text_color(c.bad).child(err.to_owned()));
            }
            if r.result == "历史" {
                for (index, record) in r.history.iter().enumerate() {
                    let req = &record["request"];
                    let view = cx.weak_entity();
                    content = content.child(
                        row()
                            .child(div().flex_1().truncate().child(format!(
                                "{}   {}   {}",
                                record["status"],
                                text(&req["method"]),
                                text(&req["url"])
                            )))
                            .child(
                                button(("response", index), "查看", cx, move |this, _, _| {
                                    let current = this.edit();
                                    current.response = current.history[index].clone();
                                    current.result = "响应体";
                                    if index != 0 {
                                        current.response["downloadable"] = json!(false);
                                    }
                                })
                                .disabled(r.sending.is_some()),
                            )
                            .child(button(
                                ("restore", index),
                                "新建请求",
                                cx,
                                move |this, _, _| {
                                    let source = this.current().history[index]["request"].clone();
                                    let mut draft = this.client.draft("http");
                                    for key in ["url", "method", "headers", "body"] {
                                        draft[key] = source[key].clone();
                                    }
                                    draft["bodyIncomplete"] = json!(source["complete"] != true);
                                    this.push(draft, this.current().private);
                                },
                            ))
                            .id(("history-row", index))
                            .context_menu(move |menu, _, _| Self::history_menu(menu, &view, index)),
                    );
                }
            } else if r.result == "性能" && response.is_object() {
                content = content.child(super::performance::performance(response, c, cx));
            } else if response.is_object() {
                let value = match r.result {
                    "响应头" => readable(&response["headers"]),
                    "请求" => format!(
                        "{} {}\n{}\n\n{}",
                        text(&response["request"]["method"]),
                        text(&response["request"]["url"]),
                        text(&response["request"]["headers"]),
                        text(&response["request"]["body"])
                    ),
                    "日志" => readable(&response["logs"]),
                    "测试" => readable(&response["tests"]),
                    _ => text(&response["body"]).to_owned(),
                };
                if response["body_truncated"] == true || response["truncated"] == true {
                    content = content.child(div().text_color(c.bad).child(tr("仅显示预览")));
                }
                let copy = value.clone();
                panel = panel
                    .child(
                        button("copy-response", "复制", cx, move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        })
                        .ghost(),
                    )
                    .when(response["downloadable"] == true, |el| {
                        el.child(action("下载", cx, Self::download).ghost())
                    });
                let display = if r.result == "响应体" {
                    serde_json::from_str::<Value>(&value)
                        .map(|v| pretty(&v))
                        .unwrap_or(value)
                } else {
                    value
                };
                content =
                    content.child(div().font_family(CODE).line_height(px(20.)).child(display));
            } else if r.error.is_empty() {
                content = content.child(div().text_color(c.muted).child(if r.sending.is_some() {
                    tr("发送中…")
                } else {
                    tr("发送请求后在此查看响应")
                }));
            }
        }
        column()
            .border_t_1()
            .border_color(c.line)
            .child(panel)
            .child(
                div()
                    .id("request-results")
                    .min_h_0()
                    .flex_1()
                    .overflow_scroll()
                    .child(content),
            )
    }

    fn front(&mut self, c: Colors, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut main = column();
        if self.requests.is_empty() {
            return main
                .items_center()
                .justify_center()
                .child(row().children(TYPES.map(|(kind, label)| {
                    button(kind, label, cx, move |this, w, cx| {
                        this.open(kind, Value::Null, w, cx)
                    })
                })));
        }
        if self.current().draft["kind"] == "protobuf" {
            let mut card = stack()
                .w(px(620.))
                .max_w_full()
                .bg(c.surface)
                .border_1()
                .border_color(c.line)
                .rounded(px(12.))
                .p(px(16.))
                .child(
                    row()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr("Protobuf 规范")),
                        )
                        .child(action("关闭", cx, |this| {
                            if this.current().draft["unsavedChanges"] == true {
                                this.show("关闭请求", json!({}));
                            } else {
                                this.close();
                            }
                        })),
                )
                .child(self.labeled("name", "文件名", window, cx))
                .child(self.field("body", "Protobuf", 12, window, cx));
            card = card.child(
                row()
                    .child(action("新建规范", cx, |this| {
                        this.push(this.client.draft("protobuf"), false)
                    }))
                    .child(action("保存", cx, |this| this.save(false)).primary()),
            );
            return main.child(
                column()
                    .bg(rgba(0x00000044))
                    .items_center()
                    .justify_center()
                    .child(card),
            );
        }
        main = main.child(self.top_bar(c, window, cx));
        if matches!(text(&self.current().draft["kind"]), "grpc" | "websocket") {
            return main.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.protocol_view(c, window, cx)),
            );
        }
        main = main.child(self.request_bar(c, window, cx));
        let request = self.request_view(c, window, cx);
        let result = self.result_view(c, cx);
        let stacked = crate::THEME.with_borrow(|t| t["request_layout"] == "stacked");
        main.child(
            div().min_h_0().flex_1().child(
                (if stacked {
                    v_resizable("api-editor-v")
                } else {
                    h_resizable("api-editor-h")
                })
                .child(
                    resizable_panel()
                        .size_range(px(125.)..Pixels::MAX)
                        .child(request),
                )
                .child(
                    resizable_panel()
                        .size_range(px(100.)..Pixels::MAX)
                        .child(result),
                ),
            ),
        )
    }
}

impl Render for Api {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);
        let main = if self.sheet.is_some() {
            self.sheet_view(window, cx)
        } else {
            self.front(c, window, cx)
        };
        let main = column().child(div().flex_1().min_h_0().child(main)).when(
            !self.notice.is_empty(),
            |el| {
                el.child(
                    div()
                        .border_t_1()
                        .border_color(c.line)
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(if self.error { c.bad } else { c.muted })
                        .child(self.notice.clone()),
                )
            },
        );
        main.on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            let key = &event.keystroke;
            if key.key == "escape" && this.sheet.is_some() {
                this.dismiss();
            } else if this.sheet.is_none()
                && !this.requests.is_empty()
                && (key.modifiers.control || key.modifiers.platform)
            {
                match key.key.as_str() {
                    "s" => this.save(key.modifiers.shift),
                    "enter"
                        if matches!(text(&this.current().draft["kind"]), "http" | "rawHTTP")
                            && this.current().sending.is_none() =>
                    {
                        this.dispatch("send")
                    }
                    "enter"
                        if this.current().connected
                            || (this.current().call.is_some() && this.current().streaming) =>
                    {
                        this.dispatch("send")
                    }
                    _ => return,
                }
            } else {
                return;
            }
            cx.notify();
            cx.stop_propagation();
        }))
        .font_family("Geist")
        .text_size(px(13.))
        .text_color(c.text)
        .bg(c.surface)
    }
}
