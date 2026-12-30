use crate::{
    settings::{btn, confirm},
    *,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable, WindowExt, checkbox::Checkbox, menu::DropdownMenu};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
struct Bookmark(String, String);
impl Render for Bookmark {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(Colors::new(w).surface)
            .p(px(6.))
            .child(self.1.clone())
    }
}

enum Pending {
    Refresh,
    Action,
    Preview(String),
    Replay,
    File(bool),
}
pub struct Library {
    client: Client,
    data: Value,
    pending: BTreeMap<u64, Pending>,
    tree: Entity<TreeState>,
    collapsed: BTreeSet<String>,
    search: [Entity<InputState>; 2],
    inspectors: Vec<Entity<Inspector>>,
    headers: [bool; 2],
    section: &'static str,
    unified: bool,
    changes_only: bool,
    diff_scroll: ScrollHandle,
    change: Option<usize>,
    compare: bool,
    selected: String,
    pool_selection: String,
    preview: Value,
    second: bool,
    error: String,
    note: String,
}
impl EventEmitter<Navigate> for Library {}
fn entries(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn folder_label(folder: &str) -> &str {
    if folder == "收件箱" {
        tr("收件箱")
    } else {
        folder
    }
}

impl Library {
    pub fn new(client: Client, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = std::array::from_fn(|_| {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索名称、域名或 URL")));
            cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            input
        });
        Self {
            client,
            data: Value::Null,
            pending: BTreeMap::new(),
            tree: cx.new(|cx| TreeState::new(cx)),
            collapsed: BTreeSet::new(),
            search,
            inspectors: vec![],
            headers: [false; 2],
            section: "",
            unified: false,
            changes_only: false,
            diff_scroll: ScrollHandle::new(),
            change: None,
            compare: false,
            selected: String::new(),
            pool_selection: String::new(),
            preview: Value::Null,
            second: false,
            error: String::new(),
            note: String::new(),
        }
    }
    #[cfg(feature = "parity")]
    pub fn fixture_scroll(&self, cx: &App) -> ScrollHandle {
        self.tree
            .read(cx)
            .scroll_handle()
            .0
            .borrow()
            .base_handle
            .clone()
    }
    #[cfg(feature = "parity")]
    pub fn fixture(&mut self, compare: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.compare = compare;
        let bookmarks=(0..60).map(|i|json!({"id":i.to_string(),"name":format!("示例 {i}"),"folder":"接口/测试","method":"GET","url":"https://example.org/api"})).collect::<Vec<_>>();
        self.data = json!({"bookmarks":bookmarks,"folders":["接口","接口/测试"],"pool":[{"id":"1","name":"GET /api?first"},{"id":"2","name":"GET /api?second"}],"pair":["1","2"],"section":"","diff":{"text":"  GET /api\n- old\n+ new\n"}});
        self.selected = "1".into();
        self.pending
            .insert(0, Pending::Preview(self.selected.clone()));
        self.receive(&json!({"type":"library","request":0,"data":{"session":{"method":"GET","url":"https://example.org/api","status":200,"requestBody":"{}","responseBody":"{\"ok\": true}"}}}),w,cx);
        cx.notify();
    }
    pub fn show_compare(&mut self) {
        self.compare = true;
    }
    pub fn list(&mut self, cx: &mut Context<Self>) {
        self.action(
            json!({"type":"list","section":self.section}),
            Pending::Refresh,
            cx,
        );
    }
    fn busy(&self) -> bool {
        self.pending
            .values()
            .any(|op| matches!(op, Pending::Action | Pending::File(_) | Pending::Replay))
    }
    fn action(&mut self, action: Value, op: Pending, cx: &mut Context<Self>) {
        let request = self.client.id();
        let msg = match op {
            Pending::File(export) => {
                json!({"type":"library_file","request":request,"export":export})
            }
            _ => json!({"type":"library","request":request,"action":action}),
        };
        self.pending.insert(request, op);
        self.error.clear();
        self.client.send(msg);
        cx.notify();
    }
    fn preview(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = id.clone();
        self.preview = Value::Null;
        self.inspectors.clear();
        self.action(json!({"type":"preview","id":id}), Pending::Preview(id), cx);
    }
    pub fn receive(&mut self, msg: &Value, _: &mut Window, cx: &mut Context<Self>) {
        if msg["type"] == "library_changed" {
            if !self.data.is_null() {
                self.list(cx);
            }
            return;
        }
        if msg["type"] != "library" {
            return;
        }
        let Some(op) = msg["request"]
            .as_u64()
            .and_then(|id| self.pending.remove(&id))
        else {
            return;
        };
        cx.notify();
        if matches!(&op,Pending::Preview(id) if id!=&self.selected) {
            return;
        }
        if let Some(error) = msg["error"].as_str() {
            self.error = error.into();
            return;
        }
        let data = &msg["data"];
        match op {
            Pending::Refresh | Pending::Action => {
                self.data = data.clone();
                if data["section"] != self.section {
                    self.list(cx);
                }
                self.change = None;
                self.diff_scroll.set_offset(point(px(0.), px(0.)));
                if !entries(&data["bookmarks"])
                    .iter()
                    .any(|b| b["id"] == self.selected)
                {
                    self.selected.clear();
                    self.preview = Value::Null;
                    self.inspectors.clear();
                }
                self.second = false;
            }
            Pending::Replay => cx.emit(Navigate("replay", data.clone())),
            Pending::Preview(_) => {
                self.inspectors = ["request", "response"]
                    .into_iter()
                    .map(|stage| {
                        let session = &data["session"];
                        let bytes = session[format!("{stage}BodyBase64")]
                            .as_str()
                            .and_then(|s| STANDARD.decode(s).ok())
                            .unwrap_or_else(|| {
                                text(&session[format!("{stage}Body")]).as_bytes().to_vec()
                            });
                        let mut inspector = Inspector::default();
                        inspector.archived = true;
                        inspector.url = text(&session["url"]).into();
                        inspector.response = stage == "response";
                        inspector.load(
                            text(&session[format!("{stage}Headers")]).into(),
                            bytes.clone(),
                            String::new(),
                        );
                        let view = cx.new(|_| inspector);
                        cx.subscribe(
                            &view,
                            move |_, view, action: &crate::inspector::BodyAction, cx| {
                                if action.0 == "copy" {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        view.read(cx).body.clone(),
                                    ));
                                    view.update(cx, |i, cx| i.copied(usize::MAX, cx));
                                } else if action.0 == "hex" {
                                    view.update(cx, |i, cx| {
                                        i.hex = !i.hex;
                                        let content = if i.hex {
                                            (0..bytes.len().div_ceil(16))
                                                .map(|r| recho_desktop::hex_row(&bytes, r))
                                                .collect::<Vec<_>>()
                                                .join("\n")
                                                .into_bytes()
                                        } else {
                                            bytes.clone()
                                        };
                                        i.load(i.headers.clone(), content, String::new());
                                        cx.notify();
                                    });
                                }
                            },
                        )
                        .detach();
                        view
                    })
                    .collect();
                self.preview = json!({"partial":data["partial"],"session":{"method":data["session"]["method"],"url":data["session"]["url"],"status":data["session"]["status"]}});
            }
            Pending::File(export) if data["written"] == true => {
                self.note = tr(if export {
                    "已导出书签库"
                } else {
                    "已导入书签库"
                })
                .into();
                if !export {
                    self.selected.clear();
                    self.preview = Value::Null;
                    self.inspectors.clear();
                    self.list(cx);
                }
            }
            _ => {}
        }
    }
    fn edit(&self, item: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) {
        let id = item.and_then(|b| b["id"].as_str()).map(str::to_owned);
        let rename = item.is_some() && id.is_none();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(if id.is_some() {
                    "名称"
                } else {
                    "使用 / 建立层级"
                }))
                .default_value(
                    item.map(|b| text(&b["name"]))
                        .unwrap_or_default()
                        .to_string(),
                )
        });
        let original = item
            .map(|b| text(&b["folder"]))
            .unwrap_or_default()
            .to_owned();
        let caption = folder_label(&original).to_owned();
        let folder = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("文件夹"))
                .default_value(caption.clone())
        });
        let view = cx.weak_entity();
        window.open_dialog(cx, move |alert, w, _| {
            let c = Colors::new(w);
            let title = if rename {
                "重命名"
            } else if id.is_some() {
                "编辑书签"
            } else {
                "新建文件夹"
            };
            let body = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(tr("名称"))
                .child(Input::new(&name).bg(c.surface))
                .when(id.is_some(), |el| {
                    el.child(tr("文件夹"))
                        .child(Input::new(&folder).bg(c.surface))
                });
            let (view, name, folder, id) = (view.clone(), name.clone(), folder.clone(), id.clone());
            let (original, caption) = (original.clone(), caption.clone());
            crate::chrome::confirmation(
                alert.width(px(480.)).title(tr(title)).child(body),
                "保存",
                false,
                move |_, window, cx| {
                    let value = name.read(cx).value().to_string();
                    if value.trim().trim_matches('/').is_empty() {
                        name.update(cx, |state, cx| state.focus(window, cx));
                        return false;
                    }
                    let msg = if let Some(id) = &id {
                        let entered = folder.read(cx).value();
                        let path = if entered.as_ref() == caption {
                            original.as_str()
                        } else {
                            entered.as_ref()
                        };
                        json!({"type":"edit","id":id,"name":value,"folder":path})
                    } else {
                        if rename {
                            json!({"type":"rename_folder","name":original,"target":value})
                        } else {
                            json!({"type":"add_folder","name":value})
                        }
                    };
                    let _ = view.update(cx, |s, cx| s.action(msg, Pending::Action, cx));
                    true
                },
            )
        });
    }
    fn remove(
        &self,
        title: &'static str,
        description: String,
        action: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        confirm(
            title,
            description,
            if self.compare {
                "移出对比池"
            } else {
                "删除"
            },
            true,
            window,
            cx,
            move |_, cx| {
                let _ = view.update(cx, |s, cx| s.action(action.clone(), Pending::Action, cx));
            },
        );
    }
    fn menu(
        mut menu: PopupMenu,
        view: &WeakEntity<Self>,
        item: &Value,
        compare: bool,
        disabled: bool,
    ) -> PopupMenu {
        for (key, title) in [
            ("replay", "编辑请求"),
            ("edit", "重命名或移动"),
            ("add_to_pool", "加入对比池"),
            (
                "remove",
                if compare {
                    "移出对比池"
                } else {
                    "删除书签"
                },
            ),
        ] {
            if compare && matches!(key, "edit" | "add_to_pool") {
                continue;
            }
            let view = view.clone();
            let item = item.clone();
            if key == "remove" {
                menu = menu.separator();
            }
            menu = menu
                .min_w(px(180.))
                .item(
                    menu_item(tr(title), disabled, None).on_click(move |_, w, cx| {
                        let _ = view.update(cx, |s, cx| {
                            let msg = json!({"type":key,"id":item["id"],"compare":compare});
                            match key {
                                "edit" => s.edit(Some(&item), w, cx),
                                "remove" => {
                                    s.remove(title, text(&item["name"]).to_string(), msg, w, cx)
                                }
                                "replay" => s.action(msg, Pending::Replay, cx),
                                _ => s.action(msg, Pending::Action, cx),
                            }
                        });
                    }),
                );
        }
        menu
    }
    fn entry(&self, index: usize, item: &Value, c: Colors, cx: &Context<Self>) -> AnyElement {
        let id = text(&item["id"]).to_string();
        let name = if text(&item["name"]).is_empty() {
            id.clone()
        } else {
            text(&item["name"]).to_string()
        };
        let compare = self.compare;
        let busy = self.busy();
        let selected = if compare {
            id == self.pool_selection
        } else {
            id == self.selected
        };
        let mut row = div()
            .id(("saved-entry", index))
            .flex()
            .items_center()
            .w_full()
            .gap(px(6.))
            .px(px(8.));
        if compare {
            let id = id.clone();
            if let Some(pos) = entries(&self.data["pair"]).iter().position(|v| v == &id) {
                row = row.child(
                    div()
                        .text_color(c.key)
                        .child(if pos == 0 { "A" } else { "B" }),
                );
            }
            row = row.child(
                Checkbox::new(("pair", index))
                    .accessibility_label(format!("{} {name}", tr("对比")))
                    .checked(entries(&self.data["pair"]).iter().any(|x| x == &id))
                    .disabled(busy)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.action(json!({"type":"toggle_pair","id":id}), Pending::Action, cx);
                    })),
            );
        }
        let view = cx.weak_entity();
        let menu_item = item.clone();
        let dropdown = view.clone();
        let data = item.clone();
        row.when(!compare, |row| {
            row.on_drag(Bookmark(id.clone(), name.clone()), |v, _, _, cx| {
                cx.new(|_| v.clone())
            })
        })
        .child(
            list_item(("saved-name", index))
                .flex_1()
                .min_w_0()
                .selected(selected)
                .accessibility_label(name.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(px(6.))
                        .when(!compare, |el| {
                            el.child(
                                div()
                                    .text_color(c.muted)
                                    .child(text(&item["method"]).to_owned()),
                            )
                        })
                        .child(SidebarLabel(name)),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    if compare {
                        s.pool_selection = id.clone();
                        cx.notify();
                    } else {
                        s.preview(id.clone(), cx);
                    }
                })),
        )
        .child(
            row_button(("saved-actions", index), "\u{e5d3}", tr("操作").into())
                .dropdown_menu(move |menu, _, _| Self::menu(menu, &dropdown, &data, compare, busy)),
        )
        .context_menu(move |menu, _, _| Self::menu(menu, &view, &menu_item, compare, busy))
        .into_any_element()
    }
    fn bookmarks(
        &self,
        items: Vec<&Value>,
        unfiltered: bool,
        c: Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut grouped: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for item in items {
            grouped.entry(text(&item["folder"])).or_default().push(item);
        }
        let mut paths = BTreeSet::new();
        for path in entries(&self.data["folders"])
            .iter()
            .filter(|_| unfiltered)
            .map(text)
            .chain(grouped.keys().copied())
        {
            let mut p = path;
            while !p.is_empty() {
                paths.insert(p);
                p = p.rsplit_once('/').map_or("", |v| v.0);
            }
        }
        let mut paths = paths.into_iter().collect::<Vec<_>>();
        paths.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        let mut rows = vec![];
        let mut data = vec![];
        let mut selected = vec![];
        for path in std::iter::once("").chain(paths) {
            let depth = if path.is_empty() {
                0
            } else {
                path.split('/').count()
            };
            if !path.is_empty() {
                if unfiltered
                    && self.collapsed.iter().any(|p| {
                        path.strip_prefix(p)
                            .is_some_and(|rest| rest.starts_with('/'))
                    })
                {
                    continue;
                }
                let expanded = !unfiltered || !self.collapsed.contains(path);
                rows.push((
                    depth - 1,
                    TreeItem::new(format!("folder:{path}"), path.to_owned())
                        .folder(true)
                        .expanded(expanded),
                ));
                data.push(json!({"path":path,"expanded":expanded}));
                if !expanded {
                    continue;
                }
            }
            for item in grouped.remove(path).unwrap_or_default() {
                if item["id"] == self.selected {
                    selected.push(rows.len());
                }
                rows.push((
                    depth,
                    TreeItem::new(text(&item["id"]).to_owned(), text(&item["name"]).to_owned()),
                ));
                data.push(item.clone());
            }
        }
        let view = cx.weak_entity();
        directory(&self.tree, rows, selected, cx, move |i, depth, cx| {
            let node = &data[i];
            let inner = if let Some(path) = node["path"].as_str() {
                let open = node["expanded"] == true;
                let toggle = path.to_owned();
                let target = toggle.clone();
                let menu_path = toggle.clone();
                let menu_view = view.clone();
                let click = view.clone();
                let drop_view = view.clone();
                div()
                    .id(("bookmark-folder", i))
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .hover(move |s| s.bg(c.hover))
                    .child(disclosure_icon(open))
                    .child(folder_icon(open))
                    .child(SidebarLabel(
                        folder_label(path.rsplit('/').next().unwrap()).to_owned(),
                    ))
                    .on_click(move |_, _, cx| {
                        let _ = click.update(cx, |s, cx| {
                            if !s.collapsed.remove(&toggle) {
                                s.collapsed.insert(toggle.clone());
                            }
                            cx.notify()
                        });
                    })
                    .drag_over::<Bookmark>(move |el, _, _, _| el.bg(c.selected))
                    .on_drop(move |b: &Bookmark, _, cx| {
                        let _ = drop_view.update(cx, |s, cx| {
                            s.action(
                                json!({"type":"edit","id":b.0,"name":b.1,"folder":target}),
                                Pending::Action,
                                cx,
                            )
                        });
                    })
                    .context_menu(move |mut menu, _, _| {
                        for label in ["重命名", "删除文件夹"] {
                            let path = menu_path.clone();
                            let view = menu_view.clone();
                            menu = menu.item(menu_item(tr(label), false, None).on_click(
                                move |_, w, cx| {
                                    let _ = view.update(cx, |s, cx| {
                                        if label == "重命名" {
                                            s.edit(
                                                Some(&json!({"name":path,"folder":path})),
                                                w,
                                                cx,
                                            );
                                        } else {
                                            s.remove(
                                                label,
                                                tr("删除「{0}」和其中的书签？")
                                                    .replace("{0}", &path),
                                                json!({"type":"remove_folder","name":path}),
                                                w,
                                                cx,
                                            );
                                        }
                                    });
                                },
                            ));
                        }
                        menu
                    })
                    .into_any_element()
            } else {
                view.update(cx, |s, cx| s.entry(i, node, c, cx)).unwrap()
            };
            div()
                .size_full()
                .pl(px(6. + depth as f32 * 16.))
                .pr(px(12.))
                .child(inner)
                .into_any_element()
        })
        .into_any_element()
    }
    fn comparison(&self, mut pane: Div, c: Colors, cx: &Context<Self>) -> Div {
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .p(px(5.))
            .gap(px(5.));
        for (key, title) in [
            ("", "原始"),
            ("request", "请求"),
            ("response", "响应"),
            ("headers", "头部信息"),
            ("body", "正文"),
            ("json", "JSON"),
        ] {
            bar = bar.child(
                btn(title)
                    .when(key != self.section, |b| b.ghost())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.section = key;
                        s.list(cx)
                    })),
            );
        }
        bar = bar
            .child(div().flex_1())
            .child(
                btn("交换")
                    .disabled(self.busy())
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.action(json!({"type":"swap_pair"}), Pending::Action, cx)
                    })),
            );
        pane = pane.child(bar);
        let mut pair = strip(c).gap(px(8.));
        for (id, label) in entries(&self.data["pair"]).iter().zip(["A", "B"]) {
            let name = entries(&self.data["pool"])
                .iter()
                .find(|b| &b["id"] == id)
                .map(|b| text(&b["name"]))
                .unwrap_or_default();
            pair = pair.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{label}  {name}")),
            );
        }
        pane.child(pair)
    }

    fn detail(&self, c: Colors, cx: &Context<Self>) -> Div {
        let mut pane = column();
        let out = if self.compare {
            &self.data["diff"]
        } else {
            &self.preview
        };
        if !self.compare
            && let Some(item) = entries(&self.data["bookmarks"])
                .iter()
                .find(|i| i["id"] == self.selected)
        {
            pane = pane.child(
                strip(c)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(text(&item["name"]).to_string()),
                    )
                    .child(btn("编辑请求").disabled(self.busy()).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.action(
                                json!({"type":"replay","id":s.selected,"compare":false}),
                                Pending::Replay,
                                cx,
                            );
                        },
                    ))),
            );
        }
        if out.is_null() {
            let hint = if self.compare {
                "选择两条记录逐行对比。"
            } else if self.selected.is_empty() {
                "选择书签查看已保存的请求和响应。"
            } else if self.error.is_empty() {
                "正在读取…"
            } else {
                "读取失败"
            };
            return pane
                .items_center()
                .justify_center()
                .text_color(c.muted)
                .child(tr(hint));
        }
        if out["partial"] == true {
            pane = pane.child(
                strip(c)
                    .text_color(c.warning)
                    .child(tr("包含不完整正文，仅显示已保存内容。")),
            );
        }
        if !self.compare {
            let mut split = component::resizable::v_resizable("bookmark-preview");
            for (i, view) in self.inspectors.iter().enumerate() {
                let headers = self.headers[i];
                let session = &out["session"];
                let title = if i == 0 {
                    format!("{} {}", text(&session["method"]), text(&session["url"]))
                } else {
                    format!("{} {}", tr("响应"), session["status"])
                };
                let head = strip(c)
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(crate::tab_bar(
                        if i == 0 {
                            "saved-request"
                        } else {
                            "saved-response"
                        },
                        [(true, "头部信息"), (false, "正文")].map(|(flag, title)| {
                            tab(title, headers == flag).on_click(cx.listener(move |s, _, _, cx| {
                                s.headers[i] = flag;
                                cx.notify()
                            }))
                        }),
                    ));
                split = split.child(resizable_panel().size_range(px(72.)..Pixels::MAX).child(
                    column().child(head).child(if headers {
                        div()
                            .id(("saved-headers", i))
                            .flex_1()
                            .min_h_0()
                            .p(px(8.))
                            .font_family(CODE)
                            .child(view.read(cx).headers.clone())
                            .overflow_scrollbar()
                            .id(("headers-scroll", i))
                            .into_any_element()
                    } else {
                        view.clone().into_any_element()
                    }),
                ));
            }
            return pane.child(div().flex_1().min_h_0().child(split));
        }
        pane = self.comparison(pane, c, cx);
        let highlight = out["text"].is_string();
        let value = if self.compare && !highlight {
            pane = pane
                .child(strip(c).child(tr("报文超过逐行对比上限，可分别查看两份报文。")))
                .child(strip(c).child(crate::tab_bar(
                    "compare-tabs",
                    [(false, "第一份报文"), (true, "第二份报文")].map(|(second, name)| {
                        tab(name, second == self.second).on_click(cx.listener(
                            move |s, _, _, cx| {
                                s.second = second;
                                cx.notify();
                            },
                        ))
                    }),
                )));
            text(&out[if self.second { "after" } else { "before" }])
        } else {
            text(&out["text"])
        };
        if !highlight {
            return pane.child(
                div()
                    .id("saved-body")
                    .flex_1()
                    .min_h_0()
                    .font_family(CODE)
                    .p(px(10.))
                    .child(value.to_owned())
                    .overflow_scrollbar(),
            );
        }
        let mut rows = diff_rows(value, self.unified);
        if self.changes_only {
            rows.retain(|row| row.2);
        }
        let changes: Vec<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.2.then_some(i))
            .collect();
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .p(px(5.))
            .child(
                btn(if self.unified {
                    "并排"
                } else {
                    "统一视图"
                })
                .on_click(cx.listener(|s, _, _, cx| {
                    s.unified = !s.unified;
                    s.change = None;
                    cx.notify()
                })),
            )
            .child(
                Checkbox::new("changes-only")
                    .label(tr("仅显示差异"))
                    .checked(self.changes_only)
                    .on_click(cx.listener(|s, v: &bool, _, cx| {
                        s.changes_only = *v;
                        s.change = None;
                        s.diff_scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify()
                    })),
            );
        for (prev, label) in [(true, "上一处"), (false, "下一处")] {
            let n = changes.len();
            let next = if n == 0 {
                0
            } else if prev {
                (self.change.unwrap_or(0) + n - 1) % n
            } else {
                self.change.map_or(0, |i| (i + 1) % n)
            };
            let index = changes.get(next).copied().unwrap_or_default();
            actions = actions.child(btn(label).disabled(n == 0).on_click(cx.listener(
                move |s, _, _, cx| {
                    s.change = Some(next);
                    s.diff_scroll.scroll_to_top_of_item(index);
                    cx.notify()
                },
            )));
        }
        pane = pane.child(actions);
        if changes.is_empty() {
            pane = pane.child(strip(c).child(tr("没有差异")));
        }
        let current = self.change.and_then(|i| changes.get(i).copied());
        let mut content = div()
            .id("saved-diff")
            .flex_1()
            .min_h_0()
            .font_family(CODE)
            .track_scroll(&self.diff_scroll)
            .overflow_y_scroll();
        for (i, (a, b, changed)) in rows.into_iter().enumerate() {
            let cell = |line: &str, color| {
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .when(changed, |el| el.text_color(color))
                    .child(line.to_owned())
            };
            content = content.child(
                div()
                    .flex()
                    .min_h(crate::content_font() + px(8.))
                    .when(current == Some(i), |el| el.bg(c.selected))
                    .child(cell(
                        a,
                        if self.unified && a.starts_with('+') {
                            c.ok
                        } else {
                            c.bad
                        },
                    ))
                    .when(!self.unified, |el| {
                        el.child(cell(b, c.ok).border_l_1().border_color(c.line))
                    }),
            );
        }
        pane.child(content.vertical_scrollbar(&self.diff_scroll))
    }
}

fn diff_rows(diff: &str, unified: bool) -> Vec<(&str, &str, bool)> {
    let mut result = vec![];
    let mut lines = diff.lines().peekable();
    while let Some(line) = lines.next() {
        if unified {
            result.push((line, "", !line.starts_with("  ")));
            continue;
        }
        if let Some(same) = line.strip_prefix("  ") {
            result.push((same, same, false));
            continue;
        }
        let start = result.len();
        if let Some(old) = line.strip_prefix("- ") {
            result.push((old, "", true));
            while let Some(old) = lines.next_if(|l| l.starts_with("- ")) {
                result.push((&old[2..], "", true));
            }
        } else {
            result.push(("", line.strip_prefix("+ ").unwrap_or(line), true));
            continue;
        }
        let mut i = start;
        while let Some(new) = lines.next_if(|l| l.starts_with("+ ")) {
            if i < result.len() {
                result[i].1 = &new[2..];
            } else {
                result.push(("", &new[2..], true));
            }
            i += 1;
        }
    }
    result
}
impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);
        let busy = self.busy();
        let search = &self.search[self.compare as usize];
        let query = search.read(cx).value().trim().to_lowercase();
        let records = entries(&self.data[if self.compare { "pool" } else { "bookmarks" }]);
        let empty =
            records.is_empty() && (self.compare || entries(&self.data["folders"]).is_empty());
        let view = cx.weak_entity();
        let tabs = strip(c)
            .bg(c.chrome)
            .px(px(6.))
            .gap(px(6.))
            .child(crate::tab_bar(
                "library-tabs",
                [(false, "书签", "bookmarks"), (true, "对比池", "pool")].map(
                    |(pool, title, key)| {
                        tab(title, pool == self.compare)
                            .child(format!(" ({})", entries(&self.data[key]).len()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.compare = pool;
                                cx.notify()
                            }))
                    },
                ),
            ))
            .child(div().flex_1())
            .child(
                row_button("refresh-library", "\u{e5d5}", tr("刷新书签库").into())
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| s.list(cx))),
            )
            .child(
                row_button("library-options", "\u{e5d3}", tr("操作").into())
                    .disabled(busy)
                    .dropdown_menu(move |mut menu, _, _| {
                        for (export, label) in [(false, "导入书签库"), (true, "导出书签库")]
                        {
                            let view = view.clone();
                            menu = menu.item(menu_item(tr(label), false, None).on_click(
                                move |_, _, cx| {
                                    let _ = view.update(cx, |s, cx| {
                                        s.action(Value::Null, Pending::File(export), cx)
                                    });
                                },
                            ));
                        }
                        menu
                    }),
            );
        let mut main = column().bg(c.surface).child(tabs);
        if empty {
            let loading = self.data.is_null() && !self.pending.is_empty();
            main = main.child(
                column()
                    .flex_1()
                    .gap(px(10.))
                    .items_center()
                    .justify_center()
                    .child(tr(if loading {
                        "正在读取书签库…"
                    } else if self.compare {
                        "暂无对比记录"
                    } else {
                        "暂无书签"
                    }))
                    .when(!loading, |el| {
                        el.child(div().text_color(c.muted).child(tr(if self.compare {
                            "在抓包列表中选择两条请求进行对比，或添加到对比池。"
                        } else {
                            "在抓包列表中右键请求，选择「添加书签」。"
                        })))
                    })
                    .when(!loading && !self.compare, |el| {
                        el.child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(btn("导入书签库").disabled(busy).on_click(cx.listener(
                                    |s, _, _, cx| s.action(Value::Null, Pending::File(false), cx),
                                )))
                                .child(
                                    btn("新建文件夹")
                                        .disabled(busy)
                                        .on_click(cx.listener(|s, _, w, cx| s.edit(None, w, cx))),
                                ),
                        )
                    }),
            );
        } else {
            let mut side = column().bg(c.side).border_r_1().border_color(c.line).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .p(px(8.))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(search)
                                .small()
                                .bg(c.surface)
                                .aria_label(tr("搜索名称、域名或 URL")),
                        ),
                    )
                    .when(!self.compare, |el| {
                        el.child(
                            row_button("new-folder", "\u{e2cc}", tr("新建文件夹").into())
                                .disabled(busy)
                                .on_click(cx.listener(|s, _, w, cx| s.edit(None, w, cx))),
                        )
                    }),
            );
            let matches = |b: &&Value| {
                query.is_empty()
                    || ["name", "url", "method", "folder"]
                        .iter()
                        .any(|k| text(&b[k]).to_lowercase().contains(&query))
            };
            let filtered = records.iter().filter(matches).collect::<Vec<_>>();
            let content = if filtered.is_empty() && (self.compare || !query.is_empty()) {
                div()
                    .p(px(8.))
                    .text_color(c.muted)
                    .child(tr("没有符合搜索条件的条目"))
                    .into_any_element()
            } else if self.compare {
                div()
                    .id("pool-list")
                    .size_full()
                    .pr(px(12.))
                    .children(
                        filtered
                            .iter()
                            .enumerate()
                            .map(|(i, b)| self.entry(i, b, c, cx)),
                    )
                    .overflow_y_scrollbar()
                    .into_any_element()
            } else {
                self.bookmarks(filtered, query.is_empty(), c, cx)
            };
            side = side.child(div().flex_1().min_h_0().child(content));
            main = main.child(
                div().flex_1().min_h_0().child(
                    h_resizable("library-split")
                        .child(
                            resizable_panel()
                                .size(px(280.))
                                .size_range(px(200.)..Pixels::MAX)
                                .child(side),
                        )
                        .child(
                            resizable_panel()
                                .size_range(px(200.)..Pixels::MAX)
                                .child(self.detail(c, cx)),
                        ),
                ),
            );
        }
        main.when(!self.error.is_empty() || !self.note.is_empty(), |el| {
            el.child(
                strip(c)
                    .text_color(if self.error.is_empty() {
                        c.muted
                    } else {
                        c.bad
                    })
                    .child(if self.error.is_empty() {
                        self.note.clone()
                    } else {
                        crate::tr_message(&self.error).to_owned()
                    }),
            )
        })
    }
}
#[cfg(test)]
mod tests {
    use super::diff_rows;
    #[test]
    fn replacements_share_a_row() {
        assert_eq!(
            diff_rows("  a\n- old\n+ new\n+ next\n", false),
            vec![("a", "a", false), ("old", "new", true), ("", "next", true)]
        );
    }
}
