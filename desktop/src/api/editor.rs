use super::*;
use crate::chrome::form_row;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{WindowExt, menu::DropdownMenu};

fn authorization_range(body: &str) -> std::ops::Range<usize> {
    let start = body.find('\n').map_or(0, |i| i + 1);
    let mut pos = start;
    for line in body[start..].split_inclusive('\n') {
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if header
            .split_once(':')
            .is_some_and(|(key, _)| key.eq_ignore_ascii_case("Authorization"))
        {
            return pos..pos + header.len();
        }
        pos += line.len();
    }
    start..start
}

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
    pub(crate) fn catalog_tab(&self) -> Option<crate::DocTab> {
        Self::sheet_tab(self.sheet.as_ref()?)
    }
    fn sheet_tab(sheet: &Sheet) -> Option<crate::DocTab> {
        let entry = &sheet.value["entry"];
        let kind = match sheet.title {
            "集合设置" => "collections",
            "编辑环境" => "environments",
            _ => return None,
        };
        let label = if kind == "environments" && entry["id"] == "global" {
            tr("全局")
        } else if !entry["id"].is_string() {
            tr("新建环境")
        } else {
            text(&entry["name"])
        };
        Some(crate::DocTab {
            label: label.to_owned(),
            kind,
            dirty: entry != &sheet.value["expected"]
                && (!text(&entry["name"]).is_empty() || entry["id"].is_string()),
            ..Default::default()
        })
    }
    pub(crate) fn current_tab(&self) -> crate::Page {
        if let Some(tab) = self.sheet.as_ref().and_then(|s| s.tab) {
            return crate::Page::Request(tab);
        }
        self.requests
            .get(self.active)
            .map_or(crate::Page::Api, |r| crate::Page::Request(r.tab))
    }
    pub(crate) fn tab_item(&self, tab: u64) -> Option<crate::DocTab> {
        if let Some(sheet) = self
            .sheet
            .as_ref()
            .filter(|s| s.tab == Some(tab))
            .or_else(|| self.catalog_documents.get(&tab))
        {
            return Self::sheet_tab(sheet);
        }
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
        if self.sheet.as_ref().is_some_and(|s| s.tab == Some(tab))
            || self.catalog_documents.contains_key(&tab)
        {
            if close {
                if self.sheet.as_ref().is_some_and(|s| s.tab == Some(tab)) {
                    self.sheet = None;
                }
                self.catalog_documents.remove(&tab);
            } else if let Some(sheet) = self.catalog_documents.remove(&tab) {
                self.dismiss();
                self.sheet = Some(sheet);
            }
            cx.notify();
            return;
        }
        let Some(i) = self.requests.iter().position(|r| r.tab == tab) else {
            return;
        };
        if self.active != i || self.catalog_tab().is_some() {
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
        if self.sheet.as_ref().is_some_and(|s| s.tab == Some(tab)) {
            return self.render(w, cx).into_any_element();
        }
        if let Some(sheet) = self.catalog_documents.remove(&tab) {
            let prev = self.sheet.replace(sheet);
            let pane = self.sheet_view(w, cx);
            let sheet = std::mem::replace(&mut self.sheet, prev);
            self.catalog_documents.insert(tab, sheet.unwrap());
            return pane.into_any_element();
        }
        let Some(i) = self.requests.iter().position(|r| r.tab == tab) else {
            return div().into_any_element();
        };
        if i == self.active && self.catalog_tab().is_none() {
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
        let mut bar = strip(c).h(px(29.)).border_b_0();
        if self.current().draft["kind"] == "http" {
            const METHODS: [&str; 9] = [
                "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "CONNECT", "TRACE",
            ];
            let weak = cx.weak_entity();
            let selected = text(&self.current().draft["method"]).to_owned();
            bar = bar.child(
                Button::new("method")
                    .small()
                    .w(px(108.))
                    .h(px(26.))
                    .px(px(6.))
                    .tooltip(selected.clone())
                    .accessibility_label(tr("方法"))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(selected.clone()),
                    )
                    .child(crate::glyph("\u{e5c5}"))
                    .dropdown_menu(move |mut m, _, _| {
                        m = m.min_w(px(124.));
                        for method in METHODS.iter().copied().chain(
                            (!METHODS.contains(&selected.as_str())).then_some(selected.as_str()),
                        ) {
                            let v = weak.clone();
                            let method = method.to_owned();
                            m = m.item(
                                crate::chrome::check_menu_item(
                                    method.clone(),
                                    method == selected,
                                    false,
                                )
                                .on_click(move |_, _, cx| {
                                    let _ = v.update(cx, |this, cx| {
                                        this.set("method", json!(method), cx)
                                    });
                                }),
                            );
                        }
                        let v = weak.clone();
                        let selected = selected.clone();
                        m.item(
                            crate::chrome::check_menu_item(tr("自定义"), false, false).on_click(
                                move |_, w, cx| {
                                    let _ = v.update(cx, |this, cx| {
                                        this.edit_name(
                                            "自定义方法",
                                            &selected,
                                            json!({"type":"method"}),
                                            w,
                                            cx,
                                        )
                                    });
                                },
                            ),
                        )
                    }),
            );
        }
        bar.child(self.field("url", "https://example.com/", 1, w, cx))
            .child(
                action(
                    if self.current().sending.is_some() {
                        "取消发送"
                    } else {
                        "发送"
                    },
                    cx,
                    |this| this.dispatch("send"),
                )
                .h(px(26.))
                .px(px(6.))
                .primary(),
            )
    }

    fn confirm_clear_request(&self, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let tab = self.current().tab;
        crate::settings::confirm(
            "清除请求内容",
            tr("清除 URL、参数、请求头、请求体和授权？").into(),
            "清除",
            true,
            w,
            cx,
            move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    if this.requests.get(this.active).is_none_or(|r| r.tab != tab) {
                        return;
                    }
                    let blank = this.client.draft(text(&this.current().draft["kind"]));
                    let d = &mut this.edit().draft;
                    for key in [
                        "method",
                        "url",
                        "headers",
                        "bodyMode",
                        "body",
                        "bodyFile",
                        "bodyFields",
                        "bodyMIME",
                        "authorizationType",
                        "authorizationUser",
                        "authorizationSecret",
                    ] {
                        d[key] = blank[key].clone();
                    }
                    d["queryFields"] = json!([]);
                    d["headerFields"] = json!([]);
                    d["bodyIncomplete"] = json!(false);
                    this.edit().fields.clear();
                    this.changed(cx);
                });
            },
        );
    }

    fn top_bar(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let http = matches!(text(&self.current().draft["kind"]), "http" | "rawHTTP");
        let mut envs = vec![(String::new(), tr("无环境").to_owned())];
        envs.extend(
            items(&self.catalog["environments"])
                .iter()
                .filter(|e| e["id"] != "global")
                .map(|e| (text(&e["id"]).to_owned(), text(&e["name"]).to_owned())),
        );
        let selected = text(&self.catalog["active"]);
        let env = crate::settings::choice(
            "环境",
            selected,
            envs,
            None,
            false,
            cx,
            |this, id, _, _| {
                this.collection(
                    json!({"type":"select_environment","id":(!id.is_empty()).then_some(id)}),
                    Pending::Refresh,
                )
            },
        );
        let weak = cx.weak_entity();
        let request = self.current();
        let busy = request.sending.is_some()
            || request.connected
            || request.connecting
            || request.call.is_some();
        let dirty = request.draft != request.original;
        let empty = text(&request.draft["url"]).trim().is_empty();
        let no_export = request.draft["kind"] != "http" || empty;
        let downloadable = request.response["downloadable"] == true;
        let actions = Button::new("request-actions")
            .small()
            .label(tr("请求操作")).h(px(26.)).px(px(6.))
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.min_w(px(180.));
                let mut titles = vec![];
                if http {
                    titles.extend([("下载","\u{e2c4}"),("重置","\u{e5d5}"),("清除","\u{e16c}"),("导入报文","\u{e2c3}"),("导入 cURL","\u{e890}"),("导出 cURL","\u{e89e}"),("生成代码","\u{e86f}"),("管理 Cookie","\u{ea15}"),("","")]);
                }
                titles.extend([("复制请求 JSON","\u{e14d}"),("导入请求 JSON","\u{e2c6}"),("另存 API","\u{e161}")]);
                for (title,icon) in titles {
                    if title.is_empty() { menu = menu.separator(); continue; }
                    let disabled = match title {
                        "下载" => busy || !downloadable,
                        "重置" => busy || !dirty,
                        "导出 cURL" | "生成代码" => busy || no_export,
                        "管理 Cookie" => empty,
                        "复制请求 JSON" => false,
                        _ => busy,
                    };
                    let v = weak.clone();
                    menu = menu.item(crate::chrome::icon_menu_item(icon,tr(title),disabled,None).on_click(move |_, w, cx| {
                        let _ = v.update(cx, |this, cx| {
                            match title {
                                "另存 API" => this.save(true,w,cx),
                                "下载" => this.download(this.active),
                                "重置" => this.reset_request(cx),
                                "清除" => this.confirm_clear_request(w, cx),
                                "管理 Cookie" => this.workspace(json!({"type":"cookie_jar","url":this.current().draft["url"]}), Pending::Cookies),
                                "导入报文" | "导入 cURL" | "导入请求 JSON" => {
                                    let format = match title {"导入报文"=>"raw", "导入 cURL"=>"curl", _=>"json"};
                                    this.show("导入请求",json!({"format":format,"replace":true}));
                                }
                                "复制请求 JSON" => cx.write_to_clipboard(ClipboardItem::new_string(pretty(&this.current().draft))),
                                "导出 cURL" => this.workspace(json!({"type":"copy_curl","draft":this.current().draft}),Pending::Copy),
                                "生成代码" => this.workspace(json!({"type":"request_code_formats"}),Pending::CodeFormats),
                                _ => {}
                            }
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        let name = self.field("name", "请求名称", 1, w, cx);
        strip(c)
            .h_auto()
            .min_h(px(29.))
            .flex_wrap()
            .mt(px(8.))
            .mb(px(8.))
            .border_b_0()
            .child(if http {
                name.min_w(px(120.))
            } else {
                div().w(px(205.)).child(name)
            })
            .when(http, |el| {
                let view = cx.weak_entity();
                el.child(
                    Button::new("request-history")
                        .small()
                        .ghost()
                        .tooltip(tr("请求记录"))
                        .icon(gpui_kit::assets::IconName::Clock)
                        .size(px(26.))
                        .accessibility_label(tr("请求记录"))
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, w, cx| {
                            Self::history_list(menu, w, cx, &view)
                        }),
                )
            })
            .child(tr("环境"))
            .child(
                div()
                    .w(px(if crate::ENGLISH.get() { 168. } else { 136. }))
                    .child(env),
            )
            .child(
                button("env-manager", "管理环境", cx, |_, _, cx| {
                    cx.emit(Navigate("environments", Value::Null))
                })
                .h(px(26.))
                .px(px(6.)),
            )
            .child(
                button("save-request", "保存", cx, Self::save_active)
                    .h(px(26.))
                    .px(px(6.)),
            )
            .child(actions)
    }

    fn protocol_view(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let grpc = self.data()["kind"] == "grpc";
        let mut body = stack()
            .p(px(12.))
            .pt(px(6.))
            .gap(px(6.))
            .child(form_row(
                if grpc {
                    "gRPC 服务 URL"
                } else {
                    "WebSocket URL"
                },
                self.field("url", "", 1, w, cx),
            ))
            .child(form_row(
                if grpc {
                    "元信息（每行一条）"
                } else {
                    "请求头"
                },
                self.field("headers", "", 4, w, cx),
            ))
            .child(form_row(
                "超时（秒）",
                self.field("timeout", "30", 1, w, cx),
            ));
        let mut actions = row()
            .mt(px(6.))
            .pb(px(12.))
            .border_b_1()
            .border_color(c.line);
        if grpc {
            let request = self.current();
            let method = request.selected_method();
            let selected = method.map_or("", |m| text(&m["path"]));
            let mut options = vec![(String::new(), tr("请选择").into())];
            options.extend(request.methods().map(|method| {
                let path = text(&method["path"]).to_owned();
                (path.clone(), path)
            }));
            let methods = crate::settings::choice(
                "调用方法",
                selected,
                options,
                None,
                false,
                cx,
                |v, path, _, cx| v.set("grpcMethod", json!(path), cx),
            );
            let busy = request.call.is_some()
                || self
                    .pending
                    .values()
                    .any(|(id, op)| matches!(op, Pending::Start) && id == &self.id());
            actions = actions
                .child(action("加载本地规范", cx, |v| v.dispatch("schema")))
                .child(action("服务反射", cx, |v| v.dispatch("reflection")))
                .child(
                    action("发起调用", cx, |v| v.dispatch("start"))
                        .primary()
                        .disabled(busy || method.is_none()),
                );
            if request.call.is_some() {
                if request.streaming {
                    actions = actions
                        .child(action("发送消息", cx, |v| v.dispatch("send")))
                        .child(action("结束请求流", cx, |v| v.dispatch("finish")));
                }
                actions = actions.child(action("取消调用", cx, |v| v.dispatch("cancel")));
            }
            body = body
                .child(form_row(
                    "校验 TLS 证书",
                    self.check("verifyTLS", "", true, cx)
                        .accessibility_label(tr("校验 TLS 证书")),
                ))
                .child(form_row(
                    "入口规范文件名（可选）",
                    self.field("protoRoot", "", 1, w, cx),
                ))
                .child(form_row("调用方法", methods))
                .child(form_row("请求消息 JSON", self.field("body", "", 8, w, cx)))
                .child(
                    button("message-template", "填入消息模板", cx, |v, _, cx| {
                        if let Some(m) = v.current().selected_method() {
                            let value = pretty(&m["template"]);
                            v.fields().remove("body");
                            v.set("body", json!(value), cx);
                        }
                    })
                    .w_full(),
                );
        } else {
            let connected = self.current().connected;
            let active = connected || self.current().connecting;
            let selected = self.data()["websocketMode"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("Text");
            let options = ["Text", "JSON", "XML", "Base64", "Hex"]
                .into_iter()
                .map(|mode| {
                    (
                        mode.into(),
                        if mode == "Text" { tr("文本") } else { mode }.into(),
                    )
                })
                .collect();
            let mode = crate::settings::choice(
                "消息类型",
                selected,
                options,
                None,
                false,
                cx,
                |v, key, _, cx| v.set("websocketMode", json!(key), cx),
            );
            body = body
                .child(form_row("子协议", self.field("subprotocols", "", 1, w, cx)))
                .child(form_row(
                    "通过 HTTP 代理连接",
                    self.check("websocketUseProxy", "", false, cx)
                        .accessibility_label(tr("通过 HTTP 代理连接")),
                ))
                .when(self.data()["websocketUseProxy"] == true, |el| {
                    el.child(form_row(
                        "HTTP 代理 URL",
                        self.field("websocketProxyURL", "留空时使用当前代理", 1, w, cx),
                    ))
                })
                .child(form_row(
                    "Ping 间隔（秒）",
                    self.field("pingInterval", "30", 1, w, cx),
                ))
                .child(form_row("消息类型", mode))
                .child(form_row("消息内容", self.field("body", "", 5, w, cx)));
            actions = actions
                .child(
                    action(if active { "断开" } else { "连接" }, cx, move |v| {
                        v.dispatch(if active { "disconnect" } else { "connect" })
                    })
                    .when(!active, |b| b.primary()),
                )
                .child(
                    action("发送消息", cx, |v| v.dispatch("send"))
                        .disabled(!connected)
                        .when(connected, |b| b.primary()),
                );
        }
        body = body.child(actions);
        if !self.current().events.is_empty() {
            body = body.child(div().h(px(300.)).child(self.result_view(c, cx)));
        }
        column().child(
            div()
                .id("protocol-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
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
            .h(px(29.))
            .border_b_0()
            .pt(px(3.))
            .bg(c.chrome)
            .px(px(4.))
            .gap(px(4.))
            .child(crate::tab_bar(
                "api-panels",
                panels.iter().map(|&title| {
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
                        match title {
                            "正文" if kind == "rawHTTP" => "请求",
                            "正文" if !crate::ENGLISH.get() => "请求体",
                            "请求头" if crate::ENGLISH.get() => "头部信息",
                            _ => title,
                        },
                        selected == title,
                    )
                    .when(count > 0, |e| e.child(format!(" ({count})")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit().panel = title;
                        cx.notify();
                    }))
                }),
            ));
        let editor = match selected {
            "文档" => {
                let empty = text(&self.data()["description"]).is_empty();
                let source = self.field("description", "使用 Markdown 编写 API 文档", 16, w, cx);
                let tools = [
                    ("搜索文档", "\u{e8b6}"),
                    ("自动换行", "\u{e25b}"),
                    ("预览 Markdown", "\u{e8f4}"),
                    ("Markdown 帮助", "\u{e887}"),
                    ("复制 Markdown", "\u{e14d}"),
                    ("下载 Markdown", "\u{e2c4}"),
                ];
                stack().h_full().child(row().flex_wrap().child(div().flex_1().text_color(c.muted).child("Markdown"))
                    .children(tools.map(|(title,icon)|{
                        Button::new(title).small().ghost().size(px(26.)).tooltip(tr(title)).accessibility_label(tr(title))
                        .child(crate::glyph(icon))
                        .disabled(empty && matches!(title,"预览 Markdown"|"复制 Markdown"|"下载 Markdown"))
                        .when(title=="自动换行"&&!self.current().document_no_wrap,|b|b.bg(c.selected))
                        .on_click(cx.listener(move|this,_,w,cx|{
                            match title {
                                "搜索文档" | "自动换行" => {
                                    if title=="自动换行" {this.edit().document_no_wrap^=true;}
                                    let wrap=!this.current().document_no_wrap;
                                    if let Some(Field::Code(state, ..))=this.fields().get("description") {
                                        state.update(cx,|s,cx|if title=="自动换行" {s.set_soft_wrap(wrap,w,cx)}else{s.focus(w,cx);s.open_search(false,cx);})
                                    }
                                }
                                "预览 Markdown"=>this.show("预览 Markdown",this.data()["description"].clone()),
                                "Markdown 帮助"=>{w.open_dialog(cx,|d,w,cx|crate::chrome::workspace_dialog(d,"Markdown 帮助",w,cx)
                                    .child(stack().p(px(16.)).child(tr("用 # 写标题，用 - 写列表，用 **粗体** 强调文字。")).child(tr("在代码上下各放一行三个反引号即可插入代码块。"))));},
                                "复制 Markdown"=>cx.write_to_clipboard(ClipboardItem::new_string(text(&this.data()["description"]).to_owned())),
                                _=>this.workspace(json!({"type":"save_documentation","source":text(&this.data()["description"])}),Pending::Ack),
                            }
                            cx.notify();
                        }))
                    }))).child(source)
            }
            "参数" => self.pairs("queryFields", false, w, cx),
            "请求头" => self.pairs("headerFields", false, w, cx),
            "元数据" => stack().child(self.field("headers", "名称: 值", 9, w, cx)),
            "授权" if kind == "rawHTTP" => stack().child(row().child(button(
                "edit-authorization",
                "编辑 Authorization 请求头",
                cx,
                |this, w, cx| {
                    let range = authorization_range(text(&this.data()["body"]));
                    this.edit().panel = "正文";
                    if let Some(Field::Code(state, ..)) = this.fields().get("body") {
                        state.update(cx, |s, cx| {
                            s.focus(w, cx);
                            s.set_selected_range(range, cx);
                        });
                    }
                },
            ))),
            "授权" => self.auth("", w, cx),
            "脚本" => self.scripts(w, cx),
            "设置" => self.options(&kind, w, cx),
            "正文" if kind == "rawHTTP" => stack()
                .h_full()
                .child(tr("HTTP/1.1 报文"))
                .child(self.field("body", "HTTP 报文", 10, w, cx)),
            _ => self.body(w, cx),
        };
        column().child(tabs).child(
            div()
                .id("request-options")
                .min_h_0()
                .flex_1()
                .overflow_y_scrollbar()
                .p(px(8.))
                .child(editor),
        )
    }

    fn scripts(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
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
        let help = self.current().script_help;
        controls = controls.child(div().flex_1()).child(
            button(
                "script-help",
                "脚本语法帮助",
                cx,
                move |this, _, _| this.edit().script_help = !help,
            )
            .ghost(),
        );
        let mut tools = row().flex_wrap();
        for (title, options) in [
            ("脚本模板", ["脚本模板", "保存为模板"]),
            ("导入", ["导入脚本文件", "导入分享脚本"]),
            ("复制", ["复制脚本源码", "复制分享脚本"]),
        ] {
            let view = cx.weak_entity();
            let empty = text(&self.data()[field]).trim().is_empty();
            tools=tools.child(Button::new(title).small().label(tr(title)).child(crate::disclosure_icon(true))
                .dropdown_menu(move|mut menu,_,_|{
                    for label in options {
                        let view=view.clone();
                        menu=menu.item(crate::menu_item(tr(label),empty && label=="保存为模板",None).on_click(move|_,_,cx|{
                            let _=view.update(cx,|this,cx|{
                                match label {
                                    "脚本模板"=>this.show(label,json!({"field":field})),
                                    "保存为模板"=>this.show(label,json!({"field":field,"name":this.current().draft["name"]})),
                                    "导入脚本文件"=>this.pick_source(field,cx),
                                    "导入分享脚本"=>this.show(label,json!({})),
                                    "复制脚本源码"=>cx.write_to_clipboard(ClipboardItem::new_string(text(&this.data()[field]).to_owned())),
                                    "复制分享脚本"=>this.workspace(json!({"type":"copy_script","draft":this.current().draft}),Pending::Copy),
                                    _=>unreachable!()
                                }
                                cx.notify();
                            });
                        }));
                    }
                    menu
                }));
        }
        stack().h_full().child(controls).child(self.field(field,if python{"Python"}else{"JavaScript"},11,w,cx))
            .child(tools.child(action("在 VS Code 中打开",cx,move |this|this.workspace(json!({"type":"open_script_in_vscode","draft":this.current().draft,"field":field}),Pending::Ack)))
                .child(div().flex_1())
                .child(action("保存脚本",cx,move |this|this.workspace(json!({"type":"save_script","draft":this.current().draft,"field":field}),Pending::Ack)).primary()))
    }

    fn script_guide(&self, c: Colors, cx: &Context<Self>) -> Div {
        let python = self.data()["scriptLanguage"] != "javascript";
        let examples = if python {
            [
                "def onRequest(context, request):\n    request.headers['X-Example'] = 'demo'\n    return request",
                "def onResponse(context, response):\n    print(response.body)\n    return response",
            ]
        } else {
            [
                "console.log(request.method, request.url);\nrequest.headers['X-Example'] = 'demo';",
                "test('HTTP 2xx', () => assert(\n    response.status >= 200 && response.status < 300\n));",
            ]
        };
        let mut guide = stack().p(px(12.)).child(tr(if python {
            "在同一脚本中定义两个函数，返回修改后的请求或响应。"
        } else {
            "将示例分别放入请求前和响应后编辑器。"
        }));
        for (i, code) in examples.into_iter().enumerate() {
            guide = guide
                .child(
                    row()
                        .child(tr(["请求前", "响应后"][i]))
                        .child(div().flex_1())
                        .child(button(
                            ("copy-example", i),
                            "复制",
                            cx,
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(code.into()))
                            },
                        )),
                )
                .child(
                    div()
                        .font_family(CODE)
                        .bg(c.side)
                        .rounded(px(4.))
                        .p(px(8.))
                        .child(code),
                );
        }
        column()
            .child(
                strip(c)
                    .child(tr("脚本语法帮助"))
                    .child(if python { "Python" } else { "JavaScript" })
                    .child(div().flex_1())
                    .child(
                        crate::row_button("close-guide", "\u{e5cd}", tr("关闭").into()).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.edit().script_help = false;
                                cx.notify()
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("script-guide")
                    .flex_1()
                    .min_h_0()
                    .child(guide)
                    .overflow_y_scrollbar(),
            )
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

    fn body(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let choices = self.choices(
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
            cx,
        );
        let mut panel = stack().child(row().child(div().flex_1().min_w_0().child(choices)).when(
            self.get("bodyMode") == "JSON",
            |bar| {
                bar.child(
                    Button::new("format-json")
                        .small()
                        .ghost()
                        .size(px(26.))
                        .tooltip(tr("JSON 格式化"))
                        .accessibility_label(tr("JSON 格式化"))
                        .child(
                            div()
                                .font_family(CODE)
                                .text_size(px(15.))
                                .font_weight(FontWeight::BOLD)
                                .child("{}"),
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            let Some(Field::Code(editor, ..)) = this.active_field("body") else {
                                return;
                            };
                            match crate::rules::format_json(&editor.read(cx).value(), true) {
                                Ok(body) => {
                                    editor.update(cx, |editor, cx| editor.replace_all(body, w, cx));
                                    this.status("", false);
                                }
                                Err(error) => this.status(
                                    tr("请求正文 JSON 无效：{0}")
                                        .replace("{0}", &error.to_string()),
                                    true,
                                ),
                            }
                            cx.notify();
                        })),
                )
            },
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
            _ => panel = panel.h_full().child(self.field("body", "请求体", 9, w, cx)),
        }
        panel
    }

    fn options(&mut self, kind: &str, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut panel = stack()
            .child(self.check("verifyTLS", "校验 TLS 证书", true, cx))
            .child(row().child(action("请求变量", cx, |this| {
                this.workspace(
                    json!({"type":"inspect_variables","draft":this.current().draft}),
                    Pending::Variables,
                )
            })));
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

    fn result_view(&mut self, c: Colors, cx: &mut Context<Self>) -> Div {
        let r = self.edit();
        if r.result == "响应体" && r.response.is_object() && r.inspector.is_none() {
            let mut inspector = crate::Inspector::default();
            inspector.response = true;
            inspector.url = text(&r.draft["url"]).to_owned();
            let notice = if r.response["body_truncated"] == true || r.response["truncated"] == true
            {
                tr("仅显示预览")
            } else {
                ""
            };
            inspector.load(
                String::new(),
                text(&r.response["body"]).as_bytes().to_owned(),
                notice.into(),
            );
            let view = cx.new(|_| inspector);
            cx.subscribe(
                &view,
                |api, view, action: &crate::inspector::BodyAction, cx| match action.0 {
                    "copy" => {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            view.read(cx).body.clone(),
                        ));
                        let copied = cx.read_from_clipboard().and_then(|item| item.text());
                        if copied.as_deref() == Some(view.read(cx).body.as_str()) {
                            view.update(cx, |v, cx| v.copied(usize::MAX, cx));
                        } else {
                            view.update(cx, |v, _| v.pending_copy = false);
                            api.status(tr("无法访问剪贴板"), true);
                            cx.notify();
                        }
                    }
                    "save" => {
                        if let Some(i) = api
                            .requests
                            .iter()
                            .position(|r| r.inspector.as_ref() == Some(&view))
                        {
                            api.download(i);
                        }
                    }
                    _ => {}
                },
            )
            .detach();
            r.inspector = Some(view);
        }
        let r = self.current();
        let response = &r.response;
        let protocol = matches!(text(&r.draft["kind"]), "grpc" | "websocket");
        if !protocol && response.is_null() && r.error.is_empty() {
            return column().py(px(8.)).px(px(4.)).text_color(c.muted).child(tr(
                if r.sending.is_some() {
                    "正在等待响应…"
                } else {
                    "尚未收到响应"
                },
            ));
        }
        let mut panel = strip(c).px(px(6.)).gap(px(4.));
        let mut content = stack().p(px(12.));
        if protocol {
            panel = panel
                .child(tr("消息"))
                .child(div().flex_1())
                .child(action("清空", cx, |this| this.edit().events.clear()).ghost());
            content = content.children(r.events.iter().map(|e| {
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
                .child(crate::tab_bar(
                    "api-results",
                    ["响应头", "响应体", "测试", "性能", "控制台", "请求"].map(|label| {
                        tab(label, r.result == label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.edit().result = label;
                                cx.notify();
                            },
                        ))
                    }),
                ))
                .child(div().flex_1())
                .when(status != 0, |el| {
                    el.child(div().text_color(c.muted).child(format!(
                        "{}  {status}  {} ms  {}",
                        text(&response["protocol"]),
                        response["duration"].as_u64().unwrap_or(0),
                        super::performance::size(response["body_bytes"].as_u64())
                    )))
                });
            if !r.error.is_empty() {
                content = content.child(div().text_color(c.bad).child(error_message(&r.error)));
            }
            if let Some(err) = response["error"].as_str() {
                content = content.child(div().text_color(c.bad).child(error_message(err)));
            }
            if r.result == "性能" && response.is_object() {
                content = content.child(super::performance::performance(response, c, cx));
            } else if response.is_object() {
                if r.result == "响应体"
                    && r.error.is_empty()
                    && !response["error"].is_string()
                    && let Some(inspector) = &r.inspector
                {
                    return column()
                        .child(panel)
                        .child(div().flex_1().min_h_0().child(inspector.clone()));
                }
                let value = match r.result {
                    "响应头" => readable(&response["headers"]),
                    "请求" => format!(
                        "{} {}\n{}\n\n{}",
                        text(&response["request"]["method"]),
                        text(&response["request"]["url"]),
                        text(&response["request"]["headers"]),
                        text(&response["request"]["body"])
                    ),
                    "控制台" => readable(&response["logs"]),
                    "测试" => readable(&response["tests"]),
                    _ => text(&response["body"]).to_owned(),
                };
                if response["body_truncated"] == true || response["truncated"] == true {
                    content = content.child(div().text_color(c.bad).child(tr("仅显示预览")));
                }
                content = content.child(
                    div()
                        .when(r.result != "响应头", |e| e.font_family(CODE))
                        .text_size(crate::content_font())
                        .line_height(crate::content_font() + px(8.))
                        .child(value),
                );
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
                    .child(content)
                    .overflow_scrollbar(),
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
        main = main.child(self.top_bar(c, window, cx));
        if self.current().draft["kind"] == "protobuf" {
            return main.child(form_row(
                "Protobuf 规范",
                self.field("body", "", 16, window, cx),
            ));
        }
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
        let result = if self.current().panel == "脚本" && self.current().script_help {
            self.script_guide(c, cx)
        } else {
            self.result_view(c, cx)
        };
        let narrow = self.current().narrow;
        let tab = self.current().tab;
        let view = cx.weak_entity();
        let stacked = narrow || crate::THEME.with_borrow(|t| t["request_layout"] == "stacked");
        main.child(
            div()
                .min_h_0()
                .flex_1()
                .mx(px(12.))
                .mb(px(8.))
                .mt(px(8.))
                .on_children_prepainted(move |children, w, _| {
                    let Some(bounds) = children.first() else {
                        return;
                    };
                    let next =
                        bounds.size.width < px(if crate::ENGLISH.get() { 992. } else { 658. });
                    if next != narrow {
                        let view = view.clone();
                        w.on_next_frame(move |_, cx| {
                            let _ = view.update(cx, |api, cx| {
                                if let Some(r) = api.requests.iter_mut().find(|r| r.tab == tab) {
                                    r.narrow = next;
                                    cx.notify();
                                }
                            });
                        });
                    }
                })
                .border_1()
                .border_color(c.line)
                .rounded(px(6.))
                .overflow_hidden()
                .child(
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
                        .child(if self.error {
                            error_message(&self.notice)
                        } else {
                            crate::tr_message(&self.notice).to_owned()
                        }),
                )
            },
        );
        main.on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
            let key = &event.keystroke;
            if key.key == "escape"
                && this.sheet.is_none()
                && !this.requests.is_empty()
                && this.current().panel == "脚本"
                && this.current().script_help
            {
                this.edit().script_help = false;
            } else if key.key == "s"
                && (key.modifiers.control || key.modifiers.platform)
                && let Some(meta) = this.catalog_tab()
            {
                this.save_entry(meta.kind);
            } else if key.key == "escape" && this.sheet.is_some() && this.catalog_tab().is_none() {
                this.dismiss();
            } else if this.sheet.is_none()
                && !this.requests.is_empty()
                && (key.modifiers.control || key.modifiers.platform)
            {
                match key.key.as_str() {
                    "s" => this.save(key.modifiers.shift, w, cx),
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
        .text_size(crate::ui_font())
        .text_color(c.text)
        .bg(c.surface)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_tab_tracks_unsaved_changes_independently() {
        let saved = serde_json::json!({"id":"development","name":"Development","variables":[]});
        let mut sheet = super::Sheet {
            title: "编辑环境",
            value: serde_json::json!({"entry":saved,"expected":saved}),
            fields: Default::default(),
            tab: Some(12),
        };
        let tab = super::Api::sheet_tab(&sheet).unwrap();
        assert_eq!(tab.kind, "environments");
        assert!(!tab.dirty);
        sheet.value["entry"]["name"] = serde_json::json!("Staging");
        let tab = super::Api::sheet_tab(&sheet).unwrap();
        assert!(tab.dirty);
        assert_eq!(tab.label, "Staging");
    }

    #[test]
    fn only_the_builtin_environment_title_is_localized() {
        let mut sheet = super::Sheet {
            title: "编辑环境",
            value: serde_json::json!({"entry":{"id":"global","name":"全局"}}),
            fields: Default::default(),
            tab: Some(12),
        };
        let old = crate::ENGLISH.replace(true);
        let builtin = super::Api::sheet_tab(&sheet).unwrap();
        sheet.value["entry"]["id"] = serde_json::json!("custom");
        let custom = super::Api::sheet_tab(&sheet).unwrap();
        crate::ENGLISH.set(old);
        assert_eq!(builtin.label, "Global");
        assert_eq!(custom.label, "全局");
    }

    #[test]
    fn raw_authorization_selection_stops_at_body() {
        let raw =
            "GET / HTTP/1.1\r\nX: 中文\r\naUthoriZation: Bearer demo\r\n\r\nAuthorization: body";
        assert_eq!(
            &raw[super::authorization_range(raw)],
            "aUthoriZation: Bearer demo"
        );
        assert_eq!(
            super::authorization_range("GET /\n\nAuthorization: body"),
            6..6
        );
    }
}
