use super::*;

mod guide;
mod skill;

const CLIENTS: [(&str, &str); 12] = [
    ("claude", "Claude Code"),
    ("cursor", "Cursor"),
    ("codex", "Codex"),
    ("vs_code", "VS Code"),
    ("windsurf", "Windsurf"),
    ("copilot", "Copilot"),
    ("kiro", "Kiro"),
    ("gemini", "Gemini CLI"),
    ("trae", "TRAE"),
    ("qoder", "Qoder"),
    ("code_buddy", "CodeBuddy"),
    ("other", "更多客户端"),
];
pub(super) struct Mcp {
    access: Value,
    token: Option<String>,
    host: Option<String>,
    client: &'static str,
    service: bool,
    data: Value,
    http: bool,
    all: bool,
    pending: Option<(u64, &'static str)>,
    waiting: Option<&'static str>,
    error: String,
    notice: String,
    name: Entity<InputState>,
    editing: Option<String>,
    test_sessions_only: bool,
}
fn token_name(value: &str) -> Option<&str> {
    let name = value.trim();
    (!name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control))
        .then_some(name)
}
impl Mcp {
    pub(super) fn dismiss(&mut self) {
        self.data = Value::Null;
        self.pending = None;
        self.client = "";
        self.editing = None;
        self.service = false;
    }
    pub(super) fn title(&self) -> &'static str {
        if self.service {
            "MCP 服务"
        } else {
            "配置 MCP 客户端"
        }
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<Settings>) -> Self {
        Self {
            access: Value::Null,
            token: None,
            host: None,
            client: "",
            service: false,
            data: Value::Null,
            http: false,
            all: false,
            pending: None,
            waiting: None,
            error: String::new(),
            notice: String::new(),
            name: cx.new(|cx| InputState::new(window, cx).placeholder(tr("令牌名称"))),
            editing: None,
            test_sessions_only: false,
        }
    }
    pub(super) fn open(&mut self, page: &str, client: &Client) {
        self.data = Value::Null;
        self.pending = None;
        if matches!(page, "mcp" | "service") {
            self.service = page == "service";
            self.client = "";
        }
        self.error.clear();
        self.notice.clear();
        self.reload(client);
    }
    pub(super) fn reload(&mut self, client: &Client) {
        self.data = Value::Null;
        self.waiting = Some("access_tokens");
        client.send(json!({"type":"access_tokens"}));
    }
    fn busy(&self) -> bool {
        self.pending.is_some() || self.waiting.is_some()
    }
    fn tokens(&self) -> &[Value] {
        self.access["tokens"].as_array().map_or(&[], Vec::as_slice)
    }
    fn selected_token_is_read_only(&self) -> bool {
        self.tokens().iter().any(|token| {
            token["id"].as_str() == self.token.as_deref() && token["test_sessions_only"] == true
        })
    }
    fn edit(&mut self, cmd: Value, kind: &'static str, client: &Client) {
        if self.busy() {
            return;
        }
        self.waiting = Some(kind);
        self.error.clear();
        self.notice.clear();
        client.send(cmd);
    }
    fn request(&mut self, action: &'static str, client: &Client) {
        if self.client.is_empty() || self.waiting.is_some() {
            return;
        }
        if action == "preview" {
            self.data = Value::Null;
        }
        self.error.clear();
        self.notice.clear();
        let id = client.id();
        self.pending = Some((id, action));
        client.send(
            json!({"type":"mcp_config","request":id,"action":action,"client":self.client,
            "token":self.token,"host":self.host,"http":self.http,"all_tools":self.all}),
        );
    }
    fn remote(&mut self, on: bool, client: &Client) {
        self.edit(json!({"type":"save_tool_settings","kind":"mcp","settings":{"mcpRemoteEnabled":on},"expected":{"mcpRemoteEnabled":!on}}),"remote",client);
    }
    pub(super) fn receive(&mut self, msg: &Value, client: &Client, cx: &mut Context<Settings>) {
        let error = string(&msg["error"]);
        match string(&msg["type"]) {
            "access_tokens" => {
                let waiting = self.waiting.take();
                if error.is_empty() {
                    if waiting == Some("create_access_token") {
                        self.token = msg["tokens"]
                            .as_array()
                            .and_then(|new| {
                                new.iter()
                                    .find(|t| !self.tokens().iter().any(|old| old["id"] == t["id"]))
                            })
                            .and_then(|v| v["id"].as_str())
                            .map(str::to_owned);
                    }
                    if matches!(waiting, Some("create_access_token" | "rename_access_token")) {
                        self.editing = None;
                    }
                    self.access = msg.clone();
                    if !self
                        .tokens()
                        .iter()
                        .any(|t| t["id"].as_str() == self.token.as_deref())
                    {
                        self.token = self
                            .tokens()
                            .first()
                            .and_then(|t| t["id"].as_str())
                            .map(str::to_owned);
                    }
                    if msg["remote_enabled"] != true
                        || !msg["addresses"].as_array().is_some_and(|list| {
                            list.iter().any(|v| v.as_str() == self.host.as_deref())
                        })
                    {
                        self.host = None;
                    }
                    self.request("preview", client);
                }
            }
            "tool_settings" if self.waiting == Some("remote") => {
                self.waiting = None;
                if error.is_empty() {
                    self.reload(client);
                }
            }
            "access_token_copy" if self.waiting == Some("copy_access_token") => {
                self.waiting = None;
                if let Some(token) = msg["token"].as_str().filter(|_| error.is_empty()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(token.to_owned()));
                    self.notice = tr("已复制").into();
                }
            }
            "mcp_config" => {
                let Some((request, action)) = self.pending else {
                    return;
                };
                if msg["request"] != request {
                    return;
                }
                self.pending = None;
                if error.is_empty() {
                    if action == "preview" {
                        self.data = msg["data"].clone();
                    } else if let Some(copy) = msg["data"]["copy"].as_str() {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                        self.notice = tr("已复制").into();
                    } else {
                        self.notice = string(&msg["data"]["notice"]).to_owned();
                    }
                }
            }
            _ => return,
        }
        self.error = error.to_string();
    }
    fn feedback(&self, c: Colors) -> Div {
        stack()
            .when(self.busy(), |el| el.child(hint("正在处理…", c)))
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(c.bad)
                        .child(tr_message(&self.error).to_owned()),
                )
            })
            .when(!self.notice.is_empty(), |el| {
                el.child(tr_message(&self.notice).to_owned())
            })
    }
}

impl Settings {
    fn edit_token(&mut self, id: String, name: String, w: &mut Window, cx: &mut Context<Self>) {
        self.mcp.error.clear();
        self.mcp.editing = Some(id);
        self.mcp.test_sessions_only = false;
        self.mcp.name.update(cx, |input, cx| {
            input.set_placeholder(tr("令牌名称"), w, cx);
            input.set_value(name, w, cx);
            input.focus(w, cx);
            input.select_all(w, cx);
        });
        cx.notify();
    }
    pub(super) fn tokens(&self, c: Colors, cx: &Context<Self>) -> Div {
        let m = &self.mcp;
        let mut body = stack();
        if m.editing.is_some() {
            return body
                .when(m.editing.as_deref() == Some(""), |el| {
                    el.child(row().child(tr("访问范围")).child(choice(
                        "访问范围",
                        if m.test_sessions_only {
                            "test-sessions"
                        } else {
                            "all"
                        },
                        vec![
                            ("all".into(), tr("全部工具").into()),
                            ("test-sessions".into(), tr("测试会话（只读）").into()),
                        ],
                        196.,
                        m.busy(),
                        cx,
                        |s, value, _, _| s.mcp.test_sessions_only = value == "test-sessions",
                    )))
                })
                .child(
                    row()
                        .child(
                            div().w(px(280.)).child(
                                Input::new(&m.name)
                                    .small()
                                    .h(px(26.))
                                    .aria_label(tr("令牌名称"))
                                    .bg(c.surface)
                                    .disabled(m.busy()),
                            ),
                        )
                        .child(btn("取消").disabled(m.busy()).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.mcp.editing = None;
                                s.mcp.error.clear();
                                cx.notify();
                            },
                        )))
                        .child(
                            btn("完成")
                                .primary()
                                .disabled(m.busy())
                                .on_click(cx.listener(|s, _, _, cx| {
                                    let text = s.mcp.name.read(cx).value();
                                    if let Some(name) = token_name(&text) {
                                        let command = if s.mcp.editing.as_deref() == Some("") {
                                            "create_access_token"
                                        } else {
                                            "rename_access_token"
                                        };
                                        s.mcp.edit(
                                            json!({"type":command,"id":s.mcp.editing,"name":name,
                                                "test_sessions_only":s.mcp.test_sessions_only}),
                                            command,
                                            &s.client,
                                        );
                                    } else {
                                        s.mcp.error = tr(
                                            "令牌名称必须为 1 到 100 个字符，且不能包含控制字符",
                                        )
                                        .into();
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(m.feedback(c));
        }
        body = body.child(
            row()
                .child(btn("新建访问令牌").disabled(m.busy()).on_click(
                    cx.listener(|s, _, w, cx| s.edit_token(String::new(), String::new(), w, cx)),
                ))
                .child(
                    btn("返回 MCP")
                        .disabled(m.busy())
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.page = "mcp".into();
                            s.mcp.reload(&s.client);
                            cx.notify();
                        })),
                ),
        );
        for (index, item) in m.tokens().iter().enumerate() {
            let id = string(&item["id"]).to_owned();
            let name = string(&item["name"]).to_owned();
            let mut actions = row().child(
                stack()
                    .flex_1()
                    .gap(px(4.))
                    .child(name.clone())
                    .when(item["test_sessions_only"] == true, |el| {
                        el.child(div().text_color(c.muted).child(tr("测试会话（只读）")))
                    })
                    .child(
                        div()
                            .font_family(CODE)
                            .child(string(&item["masked"]).to_string()),
                    )
                    .child(
                        div().text_color(c.muted).child(
                            item["last_used_at"]
                                .as_str()
                                .unwrap_or(tr("无访问记录"))
                                .to_owned(),
                        ),
                    ),
            );
            for (cmd, title) in [
                ("rename_access_token", "重命名"),
                ("copy_access_token", "复制"),
                ("revoke_access_token", "删除"),
            ] {
                let id = id.clone();
                let name = name.clone();
                actions = actions.child(
                    Button::new((cmd, index))
                        .small()
                        .label(tr(title))
                        .disabled(m.busy())
                        .on_click(cx.listener(move |s, _, window, cx| {
                            match cmd {
                                "rename_access_token" => {
                                    s.edit_token(id.clone(), name.clone(), window, cx)
                                }
                                "copy_access_token" => {
                                    s.mcp.edit(json!({"type":cmd,"id":id}), cmd, &s.client)
                                }
                                _ => {
                                    let view = cx.weak_entity();
                                    let id = id.clone();
                                    confirm(
                                        "删除访问令牌",
                                        tr("删除「{0}」后，使用它的客户端将立即失去访问权限。")
                                            .replace("{0}", &name),
                                        "删除",
                                        true,
                                        window,
                                        cx,
                                        move |_, cx| {
                                            let _ = view.update(cx, |s, cx| {
                                                s.mcp.edit(
                                                    json!({"type":cmd,"id":id}),
                                                    cmd,
                                                    &s.client,
                                                );
                                                cx.notify();
                                            });
                                        },
                                    );
                                }
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(actions.pb(px(12.)).border_b_1().border_color(c.line));
        }
        body.when(m.tokens().is_empty() && !m.busy(), |el| {
            el.child(hint("暂无访问令牌", c))
        })
        .child(m.feedback(c))
    }
    fn mcp_action(&self, title: &'static str, action: &'static str, cx: &Context<Self>) -> Button {
        let blocked = self.mcp.busy()
            || (self.mcp.token.is_none() && !matches!(action, "open_folder" | "preview"));
        btn(title)
            .disabled(blocked)
            .on_click(cx.listener(move |s, _, window, cx| {
                if action == "write_codex" {
                    let view = cx.weak_entity();
                    let warning = format!(
                        "{}{}",
                        string(&s.mcp.data["codex_path"]),
                        tr(
                            " 将添加或替换 [mcp_servers.recho] 段。访问令牌会以明文保存在此文件中。"
                        )
                    );
                    confirm(
                        title,
                        warning,
                        "同意并写入",
                        false,
                        window,
                        cx,
                        move |_, cx| {
                            let _ = view.update(cx, |s, cx| {
                                s.mcp.request(action, &s.client);
                                cx.notify();
                            });
                        },
                    );
                } else {
                    s.mcp.request(action, &s.client);
                    cx.notify();
                }
            }))
    }
    pub(super) fn mcp_panel(&self, c: Colors, cx: &Context<Self>) -> Div {
        let m = &self.mcp;
        let enabled = self.status["mcp_enabled"] == true;
        let remote = m.access["remote_enabled"] == true;
        let mut service = row()
            .child(
                self.send(
                    "MCP 服务",
                    json!({"type":"mcp_enabled","enabled":!enabled}),
                    cx,
                )
                .selected(enabled)
                .disabled(self.status["port"].is_null()),
            )
            .child(
                btn("允许远程访问")
                    .selected(remote)
                    .disabled(m.busy() || m.access.is_null())
                    .on_click(cx.listener(move |s, _, window, cx| {
                        if remote {
                            s.mcp.remote(false, &s.client);
                            cx.notify();
                        } else {
                            let view = cx.weak_entity();
                            confirm(
                                "允许远程访问",
                                tr("Recho 将在独立端口监听。只有持有访问令牌的客户端可以连接。")
                                    .into(),
                                "启用远程访问",
                                false,
                                window,
                                cx,
                                move |_, cx| {
                                    let _ = view.update(cx, |s, cx| {
                                        s.mcp.remote(true, &s.client);
                                        cx.notify();
                                    });
                                },
                            );
                        }
                    })),
            )
            .child(self.link("管理访问令牌", "tokens", cx).disabled(m.busy()))
            .child(format!("{}  {}", tr("本机端口"), self.status["port"]));
        if let Some(port) = m.access["remote_port"].as_u64().filter(|_| remote) {
            service = service.child(format!("{}  {port}", tr("远程端口")));
        }
        let clients = btn("配置 MCP 客户端")
            .disabled(m.busy())
            .on_click(cx.listener(|s, _, w, cx| {
                s.mcp.client = "";
                s.mcp.service = false;
                w.refresh();
                cx.notify();
            }));
        let options = btn("服务设置")
            .disabled(m.busy())
            .on_click(cx.listener(|s, _, w, cx| {
                s.mcp.service = true;
                w.refresh();
                cx.notify();
            }));
        if m.service {
            return stack()
                .child(hint("将 Recho 接入 AI 客户端，查询抓包和调试数据。", c))
                .child(service)
                .child(row().child(clients).child(guide::button(m.client)))
                .child(m.feedback(c));
        }
        let mut body = stack();
        if m.client.is_empty() {
            body = body.child(hint("选择要连接 Recho 的客户端", c));
            for group in CLIENTS.chunks(3) {
                body = body.child(row().flex_nowrap().children(group.iter().map(
                    |&(id, title)| {
                        Button::new(id)
                            .small()
                            .h(px(44.))
                            .flex_1()
                            .min_w_0()
                            .label(tr(title))
                            .disabled(m.busy())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.mcp.client = id;
                                s.mcp.http = id == "codex";
                                s.mcp.request("preview", &s.client);
                                w.refresh();
                                cx.notify();
                            }))
                    },
                )));
            }
            body = body.child(row().child(options).child(guide::button(m.client)));
        } else {
            body = body.child(
                row()
                    .child(clients)
                    .child(options)
                    .child(guide::button(m.client))
                    .child(
                        CLIENTS
                            .iter()
                            .find(|(k, _)| *k == m.client)
                            .map(|(_, name)| tr(name))
                            .unwrap_or_default(),
                    ),
            );
        }
        if m.access.is_null() {
            return body
                .child(
                    row().child(
                        btn("重新读取访问配置")
                            .disabled(m.busy())
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.mcp.reload(&s.client);
                                cx.notify();
                            })),
                    ),
                )
                .child(m.feedback(c));
        }
        if m.client.is_empty() {
            return body.child(m.feedback(c));
        }
        let tokens = m
            .tokens()
            .iter()
            .map(|t| (string(&t["id"]).into(), string(&t["name"]).into()))
            .collect();
        let mut hosts = vec![(String::new(), tr("本机 127.0.0.1").into())];
        if let Some(addresses) = m.access["addresses"].as_array().filter(|_| remote) {
            for host in addresses
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| *s != "127.0.0.1")
            {
                hosts.push((host.into(), host.into()));
            }
        }
        body = body
            .child(
                row()
                    .children([(false, "Stdio"), (true, "HTTP")].map(|(http, title)| {
                        btn(title)
                            .disabled(m.busy())
                            .selected(http == m.http)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.mcp.http = http;
                                s.mcp.request("preview", &s.client);
                                cx.notify();
                            }))
                    }))
                    .child(tr("访问令牌"))
                    .child(choice(
                        "访问令牌",
                        m.token.as_deref().unwrap_or(""),
                        tokens,
                        180.,
                        m.busy(),
                        cx,
                        |s, v, _, _| {
                            s.mcp.token = Some(v.into());
                            s.mcp.request("preview", &s.client);
                        },
                    )),
            )
            .child(
                row()
                    .child(tr("工具范围"))
                    .when_else(
                        m.selected_token_is_read_only(),
                        |el| el.child(tr("测试会话（只读）")),
                        |el| {
                            el.child(choice(
                                "工具范围",
                                if m.all { "all" } else { "minimal" },
                                vec![
                                    ("minimal".into(), tr("minimal · 常用工具").into()),
                                    ("all".into(), tr("all · 全部工具").into()),
                                ],
                                196.,
                                m.busy(),
                                cx,
                                |s, v, _, _| {
                                    s.mcp.all = v == "all";
                                    s.mcp.request("preview", &s.client);
                                },
                            ))
                        },
                    )
                    .child(tr("连接地址"))
                    .child(choice(
                        "连接地址",
                        m.host.as_deref().unwrap_or(""),
                        hosts,
                        175.,
                        m.busy(),
                        cx,
                        |s, v, _, _| {
                            s.mcp.host = (!v.is_empty()).then(|| v.into());
                            s.mcp.request("preview", &s.client);
                        },
                    )),
            );
        let data = &m.data;
        if data.is_null() {
            return body
                .child(row().child(self.mcp_action("重新读取客户端配置", "preview", cx)))
                .child(m.feedback(c));
        }
        body = body.child(
            div()
                .text_color(c.muted)
                .child(string(&data["instructions"]).to_owned()),
        );
        if m.token.is_none() {
            body = body.child(hint("新建访问令牌后即可复制命令或配置。", c));
        }
        for (key, title, copy_title, action) in [
            ("command", "终端命令", "复制命令", "copy_command"),
            ("config", "手动配置", "复制配置", "copy_config"),
            (
                "address",
                if m.http {
                    "服务器 URL"
                } else {
                    "辅助程序路径"
                },
                "复制地址或路径",
                "",
            ),
        ] {
            if let Some(value) = data[key].as_str() {
                let button = if key == "address" {
                    copy("copy-address", value.into())
                        .label(tr(copy_title))
                        .disabled(m.http && m.token.is_none())
                } else {
                    self.mcp_action(copy_title, action, cx)
                };
                body = body.child(row().child(label(title)).child(button)).child(
                    div()
                        .bg(c.side)
                        .rounded(px(6.))
                        .p(px(12.))
                        .when(key != "address", |el| el.font_family(CODE))
                        .child(value.to_owned()),
                );
            }
        }
        if let Some(path) = data["codex_path"].as_str() {
            body=body.child(hint("令牌会以明文保存在配置中。保存后请完全退出并重新打开 Codex，再用 /mcp 查看连接。",c))
             .child(row().child(path.to_owned()).child(self.mcp_action("打开配置文件夹","open_folder",cx)).child(self.mcp_action("写入本机 Codex 配置…","write_codex",cx)));
        }
        if data["installable"] == true {
            body = body.child(row().child(self.mcp_action("在客户端安装", "install", cx)));
        }
        body.child(m.feedback(c))
    }
}
#[cfg(test)]
mod tests {
    use super::token_name;
    #[test]
    fn validates_token_names_by_character_count() {
        assert_eq!(token_name("  本机 "), Some("本机"));
        assert_eq!(token_name(" "), None);
        assert_eq!(token_name("a\u{7}z"), None);
        assert!(token_name(&"钥".repeat(100)).is_some());
        assert!(token_name(&"钥".repeat(101)).is_none());
    }
}
