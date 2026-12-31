use super::*;
use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::component::input::{TextDecoration, TextDecorationCollection};
use gpui_kit::component::scroll::ScrollableElement as _;

#[derive(Clone, Copy)]
pub(super) enum Confirm {
    Close,
    Discard,
    Open,
}

pub(super) struct Document {
    pub tab: u64,
    pub key: String,
    pub part: &'static str,
    pub previous: Value,
    pub entry: Value,
    pub template_dirty: bool,
    narrow: bool,
    pub preview: bool,
    pub name: Entity<InputState>,
    pub group: Entity<InputState>,
    line: Entity<InputState>,
    pub body: Entity<EditorState>,
    syntax: TextDecorationCollection,
    link: TextDecorationCollection,
    hover: Option<(std::ops::Range<usize>, String)>,
    placeholders: Vec<(usize, usize)>,
}
impl Document {
    pub(super) fn script_id(&self) -> Option<&str> {
        if self.part == "values" && matches!(self.language(), "python" | "javascript") {
            self.entry["id"].as_str()
        } else {
            None
        }
    }

    pub fn legacy(&self) -> bool {
        self.key.starts_with("legacy:")
    }
    pub fn language(&self) -> &str {
        match self.part {
            "files" => "rules",
            "templates" => text(&self.entry["content"]["kind"]),
            _ => text(&self.entry["kind"]),
        }
    }

    fn color_link(&self, c: Colors, cx: &mut App) {
        if let Some((range, _)) = &self.hover {
            self.link.set(
                vec![TextDecoration::new(
                    range.clone(),
                    HighlightStyle {
                        color: Some(c.key),
                        underline: Some(UnderlineStyle {
                            color: Some(c.key),
                            thickness: px(1.),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                )],
                cx,
            );
        } else {
            self.link.clear(cx);
        }
    }
}

pub(super) fn identity(part: &str, entry: &Value) -> String {
    if part == "files" {
        json!([text(&entry["group"]), entry["name"]]).to_string()
    } else {
        text(&entry["id"]).to_owned()
    }
}

pub(super) fn key(part: &str, entry: &Value) -> String {
    json!([part, identity(part, entry)]).to_string()
}

fn name_of(part: &str) -> &'static str {
    match part {
        "files" => "rules",
        "templates" => "templates",
        _ => "resources",
    }
}

fn legacy_copy(part: &str, draft: &Value) -> Value {
    let source = &draft["entry"];
    let name = text(&source["name"])
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>();
    let name = if name.is_empty() {
        tr("脚本规则").to_string()
    } else {
        name
    };
    if part == "files" {
        json!({"name":name,"group":text(&source["group"]),"text":text(&source["text"]),"enabled":false})
    } else {
        let mut copy = source.clone();
        copy["name"] = json!(name);
        copy["id"] = json!(uid());
        copy
    }
}
fn capture_file(record: &Value) -> Value {
    let address = text(&record["url"]);
    let host = address
        .split_once("://")
        .map_or(address, |(_, url)| url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let mut pattern = String::from("$")
        + &address
            .replace(' ', "%20")
            .replace('\n', "%0A")
            .replace('\r', "%0D")
            .replace('\t', "%09");
    let action = match text(&record["action"]) {
        "add-script" => " reqScript://{A.check}",
        "add-breakpoint" => " breakpoint://request",
        _ => "",
    };
    pattern.push_str(action);
    let method = text(&record["method"]);
    if !method.is_empty() && method.bytes().all(|b| b.is_ascii_alphabetic()) {
        pattern.push_str(&format!(" includeFilter://m:{method}"));
        if action.is_empty() {
            pattern.push(' ');
        }
    }
    json!({"name":format!("{} {host}",tr("规则")),"group":"","enabled":false,"text":pattern})
}

fn resource_at(
    source: &str,
    pos: usize,
    bindings: &Value,
    entries: &[Value],
) -> Option<(std::ops::Range<usize>, String)> {
    let left = source.get(..pos)?.rfind('{')?;
    let right = pos + source.get(pos..)?.find('}')?;
    let name = &source[left + 1..right];
    if name.is_empty() || name.contains(['{', '}', '\n']) || !source[..left].ends_with("://") {
        return None;
    }
    let script = source[..left].ends_with("Script://");
    let mut found = None;
    let mut best = 5;
    for entry in entries {
        let group = text(&entry["group"]);
        let label = text(&entry["name"]);
        let rank = if script && bindings[name].is_string() {
            if entry["id"] == bindings[name] {
                0
            } else {
                continue;
            }
        } else if script != matches!(text(&entry["kind"]), "python" | "javascript") {
            continue;
        } else if name
            == if group.is_empty() {
                format!("/{label}")
            } else {
                format!("/{group}/{label}")
            }
        {
            1
        } else if group.is_empty() && name == label {
            2
        } else if !group.is_empty() && name == format!("{}.{}", group.replace('/', "."), label) {
            3
        } else if label == name {
            4
        } else {
            continue;
        };
        if rank < best {
            best = rank;
            found = Some(key("values", entry));
        } else if rank == best {
            found = None;
        }
    }
    found.map(|id| (left..right + 1, id))
}

// Reindent tokens verbatim so integers, exponents, duplicate keys and escapes survive formatting.
fn pretty_json(value: &str) -> Result<String, serde_json::Error> {
    format_json(value, true)
}
pub(crate) fn format_json(value: &str, pretty: bool) -> Result<String, serde_json::Error> {
    serde_json::from_str::<serde_json::Value>(value)?;
    let mut out = String::new();
    let mut string = false;
    let mut escape = false;
    let mut depth = 0;
    let mut prev = ' ';
    for ch in value.chars() {
        if string {
            out.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                string = false;
            }
            continue;
        }
        if ch.is_whitespace() {
            continue;
        }
        let closing = matches!(ch, ']' | '}');
        if closing {
            depth -= 1;
        }
        if pretty && (prev == ',' || (closing != matches!(prev, '[' | '{'))) {
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
        }
        out.push(ch);
        match ch {
            '[' | '{' => depth += 1,
            ':' if pretty => out.push(' '),
            '"' => string = true,
            _ => (),
        }
        prev = ch;
    }
    Ok(out)
}

impl Rules {
    pub(super) fn update_palette(&mut self, w: &Window, cx: &mut Context<Self>) {
        let c = Colors::new(w);
        for doc in &self.docs {
            doc.syntax.set(
                highlight::syntax(&doc.body.read(cx).value(), doc.language(), c),
                cx,
            );
            if doc.hover.is_some() {
                doc.color_link(c, cx);
            }
        }
        if let Some(compare) = &self.compare
            && let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active)
        {
            compare.syntax.set(
                highlight::syntax(&compare.before.read(cx).value(), doc.language(), c),
                cx,
            );
            self.send_diff();
        }
    }
    pub(super) fn stored(&self, part: &str) -> &[Value] {
        if part == "templates" {
            items(&self.workspace["templates"]["entries"])
        } else {
            items(&self.data[part][part])
        }
    }

    pub(super) fn stored_entry(&self, part: &str, id: &str) -> &Value {
        if part == "templates"
            && let Some(template) = tree::builtins().iter().find(|entry| key(part, entry) == id)
        {
            return template;
        }
        self.stored(part)
            .iter()
            .position(|v| key(part, v) == id)
            .map(|index| self.full_entry(part, index))
            .unwrap_or(&Value::Null)
    }

    pub(super) fn full_entry(&self, part: &str, index: usize) -> &Value {
        let item = &self.stored(part)[index];
        if part != "templates"
            && item.get("text").is_none()
            && let Some(directory) = &self.directory
        {
            directory.entry(part, index)
        } else {
            item
        }
    }

    pub(super) fn full_entries(&self, part: &str) -> Vec<Value> {
        (0..self.stored(part).len())
            .map(|i| self.full_entry(part, i).clone())
            .collect()
    }

    pub(super) fn cache(&mut self, id: &str, draft: Value) {
        let prior = &self.workspace["drafts"][id];
        if prior.is_null()
            || draft.is_null()
            || prior["part"] != draft["part"]
            || ["group", "name", "kind"]
                .iter()
                .any(|&field| prior["entry"][field] != draft["entry"][field])
        {
            self.tree.invalidate();
        }
        if draft.is_null() {
            if let Some(map) = self.workspace["drafts"].as_object_mut() {
                map.remove(id);
            }
        } else {
            self.workspace["drafts"][id] = draft.clone();
        }
        self.client
            .send(json!({"type":"rule_draft","key":id,"draft":draft}));
    }

    pub(super) fn open_legacy(
        &mut self,
        part: &'static str,
        original: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = format!("legacy:{original}");
        let draft = &self.workspace["drafts"][original];
        let mut entry = legacy_copy(part, draft);
        let base = text(&entry["name"]).to_owned();
        let nodes = self.nodes(part);
        let mut suffix = 1;
        while nodes
            .iter()
            .any(|n| n.name == entry["name"] && n.group == text(&entry["group"]))
        {
            entry["name"] = json!(format!(
                "{base}{}{}{}",
                tr("（旧草稿 "),
                suffix,
                if ENGLISH.get() { ")" } else { "）" }
            ));
            suffix += 1;
        }
        self.show_doc(cx);
        self.add_doc(part, id, Value::Null, entry, true, w, cx);
    }
    pub(super) fn from_capture(&mut self, record: &Value, w: &mut Window, cx: &mut Context<Self>) {
        self.new_entry("files", capture_file(record), Value::Null, w, cx);
        cx.emit(Navigate("beside_capture", Value::Null));
    }

    pub(super) fn new_entry(
        &mut self,
        part: &'static str,
        mut entry: Value,
        script: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base = text(&entry["name"]).to_owned();
        let rows = self.nodes(part);
        let mut n = 2;
        while rows
            .iter()
            .any(|row| entry["name"] == row.name && row.group == text(&entry["group"]))
        {
            entry["name"] = json!(format!("{base} {n}"));
            n += 1;
        }
        let id = if part == "templates" {
            key(part, &entry)
        } else {
            json!([part, uid(), "draft"]).to_string()
        };
        if part != "templates" {
            let mut draft = json!({"part":part,"previous":null,"entry":entry});
            if !script.is_null() {
                draft["script"] = script;
            }
            self.cache(&id, draft);
        }
        self.tree.reveal(part, text(&entry["group"]), w, cx);
        self.part = part;
        self.show_doc(cx);
        self.add_doc(part, id, Value::Null, entry, false, w, cx);
    }

    pub(super) fn open_doc(
        &mut self,
        part: &'static str,
        id: String,
        preview: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_doc(cx);
        if let Some(doc) = self.docs.iter_mut().find(|doc| doc.key == id) {
            if !preview {
                doc.preview = false;
            }
            self.select_doc(id);
            return;
        }
        let draft = &self.workspace["drafts"][&id];
        let (previous, entry) = if draft.is_null() {
            let stored = self.stored_entry(part, &id);
            if stored.is_null() {
                return;
            }
            (stored.clone(), stored.clone())
        } else {
            (draft["previous"].clone(), draft["entry"].clone())
        };
        self.add_doc(part, id, previous, entry, preview, w, cx);
    }

    fn select_doc(&mut self, id: String) {
        if let Some(doc) = self.docs.iter().find(|doc| doc.key == id) {
            self.page = name_of(doc.part).into();
        }
        self.completion = None;
        self.active = id;
        self.confirm = None;
        self.compare = None;
        self.notice.clear();
        self.error.clear();
    }

    fn add_doc(
        &mut self,
        part: &'static str,
        id: String,
        previous: Value,
        entry: Value,
        preview: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let content = if part == "templates" {
            &entry["content"]
        } else {
            &entry
        };
        let editor = source(text(&content["text"]), text(&content["kind"]), w, cx);
        let name = input(text(&entry["name"]), w, cx);
        let group = input(text(&entry["group"]), w, cx);
        let line = input(text(&content["line"]), w, cx);
        let entity = editor.entity_id();
        for control in [&name, &group, &line] {
            cx.subscribe(control, move |r, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    r.change_doc(entity, cx);
                }
            })
            .detach();
        }
        cx.subscribe_in(&editor, w, move |r, _, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Blur) {
                r.completion = None;
                cx.notify();
            }
            if matches!(event, InputEvent::Change) {
                r.change_doc(entity, cx);
                if let Some(document) = r.docs.iter().find(|doc| doc.body.entity_id() == entity) {
                    document.syntax.set(
                        highlight::syntax(
                            &document.body.read(cx).value(),
                            document.language(),
                            Colors::new(w),
                        ),
                        cx,
                    );
                    if document.key == r.active {
                        r.schedule_diff(cx);
                        r.complete(cx);
                    }
                }
            }
        })
        .detach();
        let lang = if part == "files" {
            "rules"
        } else {
            text(&content["kind"])
        };
        if matches!(lang, "json" | "python" | "javascript" | "rust") {
            editor.update(cx, |editor, cx| editor.set_highlighter(lang, cx));
        }
        let syntax = highlight::decorate(&editor, lang, Colors::new(w), cx);
        let link = editor.update(cx, |editor, cx| {
            editor.create_decorations_collection(Vec::new(), cx)
        });
        let doc = Document {
            tab: self
                .docs
                .iter()
                .find(|d| d.key == id)
                .map_or_else(|| self.client.id(), |d| d.tab),
            key: id.clone(),
            part,
            narrow: false,
            template_dirty: part == "templates" && previous.is_null(),
            previous,
            entry,
            preview,
            body: editor,
            name,
            group,
            line,
            link,
            syntax,
            hover: None,
            placeholders: Vec::new(),
        };
        if let Some(i) = self.docs.iter().position(|doc| doc.key == id) {
            self.docs[i] = doc;
        } else {
            self.docs.push(doc);
        }
        self.select_doc(id);
    }

    fn change_doc(&mut self, entity: EntityId, cx: &mut Context<Self>) {
        let Some(doc) = self
            .docs
            .iter_mut()
            .find(|doc| doc.body.entity_id() == entity)
        else {
            return;
        };
        if doc.legacy() {
            return;
        }
        let mut next = doc.entry.clone();
        next["name"] = json!(doc.name.read(cx).value().trim());
        next["group"] = json!(doc.group.read(cx).value().trim());
        let value = doc.body.read(cx).value();
        if doc.part == "templates" {
            next["content"]["line"] = json!(doc.line.read(cx).value().to_string());
            next["content"]["text"] = json!(value.to_string());
        } else {
            next["text"] = json!(value.to_string());
        }
        doc.preview = false;
        doc.entry = next;
        let mut previous = doc.previous.clone();
        if !previous.is_null() && previous["group"].is_null() {
            previous["group"] = json!("");
        }
        let changed = doc.entry != previous;
        if doc.part == "templates" {
            doc.template_dirty = changed;
        } else {
            let mut draft = self.workspace["drafts"][&doc.key].clone();
            if changed {
                draft["part"] = json!(doc.part);
                draft["entry"] = doc.entry.clone();
                draft["previous"] = doc.previous.clone();
            } else {
                draft = Value::Null;
            }
            let id = doc.key.clone();
            self.cache(&id, draft);
        }
        cx.notify();
    }

    pub(super) fn refresh_docs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let selected = self.active.clone();
        let page = self.page.clone();
        let saved: Vec<_> = self
            .docs
            .iter()
            .filter(|doc| !doc.legacy() && !self.unsaved(doc))
            .map(|doc| (doc.part, doc.key.clone(), doc.preview, doc.previous.clone()))
            .collect();
        for (part, id, preview, prev) in saved {
            let current = self.stored_entry(part, &id).clone();
            if current.is_null() {
                self.remove_doc(&id);
            } else if current != prev {
                self.add_doc(part, id, current.clone(), current, preview, w, cx);
            }
        }
        if self.docs.iter().any(|doc| doc.key == selected) {
            self.active = selected;
        }
        self.page = page;
    }

    fn unsaved(&self, doc: &Document) -> bool {
        doc.template_dirty || !self.workspace["drafts"][&doc.key].is_null()
    }

    fn close_doc(&mut self, id: &str) {
        if self
            .docs
            .iter()
            .any(|doc| doc.key == id && self.unsaved(doc))
        {
            self.select_doc(id.into());
            self.confirm = Some(Confirm::Close);
        } else {
            self.remove_doc(id);
        }
    }

    pub(super) fn remove_doc(&mut self, id: &str) {
        self.docs.retain(|doc| doc.key != id);
        if self.active == id {
            self.active = self
                .docs
                .last()
                .map(|doc| doc.key.clone())
                .unwrap_or_default();
            self.confirm = None;
            self.compare = None;
        }
    }

    pub(super) fn show_confirmation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::{WindowExt, button::ButtonVariant, dialog::Cancel};
        let close = match self.confirm {
            Some(Confirm::Close) => true,
            Some(Confirm::Discard) => false,
            _ => return,
        };
        let Some(doc) = self.docs.iter().find(|d| d.key == self.active) else {
            self.confirm = None;
            return;
        };
        let tab = doc.tab;
        let name = text(&doc.entry["name"]).to_owned();
        let view = cx.weak_entity();
        self.confirm = Some(Confirm::Open);
        w.open_dialog(cx, move |dialog, w, cx| {
            let cancel = view.clone();
            let action = |save| {
                let view = view.clone();
                let label = if save {
                    "保存并关闭"
                } else if close {
                    "不保存"
                } else {
                    "放弃修改"
                };
                Button::new(label)
                    .label(tr(label))
                    .with_variant(if save {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Danger
                    })
                    .on_click(move |_, w, cx| {
                        w.close_dialog(cx);
                        let _ = view.update(cx, |r, cx| {
                            if matches!(r.confirm.take(), Some(Confirm::Open))
                                && r.current_tab() == Page::Document(tab)
                                && r.pending.is_none()
                            {
                                if save {
                                    r.save_doc(true, cx);
                                } else {
                                    r.discard_doc(close, w, cx);
                                }
                            }
                            cx.notify();
                        });
                    })
            };
            crate::chrome::style_dialog(dialog, w, cx, false)
                .width(px(400.))
                .centered()
                .close_button(false)
                .overlay_closable(true)
                .title(if close {
                    tr("关闭 {0}").replace("{0}", &name)
                } else {
                    tr("放弃修改？").into()
                })
                .child(tr("不保存将丢失当前修改。"))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            Button::new("cancel")
                                .label(tr("取消"))
                                .on_click(|_, w, cx| w.dispatch_action(Box::new(Cancel), cx)),
                        )
                        .child(action(false))
                        .when(close, |row| row.child(action(true))),
                )
                .on_ok(|_, _, _| false)
                .on_close(move |_, _, cx| {
                    let _ = cancel.update(cx, |r, cx| {
                        r.confirm = None;
                        cx.notify();
                    });
                })
        });
    }

    fn discard_doc(&mut self, close: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return;
        };
        let part = doc.part;
        let id = self.active.clone();
        if part != "templates" {
            self.cache(&id, Value::Null);
        }
        self.remove_doc(&id);
        if !close {
            self.open_doc(part, id, false, w, cx);
        }
    }

    pub(super) fn save_doc(&mut self, close: bool, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return;
        };
        let legacy = doc.legacy();
        if (!legacy && !self.unsaved(doc)) || self.pending.is_some() {
            return;
        }
        let part = doc.part;
        let id = doc.key.clone();
        let entry = doc.entry.clone();
        if text(&entry["name"]).trim().is_empty() {
            self.error = tr("请输入名称").into();
            return;
        }
        if self
            .nodes(part)
            .iter()
            .any(|n| n.key != id && entry["name"] == n.name && text(&entry["group"]) == n.group)
        {
            self.error = tr("当前文件夹已存在同名条目").into();
            return;
        }
        let stored = self.stored_entry(part, &id).clone();
        if !doc.previous.is_null()
            && doc.previous != stored
            && self
                .compare
                .as_ref()
                .is_none_or(|comparison| comparison.version != stored)
        {
            self.error = tr("列表已更新，请重试").into();
            return;
        }
        let script = self.workspace["drafts"][&id]["script"].clone();
        let mut library = self.workspace["templates"].clone();
        let action = if part == "templates" {
            let mut entries = items(&library["entries"]).to_vec();
            let created = if let Some(old) = entries.iter_mut().find(|v| v["id"] == entry["id"]) {
                *old = entry.clone();
                Value::Null
            } else {
                entries.push(entry.clone());
                entry["id"].clone()
            };
            library["entries"] = json!(entries);
            let mut groups = items(&library["groups"]).to_vec();
            if !text(&entry["group"]).is_empty() && !groups.contains(&entry["group"]) {
                groups.push(entry["group"].clone());
            }
            library["groups"] = json!(groups);
            json!({"type":"save_script_templates","library":library,"created":created})
        } else if !script.is_null() {
            json!({"type":"save_template_draft","file":entry,"script":script})
        } else {
            json!({"type":"save","part":part,"previous":stored,"entry":entry})
        };
        self.request(action, move |r, data, _, cx| {
            if part == "templates" {
                r.workspace["templates"] = library;
            } else {
                r.data[part] = data.clone();
            }
            let new_id = key(part, &entry);
            let saved = r.stored_entry(part, &new_id).clone();
            if saved.is_null() {
                r.error = tr("列表已更新，请重试").into();
                r.sync();
                return;
            }
            if part != "templates" && !legacy {
                r.cache(&id, Value::Null);
            }
            if let Some(doc) = r.docs.iter_mut().find(|doc| doc.key == id) {
                doc.previous = saved.clone();
                doc.key = new_id.clone();
                doc.template_dirty = false;
                if doc.entry == entry {
                    doc.entry = saved;
                } else {
                    let entity = doc.body.entity_id();
                    r.change_doc(entity, cx);
                }
            }
            if r.active == id {
                r.active = new_id.clone();
                r.confirm = None;
                r.compare = None;
            }
            if close {
                r.close_doc(&new_id);
            }
            r.notice = tr("已保存").into();
            if part != "templates" {
                r.sync();
            }
        });
        cx.notify();
    }

    pub(super) fn template_from_line(&mut self, cx: &App) {
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return;
        };
        let source = doc.body.read(cx);
        let value = source.value();
        let cursor = source.cursor().min(value.len());
        let line = value[..cursor]
            .rsplit_once('\n')
            .map_or(&value[..cursor], |(_, line)| line)
            .to_owned()
            + value[cursor..].split('\n').next().unwrap_or("");
        let name = doc.entry["name"].clone();
        self.request(json!({"type":"capture_script_template","line":line,"name":name,"group":doc.entry["group"]}), move |r,content,w,cx|{
            r.new_entry("templates",json!({"id":uid(),"name":name,"group":"","content":content}),Value::Null,w,cx);
        });
    }

    pub(super) fn apply_template(&mut self, template: Option<&str>) {
        let entry = if let Some(id) = template {
            self.stored_entry("templates", id)
        } else if let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) {
            &doc.entry
        } else {
            return;
        };
        if entry.is_null() {
            return;
        }
        let names = self.workspace["drafts"]
            .as_object()
            .into_iter()
            .flat_map(|drafts| drafts.values())
            .filter(|d| {
                matches!(text(&d["part"]), "files" | "values")
                    && text(&d["entry"]["group"]).is_empty()
            })
            .map(|d| &d["entry"]["name"])
            .collect::<Vec<_>>();
        self.request(json!({"type":"use_script_template","name":entry["name"],"content":entry["content"],"reserved":names}),|r,data,w,cx|{
            r.new_entry("files",data["file"].clone(),data["script"].clone(),w,cx);
        });
    }

    pub(crate) fn current_tab(&self) -> Page {
        if !matches!(self.page.as_str(), "rules" | "resources" | "templates") {
            return Page::Rules;
        }
        self.docs
            .iter()
            .find(|doc| doc.key == self.active)
            .map_or(Page::Rules, |d| Page::Document(d.tab))
    }
    pub(crate) fn tab_item(&self, tab: u64) -> Option<DocTab> {
        let doc = self.docs.iter().find(|d| d.tab == tab)?;
        Some(DocTab {
            label: text(&doc.entry["name"]).to_owned(),
            dirty: self.unsaved(doc),
            preview: doc.preview,
            kind: name_of(doc.part),
            ..Default::default()
        })
    }
    pub(crate) fn tab_action(&mut self, tab: u64, close: bool, pin: bool, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.tab == tab) else {
            return;
        };
        if pin {
            doc.preview = false;
        }
        let key = doc.key.clone();
        if close {
            self.close_doc(&key);
        } else if key != self.active
            || !matches!(self.page.as_str(), "rules" | "resources" | "templates")
        {
            self.help = None;
            self.debug.import = None;
            self.select_doc(key);
        }
        cx.notify()
    }
    pub(crate) fn pane(&mut self, tab: u64, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.current_tab() == Page::Document(tab) {
            return self.render(w, cx).into_any_element();
        }
        self.editor(Some(tab), Colors::new(w), cx)
            .into_any_element()
    }
    pub(super) fn editor(&self, other: Option<u64>, c: Colors, cx: &mut Context<Self>) -> Div {
        let mut root = column();
        let Some(doc) = self
            .docs
            .iter()
            .find(|doc| other.map_or(doc.key == self.active, |t| t == doc.tab))
        else {
            return root
                .items_center()
                .justify_center()
                .text_color(c.muted)
                .child(tr("选择要编辑的条目"));
        };
        let locked = self.pending.is_some();
        let builtin = doc.part == "templates" && text(&doc.entry["id"]).starts_with("builtin-");
        let stored = self.stored_entry(doc.part, &doc.key);
        let conflict = !doc.previous.is_null() && stored != &doc.previous;
        let path = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(div().text_color(c.muted).truncate().child(
                if text(&doc.entry["group"]).is_empty() {
                    tr("根目录").to_owned()
                } else {
                    text(&doc.entry["group"]).to_owned()
                },
            ))
            .child("/")
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text(&doc.entry["name"]).to_owned()),
            );
        let mut tools = controls(c)
            .pt(px(8.))
            .gap(px(4.))
            .child(path.max_w(relative(if doc.part == "files" { 0.32 } else { 0.4 })))
            .child(div().flex_none().w(px(1.)).h(px(16.)).mx(px(4.)).bg(c.line))
            .child(
                button(cx, "撤销", |r, w, cx| {
                    r.edit_action(Box::new(Undo), w, cx)
                })
                .px(px(6.)),
            )
            .child(
                button(cx, "重做", |r, w, cx| {
                    r.edit_action(Box::new(Redo), w, cx)
                })
                .px(px(6.)),
            )
            .child(
                button(cx, "放弃修改", |r, _, _| {
                    r.confirm = Some(Confirm::Discard)
                })
                .px(px(5.))
                .disabled(locked || !self.unsaved(doc)),
            )
            .child(
                button(
                    cx,
                    if self.compare.is_some() {
                        "保存合并结果"
                    } else {
                        "保存"
                    },
                    |r, _, cx| r.save_doc(false, cx),
                )
                .px(px(6.))
                .primary()
                .disabled(locked || !self.unsaved(doc) || (conflict && self.compare.is_none())),
            );
        match doc.part {
            "files" => {
                let body = doc.body.clone();
                let name = doc.name.clone();
                tools = tools
                    .child(self.templates_menu(doc.part, cx))
                    .child(self.rule_menu(cx))
                    .child(
                        button(cx, "离线预览规则", move |_, _, cx| {
                            cx.emit(Navigate(
                                "rule_preview",
                                json!({
                                    "source":body.read(cx).value().as_ref(),
                                    "sourceName":name.read(cx).value().as_ref(),
                                }),
                            ));
                        })
                        .disabled(locked),
                    )
            }
            "templates" => {
                if builtin {
                    tools = controls(c).gap(px(4.)).child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text(&doc.entry["name"]).to_owned()),
                    );
                }
                tools = tools
                    .child(
                        button(cx, "使用模板", |r, _, _| r.apply_template(None)).disabled(locked),
                    )
                    .child(self.templates_menu(doc.part, cx))
                    .child(self.rule_menu(cx));
            }
            _ => {}
        }
        let format_resource = doc.part == "values"
            && !doc.legacy()
            && !matches!(text(&doc.entry["kind"]), "javascript" | "python");
        tools = if format_resource && doc.narrow {
            tools.child(self.resource_menu(cx))
        } else {
            self.file_tools(tools, doc.part, cx)
        };
        if format_resource {
            let is_json = doc.entry["kind"] == "json";
            let id = doc.body.entity_id();
            tools = tools.when(!doc.narrow, |bar| bar.flex_nowrap()).child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .ml_auto()
                    .gap(px(4.))
                    .child(div().w(px(90.)).child(crate::settings::choice(
                        "规则资源类型",
                        if is_json { "json" } else { "text" },
                        vec![
                            ("text".into(), "TXT".into()),
                            ("json".into(), "JSON".into()),
                        ],
                        None,
                        locked,
                        cx,
                        move |r, kind, w, cx| {
                            if let Some(doc) =
                                r.docs.iter_mut().find(|doc| doc.body.entity_id() == id)
                                && doc.entry["kind"] != kind
                            {
                                doc.entry["kind"] = json!(kind);
                                doc.body.update(cx, |body, cx| {
                                    body.set_highlighter(kind.to_owned(), cx)
                                });
                                doc.syntax.set(
                                    highlight::syntax(
                                        &doc.body.read(cx).value(),
                                        kind,
                                        Colors::new(w),
                                    ),
                                    cx,
                                );
                                r.change_doc(id, cx);
                            }
                        },
                    )))
                    .child(
                        button(cx, "格式化", move |r, w, cx| {
                            if let Some(doc) = r.docs.iter().find(|doc| doc.body.entity_id() == id)
                            {
                                match pretty_json(&doc.body.read(cx).value()) {
                                    Ok(formatted) => {
                                        doc.body.update(cx, |s, cx| s.replace_all(formatted, w, cx))
                                    }
                                    Err(error) => r.error = error.to_string(),
                                }
                            }
                        })
                        .disabled(locked || !is_json),
                    ),
            );
        }
        if doc.legacy() {
            tools = controls(c)
                .child(tr("旧版草稿（只读）"))
                .child(text(&doc.entry["name"]).to_owned())
                .child(button(cx, "另存为新版", |r, _, cx| r.save_doc(false, cx)).disabled(locked));
        }
        if format_resource {
            let tab = doc.tab;
            let narrow = doc.narrow;
            let view = cx.weak_entity();
            root = root.on_children_prepainted(move |children, w, _| {
                let Some(bar) = children.first() else { return };
                let next = bar.size.width < px(if ENGLISH.get() { 960. } else { 740. });
                if next != narrow {
                    let view = view.clone();
                    w.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |r, cx| {
                            if let Some(doc) = r.docs.iter_mut().find(|d| d.tab == tab) {
                                doc.narrow = next;
                                cx.notify();
                            }
                        });
                    });
                }
            });
        }
        root = root.child(tools);
        if !builtin && !doc.legacy() {
            if doc.part == "files" {
                root = root.child(self.snippets(c, cx));
            } else if doc.part == "templates" {
                root = root.child(
                    controls(c)
                        .child(tr("存放路径"))
                        .child(
                            div().flex_1().min_w(px(120.)).child(
                                Input::new(&doc.group)
                                    .bg(c.surface)
                                    .aria_label(tr("存放路径"))
                                    .small(),
                            ),
                        )
                        .child(tr("名称"))
                        .child(
                            div().flex_1().min_w(px(120.)).child(
                                Input::new(&doc.name)
                                    .bg(c.surface)
                                    .aria_label(tr("名称"))
                                    .small(),
                            ),
                        ),
                );
            }
        }
        if builtin {
            root = root
                .child(
                    div()
                        .px(px(12.))
                        .pt(px(6.))
                        .text_color(c.muted)
                        .child(tr("规则")),
                )
                .child(
                    div()
                        .mx(px(12.))
                        .my(px(6.))
                        .border_1()
                        .border_color(c.line)
                        .rounded(px(5.))
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .font_family(CODE)
                        .child(
                            div()
                                .bg(c.chrome)
                                .px(px(10.))
                                .h_full()
                                .line_height(px(34.))
                                .border_r_1()
                                .border_color(c.line)
                                .child("1"),
                        )
                        .child(
                            div()
                                .px(px(8.))
                                .truncate()
                                .child(doc.line.read(cx).value().to_string()),
                        ),
                )
                .child(div().px(px(12.)).text_color(c.muted).child(format!(
                    "{} ({})",
                    tr("脚本"),
                    if doc.entry["content"]["kind"] == "javascript" {
                        "JavaScript"
                    } else {
                        "Python"
                    }
                )));
        } else if doc.part == "templates" {
            root = root.child(
                controls(c).child(tr("规则")).child(
                    div().flex_1().child(
                        Input::new(&doc.line)
                            .bg(c.surface)
                            .aria_label(tr("规则"))
                            .readonly(builtin || doc.legacy())
                            .small(),
                    ),
                ),
            );
        }
        if conflict {
            root = root.child(
                controls(c)
                    .text_color(c.bad)
                    .child(if stored.is_null() {
                        tr("条目不存在")
                    } else {
                        tr("规则工作区已变更")
                    })
                    .child(button(cx, "查看差异", Self::compare_edits))
                    .child(button(cx, "采用已保存版本", |r, _, _| {
                        r.confirm = Some(Confirm::Discard)
                    })),
            );
        }
        let editors = div()
            .flex()
            .flex_1()
            .min_h_0()
            .px(px(12.))
            .py(px(8.))
            .font_family(CODE)
            .when_some(
                self.compare.as_ref().filter(|_| other.is_none()),
                |el, compare| {
                    el.child(
                        div().flex_1().min_w_0().child(
                            crate::chrome::source_editor(&compare.before, c)
                                .h(relative(1.))
                                .readonly(true)
                                .aria_label(tr("已保存版本")),
                        ),
                    )
                },
            )
            .child(
                div()
                    .id("rule-text")
                    .flex_1()
                    .min_w_0()
                    .when(doc.part == "files", |el| {
                        el.when(doc.hover.is_some(), |el| el.cursor_pointer())
                            .on_mouse_move(cx.listener(|r, e: &MouseMoveEvent, w, cx| {
                                r.hover_link(
                                    (e.modifiers.control || e.modifiers.platform)
                                        .then_some(e.position),
                                    w,
                                    cx,
                                )
                            }))
                            .on_hover(cx.listener(|r, over: &bool, w, cx| {
                                if !over {
                                    r.hover_link(None, w, cx);
                                }
                            }))
                            .on_modifiers_changed(cx.listener(
                                |r, e: &ModifiersChangedEvent, w, cx| {
                                    r.hover_link(
                                        (e.modifiers.control || e.modifiers.platform)
                                            .then_some(w.mouse_position()),
                                        w,
                                        cx,
                                    )
                                },
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|r, e: &MouseDownEvent, w, cx| {
                                    if let Some(doc) = r.docs.iter_mut().find(|d| d.key == r.active)
                                    {
                                        doc.placeholders.clear();
                                    }
                                    if e.modifiers.control || e.modifiers.platform {
                                        r.hover_link(Some(e.position), w, cx);
                                        if let Some((_, id)) = r
                                            .docs
                                            .iter()
                                            .find(|d| d.key == r.active)
                                            .and_then(|d| d.hover.clone())
                                        {
                                            r.hover_link(None, w, cx);
                                            r.open_doc("values", id, false, w, cx);
                                            cx.stop_propagation();
                                        }
                                    }
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|r, _, _, cx| r.complete(cx)),
                            )
                            .capture_key_down(cx.listener(|r, e: &KeyDownEvent, w, cx| {
                                if r.completion_key(e, w, cx) {
                                    return;
                                }
                                let Some(doc) = r.docs.iter_mut().find(|d| d.key == r.active)
                                else {
                                    return;
                                };
                                if e.keystroke.key == "tab" && !e.keystroke.modifiers.shift {
                                    if let Some((a, b)) = doc.placeholders.pop() {
                                        let value = doc.body.read(cx).value();
                                        let range = value.len().saturating_sub(a)
                                            ..value.len().saturating_sub(b);
                                        if value.get(range.clone()).is_some() {
                                            doc.body.update(cx, |s, cx| {
                                                s.set_selected_range(range, cx)
                                            });
                                            cx.stop_propagation();
                                        }
                                    }
                                } else if matches!(
                                    e.keystroke.key.as_str(),
                                    "escape" | "up" | "down" | "left" | "right"
                                ) || e.keystroke.modifiers.control
                                    || e.keystroke.modifiers.platform
                                {
                                    doc.placeholders.clear();
                                }
                            }))
                    })
                    .child(
                        crate::chrome::source_editor(&doc.body, c)
                            .h(relative(1.))
                            .readonly(builtin || doc.legacy())
                            .aria_label(tr("内容")),
                    ),
            );
        let editors = editors.when(
            doc.script_id().is_some() && (other.is_some() || self.compare.is_none()),
            |el| {
                el.child(
                    div()
                        .w(relative(0.36))
                        .min_w(px(130.))
                        .ml(px(10.))
                        .font_family("Geist")
                        .text_size(crate::ui_font())
                        .flex()
                        .flex_col()
                        .border_1()
                        .border_color(c.line)
                        .rounded(px(5.))
                        .child(
                            div()
                                .px(px(8.))
                                .pt(px(6.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr("脚本控制台")),
                        )
                        .child(self.log_body(doc.script_id(), c)),
                )
            },
        );
        root = root.child(editors).when(other.is_none(), |e| {
            e.children(self.completion_view(&doc.body, c, cx))
        });
        if doc.part == "files" {
            for diag in items(&self.data["files"]["diagnostics"])
                .iter()
                .filter(|item| {
                    item["file"] == doc.previous["name"]
                        && text(&item["group"]) == text(&doc.previous["group"])
                })
                .take(3)
            {
                root = root.child(controls(c).text_color(c.bad).child(format!(
                    "{}  {}",
                    diag["line"],
                    tr_message(text(&diag["message"]))
                )));
            }
        }
        root
    }

    fn edit_action(&self, action: Box<dyn Action>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) {
            doc.body.update(cx, |s, cx| s.focus(w, cx));
            w.dispatch_action(action, cx);
        }
    }

    fn hover_link(
        &mut self,
        position: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .docs
            .iter_mut()
            .find(|d| d.key == self.active && d.part == "files")
        else {
            return;
        };
        let next = position.and_then(|point| {
            let editor = doc.body.read(cx);
            let (offset, _) = editor.index_for_mouse_position(point);
            resource_at(
                text(&doc.entry["text"]),
                offset,
                &doc.entry["scriptBindings"],
                items(&self.data["values"]["values"]),
            )
        });
        if next == doc.hover {
            return;
        }
        doc.hover = next;
        doc.color_link(Colors::new(w), cx);
        cx.notify();
    }

    fn insert(&mut self, snippet: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = self.docs.iter_mut().find(|doc| doc.key == self.active) {
            doc.placeholders.clear();
            doc.body.update(cx, |s, cx| {
                s.focus(w, cx);
                let start = s.selected_range().start;
                let gap = if start == 0 || s.value()[..start].ends_with(char::is_whitespace) {
                    ""
                } else {
                    " "
                };
                s.insert(format!("{gap}{snippet}"), w, cx);
                let end = start + gap.len() + snippet.len();
                let offset = start + gap.len() + snippet.find("://").unwrap_or_default() + 3;
                if snippet.contains("Filter://") {
                    static PLACEHOLDER: LazyLock<regex::Regex> = LazyLock::new(|| {
                        regex::Regex::new(r"\b(name|value|pattern|keyword|path|METHOD)\b").unwrap()
                    });
                    let mut fields = PLACEHOLDER.find_iter(snippet).map(|m| {
                        (end - (snippet.len() - m.start()))..(end - (snippet.len() - m.end()))
                    });
                    if let Some(first) = fields.next() {
                        s.set_selected_range(first, cx);
                        let len = s.value().len();
                        doc.placeholders = fields
                            .filter(|range| range.end <= len)
                            .map(|range| (len - range.start, len - range.end))
                            .collect();
                        doc.placeholders.reverse();
                    }
                } else {
                    s.set_selected_range(offset..end, cx);
                }
            });
        }
    }

    fn snippets(&self, c: Colors, cx: &Context<Self>) -> impl IntoElement + use<> {
        use gpui_kit::component::toolbar::Toolbar;
        let mut toolbar = Toolbar::new("rule-snippet-toolbar")
            .w_full()
            .flex_wrap()
            .gap(px(4.))
            .px(px(12.))
            .py(px(6.));
        let controls: &[(&'static str, &'static str)] = &[
            ("替换请求", "reqBody://{new-request-body}"),
            ("替换响应", "resBody://{new-response-body}"),
            ("重定向 URL", "https://test.example.com/"),
            ("修改请求", ""),
            ("修改响应", ""),
            ("修改请求脚本", "reqScript://{A.check}"),
            ("修改响应脚本", "resScript://{A.format}"),
            ("请求后脚本", "afterReqScript://{A.check}"),
            ("响应后脚本", "afterResScript://{A.format}"),
            ("指向 IP", "host://127.0.0.1"),
            (
                "本地文件响应",
                if cfg!(windows) {
                    r"file://D:\mock_data\response.json"
                } else {
                    "file:///Users/me/mock_data/response.json"
                },
            ),
            ("延迟", ""),
            ("条件过滤", ""),
            ("直接返回", ""),
            ("更多", ""),
        ];
        for &(label, snippet) in controls {
            if !snippet.is_empty() {
                toolbar = toolbar.content(
                    button(cx, label, move |r, w, cx| r.insert(snippet, w, cx))
                        .px(px(4.))
                        .tooltip(if snippet.starts_with("after") {
                            tr("仅修改抓包展示内容，不影响实际通信")
                        } else {
                            snippet
                        }),
                );
                continue;
            }
            let view = cx.weak_entity();
            toolbar = toolbar.content(
                Button::new(label)
                    .small()
                    .px(px(4.))
                    .h(px(26.))
                    .label(tr(label))
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, w, cx| {
                        let mut menu = menu.min_w(px(180.));
                        let weak = view.clone();
                        let item = move |label: &'static str, text: String| {
                            let weak = weak.clone();
                            menu_item(tr(label), false, None).on_click(move |_, w, cx| {
                                let _ = weak.update(cx, |r, cx| {
                                    r.insert(&text, w, cx);
                                    cx.notify();
                                });
                            })
                        };
                        let options: &[(&'static str, &'static str)] = match label {
                            "修改请求" => &[
                                ("设置请求头", "reqHeaders://x-debug=1"),
                                ("设置查询参数", "urlParams://scene=test"),
                                ("改写请求方法", "method://PATCH"),
                                ("替换正文片段", "reqReplace://old=new"),
                                ("合并 JSON 字段", "reqMerge://{request-patch.json}"),
                            ],
                            "修改响应" => &[
                                ("设置响应头", "resHeaders://content-type=application/json"),
                                ("修改响应状态码", "replaceStatus://403"),
                                ("替换正文片段", "resReplace://old=new"),
                                ("合并 JSON 字段", "resMerge://{response-patch.json}"),
                            ],
                            "延迟" => &[
                                ("请求延迟", "reqDelay://1000"),
                                ("响应延迟", "resDelay://2000"),
                            ],
                            "更多" => &[
                                ("排除指定方法", "excludeFilter://m:OPTIONS"),
                                ("替换请求头片段", "headerReplace://req.accept:html=plain"),
                                (
                                    "替换响应头片段",
                                    "headerReplace://res.content-type:html=plain",
                                ),
                                ("删除请求头", "delete://reqHeaders.x-debug"),
                                ("删除响应头", "delete://resHeaders.x-debug"),
                                ("优先匹配", "lineProps://important"),
                                ("断点", "breakpoint://request"),
                            ],
                            "直接返回" => {
                                for code in ["200", "400", "401", "403", "404", "429", "500", "503"]
                                {
                                    menu = menu.item(item(code, format!("statusCode://{code}")));
                                }
                                &[]
                            }
                            _ => {
                                let groups: &[(
                                    &'static str,
                                    &'static [(&'static str, &'static str)],
                                )] = &[
                                    (
                                        "请求方法",
                                        &[
                                            ("GET", "m:GET"),
                                            ("POST", "m:POST"),
                                            ("PUT", "m:PUT"),
                                            ("PATCH", "m:PATCH"),
                                            ("DELETE", "m:DELETE"),
                                            ("HEAD", "m:HEAD"),
                                            ("OPTIONS", "m:OPTIONS"),
                                            ("自定义方法", "m:METHOD"),
                                            ("正则匹配", "m:/pattern/i"),
                                            ("取反匹配", "m:!METHOD"),
                                        ],
                                    ),
                                    (
                                        "请求头",
                                        &[
                                            ("存在", "reqH:name"),
                                            ("不存在", "reqH:!name"),
                                            ("包含", "reqH:name=value"),
                                            ("不包含", "reqH:name!=value"),
                                            ("完全匹配（正则）", "reqH:name=/^value$/"),
                                            ("正则匹配", "reqH:name=/pattern/i"),
                                            ("User-Agent 包含", "reqH:user-agent=value"),
                                            ("Content-Type 包含", "reqH:content-type=value"),
                                            ("Cookie 包含", "reqH:cookie=value"),
                                            ("Authorization 存在", "reqH:authorization"),
                                        ],
                                    ),
                                    (
                                        "请求体",
                                        &[
                                            ("包含", "b:keyword"),
                                            ("不包含", "b:!keyword"),
                                            ("正则匹配", "b:/pattern/i"),
                                            ("正则不匹配", "b:!/pattern/i"),
                                        ],
                                    ),
                                    (
                                        "URL",
                                        &[
                                            ("正则匹配", "/pattern/i"),
                                            ("正则不匹配", "!/pattern/i"),
                                            ("路径通配符", "*/path/*"),
                                            ("路径通配符取反", "!*/path/*"),
                                        ],
                                    ),
                                ];
                                for (prefix, title) in [
                                    ("include", "包含过滤 · 满足任一即可"),
                                    ("exclude", "排除过滤 · 命中任一即排除"),
                                ] {
                                    if prefix == "exclude" {
                                        menu = menu.separator();
                                    }
                                    menu = menu.item(PopupMenuItem::new(tr(title)).disabled(true));
                                    for &(group, fields) in groups {
                                        let item = item.clone();
                                        menu = menu.submenu(
                                            tr(group),
                                            w,
                                            cx,
                                            move |mut choices, _, _| {
                                                for &(name, operand) in fields {
                                                    choices = choices.item(item(
                                                        name,
                                                        format!("{prefix}Filter://{operand}"),
                                                    ));
                                                }
                                                choices
                                            },
                                        );
                                    }
                                }
                                &[]
                            }
                        };
                        for &(label, syntax) in options {
                            menu = menu.item(item(label, syntax.into()));
                        }
                        menu
                    }),
            );
        }
        div()
            .id("rule-snippet-scroll")
            .w_full()
            .flex_none()
            .h_auto()
            .max_h(px(130.))
            .overflow_y_scrollbar()
            .border_b_1()
            .border_color(c.line)
            .child(toolbar)
    }
}

#[cfg(test)]
mod tests {
    use super::{capture_file, format_json, json, key, pretty_json, resource_at};
    #[test]
    fn ctrl_click_distinguishes_bound_and_ambiguous_resources() {
        let values = [
            json!({"id":"a","group":"a","name":"同名","kind":"python"}),
            json!({"id":"b","group":"b","name":"同名","kind":"python"}),
        ];
        let line = "* reqScript://{同名}";
        let offset = line.find('名').unwrap();
        assert!(resource_at(line, offset, &json!({}), &values).is_none());
        assert_eq!(
            resource_at(line, offset, &json!({"同名":"b"}), &values)
                .unwrap()
                .1,
            key("values", &values[1])
        );
        let line = "* reqScript://{/a/同名}";
        assert_eq!(
            resource_at(line, line.find('名').unwrap(), &json!({}), &values)
                .unwrap()
                .1,
            key("values", &values[0])
        );
    }
    #[test]
    fn legacy_preview_is_a_separate_disabled_copy() {
        let legacy = json!({"part":"script_rules","entry":{"name":"rule","enabled":true,"text":"* reqScript://{a}","group":"folder","id":"old"}});
        let original = legacy.clone();
        let copy = super::legacy_copy("files", &legacy);
        assert_eq!(copy["enabled"], false);
        assert_eq!(copy["text"], legacy["entry"]["text"]);
        assert_ne!(
            super::legacy_copy("values", &legacy)["id"],
            legacy["entry"]["id"]
        );
        assert_eq!(legacy, original);
    }
    #[test]
    fn formatting_is_lossless() {
        let raw = r#"{"n":12345678901234567890123,"n":1.00e-3,"s":"a, ] \"","empty":[]}"#;
        let pretty = pretty_json(raw).unwrap();
        assert!(
            pretty.contains("12345678901234567890123")
                && pretty.contains("1.00e-3")
                && pretty.contains(r#""a, ] \"""#)
        );
        assert_eq!(pretty.matches("\"n\"").count(), 2);
        assert_eq!(format_json(&pretty, false).unwrap(), raw);
        assert_eq!(pretty_json(&pretty).unwrap(), pretty);
        assert!(pretty_json("{").is_err());
    }
    #[test]
    fn capture_scopes_disabled_rule_to_url_and_method() {
        let rule = capture_file(
            &json!({"method":"POST","url":"http://localhost/a b","action":"add-breakpoint"}),
        );
        assert_eq!(
            rule["text"],
            "$http://localhost/a%20b breakpoint://request includeFilter://m:POST"
        );
        assert_eq!(rule["enabled"], false);
    }
}
