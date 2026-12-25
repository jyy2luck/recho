use super::*;
impl Capture {
    pub(super) fn modal(
        &mut self,
        name: &'static str,
        values: &[&str],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = name;
        for (i, val) in values.iter().enumerate() {
            self.fields[i].update(cx, |input, cx| input.set_value(val.to_string(), w, cx));
        }
        self.fields[0].update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }
    pub(super) fn accept(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let v: Vec<_> = self
            .fields
            .iter()
            .map(|f| f.read(cx).value().to_string())
            .collect();
        match self.modal{
            "重放所选…"=> {
                let ids=self.rows.selection().iter().map(|r|r.id.clone()).collect::<Vec<_>>();
                let (Ok(n),Ok(d),Ok(i))=(v[0].parse::<usize>(),v[1].parse::<usize>(),v[2].parse::<usize>())else{self.message="请输入整数".into();cx.notify();return};
                if ids.is_empty()||n==0||n>100/ids.len()||d>60000||i>60000{self.message="重放总数应为 1–100，延迟和间隔不能超过 60000 毫秒".into();cx.notify();return}
                self.client.send(json!({"type":"repeat_captures","ids":ids,"count":n,"delay":d,"interval":i}));
            }
            "查看 URL"=>cx.write_to_clipboard(ClipboardItem::new_string(v[0].clone())),
            "重命名标签"=>if !v[0].trim().is_empty()&&self.group!="default"{self.spaces[&self.group]["name"]=json!(v[0].trim());self.persist();},
            "保存搜索"=>self.client.send(json!({"type":"search_presets","action":"save","name":v[0],"conditions":self.filters.conditions})),
            "导入搜索"=>self.client.send(json!({"type":"search_presets","action":"import","text":v[0]})),
            _=>{}
        }
        self.modal = "";
        self.message.clear();
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(super) fn perform(
        &mut self,
        key: &'static str,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.entries.iter().find(|r| r.id == id) else {
            return;
        };
        let selected = self.rows.selection();
        if !allowed(key, row, &selected) {
            return;
        }
        let ids: Vec<_> = selected.iter().map(|r| &r.id).collect();
        match key {
            "edit_resend" => cx.emit(Navigate("edit_request", json!(row))),
            "repeat" => self.modal("重放所选…", &["1", "0", "0"], w, cx),
            "view-url" => {
                let url = row.url.clone();
                self.modal("查看 URL", &[&url], w, cx)
            }
            "copy_url" => cx.write_to_clipboard(ClipboardItem::new_string(row.url.clone())),
            "copy_curl" => self.client.send(json!({"type":key,"row":row})),
            "export_har" => self.client.send(json!({"type":key,"ids":ids})),
            "hide" => self
                .client
                .send(json!({"type":"hide_captures","group":self.group,"ids":ids})),
            "compare" | "bookmark" | "add_compare" => {
                let kind = match key {
                    "compare" => "compare_now",
                    "bookmark" => "bookmark",
                    _ => "compare_pool",
                };
                self.client.send(json!({"type":"save_records","kind":kind,"ids":selected.iter().filter(|r|!r.incognito).map(|r|&r.id).collect::<Vec<_>>()}));
                if key == "compare" {
                    cx.emit(Navigate("library", Value::Null))
                }
            }
            "create-file-rule" | "add-rewrite" | "add-breakpoint" | "add-script" | "add-mirror"
            | "add-gateway" => {
                let mut data = json!(row);
                data["action"] = json!(key);
                cx.emit(Navigate("create_rule", data));
            }
            _ => {}
        }
    }
    pub(super) fn menu(
        &mut self,
        mut menu: PopupMenu,
        id: &str,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        if !self.rows.selected.contains(id) {
            self.select(id, false, false, cx)
        }
        let selected = self.rows.selection();
        let Some(row) = selected.iter().find(|r| r.id == id) else {
            return menu;
        };
        for &(key, label) in MENU {
            if key == "hide" && self.history_mode {
                continue;
            }
            if matches!(key, "create-file-rule" | "bookmark" | "hide") {
                menu = menu.separator()
            }
            let weak = cx.weak_entity();
            let record = id.to_string();
            menu = menu.item(
                PopupMenuItem::new(tr(label))
                    .disabled(!allowed(key, row, &selected))
                    .on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| this.perform(key, &record, w, cx));
                    }),
            );
        }
        menu
    }
    pub(super) fn cell(&self, key: &str, width: f32) -> Div {
        let width = self.columns["widths"][key]
            .as_u64()
            .map(|x| x.clamp(34, 640) as f32)
            .unwrap_or(width);
        div()
            .px(px(6.))
            .truncate()
            .min_w_0()
            .when(width == 0., |e| e.flex_1().min_w(px(64.)))
            .when(width != 0., |e| e.flex_none().w(px(width)))
            .when(
                matches!(
                    key,
                    "duration_ms" | "total_bytes" | "live_id" | "stream_id" | "connection_id"
                ),
                |e| e.text_right(),
            )
    }
    pub(super) fn list_row(&self, index: usize, c: Colors, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows.entries[self.rows.visible[index]];
        let active = self.rows.current.as_ref() == Some(&row.id);
        let checked = self.rows.selected.contains(&row.id);
        let weak = cx.weak_entity();
        let id = row.id.clone();
        let record = id.clone();
        let toggle = id.clone();
        div()
            .id(("row", index))
            .w_full()
            .h(px(26.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(c.line)
            .bg(if active {
                c.selected
            } else if self.marked.contains(&row.id) {
                c.key.opacity(0.16)
            } else if index % 2 == 1 {
                c.side
            } else {
                c.surface
            })
            .hover(move |s| s.bg(if active { c.selected } else { c.chrome }))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                w.focus(&this.focus, cx);
                let m = event.modifiers();
                this.select(&record, m.control || m.platform, m.shift, cx);
                if event.click_count() == 2 {
                    this.perform("view-url", &record, w, cx)
                }
            }))
            .child(
                div()
                    .id("check")
                    .w(px(26.))
                    .flex()
                    .justify_center()
                    .child(glyph(if checked { "\u{e834}" } else { "\u{e835}" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.select(&toggle, true, false, cx)
                    })),
            )
            .children(
                COLS.iter()
                    .filter(|(k, _, _)| self.visible_columns.iter().any(|v| v == k))
                    .map(|&(key, _, width)| {
                        self.cell(key, width)
                            .when(key == "status" && row.status >= 400, |e| {
                                e.text_color(c.bad)
                            })
                            .child(cell_text(row, key))
                    }),
            )
            .context_menu(move |m, _, cx| {
                weak.update(cx, |v, cx| v.menu(m, &id, cx))
                    .expect("capture view")
            })
            .into_any_element()
    }
    pub(super) fn header(&self, c: Colors, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let visible = self.visible_columns.clone();
        div()
            .id("column-header")
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .bg(c.side)
            .border_b_1()
            .border_color(c.line)
            .child(
                div()
                    .id("select-all")
                    .w(px(26.))
                    .flex()
                    .justify_center()
                    .child(glyph(
                        if !self.rows.visible.is_empty()
                            && self.rows.selection().len() == self.rows.visible.len()
                        {
                            "\u{e834}"
                        } else {
                            "\u{e835}"
                        },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.select_all(cx))),
            )
            .children(
                COLS.iter()
                    .enumerate()
                    .filter(|(_, (key, _, _))| visible.iter().any(|v| v == key))
                    .map(|(i, &(key, title, width))| {
                        self.cell(key, width)
                            .id(("column", i))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .cursor_pointer()
                            .child(tr(title))
                            .when(self.filters.sort == i, |e| {
                                e.child(if self.filters.descending {
                                    " ▾"
                                } else {
                                    " ▴"
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filters.descending =
                                    this.filters.sort == i && !this.filters.descending;
                                this.filters.sort = i;
                                this.filter(cx);
                                this.persist();
                            }))
                    }),
            )
            .context_menu(move |mut menu, _, _| {
                for &(key, label, _) in COLS {
                    let weak = weak.clone();
                    let checked = visible.iter().any(|v| v == key);
                    menu = menu.item(
                        PopupMenuItem::new(tr(label))
                            .checked(checked)
                            .disabled(checked && visible.len() == 1)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |v, cx| {
                                    if checked {
                                        v.visible_columns.retain(|s| s != key)
                                    } else {
                                        v.visible_columns.push(key.into())
                                    }
                                    v.columns["visible"] = json!(v.visible_columns);
                                    v.client.send(
                                        json!({"type":"capture_columns","preferences":v.columns}),
                                    );
                                    cx.notify()
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.rows.selection().len() == self.rows.visible.len() {
            self.rows.selected.clear()
        } else {
            self.rows.selected = self
                .rows
                .visible
                .iter()
                .map(|&i| self.rows.entries[i].id.clone())
                .collect();
        }
        self.persist();
        cx.notify()
    }
    pub(super) fn keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.key == "escape" {
            self.modal = "";
            self.rows.current = None;
            cx.notify();
            return;
        }
        if k.modifiers.control || k.modifiers.platform {
            match k.key.as_str() {
                "a" => self.select_all(cx),
                "f" => self.search.update(cx, |s, cx| s.focus(w, cx)),
                "c" => {
                    if let Some(id) = self.rows.current.clone() {
                        self.perform(
                            if k.modifiers.shift {
                                "copy_curl"
                            } else {
                                "copy_url"
                            },
                            &id,
                            w,
                            cx,
                        )
                    }
                }
                "r" if k.modifiers.shift && !self.history_mode => {
                    self.client.send(json!({"type":"clear","group":self.group}))
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let Some(last) = self.rows.visible.len().checked_sub(1) else {
            return;
        };
        let i = self
            .rows
            .visible
            .iter()
            .position(|&n| Some(&self.rows.entries[n].id) == self.rows.current.as_ref())
            .unwrap_or(0);
        let pos = match k.key.as_str() {
            "up" => i.saturating_sub(1),
            "down" => (i + 1).min(last),
            "home" => 0,
            "end" => last,
            "enter" => i,
            _ => return,
        };
        let id = self.rows.entries[self.rows.visible[pos]].id.clone();
        self.select(&id, false, k.modifiers.shift, cx);
        self.scroll.scroll_to_item(pos, ScrollStrategy::Nearest);
    }
    pub(super) fn side_panel(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let mut items = div()
            .id("tree")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.));
        let mut side = column().bg(c.side).border_r_1().border_color(c.line);
        if self.history_mode {
            side = side.child(strip(c).child(tr("全部历史")));
            for (i, d) in std::iter::once(Value::Null)
                .chain(self.dates.clone())
                .enumerate()
            {
                let date = d["date"].as_str().map(String::from);
                let label = date.as_ref().map_or_else(
                    || tr("全部日期").into(),
                    |s| format!("{s}   {}", d["total"]),
                );
                items = items.child(
                    Button::new(("day", i))
                        .small()
                        .ghost()
                        .w_full()
                        .selected(self.date == date)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.date = date.clone();
                            this.history(false, cx);
                            cx.emit(Navigate("history_document", Value::Null))
                        })),
                );
            }
        } else {
            side = side.child(strip(c).h(px(34.)).child(tr("工作区"))).child(
                div()
                    .p(px(8.))
                    .child(Input::new(&self.tree_query).small().cleanable(true)),
            );
            let query = self.tree_query.read(cx).value().to_lowercase();
            for (index, (part, label)) in [
                ("device", "设备"),
                ("application", "应用程序"),
                ("host", "域名"),
                ("path", "路径"),
            ]
            .into_iter()
            .enumerate()
            {
                let collapsed = self.collapsed.contains(part) && query.is_empty();
                items = items.child(
                    div()
                        .id(("group", index))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(move |s| s.bg(c.chrome))
                        .child(if collapsed { "▸" } else { "▾" })
                        .child(tr(label))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if !v.collapsed.remove(part) {
                                v.collapsed.insert(part);
                            }
                            cx.notify()
                        })),
                );
                if collapsed {
                    continue;
                }
                let mut counts: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for r in &self.rows.entries {
                    let name = match part {
                        "application" => r.application.clone(),
                        "device" => r.client_ip.clone().unwrap_or_default(),
                        "path" => r.url.clone(),
                        _ => r.host.clone(),
                    };
                    if query.is_empty() || name.to_lowercase().contains(&query) {
                        counts.entry(name).or_default().push(r.id.clone());
                    }
                }
                let set = match part {
                    "application" => &self.filters.applications,
                    "device" => &self.filters.devices,
                    _ => &self.filters.hosts,
                };
                if counts.is_empty() && part == "application" {
                    items = items.child(
                        div()
                            .pl(px(20.))
                            .text_color(c.muted)
                            .child(tr("暂无应用程序")),
                    )
                }
                for (i, (key, ids)) in counts.into_iter().enumerate() {
                    let weak = cx.weak_entity();
                    let checked = set.contains(&key);
                    let item = div()
                        .id((part, i))
                        .flex()
                        .items_center()
                        .pl(px(16.))
                        .h(px(26.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(c.chrome))
                        .gap(px(6.))
                        .child(glyph(if checked { "\u{e834}" } else { "\u{e835}" }))
                        .child(div().flex_1().truncate().child(if key.is_empty() {
                            tr("未知").into()
                        } else {
                            key.clone()
                        }))
                        .child(ids.len().to_string())
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let set = match part {
                                "application" => &mut v.filters.applications,
                                "device" => &mut v.filters.devices,
                                _ => &mut v.filters.hosts,
                            };
                            if !set.remove(&key) {
                                set.insert(key.clone());
                            }
                            v.filter(cx);
                            v.persist()
                        }));
                    if part == "path" {
                        items = items.child(item.context_menu(move |m, _, cx| {
                            weak.update(cx, |v, cx| {
                                v.rows.selected = ids.iter().cloned().collect();
                                v.rows.anchor = Some(ids[0].clone());
                                v.rows.current = v.rows.anchor.clone();
                                v.detail(0, cx);
                                v.menu(m, &ids[0], cx)
                            })
                            .expect("path menu")
                        }));
                    } else {
                        items = items.child(item)
                    }
                }
            }
        }
        side.child(items)
    }
}
