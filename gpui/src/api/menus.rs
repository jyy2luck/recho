use super::*;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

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
        let Some((folders, active, expanded)) = view
            .update(cx, |api, _| {
                (
                    api.catalog["folders"].clone(),
                    api.catalog["active"] == id,
                    !api.collapsed.contains(id),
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
                        menu =
                            menu.item(PopupMenuItem::new(tr(title)).on_click(move |_, _, cx| {
                                let _ = view.update(cx, |api, _| {
                                    api.collection(
                                        json!({"type":"export","id":id,"format":format}),
                                        Pending::Ack,
                                    )
                                });
                            }));
                    }
                    menu
                });
                continue;
            }
            let disabled = match label {
                "上移" => up.is_none(),
                "下移" => down.is_none(),
                "移动到…" => {
                    !items(&folders).iter().any(|other| {
                        let dest = text(&other["id"]);
                        dest != parent
                            && (!folder || (dest != id && !dest.starts_with(&format!("{id}/"))))
                    }) && (!folder || parent.is_empty())
                }
                "全部展开" => expanded && !items(&folders).iter().any(|f| f["parent"] == id),
                "全部折叠" => !expanded,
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
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |api, cx| {
                        api.catalog_action(
                            kind,
                            label,
                            &id,
                            &parent,
                            &node,
                            active,
                            anchor.as_ref().and_then(Value::as_str),
                            cx,
                        );
                        cx.notify();
                    });
                }),
            );
        }
        menu
    }
    pub(super) fn folder_key(&mut self, folder: &Value, e: &KeyDownEvent, cx: &mut Context<Self>) {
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
        cx: &mut Context<Self>,
    ) {
        match label{
                        "取消激活"|"激活"=>self.collection(json!({"type":"select_environment","id":if active{None}else{Some(id)}}),Pending::Refresh),
                        "复制"=>self.collection(json!({"type":"copy_environment","id":id}),Pending::Refresh),
                        "导出"=>self.collection(json!({"type":"export_environment","id":id}),Pending::Ack),
                        "重命名" if kind=="environment"=>self.command(json!({"type":"catalog_detail","kind":"environments","id":id}),Pending::Detail("编辑环境")),
                        "固定标签"|"重命名" if kind=="folder"=>self.command(json!({"type":"catalog_detail","kind":"collections","id":id}),Pending::Detail("集合设置")),
                        "固定标签"=>self.collection(json!({"type":"open","id":id}),Pending::Open),
                        "重命名"=>self.show("管理请求",node.clone()),
                        "新建 HTTP"|"新建 WebSocket"=>self.collection(json!({"type":"create_request","id":id,"kind":if label=="新建 HTTP"{"http"}else{"websocket"}}),Pending::Open),
                        "新建文件夹"=>self.show("新建集合",json!({"entry":{"name":"","parent":id}})),
                        "从 cURL 导入…"|"从原始报文导入…"=>self.show("导入请求",json!({"folder":id,"format":if label.contains("cURL"){"curl"}else{"raw"}})),
                        "复制新建"=>self.collection(json!({"type":"duplicate_folder","id":id}),Pending::Refresh),
                        "粘贴"=>if let Some(source)=cx.read_from_clipboard().and_then(|v|v.text()){
                            self.collection(json!({"type":"import_request","id":id,"format":"auto","text":source}),Pending::Open);
                        }else{self.status(tr("无法访问剪贴板"),true);},
                        "全部展开"|"全部折叠"=>{
                            for folder in items(&self.catalog["folders"]){
                                let path=text(&folder["id"]);
                                if path==id||path.strip_prefix(id).is_some_and(|s|s.starts_with('/')){
                                    if label=="全部折叠"{self.collapsed.insert(path.to_owned());}
                                    else{self.collapsed.remove(path);}
                                }
                            }
                        }
                        "上移"|"下移"=>self.move_item(kind,id,parent,anchor,label=="下移"),
                        "移动到…"=>self.show("移动",json!({"kind":kind,"id":id,"parent":parent})),
                        "复制请求"=>self.collection(json!({"type":"open","id":id}),Pending::CopyDraft),
                        "复制 cURL"=>self.collection(json!({"type":"copy_curl","id":id}),Pending::CopyTemplate),
                        "清空"=>self.confirm_delete("clear_folder",json!(id)),
                        "删除" if kind=="environment"=>self.confirm_delete("remove_environment",json!(id)),
                        "删除"=>self.confirm_delete("remove_folder",json!(id)),
                        "删除 API"=>self.confirm_delete("remove_request",json!(id)),
                        _=>{}
                    }
    }
}

#[cfg(test)]
mod tests {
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
    pub(super) fn history_menu(
        mut menu: PopupMenu,
        view: &WeakEntity<Api>,
        index: usize,
    ) -> PopupMenu {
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
            menu=menu.item(PopupMenuItem::new(tr(title)).on_click(move|_,_,cx|{
                let _=weak.update(cx,|api,cx|{
                    let Some(record)=api.requests.get(api.active).and_then(|r|r.history.get(index)).cloned() else{return;};
                    let mut draft=record["draft"].clone();
                    if let Some(map)=draft.as_object_mut(){map.remove("collectionEntryID");}
                    let sent=&record["request"];
                    match title{
                        "还原"=>{
                            if api.current().sending.is_some(){return;}
                            api.replace_draft(draft, true, cx);
                        }
                        "在新标签页打开"=>{
                            draft["id"]=api.client.draft(text(&draft["kind"]))["id"].clone();
                            api.push(draft,api.current().private);api.edit().response=record;
                            api.edit().response["downloadable"]=json!(false);
                        }
                        "查看响应"=>{api.edit().response=record;api.edit().result="响应体";if index>0{api.edit().response["downloadable"]=json!(false);}}
                        "添加到对比池"=>api.workspace(json!({"type":"compare_composer_request","capture":record["request_id"],"snapshot":{
                            "id":uuid::Uuid::new_v4().to_string(),"method":sent["method"],"url":sent["url"],"status":record["status"],
                            "requestHeaders":sent["headers"],"requestBody":sent["body"],"requestBodyComplete":sent["complete"],
                            "responseHeaders":record["headers"],"responseBody":record["body"],"responseBodyComplete":record["truncated"]!=true
                        }}),Pending::Ack),
                        "复制 URL"=>cx.write_to_clipboard(ClipboardItem::new_string(sent["url"].as_str().unwrap_or_else(||text(&draft["url"])).to_owned())),
                        "复制 cURL"=>{
                            if sent["complete"]==true && sent["url"].is_string() && sent["method"].is_string(){
                                draft=json!({"kind":"http","method":sent["method"],"url":sent["url"],"protocolVersion":record["protocol"],"headers":sent["headers"],"bodyMode":"文本","body":sent["body"]});
                            }
                            api.workspace(json!({"type":"copy_curl","draft":draft}),Pending::Copy);
                        }
                        "删除"=>api.show("删除请求记录",json!({"index":index,"record":record})),
                        _=>{}
                    }
                    cx.notify();
                });
            }));
        }
        menu
    }
}
