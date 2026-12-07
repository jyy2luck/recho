use super::{Content, FormattedJson, RawBody, TextRows, formatted_json, hex_row, raw_text};
use crate::{BodyFormat, files, theme::Theme, with_faster_vertical_scroll};
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use serde_json::Value;
use std::{borrow::Cow, collections::HashSet, time::Duration};
use tokio::sync::oneshot;

pub type SaveHandle = oneshot::Receiver<Result<bool, String>>;

const COPY_FEEDBACK_DURATION: Duration = Duration::from_millis(1500);
pub(crate) const ACTION_HEIGHT: f32 = 25.0;

#[derive(Default)]
pub struct View {
    search: Search,
    tree: Option<Result<Tree, String>>,
    pretty: Option<Result<FormattedJson, String>>,
    pub(crate) raw: RawBody,
    raw_message: Option<String>,
}

impl View {
    fn body_format(
        &mut self,
        content: &Content,
        selected_format: Option<BodyFormat>,
    ) -> BodyFormat {
        if matches!(content, Content::Binary(_)) {
            return BodyFormat::Hex;
        }
        selected_format.unwrap_or_else(|| {
            if self
                .pretty
                .get_or_insert_with(|| prepare_json(content.bytes()))
                .is_ok()
            {
                BodyFormat::Json
            } else {
                BodyFormat::Raw
            }
        })
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        selected_format: &mut Option<BodyFormat>,
        content: &Content,
        notice: Option<&str>,
        raw_head: Option<&str>,
        mime: &str,
        saving: &mut Option<(crate::Phase, SaveHandle)>,
    ) {
        let bytes = content.bytes();
        let is_text = matches!(content, Content::Text { .. });
        let mut format = if raw_head.is_some() {
            BodyFormat::Raw
        } else {
            self.body_format(content, *selected_format)
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (option, label) in [
                (BodyFormat::Json, "JSON"),
                (BodyFormat::Tree, "Tree"),
                (BodyFormat::Raw, "Raw"),
                (BodyFormat::Hex, "Hex"),
            ]
            .into_iter()
            .filter(|_| raw_head.is_none())
            {
                if ui
                    .add_enabled(
                        is_text || option == BodyFormat::Hex,
                        egui::Button::selectable(format == option, label)
                            .min_size(egui::vec2(35.0, 25.0)),
                    )
                    .clicked()
                {
                    *selected_format = Some(option);
                    format = option;
                }
            }
            let tree = (format == BodyFormat::Tree).then(|| {
                self.tree
                    .get_or_insert_with(|| parse_json(bytes).map(Tree::new))
            });
            let (can_expand, can_collapse) = tree
                .as_ref()
                .and_then(|tree| tree.as_ref().ok())
                .map_or((false, false), |tree| {
                    let expanded = if tree.expanded_by_default {
                        tree.branch_count - tree.toggled.len()
                    } else {
                        tree.toggled.len()
                    };
                    (expanded < tree.branch_count, expanded > 0)
                });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save_title = if notice.is_some() {
                    "保存正文预览"
                } else {
                    "保存正文"
                };
                if action(
                    ui,
                    "\u{e2c4}",
                    save_title,
                    saving.is_none() && !bytes.is_empty(),
                )
                .clicked()
                {
                    *saving = Some((
                        crate::Phase::Response,
                        save_response(ui.ctx(), content, mime, notice.is_some()),
                    ));
                }
                let json = if format == BodyFormat::Json {
                    self.pretty
                        .get_or_insert_with(|| prepare_json(bytes))
                        .as_ref()
                        .ok()
                } else {
                    None
                };
                let copy_title = match (format, is_text, notice.is_some()) {
                    (BodyFormat::Json, _, _) => "复制格式化 JSON",
                    (_, false, _) => "复制十六进制正文",
                    (_, true, true) => "复制正文预览",
                    (_, true, false) => "复制正文",
                };
                copy(
                    ui,
                    copy_title,
                    !bytes.is_empty() && (format != BodyFormat::Json || json.is_some()),
                    || clipboard_text(content, json),
                );
                if raw_head.is_none() {
                    let collapse = action(ui, "\u{e5d6}", "收起全部节点", can_collapse).clicked();
                    let expand = action(ui, "\u{e5d7}", "展开全部节点", can_expand).clicked();
                    if let Some(Ok(tree)) = tree
                        && (collapse || expand)
                    {
                        tree.expanded_by_default = expand;
                        tree.toggled.clear();
                        tree.rebuild_visible();
                    }
                }
                self.search.button(ui, "搜索正文", !bytes.is_empty());
            });
        });
        if raw_head.is_none() {
            ui.add_space(3.0);
            ui.separator();
            ui.add_space(3.0);
        }
        if self.search.open {
            self.search.controls(ui);
        }
        if let Some(notice) = notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice);
        }
        if let Some(head) = raw_head {
            self.show_raw_message(ui, head, content, false);
            return;
        }
        with_faster_vertical_scroll(ui, |ui| match format {
            BodyFormat::Tree => match self.tree.as_mut().expect("tree format was prepared") {
                Ok(tree) => tree.show(ui, &mut self.search),
                Err(error) => {
                    self.search.refresh(format, |_| Vec::new());
                    ui.weak(error.as_str());
                }
            },
            BodyFormat::Json => match self.pretty.get_or_insert_with(|| prepare_json(bytes)) {
                Ok(json) => {
                    self.search.refresh_text(format, &json.text, &json.index);
                    let (scroll, _) = self.search.scroll_area(ui, format);
                    json.show(ui, scroll, self.search.active());
                }
                Err(error) => {
                    self.search.refresh(format, |_| Vec::new());
                    ui.weak(error.as_str());
                }
            },
            BodyFormat::Raw => {
                if let Content::Text { text, .. } = content {
                    show_text(ui, &mut self.raw, &mut self.search, text, 0);
                }
            }
            BodyFormat::Hex => {
                let count = bytes.len().div_ceil(16);
                self.search.refresh(format, |query| {
                    (0..count)
                        .filter(|&row| hex_row(bytes, row).to_ascii_lowercase().contains(query))
                        .collect()
                });
                let (scroll, height) = self.search.scroll_area(ui, format);
                scroll.show_rows(ui, height, count, |ui, range| {
                    for row in range {
                        self.search.label(ui, row, hex_row(bytes, row));
                    }
                });
            }
        });
    }

    pub(crate) fn show_raw_request(
        &mut self,
        ui: &mut egui::Ui,
        head: &str,
        content: &Content,
        notice: Option<&str>,
        saving: &mut Option<(crate::Phase, SaveHandle)>,
    ) {
        let enabled = !head.is_empty() || !content.bytes().is_empty();
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ACTION_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if action(ui, "\u{e2c4}", "保存原始请求", enabled && saving.is_none()).clicked()
                {
                    let name = if notice.is_some() {
                        "request-preview"
                    } else {
                        "request"
                    };
                    *saving = Some((
                        crate::Phase::Request,
                        save(
                            ui.ctx(),
                            request_text(head, content).into_bytes(),
                            "txt",
                            name,
                        ),
                    ));
                }
                copy(ui, "复制原始请求", enabled, || {
                    request_text(head, content)
                });
                self.search.button(ui, "搜索原始请求", enabled);
            },
        );
        if self.search.open {
            self.search.controls(ui);
        }
        if let Some(notice) = notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice);
        }
        self.show_raw_message(ui, head, content, true);
    }

    fn show_raw_message(
        &mut self,
        ui: &mut egui::Ui,
        head: &str,
        content: &Content,
        search_head: bool,
    ) {
        with_faster_vertical_scroll(ui, |ui| match content {
            Content::Text { text, .. } => {
                let separator = message_separator(head, content);
                let body_start = head.len() + separator.len();
                if self.raw_message.as_ref().is_none_or(|message| {
                    message.len() != body_start + text.len() || !message.starts_with(head)
                }) {
                    self.raw_message = Some(format!("{head}{separator}{text}"));
                    self.raw = RawBody::default();
                    self.search.format = None;
                }
                let message = self.raw_message.as_ref().unwrap();
                show_text(
                    ui,
                    &mut self.raw,
                    &mut self.search,
                    message,
                    if search_head { 0 } else { body_start },
                );
            }
            Content::Binary(bytes) => self.show_raw_binary(ui, head, bytes, search_head),
        });
    }

    fn show_raw_binary(&mut self, ui: &mut egui::Ui, head: &str, bytes: &[u8], search_head: bool) {
        let count = bytes.len().div_ceil(16);
        let body_start = if search_head { head.len() } else { 0 };
        self.search.refresh(BodyFormat::Hex, |query| {
            text_matches(&head[..body_start], 0, query)
                .chain(
                    (0..count)
                        .filter(|&row| hex_row(bytes, row).to_ascii_lowercase().contains(query))
                        .map(|row| row + body_start),
                )
                .collect()
        });
        let reveal = self.search.scroll_target();
        raw_scroll().show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            let font_height = ui.text_style_height(&egui::TextStyle::Monospace);
            if !head.is_empty() {
                let highlight = self
                    .search
                    .active()
                    .filter(|&offset| offset < body_start)
                    .map(|offset| line_range(head, offset));
                raw_text(
                    ui,
                    head,
                    highlight,
                    reveal.is_some_and(|offset| offset < body_start),
                );
                if count > 0 {
                    ui.add_space(font_height);
                }
            }
            let height = font_height + ui.spacing().item_spacing.y;
            let top = ui.next_widget_position().y;
            let view = viewport.translate(origin.to_vec2());
            let first = (((view.min.y - top) / height).floor() as usize).min(count);
            let last = (((view.max.y - top) / height).ceil() as usize + 1).min(count);
            let rows = |start: usize, end: usize| {
                egui::Rect::from_x_y_ranges(
                    ui.max_rect().x_range(),
                    top + start as f32 * height..=top + end as f32 * height,
                )
            };
            let visible = rows(first, last);
            if let Some(row) = reveal.and_then(|offset| offset.checked_sub(body_start)) {
                ui.scroll_to_rect(rows(row, row + 1), Some(egui::Align::Center));
            }
            ui.set_min_height(top - origin.y + count as f32 * height);
            ui.scope_builder(egui::UiBuilder::new().max_rect(visible), |ui| {
                ui.skip_ahead_auto_ids(first);
                for row in first..last {
                    self.search.label(ui, row + body_start, hex_row(bytes, row));
                }
            });
        });
    }
}

fn message_separator(head: &str, content: &Content) -> &'static str {
    if head.is_empty() || content.bytes().is_empty() {
        ""
    } else {
        "\r\n\r\n"
    }
}

pub(crate) fn request_text(head: &str, content: &Content) -> String {
    use std::fmt::Write;

    let mut text = format!("{head}{}", message_separator(head, content));
    match content {
        Content::Text { text: body, .. } => text.push_str(body),
        Content::Binary(bytes) => {
            for row in 0..bytes.len().div_ceil(16) {
                if row > 0 {
                    text.push_str("\r\n");
                }
                let _ = write!(text, "{}", hex_row(bytes, row));
            }
        }
    }
    text
}

pub(crate) fn clipboard_text(content: &Content, json: Option<&FormattedJson>) -> String {
    if let Some(json) = json {
        return json.text.clone();
    }
    match content {
        Content::Text { text, .. } => text.clone(),
        Content::Binary(bytes) => {
            use std::fmt::Write;
            let mut text = String::with_capacity(bytes.len() * 2);
            for byte in bytes {
                let _ = write!(text, "{byte:02x}");
            }
            text
        }
    }
}

pub(crate) fn prepare_json(bytes: &[u8]) -> Result<FormattedJson, String> {
    parse_json(bytes).and_then(|value| formatted_json(&value))
}

fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("结构化视图支持最多 8 MiB，完整正文可在 Raw / Hex 查看".into());
    }
    serde_json::from_slice(bytes).map_err(|error| format!("正文不是有效 JSON：{error}"))
}

pub fn action(ui: &mut egui::Ui, glyph: &str, title: &str, enabled: bool) -> egui::Response {
    action_button(ui, glyph, title, enabled).on_hover_text(title)
}

pub(crate) fn copy(ui: &mut egui::Ui, title: &str, enabled: bool, text: impl FnOnce() -> String) {
    let button = action_button(ui, "\u{e14d}", title, enabled);
    let now = ui.input(|input| input.time);
    let id = button.id.with("copied_until");
    if button.clicked() {
        ui.ctx().copy_text(text());
        ui.data_mut(|data| data.insert_temp(id, now + COPY_FEEDBACK_DURATION.as_secs_f64()));
    }
    let copied_until = ui.data(|data| data.get_temp(id)).unwrap_or(0.0);
    if now < copied_until {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(copied_until - now));
        egui::Tooltip::for_widget(&button).show(|ui| ui.label("已复制"));
    } else {
        button.on_hover_text(title);
    }
}

fn action_button(ui: &mut egui::Ui, glyph: &str, title: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(crate::workbench::icon(glyph).size(16.0))
            .min_size(egui::vec2(23.0, ACTION_HEIGHT))
            .frame_when_inactive(false),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, title));
    response
}

pub(crate) fn save_response(
    ctx: &egui::Context,
    content: &Content,
    mime: &str,
    preview: bool,
) -> SaveHandle {
    let extension = match mime {
        "application/json" => "json",
        "text/html" => "html",
        "text/css" => "css",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "application/pdf" => "pdf",
        _ if matches!(content, Content::Text { .. }) => "txt",
        _ => "bin",
    };
    let name = if preview {
        "response-preview"
    } else {
        "response"
    };
    save(ctx, content.bytes().to_vec(), extension, name)
}

pub(crate) fn save(
    ctx: &egui::Context,
    bytes: Vec<u8>,
    extension: &'static str,
    name: &str,
) -> SaveHandle {
    let pick = files::pick_named(extension, name.into(), ctx);
    let ctx = ctx.clone();
    let (send, result) = oneshot::channel();
    std::thread::spawn(move || {
        let saved = pick
            .blocking_recv()
            .map_err(|error| error.to_string())
            .and_then(|result| result)
            .and_then(|path| {
                if let Some(path) = path {
                    recho_core::native::write_local_file(&path, &bytes)?;
                    return Ok(true);
                }
                Ok(false)
            });
        let _ = send.send(saved);
        ctx.request_repaint();
    });
    result
}

#[derive(Default)]
struct Search {
    open: bool,
    focus: bool,
    query: String,
    last_query: String,
    format: Option<BodyFormat>,
    matches: Vec<usize>,
    current: usize,
    scroll: bool,
}

impl Search {
    fn button(&mut self, ui: &mut egui::Ui, title: &str, enabled: bool) {
        if action(ui, "\u{e8b6}", title, enabled).clicked() {
            self.open = !self.open;
            self.focus = self.open;
            if !self.open {
                self.query.clear();
            }
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("在正文中搜索")
                    .desired_width((ui.available_width() - 130.0).max(100.0)),
            );
            if self.focus {
                edit.request_focus();
                self.focus = false;
            }
            if edit.changed() {
                ui.ctx().request_repaint();
            }
            let enter = (edit.has_focus() || edit.lost_focus())
                && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if enter {
                edit.request_focus();
            }
            let has_matches = !self.matches.is_empty();
            ui.weak(format!(
                "{}/{}",
                if has_matches { self.current + 1 } else { 0 },
                self.matches.len()
            ));
            let prev = action(ui, "\u{e5ce}", "上一个匹配行", has_matches).clicked()
                || (enter && ui.input(|input| input.modifiers.shift));
            let next = action(ui, "\u{e5cf}", "下一个匹配行", has_matches).clicked() || enter;
            if has_matches && (prev || next) {
                let count = self.matches.len();
                self.current = (self.current + if prev { count - 1 } else { 1 }) % count;
                self.scroll = true;
            }
        });
    }

    fn refresh(&mut self, format: BodyFormat, find: impl FnOnce(&str) -> Vec<usize>) {
        if self.format == Some(format) && self.query == self.last_query {
            return;
        }
        self.format = Some(format);
        self.last_query.clone_from(&self.query);
        self.matches = if self.query.is_empty() {
            Vec::new()
        } else {
            find(&self.query.to_lowercase())
        };
        self.current = 0;
        self.scroll = !self.matches.is_empty();
    }

    fn active(&self) -> Option<usize> {
        self.matches.get(self.current).copied()
    }

    fn refresh_text(&mut self, format: BodyFormat, text: &str, index: &TextRows) {
        self.refresh(format, |query| {
            index
                .rows(text, 0..index.count)
                .enumerate()
                .filter_map(|(row, text)| text.to_lowercase().contains(query).then_some(row))
                .collect()
        });
    }

    fn scroll_target(&mut self) -> Option<usize> {
        std::mem::take(&mut self.scroll)
            .then(|| self.active())
            .flatten()
    }

    fn scroll_area(&mut self, ui: &egui::Ui, format: BodyFormat) -> (egui::ScrollArea, f32) {
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let scroll = egui::ScrollArea::both()
            .id_salt(("response_body", format))
            .min_scrolled_height(0.0)
            .auto_shrink([false, false]);
        let scroll = if let Some(row) = self.scroll_target() {
            scroll.vertical_scroll_offset(row as f32 * (height + ui.spacing().item_spacing.y))
        } else {
            scroll
        };
        (scroll, height)
    }

    fn label(&self, ui: &mut egui::Ui, row: usize, text: impl Into<String>) {
        let mut text = RichText::new(text).monospace();
        if self.active() == Some(row) {
            text = text.background_color(Theme::current_palette(ui.ctx()).selected);
        }
        ui.add(egui::Label::new(text).extend());
    }
}

fn raw_scroll() -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(("response_body", BodyFormat::Raw))
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
}

fn show_text(
    ui: &mut egui::Ui,
    raw: &mut RawBody,
    search: &mut Search,
    text: &str,
    body_start: usize,
) {
    search.refresh(BodyFormat::Raw, |query| {
        text_matches(text, body_start, query).collect()
    });
    let reveal = search.scroll_target().is_some();
    let highlight = search.active().map(|start| line_range(text, start));
    raw.show(ui, raw_scroll(), text, highlight, reveal);
}

fn text_matches<'a>(
    text: &'a str,
    mut offset: usize,
    query: &'a str,
) -> impl Iterator<Item = usize> + 'a {
    text[offset..]
        .split_inclusive('\n')
        .filter_map(move |line| {
            let start = offset;
            offset += line.len();
            line.to_lowercase().contains(query).then_some(start)
        })
}

fn line_range(text: &str, start: usize) -> std::ops::Range<usize> {
    start
        ..text[start..]
            .find('\n')
            .map_or(text.len(), |end| start + end)
}

enum Key {
    Root,
    Field(String),
    Index(usize),
}

impl Key {
    fn label(&self) -> Cow<'_, str> {
        match self {
            Self::Root => "$".into(),
            Self::Field(name) if name.is_empty() => r#""""#.into(),
            Self::Field(name) => name.as_str().into(),
            Self::Index(index) => index.to_string().into(),
        }
    }
}

struct Node {
    key: Key,
    value: Value,
    parent: Option<usize>,
    depth: u8,
    entries: usize,
    end: usize,
}

impl Node {
    fn label(&self) -> Cow<'_, str> {
        match &self.value {
            Value::Object(_) => format!("对象（{} 项）", self.entries).into(),
            Value::Array(_) => format!("数组（{} 项）", self.entries).into(),
            Value::String(text) if text.is_empty() => r#""""#.into(),
            Value::String(text) => text.as_str().into(),
            value => value.to_string().into(),
        }
    }
}

struct Tree {
    nodes: Vec<Node>,
    visible: Vec<usize>,
    toggled: HashSet<usize>,
    expanded_by_default: bool,
    branch_count: usize,
    key_width: Option<f32>,
}

const TREE_DEPTH_STEP: f32 = 14.0;
const TREE_KEY_INSET: f32 = 7.0;
const TREE_ARROW_WIDTH: f32 = 14.0;
const TREE_KEY_GAP: f32 = 3.0;
const TREE_MIN_KEY_WIDTH: f32 = 42.0;

impl Tree {
    fn new(value: Value) -> Self {
        let mut tree = Self {
            nodes: Vec::new(),
            visible: Vec::new(),
            toggled: HashSet::new(),
            expanded_by_default: false,
            branch_count: 0,
            key_width: None,
        };
        match value {
            Value::Object(fields) if !fields.is_empty() => {
                for (key, value) in fields {
                    tree.add(Key::Field(key), value, None, 0);
                }
            }
            Value::Array(items) if !items.is_empty() => {
                for (index, value) in items.into_iter().enumerate() {
                    tree.add(Key::Index(index), value, None, 0);
                }
            }
            value => tree.add(Key::Root, value, None, 0),
        }
        tree.rebuild_visible();
        tree
    }

    // Nodes are in preorder so a collapsed branch can be skipped without visiting its children.
    fn add(&mut self, key: Key, mut value: Value, parent: Option<usize>, depth: u8) {
        let object = value.as_object_mut().map(std::mem::take);
        let array = value.as_array_mut().map(std::mem::take);
        let entries = object.as_ref().map_or(0, |fields| fields.len())
            + array.as_ref().map_or(0, |items| items.len());
        self.branch_count += usize::from(entries > 0);
        let index = self.nodes.len();
        self.nodes.push(Node {
            key,
            value,
            parent,
            depth,
            entries,
            end: index + 1,
        });
        if let Some(fields) = object {
            for (key, value) in fields {
                self.add(Key::Field(key), value, Some(index), depth + 1);
            }
        }
        if let Some(items) = array {
            for (offset, value) in items.into_iter().enumerate() {
                self.add(Key::Index(offset), value, Some(index), depth + 1);
            }
        }
        self.nodes[index].end = self.nodes.len();
    }

    fn expanded(&self, node: usize) -> bool {
        self.expanded_by_default != self.toggled.contains(&node)
    }

    fn toggle(&mut self, node: usize) {
        if !self.toggled.remove(&node) {
            self.toggled.insert(node);
        }
    }

    fn rebuild_visible(&mut self) {
        self.visible.clear();
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            self.visible.push(index);
            index = if node.entries > 0 && self.expanded(index) {
                index + 1
            } else {
                node.end
            };
        }
    }

    fn reveal(&mut self, target: usize) -> usize {
        let mut parent = self.nodes[target].parent;
        let mut changed = false;
        while let Some(node) = parent {
            if !self.expanded(node) {
                self.toggle(node);
                changed = true;
            }
            parent = self.nodes[node].parent;
        }
        if changed {
            self.rebuild_visible();
        }
        self.visible
            .binary_search(&target)
            .expect("target is visible")
    }

    fn show(&mut self, ui: &mut egui::Ui, search: &mut Search) {
        search.refresh(BodyFormat::Tree, |query| {
            self.nodes
                .iter()
                .enumerate()
                .filter_map(|(index, node)| {
                    (node.key.label().to_lowercase().contains(query)
                        || node.label().to_lowercase().contains(query))
                    .then_some(index)
                })
                .collect()
        });
        let scroll_to = search.scroll_target().map(|node| self.reveal(node));
        let colors = Theme::current_palette(ui.ctx());
        let key_width = self
            .key_width
            .unwrap_or_else(|| (ui.available_width() * 0.34).clamp(96.0, 220.0));
        let mut toggled = None;
        let horizontal = egui::ScrollArea::horizontal()
            .id_salt("response_tree_horizontal")
            .auto_shrink([false, false]);
        horizontal.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let painter = ui.painter().clone();
            let line = egui::Stroke::new(1.0, colors.line);
            let column_gap = ui.spacing().item_spacing.x;
            let divider = ui.cursor().min + egui::vec2(key_width + column_gap / 2.0, 0.0);
            let table = TableBuilder::new(ui)
                .id_salt("response_tree")
                .sense(egui::Sense::click())
                .min_scrolled_height(0.0)
                .auto_shrink([false, false])
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::exact(key_width).clip(true))
                .column(Column::remainder().at_least(120.0).clip(true));
            let table = if let Some(row) = scroll_to {
                table.scroll_to_row(row, Some(egui::Align::Center))
            } else {
                table
            };
            table
                .header(25.0, |mut row| {
                    let (_, key) = row.col(|ui| {
                        ui.add_space(TREE_KEY_INSET);
                        ui.weak("键");
                    });
                    let (_, value) = row.col(|ui| {
                        ui.add_space(7.0);
                        ui.weak("值");
                    });
                    painter.line_segment([key.rect.left_bottom(), value.rect.right_bottom()], line);
                })
                .body(|mut body| {
                    let ui = body.ui_mut();
                    let painter = ui.painter().clone();
                    let stroke = ui.visuals().widgets.hovered.bg_stroke;
                    let pointer_present = ui.ctx().pointer_hover_pos().is_some();
                    body.rows(22.0, self.visible.len(), |mut row| {
                        let index = self.visible[row.index()];
                        let node = &self.nodes[index];
                        row.set_selected(search.active() == Some(index));
                        let mut row_rect = egui::Rect::NOTHING;
                        row.col(|ui| {
                            let rect = ui.max_rect();
                            row_rect = rect;
                            let max_depth = ((rect.width() - TREE_MIN_KEY_WIDTH) / TREE_DEPTH_STEP)
                                .max(0.0) as u8;
                            let depth = node.depth.min(max_depth);
                            for level in 0..depth {
                                let x = rect.left()
                                    + TREE_KEY_INSET
                                    + TREE_ARROW_WIDTH / 2.0
                                    + f32::from(level) * TREE_DEPTH_STEP;
                                ui.painter().vline(
                                    x,
                                    rect.y_range(),
                                    egui::Stroke::new(
                                        1.0,
                                        colors.bg.lerp_to_gamma(colors.line, 0.65),
                                    ),
                                );
                            }
                            ui.spacing_mut().item_spacing.x = TREE_KEY_GAP;
                            ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                            ui.add_space(TREE_KEY_INSET + f32::from(depth) * TREE_DEPTH_STEP);
                            if node.entries > 0 {
                                let icon = if self.expanded(index) {
                                    "\u{e5cf}"
                                } else {
                                    "\u{e5cc}"
                                };
                                ui.add_sized(
                                    [TREE_ARROW_WIDTH, 20.0],
                                    egui::Label::new(crate::workbench::icon(icon).size(13.0))
                                        .selectable(false),
                                );
                            } else {
                                ui.allocate_space(egui::vec2(TREE_ARROW_WIDTH, 20.0));
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(snippet(&node.key.label())).color(colors.key),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        });
                        row.col(|ui| {
                            row_rect = row_rect.union(ui.max_rect());
                            ui.add_space(7.0);
                            let color = match node.value {
                                Value::Number(_) => colors.warning,
                                Value::String(_) => colors.green,
                                Value::Bool(_) | Value::Null => colors.accent,
                                _ => colors.muted,
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(snippet(&node.label())).color(color),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        });
                        if pointer_present
                            && painter.ctx().rect_contains_pointer(
                                painter.layer_id(),
                                row_rect.intersect(painter.clip_rect()),
                            )
                        {
                            painter.rect_stroke(
                                row_rect,
                                crate::theme::CONTROL_RADIUS,
                                stroke,
                                egui::StrokeKind::Inside,
                            );
                        }
                        let response = row.response().on_hover_cursor(egui::CursorIcon::Default);
                        if node.entries > 0 && response.clicked() {
                            toggled = Some(index);
                        }
                    });
                });
            let bottom = egui::pos2(divider.x, ui.max_rect().bottom());
            let handle = egui::Rect::from_min_max(divider, bottom)
                .expand(ui.style().interaction.resize_grab_radius_side);
            let response = ui
                .interact(
                    handle,
                    ui.id().with("key_divider"),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_and_drag_cursor(egui::CursorIcon::ResizeColumn);
            let new_width = if response.double_clicked() {
                Some(self.fit_key_width(ui))
            } else if response.dragged() || response.drag_stopped() {
                ui.ctx()
                    .pointer_latest_pos()
                    .map(|pointer| key_width + pointer.x - divider.x)
            } else {
                None
            };
            if let Some(width) = new_width {
                self.key_width = Some(width.max(TREE_MIN_KEY_WIDTH));
                ui.request_repaint();
            }
            let widgets = &ui.visuals().widgets;
            let stroke = if response.dragged() {
                widgets.active.bg_stroke
            } else if response.hovered() {
                widgets.hovered.bg_stroke
            } else {
                widgets.noninteractive.bg_stroke
            };
            ui.painter().line_segment([divider, bottom], stroke);
        });
        if let Some(node) = toggled {
            self.toggle(node);
            self.rebuild_visible();
            ui.ctx().request_repaint();
        }
    }

    fn fit_key_width(&self, ui: &egui::Ui) -> f32 {
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.fonts_mut(|fonts| {
            self.visible
                .iter()
                .map(|&index| {
                    let node = &self.nodes[index];
                    let label = node.key.label();
                    let key = fonts.layout_no_wrap(
                        snippet(&label).to_owned(),
                        font.clone(),
                        egui::Color32::WHITE,
                    );
                    let indentation = f32::from(node.depth) * TREE_DEPTH_STEP;
                    indentation
                        + (TREE_KEY_INSET + TREE_ARROW_WIDTH + TREE_KEY_GAP + key.size().x.ceil())
                            .max(TREE_MIN_KEY_WIDTH)
                })
                .fold(TREE_MIN_KEY_WIDTH, f32::max)
        })
    }
}

fn snippet(text: &str) -> &str {
    &text[..text.floor_char_boundary(4096)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn show_frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        show: impl FnMut(&mut egui::Ui),
    ) -> egui::PlatformOutput {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                events,
                ..Default::default()
            },
            show,
        );
        output.textures_delta.clear();
        output.platform_output
    }

    #[test]
    fn dragging_json_beyond_the_text_width_selects_rows() {
        let ctx = egui::Context::default();
        let json = formatted_json(&json!({"first": 1, "second": 2})).unwrap();
        let row_height = std::cell::Cell::new(0.0);
        let frame = |events| {
            show_frame(&ctx, events, |ui| {
                row_height.set(
                    ui.text_style_height(&egui::TextStyle::Monospace) + ui.spacing().item_spacing.y,
                );
                json.show(
                    ui,
                    egui::ScrollArea::both().auto_shrink([false, false]),
                    None,
                );
            })
        };
        frame(vec![]);
        let start = egui::pos2(350.0, row_height.get() * 0.5);
        let end = egui::pos2(start.x, row_height.get() * 2.5);
        let output = frame(vec![egui::Event::PointerMoved(start)]);
        assert_eq!(output.cursor_icon, egui::CursorIcon::Text);
        frame(vec![pointer_button(start, true)]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![pointer_button(end, false)]);
        let output = frame(vec![egui::Event::Copy]);
        assert!(output.commands.iter().any(|command| matches!(
            command,
            egui::OutputCommand::CopyText(text) if text.contains("\"first\": 1") && text.contains("\"second\": 2")
        )));
    }

    #[test]
    fn tree_toggles_from_the_empty_right_side_of_the_row() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::desktop_fonts());
        let mut tree = Tree::new(json!({"parent": {"child": 1}}));
        let mut search = Search::default();
        let mut frame = |events| show_frame(&ctx, events, |ui| tree.show(ui, &mut search));
        frame(vec![]);
        let pos = egui::pos2(350.0, 36.0);
        let output = frame(vec![egui::Event::PointerMoved(pos)]);
        assert_eq!(output.cursor_icon, egui::CursorIcon::Default);
        frame(vec![pointer_button(pos, true)]);
        frame(vec![pointer_button(pos, false)]);
        assert_eq!(tree.visible, [0, 1]);
    }

    #[test]
    fn tree_outlines_hover_and_scrolls_after_widening_the_key_column() {
        let ctx = egui::Context::default();
        Theme::default().apply(&ctx);
        let key = "a_long_nested_configuration_field_in_the_response";
        let mut tree = Tree::new(json!({(key): "value"}));
        let mut search = Search::default();
        let mut frame = |events, scroll| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.input_mut(|input| input.smooth_scroll_delta.x = scroll);
                    tree.show(ui, &mut search);
                },
            );
            output.textures_delta.clear();
            output.shapes
        };
        let divider = |shapes: &[egui::epaint::ClippedShape]| {
            shapes
                .iter()
                .find_map(|clip| match &clip.shape {
                    egui::Shape::LineSegment { points, .. }
                        if points[0].x == points[1].x && points[1].y - points[0].y > 60.0 =>
                    {
                        Some(points[0].x)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let hovered = frame(
            vec![egui::Event::PointerMoved(egui::pos2(100.0, 36.0))],
            0.0,
        );
        assert!(hovered.iter().any(|clip| matches!(
            &clip.shape,
            egui::Shape::Rect(rect) if rect.rect.width() > 350.0 && rect.rect.height() == 22.0
                && rect.stroke.color == Theme::current_palette(&ctx).accent
        )));
        let start = egui::pos2(divider(&hovered), 12.0);
        let end = egui::pos2(365.0, 12.0);
        frame(
            vec![
                egui::Event::PointerMoved(start),
                pointer_button(start, true),
            ],
            0.0,
        );
        frame(vec![egui::Event::PointerMoved(end)], 0.0);
        frame(vec![pointer_button(end, false)], 0.0);
        let widened = frame(vec![], 0.0);
        assert!((divider(&widened) - end.x).abs() < 1.0);
        frame(
            vec![egui::Event::PointerMoved(egui::pos2(310.0, 36.0))],
            -160.0,
        );
        let scrolled = frame(vec![], 0.0);
        assert!(divider(&scrolled) < end.x - 40.0);
    }

    #[test]
    fn response_defaults_to_json_and_copies_the_displayed_format() {
        let original = r#"{"field":[1,2]}"#;
        let content = Content::new(original.as_bytes().to_vec());
        let mut view = View::default();
        assert_eq!(view.body_format(&content, None), BodyFormat::Json);
        assert_eq!(
            view.body_format(&content, Some(BodyFormat::Raw)),
            BodyFormat::Raw
        );

        let json = view.pretty.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            clipboard_text(&content, Some(json)),
            "{\n  \"field\": [\n    1,\n    2\n  ]\n}"
        );
        assert_eq!(clipboard_text(&content, None), original);
        assert_eq!(
            View::default().body_format(&Content::new(b"{".to_vec()), None),
            BodyFormat::Raw
        );
        assert_eq!(
            View::default().body_format(&Content::Binary(vec![0xff]), None),
            BodyFormat::Hex
        );
    }

    #[test]
    fn raw_response_renders_head_and_body_together_without_format_buttons() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::desktop_fonts());
        let mut view = View::default();
        let mut format = Some(BodyFormat::Json);
        let mut saving = None;
        let head = "HTTP/2.0 200 OK\r\ndate: Thu, 03 Dec 2026 08:44:44 GMT";
        let body = r#"{"field":[1,2]}"#;
        let content = Content::new(body.as_bytes().to_vec());
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            view.show(
                ui,
                &mut format,
                &content,
                None,
                Some(head),
                "application/json",
                &mut saving,
            );
        });
        output.textures_delta.clear();
        let labels: Vec<_> = output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley),
                _ => None,
            })
            .collect();
        let expected = format!("{head}\r\n\r\n{body}");
        assert!(labels.iter().any(|label| label.text() == expected));
        for label in labels {
            assert!(!matches!(label.text(), "JSON" | "Tree" | "Raw" | "Hex"));
        }
        assert_eq!(format, Some(BodyFormat::Json));
    }

    #[test]
    fn tree_keeps_top_level_fields_visible_and_reveals_nested_search_matches() {
        let mut tree = Tree::new(json!({"$": {"items": [{"needle": "here"}]}, "other": []}));
        let labels = |tree: &Tree| {
            tree.visible
                .iter()
                .map(|&index| tree.nodes[index].key.label().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&tree), ["$", "other"]);
        assert_eq!(tree.reveal(3), 3);
        assert_eq!(labels(&tree), ["$", "items", "0", "needle", "other"]);
        tree.toggled.clear();
        tree.rebuild_visible();
        assert_eq!(labels(&tree), ["$", "other"]);
        tree.expanded_by_default = true;
        tree.rebuild_visible();
        assert_eq!(labels(&tree), ["$", "items", "0", "needle", "other"]);
    }

    #[test]
    fn raw_request_search_and_export_include_headers_and_binary_rows() {
        let content = Content::Binary(vec![0xff, 0xfe]);
        let head = "POST https://example.test HTTP/2.0\r\nhost: example.test";
        assert_eq!(
            request_text(head, &content),
            format!("{head}\r\n\r\n{}", hex_row(content.bytes(), 0))
        );
        let ctx = egui::Context::default();
        let mut view = View::default();
        for (query, expected) in [
            ("host:", head.find("host:").unwrap()),
            ("ff fe", head.len()),
        ] {
            view.search.query = query.into();
            show_frame(&ctx, vec![], |ui| {
                view.show_raw_message(ui, head, &content, true)
            });
            assert_eq!(view.search.active(), Some(expected));
        }
    }

    #[test]
    fn tree_key_fit_includes_expanded_indentation_and_skips_collapsed_keys() {
        let long_key = "a_long_nested_configuration_field_in_the_response";
        let mut tree = Tree::new(json!({"parent": {(long_key): 1}}));
        let ctx = egui::Context::default();
        show_frame(&ctx, vec![], |ui| {
            let collapsed_width = tree.fit_key_width(ui);
            assert!(collapsed_width < 100.0);
            tree.toggle(0);
            tree.rebuild_visible();
            let expanded_width = tree.fit_key_width(ui);
            let font = egui::TextStyle::Body.resolve(ui.style());
            let label_width = ui
                .fonts_mut(|fonts| {
                    fonts.layout_no_wrap(long_key.to_owned(), font, egui::Color32::WHITE)
                })
                .size()
                .x
                .ceil();
            assert_eq!(
                expanded_width,
                TREE_DEPTH_STEP + TREE_KEY_INSET + TREE_ARROW_WIDTH + TREE_KEY_GAP + label_width
            );
        });
    }
}
