use crate::{
    settings::{btn, choice, confirm},
    *,
};
use gpui_kit::component::{Disableable, WindowExt, checkbox::Checkbox, tooltip::Tooltip};
use std::collections::BTreeMap;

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
    folder: String,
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

fn inside(item: &Value, folder: &str) -> bool {
    let path = text(&item["folder"]);
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|s| s.starts_with('/'))
}
impl Library {
    pub fn new(client: Client, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            client,
            data: Value::Null,
            pending: BTreeMap::new(),
            folder: String::new(),
            compare: false,
            selected: String::new(),
            pool_selection: String::new(),
            preview: Value::Null,
            second: false,
            error: String::new(),
            note: String::new(),
        }
    }
    pub fn list(&mut self, cx: &mut Context<Self>) {
        self.action(json!({"type":"list"}), Pending::Refresh, cx);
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
                if !entries(&data["folders"]).iter().any(|s| s == &self.folder) {
                    self.folder.clear();
                }
                if !entries(&data["bookmarks"])
                    .iter()
                    .any(|b| b["id"] == self.selected && inside(b, &self.folder))
                {
                    self.selected.clear();
                    self.preview = Value::Null;
                }
                self.second = false;
            }
            Pending::Replay => cx.emit(Navigate("replay", data.clone())),
            Pending::Preview(_) => self.preview = data.clone(),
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
                    self.list(cx);
                }
            }
            _ => {}
        }
    }
    fn edit(&self, item: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) {
        let id = item.map(|b| text(&b["id"]).to_owned());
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
            let title = if id.is_some() {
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
                        json!({"type":"add_folder","name":value})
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
        row.child(
            list_item(("saved-name", index))
                .flex_1()
                .min_w_0()
                .selected(selected)
                .accessibility_label(name.clone())
                .child(div().truncate().child(name.clone()))
                .tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if compare {
                        s.pool_selection = id.clone();
                        cx.notify();
                    } else {
                        s.preview(id.clone(), cx);
                    }
                }))
                .when(!text(&item["folder"]).is_empty(), |el| {
                    el.h_auto().py(px(4.)).child(
                        div()
                            .text_color(c.muted)
                            .truncate()
                            .child(folder_label(text(&item["folder"])).to_string()),
                    )
                }),
        )
        .child(
            row_button(("saved-actions", index), "\u{e5d3}", tr("操作").into())
                .dropdown_menu(move |menu, _, _| Self::menu(menu, &dropdown, &data, compare, busy)),
        )
        .context_menu(move |menu, _, _| Self::menu(menu, &view, &menu_item, compare, busy))
        .into_any_element()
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
        let highlight = self.compare && out["text"].is_string();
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
        let mut content = div()
            .id("saved-body")
            .flex_1()
            .min_h_0()
            .p(px(12.))
            .font_family(CODE)
            .overflow_scroll();
        if highlight {
            for line in value.split('\n') {
                let color = match line.chars().next() {
                    Some('+') => c.ok,
                    Some('-') => c.bad,
                    _ => c.text,
                };
                content = content.child(
                    div()
                        .min_h(px(18.))
                        .text_color(color)
                        .child(line.to_string()),
                );
            }
        } else {
            content = content.child(value.to_string());
        }
        pane.child(content)
    }
}
impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);
        let busy = self.busy();
        let mut toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .flex_none()
            .pt(px(8.))
            .gap(px(6.))
            .child(
                btn("返回抓包")
                    .h(px(26.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate("live", Value::Null)))),
            )
            .child(
                div()
                    .text_size(crate::ui_font() + px(3.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mr(px(8.))
                    .child(tr("书签与对比池")),
            )
            .child(
                btn("刷新书签库")
                    .h(px(26.))
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| s.list(cx))),
            );
        for (export, label) in [(false, "导入书签库"), (true, "导出书签库")] {
            toolbar = toolbar.child(btn(label).h(px(26.)).disabled(busy).on_click(
                cx.listener(move |s, _, _, cx| s.action(Value::Null, Pending::File(export), cx)),
            ));
        }
        let filters = strip(c)
            .h(px(30.))
            .pt(px(3.))
            .px(px(4.))
            .bg(c.chrome)
            .gap(px(4.))
            .border_b_0()
            .child(crate::tab_bar(
                "library-tabs",
                [(false, "书签"), (true, "对比池")].map(|(pool, title)| {
                    tab(title, pool == self.compare).on_click(cx.listener(move |s, _, _, cx| {
                        s.compare = pool;
                        cx.notify();
                    }))
                }),
            ));
        if !self.compare {
            let mut choices = vec![(String::new(), tr("全部文件夹").to_owned())];
            for folder in entries(&self.data["folders"])
                .iter()
                .filter_map(Value::as_str)
            {
                choices.push((folder.into(), folder_label(folder).into()));
            }
            toolbar = toolbar
                .child(div().w(px(140.)).child(choice(
                    "文件夹",
                    &self.folder,
                    choices,
                    None,
                    busy,
                    cx,
                    |s, v, _, _| {
                        s.folder = v.to_string();
                        s.selected.clear();
                        s.preview = Value::Null;
                    },
                )))
                .child(
                    btn("新建文件夹")
                        .h(px(26.))
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, w, cx| s.edit(None, w, cx))),
                )
                .child(
                    btn("删除文件夹")
                        .h(px(26.))
                        .disabled(busy || self.folder.is_empty())
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.remove(
                                "删除文件夹",
                                tr("删除「{0}」和其中的书签？").replace("{0}", &s.folder),
                                json!({"type":"remove_folder","name":s.folder}),
                                w,
                                cx,
                            );
                        })),
                );
        }
        let mut list = div()
            .id(if self.compare {
                "pool-list"
            } else {
                "saved-list"
            })
            .size_full()
            .p(px(8.))
            .overflow_y_scroll();
        let mut count = 0;
        for (index, item) in entries(&self.data[if self.compare { "pool" } else { "bookmarks" }])
            .iter()
            .enumerate()
        {
            if self.compare || inside(item, &self.folder) {
                list = list.child(self.entry(index, item, c, cx));
                count += 1;
            }
        }
        if count == 0 {
            let hint = if self.data.is_null() && !self.pending.is_empty() {
                "正在读取书签库…"
            } else if self.compare {
                "暂无对比记录"
            } else if !self.folder.is_empty() {
                "此文件夹暂无书签"
            } else {
                "暂无书签"
            };
            list = list.child(div().py(px(6.)).text_color(c.muted).child(tr(hint)));
        }
        column()
            .bg(c.surface)
            .px(px(12.))
            .child(toolbar)
            .child(filters)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().w(relative(0.42)).min_w(px(230.)).child(list))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .border_l_1()
                            .border_color(c.line)
                            .p(px(8.))
                            .when(count > 0, |el| el.child(self.detail(c, cx))),
                    ),
            )
            .when(!self.error.is_empty() || !self.note.is_empty(), |el| {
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
    use super::inside;
    use serde_json::json;
    #[test]
    fn folder_scopes_follow_path_segments() {
        assert!(inside(&json!({"folder":"api"}), "api"));
        assert!(inside(&json!({"folder":"api/dev"}), "api"));
        assert!(!inside(&json!({"folder":"apiary"}), "api"));
        assert!(inside(&json!({"folder":null}), ""));
    }
}
