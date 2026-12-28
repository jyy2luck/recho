use super::drag::{DragItem, DragRow};
use super::*;
use crate::glyph;
use gpui_kit::component::WindowExt;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu};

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
                            .px(px(4.))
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
                                    .size(px(26.))
                                    .ghost()
                                    .tooltip(tr("新建集合"))
                                    .child(glyph("\u{e2cc}"))
                                    .on_click(cx.listener(|v, _, w, cx| {
                                        v.edit_name(
                                            "新建集合",
                                            "",
                                            json!({"type":"create_folder","parent":""}),
                                            w,
                                            cx,
                                        )
                                    })),
                            )
                            .child(
                                Button::new("import-collection")
                                    .small()
                                    .size(px(26.))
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
                                    .size(px(26.))
                                    .ghost()
                                    .tooltip(tr("更多集合操作"))
                                    .child(glyph("\u{e5d3}"))
                                    .dropdown_menu(move |mut menu, _, _| {
                                        menu = menu.min_w(px(180.));
                                        for label in [
                                            "集合总览",
                                            "从剪贴板导入",
                                            "导入工作区…",
                                            "导出工作区…",
                                        ] {
                                            let view = weak.clone();
                                            menu = menu.item(
                                                crate::menu_item(tr(label), false, None).on_click(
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
                                                ),
                                            );
                                        }
                                        menu
                                    }),
                            ),
                    )
                    .child(
                        div().my(px(8.)).child(
                            Input::new(&self.catalog_search)
                                .small()
                                .min_h(px(29.))
                                .bg(c.surface)
                                .cleanable(true),
                        ),
                    );
                let q = self.catalog_search.read(cx).value().trim().to_lowercase();
                let matches = |r: &Value| {
                    ["name", "method", "url"]
                        .iter()
                        .any(|&key| text(&r[key]).to_lowercase().contains(&q))
                };
                let matching = items(&self.catalog["folders"])
                    .iter()
                    .filter(|f| {
                        text(&f["id"]).to_lowercase().contains(&q)
                            || items(&f["requests"]).iter().any(matches)
                    })
                    .map(|f| text(&f["id"]))
                    .collect::<Vec<_>>();
                if matching.is_empty() {
                    list = list.child(div().px(px(8.)).py(px(4.)).text_color(c.muted).child(tr(
                        if q.is_empty() {
                            "暂无集合"
                        } else {
                            "没有匹配的集合或请求"
                        },
                    )));
                    if !q.is_empty() {
                        list =
                            list.child(button("clear-search", "清除搜索", cx, |v, w, cx| {
                                v.catalog_search.update(cx, |s, cx| {
                                    s.set_value("", w, cx);
                                    s.focus(w, cx);
                                });
                            }));
                    }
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
                        if !path.to_lowercase().contains(&q) && !matches(request) {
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
                        .px(px(4.))
                        .mb(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr("环境变量")),
                        )
                        .child(
                            Button::new("add-env")
                                .small()
                                .size(px(26.))
                                .ghost()
                                .tooltip(tr("新建环境"))
                                .child(glyph("\u{e145}"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.show(
                                        "编辑环境",
                                        json!({"entry":{"name":"","variables":[{"enabled":true,"name":"","value":""}],"active":false}}),
                                    );
                                    cx.notify()
                                })),
                        ),
                );
                for (index, env) in items(&self.catalog["environments"]).iter().enumerate() {
                    let id = text(&env["id"]).to_owned();
                    let selected = self.catalog["active"] == id;
                    let open = self.sheet.as_ref().is_some_and(|sheet| {
                        sheet.title == "编辑环境" && sheet.value["entry"]["id"] == id
                    });
                    let global = id == "global";
                    let node = env.clone();
                    let view = cx.weak_entity();
                    list = list.child(
                        row().id(("env-row",index)).pr(px(6.)).gap(px(3.))
                          .when(open,|el|el.bg(c.selected))
                          .child(div().id(("env",index)).flex_1().h(px(30.)).px(px(8.)).truncate().cursor_pointer().focusable()
                            .flex().items_center().gap(px(6.)).rounded(px(5.)).border_1().border_color(transparent_black())
                            .child(glyph(if global{"\u{e80b}"}else{"\u{e1db}"})).child(text(&env["name"]).to_owned())
                            .hover(move|s|s.bg(c.hover).border_color(c.focus))
                            .focus_visible(move|s|s.border_color(c.focus))
                            .draggable("environment",env,"",c,cx)
                            .on_click(cx.listener({let id=id.clone();move|this,_,_,cx|{
                                this.command(json!({"type":"catalog_detail","kind":"environments","id":id}),Pending::Detail("编辑环境"));cx.notify();
                            }})))
                          .when(global,|el|el.child(glyph("\u{e897}")))
                          .when(!global, |el| el.child(Checkbox::new(("activate-env",index))
                            .checked(selected)
                            .accessibility_label(format!("{}{}",tr("激活 "),text(&env["name"])))
                            .on_click(cx.listener(move|this,on:&bool,_,_|{
                                this.collection(json!({"type":"select_environment","id":on.then_some(&id)}),Pending::Refresh);
                            }))))
                          .context_menu(move|menu,w,cx|Self::catalog_menu(menu,w,cx,&view,"environment","",&node)));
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
            let q = self.catalog_search.read(cx).value();
            let q = q.trim();
            let hidden = q.is_empty() && self.collapsed.contains(path);
            let folders = items(&self.catalog["folders"]);
            let count = folders
                .iter()
                .filter(|f| drag::inside(text(&f["id"]), path))
                .map(|f| items(&f["requests"]).len())
                .sum::<usize>();
            let expandable = count > 0 || folders.iter().any(|f| f["parent"] == path);
            let id = path.to_owned();
            let node = folder.clone();
            let view = cx.weak_entity();
            let shortcut_node = node.clone();
            let menu_node = node.clone();
            let menu_view = view.clone();
            return row()
                .w_full()
                .id(("collection-row", index))
                .when(
                    self.sheet
                        .as_ref()
                        .is_some_and(|s| s.title == "集合设置" && s.value["entry"]["id"] == path),
                    |el| el.bg(c.selected).rounded(px(6.)),
                )
                .group("folder-row")
                .gap_0()
                .pl(px(16. * depth as f32))
                .child(
                    Button::new(("fold", index))
                        .small()
                        .ghost()
                        .size(px(26.))
                        .disabled(!expandable || !q.is_empty())
                        .when(expandable, |b| {
                            b.child(div().text_size(px(10.)).child(if hidden {
                                "▶"
                            } else {
                                "▼"
                            }))
                            .tooltip(tr(if hidden {
                                "展开"
                            } else {
                                "折叠"
                            }))
                        })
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
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .px(px(6.))
                        .gap(px(6.))
                        .cursor_pointer()
                        .focusable()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(transparent_black())
                        .hover(move |s| s.bg(c.hover).border_color(c.focus))
                        .child(div().flex_none().w(px(52.)).child(glyph(
                            if hidden || !expandable {
                                "\u{e2c7}"
                            } else {
                                "\u{e2c8}"
                            },
                        )))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(text(&folder["name"]).to_owned()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(c.muted)
                                .child(format!("({count})")),
                        )
                        .draggable("folder", folder, text(&folder["parent"]), c, cx)
                        .on_key_down(cx.listener(move |this, e, w, cx| {
                            this.folder_key(&shortcut_node, e, w, cx)
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.folder = id.clone();
                            this.command(
                                json!({"type":"catalog_detail","kind":"collections","id":id}),
                                Pending::Detail("集合设置"),
                            );
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .invisible()
                        .group_hover("folder-row", |s| s.visible())
                        .child(
                            Button::new(("folder-more", index))
                                .small()
                                .size(px(26.))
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
                .context_menu(move |menu, w, cx| {
                    Self::catalog_menu(menu, w, cx, &view, "folder", text(&node["parent"]), &node)
                })
                .into_any_element();
        };
        let request = &items(&folder["requests"])[j];
        let depth = depth.saturating_sub(1).min(6);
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
        let menu_node = node.clone();
        let menu_view = view.clone();
        let menu_parent = parent.clone();
        let title = request["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| request["url"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or(tr("未命名"))
            .to_owned();
        row()
            .w_full()
            .id(SharedString::from(format!("request-row-{id}")))
            .group("request-row")
            .when(selected, |el| el.bg(c.selected))
            .gap_0()
            .ml(px(15. + 16. * depth as f32))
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
                    .px(px(6.))
                    .gap(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .hover(move |s| s.bg(c.hover).border_color(c.focus))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .w(px(52.))
                            .truncate()
                            .font_family(CODE)
                            .text_size(px(12.))
                            .text_color(c.muted)
                            .child(label.to_owned()),
                    )
                    .child(div().truncate().child(title))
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
                    })),
            )
            .child(
                div()
                    .invisible()
                    .group_hover("request-row", |s| s.visible())
                    .child(
                        Button::new(SharedString::from(format!("request-more-{id}")))
                            .small()
                            .size(px(26.))
                            .ghost()
                            .tooltip(tr("更多"))
                            .child(glyph("\u{e5d3}"))
                            .dropdown_menu(move |menu, w, cx| {
                                Self::catalog_menu(
                                    menu,
                                    w,
                                    cx,
                                    &menu_view,
                                    "request",
                                    &menu_parent,
                                    &menu_node,
                                )
                            }),
                    ),
            )
            .context_menu(move |menu, w, cx| {
                Self::catalog_menu(menu, w, cx, &view, "request", &parent, &node)
            })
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

    pub(super) fn save_entry(&mut self, kind: &str) {
        let sheet = self.data();
        let mut entry = sheet["entry"].clone();
        if let Some(rows) = entry.get_mut("variables").and_then(Value::as_array_mut) {
            rows.retain(|r| {
                r["id"].is_string() || !text(&r["name"]).is_empty() || !text(&r["value"]).is_empty()
            });
        }
        let Some(tab) = self.sheet.as_ref().and_then(|s| s.tab) else {
            return;
        };
        self.command(json!({"type":"save_catalog_item","kind":kind,"id":entry["id"],"entry":entry,"expected":sheet["expected"]}),Pending::CatalogSaved(tab,sheet["entry"].clone()));
    }

    fn folder_editor(&mut self, c: Colors, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let dirty = self.data()["entry"] != self.data()["expected"];
        let title = text(self.get("/entry/name")).to_owned();
        let bar = strip(c)
            .border_b_0()
            .h(px(42.))
            .px(px(16.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(title),
            )
            .child(
                action("保存集合设置", cx, |v| v.save_entry("collections"))
                    .disabled(!dirty)
                    .primary()
                    .h(px(26.)),
            );
        let selected = self.data()["panel"].as_str().unwrap_or("概览");
        let tabs = strip(c)
            .h(px(29.))
            .border_b_0()
            .pt(px(3.))
            .bg(c.chrome)
            .gap(px(4.))
            .child(crate::tab_bar(
                "folder-panels",
                ["概览", "参数", "请求头", "脚本", "授权"].map(|label| {
                    tab(label, selected == label)
                        .on_click(cx.listener(move |v, _, _, cx| v.set("panel", json!(label), cx)))
                }),
            ));
        let content = match selected {
            "参数" => stack().child(tr("公共参数")).child(self.field(
                "/entry/settings/parameters",
                "名称=值",
                8,
                w,
                cx,
            )),
            "请求头" => stack().child(tr("公共请求头")).child(self.field(
                "/entry/settings/headers",
                "名称: 值",
                8,
                w,
                cx,
            )),
            "脚本" => stack()
                .child(self.check("/entry/settings/scriptEnabled", "启用脚本", false, cx))
                .child(tr("请求前"))
                .child(self.field("/entry/settings/beforeScript", "JavaScript", 8, w, cx))
                .child(tr("响应后"))
                .child(self.field("/entry/settings/afterScript", "JavaScript", 8, w, cx)),
            "授权" => self.auth("/entry/settings/", w, cx),
            _ => {
                let heading = |title| {
                    div()
                        .pb(px(8.))
                        .border_b_1()
                        .border_color(c.line)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr(title))
                };
                let mut actions = stack()
                    .gap(px(4.))
                    .w(relative(0.4))
                    .max_w(px(430.))
                    .child(heading("API 请求"));
                for (key, label, icon, desc) in [
                    ("http", "新建 HTTP", "\u{e163}", ""),
                    ("rawHTTP", "新建 HTTP 报文", "\u{e86f}", ""),
                    ("websocket", "新建 WebSocket", "\u{e157}", ""),
                    (
                        "markdown",
                        "生成 Markdown 文档",
                        "\u{e873}",
                        "集合说明与请求目录",
                    ),
                    (
                        "recho",
                        "导出 Recho 集合",
                        "\u{e2c4}",
                        "保留集合的请求与设置",
                    ),
                    (
                        "postman",
                        "导出 Postman 集合",
                        "\u{e2c4}",
                        "Postman v2.1 格式",
                    ),
                ] {
                    if key == "markdown" {
                        actions = actions.child(div().mt(px(20.)).child(heading("生成与导出")));
                    }
                    let create = desc.is_empty();
                    let note = if create {
                        let count = items(self.get("/entry/requests"))
                            .iter()
                            .filter(|r| r["kind"] == key)
                            .count();
                        format!("{count}{}", tr(" 个请求"))
                    } else {
                        tr(desc).to_owned()
                    };
                    actions = actions.child(
                        Button::new(key)
                            .w_full()
                            .h(px(48.))
                            .px(px(8.))
                            .accessibility_label(tr(label))
                            .child(glyph(icon))
                            .child(
                                stack()
                                    .flex_1()
                                    .gap_0()
                                    .child(tr(label))
                                    .child(div().text_color(c.muted).child(note)),
                            )
                            .child(glyph(if create { "\u{e145}" } else { "\u{e5c8}" }))
                            .on_click(cx.listener(move |v, _, _, _| {
                                let id = v.get("/entry/id");
                                if create {
                                    v.collection(
                                        json!({"type":"create_request","id":id,"kind":key}),
                                        Pending::Open,
                                    );
                                } else {
                                    v.collection(
                                        json!({"type":"export","id":id,"format":key}),
                                        Pending::Ack,
                                    );
                                }
                            })),
                    );
                }
                let description = stack()
                    .flex_1()
                    .gap(px(12.))
                    .child(
                        row()
                            .h(px(42.))
                            .border_b_1()
                            .border_color(c.line)
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr("集合说明")),
                            )
                            .child(button("preview-description", "预览", cx, |v, w, cx| {
                                let source = text(v.get("/entry/settings/description")).to_owned();
                                w.open_dialog(cx, move |dialog, w, cx| {
                                    crate::chrome::workspace_dialog(dialog, "集合说明", w, cx)
                                        .child(
                                            div()
                                                .p(px(16.))
                                                .id("collection-preview")
                                                .max_h(px(420.))
                                                .overflow_y_scroll()
                                                .child(
                                                    gpui_kit::component::text::TextView::markdown(
                                                        "collection-markdown",
                                                        source.clone(),
                                                    )
                                                    .image_source(|_| {
                                                        ImageSource::Resource(Resource::Embedded(
                                                            "icons/file.svg".into(),
                                                        ))
                                                    })
                                                    .selectable(true),
                                                ),
                                        )
                                });
                            })),
                    )
                    .child(self.field(
                        "/entry/settings/description",
                        "使用 Markdown 编写集合说明",
                        8,
                        w,
                        cx,
                    ));
                row()
                    .items_start()
                    .gap(px(24.))
                    .child(actions)
                    .child(description)
            }
        };
        column().child(bar).child(tabs).child(
            div()
                .id("folder-content")
                .p(px(16.))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content),
        )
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
                let blank = self
                    .get("/entry/variables")
                    .as_array()
                    .is_none_or(Vec::is_empty);
                let focus = !entry_id.is_string() && !self.fields().contains_key("/entry/name");
                let mut top = row()
                    .h(px(40.))
                    .px(px(8.))
                    .border_b_1()
                    .border_color(c.line);
                if global {
                    top = top.child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text(self.get("/entry/name")).to_owned()),
                    );
                } else {
                    top = top.child(self.field("/entry/name", "环境名称", 1, window, cx));
                    if focus && let Some(Field::Line(input)) = self.fields().get("/entry/name") {
                        input.update(cx, |s, cx| s.focus(window, cx));
                    }
                }
                let view = cx.weak_entity();
                let active = self.get("/entry/active") == true;
                let saved = entry_id.is_string();
                top=top.child(Button::new("env-save").small().size(px(26.)).ghost().tooltip(tr("保存")).accessibility_label(tr("保存")).child(glyph("\u{e161}"))
                    .on_click(cx.listener(|api,_,_,_|api.save_entry("environments"))))
                    .child(Button::new("env-more").small().size(px(26.)).ghost().tooltip(tr("更多")).accessibility_label(tr("更多")).child(glyph("\u{e5d3}"))
                        .dropdown_menu(move|mut m,_,_|{
                            for title in [if active{"取消激活"}else{"激活"},"复制","导出","删除"] {
                                if global && matches!(title,"激活"|"取消激活"|"删除"){continue;}
                                let view=view.clone();
                                m=m.item(crate::menu_item(tr(title),!saved&&!matches!(title,"激活"|"取消激活"),None).on_click(move|_,_,cx|{
                                    let _=view.update(cx,|v,cx|{
                                        let id=v.get("/entry/id").clone();
                                        match title {
                                            "复制"=>v.collection(json!({"type":"copy_environment","id":id}),Pending::Refresh),
                                            "导出"=>v.collection(json!({"type":"export_environment","id":id}),Pending::Ack),
                                            "删除"=>v.confirm_delete("remove_environment",id),
                                            _=>v.set("/entry/active",json!(!active),cx),
                                        }
                                        cx.notify();
                                    });
                                }));
                            }
                            m
                        }));
                let heading = row()
                    .h(px(40.))
                    .px(px(8.))
                    .border_b_1()
                    .border_color(c.line)
                    .child(div().flex_1().child(tr("变量")))
                    .child(
                        Button::new("variable-add")
                            .small()
                            .size(px(26.))
                            .ghost()
                            .tooltip(tr("添加变量"))
                            .accessibility_label(tr("添加变量"))
                            .child(glyph("\u{e145}"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                let mut rows = items(v.get("/entry/variables")).to_vec();
                                rows.push(json!({"enabled":true,"name":"","value":""}));
                                v.set("/entry/variables", json!(rows), cx);
                            })),
                    )
                    .child(
                        Button::new("variable-clear")
                            .small()
                            .size(px(26.))
                            .ghost()
                            .tooltip(tr("清空"))
                            .accessibility_label(tr("清空"))
                            .disabled(blank)
                            .child(glyph("\u{e872}"))
                            .on_click(cx.listener(|_, _, w, cx| {
                                let view = cx.weak_entity();
                                crate::settings::confirm(
                                    "清空",
                                    tr("此操作无法撤销。").into(),
                                    "清空",
                                    true,
                                    w,
                                    cx,
                                    move |_, cx| {
                                        let _ = view.update(cx, |v, cx| {
                                            v.fields().retain(|key, _| {
                                                !key.starts_with("/entry/variables/")
                                            });
                                            v.set("/entry/variables", json!([]), cx);
                                        });
                                    },
                                );
                            })),
                    );
                return column().p(px(12.)).child(top).child(heading).child(
                    div()
                        .id("environment-rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(self.pairs("/entry/variables", false, window, cx)),
                );
            }
            "集合设置" => return self.folder_editor(c, window, cx),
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
            "确认操作" => {
                body = body.child(tr("此操作无法撤销。"));
                bar = bar.child(
                    action("确定", cx, |this| {
                        this.collection(this.data().clone(), Pending::Refresh)
                    })
                    .danger(),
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
                    .danger(),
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
