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

fn day_label(value: &str, today: chrono::NaiveDate) -> String {
    use chrono::{Datelike, NaiveDate};
    let Ok(day) = value.parse::<NaiveDate>() else {
        return value.into();
    };
    let en = ENGLISH.get();
    let month_day = day.format(if en { "%b %-d" } else { "%-m月%-d日" });
    let prefix = match (today - day).num_days() {
        0 => Some(tr("今天")),
        1 => Some(tr("昨天")),
        _ => None,
    };
    if day.year() != today.year() {
        return if let Some(prefix) = prefix {
            format!("{prefix} · {value}")
        } else {
            value.into()
        };
    }
    if let Some(prefix) = prefix {
        format!("{prefix} · {month_day}")
    } else if en {
        format!("{month_day} · {}", day.format("%a"))
    } else {
        let week = ["一", "二", "三", "四", "五", "六", "日"];
        format!(
            "{month_day} 周{}",
            week[day.weekday().num_days_from_monday() as usize]
        )
    }
}

fn grouped_count(total: u64) -> String {
    let mut count = total.to_string();
    let len = count.len();
    for i in (3..len).step_by(3) {
        count.insert(len - i, ',');
    }
    count
}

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

fn replay_options(rows: usize, fields: [&str; 3]) -> Result<[usize; 3], &'static str> {
    let [Ok(count), Ok(delay), Ok(interval)] = fields.map(str::parse::<usize>) else {
        return Err("请输入整数");
    };
    if rows == 0 || count == 0 || count > 100 / rows || delay > 60_000 || interval > 60_000 {
        return Err("一次可重放 1 至 100 条请求，开始延迟和间隔均可为 0 至 60000 毫秒");
    }
    Ok([count, delay, interval])
}

impl Capture {
    pub(super) fn modal(
        &mut self,
        name: &'static str,
        initial: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::WindowExt;
        let (action, values): (_, &[(&str, &str)]) = match name {
            "重放所选…" => (
                "开始重放",
                &[
                    ("每条请求的发送次数", "1"),
                    ("开始延迟（毫秒）", "0"),
                    ("请求间隔（毫秒）", "0"),
                ],
            ),
            "查看 URL" => ("复制 URL", &[("完整 URL", initial)]),
            "重命名标签" => ("确定", &[("名称", initial)]),
            "保存搜索" => ("保存", &[("名称", initial)]),
            "导入搜索" => ("导入", &[("搜索条件分享内容", initial)]),
            _ => return,
        };
        let fields: Vec<_> = values
            .iter()
            .map(|&(label, value)| {
                (
                    label,
                    cx.new(|cx| InputState::new(w, cx).default_value(value.to_owned())),
                )
            })
            .collect();
        let first = fields[0].1.clone();
        let view = cx.weak_entity();
        let error = std::rc::Rc::new(Cell::new(None));
        w.open_dialog(cx, move |d, w, cx| {
            let c = Colors::new(w);
            let form = crate::chrome::style_dialog(d, w, cx, false)
                .width(px(480.))
                .title(tr(name))
                .children(fields.iter().map(|(label, input)| {
                    div().flex().flex_col().gap(px(4.)).child(tr(label)).child(
                        Input::new(input)
                            .aria_label(tr(label))
                            .small()
                            .h(px(30.))
                            .bg(c.surface)
                            .readonly(name == "查看 URL"),
                    )
                }))
                .when_some(error.get(), |d, message| {
                    d.child(div().text_color(c.bad).child(tr(message)))
                });
            let view = view.clone();
            let error = error.clone();
            let fields = fields.clone();
            crate::chrome::confirmation(form, action, false, move |_, w, cx| {
                let values: Vec<_> = fields
                    .iter()
                    .map(|(_, input)| input.read(cx).value().to_string())
                    .collect();
                match view.update(cx, |v, cx| v.accept(name, &values, cx)) {
                    Ok(Err(message)) => {
                        error.set(Some(message));
                        w.refresh();
                        false
                    }
                    _ => true,
                }
            })
        });
        first.update(cx, |input, cx| input.focus(w, cx));
    }

    fn accept(
        &mut self,
        name: &str,
        v: &[String],
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        match name {
            "重放所选…" => {
                let ids = self
                    .rows
                    .selection()
                    .iter()
                    .map(|r| &r.id)
                    .collect::<Vec<_>>();
                let [count, delay, interval] = replay_options(ids.len(), [&v[0], &v[1], &v[2]])?;
                self.client.send(json!({"type":"repeat_captures","ids":ids,"count":count,"delay":delay,"interval":interval}));
            }
            "查看 URL" => cx.write_to_clipboard(ClipboardItem::new_string(v[0].clone())),
            "重命名标签" => {
                if v[0].trim().is_empty() {
                    return Err("请输入名称");
                }
                if self.group != "default" {
                    self.spaces[&self.group]["name"] = json!(v[0].trim());
                    self.persist();
                    cx.notify();
                }
            }
            "保存搜索" => {
                let name = v[0].trim();
                if name.is_empty()
                    || name.chars().count() > 80
                    || name.chars().any(char::is_control)
                {
                    return Err("搜索名称须为 1 到 80 个字符，且不能包含控制字符。");
                }
                if self.presets.get(name).is_some() {
                    return Err("已保存搜索中已有这个名称。");
                }
                if !self.filters.conditions.active() {
                    return Err("搜索须有有效条件，最多支持 32 行。");
                }
                self.client.send(json!({"type":"search_presets","action":"save","name":name,"conditions":self.filters.conditions}));
            }
            "导入搜索" => {
                if v[0].trim().is_empty() {
                    return Err("请输入搜索条件分享内容");
                }
                self.client
                    .send(json!({"type":"search_presets","action":"import","text":v[0]}));
            }
            _ => {}
        }
        Ok(())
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
            "repeat" => self.modal("重放所选…", "", w, cx),
            "view-url" => {
                let url = row.url.clone();
                self.modal("查看 URL", &url, w, cx)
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
                    cx.emit(Navigate("library", json!("compare")))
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
                crate::menu_item(tr(label), !allowed(key, row, &selected), None).on_click(
                    move |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| this.perform(key, &record, w, cx));
                    },
                ),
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
                let width = if key == "date_id" {
                    132.
                } else {
                    COLS.iter()
                        .find(|col| col.0 == key)
                        .map_or(160., |col| col.2)
                };
                (width * (f32::from(crate::list_font()) / 14.).max(1.)).ceil()
            })
    }
    pub(super) fn cell(&self, key: &str, c: Colors) -> Div {
        div()
            .pl(px(7.))
            .pr(px(6.))
            .h_full()
            .text_size(crate::list_font())
            .line_height(crate::list_height() - px(3.))
            .border_r_1()
            .border_color(c.line)
            .truncate()
            .min_w_0()
            .w_full()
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
    ) -> Stateful<Div> {
        let row = &self.rows.entries[self.rows.visible[index]];
        let active = self.rows.current.as_ref() == Some(&row.id);
        let record = row.id.clone();
        let state = status_color(row, c);
        div()
            .id(("row", index))
            .when(active, |e| e.track_focus(&self.focus))
            .relative()
            .w_full()
            .h(crate::list_height() - px(2.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(c.line)
            .bg(if self.marked.contains(&row.id) {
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
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(5.))
                    .border_color(c.focus)
                    .when(
                        active && self.focus.is_focused(w) && w.last_input_was_keyboard(),
                        |e| e.border_2(),
                    ),
            )
    }
    fn data_cell(&self, row: &Row, key: &str, i: usize, c: Colors) -> impl IntoElement + use<> {
        let value = if key == "live_id" && self.history_mode {
            match (&row.history_date, row.history_id) {
                (Some(date), Some(id)) if self.date.is_none() => format!("{date} / {id}"),
                (_, Some(id)) => id.to_string(),
                _ => "—".into(),
            }
        } else {
            cell_text(row, key)
        };
        let value = SharedString::from(value);
        let cell = self
            .cell(key, c)
            .id(("cell", i))
            .when(matches!(key, "live_id" | "icon" | "status"), |e| {
                e.text_center()
            })
            .when(key == "status", |e| e.text_color(status_color(row, c)))
            .when(key == "live_id" && row.rule_hit, |e| {
                e.relative().child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top_0()
                        .text_color(if row.rule_changes.is_empty() {
                            c.json[0]
                        } else {
                            c.ok
                        })
                        .child("●"),
                )
            });
        let cell = match key {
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
            "interceptors" if !row.interceptors.is_empty() => cell
                .flex()
                .items_center()
                .gap(px(5.))
                .children(row.interceptors.iter().map(|s| {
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
                })),
            _ => cell.child(value.clone()),
        };
        let value = if key == "live_id" && row.rule_hit {
            SharedString::from(rule_lines(row, None, None).join("\n"))
        } else {
            value
        };
        cell.when(value != "—", |e| {
            e.tooltip(move |w, cx| Tooltip::new(value.clone()).build(w, cx))
        })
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
    fn heading(&self, index: usize, c: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let key = &self.visible_columns[index];
        let order = COLS.iter().position(|col| col.0 == key);
        let bounds = ScrollHandle::new();
        self.cell(key, c)
            .id(("column", index))
            .track_scroll(&bounds)
            .focusable()
            .focus_visible(move |s| s.border_2().border_color(c.focus))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                let k = &e.keystroke;
                match k.key.as_str() {
                    "left" if k.modifiers.alt => v.move_column(index, index.saturating_sub(1), cx),
                    "right" if k.modifiers.alt => v.move_column(index, index + 1, cx),
                    "contextmenu" | "menu" | "f10" if k.key != "f10" || k.modifiers.shift => {
                        v.picker = Some(bounds.bounds().bottom_left());
                        w.focus(&v.focus, cx);
                        cx.notify()
                    }
                    "escape" if cx.stop_active_drag(w) => {}
                    _ => return,
                }
                cx.stop_propagation()
            }))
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
            .child(div().min_w_0().truncate().child(self.column_title(key)))
            .tooltip({
                let title = self.column_title(key);
                move |w, cx| Tooltip::new(title.clone()).build(w, cx)
            })
            .when_some(order, |el, i| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(c.hover))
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
                        v.grid.update(cx, |g, cx| g.scroll_to_row(0, cx));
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
                    follow: Default::default(),
                },
                w,
                cx,
            )
            .multiple(true)
            .row_selectable(false)
            .col_selectable(false)
            .col_movable(true)
        });
        cx.subscribe(&grid, |v, g, event: &TableEvent, cx| {
            if let TableEvent::MoveColumn(from, to) = event {
                v.move_column(*from, *to, cx);
            } else if let TableEvent::ColumnWidthsChanged(widths) = event {
                for ((col, fill), width) in g.read(cx).delegate().columns.iter().zip(widths) {
                    if !fill || *width != col.width {
                        let key = v.width_key(col.key.as_ref());
                        v.columns["widths"][key] = json!(f32::from(*width).round() as u64);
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
            let scroll = g.vertical_scroll_handle.clone();
            let data = g.delegate_mut();
            let rows = self.rows.visible.len();
            if !self.history_mode {
                let offset = -scroll.0.borrow().base_handle.offset().y;
                if data
                    .follow
                    .update(scroll.is_scrolled_to_end(), offset, data.rows, rows)
                {
                    scroll.scroll_to_bottom();
                }
            }
            data.colors = c;
            data.rows = rows;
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
                                .movable(true)
                                .width(px(if fill { 64. } else { width }))
                                .min_width(px(40.))
                                .max_width(px(1600.)),
                            fill,
                        )
                    })
                    .collect();
                g.refresh(cx);
            }
            // Check the selected rows first so scrolling doesn't scan the whole capture.
            let selected = g.selected_rows(cx);
            let in_sync = selected.len() == self.rows.selected.len()
                && selected.iter().all(|&i| {
                    self.rows
                        .visible
                        .get(i)
                        .is_some_and(|&n| self.rows.selected.contains(&self.rows.entries[n].id))
                });
            if !in_sync
                && !selected
                    .into_iter()
                    .eq(self.rows.selected_indices().take(g.delegate().rows))
            {
                g.set_selected_rows(self.rows.selected_indices(), cx);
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
            .bg(c.surface)
            .border_1()
            .border_color(c.line)
            .rounded(px(8.))
            .shadow_lg()
            .p(px(8.))
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    v.picker = None;
                    w.focus(&v.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_mouse_down_out(cx.listener(|v, e: &MouseDownEvent, _, cx| {
                // The trigger handles the whole click, including dismissal.
                if v.picker_button.bounds().contains(&e.position) {
                    return;
                }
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
                        row_button("picker-close", "\u{e5cd}", tr("关闭列选项").into()).on_click(
                            cx.listener(|v, _, w, cx| {
                                v.picker = None;
                                w.focus(&v.focus, cx);
                                cx.notify()
                            }),
                        ),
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
            let group = gpui_kit::component::collapsible::Collapsible::new()
                .open(open)
                .child(
                    list_item(("column-group", i))
                        .px(px(4.))
                        .border_t_1()
                        .border_color(c.line)
                        .accessibility_label(tr(title))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .items_center()
                                .child(crate::disclosure_icon(open))
                                .child(tr(title)),
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.column_groups[i] = !open;
                            cx.notify()
                        })),
                );
            if !open {
                menu = menu.child(group);
                continue;
            }
            if !range.is_empty() {
                menu = menu.child(group.content(choices(range)));
                continue;
            }
            let mut headers = div().child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .w(px(if ENGLISH.get() { 168. } else { 96. }))
                            .flex_none()
                            .child(crate::settings::choice(
                                "头部信息",
                                if self.response_header {
                                    "response"
                                } else {
                                    "request"
                                },
                                vec![
                                    ("request".into(), tr("请求头").into()),
                                    ("response".into(), tr("响应头").into()),
                                ],
                                None,
                                false,
                                cx,
                                |v, key, _, _| v.response_header = key == "response",
                            )),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.header_name)
                                .bg(c.surface)
                                .small()
                                .h(px(26.))
                                .aria_label(tr("头部名称")),
                        ),
                    )
                    .child(
                        Button::new("add")
                            .small()
                            .h(px(26.))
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
                headers = headers.child(
                    div()
                        .text_color(c.bad)
                        .child(tr("请输入有效的 HTTP 头部名称")),
                )
            }
            for (side, name) in COMMON_HEADERS {
                headers = headers.child(self.column_choice(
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
                    headers = headers.child(self.column_choice(
                        format!("{side}:{}", name.to_ascii_lowercase()),
                        true,
                        true,
                        c,
                        cx,
                    ));
                }
            }
            menu = menu.child(group.content(headers));
        }
        deferred(
            anchored()
                .position(pos)
                .snap_to_window_with_margin(px(4.))
                .child(menu.overflow_y_scrollbar()),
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
            .hover(move |s| s.bg(c.hover))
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
                    row_button(
                        SharedString::from(format!("remove-{key}")),
                        "\u{e5cd}",
                        format!("{} {title}", tr("移除")),
                    )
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
            if self.show_detail {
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
                "c" if !k.modifiers.shift && base::TextSelection::has_selection(w, cx) => return,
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
                "x" if !self.history_mode
                    && !e.is_held
                    && k.modifiers == Self::clear_key().modifiers =>
                {
                    self.clear()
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
            .position(|&n| Some(&self.rows.entries[n].id) == self.rows.current.as_ref());
        let page = self.grid.read(cx).visible_range().rows().len().max(1);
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
        cx.stop_propagation();
    }

    fn paths(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let (nodes, members) = path_nodes(&self.rows.entries, &self.filters, &self.expanded_paths);
        let height = crate::list_height() * nodes.len() as f32;
        self.path_tree.update(cx, |tree, cx| {
            tree.set_items(crate::directory_items(nodes), cx)
        });
        let view = cx.weak_entity();
        let menu_view = view.clone();
        let members = std::rc::Rc::new(members);
        let menu_members = members.clone();
        let tree = gpui_kit::component::tree::tree(&self.path_tree, move |i, entry, _, _, cx| {
            let key = entry.item().id.to_string();
            let item = crate::list_row(i)
                .py_0()
                .pl(px(4. + entry.depth() as f32 * 16.))
                .pr(px(4.))
                .cursor_pointer();
            let label = div().flex_1().truncate().child(entry.item().label.clone());
            let Some(ids) = members.get(&key) else {
                let id = key.trim_start_matches('#').to_owned();
                let weak = view.clone();
                let url = view
                    .upgrade()
                    .and_then(|v| {
                        let rows = &v.read(cx).rows;
                        rows.positions
                            .get(&id)
                            .map(|&i| rows.entries[i].url.clone())
                    })
                    .unwrap_or_default();
                return item
                    .child(label)
                    .tooltip(move |w, cx| Tooltip::new(url.clone()).build(w, cx))
                    .on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |v, cx| v.open_path(&id, w, cx));
                    });
            };
            let v = view.upgrade().unwrap();
            let filters = &v.read(cx).filters;
            let prefix = format!("{key}/");
            let mixed = filters.paths.keys().any(|p| p.starts_with(&prefix));
            let tip = display_url(&key);
            let weak = view.clone();
            let check = Checkbox::new(("path-check", i))
                .small()
                .checked(filters.path_checked(&key))
                .accessibility_label(tip.clone())
                .indeterminate(mixed)
                .on_change(move |on, _, cx| {
                    cx.stop_propagation();
                    let _ = weak.update(cx, |v, cx| {
                        v.filters.set_path(key.clone(), *on);
                        v.filter(cx);
                        v.persist();
                    });
                });
            item.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(entry.is_folder(), |row| {
                        row.child(crate::folder_icon(entry.is_expanded()))
                    })
                    .child(label)
                    .child(check),
            )
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .when(!entry.is_folder(), |item| {
                let id = ids[0].clone();
                let weak = view.clone();
                item.on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |v, cx| v.open_path(&id, w, cx));
                })
            })
        })
        .scroll_bounce(false)
        .context_menu(move |_, entry, m, w, cx| {
            let Some(ids) = menu_members.get(entry.item().id.as_ref()) else {
                return m;
            };
            let m = m.max_h((w.viewport_size().height - px(20.)).max(px(30.)));
            menu_view
                .update(cx, |v, cx| {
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
        div()
            .ml(px(8.))
            .pl(px(8.))
            .border_l_1()
            .border_color(c.line)
            .flex_none()
            .h(height)
            .child(tree)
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
            self.grid.update(cx, |g, cx| g.scroll_to_row(i, cx));
            w.focus(&self.focus, cx);
        }
    }
    pub(super) fn confirm_deletion(
        &mut self,
        plan: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::WindowExt;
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
        w.open_dialog(cx, move |alert, _, _| {
            let ok = complete.clone();
            let cancel = complete.clone();
            crate::chrome::confirmation(
                alert
                    .width(px(400.))
                    .title(tr("删除历史记录"))
                    .child(message.clone()),
                "删除",
                true,
                move |_, _, _| {
                    ok(true);
                    true
                },
            )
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
                        .map(|day| day.date.clone()),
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
            self.rail_date = date;
            cx.emit(Navigate("history_document", json!(self.rail_date)))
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
            .pl(px(8.))
            .pr(component::scroll::Scrollbar::width() + px(4.));
        let mut side = column().bg(c.side).border_r_1().border_color(c.line);
        if self.history_mode {
            let count = self.selected_dates.len();
            let batch =
                count > 1 || count == 1 && self.rail_date.as_ref() != self.selected_dates.first();
            let title = if batch {
                tr("已选 {0} 天").replace("{0}", &count.to_string())
            } else {
                tr("全部历史").to_owned()
            };
            side = side.child(
                strip(c).h(px(37.)).gap(px(4.)).border_b_0()
                    .child(div().flex_1().min_w_0().truncate().text_size(crate::ui_font() + px(1.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .when(self.dates_request != 0 && !self.dates.is_empty(), |s| s.child(sidebar_spinner(c)))
                    .when(batch, |s| s
                        .child(row_button("delete-dates", "\u{e872}", tr("删除所选").into())
                            .on_click(cx.listener(|v, _, _, _| {
                                v.client.send(json!({"type":"prepare_history_delete","dates":v.selected_dates}))
                            })))
                        .child(row_button("cancel-dates", "\u{e5cd}", tr("退出多选").into())
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.selected_dates = v.rail_date.iter().cloned().collect();
                                v.date_anchor = None;
                                cx.notify();
                            })))),
            );
            let mut days = div()
                .id("dates")
                .focusable()
                .flex()
                .flex_col()
                .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                    let k = &e.keystroke;
                    if (k.modifiers.control || k.modifiers.platform) && k.key == "a" {
                        v.selected_dates = v.dates.iter().map(|d| d.date.clone()).collect();
                        cx.stop_propagation();
                        cx.notify()
                    }
                }))
                .child(
                    list_item("all-dates")
                        .selected(self.rail_date.is_none() && count == 0)
                        .accessibility_label(tr("全部日期"))
                        .child(tr("全部日期"))
                        .on_click(cx.listener(|v, e, _, cx| v.select_date(0, None, e, cx))),
                )
                .child(div().my(px(4.)).h(px(1.)).bg(c.line));
            let today = chrono::Local::now().date_naive();
            if self.dates_request != 0 && self.dates.is_empty() {
                days = days.child(sidebar_loading(c));
            } else if let Some(error) = &self.dates_error {
                days = days.child(sidebar_error(c, error, cx, |v, cx| v.load_dates(cx)));
            } else if self.dates.is_empty() {
                days = days.child(
                    div()
                        .p(px(8.))
                        .text_color(c.muted)
                        .child(tr("暂无历史记录")),
                );
            }
            for (i, d) in self.dates.iter().enumerate() {
                let date = d.date.as_str();
                let selected = self.selected_dates.contains(date);
                let label = day_label(date, today);
                let total = grouped_count(d.total as u64);
                let day = date.to_owned();
                let date = day.clone();
                let client = self.client.clone();
                days = days.child(
                    list_item(("day", i))
                        .selected(selected)
                        .accessibility_label(format!("{day}  {total}"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .gap(px(6.))
                                .text_size(crate::list_font())
                                .child(div().flex_1().min_w_0().truncate().child(label))
                                .child(div().flex_none().text_color(c.muted).child(total)),
                        )
                        .on_click(cx.listener(move |v, e, _, cx| {
                            v.select_date(i, Some(day.clone()), e, cx)
                        }))
                        .context_menu(move |menu, _, _| {
                            let client = client.clone();
                            let date = date.clone();
                            menu.item(menu_item(tr("删除当天历史"), false, None).on_click(
                                move |_, _, _| {
                                    client.send(
                                        json!({"type":"prepare_history_delete","dates":[date]}),
                                    )
                                },
                            ))
                        }),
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
                            .aria_label(tr("搜索设备、应用程序和域名"))
                            .h(px(30.))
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
                let group = gpui_kit::component::collapsible::Collapsible::new()
                    .open(!collapsed)
                    .child(
                        crate::list_item(("group", index))
                            .accessibility_label(tr(label))
                            .px(px(4.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(crate::disclosure_icon(!collapsed))
                                    .child(div().flex_1().child(tr(label)))
                                    .when(count > 0, |e| {
                                        e.child(
                                            Button::new(("clear-facet", index))
                                                .xsmall()
                                                .bg(c.selected)
                                                .label(count.to_string())
                                                .tooltip(format!("{} {}", tr("清空"), tr(label)))
                                                .accessibility_label(format!(
                                                    "{} {} ({count})",
                                                    tr("清空"),
                                                    tr(label)
                                                ))
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    match part {
                                                        "application" => {
                                                            v.filters.applications.clear()
                                                        }
                                                        "device" => v.filters.devices.clear(),
                                                        "path" => v.filters.paths.clear(),
                                                        _ => v.filters.hosts.clear(),
                                                    }
                                                    v.filter(cx);
                                                    v.persist();
                                                    cx.stop_propagation()
                                                })),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if !v.collapsed.remove(part) {
                                    v.collapsed.insert(part);
                                }
                                cx.notify()
                            })),
                    );
                if collapsed {
                    items = items.child(group);
                    continue;
                }
                if part == "path" {
                    items = items.child(group.content(self.paths(c, cx)));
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
                    } else if part == "application" {
                        application_label(&key).to_owned()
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
                        crate::list_item((part, i))
                            .accessibility_label(display.clone())
                            .pl(px(7.))
                            .pr(px(5.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(div().flex_1().truncate().child(display.clone()))
                                    .child(
                                        Checkbox::new("check")
                                            .small()
                                            .checked(checked)
                                            .accessibility_label(display)
                                            .on_change(
                                                cx.listener(move |v, _, _, cx| toggle(v, cx)),
                                            ),
                                    ),
                            )
                            .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
                            .on_click(cx.listener(move |v, _, _, cx| click(v, cx))),
                    );
                }
                items = items.child(group.content(options));
            }
        }
        side.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .child(items)
                .vertical_scrollbar(scroll),
        )
    }
}

fn path_nodes(
    entries: &[Row],
    filters: &Filters,
    expanded_paths: &BTreeSet<String>,
) -> (Vec<(usize, crate::TreeItem)>, HashMap<String, Vec<String>>) {
    let mut groups = HashMap::<String, Vec<&Row>>::new();
    for row in entries
        .iter()
        .filter(|r| !r.host.is_empty() && filters.facets_match(r))
    {
        let path = path_key(row);
        for end in path.match_indices('/').map(|(i, _)| i).chain([path.len()]) {
            let key = &path[..end];
            groups.entry(key.to_owned()).or_default().push(row);
            if !expanded_paths.contains(key) {
                break;
            }
        }
    }
    // A sibling such as /a-b must follow the entire /a subtree.
    let mut groups = groups.into_iter().collect::<Vec<_>>();
    groups.sort_by(|(a, _), (b, _)| a.split('/').cmp(b.split('/')));
    let mut nodes = Vec::new();
    let mut members = HashMap::new();
    for (key, rows) in groups {
        let depth = key.matches('/').count();
        let leaf = depth > 0 && rows.len() == 1 && path_key(rows[0]) == key;
        let expanded = expanded_paths.contains(&key);
        let label = display_url(key.rsplit('/').next().unwrap_or_default());
        nodes.push((
            depth,
            crate::TreeItem::new(key.clone(), label)
                .folder(!leaf)
                .expanded(expanded),
        ));
        if expanded && !leaf {
            for row in rows.iter().filter(|r| path_key(r) == key) {
                let label = format!("{} #{}", row.method, row.live_id.unwrap_or_default());
                nodes.push((
                    depth + 1,
                    crate::TreeItem::new(format!("#{}", row.id), label),
                ));
            }
        }
        members.insert(key, rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>());
    }
    (nodes, members)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_~|".contains(&b) || b == 96)
}
#[cfg(test)]
mod tests {
    use super::{Filters, FollowBottom, Row, day_label, grouped_count, path_nodes, px, valid_name};
    #[test]
    fn replay_checks_the_whole_selection_before_closing_the_dialog() {
        use super::replay_options;
        assert_eq!(replay_options(4, ["25", "0", "60000"]), Ok([25, 0, 60000]));
        assert!(replay_options(4, ["26", "0", "0"]).is_err());
        assert!(replay_options(0, ["1", "0", "0"]).is_err());
        for fields in [
            ["0", "0", "0"],
            ["a", "0", "0"],
            ["1", "60001", "0"],
            ["1", "0", "60001"],
        ] {
            assert!(replay_options(1, fields).is_err());
        }
    }

    #[test]
    fn path_tree_keeps_siblings_separate_and_duplicate_requests_reachable() {
        let entries = ["a-b", "a/item", "a/item"]
            .into_iter()
            .enumerate()
            .map(|(i, path)| Row {
                id: i.to_string(),
                host: "example.test".into(),
                url: format!("https://example.test/{path}"),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let expanded = ["example.test", "example.test/a", "example.test/a/item"]
            .map(String::from)
            .into();
        let (nodes, members) = path_nodes(&entries, &Filters::default(), &expanded);
        let tree = crate::directory_items(nodes);
        assert_eq!(tree[0].children.len(), 2);
        assert_eq!(tree[0].children[0].children[0].children.len(), 2);
        assert_eq!(members["example.test/a"], ["1", "2"]);
        assert_eq!(members["example.test/a-b"], ["0"]);
    }
    #[test]
    fn live_follow_requires_a_scroll_and_stops_as_soon_as_the_user_leaves_the_end() {
        let mut follow = FollowBottom::default();
        assert!(!follow.update(None, px(0.), 0, 4));
        assert!(!follow.update(None, px(0.), 4, 40));
        assert!(!follow.update(Some(false), px(80.), 40, 41));
        assert!(!follow.update(Some(true), px(60.), 41, 42));
        assert!(follow.update(Some(true), px(86.), 42, 44));
        assert!(follow.update(Some(true), px(138.), 44, 45));
        assert!(!follow.update(Some(false), px(163.), 45, 46));
        assert!(follow.update(Some(true), px(190.), 46, 47));
    }

    #[test]
    fn history_dates_and_counts() {
        let today = "2026-01-01".parse().unwrap();
        assert_eq!(day_label("2026-01-01", today), "今天 · 1月1日");
        assert_eq!(day_label("2025-12-31", today), "昨天 · 2025-12-31");
        assert_eq!(day_label("2026-01-04", today), "1月4日 周日");
        assert_eq!(grouped_count(999), "999");
        assert_eq!(grouped_count(1_023_456), "1,023,456");
    }

    #[test]
    fn header_names() {
        assert!(valid_name("X-Request-ID"));
        for bad in ["", "X:foo", "Foo bar", "X\r\nY"] {
            assert!(!valid_name(bad))
        }
    }
}

pub(super) struct Grid {
    view: WeakEntity<Capture>,
    colors: Colors,
    columns: Vec<(Column, bool)>,
    rows: usize,
    follow: FollowBottom,
}

#[derive(Default)]
struct FollowBottom {
    active: bool,
    offset: Pixels,
}
impl FollowBottom {
    // Read the previous layout before appending. Shrinking a list can also clamp it to the end.
    fn update(&mut self, end: Option<bool>, offset: Pixels, old_rows: usize, rows: usize) -> bool {
        if old_rows > 0 {
            match end {
                Some(true) if offset > self.offset => self.active = true,
                Some(false) => self.active = false,
                _ => {}
            }
        }
        self.offset = offset;
        self.active && rows > old_rows
    }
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
        w: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let m = m.max_h((w.viewport_size().height - px(20.)).max(px(30.)));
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
        v.data_cell(row, key, j, self.colors)
    }
}
