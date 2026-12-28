use super::*;
use gpui_kit::component::checkbox::Checkbox;

const COMMON_HEADERS: &[(&str, &str)] = &[
    ("request", "Content-Type"),
    ("request", "Accept"),
    ("request", "User-Agent"),
    ("request", "Referer"),
    ("response", "Content-Type"),
    ("response", "Content-Length"),
    ("response", "Content-Encoding"),
    ("response", "Location"),
];

fn common_header(side: &str, name: &str) -> Option<&'static str> {
    COMMON_HEADERS
        .iter()
        .find(|(s, n)| *s == side && n.eq_ignore_ascii_case(name))
        .map(|(_, n)| *n)
}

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
        menu = menu.min_w(px(150.));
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
                crate::chrome::capture_menu_item(tr(label), !allowed(key, row, &selected))
                    .on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| this.perform(key, &record, w, cx));
                    }),
            );
        }
        menu
    }
    pub(super) fn width(&self, key: &str) -> f32 {
        self.columns["widths"][key]
            .as_u64()
            .map(|x| x.clamp(40, 1600) as f32)
            .unwrap_or_else(|| {
                COLS.iter()
                    .find(|col| col.0 == key)
                    .map_or(160., |col| col.2)
            })
    }
    pub(super) fn cell(&self, key: &str, c: Colors) -> Div {
        div()
            .px(px(6.))
            .h_full()
            .line_height(px(26.))
            .border_r_1()
            .border_color(c.line)
            .truncate()
            .min_w_0()
            .w_full()
            .when(
                matches!(
                    key,
                    "duration_ms" | "total_bytes" | "stream_id" | "connection_id"
                ),
                |e| e.text_right(),
            )
    }
    pub(super) fn list_row(
        &self,
        index: usize,
        c: Colors,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = &self.rows.entries[self.rows.visible[index]];
        let active = self.rows.current.as_ref() == Some(&row.id);
        let checked = self.rows.selected.contains(&row.id);
        let record = row.id.clone();
        let state = status_color(row, c);
        div()
            .id(("row", index))
            .group("capture-row")
            .relative()
            .w_full()
            .h(px(26.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(c.line)
            .bg(if checked {
                c.selected
            } else if self.marked.contains(&row.id) {
                c.key.opacity(0.16)
            } else if index % 2 == 1 {
                c.side
            } else {
                c.surface
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(4.))
                    .bottom(px(3.))
                    .w(px(3.))
                    .rounded_r(px(2.))
                    .bg(state),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(5.))
                    .border_color(c.focus)
                    .group_hover("capture-row", |s| s.border_1())
                    .when(
                        active && self.focus.is_focused(w) && w.last_input_was_keyboard(),
                        |e| e.border_2(),
                    ),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                w.focus(&this.focus, cx);
                let m = event.modifiers();
                this.select(&record, m.control || m.platform, m.shift, cx);
                if event.click_count() == 2 {
                    this.show_detail = true;
                    cx.notify()
                }
            }))
    }
    fn save_columns(&mut self) {
        self.columns["visible"] = json!(self.visible_columns);
        self.client
            .send(json!({"type":"capture_columns","preferences":self.columns}));
    }
    fn column_title(&self, key: &str) -> String {
        if let Some(c) = COLS.iter().find(|c| c.0 == key) {
            return tr(c.1).into();
        }
        let Some((side, name)) = key.split_once(':') else {
            return key.into();
        };
        let name = self.columns["headers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|h| {
                h["side"] == side
                    && h["name"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case(name))
            })
            .and_then(|h| h["name"].as_str())
            .or_else(|| common_header(side, name))
            .unwrap_or(name);
        format!(
            "{} · {}",
            tr(if side == "request" {
                "请求头"
            } else {
                "响应头"
            }),
            name
        )
    }
    fn heading(&self, index: usize, c: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let key = &self.visible_columns[index];
        let order = COLS.iter().position(|col| col.0 == key);
        self.cell(key, c)
            .id(("column", index))
            .relative()
            .flex()
            .items_center()
            .gap(px(2.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(matches!(key.as_str(), "live_id" | "icon" | "status"), |e| {
                e.justify_center()
            })
            .when(matches!(key.as_str(), "duration_ms" | "total_bytes"), |e| {
                e.justify_end()
            })
            .child(self.column_title(key))
            .when_some(order, |el, i| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(c.hover))
                    .when(self.filters.sort == i, |e| {
                        e.child(if self.filters.descending {
                            " ▾"
                        } else {
                            " ▴"
                        })
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.filters.descending = v.filters.sort == i && !v.filters.descending;
                        v.filters.sort = i;
                        v.filter(cx);
                        v.persist()
                    }))
            })
    }

    pub(super) fn new_grid(w: &mut Window, cx: &mut Context<Self>) -> Entity<TableState<Grid>> {
        let view = cx.weak_entity();
        let grid = cx.new(|cx| {
            TableState::new(
                Grid {
                    view,
                    colors: Colors::new(w),
                    columns: vec![],
                    rows: 0,
                },
                w,
                cx,
            )
            .row_selectable(false)
            .col_selectable(false)
            .col_movable(false)
        });
        cx.subscribe(&grid, |v, g, event: &TableEvent, cx| {
            if let TableEvent::ColumnWidthsChanged(widths) = event {
                for ((col, fill), width) in g.read(cx).delegate().columns.iter().zip(widths) {
                    if !fill || *width != col.width {
                        v.columns["widths"][col.key.as_ref()] =
                            json!(f32::from(*width).round() as u64);
                    }
                }
                v.save_columns();
                cx.notify();
            }
        })
        .detach();
        grid
    }

    pub(super) fn sync_grid(&self, c: Colors, cx: &mut Context<Self>) {
        self.grid.update(cx, |g, cx| {
            let data = g.delegate_mut();
            data.colors = c;
            data.rows = self.rows.visible.len();
            if data.columns.len() != self.visible_columns.len()
                || data
                    .columns
                    .iter()
                    .zip(&self.visible_columns)
                    .any(|((col, fill), key)| {
                        let width = self.width(key);
                        col.key.as_ref() != key
                            || *fill != (width == 0.)
                            || col.width != px(if width == 0. { 64. } else { width })
                            || col.name.as_ref() != self.column_title(key)
                    })
            {
                data.columns = self
                    .visible_columns
                    .iter()
                    .map(|key| {
                        let width = self.width(key);
                        let fill = width == 0.;
                        (
                            Column::new(key.clone(), self.column_title(key))
                                .p_0()
                                .width(px(if fill { 64. } else { width }))
                                .min_width(px(40.))
                                .max_width(px(1600.)),
                            fill,
                        )
                    })
                    .collect();
                g.refresh(cx);
            }
        })
    }
    pub(super) fn column_picker(
        &self,
        pos: Point<Pixels>,
        w: &Window,
        c: Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let choices = |range: std::ops::Range<usize>| {
            div()
                .flex()
                .flex_wrap()
                .children(range.map(|i| self.column_choice(COLS[i].0.to_owned(), false, false, cx)))
        };
        let screen = w.viewport_size();
        let mut menu =
            div()
                .id("column-picker")
                .occlude()
                .max_w((screen.width - px(8.)).max(px(1.)))
                .w(px(360.))
                .max_h((screen.height - px(8.)).max(px(1.)))
                .overflow_y_scroll()
                .bg(c.surface)
                .border_1()
                .border_color(c.line)
                .rounded(px(8.))
                .shadow_lg()
                .p(px(8.))
                .capture_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        v.picker = None;
                        w.focus(&v.focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                    v.picker = None;
                    cx.notify()
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr("列选项")),
                        )
                        .child(
                            Button::new("defaults")
                                .small()
                                .label(tr("恢复默认"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.visible_columns =
                                        COLS[..9].iter().map(|c| c.0.to_owned()).collect();
                                    v.columns["widths"] = json!({});
                                    v.save_columns();
                                    cx.notify()
                                })),
                        )
                        .child(Button::new("picker-close").small().label("×").on_click(
                            cx.listener(|v, _, _, cx| {
                                v.picker = None;
                                cx.notify()
                            }),
                        )),
                )
                .child(choices(0..21));
        for (i, (title, range)) in [
            ("地址", 21..24),
            ("时间", 24..28),
            ("大小", 28..30),
            ("头部信息", 30..30),
        ]
        .into_iter()
        .enumerate()
        {
            let open = self.column_groups[i];
            menu = menu.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .border_t_1()
                    .border_color(c.line)
                    .child(
                        Button::new(("column-group", i))
                            .small()
                            .ghost()
                            .w_full()
                            .h(px(26.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap(px(5.))
                                    .items_center()
                                    .child(div().text_size(px(10.)).child(if open {
                                        "▼"
                                    } else {
                                        "▶"
                                    }))
                                    .child(tr(title)),
                            )
                            .accessibility_label(tr(title))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.column_groups[i] = !open;
                                cx.notify()
                            })),
                    ),
            );
            if open && !range.is_empty() {
                menu = menu.child(choices(range))
            }
        }
        if self.column_groups[3] {
            menu = menu.child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        Button::new("side")
                            .small()
                            .dropdown_caret(true)
                            .label(tr(if self.response_header {
                                "响应头"
                            } else {
                                "请求头"
                            }))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.response_header = !v.response_header;
                                cx.notify()
                            })),
                    )
                    .child(div().flex_1().child(Input::new(&self.header_name).small()))
                    .child(
                        Button::new("add")
                            .small()
                            .label(tr("添加"))
                            .on_click(cx.listener(|v, _, w, cx| {
                                let name = v.header_name.read(cx).value().trim().to_owned();
                                if !valid_name(&name) {
                                    v.header_error = true;
                                    cx.notify();
                                    return;
                                }
                                v.header_error = false;
                                let side = if v.response_header {
                                    "response"
                                } else {
                                    "request"
                                };
                                let key = format!("{}:{}", side, name.to_ascii_lowercase());
                                if common_header(side, &name).is_none()
                                    && let Some(headers) = v.columns["headers"].as_array_mut()
                                {
                                    if !headers.iter().any(|h| {
                                        h["side"] == side
                                            && h["name"]
                                                .as_str()
                                                .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                                    }) {
                                        headers.push(json!({"side":side,"name":name}))
                                    }
                                }
                                if !v.visible_columns.contains(&key) {
                                    v.visible_columns.push(key)
                                }
                                v.header_name.update(cx, |i, cx| i.set_value("", w, cx));
                                v.save_columns();
                                cx.notify()
                            })),
                    ),
            );
            if self.header_error {
                menu = menu.child(div().text_color(c.bad).child(tr("头部名称无效")))
            }
            for (side, name) in COMMON_HEADERS {
                menu = menu.child(self.column_choice(
                    format!("{side}:{}", name.to_ascii_lowercase()),
                    true,
                    false,
                    cx,
                ));
            }
            for header in self.columns["headers"].as_array().into_iter().flatten() {
                if let (Some(side), Some(name)) = (header["side"].as_str(), header["name"].as_str())
                    && common_header(side, name).is_none()
                {
                    menu = menu.child(self.column_choice(
                        format!("{side}:{}", name.to_ascii_lowercase()),
                        true,
                        true,
                        cx,
                    ));
                }
            }
        }
        deferred(
            anchored()
                .position(pos)
                .snap_to_window_with_margin(px(4.))
                .child(menu),
        )
        .with_priority(3)
        .into_any_element()
    }

    fn column_choice(&self, key: String, header: bool, custom: bool, cx: &Context<Self>) -> Div {
        let checked = self.visible_columns.contains(&key);
        let locked = checked && self.visible_columns.len() == 1;
        let title = self.column_title(&key);
        let toggle = key.clone();
        div()
            .flex()
            .items_center()
            .h(px(25.))
            .min_w_0()
            .w(relative(if header { 1. } else { 0.5 }))
            .child(
                div().flex_1().min_w_0().truncate().child(
                    Checkbox::new(SharedString::from(key.clone()))
                        .small()
                        .checked(checked)
                        .disabled(locked)
                        .label(title.clone())
                        .on_change(cx.listener(move |v, visible: &bool, _, cx| {
                            if *visible {
                                v.visible_columns.push(toggle.clone())
                            } else if v.visible_columns.len() > 1 {
                                v.visible_columns.retain(|k| k != &toggle);
                                if COLS.get(v.filters.sort).is_some_and(|col| col.0 == toggle) {
                                    v.filters.sort = 0;
                                    v.filters.descending = false;
                                    v.filter(cx);
                                }
                            }
                            v.save_columns();
                            cx.notify();
                        })),
                ),
            )
            .when(custom, |row| {
                row.child(
                    Button::new(SharedString::from(format!("remove-{key}")))
                        .small()
                        .label("×")
                        .accessibility_label(format!("{} {title}", tr("移除")))
                        .disabled(locked)
                        .on_click(cx.listener(move |v, _, w, cx| {
                            if let Some(headers) = v.columns["headers"].as_array_mut() {
                                headers.retain(|h| {
                                    format!(
                                        "{}:{}",
                                        h["side"].as_str().unwrap_or_default(),
                                        h["name"].as_str().unwrap_or_default().to_ascii_lowercase()
                                    ) != key
                                });
                            }
                            if let Some(widths) = v.columns["widths"].as_object_mut() {
                                widths.remove(&key);
                            }
                            v.visible_columns.retain(|k| k != &key);
                            v.header_name.update(cx, |i, cx| i.focus(w, cx));
                            v.save_columns();
                            cx.notify();
                        })),
                )
            })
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
        if k.key == "escape" && self.picker.take().is_some() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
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
        self.grid.update(cx, |g, cx| {
            let visible = g.visible_range().rows();
            if pos <= visible.start || pos + 1 >= visible.end {
                g.scroll_to_row(
                    if pos <= visible.start {
                        pos
                    } else {
                        pos.saturating_sub(visible.len().saturating_sub(2))
                    },
                    cx,
                );
            }
        });
    }
    pub(super) fn side_panel(
        &self,
        c: Colors,
        scroll: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut items = div()
            .id("tree")
            .flex_1()
            .min_h_0()
            .track_scroll(scroll)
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
            side = side
                .child(strip(c).mx(px(10.)).px_0().h(px(31.)).child(tr("工作区")))
                .child(
                    div().px(px(10.)).pt(px(6.)).pb(px(3.)).child(
                        Input::new(&self.tree_query)
                            .small()
                            .min_h(px(29.))
                            .cleanable(true),
                    ),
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
                    Button::new(("group", index))
                        .small()
                        .ghost()
                        .w_full()
                        .h(px(26.))
                        .accessibility_label(tr(label))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .gap(px(6.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if collapsed { "▶" } else { "▼" })
                                .child(tr(label)),
                        )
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
                    let display = if part == "device"
                        && key
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.is_loopback())
                    {
                        tr("本机").into()
                    } else if key.is_empty() {
                        tr("未知").into()
                    } else {
                        key.clone()
                    };
                    let item = Checkbox::new((part, i))
                        .small()
                        .checked(checked)
                        .accessibility_label(display.clone())
                        .ml(px(8.))
                        .pl(px(8.))
                        .pr(px(6.))
                        .border_l_1()
                        .border_color(c.line)
                        .h(px(26.))
                        .child(div().flex_1().truncate().child(display))
                        .on_change(cx.listener(move |v, _, _, cx| {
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

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_~|".contains(&b) || b == 96)
}
#[cfg(test)]
mod tests {
    use super::valid_name;
    #[test]
    fn header_names() {
        assert!(valid_name("X-Request-ID"));
        for bad in ["", "X:foo", "Foo bar", "X\r\nY"] {
            assert!(!valid_name(bad))
        }
    }
}

fn status_color(row: &Row, c: Colors) -> Hsla {
    if row.error.is_some() || row.status >= 400 {
        c.bad
    } else if row.pending {
        c.muted
    } else {
        c.ok
    }
}

pub(super) struct Grid {
    view: WeakEntity<Capture>,
    colors: Colors,
    columns: Vec<(Column, bool)>,
    rows: usize,
}

impl TableDelegate for Grid {
    fn rows_count(&self, _: &App) -> usize {
        self.rows
    }
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        self.columns[i].0.clone()
    }
    fn fill_column(&self, i: usize, _: &App) -> bool {
        self.columns[i].1
    }
    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
    }
    fn render_header(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let view = self.view.clone();
        div()
            .id("column-header")
            .on_mouse_down(MouseButton::Right, move |e, _, cx| {
                let _ = view.update(cx, |v, cx| {
                    v.picker = Some(e.position);
                    cx.notify()
                });
            })
    }
    fn render_th(
        &mut self,
        i: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        self.view
            .update(cx, |v, cx| v.heading(i, self.colors, cx))
            .unwrap()
    }
    fn render_tr(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        self.view
            .update(cx, |v, cx| v.list_row(i, self.colors, w, cx))
            .unwrap()
    }
    fn context_menu(
        &mut self,
        i: usize,
        m: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        self.view
            .update(cx, |v, cx| {
                let Some(&index) = v.rows.visible.get(i) else {
                    return m;
                };
                v.menu(m, &v.rows.entries[index].id.clone(), cx)
            })
            .unwrap()
    }
    fn render_td(
        &mut self,
        i: usize,
        j: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let view = self.view.upgrade().unwrap();
        let v = view.read(cx);
        let row = &v.rows.entries[v.rows.visible[i]];
        let key = self.columns[j].0.key.as_ref();
        let c = self.colors;
        v.cell(key, c)
            .when(matches!(key, "live_id" | "icon" | "status"), |e| {
                e.text_center()
            })
            .when(key == "status", |e| e.text_color(status_color(row, c)))
            .child(cell_text(row, key))
    }
}
