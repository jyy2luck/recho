use super::*;
use gpui_kit::component::{checkbox::Checkbox, tooltip::Tooltip};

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

pub(super) fn status_color(row: &Row, c: Colors) -> Hsla {
    match row.status {
        _ if row.error.is_some() => c.bad,
        200..=299 => c.ok,
        300..=399 => c.key,
        400.. => c.bad,
        _ => c.muted,
    }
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
        menu = menu
            .min_w(px(if ENGLISH.get() { 240. } else { 150. }))
            .scrollable(true);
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
    fn width_key<'a>(&self, key: &'a str) -> &'a str {
        if self.history_mode && self.date.is_none() && key == "live_id" {
            "date_id"
        } else {
            key
        }
    }
    pub(super) fn width(&self, key: &str) -> f32 {
        let key = self.width_key(key);
        self.columns["widths"][key]
            .as_u64()
            .map(|x| x.clamp(40, 1600) as f32)
            .unwrap_or_else(|| {
                if key == "date_id" {
                    return 132.;
                }
                COLS.iter()
                    .find(|col| col.0 == key)
                    .map_or(160., |col| col.2)
            })
    }
    pub(super) fn cell(&self, key: &str, c: Colors) -> Div {
        let width = self.width(key);
        div()
            .pl(px(7.))
            .pr(px(6.))
            .h_full()
            .line_height(px(25.))
            .border_r_1()
            .border_color(c.line)
            .truncate()
            .min_w_0()
            .when(width == 0., |e| e.flex_1().min_w(px(64.)))
            .when(width != 0., |e| e.flex_none().w(px(width)))
            .when(
                matches!(
                    key,
                    "duration_ms"
                        | "total_bytes"
                        | "stream_id"
                        | "connection_id"
                        | "client_port"
                        | "server_port"
                        | "request_bytes"
                        | "response_wire_bytes"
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
    ) -> AnyElement {
        let row = &self.rows.entries[self.rows.visible[index]];
        let active = self.rows.current.as_ref() == Some(&row.id);
        let checked = self.rows.selected.contains(&row.id);
        let weak = cx.weak_entity();
        let id = row.id.clone();
        let record = id.clone();
        let state = if row.error.is_some() || row.status >= 400 {
            c.bad
        } else if row.pending {
            c.muted
        } else {
            c.ok
        };
        div()
            .id(("row", index))
            .group("capture-row")
            .when(active, |e| e.track_focus(&self.focus))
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
            .hover(move |s| s.bg(if checked { c.selected } else { c.chrome }))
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
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                w.focus(&this.focus, cx);
                let m = event.modifiers();
                this.select(&record, m.control || m.platform, m.shift, cx);
                if event.click_count() == 1 {
                    this.toggle_detail = active;
                } else if event.click_count() == 2 {
                    this.show_detail = !this.toggle_detail || !this.show_detail;
                    cx.notify()
                }
            }))
            .children(self.visible_columns.iter().enumerate().map(|(i, key)| {
                let value = if key == "live_id" && self.history_mode {
                    match (&row.history_date, row.history_id) {
                        (Some(date), Some(id)) if self.date.is_none() => format!("{date} / {id}"),
                        (_, Some(id)) => id.to_string(),
                        _ => "—".into(),
                    }
                } else {
                    cell_text(row, key)
                };
                let cell = self
                    .cell(key, c)
                    .id(("cell", i))
                    .when(matches!(key.as_str(), "live_id" | "icon" | "status"), |e| {
                        e.text_center()
                    })
                    .when(key == "status", |e| e.text_color(status_color(row, c)))
                    .when(key == "live_id" && row.rule_hit, |e| {
                        e.relative().child(
                            div()
                                .absolute()
                                .left(px(2.))
                                .top_0()
                                .text_color(c.focus)
                                .child("•"),
                        )
                    });
                let cell = match key.as_str() {
                    "icon" => cell.child(glyph(capture_icon(row).0).text_size(px(15.))),
                    "application" => cell
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            glyph(application_icon(&row.application))
                                .text_size(px(14.))
                                .text_color(if row.application.eq_ignore_ascii_case("android") {
                                    c.ok
                                } else {
                                    c.muted
                                }),
                        )
                        .child(div().min_w_0().truncate().child(value.clone())),
                    "interceptors" if !row.interceptors.is_empty() => {
                        cell.flex().items_center().gap(px(5.)).children(
                            row.interceptors.iter().map(|s| {
                                glyph(match s.as_str() {
                                    "镜像" => "\u{e1e0}",
                                    "重写" => "\u{e3c9}",
                                    "断点" => "\u{e047}",
                                    "脚本" => "\u{e86f}",
                                    "规则文件" => "\u{e873}",
                                    "网关" => "\u{e8d4}",
                                    _ => "\u{e869}",
                                })
                                .text_size(px(15.))
                                .text_color(c.muted)
                            }),
                        )
                    }
                    _ => cell.child(value.clone()),
                };
                cell.when(value != "—", |e| {
                    e.tooltip(move |w, cx| Tooltip::new(value.clone()).build(w, cx))
                })
            }))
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
            .context_menu(move |m, w, cx| {
                let m = m.max_h((w.viewport_size().height - px(20.)).max(px(30.)));
                weak.update(cx, |v, cx| v.menu(m, &id, cx))
                    .expect("capture view")
            })
            .into_any_element()
    }
    fn save_columns(&mut self) {
        self.columns["visible"] = json!(self.visible_columns);
        self.client
            .send(json!({"type":"capture_columns","preferences":self.columns}));
    }
    fn move_column(&mut self, from: usize, target: usize, cx: &mut Context<Self>) {
        if from == target
            || from >= self.visible_columns.len()
            || target >= self.visible_columns.len()
        {
            return;
        }
        let column = self.visible_columns.remove(from);
        self.visible_columns.insert(target, column);
        self.save_columns();
        cx.notify();
    }
    fn column_title(&self, key: &str) -> String {
        if self.width_key(key) == "date_id" {
            return tr("日期 / ID").into();
        }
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
    pub(super) fn header(&self, c: Colors, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("column-header")
            .track_scroll(&self.header_bounds)
            .relative()
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .bg(c.surface)
            .border_b_1()
            .border_color(c.line)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, e: &MouseDownEvent, w, cx| {
                    v.picker = Some(e.position);
                    w.focus(&v.focus, cx);
                    cx.notify()
                }),
            )
            .children(self.visible_columns.iter().enumerate().map(|(index, key)| {
                let order = COLS.iter().position(|col| col.0 == key);
                let origin = cx.entity_id();
                let title = self.column_title(key);
                self.cell(key, c)
                    .id(SharedString::from(format!("column-{key}")))
                    .relative()
                    .focusable()
                    .focus_visible(move |s| s.border_2().border_color(c.focus))
                    .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                        let k = &e.keystroke;
                        match k.key.as_str() {
                            "left" if k.modifiers.alt => {
                                v.move_column(index, index.saturating_sub(1), cx)
                            }
                            "right" if k.modifiers.alt => v.move_column(index, index + 1, cx),
                            "contextmenu" | "menu" | "f10"
                                if k.key != "f10" || k.modifiers.shift =>
                            {
                                if let Some(bounds) = v.header_bounds.bounds_for_item(index) {
                                    v.picker = Some(point(bounds.left(), bounds.bottom()));
                                    w.focus(&v.focus, cx);
                                    cx.notify()
                                }
                            }
                            "escape" if cx.stop_active_drag(w) => {}
                            _ => return,
                        }
                        cx.stop_propagation()
                    }))
                    .on_drag(
                        ColumnMove(origin, index, title.clone()),
                        |drag, _, _, cx| cx.new(|_| drag.clone()),
                    )
                    .can_drop(move |any, _, _| {
                        any.downcast_ref::<ColumnMove>()
                            .is_some_and(|d| d.0 == origin && d.1 != index)
                    })
                    .drag_over::<ColumnMove>(move |s, _, _, _| s.border_2().border_color(c.focus))
                    .on_drop(cx.listener(move |v, drag: &ColumnMove, _, cx| {
                        v.move_column(drag.1, index, cx)
                    }))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(matches!(key.as_str(), "live_id" | "icon" | "status"), |e| {
                        e.justify_center()
                    })
                    .when(
                        matches!(
                            key.as_str(),
                            "duration_ms"
                                | "total_bytes"
                                | "stream_id"
                                | "connection_id"
                                | "client_port"
                                | "server_port"
                                | "request_bytes"
                                | "response_wire_bytes"
                        ),
                        |e| e.justify_end(),
                    )
                    .child(title)
                    .when_some(order, |el, i| {
                        el.hover(move |s| s.bg(c.chrome).border_1().border_color(c.focus))
                            .when(
                                self.filters.sort == i && (!self.history_mode || self.history_sort),
                                |e| {
                                    e.child(if self.filters.descending {
                                        " ▾"
                                    } else {
                                        " ▴"
                                    })
                                },
                            )
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.filters.descending = (!v.history_mode || v.history_sort)
                                    && v.filters.sort == i
                                    && !v.filters.descending;
                                v.history_sort = v.history_mode;
                                v.filters.sort = i;
                                v.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
                                v.filter(cx);
                                v.persist()
                            }))
                    })
                    .child(
                        div()
                            .id(("resize-column", index))
                            .absolute()
                            .right_0()
                            .top_0()
                            .h_full()
                            .w(px(7.))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .hover(move |s| s.border_r_1().border_color(c.focus))
                            .active(move |s| s.border_r_1().border_color(c.focus))
                            .focusable()
                            .focus_visible(move |s| s.border_r_2().border_color(c.focus))
                            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                                let delta = match e.keystroke.key.as_str() {
                                    "left" => -12.,
                                    "right" => 12.,
                                    _ => return,
                                };
                                if let Some(bounds) = v.header_bounds.bounds_for_item(index) {
                                    let key = v.width_key(&v.visible_columns[index]);
                                    v.columns["widths"][key] = json!(
                                        (f32::from(bounds.size.width) + delta).clamp(40., 1600.)
                                            as u64
                                    );
                                    v.save_columns();
                                    cx.notify();
                                }
                                cx.stop_propagation()
                            }))
                            .on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
                                if e.click_count() == 2 {
                                    let key = v.width_key(&v.visible_columns[index]);
                                    if let Some(widths) = v.columns["widths"].as_object_mut() {
                                        widths.remove(key);
                                    }
                                    v.save_columns();
                                    cx.notify();
                                }
                                cx.stop_propagation()
                            }))
                            .on_drag(ColumnResize(key.clone()), |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.new(|_| crate::chrome::Empty)
                            }),
                    )
                    .on_drag_move::<ColumnResize>(cx.listener(
                        move |v, e: &DragMoveEvent<ColumnResize>, _, cx| {
                            let name = &e.drag(cx).0;
                            if v.visible_columns.get(index) != Some(name) {
                                return;
                            }
                            let width = f32::from(e.event.position.x - e.bounds.origin.x)
                                .round()
                                .clamp(40., 1600.) as u64;
                            let key = v.width_key(name);
                            v.columns["widths"][key] = json!(width);
                            cx.notify()
                        },
                    ))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, _| v.save_columns()),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |v, _, _, cx| {
                            if index == 0 && cx.has_active_drag() {
                                v.save_columns()
                            }
                        }),
                    )
            }))
            .when(
                self.rows.current.is_none()
                    && self.focus.is_focused(w)
                    && w.last_input_was_keyboard(),
                |header| header.child(div().absolute().inset_0().border_1().border_color(c.focus)),
            )
            .into_any_element()
    }
    pub(super) fn column_picker(
        &self,
        pos: Point<Pixels>,
        w: &Window,
        c: Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let choices = |range: std::ops::Range<usize>| {
            div().flex().flex_wrap().children(
                range.map(|i| self.column_choice(COLS[i].0.to_owned(), false, false, c, cx)),
            )
        };
        let screen = w.viewport_size();
        let mut menu = div()
            .id("column-picker")
            .occlude()
            .max_w((screen.width - px(8.)).max(px(1.)))
            .w(px(360.))
            .max_h((screen.height - px(8.)).max(px(1.)))
            .overflow_y_scroll()
            .bg(c.surface)
            .border_1()
            .border_color(c.line)
            .rounded(px(5.))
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
                            .h(px(26.))
                            .when(!ENGLISH.get(), |b| b.w(px(68.)).px(px(4.)))
                            .label(tr("恢复默认"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.visible_columns =
                                    COLS[..9].iter().map(|c| c.0.to_owned()).collect();
                                v.columns["widths"] = json!({});
                                v.save_columns();
                                cx.notify()
                            })),
                    )
                    .child(
                        Button::new("picker-close")
                            .small()
                            .w(px(23.))
                            .px(px(2.))
                            .h(px(26.))
                            .label("×")
                            .accessibility_label(tr("关闭列选项"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.picker = None;
                                cx.notify()
                            })),
                    ),
            )
            .child(choices(0..21).py(px(5.)));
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
                            .px_0()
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
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.header_name).bg(c.surface).small()),
                    )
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
                    c,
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
                        c,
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

    fn column_choice(
        &self,
        key: String,
        header: bool,
        custom: bool,
        c: Colors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let checked = self.visible_columns.contains(&key);
        let locked = checked && self.visible_columns.len() == 1;
        let title = self.column_title(&key);
        let toggle = key.clone();
        div()
            .id(SharedString::from(format!("column-choice-{key}")))
            .flex()
            .items_center()
            .h(px(25.))
            .min_w_0()
            .px(px(3.))
            .rounded(px(5.))
            .border_1()
            .border_color(transparent_black())
            .hover(move |s| s.bg(c.hover).border_color(c.focus))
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
        let Some(&first) = self.rows.visible.first() else {
            return;
        };
        if self.rows.current.is_none() {
            let id = self.rows.entries[first].id.clone();
            self.select(&id, false, false, cx);
        }
        self.rows.selected = self
            .rows
            .visible
            .iter()
            .map(|&i| self.rows.entries[i].id.clone())
            .collect();
        self.save_selection(cx)
    }
    pub(super) fn keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.key == "escape" && self.picker.take().is_some() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.key == "escape" {
            if !self.modal.is_empty() {
                self.modal = "";
            } else if self.show_detail {
                self.show_detail = false;
            } else {
                self.rows.current = None;
                self.rows.anchor = None;
                self.rows.selected.clear();
            }
            self.save_selection(cx);
            cx.stop_propagation();
            return;
        }
        if k.modifiers.control || k.modifiers.platform {
            match k.key.as_str() {
                "a" => self.select_all(cx),
                "f" => self.search.update(cx, |s, cx| s.focus(w, cx)),
                "u" if !k.modifiers.shift && !k.modifiers.alt => {
                    if let Some(id) = self.rows.current.clone() {
                        self.perform("view-url", &id, w, cx)
                    }
                }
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
                "r" if k.modifiers.shift && !self.history_mode => self.clear(),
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
            .position(|&n| Some(&self.rows.entries[n].id) == self.rows.current.as_ref());
        let page =
            (f32::from(self.scroll.0.borrow().base_handle.bounds().size.height) / 26.) as usize;
        let page = page.max(1);
        let pos = match k.key.as_str() {
            "up" if k.modifiers.alt => 0,
            "down" if k.modifiers.alt => last,
            "up" => i.map_or(last, |i| i.saturating_sub(1)),
            "down" => i.map_or(0, |i| (i + 1).min(last)),
            "pageup" => i.unwrap_or(last + 1).saturating_sub(page),
            "pagedown" => i.map_or(page - 1, |i| i + page).min(last),
            "home" => 0,
            "end" => last,
            "enter" if i.is_some() => {
                self.show_detail = true;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => return,
        };
        let id = self.rows.entries[self.rows.visible[pos]].id.clone();
        self.select(&id, false, k.modifiers.shift, cx);
        self.scroll.scroll_to_item(pos, ScrollStrategy::Nearest);
        cx.stop_propagation()
    }

    fn paths(&self, c: Colors, cx: &Context<Self>) -> Div {
        let mut groups = BTreeMap::<String, Vec<&Row>>::new();
        for row in self
            .rows
            .entries
            .iter()
            .filter(|r| !r.host.is_empty() && self.filters.facets_match(r))
        {
            let path = path_key(row);
            for end in path.match_indices('/').map(|(i, _)| i).chain([path.len()]) {
                let key = &path[..end];
                groups.entry(key.to_owned()).or_default().push(row);
                if !self.expanded_paths.contains(key) {
                    break;
                }
            }
        }
        let mut tree = div()
            .ml(px(8.))
            .pl(px(8.))
            .border_l_1()
            .border_color(c.line);
        for (i, (key, rows)) in groups.into_iter().enumerate() {
            let depth = key.matches('/').count();
            let leaf = depth > 0 && rows.len() == 1 && path_key(rows[0]) == key;
            let expanded = self.expanded_paths.contains(&key);
            let prefix = format!("{key}/");
            let mixed = self.filters.paths.keys().any(|p| p.starts_with(&prefix));
            let label = display_url(key.rsplit('/').next().unwrap_or_default());
            let branch = key.clone();
            let filter = key.clone();
            let ids = rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
            let id = ids[0].clone();
            let weak = cx.weak_entity();
            let tip = display_url(&key);
            let node = div()
                .id(("path", i))
                .focusable()
                .ml(px(depth as f32 * 16.))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(25.))
                .px(px(4.))
                .rounded(px(5.))
                .border_1()
                .border_color(transparent_black())
                .cursor_pointer()
                .hover(move |s| s.bg(c.hover).border_color(c.focus))
                .focus_visible(move |s| s.border_color(c.focus))
                .when(!leaf, |e| {
                    e.font_weight(FontWeight::SEMIBOLD).child(
                        div()
                            .text_size(px(10.))
                            .child(if expanded { "▼" } else { "▶" }),
                    )
                })
                .child(div().flex_1().truncate().child(label))
                .child(
                    Checkbox::new(("path-check", i))
                        .small()
                        .checked(self.filters.path_checked(&key))
                        .accessibility_label(tip.clone())
                        .indeterminate(mixed)
                        .on_change(cx.listener(move |v, on: &bool, _, cx| {
                            v.filters.set_path(filter.clone(), *on);
                            v.filter(cx);
                            v.persist();
                            cx.stop_propagation()
                        })),
                )
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |v, _, w, cx| {
                    if leaf {
                        v.open_path(&id, w, cx);
                    } else if !v.expanded_paths.remove(&branch) {
                        v.expanded_paths.insert(branch.clone());
                    }
                    cx.notify()
                }))
                .context_menu(move |m, w, cx| {
                    let m = m.max_h((w.viewport_size().height - px(20.)).max(px(30.)));
                    weak.update(cx, |v, cx| {
                        let Some(first) = ids.iter().find(|id| v.rows.positions.contains_key(*id))
                        else {
                            return m;
                        };
                        v.select(first, false, false, cx);
                        v.rows.selected.extend(
                            ids.iter()
                                .filter(|id| v.rows.positions.contains_key(*id))
                                .cloned(),
                        );
                        v.save_selection(cx);
                        v.menu(m, first, cx)
                    })
                    .expect("path menu")
                });
            tree = tree.child(node);
            if expanded && !leaf {
                for row in rows.into_iter().filter(|r| path_key(r) == key) {
                    let id = row.id.clone();
                    tree = tree.child(
                        Button::new(SharedString::from(id.clone()))
                            .small()
                            .ghost()
                            .ml(px((depth + 1) as f32 * 16.))
                            .label(format!(
                                "{} #{}",
                                row.method,
                                row.live_id.unwrap_or_default()
                            ))
                            .tooltip(row.url.clone())
                            .on_click(cx.listener(move |v, _, w, cx| v.open_path(&id, w, cx))),
                    );
                }
            }
        }
        tree
    }
    fn open_path(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self
            .rows
            .visible
            .iter()
            .position(|&i| self.rows.entries[i].id == id)
        {
            self.select(id, false, false, cx);
            self.show_detail = true;
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            w.focus(&self.focus, cx);
        }
    }
    pub(super) fn history_bar(&self, c: Colors, cx: &Context<Self>) -> Div {
        let page = self.history_offset / 100 + 1;
        strip(c).h(px(35.)).px(px(10.)).border_b_0().border_t_1()
            .child(Button::new("delete").small().h(px(26.)).label(tr("删除所选"))
                .disabled(self.rows.selection().is_empty())
                .on_click(cx.listener(|v,_,_,_|v.client.send(json!({"type":"prepare_history_delete","ids":v.rows.selection().iter().map(|r|&r.id).collect::<Vec<_>>()})))))
            .child(Button::new("refresh").small().h(px(26.)).label(tr("刷新")).on_click(cx.listener(|v,_,_,cx|v.history(true,cx))))
            .children([(false,"上一页", self.history_offset==0), (true,"下一页", !self.more)].map(|(next, title, disabled)|
                Button::new(title).small().h(px(26.)).label(tr(title)).disabled(disabled)
                    .on_click(cx.listener(move|v,_,_,cx|{
                        v.history_offset=if next{v.history_offset+100}else{v.history_offset.saturating_sub(100)};
                        v.history(true,cx)
                    }))))
            .child(if ENGLISH.get(){format!("Page {page}")}else{format!("第 {page} 页")})
    }

    pub(super) fn confirm_deletion(
        &mut self,
        plan: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::{WindowExt, button::ButtonVariant};
        let client = self.client.clone();
        let token = plan["token"].clone();
        let complete = move |accepted| {
            client.send(json!({"type":"confirm_history_delete","token":token,"accepted":accepted}))
        };
        let count = plan["count"].as_u64().unwrap_or_default();
        if count == 0 {
            complete(false);
            self.message = tr("没有可删除的历史记录").into();
            return;
        }
        let dates = plan["dates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let scope = if dates.is_empty() {
            String::new()
        } else {
            format!(" ({dates})")
        };
        let mut message = if ENGLISH.get() {
            format!("Delete {count} history records{scope}?")
        } else {
            format!("确定删除 {count} 条历史记录{scope}？")
        };
        if plan["active"].as_u64().unwrap_or_default() > 0 {
            message.push_str(tr(" 列表中仍打开的匹配记录也会被移除。"))
        }
        w.open_alert_dialog(cx, move |alert, _, _| {
            let ok = complete.clone();
            let cancel = complete.clone();
            alert
                .confirm()
                .centered()
                .width(px(400.))
                .title(tr("删除历史记录"))
                .description(message.clone())
                .ok_text(tr("删除"))
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(tr("取消"))
                .on_ok(move |_, _, _| {
                    ok(true);
                    true
                })
                .on_cancel(move |_, _, _| {
                    cancel(false);
                    true
                })
        });
    }

    fn select_date(
        &mut self,
        i: usize,
        date: Option<String>,
        e: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let m = e.modifiers();
        let add = m.control || m.platform;
        if date.is_none() || !add {
            self.selected_dates.clear()
        }
        if let Some(day) = &date {
            if m.shift
                && let Some(from) = self.date_anchor.filter(|&n| n < self.dates.len())
            {
                self.selected_dates.extend(
                    self.dates[from.min(i)..=from.max(i)]
                        .iter()
                        .filter_map(|day| day["date"].as_str().map(String::from)),
                );
            } else {
                self.date_anchor = Some(i);
                if !add || !self.selected_dates.remove(day) {
                    self.selected_dates.insert(day.clone());
                }
            }
        } else {
            self.date_anchor = None;
        }
        if date.is_none() || !m.shift && !add {
            self.date = date;
            self.history(false, cx);
            cx.emit(Navigate("history_document", Value::Null))
        }
        cx.notify()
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
            side = side.child(
                strip(c)
                    .h(px(37.))
                    .pt(px(4.))
                    .border_b_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("全部历史")),
            );
            let mut days = div()
                .id("dates")
                .focusable()
                .flex()
                .flex_col()
                .gap(px(4.))
                .ml(px(6.))
                .pl(px(8.))
                .border_l_1()
                .border_color(c.line)
                .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                    let k = &e.keystroke;
                    if (k.modifiers.control || k.modifiers.platform) && k.key == "a" {
                        v.selected_dates = v
                            .dates
                            .iter()
                            .filter_map(|d| d["date"].as_str().map(String::from))
                            .collect();
                        cx.stop_propagation();
                        cx.notify()
                    }
                }))
                .child(
                    Button::new("delete-dates")
                        .small()
                        .w_full()
                        .h(px(26.))
                        .label(tr("删除所选"))
                        .disabled(self.selected_dates.is_empty())
                        .on_click(cx.listener(|v, _, _, _| {
                            v.client.send(
                                json!({"type":"prepare_history_delete","dates":v.selected_dates}),
                            )
                        })),
                );
            for (i, d) in std::iter::once(Value::Null)
                .chain(self.dates.clone())
                .enumerate()
            {
                let date = d["date"].as_str().map(String::from);
                let label = date.as_ref().map_or_else(
                    || tr("全部日期").into(),
                    |s| format!("{s}  ({})", d["total"]),
                );
                let selected = date
                    .as_ref()
                    .is_some_and(|s| self.selected_dates.contains(s));
                let delete = date.clone();
                days = days.child(
                    div().id(("date-row",i)).group("day").flex().gap(px(5.)).items_center()
                    .child(Button::new(("day", i))
                        .small()
                        .h(px(26.)).flex_1()
                        .when(selected,|b|b.bg(c.selected))
                        .child(div().w_full().child(label))
                        .on_click(cx.listener(move |v, e, _, cx| v.select_date(i.saturating_sub(1),date.clone(),e,cx))))
                    .when_some(delete,|el,date|el.child(
                        div().opacity(0.).group_hover("day",|s|s.opacity(1.)).child(
                        Button::new(("remove-day",i)).small().label("×")
                            .accessibility_label(format!("{} {date}",tr("删除")))
                            .on_click(cx.listener(move |v,_,_,_|v.client.send(json!({"type":"prepare_history_delete","dates":[date]}))))))),
                );
            }
            items = items.child(days);
        } else {
            side = side
                .child(strip(c).mx(px(10.)).px_0().h(px(31.)).child(tr("工作区")))
                .child(
                    div().px(px(10.)).pt(px(6.)).pb(px(3.)).child(
                        Input::new(&self.tree_query)
                            .bg(c.surface)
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
                let collapsed =
                    self.collapsed.contains(part) && (query.is_empty() || part == "path");
                let set = match part {
                    "application" => &self.filters.applications,
                    "device" => &self.filters.devices,
                    _ => &self.filters.hosts,
                };
                let count = if part == "path" {
                    self.filters.paths.len()
                } else {
                    set.len()
                };
                items = items.child(
                    div()
                        .id(("group", index))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(4.))
                        .h(px(25.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(transparent_black())
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(move |s| s.bg(c.hover).border_color(c.focus))
                        .child(div().w(px(11.)).text_size(px(10.)).child(if collapsed {
                            "▶"
                        } else {
                            "▼"
                        }))
                        .child(div().flex_1().child(tr(label)))
                        .when(count > 0, |e| {
                            e.child(
                                Button::new(("clear-facet", index))
                                    .xsmall()
                                    .bg(c.selected)
                                    .label(count.to_string())
                                    .tooltip(format!("{}{}", tr("清空"), tr(label)))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        match part {
                                            "application" => v.filters.applications.clear(),
                                            "device" => v.filters.devices.clear(),
                                            "path" => v.filters.paths.clear(),
                                            _ => v.filters.hosts.clear(),
                                        }
                                        v.filter(cx);
                                        v.persist();
                                        cx.stop_propagation()
                                    })),
                            )
                        })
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
                if part == "path" {
                    items = items.child(self.paths(c, cx));
                    continue;
                }
                let mut values = set.clone();
                for row in &self.rows.entries {
                    let device = row.client_ip.as_deref().unwrap_or_default();
                    if part != "device"
                        && !self.filters.devices.is_empty()
                        && !self.filters.devices.contains(device)
                    {
                        continue;
                    }
                    if part == "host"
                        && !self.filters.applications.is_empty()
                        && !self.filters.applications.contains(&row.application)
                    {
                        continue;
                    }
                    let value = match part {
                        "application" => &row.application,
                        "device" => device,
                        _ => &row.host,
                    };
                    if !value.is_empty() {
                        values.insert(value.to_owned());
                    }
                }
                let mut options = div()
                    .ml(px(8.))
                    .pl(px(8.))
                    .border_l_1()
                    .border_color(c.line);
                if values.is_empty() && part == "application" {
                    options = options.child(
                        div()
                            .h(px(17.))
                            .text_color(c.muted)
                            .child(tr("暂无应用程序")),
                    );
                }
                for (i, key) in values.into_iter().enumerate() {
                    let checked = set.contains(&key);
                    let display = if part == "device"
                        && (key
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.is_loopback())
                            || self.status["host"] == key)
                    {
                        tr("本机").into()
                    } else {
                        key.clone()
                    };
                    if !query.is_empty()
                        && !display.to_lowercase().contains(&query)
                        && !key.to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    let tooltip = display.clone();
                    let toggle = move |v: &mut Self, cx: &mut Context<Self>| {
                        let set = match part {
                            "application" => &mut v.filters.applications,
                            "device" => &mut v.filters.devices,
                            _ => &mut v.filters.hosts,
                        };
                        if !set.remove(&key) {
                            set.insert(key.clone());
                        }
                        v.filter(cx);
                        v.persist();
                        cx.stop_propagation()
                    };
                    let click = toggle.clone();
                    options = options.child(
                        div()
                            .id((part, i))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .pl(px(7.))
                            .pr(px(5.))
                            .h(px(28.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(transparent_black())
                            .cursor_pointer()
                            .hover(move |s| s.bg(c.hover).border_color(c.focus))
                            .child(div().flex_1().truncate().child(display.clone()))
                            .child(
                                Checkbox::new("check")
                                    .small()
                                    .checked(checked)
                                    .accessibility_label(display)
                                    .on_change(cx.listener(move |v, _, _, cx| toggle(v, cx))),
                            )
                            .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
                            .on_click(cx.listener(move |v, _, _, cx| click(v, cx))),
                    );
                }
                items = items.child(options);
            }
        }
        side.child(items)
    }
}

struct ColumnResize(String);
#[derive(Clone)]
struct ColumnMove(EntityId, usize, String);
impl Render for ColumnMove {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        div()
            .rounded(px(4.))
            .bg(c.chrome)
            .border_1()
            .border_color(c.line)
            .shadow_md()
            .px(px(8.))
            .py(px(4.))
            .opacity(0.76)
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.2.clone())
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
