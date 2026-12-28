use super::drag::{DragItem, DragRow};
use super::*;
use crate::glyph;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};

impl Api {
    fn folder_buttons(&self, field: &'static str, c: Colors, cx: &Context<Self>) -> Div {
        let current = text(self.get(field));
        let moving = field == "parent";
        let folder = moving && self.data()["kind"] == "folder";
        stack()
            .gap_0()
            .when(folder, |list| {
                list.child(
                    button("move-root", "集合根目录", cx, |api, _, cx| {
                        api.set("parent", json!(""), cx)
                    })
                    .when(!current.is_empty(), |b| b.ghost()),
                )
            })
            .children(
                items(&self.catalog["folders"])
                    .iter()
                    .filter(|f| {
                        !moving
                            || drag::allowed(
                                &self.catalog["folders"],
                                text(&self.data()["kind"]),
                                text(&self.data()["id"]),
                                text(&f["id"]),
                            )
                    })
                    .enumerate()
                    .map(|(index, f)| {
                        let path = text(&f["id"]).to_owned();
                        Button::new(("pick-folder", index))
                            .small()
                            .ghost()
                            .h(px(26.))
                            .w_full()
                            .when(current == path, |el| el.bg(c.selected))
                            .accessibility_label(path.clone())
                            .child(div().w_full().truncate().child(path.clone()))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set(field, json!(path), cx)),
                            )
                    }),
            )
    }

    pub(super) fn sidebar_view(
        &self,
        c: Colors,
        scroll: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut pane = column()
            .bg(c.side)
            .border_r_1()
            .border_color(c.line)
            .p(px(8.));
        let mut list = stack().gap_0();
        match self.sidebar {
            "集合" => {
                let weak = cx.weak_entity();
                pane = pane
                    .child(
                        row()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr("集合")),
                            )
                            .child(
                                Button::new("new-collection")
                                    .small()
                                    .ghost()
                                    .tooltip(tr("新建集合"))
                                    .child(glyph("\u{e2cc}"))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.show(
                                            "新建集合",
                                            json!({"entry":{"name":"","parent":""}}),
                                        );
                                        cx.notify()
                                    })),
                            )
                            .child(
                                Button::new("import-collection")
                                    .small()
                                    .ghost()
                                    .tooltip(tr("导入集合"))
                                    .child(glyph("\u{e890}"))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.show("导入集合", json!({}));
                                        cx.notify()
                                    })),
                            )
                            .child(
                                Button::new("collection-menu")
                                    .small()
                                    .ghost()
                                    .tooltip(tr("更多集合操作"))
                                    .child(glyph("\u{e5d3}"))
                                    .dropdown_menu(move |mut menu, _, _| {
                                        for label in [
                                            "集合总览",
                                            "从剪贴板导入",
                                            "导入工作区…",
                                            "导出工作区…",
                                        ] {
                                            let view = weak.clone();
                                            menu =
                                                menu.item(PopupMenuItem::new(tr(label)).on_click(
                                                    move |_, w, cx| {
                                                        let _ = view.update(cx, |v, cx| {
                                                            match label {
                                                                "集合总览" => {
                                                                    v.overview_offset = 0;
                                                                    v.list();
                                                                    cx.emit(Navigate(
                                                                        "collection_overview",
                                                                        Value::Null,
                                                                    ));
                                                                }
                                                                "从剪贴板导入" => {
                                                                    v.import_clipboard(w, cx)
                                                                }
                                                                _ => v.transfer(
                                                                    label == "导入工作区…",
                                                                    w,
                                                                    cx,
                                                                ),
                                                            }
                                                            cx.notify();
                                                        });
                                                    },
                                                ));
                                        }
                                        menu
                                    }),
                            ),
                    )
                    .child(
                        div().my(px(6.)).child(
                            Input::new(&self.catalog_search)
                                .small()
                                .min_h(px(29.))
                                .cleanable(true),
                        ),
                    );
                let q = self.catalog_search.read(cx).value().trim().to_lowercase();
                let matching = items(&self.catalog["folders"])
                    .iter()
                    .filter(|f| {
                        text(&f["id"]).to_lowercase().contains(&q)
                            || items(&f["requests"])
                                .iter()
                                .any(|r| text(&r["name"]).to_lowercase().contains(&q))
                    })
                    .map(|f| text(&f["id"]))
                    .collect::<Vec<_>>();
                if matching.is_empty() {
                    list = list.child(div().px(px(6.)).text_color(c.muted).child(tr(
                        if q.is_empty() {
                            "暂无集合"
                        } else {
                            "没有匹配项"
                        },
                    )))
                }
                let mut entries = vec![];
                let mut locations = vec![];
                let mut selection = vec![];
                for (index, folder) in items(&self.catalog["folders"]).iter().enumerate() {
                    let path = text(&folder["id"]);
                    if !matching.iter().any(|id| {
                        *id == path || id.strip_prefix(path).is_some_and(|p| p.starts_with('/'))
                    }) {
                        continue;
                    }
                    if q.is_empty()
                        && self
                            .collapsed
                            .iter()
                            .any(|p| path.strip_prefix(p).is_some_and(|s| s.starts_with('/')))
                    {
                        continue;
                    }
                    let depth = path.matches('/').count();
                    let hidden = q.is_empty() && self.collapsed.contains(path);
                    let name = format!(
                        "{} ({})",
                        text(&folder["name"]),
                        items(&folder["requests"]).len()
                    );
                    entries.push((
                        depth,
                        crate::TreeItem::new(format!("folder:{path}"), name)
                            .folder(true)
                            .expanded(!hidden),
                    ));
                    locations.push((index, None));
                    if hidden {
                        continue;
                    }
                    for (j, request) in items(&folder["requests"]).iter().enumerate() {
                        if !path.to_lowercase().contains(&q)
                            && !text(&request["name"]).to_lowercase().contains(&q)
                        {
                            continue;
                        }
                        let id = text(&request["id"]).to_owned();
                        let selected = self
                            .requests
                            .get(self.active)
                            .is_some_and(|r| r.draft["collectionEntryID"] == id);
                        if selected {
                            selection.push(entries.len());
                        }
                        entries.push((
                            depth + 1,
                            crate::TreeItem::new(
                                format!("request:{id}"),
                                text(&request["name"]).to_owned(),
                            ),
                        ));
                        locations.push((index, Some(j)));
                    }
                }
                if !entries.is_empty() {
                    let view = cx.weak_entity();
                    let tree = crate::directory(
                        &self.collection_tree,
                        entries,
                        selection,
                        cx,
                        move |i, depth, cx| {
                            let (index, request) = locations[i];
                            view.update(cx, |api, cx| {
                                api.collection_row(index, request, depth, c, cx)
                            })
                            .unwrap()
                        },
                    );
                    return pane.child(
                        div()
                            .id("catalog-list")
                            .flex_1()
                            .min_h_0()
                            .on_drop(cx.listener(Self::drop_root))
                            .child(tree),
                    );
                }
            }
            "环境" => {
                pane = pane.child(
                    row()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr("环境变量")),
                        )
                        .child(
                            Button::new("add-env")
                                .small()
                                .ghost()
                                .tooltip(tr("新建环境"))
                                .child(glyph("\u{e145}"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.show(
                                        "编辑环境",
                                        json!({"entry":{"name":"","variables":[],"active":false}}),
                                    );
                                    cx.notify()
                                })),
                        ),
                );
                for (index, env) in items(&self.catalog["environments"]).iter().enumerate() {
                    let id = text(&env["id"]).to_owned();
                    let selected = self.catalog["active"] == id;
                    let global = id == "global";
                    let node = env.clone();
                    let view = cx.weak_entity();
                    list=list.child(row().child(div().id(("env",index)).flex_1().h(px(30.)).line_height(px(30.)).truncate().cursor_pointer().focusable()
                        .flex().items_center().gap(px(6.)).child(glyph(if global{"\u{e894}"}else{"\u{e231}"})).child(text(&env["name"]).to_owned()).hover(move|s|s.bg(c.hover))
                        .draggable("environment",env,"",c,cx)
                        .on_click(cx.listener({let id=id.clone();move|this,_,_,cx|{
                            this.command(json!({"type":"catalog_detail","kind":"environments","id":id}),Pending::Detail("编辑环境"));cx.notify();
                        }})).context_menu(move|menu,w,cx|Self::catalog_menu(menu,w,cx,&view,"environment","",&node)))
                        .when(global||selected,|el|el.child(glyph(if global{"\u{e897}"}else{"\u{e5ca}"}))));
                }
            }
            _ => unreachable!(),
        }
        pane.child(
            div()
                .flex_1()
                .min_h_0()
                .id("catalog-list")
                .when(self.sidebar == "集合", |list| {
                    list.on_drop(cx.listener(Self::drop_root))
                })
                .track_scroll(scroll)
                .overflow_y_scroll()
                .child(list),
        )
    }

    fn drop_root(&mut self, node: &DragItem, _: &mut Window, cx: &mut Context<Self>) {
        if node.kind == "folder" && !node.parent.is_empty() {
            self.move_item("folder", &node.id, "", None, false);
            cx.notify();
        }
    }
    fn collection_row(
        &self,
        index: usize,
        request: Option<usize>,
        depth: usize,
        c: Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let folder = &items(&self.catalog["folders"])[index];
        let path = text(&folder["id"]);
        let Some(j) = request else {
            let depth = depth.min(6);
            let hidden = self.catalog_search.read(cx).value().trim().is_empty()
                && self.collapsed.contains(path);
            let name = format!(
                "{} ({})",
                text(&folder["name"]),
                items(&folder["requests"]).len()
            );
            let id = path.to_owned();
            let node = folder.clone();
            let view = cx.weak_entity();
            let shortcut_node = node.clone();
            let menu_node = node.clone();
            let menu_view = view.clone();
            return row()
                .w_full()
                .id(("collection-row", index))
                .group("folder-row")
                .gap_0()
                .pl(px(16. * depth as f32))
                .rounded(px(5.))
                .hover(move |s| s.bg(c.hover))
                .child(
                    Button::new(("fold", index))
                        .small()
                        .ghost()
                        .w(px(26.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .child(if hidden { "▶" } else { "▼" }),
                        )
                        .tooltip(tr(if hidden { "展开" } else { "收起" }))
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| {
                                if !this.collapsed.remove(&id) {
                                    this.collapsed.insert(id.clone());
                                }
                                cx.notify()
                            }
                        })),
                )
                .child(
                    div()
                        .id(("folder", index))
                        .flex_1()
                        .min_w_0()
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .truncate()
                        .cursor_pointer()
                        .focusable()
                        .child(div().flex_none().w(px(52.)).child(glyph(if hidden {
                            "\u{e2c7}"
                        } else {
                            "\u{e2c8}"
                        })))
                        .child(name)
                        .draggable("folder", folder, text(&folder["parent"]), c, cx)
                        .on_key_down(
                            cx.listener(move |this, e, _, cx| {
                                this.folder_key(&shortcut_node, e, cx)
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.folder = id.clone();
                            this.command(
                                json!({"type":"catalog_detail","kind":"collections","id":id}),
                                Pending::Detail("集合设置"),
                            );
                            cx.notify();
                        }))
                        .context_menu(move |menu, w, cx| {
                            Self::catalog_menu(
                                menu,
                                w,
                                cx,
                                &view,
                                "folder",
                                text(&node["parent"]),
                                &node,
                            )
                        }),
                )
                .child(
                    div()
                        .invisible()
                        .group_hover("folder-row", |s| s.visible())
                        .child(
                            Button::new(("folder-more", index))
                                .small()
                                .ghost()
                                .tooltip(tr("更多"))
                                .child(glyph("\u{e5d3}"))
                                .dropdown_menu(move |menu, w, cx| {
                                    Self::catalog_menu(
                                        menu,
                                        w,
                                        cx,
                                        &menu_view,
                                        "folder",
                                        text(&menu_node["parent"]),
                                        &menu_node,
                                    )
                                }),
                        ),
                )
                .into_any_element();
        };
        let request = &items(&folder["requests"])[j];
        let depth = depth.min(7);
        let id = text(&request["id"]).to_owned();
        let selected = self
            .requests
            .get(self.active)
            .is_some_and(|r| r.draft["collectionEntryID"] == id);
        let label = match text(&request["kind"]) {
            "websocket" => "WS",
            "grpc" => "gRPC",
            "rawHTTP" => "RAW",
            _ => text(&request["method"]),
        };
        let request = request.clone();
        let node = request.clone();
        let parent = path.to_owned();
        let view = cx.weak_entity();
        row()
            .w_full()
            .gap_0()
            .ml(px(15. + 16. * depth.saturating_sub(1) as f32))
            .border_l_1()
            .border_color(c.line)
            .pl(px(26.))
            .child(
                div()
                    .id(SharedString::from(format!("open-{id}")))
                    .flex_1()
                    .cursor_pointer()
                    .focusable()
                    .truncate()
                    .h(px(26.))
                    .line_height(px(26.))
                    .rounded(px(6.))
                    .when(selected, |el| el.bg(c.selected))
                    .hover(move |s| s.bg(c.chrome))
                    .flex()
                    .items_center()
                    .child(div().flex_none().w(px(52.)).child(label.to_owned()))
                    .child(text(&request["name"]).to_owned())
                    .draggable("request", &request, path, c, cx)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, e: &ClickEvent, _, cx| {
                            this.collection(
                                json!({"type":"open","id":id}),
                                if e.click_count() > 1 {
                                    Pending::Open
                                } else {
                                    Pending::Preview
                                },
                            );
                            cx.notify();
                        }
                    }))
                    .context_menu(move |menu, w, cx| {
                        Self::catalog_menu(menu, w, cx, &view, "request", &parent, &node)
                    }),
            )
            .into_any_element()
    }
    pub(super) fn save(&mut self, copy: bool) {
        let active = self.current();
        let d = &active.draft;
        if d["kind"] == "protobuf" {
            self.workspace(json!({"type":"save_spec","id":d["specificationID"],"name":d["name"],"source":d["body"]}),Pending::SaveSpec(active.version));
        } else if d["collectionEntryID"].is_string() && !copy {
            self.workspace(
                json!({"type":"save_api","draft":d,"name":d["name"],"new_copy":false}),
                Pending::Saved(active.version),
            );
        } else {
            self.show(
                "保存请求",
                json!({"name":d["name"],"folder":self.folder,"new_copy":copy}),
            );
        }
    }

    fn save_entry(&mut self, kind: &str) {
        let sheet = self.data();
        self.command(json!({"type":"save_catalog_item","kind":kind,"id":sheet["entry"]["id"],"entry":sheet["entry"],"expected":sheet["expected"]}),Pending::Refresh);
    }

    pub(super) fn sheet_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let sheet = self.sheet.as_ref().unwrap();
        let title = sheet.title;
        let c = Colors::new(window);
        let mut bar = strip(c)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr(title)))
            .child(div().flex_1());
        let mut body = stack().p(px(16.));
        let entry_id = self.data()["entry"]["id"].clone();
        match title {
            "编辑环境" => {
                let global = entry_id == "global";
                if !global {
                    body = body
                        .child(self.labeled("/entry/name", "名称", window, cx))
                        .child(self.check("/entry/active", "设为当前环境", false, cx));
                }
                if entry_id.is_string() && !global {
                    body=body.child(row().child(action("复制环境",cx,|this|this.collection(json!({"type":"copy_environment","id":this.data()["entry"]["id"]}),Pending::Refresh)))
                        .child(action("导出",cx,|this|this.collection(json!({"type":"export_environment","id":this.data()["entry"]["id"]}),Pending::Ack)))
                        .child(action("删除",cx,|this|this.confirm_delete("remove_environment",this.data()["entry"]["id"].clone()))));
                }
                body = body.child(self.pairs("/entry/variables", false, window, cx));
                bar =
                    bar.child(action("保存", cx, |this| this.save_entry("environments")).primary());
            }
            "新建集合" | "集合设置" => {
                body = body.child(self.labeled("/entry/name", "名称", window, cx));
                if entry_id.is_string() {
                    body=body.child(row().flex_wrap()
                        .child(action("新建子集合",cx,|this|this.show("新建集合",json!({"entry":{"parent":this.data()["entry"]["id"],"name":""}}))))
                        .child(action("复制集合",cx,|this|this.collection(json!({"type":"duplicate_folder","id":this.data()["entry"]["id"]}),Pending::Refresh)))
                        .child(action("移动",cx,|this|this.show("移动",json!({"id":this.data()["entry"]["id"],"kind":"folder","parent":""}))))
                        .child(action("清空",cx,|this|this.confirm_delete("clear_folder",this.data()["entry"]["id"].clone())))
                        .child(action("删除",cx,|this|this.confirm_delete("remove_folder",this.data()["entry"]["id"].clone()))))
                    .child(row().child(tr("导出")).children([("recho","Recho"),("markdown","Markdown"),("postman","Postman")].map(|(format,label)|action(label,cx,move|this|{
                        this.collection(json!({"type":"export","id":this.data()["entry"]["id"],"format":format}),Pending::Ack);
                    }))))
                    .child(tr("描述")).child(self.field("/entry/settings/description","Markdown",4,window,cx))
                    .child(tr("公共参数")).child(self.field("/entry/settings/parameters","名称=值",3,window,cx))
                    .child(tr("公共请求头")).child(self.field("/entry/settings/headers","名称: 值",3,window,cx))
                    .child(tr("授权")).child(self.auth("/entry/settings/",window,cx))
                    .child(self.check("/entry/settings/scriptEnabled","启用脚本",false,cx))
                    .child(tr("请求前")).child(self.field("/entry/settings/beforeScript","JavaScript",5,window,cx))
                    .child(tr("响应后")).child(self.field("/entry/settings/afterScript","JavaScript",5,window,cx));
                } else if !text(&self.data()["entry"]["parent"]).is_empty() {
                    body = body.child(text(&self.data()["entry"]["parent"]).to_owned());
                }
                bar =
                    bar.child(action("保存", cx, |this| this.save_entry("collections")).primary());
            }
            "移动" => {
                body = body.child(self.folder_buttons("parent", c, cx));
                bar = bar.child(
                    action("移动", cx, |this| {
                        let source = this.data().clone();
                        this.move_item(
                            text(&source["kind"]),
                            text(&source["id"]),
                            text(&source["parent"]),
                            None,
                            false,
                        );
                    })
                    .primary(),
                );
            }
            "管理请求" => {
                body=body.child(self.labeled("name","名称",window,cx))
                    .child(row().child(action("重命名",cx,|this|this.collection(json!({"type":"rename","id":this.data()["id"],"name":this.data()["name"]}),Pending::Refresh)))
                    .child(action("移动",cx,|this|this.show("移动",json!({"id":this.data()["id"],"kind":"request","parent":this.folder}))))
                    .child(action("删除",cx,|this|this.confirm_delete("remove_request",this.data()["id"].clone()))));
            }
            "确认操作" => {
                body = body.child(tr("此操作无法撤销。"));
                bar = bar.child(
                    action("确定", cx, |this| {
                        this.collection(this.data().clone(), Pending::Refresh)
                    })
                    .primary(),
                );
            }
            "保存请求" => {
                body = body
                    .child(self.labeled("name", "名称", window, cx))
                    .child(tr("选择集合"))
                    .child(self.folder_buttons("folder", c, cx));
                if items(&self.catalog["folders"]).is_empty() {
                    body = body.child(tr("请先新建集合"));
                }
                bar=bar.child(action("保存",cx,|this|{
                    this.workspace(json!({"type":"save_api","draft":this.current().draft,"name":this.data()["name"],"folder":this.data()["folder"],"new_copy":this.data()["new_copy"]}),Pending::Saved(this.current().version));
                }).primary());
            }
            "导入集合" => {
                body = body
                    .child(action("选择文件", cx, |this| {
                        this.collection(json!({"type":"import"}), Pending::Refresh)
                    }))
                    .child(self.field("source", "粘贴集合内容", 14, window, cx));
                bar = bar.child(
                    action("导入", cx, |this| {
                        this.collection(
                            json!({"type":"import","text":this.data()["source"]}),
                            Pending::Refresh,
                        )
                    })
                    .primary(),
                );
            }
            "导入请求" => {
                body = body
                    .child(self.choices(
                        "format",
                        &[
                            ("curl", "cURL"),
                            ("raw", "HTTP 报文"),
                            ("json", "Recho JSON"),
                        ],
                        c,
                        cx,
                    ))
                    .child(self.field("source", "粘贴请求内容", 12, window, cx));
                if self.data()["format"] == "raw" {
                    body = body.child(self.labeled("url", "服务器地址", window, cx));
                }
                bar=bar.child(action("导入",cx,|this|{
                    let mut cmd=json!({"type":"parse_request","text":this.data()["source"],"format":this.data()["format"],"url":this.data()["url"]});
                    if this.data()["folder"].is_string()&&cmd["format"]!="json"{
                        cmd["type"]=json!("import_request");cmd["id"]=this.data()["folder"].clone();this.collection(cmd,Pending::Open);
                    }else{this.workspace(cmd,Pending::Import);}
                }).primary());
            }
            "删除请求记录" => {
                body = body.child(tr("删除这次发送的请求记录？"));
                bar = bar.child(
                    action("删除", cx, |this| {
                        if let Some(index) = this
                            .current()
                            .history
                            .iter()
                            .position(|i| i == &this.data()["record"])
                        {
                            this.edit().history.remove(index);
                        }
                        this.dismiss();
                    })
                    .primary(),
                );
            }
            "清除请求内容" => {
                body = body.child(tr("清除 URL、参数、请求头、请求体和授权？"));
                bar = bar.child(
                    button("clear-request", "清除", cx, |this, _, cx| {
                        this.dismiss();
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
                    })
                    .primary(),
                );
            }
            "关闭请求" => {
                body = body.child(tr("放弃未保存的修改？"));
                bar = bar.child(action("放弃修改", cx, Self::close));
            }
            "请求变量" => {
                for (key, label) in [
                    ("resolved", "已解析"),
                    ("dynamic", "动态变量"),
                    ("missing", "缺失变量"),
                    ("unknown", "未知变量"),
                    ("temporary", "临时变量"),
                    ("builtins", "内置变量"),
                ] {
                    body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(tr(label)));
                    for item in items(&self.data()[key]) {
                        let name = text(item);
                        let source = text(&self.data()["sources"][name]);
                        body =
                            body.child(div().font_family(CODE).child(format!("{name}   {source}")));
                    }
                }
            }
            "预览 Markdown" => {
                body = body.child(
                    gpui_kit::component::text::TextView::markdown(
                        "api-description",
                        text(self.data()).to_owned(),
                    )
                    .image_source(|_| {
                        ImageSource::Resource(Resource::Embedded("icons/file.svg".into()))
                    })
                    .selectable(true),
                );
            }
            "脚本模板" => {
                let field = text(&self.data()["field"]).to_owned();
                let python = field == "pythonScript";
                let phase = if field == "afterScript" {
                    "resScript://"
                } else {
                    "reqScript://"
                };
                let language = if python { "python" } else { "javascript" };
                let default=match field.as_str(){
                    "pythonScript"=>text(&self.client.draft("http")["pythonScript"]).to_owned(),
                    "beforeScript"=>"console.log(request.method, request.url);\n// request.headers['x-example'] = 'Recho';\n".into(),
                    _=>"test('响应成功', () => assert(response.status >= 200 && response.status < 300));\n".into(),
                };
                let minimal = match field.as_str() {
                    "pythonScript" => {
                        "def onRequest(context, request):\n    return request\n\ndef onResponse(context, response):\n    return response\n"
                    }
                    "beforeScript" => "// 在发送请求前执行。\n",
                    _ => "// 在接收响应后执行。\n",
                };
                let mut choices = vec![
                    (tr("默认模板").to_owned(), default),
                    (tr("极简模板").to_owned(), minimal.to_owned()),
                ];
                if let Some(rules) = &self.rules {
                    for entry in items(&rules.read(cx).templates()["entries"]) {
                        let content = &entry["content"];
                        if content["kind"] != language
                            || (!python && !text(&content["line"]).contains(phase))
                        {
                            continue;
                        }
                        let name = [text(&entry["group"]), text(&entry["name"])]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" / ");
                        choices.push((name, text(&content["text"]).to_owned()));
                    }
                }
                for (index, (name, source)) in choices.into_iter().enumerate() {
                    let field = field.clone();
                    body = body.child(
                        row().child(
                            Button::new(("apply-template", index))
                                .small()
                                .label(name)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dismiss();
                                    this.set(&field, json!(source), cx);
                                })),
                        ),
                    );
                }
                bar = bar.child(button("templates", "模板仓库", cx, |_, _, cx| {
                    cx.emit(Navigate("templates", Value::Null))
                }));
            }
            "保存为模板" => {
                body = body.child(self.labeled("name", "模板名称", window, cx));
                bar = bar.child(
                    button("add-template", "保存", cx, |this, _, cx| {
                        let Some(rules) = this.rules.as_ref() else {
                            return;
                        };
                        let field = text(&this.data()["field"]);
                        let name = text(&this.data()["name"]).trim();
                        let key = name.replace(['{', '}'], "-");
                        let op = if field == "afterScript" {
                            "resScript"
                        } else {
                            "reqScript"
                        };
                        let entry = json!({
                            "id":uuid::Uuid::new_v4().to_string(),"name":name,"group":"",
                            "content":{"kind":if field=="pythonScript"{"python"}else{"javascript"},
                                "text":this.current().draft[field],"script_name":key,
                                "line":format!("example.com {op}://{{{key}}}")}
                        });
                        match rules.update(cx, |rules, cx| rules.add_template(entry, cx)) {
                            Ok(id) => {
                                this.pending.insert(id, (this.id(), Pending::SaveTemplate));
                            }
                            Err(msg) => this.status(msg, true),
                        }
                    })
                    .primary()
                    .disabled(
                        self.rules.is_none()
                            || self
                                .pending
                                .values()
                                .any(|(_, op)| matches!(op, Pending::SaveTemplate)),
                    ),
                );
            }
            "导入分享脚本" => {
                body = body
                    .child(self.field("source", "分享内容", 12, window, cx))
                    .child(
                        div()
                            .font_family(CODE)
                            .child(text(&self.data()["preview"]["summary"]).to_owned()),
                    );
                bar = bar
                    .child(action("预览",cx,|this| {
                        let source=text(&this.data()["source"]).to_owned();
                        this.workspace(json!({"type":"preview_script","text":source,"target":this.current().draft["name"]}),
                            Pending::PreviewScript(source));
                    }))
                    .child(button("script-import","导入脚本",cx,|this,_,cx|{
                        let Some(fields)=this.data()["preview"]["fields"].as_object().cloned() else{return;};
                        this.dismiss();
                        this.edit().draft.as_object_mut().unwrap().extend(fields);
                        this.changed(cx);
                    }).disabled(!self.data()["preview"]["fields"].is_object()).primary());
            }
            "生成代码" => {
                body=body.children(items(self.data().get("formats").unwrap_or(&Value::Null)).iter().enumerate().map(|(index,format)|{
                    let code=format[0].clone();
                    row().child(Button::new(("format",index)).small().ghost().label(text(&format[1]).to_owned()).on_click(cx.listener(move|this,_,_,_|{
                        this.workspace(json!({"type":"request_code","draft":this.current().draft,"format":code}),Pending::Code);
                    })))
                }));
            }
            "复制模板" => {
                body = body.child(format!(
                    "{}  {}",
                    tr("缺失变量"),
                    items(&self.data()["missing"])
                        .iter()
                        .map(text)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                bar = bar.child(
                    button("copy-template", "复制模板", cx, |this, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            text(&this.data()["command"]).to_owned(),
                        ));
                        this.dismiss();
                    })
                    .primary(),
                );
            }
            "代码预览" => {
                bar=bar.child(action("复制",cx,|this|this.workspace(json!({"type":"copy_request_code","generation":this.data()["generation"]}),Pending::Ack)))
                    .child(action("保存",cx,|this|this.workspace(json!({"type":"save_request_code","generation":this.data()["generation"]}),Pending::Ack)));
                body = body.child(
                    div()
                        .font_family(CODE)
                        .child(text(&self.data()["text"]).to_owned()),
                );
            }
            "Cookie" => {
                body = body.child(text(&self.data()["origin"]).to_owned());
                let cookies = items(&self.data()["cookies"]);
                if cookies.is_empty() {
                    body = body.child(tr("暂无 Cookie"));
                } else {
                    body = body.child(
                        row().children(
                            ["名称", "值", "域名", "路径", "属性"]
                                .map(|label| div().flex_1().child(tr(label))),
                        ),
                    );
                    for (index, cookie) in cookies.iter().enumerate() {
                        let key = format!("show-{index}");
                        let prop = [("secure", "Secure"), ("httpOnly", "HttpOnly")]
                            .into_iter()
                            .filter(|(name, _)| cookie[*name] == true)
                            .map(|(_, label)| label)
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let cell = |value: &str| div().flex_1().min_w_0().child(value.to_owned());
                        let visible = self.data()[&key] == true;
                        body = body.child(
                            row()
                                .child(cell(text(&cookie["name"])))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(button(
                                            ("view-cookie", index),
                                            if visible { "隐藏" } else { "查看值" },
                                            cx,
                                            move |this, _, cx| this.set(&key, json!(!visible), cx),
                                        ))
                                        .when(visible, |el| {
                                            el.child(text(&cookie["value"]).to_owned())
                                        }),
                                )
                                .child(cell(text(&cookie["domain"])))
                                .child(cell(text(&cookie["path"])))
                                .child(cell(&prop)),
                        );
                    }
                }
                bar = bar
                    .child(action("刷新", cx, |this| {
                        this.workspace(
                            json!({"type":"cookie_jar","url":this.current().draft["url"]}),
                            Pending::Cookies,
                        )
                    }))
                    .child(
                        action("清空此源 Cookie", cx, |this| {
                            this.workspace(
                        json!({"type":"cookie_jar","url":this.data()["origin"],"clear":true}),
                        Pending::Cookies,
                    )
                        })
                        .disabled(cookies.is_empty()),
                    );
            }
            _ => {}
        }
        column()
            .child(bar.child(action("返回", cx, Self::dismiss).ghost()))
            .child(
                div()
                    .id("request-sheet")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
    }
    pub(super) fn confirm_delete(&mut self, action: &str, id: Value) {
        self.show("确认操作", json!({"type":action,"id":id}));
    }
}
