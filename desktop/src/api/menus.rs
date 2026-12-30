use super::*;
use gpui_kit::component::{
    WindowExt,
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
};

fn expandable<'a>(folders: &'a [Value], root: &'a str) -> impl Iterator<Item = &'a str> {
    let parents = folders
        .iter()
        .map(|f| text(&f["parent"]))
        .collect::<HashSet<_>>();
    folders.iter().filter_map(move |f| {
        let id = text(&f["id"]);
        (drag::inside(id, root) && (!items(&f["requests"]).is_empty() || parents.contains(id)))
            .then_some(id)
    })
}

fn adjacent<'a>(siblings: &[&'a Value], id: &str, down: bool) -> Option<&'a Value> {
    let pos = siblings.iter().position(|node| node["id"] == id)?;
    siblings
        .get(if down { pos + 1 } else { pos.checked_sub(1)? })
        .copied()
}

const FOLDER_KEYS: [(&str, &str); 5] = [
    ("新建 HTTP", "N"),
    ("复制新建", "D"),
    ("粘贴", "V"),
    ("重命名", "R"),
    ("删除", "Delete"),
];
fn shortcut(label: &str) -> Option<String> {
    FOLDER_KEYS
        .iter()
        .find(|(name, _)| *name == label)
        .map(|(_, key)| match *key {
            "Delete" => key.to_string(),
            _ if cfg!(target_os = "macos") => format!("⌘{key}"),
            _ => format!("Ctrl+{key}"),
        })
}

impl Api {
    pub(super) fn edit_name(
        &self,
        title: &'static str,
        original: &str,
        command: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let method = command["type"] == "method";
        let folder = matches!(text(&command["type"]), "create_folder" | "rename_folder");
        let accept = if method {
            "确定"
        } else if command["type"] == "create_folder" {
            "新建"
        } else {
            "保存"
        };
        let label = tr(if method { "方法" } else { "名称" });
        let input = cx.new(|cx| InputState::new(w, cx).default_value(original.to_owned()));
        let view = cx.weak_entity();
        let focus = input.clone();
        w.open_dialog(cx, move |dialog, w, cx| {
            let c = Colors::new(w);
            let input = input.clone();
            let raw = input.read(cx).value();
            let invalid = if method && http::Method::from_bytes(raw.trim().as_bytes()).is_err() {
                Some("请输入有效的 HTTP 方法")
            } else if folder && (raw.contains('/') || raw.chars().count() > 512) {
                Some("请输入名称，名称不能包含 /")
            } else {
                None
            };
            let body = stack()
                .bg(c.side)
                .min_h(px(88.))
                .p(px(14.))
                .child(
                    row().child(div().w(relative(0.35)).child(label)).child(
                        div().flex_1().child(
                            Input::new(&input)
                                .small()
                                .min_h(px(29.))
                                .bg(c.surface)
                                .aria_label(label),
                        ),
                    ),
                )
                .when_some(invalid, |el, msg| {
                    el.child(div().text_color(Colors::new(w).bad).child(tr(msg)))
                });
            let view = view.clone();
            let command = command.clone();
            let submit = move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                let value = input.read(cx).value().trim().to_owned();
                if value.is_empty() || invalid.is_some() {
                    input.update(cx, |s, cx| s.focus(w, cx));
                    return false;
                }
                let _ = view.update(cx, |api, cx| {
                    if method {
                        api.set("method", json!(value), cx);
                    } else {
                        let mut action = command.clone();
                        action["name"] = json!(value);
                        let pending = if action["type"] == "create_folder" {
                            Pending::FolderCreated
                        } else if action["type"] == "rename_folder" {
                            Pending::Moved(json!({"kind":"folder","id":action["id"]}))
                        } else {
                            Pending::Refresh
                        };
                        api.collection(action, pending);
                    }
                    cx.notify();
                });
                true
            };
            let button = submit.clone();
            crate::chrome::workspace_dialog(dialog, title, w, cx)
                .width(px(600.))
                .on_ok(submit)
                .child(body)
                .footer(
                    row()
                        .justify_end()
                        .py(px(8.))
                        .pr(px(22.))
                        .child(
                            crate::settings::btn("取消")
                                .h(px(26.))
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .child(crate::settings::btn(accept).h(px(26.)).primary().on_click(
                            move |e, w, cx| {
                                if button(e, w, cx) {
                                    w.close_dialog(cx)
                                }
                            },
                        )),
                )
        });
        focus.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx);
        });
    }
    pub(super) fn catalog_menu(
        mut menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
        view: &WeakEntity<Api>,
        kind: &'static str,
        parent: &str,
        node: &Value,
    ) -> PopupMenu {
        let id = text(&node["id"]);
        let folder = kind == "folder";
        let env = kind == "environment";
        let global = id == "global";
        menu = menu
            .min_w(px(180.))
            .max_h((window.viewport_size().height - px(32.)).min(px(680.)));
        let Some((folders, active, can_expand, can_collapse)) = view
            .update(cx, |api, cx| {
                let enabled = folder && api.catalog_search.read(cx).value().trim().is_empty();
                let branches = || expandable(items(&api.catalog["folders"]), id);
                (
                    api.catalog["folders"].clone(),
                    api.catalog["active"] == id,
                    enabled && branches().any(|f| api.collapsed.contains(f)),
                    enabled && branches().any(|f| !api.collapsed.contains(f)),
                )
            })
            .ok()
        else {
            return menu;
        };
        let siblings = if folder {
            items(&folders)
                .iter()
                .filter(|item| item["parent"] == parent)
                .collect::<Vec<_>>()
        } else {
            items(&folders)
                .iter()
                .find(|item| item["id"] == parent)
                .map(|f| items(&f["requests"]).iter().collect())
                .unwrap_or_default()
        };
        let up = adjacent(&siblings, id, false);
        let down = adjacent(&siblings, id, true);
        let labels: &[&'static str] = if env {
            if global {
                &["复制", "导出", "", "重命名", "删除"]
            } else {
                &[
                    if active { "取消激活" } else { "激活" },
                    "",
                    "复制",
                    "导出",
                    "",
                    "重命名",
                    "删除",
                ]
            }
        } else if folder {
            &[
                "固定标签",
                "",
                "新建 HTTP",
                "新建 WebSocket",
                "新建文件夹",
                "",
                "从 cURL 导入…",
                "从原始报文导入…",
                "导出",
                "",
                "复制新建",
                "粘贴",
                "",
                "全部展开",
                "全部折叠",
                "",
                "上移",
                "下移",
                "移动到…",
                "",
                "重命名",
                "清空",
                "删除",
            ]
        } else {
            &[
                "固定标签",
                "复制请求",
                "复制 cURL",
                "",
                "上移",
                "下移",
                "移动到…",
                "",
                "重命名",
                "删除 API",
            ]
        };
        for &label in labels {
            if label.is_empty() {
                menu = menu.separator();
                continue;
            }
            let id = id.to_owned();
            let view = view.clone();
            if folder && label == "导出" {
                menu = menu.submenu(tr(label), window, cx, move |mut menu, _, _| {
                    for (format, title) in [
                        ("recho", "Recho 集合 JSON…"),
                        ("postman", "Postman 集合 JSON…"),
                    ] {
                        let view = view.clone();
                        let id = id.clone();
                        menu = menu.item(crate::menu_item(tr(title), false, None).on_click(
                            move |_, _, cx| {
                                let _ = view.update(cx, |api, _| {
                                    api.collection(
                                        json!({"type":"export","id":id,"format":format}),
                                        Pending::Ack,
                                    )
                                });
                            },
                        ));
                    }
                    menu
                });
                continue;
            }
            let disabled = match label {
                "上移" => up.is_none(),
                "下移" => down.is_none(),
                "移动到…" => !std::iter::once("")
                    .chain(items(&folders).iter().map(|f| text(&f["id"])))
                    .any(|dest| dest != parent && drag::allowed(&folders, kind, &id, dest)),
                "全部展开" => !can_expand,
                "全部折叠" => !can_collapse,
                "重命名" | "删除" => global,
                "清空" => {
                    items(&node["requests"]).is_empty()
                        && !items(&folders).iter().any(|f| f["parent"] == id)
                }
                _ => false,
            };
            let parent = parent.to_owned();
            let anchor = if label == "下移" { down } else { up }.map(|a| a["id"].clone());
            let node = node.clone();
            menu = menu.item(
                crate::menu_item(
                    tr(label),
                    disabled,
                    if folder { shortcut(label) } else { None },
                )
                .on_click(move |_, w, cx| {
                    let _ = view.update(cx, |api, cx| {
                        api.catalog_action(
                            kind,
                            label,
                            &id,
                            &parent,
                            &node,
                            active,
                            anchor.as_ref().and_then(Value::as_str),
                            w,
                            cx,
                        );
                        cx.notify();
                    });
                }),
            );
        }
        menu
    }
    pub(super) fn folder_key(
        &mut self,
        folder: &Value,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &e.keystroke;
        let m = &key.modifiers;
        if m.alt || m.shift {
            return;
        }
        let modified = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if let Some(&(label, _)) = FOLDER_KEYS
            .iter()
            .find(|(_, k)| key.key.eq_ignore_ascii_case(k) && modified != (*k == "Delete"))
        {
            self.catalog_action(
                "folder",
                label,
                text(&folder["id"]),
                text(&folder["parent"]),
                folder,
                false,
                None,
                w,
                cx,
            );
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn catalog_action(
        &mut self,
        kind: &str,
        label: &str,
        id: &str,
        parent: &str,
        node: &Value,
        active: bool,
        anchor: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match label{
                        "取消激活"|"激活"=>self.collection(json!({"type":"select_environment","id":if active{None}else{Some(id)}}),Pending::Refresh),
                        "复制"=>self.collection(json!({"type":"copy_environment","id":id}),Pending::Refresh),
                        "导出"=>self.collection(json!({"type":"export_environment","id":id}),Pending::Ack),
                        "重命名"=>{
                            let (title,command)=match kind {
                                "folder"=>("重命名集合","rename_folder"),
                                "environment"=>("重命名环境","rename_environment"),
                                _=>("重命名请求","rename"),
                            };
                            self.edit_name(title,text(&node["name"]),json!({"type":command,"id":id}),w,cx)
                        }
                        "固定标签" if kind=="folder"=>self.command(json!({"type":"catalog_detail","kind":"collections","id":id}),Pending::Detail("集合设置")),
                        "固定标签"=>self.collection(json!({"type":"open","id":id}),Pending::Open),
                        "新建 HTTP"|"新建 WebSocket"=>self.collection(json!({"type":"create_request","id":id,"kind":if label=="新建 HTTP"{"http"}else{"websocket"},"name":tr("未命名")}),Pending::Open),
                        "新建文件夹"=>self.edit_name("新建文件夹","",json!({"type":"create_folder","parent":id}),w,cx),
                        "从 cURL 导入…"|"从原始报文导入…"=>self.show("导入请求",json!({"folder":id,"format":if label.contains("cURL"){"curl"}else{"raw"}})),
                        "复制新建"=>self.collection(json!({"type":"duplicate_folder","id":id}),Pending::FolderCreated),
                        "粘贴"=>if let Some(source)=cx.read_from_clipboard().and_then(|v|v.text()){
                            self.collection(json!({"type":"import_request","id":id,"format":"auto","text":source}),Pending::Open);
                        }else{self.status(tr("无法访问剪贴板"),true);},
                        "全部展开"|"全部折叠"=>{
                            for path in expandable(items(&self.catalog["folders"]),id) {
                                if label=="全部折叠"{self.collapsed.insert(path.to_owned());}
                                else{self.collapsed.remove(path);}
                            }
                        }
                        "上移"|"下移"=>self.move_item(kind,id,parent,anchor,label=="下移"),
                        "移动到…"=>self.show("移动",json!({"kind":kind,"id":id,"parent":parent})),
                        "复制请求"=>self.collection(json!({"type":"open","id":id}),Pending::CopyDraft),
                        "复制 cURL"=>self.collection(json!({"type":"copy_curl","id":id}),Pending::CopyTemplate),
                        "清空"=>self.confirm_delete("clear_folder",node,w,cx),
                        "删除" if kind=="environment"=>self.confirm_delete("remove_environment",node,w,cx),
                        "删除"=>self.confirm_delete("remove_folder",node,w,cx),
                        "删除 API"=>self.confirm_delete("remove_request",node,w,cx),
                        _=>{}
                    }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn menu_expands_only_branches_with_children() {
        let folders = serde_json::json!([
            {"id":"one","parent":""},
            {"id":"one/a","parent":"one","requests":[{}]},
            {"id":"one/b","parent":"one"},
            {"id":"ones","parent":"","requests":[{}]}
        ]);
        assert_eq!(
            super::expandable(super::items(&folders), "one").collect::<Vec<_>>(),
            ["one", "one/a"]
        );
    }
    #[test]
    fn folder_shortcuts_match_the_menu() {
        assert_eq!(super::shortcut("删除").as_deref(), Some("Delete"));
        assert_eq!(
            super::shortcut("重命名").as_deref(),
            Some(if cfg!(target_os = "macos") {
                "⌘R"
            } else {
                "Ctrl+R"
            })
        );
        assert_eq!(super::shortcut("移动到…"), None);
    }
    #[test]
    fn menu_order_respects_boundaries() {
        let (a, b) = (serde_json::json!({"id":"a"}), serde_json::json!({"id":"b"}));
        let rows = [&a, &b];
        assert_eq!(super::adjacent(&rows, "a", false), None);
        assert_eq!(super::adjacent(&rows, "a", true), Some(&b));
        assert_eq!(super::adjacent(&rows, "b", true), None);
        assert_eq!(super::adjacent(&rows, "b", false), Some(&a));
    }
}
impl Api {
    pub(super) fn history_list(
        mut menu: PopupMenu,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
        view: &WeakEntity<Api>,
    ) -> PopupMenu {
        let Some(api) = view.upgrade() else {
            return menu;
        };
        let width = (w.viewport_size().width - px(8.)).min(px(400.));
        menu = menu
            .max_w(width)
            .min_w(width)
            .max_h(w.viewport_size().height - px(32.))
            .scrollable(true);
        let api = api.read(cx);
        if api.history().is_empty() {
            return menu.item(
                PopupMenuItem::element(|w, _| {
                    div()
                        .py(px(8.))
                        .text_size(crate::ui_font())
                        .text_color(Colors::new(w).muted)
                        .child(tr("暂无请求记录"))
                })
                .accessibility_label(tr("暂无请求记录"))
                .disabled(true),
            );
        }
        let c = Colors::new(w);
        let busy = api.current().sending.is_some();
        for record in api.history() {
            let seq = record["seq"].as_u64().unwrap();
            let response = &record["response"];
            let url = response["request"]["url"]
                .as_str()
                .unwrap_or_else(|| text(&record["draft"]["url"]))
                .to_owned();
            let status = response["status"].as_u64().unwrap_or_default();
            let pending = record["pending"] == true;
            let failed = !text(&record["error"]).is_empty();
            let code = if pending {
                tr("发送中").to_owned()
            } else if failed {
                tr("失败").to_owned()
            } else {
                status.to_string()
            };
            let duration = response["duration"]
                .as_u64()
                .map(|n| format!("{n} ms"))
                .unwrap_or_else(|| "—".into());
            let size = super::performance::size(response["body_bytes"].as_u64());
            let label = format!("{code} {url} {duration} {size}");
            let weak = view.clone();
            let actions = weak.clone();
            let parent = cx.weak_entity();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    let parent = parent.clone();
                    let actions = actions.clone();
                    let tip = url.clone();
                    row()
                        .id(("history-entry", seq as usize))
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                        .h(px(28.))
                        .flex_1()
                        .child(
                            div()
                                .text_color(if failed || status >= 400 {
                                    c.bad
                                } else if status >= 300 {
                                    c.key
                                } else if status > 0 {
                                    c.ok
                                } else {
                                    c.muted
                                })
                                .child(code.clone()),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(url.clone()))
                        .child(div().text_color(c.muted).child(duration.clone()))
                        .child(div().text_color(c.muted).child(size.clone()))
                        .context_menu(move |menu, _, _| {
                            Self::history_menu(menu, &actions, &parent, seq, busy, pending)
                        })
                })
                .accessibility_label(label)
                .disabled(busy || pending)
                .on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |api, cx| api.history_action(seq, "查看响应", w, cx));
                }),
            );
        }
        menu
    }

    fn history_menu(
        mut menu: PopupMenu,
        view: &WeakEntity<Api>,
        parent: &WeakEntity<PopupMenu>,
        seq: u64,
        busy: bool,
        pending: bool,
    ) -> PopupMenu {
        menu = menu.min_w(px(180.));
        for title in [
            "还原",
            "",
            "在新标签页打开",
            "查看响应",
            "添加到对比池",
            "",
            "复制 URL",
            "复制 cURL",
            "",
            "删除",
        ] {
            if title.is_empty() {
                menu = menu.separator();
                continue;
            }
            let weak = view.clone();
            let parent = parent.clone();
            let disabled = match title {
                "还原" | "查看响应" => busy || pending,
                "添加到对比池" => pending,
                _ => false,
            };
            menu = menu.item(crate::menu_item(tr(title), disabled, None).on_click(
                move |_, w, cx| {
                    let _ = parent.update(cx, |_, cx| cx.emit(DismissEvent));
                    let _ = weak.update(cx, |api, cx| api.history_action(seq, title, w, cx));
                },
            ));
        }
        menu
    }
    fn history_action(&mut self, seq: u64, title: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut record) = self.history().iter().find(|r| r["seq"] == seq).cloned() else {
            return;
        };
        let mut draft = record["draft"].take();
        if let Some(map) = draft.as_object_mut() {
            map.remove("collectionEntryID");
        }
        let mut response = record["response"].take();
        let sent = &response["request"];
        let url = sent["url"].as_str().unwrap_or_else(|| text(&draft["url"]));
        match title {
            "还原"|"查看响应"|"在新标签页打开"=>{
                if title=="在新标签页打开" {
                    draft["id"]=self.client.draft(text(&draft["kind"]))["id"].clone();
                    self.push(draft,self.current().private);
                }else{
                    if self.current().sending.is_some(){return;}
                    self.replace_draft(draft,true,cx);
                }
                if title!="还原" {
                    if response.is_object(){response["downloadable"]=json!(false);}
                    self.edit().response=response;
                    self.edit().error=text(&record["error"]).to_owned();
                    self.edit().result="响应体";
                }
            }
            "添加到对比池"=>self.workspace(json!({"type":"compare_composer_request","capture":response["request_id"],"snapshot":{
                "id":uuid::Uuid::new_v4().to_string(),"method":sent["method"].as_str().unwrap_or_else(||text(&draft["method"])),"url":url,"status":response["status"].as_u64().unwrap_or_default(),
                "requestHeaders":sent["headers"].as_str().unwrap_or_else(||text(&draft["headers"])),"requestBody":sent["body"].as_str().unwrap_or_else(||text(&draft["body"])),"requestBodyComplete":sent["complete"]==true,
                "responseHeaders":text(&response["headers"]),"responseBody":response["body"].as_str().unwrap_or_else(||text(&record["error"])),"responseBodyComplete":response.is_object()&&response["truncated"]!=true
            }}),Pending::Ack),
            "复制 URL"=>cx.write_to_clipboard(ClipboardItem::new_string(url.to_owned())),
            "复制 cURL"=>{
                if sent["complete"]==true && sent["url"].is_string() && sent["method"].is_string(){
                    draft=json!({"kind":"http","method":sent["method"],"url":sent["url"],"protocolVersion":response["protocol"],"headers":sent["headers"],"bodyMode":"文本","body":sent["body"]});
                }
                self.workspace(json!({"type":"copy_curl","draft":draft}),Pending::Copy);
            }
            "删除"=>{
                let weak=cx.weak_entity();
                crate::settings::confirm("删除请求记录",tr("删除这次发送的请求记录？").into(),"删除",true,w,cx,move|_,cx|{
                    let _=weak.update(cx,|api,cx|{
                        api.history_mut().retain(|r|r["seq"]!=seq);
                        api.status(tr("已删除请求记录"),false);
                        cx.notify();
                    });
                });
            }
            _=>{}
        }
        cx.notify();
    }
}
