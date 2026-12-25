use super::editor::{identity, key};
use super::*;
static BUILTINS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("templates.json")).expect("bundled script templates")
});

pub(super) fn builtins() -> &'static [Value] {
    if !ENGLISH.get() {
        return &BUILTINS;
    }
    static EN: LazyLock<Vec<Value>> = LazyLock::new(|| {
        BUILTINS
            .iter()
            .map(|base| {
                let name = text(&base["name"]);
                let label = tr(name);
                let mut entry = base.clone();
                entry["name"] = json!(label);
                entry["content"]["script_name"] = json!(label);
                entry["content"]["line"] =
                    json!(text(&base["content"]["line"]).replace(name, label));
                let mut script = String::new();
                for line in text(&base["content"]["text"]).split_inclusive('\n') {
                    let content = line.trim();
                    let comment = content
                        .strip_prefix("# shortcut: ")
                        .or_else(|| content.strip_prefix("# "))
                        .or_else(|| content.strip_prefix("// "));
                    if let Some(label) = comment {
                        script.push_str(&line.replacen(label, tr(label), 1));
                    } else {
                        script.push_str(line);
                    }
                }
                entry["content"]["text"] = json!(script);
                entry
            })
            .collect()
    });
    &EN
}
pub(super) struct Tree {
    query: HashMap<&'static str, Entity<InputState>>,
    folded: BTreeSet<String>,
    selected: BTreeSet<String>,
    anchor: String,
    cursor: String,
    pub(super) scroll: ScrollHandle,
    focus: FocusHandle,
    pub prompt: Option<(&'static str, Entity<InputState>)>,
    undo: BTreeMap<&'static str, Vec<String>>,
}
impl Tree {
    pub fn reset(&mut self) {
        self.selected.clear();
        self.prompt = None;
        self.anchor.clear();
        self.cursor.clear();
    }
    pub fn new(w: &mut Window, cx: &mut Context<Rules>) -> Self {
        let query = [
            ("files", "搜索规则"),
            ("values", "搜索规则资源"),
            ("templates", "搜索模板"),
        ]
        .into_iter()
        .map(|(part, label)| {
            let field = cx.new(|cx| InputState::new(w, cx).placeholder(tr(label)));
            cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            (part, field)
        })
        .collect();
        Self {
            query,
            folded: BTreeSet::new(),
            selected: BTreeSet::new(),
            anchor: String::new(),
            cursor: String::new(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            prompt: None,
            undo: BTreeMap::new(),
        }
    }
    pub fn reveal(&mut self, part: &str, group: &str, w: &mut Window, cx: &mut Context<Rules>) {
        self.query[part].update(cx, |s, cx| s.set_value("", w, cx));
        self.folded.retain(|p| !under(group, p));
        self.selected.clear();
    }
}
fn under(group: &str, folder: &str) -> bool {
    group == folder
        || group
            .strip_prefix(folder)
            .is_some_and(|s| s.starts_with('/'))
}
fn path(group: &str, name: &str) -> String {
    if group.is_empty() {
        name.into()
    } else {
        format!("{group}/{name}")
    }
}
#[derive(Clone)]
pub(super) struct Node {
    pub key: String,
    pub name: String,
    pub group: String,
    folder: bool,
    enabled: bool,
    dirty: bool,
    date: String,
}
struct Drag(Node, usize);
#[derive(Copy, Clone, PartialEq)]
enum DropZone {
    Before,
    Into,
    After,
}
fn drop_zone(fraction: f32, folder: bool) -> DropZone {
    if folder && (0.25..=0.75).contains(&fraction) {
        DropZone::Into
    } else if fraction < 0.5 {
        DropZone::Before
    } else {
        DropZone::After
    }
}
impl Render for Drag {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        div()
            .bg(c.chrome)
            .text_color(c.text)
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .child(if self.1 > 1 {
                format!("{} {} {}", tr("移动"), self.1, tr("项"))
            } else {
                self.0.name.clone()
            })
    }
}
fn list(nodes: Vec<Node>) -> Vec<Node> {
    let mut groups: BTreeMap<String, Vec<Node>> = BTreeMap::new();
    for n in nodes {
        groups.entry(n.group.clone()).or_default().push(n);
    }
    let mut stack = groups.remove("").unwrap_or_default();
    stack.reverse();
    let mut result = Vec::new();
    while let Some(n) = stack.pop() {
        if n.folder
            && let Some(children) = groups.remove(&path(&n.group, &n.name))
        {
            stack.extend(children.into_iter().rev());
        }
        result.push(n);
    }
    result
}
impl Rules {
    pub(super) fn templates_menu(&self, cx: &Context<Rules>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        let can_save = self
            .docs
            .iter()
            .any(|d| d.key == self.active && d.part == "files");
        let local = self
            .stored("templates")
            .iter()
            .map(|entry| (key("templates", entry), text(&entry["name"]).to_owned()))
            .collect::<Vec<_>>();
        Button::new("templates")
            .small()
            .label(format!("{} ▾", tr("脚本模板")))
            .dropdown_menu(move |mut menu, _, _| {
                for (i, entry) in builtins().iter().enumerate() {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(text(&entry["name"]).to_owned()).on_click(
                            move |_, w, cx| {
                                let _ = view.update(cx, |r, cx| r.open_builtin(i, true, w, cx));
                            },
                        ),
                    );
                }
                if !local.is_empty() {
                    menu = menu.separator();
                }
                for (id, label) in &local {
                    let id = id.clone();
                    let view = view.clone();
                    menu =
                        menu.item(PopupMenuItem::new(label.clone()).on_click(move |_, w, cx| {
                            let _ = view.update(cx, |r, cx| {
                                r.open_doc("templates", id.clone(), true, w, cx)
                            });
                        }));
                }
                let view = view.clone();
                menu.separator().item(
                    PopupMenuItem::new(tr("将当前规则保存为模板…"))
                        .disabled(!can_save)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |r, cx| {
                                r.template_from_line(cx);
                                cx.notify()
                            });
                        }),
                )
            })
    }
    pub(super) fn rule_menu(&self, cx: &Context<Rules>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        Button::new("rule-tools")
            .small()
            .label(format!("{} ▾", tr("规则工具")))
            .dropdown_menu(move |mut menu, _, _| {
                for (label, page) in [
                    ("重写语法帮助", "rewrite_help"),
                    ("脚本语法帮助", "script_help"),
                    ("脚本控制台", "script_logs"),
                    ("Python 环境", "script_runtime"),
                    ("断点队列", "breakpoints"),
                ] {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(tr(label)).on_click(move |_, w, cx| {
                        let _ = view.update(cx, |r, cx| {
                            r.open(page, Value::Null, w, cx);
                            cx.emit(Navigate("rules_document", Value::Null));
                        });
                    }));
                }
                menu
            })
    }
    pub(super) fn open_builtin(
        &mut self,
        i: usize,
        preview: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = &builtins()[i];
        self.show_doc(cx);
        let id = key("templates", entry);
        self.open_doc("templates", id, preview, w, cx);
    }
    fn part(&self) -> &'static str {
        self.part
    }
    pub(super) fn nodes(&self, part: &str) -> Vec<Node> {
        let drafts = &self.workspace["drafts"];
        let mut nodes = Vec::new();
        let mut keys = BTreeSet::new();
        let mut folders = BTreeSet::new();
        let mut add = |id: String, item: &Value, dirty| {
            if !keys.insert(id.clone()) {
                return;
            }
            let group = text(&item["group"]).to_owned();
            folders.insert(group.clone());
            nodes.push(Node {
                key: id,
                group,
                name: text(&item["name"]).into(),
                folder: false,
                enabled: item["enabled"] == true,
                dirty,
                date: text(&self.data[part]["modified"][identity(part, item)]).into(),
            });
        };
        for entry in self.stored(part) {
            let id = key(part, entry);
            let draft = &drafts[&id];
            add(
                id,
                if draft.is_null() {
                    entry
                } else {
                    &draft["entry"]
                },
                !draft.is_null(),
            );
        }
        if let Some(map) = drafts.as_object() {
            for (id, draft) in map {
                if draft["part"] == part {
                    add(id.clone(), &draft["entry"], true);
                }
            }
        }
        let paths = if part == "templates" {
            &self.workspace["templates"]["groups"]
        } else {
            &self.workspace["folders"][part]
        };
        folders.extend(items(paths).iter().map(|v| text(v).to_owned()));
        let mut seen = BTreeSet::new();
        for folder in &folders {
            let mut p = folder.as_str();
            while !p.is_empty() && seen.insert(p) {
                let (group, name) = p.rsplit_once('/').unwrap_or(("", p));
                let date = nodes
                    .iter()
                    .filter(|n| under(&n.group, p))
                    .map(|n| &n.date)
                    .max()
                    .cloned()
                    .unwrap_or_default();
                nodes.push(Node {
                    key: json!(["folder", p]).to_string(),
                    group: group.into(),
                    name: name.into(),
                    folder: true,
                    dirty: false,
                    enabled: false,
                    date,
                });
                p = group;
            }
        }
        let ranks: BTreeMap<_, _> = items(&self.workspace["tree_order"][part])
            .iter()
            .enumerate()
            .map(|(i, k)| (text(k), i))
            .collect();
        nodes.sort_by_key(|n| ranks.get(n.key.as_str()).copied().unwrap_or(usize::MAX));
        list(nodes)
    }
    fn visible(&self, cx: &App) -> Vec<Node> {
        let query = self.tree.query[self.part].read(cx).value().to_lowercase();
        let mut nodes = self.nodes(self.part());
        if query.is_empty() {
            nodes.retain(|n| !self.tree.folded.iter().any(|p| under(&n.group, p)));
        } else {
            let matches: Vec<_> = nodes
                .iter()
                .filter(|n| path(&n.group, &n.name).to_lowercase().contains(&query))
                .map(|n| n.group.clone())
                .collect();
            nodes.retain(|n| {
                path(&n.group, &n.name).to_lowercase().contains(&query)
                    || n.folder && matches.iter().any(|g| under(g, &path(&n.group, &n.name)))
            });
        }
        nodes
    }
    fn set_order(&mut self, part: &'static str, order: Vec<String>) {
        self.workspace["tree_order"][part] = json!(order);
        self.client
            .send(json!({"type":"rule_tree_order","part":part,"order":order}));
    }
    fn sort(&mut self, mode: usize) {
        let part = self.part();
        if mode == 4 {
            if let Some(order) = self.tree.undo.remove(part) {
                self.set_order(part, order);
            }
            return;
        }
        let mut nodes = self.nodes(part);
        self.tree
            .undo
            .insert(part, nodes.iter().map(|n| n.key.clone()).collect());
        nodes.sort_by(|a, b| {
            b.folder.cmp(&a.folder).then_with(|| {
                if mode >= 2 && a.date.is_empty() != b.date.is_empty() {
                    return a.date.is_empty().cmp(&b.date.is_empty());
                }
                let order = if mode < 2 {
                    a.name.to_lowercase().cmp(&b.name.to_lowercase())
                } else {
                    a.date.cmp(&b.date)
                };
                if mode % 2 == 1 {
                    order.reverse()
                } else {
                    order
                }
            })
        });
        self.set_order(part, list(nodes).into_iter().map(|n| n.key).collect());
    }
    fn folder(&self) -> String {
        self.nodes(self.part())
            .iter()
            .find(|n| self.tree.selected.contains(&n.key))
            .map(|n| {
                if n.folder {
                    path(&n.group, &n.name)
                } else {
                    n.group.clone()
                }
            })
            .unwrap_or_default()
    }
    fn folders(&mut self, part: &str, folders: Vec<String>) {
        self.workspace["folders"][part] = json!(folders);
        self.client
            .send(json!({"type":"rule_folders","part":part,"folders":folders}));
    }
    fn move_destinations(&self) -> Vec<String> {
        let moving = self.selection();
        std::iter::once(String::new())
            .chain(
                self.nodes(self.part())
                    .into_iter()
                    .filter(|n| n.folder)
                    .map(|n| path(&n.group, &n.name)),
            )
            .filter(|target| {
                !moving
                    .iter()
                    .any(|n| n.folder && under(target, &path(&n.group, &n.name)))
            })
            .collect()
    }
    fn prompt(&mut self, kind: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if kind == "move" {
            let selected = self.selection();
            let dest = if selected.len() == 1 {
                selected[0].group.as_str()
            } else {
                ""
            };
            self.tree.prompt = Some((kind, input(dest, w, cx)));
            w.focus(&self.tree.focus, cx);
            cx.notify();
            return;
        }
        let initial = if kind == "rename" {
            self.selection()
                .first()
                .map(|n| n.name.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let name = input(&initial, w, cx);
        name.update(cx, |s, cx| s.focus(w, cx));
        self.tree.prompt = Some((kind, name));
    }
    fn create(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, control)) = &self.tree.prompt else {
            return;
        };
        let kind = *kind;
        let name = control.read(cx).value().trim().to_owned();
        let part = self.part();
        let group = self.folder();
        if kind == "move" {
            let target = control.read(cx).value().to_string();
            if !self.move_destinations().contains(&target) {
                self.error = tr("列表已更新，请重试").into();
                return;
            }
            let selected = self.selection();
            if selected.len() == 1 && selected[0].group == target {
                self.tree.prompt = None;
            } else {
                self.move_nodes(&target, None, None);
            }
            return;
        }
        if kind == "delete" {
            self.delete_tree();
            return;
        }
        if name.is_empty() || name.contains(['/', '\\']) {
            self.error = tr("请输入有效名称").into();
            return;
        }
        if kind == "rename" {
            if let Some(node) = self.selection().first() {
                self.move_nodes(&node.group, None, Some(&name));
            }
            return;
        }
        if self
            .nodes(part)
            .iter()
            .any(|n| n.group == group && n.name == name)
        {
            self.error = tr("当前文件夹已存在同名条目").into();
            return;
        }
        self.tree.prompt = None;
        if kind == "folder" {
            if part == "templates" {
                let mut library = self.workspace["templates"].clone();
                let mut groups = items(&library["groups"]).to_vec();
                groups.push(json!(name));
                library["groups"] = json!(groups);
                self.request(
                    json!({"type":"save_script_templates","library":library}),
                    move |r, _, _, _| r.workspace["templates"] = library,
                );
                return;
            }
            let mut folders: Vec<_> = items(&self.workspace["folders"][part])
                .iter()
                .map(|p| text(p).into())
                .collect();
            folders.push(path(&group, &name));
            self.folders(part, folders);
            return;
        }
        let entry = match part {
            "files" => json!({"group":group,"name":name,"enabled":false,"text":""}),
            "templates" => {
                json!({"id":uid(),"group":group,"name":name,"content":{"line":"* reqScript://{main}","script_name":"main","kind":kind,"text":if kind=="python"{"def onRequest(context, request):\n    return request\n"}else{"function onRequest(context, request) {\n    return request;\n}\n"}}})
            }
            _ => {
                json!({"group":group,"name":name,"id":uid(),"kind":kind,"text":if kind=="python"{"def onRequest(context, request):\n    return request\n\n\ndef onResponse(context, response):\n    return response\n\n\ndef afterRequest(context, request):\n    return request\n\n\ndef afterResponse(context, response):\n    return response\n"}else{""}})
            }
        };
        self.new_entry(part, entry, Value::Null, w, cx);
    }
    fn selection(&self) -> Vec<Node> {
        let nodes = self.nodes(self.part());
        let folders: Vec<_> = nodes
            .iter()
            .filter(|n| n.folder && self.tree.selected.contains(&n.key))
            .map(|n| path(&n.group, &n.name))
            .collect();
        nodes
            .into_iter()
            .filter(|n| {
                self.tree.selected.contains(&n.key) || folders.iter().any(|p| under(&n.group, p))
            })
            .collect()
    }
    fn delete_tree(&mut self) {
        let part = self.part();
        let selected = self.selection();
        let keys: BTreeSet<_> = selected.iter().map(|n| n.key.clone()).collect();
        if keys.is_empty() {
            return;
        }
        let positions: Vec<_> = self
            .stored(part)
            .iter()
            .enumerate()
            .filter(|(_, v)| keys.contains(&key(part, v)))
            .map(|(i, _)| i)
            .collect();
        let mut library = self.workspace["templates"].clone();
        let action = if part == "templates" {
            if let Some(group) = selected.iter().find(|node| node.folder) {
                let name = path(&group.group, &group.name);
                let mut entries = self.stored(part).to_vec();
                let mut names = BTreeSet::new();
                for entry in &mut entries {
                    if entry["group"] == name {
                        entry["group"] = json!("");
                    }
                    if text(&entry["group"]).is_empty()
                        && !names.insert(text(&entry["name"]).to_owned())
                    {
                        self.error = tr("顶层已有同名模板，请先重命名").into();
                        return;
                    }
                }
                library["entries"] = json!(entries);
                library["groups"] = json!(
                    items(&library["groups"])
                        .iter()
                        .filter(|g| **g != name)
                        .collect::<Vec<_>>()
                );
                self.request(
                    json!({"type":"save_script_templates","library":library}),
                    move |r, _, w, cx| {
                        r.workspace["templates"] = library;
                        r.tree.prompt = None;
                        r.tree.selected.clear();
                        r.refresh_docs(w, cx);
                    },
                );
                return;
            }
            library["entries"] = json!(
                self.stored(part)
                    .iter()
                    .filter(|e| !keys.contains(&key(part, e)))
                    .collect::<Vec<_>>()
            );
            library["groups"] = json!(
                items(&library["groups"])
                    .iter()
                    .filter(|g| !keys.contains(&json!(["folder", g]).to_string()))
                    .collect::<Vec<_>>()
            );
            json!({"type":"save_script_templates","library":library})
        } else {
            json!({"type":"delete_tree","part":part,"expected":self.data[part]["treeRevision"],"positions":positions})
        };
        let finish = move |r: &mut Rules| {
            if part == "templates" {
                r.workspace["templates"] = library;
            } else {
                let folders = items(&r.workspace["folders"][part])
                    .iter()
                    .filter(|g| !keys.contains(&json!(["folder", g]).to_string()))
                    .map(|g| text(g).into())
                    .collect();
                r.folders(part, folders);
                for id in &keys {
                    if !r.workspace["drafts"][id].is_null() {
                        r.cache(id, Value::Null);
                    }
                }
            }
            for id in keys {
                r.remove_doc(&id);
            }
            r.tree.prompt = None;
            r.tree.selected.clear();
        };
        if part != "templates" && positions.is_empty() {
            finish(self);
        } else {
            self.request(action, move |r, data, _, _| {
                if part != "templates" {
                    r.data[part] = data.clone();
                }
                finish(r);
                r.sync();
            });
        }
    }
    fn toggle(&mut self, id: &str) {
        if self.part() != "files" || !self.workspace["drafts"][id].is_null() {
            return;
        }
        let entry = self.stored_entry("files", id);
        if entry.is_null() {
            return;
        }
        let mut changed = entry.clone();
        changed["enabled"] = json!(entry["enabled"] != true);
        self.request(
            json!({"type":"save","part":"files","previous":entry,"entry":changed}),
            |r, data, w, cx| {
                r.data["files"] = data.clone();
                r.refresh_docs(w, cx);
            },
        );
    }
    fn drop_node(&mut self, drag: &Node, target: &Node, zone: DropZone) {
        if target.key == drag.key || self.part() == "templates" {
            return;
        }
        if !self.tree.selected.contains(&drag.key) {
            self.tree.selected = BTreeSet::from([drag.key.clone()]);
        }
        if zone == DropZone::Into && target.folder {
            self.move_nodes(&path(&target.group, &target.name), None, None);
        } else {
            self.move_nodes(
                &target.group,
                Some((&target.key, zone == DropZone::After)),
                None,
            );
        }
    }

    fn move_nodes(&mut self, group: &str, anchor: Option<(&str, bool)>, rename: Option<&str>) {
        let part = self.part();
        if self.pending.is_some() {
            return;
        }
        let selection = self.selection();
        if selection.is_empty()
            || anchor.is_some_and(|(id, _)| selection.iter().any(|n| n.key == id))
        {
            return;
        }
        let mut nodes = self.nodes(part);
        let mut folders = BTreeMap::new();
        let mut changed = BTreeMap::new();
        let mut mapped = BTreeMap::new();
        for n in &selection {
            if !n.folder {
                continue;
            }
            let old = path(&n.group, &n.name);
            if under(group, &old) {
                self.error = tr("不能将文件夹移入自身或其子文件夹").into();
                return;
            }
            let new = folders
                .iter()
                .find_map(|(src, dest): (&String, &String)| {
                    under(&old, src).then(|| format!("{dest}{}", &old[src.len()..]))
                })
                .unwrap_or_else(|| path(group, rename.unwrap_or(&n.name)));
            folders.insert(old, new);
        }
        let keys: BTreeSet<_> = selection.iter().map(|n| &n.key).collect();
        let mut names = BTreeSet::new();
        let mut destinations = Vec::new();
        for node in &mut nodes {
            if keys.contains(&node.key) {
                let old = node.key.clone();
                if node.folder {
                    let target = &folders[&path(&node.group, &node.name)];
                    let (parent, name) = target.rsplit_once('/').unwrap_or(("", target));
                    node.name = name.into();
                    node.group = parent.into();
                    node.key = json!(["folder", target]).to_string();
                } else {
                    let folder = folders.get(&node.group);
                    node.group = folder.cloned().unwrap_or_else(|| group.to_owned());
                    if folder.is_none()
                        && let Some(name) = rename
                    {
                        node.name = name.to_owned();
                    }
                    changed.insert(old.clone(), (node.group.clone(), node.name.clone()));
                    if part == "files" && !self.stored_entry(part, &old).is_null() {
                        node.key = key(part, &json!({"group":node.group,"name":node.name}));
                    }
                }
                mapped.insert(old, node.key.clone());
            }
            if !names.insert((node.folder, node.group.clone(), node.name.clone())) {
                self.error = tr("目标位置已有同名条目").into();
                return;
            }
            if node.folder {
                destinations.push(path(&node.group, &node.name));
            }
        }
        let moved: BTreeSet<_> = mapped.values().cloned().collect();
        if rename.is_none() {
            let (selected, mut others): (Vec<_>, Vec<_>) =
                nodes.into_iter().partition(|n| moved.contains(&n.key));
            let at = anchor
                .and_then(|(key, after)| {
                    others
                        .iter()
                        .position(|n| n.key == key)
                        .map(|i| i + usize::from(after))
                })
                .unwrap_or(others.len());
            others.splice(at..at, selected);
            nodes = list(others);
        }
        let order: Vec<_> = nodes.into_iter().map(|n| n.key).collect();
        let mut saved = Vec::new();
        let mut moving = Vec::new();
        for entry in self.stored(part) {
            let mut entry = entry.clone();
            let id = key(part, &entry);
            if let Some((group, name)) = changed.get(&id) {
                entry["group"] = json!(group);
                if rename.is_some() && self.tree.selected.contains(&id) {
                    entry["name"] = json!(name);
                }
                if rename.is_none() {
                    moving.push(entry);
                    continue;
                }
            }
            saved.push(entry);
        }
        if !moving.is_empty() {
            let rank: BTreeMap<_, _> = order.iter().enumerate().map(|(i, k)| (k, i)).collect();
            moving.sort_by_key(|e| rank.get(&key(part, e)).copied().unwrap_or(usize::MAX));
            let marker = order
                .iter()
                .position(|id| moved.contains(id))
                .unwrap_or_default();
            let next = order[marker..]
                .iter()
                .filter(|id| !moved.contains(*id))
                .find_map(|id| saved.iter().position(|e| key(part, e) == *id));
            let at = next.unwrap_or(saved.len());
            saved.splice(at..at, moving);
        }
        let action = if part == "templates" {
            json!({"type":"save_script_templates","library":{"entries":saved,"groups":destinations}})
        } else {
            json!({"type":"save_tree","part":part,"expected":self.stored(part),"entries":saved})
        };
        self.request(action, move |r, data, w, cx| {
            if part == "templates" {
                r.workspace["templates"] = json!({"entries":saved,"groups":destinations});
            } else {
                r.data[part] = data.clone();
                r.folders(part, destinations);
            }
            for (old, (group, name)) in changed {
                let next = &mapped[&old];
                let mut draft = r.workspace["drafts"][&old].clone();
                if !draft.is_null() {
                    draft["entry"]["group"] = json!(group);
                    draft["entry"]["name"] = json!(name);
                    if !draft["previous"].is_null() {
                        draft["previous"]["group"] = json!(group);
                        draft["previous"]["name"] = json!(name);
                        let current = r.stored_entry(part, next);
                        if text(&draft["previous"]["text"]) == text(&current["text"]) {
                            draft["previous"] = current.clone();
                        }
                    }
                    if old != *next {
                        r.cache(&old, Value::Null);
                    }
                    r.cache(next, draft.clone());
                }
                if let Some(doc) = r.docs.iter_mut().find(|doc| doc.key == old) {
                    doc.key = next.clone();
                    if !draft.is_null() {
                        doc.previous = draft["previous"].clone();
                        doc.entry = draft["entry"].clone();
                    }
                    doc.group.update(cx, |s, cx| s.set_value(group, w, cx));
                    doc.name.update(cx, |s, cx| s.set_value(name, w, cx));
                }
            }
            if let Some(next) = mapped.get(&r.active) {
                r.active = next.clone();
            }
            r.tree.selected = r
                .tree
                .selected
                .iter()
                .map(|id| mapped.get(id).unwrap_or(id).clone())
                .collect();
            r.tree.prompt = None;
            r.tree.undo.remove(part);
            r.set_order(part, order);
            r.refresh_docs(w, cx);
            r.sync();
        });
    }

    fn save_folder(&mut self, folder: &str) {
        let part = self.part();
        let Some(drafts) = self.workspace["drafts"].as_object() else {
            return;
        };
        let mut entries = self.stored(part).to_vec();
        let mut done = Vec::new();
        for (id, draft) in drafts {
            let entry = &draft["entry"];
            if draft["part"] != part || !under(text(&entry["group"]), folder) {
                continue;
            }
            if !draft["script"].is_null() {
                self.error = tr("请先保存草稿").into();
                return;
            }
            if draft["previous"].is_null() {
                entries.push(entry.clone());
            } else if let Some(current) = entries.iter_mut().find(|e| **e == draft["previous"]) {
                *current = entry.clone();
            } else {
                self.error = tr("条目已变更，请刷新后保存").into();
                return;
            }
            done.push((id.clone(), key(part, entry), draft.clone()));
        }
        if done.is_empty() {
            return;
        }
        self.request(
            json!({"type":"save_tree","part":part,"expected":self.stored(part),"entries":entries}),
            move |r, data, w, cx| {
                r.data[part] = data.clone();
                for (id, next, draft) in done {
                    if r.workspace["drafts"][&id] != draft {
                        continue;
                    }
                    r.cache(&id, Value::Null);
                    if let Some(doc) = r.docs.iter_mut().find(|d| d.key == id) {
                        doc.key = next.clone();
                    }
                    if r.active == id {
                        r.active = next;
                    }
                }
                r.refresh_docs(w, cx);
                r.sync();
            },
        );
    }

    fn node_action(&mut self, node: &Node, action: &str, w: &mut Window, cx: &mut Context<Self>) {
        let part = self.part();
        let folder = path(&node.group, &node.name);
        match action {
            "save" => self.save_folder(&folder),
            "up" | "down" => {
                let siblings = self
                    .nodes(part)
                    .into_iter()
                    .filter(|n| n.group == node.group)
                    .collect::<Vec<_>>();
                let Some(index) = siblings.iter().position(|n| n.key == node.key) else {
                    return;
                };
                let dest = if action == "up" {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                if let Some(other) = siblings.get(dest) {
                    self.move_nodes(&node.group, Some((&other.key, action == "down")), None);
                }
            }
            "copy" | "duplicate" => {
                let draft = &self.workspace["drafts"][&node.key];
                let mut entry = if draft.is_null() {
                    self.stored_entry(part, &node.key).clone()
                } else {
                    draft["entry"].clone()
                };
                if entry.is_null() {
                    return;
                }
                if action == "copy" {
                    let content = if part == "templates" {
                        &entry["content"]
                    } else {
                        &entry
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(text(&content["text"]).into()));
                    self.notice = tr("已复制").into();
                } else {
                    if part != "files" {
                        entry["id"] = json!(uid());
                    }
                    self.new_entry(part, entry, Value::Null, w, cx);
                }
            }
            "rename" => self.prompt("rename", w, cx),
            "delete" => self.prompt("delete", w, cx),
            "import" => self.start_import(part == "values", folder),
            "export" => self.request(
                json!({"type":"export","values":part=="values","folder":folder}),
                |r, data, _, _| r.notice = text(&data["name"]).into(),
            ),
            _ => (),
        }
    }

    fn select_node(&mut self, node: &Node, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let modifiers = e.modifiers();
        let id = &node.key;
        if modifiers.shift {
            let rows = self.visible(cx);
            if let (Some(a), Some(b)) = (
                rows.iter().position(|n| n.key == self.tree.anchor),
                rows.iter().position(|n| n.key == *id),
            ) {
                self.tree.selected = rows[a.min(b)..=a.max(b)]
                    .iter()
                    .map(|n| n.key.clone())
                    .collect();
                return;
            }
        }
        self.tree.anchor = id.clone();
        if modifiers.control || modifiers.platform {
            if !self.tree.selected.insert(id.clone()) {
                self.tree.selected.remove(id);
            }
        } else {
            self.tree.selected = BTreeSet::from([id.clone()]);
            if node.folder {
                let folder = path(&node.group, &node.name);
                if !self.tree.folded.remove(&folder) {
                    self.tree.folded.insert(folder);
                }
            } else {
                self.open_doc(self.part(), id.clone(), e.click_count() == 1, w, cx);
            }
        }
    }

    fn keyboard_tree(&mut self, key: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = key.keystroke.modifiers;
        let name = key.keystroke.key.as_str();
        if name == "escape" {
            if cx.has_active_drag() {
                cx.stop_active_drag(w);
            } else if self.tree.prompt.is_some() {
                self.tree.prompt = None;
            } else {
                self.tree.selected.clear();
                self.tree.anchor.clear();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(self.tree.prompt, Some(("move", _))) {
            if name == "enter" {
                self.create(w, cx);
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        let rows = self.visible(cx);
        if rows.is_empty() {
            return;
        }
        let current = rows
            .iter()
            .position(|n| n.key == self.tree.cursor)
            .unwrap_or_default();
        let to = match name {
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(rows.len() - 1),
            "home" => 0,
            "end" => rows.len() - 1,
            "left" | "right" | "enter" | "space" | "delete" => current,
            _ => return,
        };
        let row = &rows[to];
        let id = row.key.clone();
        match name {
            "space" if key.is_held => (),
            "space" if mods.control || mods.platform => {
                if !self.tree.selected.insert(id.clone()) {
                    self.tree.selected.remove(&id);
                }
                self.tree.anchor = id.clone();
            }
            "left" | "right" | "enter" if row.folder => {
                let folder = path(&row.group, &row.name);
                if name == "left" || name == "enter" && !self.tree.folded.contains(&folder) {
                    self.tree.folded.insert(folder);
                } else {
                    self.tree.folded.remove(&folder);
                }
            }
            "space" => self.toggle(&id),
            "enter" => self.open_doc(self.part(), id.clone(), false, w, cx),
            "delete" => {
                if !self.tree.selected.contains(&id) {
                    self.tree.selected = BTreeSet::from([id.clone()]);
                }
                self.prompt("delete", w, cx);
            }
            _ => {
                let anchor = if mods.shift {
                    rows.iter()
                        .position(|n| n.key == self.tree.anchor)
                        .unwrap_or(current)
                } else {
                    to
                };
                self.tree.anchor = rows[anchor].key.clone();
                self.tree.selected = rows[anchor.min(to)..=anchor.max(to)]
                    .iter()
                    .map(|n| n.key.clone())
                    .collect();
                self.tree.scroll.scroll_to_item(to);
            }
        }
        self.tree.cursor = id;
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn file_tools(&self, mut tools: Div, part: &'static str, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        if part != "templates" {
            tools = tools
                .child(
                    button(cx, "导入", move |r, _, _| {
                        r.start_import(part == "values", String::new())
                    })
                    .disabled(busy),
                )
                .child(
                    button(
                        cx,
                        if part == "files" {
                            "导出规则"
                        } else {
                            "导出规则资源"
                        },
                        move |r, _, _| {
                            r.request(
                                json!({"type":"export","values":part=="values"}),
                                |r, data, _, _| r.notice = text(&data["name"]).into(),
                            );
                        },
                    )
                    .disabled(busy),
                )
                .child(button(cx, "刷新", move |r, _, _| r.sync()).disabled(busy));
        }
        tools
    }
    pub(super) fn sidebar(&self, c: Colors, cx: &mut Context<Self>) -> Div {
        let part = self.part();
        let busy = self.pending.is_some();
        let title = match part {
            "files" => "规则",
            "values" => "规则资源",
            _ => "模板管理",
        };
        let mut sidebar = column().bg(c.side).px(px(8.)).py(px(8.));
        let count = self.nodes(part).iter().filter(|n| !n.folder).count();
        let caption = div()
            .flex()
            .gap(px(6.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(tr(title))
            .when(part != "templates" && count > 0, |e| {
                e.child(
                    div()
                        .bg(c.selected)
                        .px(px(4.))
                        .rounded(px(4.))
                        .child(count.to_string()),
                )
            });
        let mut tools = flow()
            .when(part != "values", |e| e.justify_end())
            .gap(px(4.))
            .mt(px(3.));
        if part != "values" {
            tools = tools
                .child(self.templates_menu(cx))
                .child(self.rule_menu(cx));
        }
        tools = self.file_tools(tools, part, cx);
        let creates: &[(&'static str, &'static str)] = match part {
            "files" => &[("新建规则", "rule"), ("新建文件夹", "folder")],
            "values" => &[
                ("普通内容", "text"),
                ("Python", "python"),
                ("JavaScript", "javascript"),
                ("新建文件夹", "folder"),
            ],
            _ => &[
                ("Python", "python"),
                ("JavaScript", "javascript"),
                ("新建分组", "folder"),
            ],
        };
        let view = cx.weak_entity();
        let create = Button::new("new-rule")
            .small()
            .label(format!(
                "{} ▾",
                tr(if part == "values" {
                    "新建脚本"
                } else {
                    "新建"
                })
            ))
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                for &(title, kind) in creates {
                    let weak = view.clone();
                    menu = menu.item(PopupMenuItem::new(tr(title)).on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |r, cx| {
                            r.prompt(kind, w, cx);
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        let view = cx.weak_entity();
        let sort = Button::new("sort-rules")
            .label(format!("{} ▾", tr("排序")))
            .px(px(5.))
            .small()
            .dropdown_menu(move |mut menu, _, _| {
                for (i, label) in [
                    "名称升序",
                    "名称降序",
                    "修改时间升序",
                    "修改时间降序",
                    "撤销排序",
                ]
                .into_iter()
                .enumerate()
                {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(tr(label)).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |r, cx| {
                            r.sort(i);
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        sidebar = if part == "templates" {
            sidebar.child(flow().gap_0().justify_between().child(caption).child(tools))
        } else {
            sidebar.child(caption).child(tools)
        };
        sidebar = sidebar.child(
            flow()
                .my(px(6.))
                .gap(px(4.))
                .border_t_1()
                .border_color(c.line)
                .pt(px(8.))
                .child(
                    div()
                        .when(part == "values", |e| e.w_full().flex_none())
                        .when(part != "values", |e| e.flex_1().min_w(px(84.)))
                        .child(
                            Input::new(&self.tree.query[part])
                                .aria_label(tr("搜索"))
                                .small()
                                .min_h(px(29.))
                                .cleanable(true),
                        ),
                )
                .map(|row| match part {
                    "templates" => row
                        .child(
                            button(cx, "新建模板", |r, w, cx| r.prompt("python", w, cx)).px(px(5.)),
                        )
                        .child(button(cx, "新建分组", |r, w, cx| {
                            r.prompt("folder", w, cx)
                        })),
                    "values" => row
                        .child(sort)
                        .child(
                            button(cx, "新建普通内容", |r, w, cx| r.prompt("text", w, cx))
                                .px(px(5.)),
                        )
                        .child(
                            button(cx, "新建脚本", |r, w, cx| r.prompt("python", w, cx)).px(px(5.)),
                        )
                        .child(button(cx, "新建文件夹", |r, w, cx| {
                            r.prompt("folder", w, cx)
                        })),
                    _ => row.child(sort).child(create),
                }),
        );
        if !self.error.is_empty() {
            sidebar = sidebar.child(div().text_color(c.bad).child(self.error.clone()));
        }
        if let Some((kind, control)) = &self.tree.prompt {
            let delete = *kind == "delete";
            if *kind == "move" {
                let destinations = self.move_destinations();
                let value = control.read(cx).value().to_string();
                let control = control.clone();
                let weak = cx.weak_entity();
                sidebar = sidebar.child(
                    flow()
                        .w_full()
                        .child(div().flex_1().child(tr("移动到")))
                        .child(
                            Button::new("move-target")
                                .small()
                                .w(px(140.))
                                .h(px(30.))
                                .justify_between()
                                .border_color(c.focus)
                                .label(if value.is_empty() {
                                    tr("根目录").to_owned()
                                } else {
                                    value
                                })
                                .child(glyph("\u{e5c5}"))
                                .dropdown_menu(move |mut menu, _, _| {
                                    for path in &destinations {
                                        let dest = path.clone();
                                        let control = control.clone();
                                        let weak = weak.clone();
                                        menu =
                                            menu.item(
                                                menu_item(
                                                    if path.is_empty() {
                                                        tr("根目录").to_owned()
                                                    } else {
                                                        path.clone()
                                                    },
                                                    false,
                                                    None,
                                                )
                                                .on_click(move |_, w, cx| {
                                                    control.update(cx, |s, cx| {
                                                        s.set_value(dest.clone(), w, cx)
                                                    });
                                                    let _ = weak.update(cx, |_, cx| cx.notify());
                                                }),
                                            );
                                    }
                                    menu
                                }),
                        )
                        .child(
                            flow()
                                .w_full()
                                .child(
                                    button(
                                        cx,
                                        if self.selection().len() > 1 {
                                            "移动"
                                        } else {
                                            "确定"
                                        },
                                        Self::create,
                                    )
                                    .disabled(busy),
                                )
                                .child(button(cx, "取消", |r, _, _| r.tree.prompt = None)),
                        ),
                );
            } else {
                sidebar = sidebar.child(
                    controls(c)
                        .when(delete, |el| {
                            el.child(
                                if part == "templates" && self.selection().iter().any(|n| n.folder)
                                {
                                    tr("删除分组？组内模板会移到顶层。").to_string()
                                } else {
                                    format!(
                                        "{} {} {}",
                                        tr("删除"),
                                        self.selection().len(),
                                        tr("项？")
                                    )
                                },
                            )
                        })
                        .when(!delete, |el| {
                            el.child(Input::new(control).aria_label(tr("名称")).small())
                        })
                        .child(button(cx, "取消", |r, _, _| r.tree.prompt = None))
                        .child(
                            button(
                                cx,
                                if delete {
                                    "确认删除"
                                } else if *kind == "rename" {
                                    "重命名"
                                } else {
                                    "创建"
                                },
                                Self::create,
                            )
                            .disabled(busy),
                        ),
                );
            }
        }
        let nodes = self.visible(cx);
        let mut rows = div()
            .id("rule-nodes")
            .track_scroll(&self.tree.scroll)
            .track_focus(&self.tree.focus)
            .on_key_down(cx.listener(Self::keyboard_tree))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if part == "templates" {
            let query = self.tree.query[self.part].read(cx).value().to_lowercase();
            rows = rows.child(div().text_color(c.muted).py(px(6.)).child(tr("内置模板")));
            for (i, entry) in builtins().iter().enumerate() {
                let name = text(&entry["name"]);
                if !name.to_lowercase().contains(&query) {
                    continue;
                }
                rows = rows.child(
                    div()
                        .id(("builtin", i))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .cursor_pointer()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(transparent_black())
                        .focusable()
                        .when(self.active == key(part, entry), |d| d.bg(c.selected))
                        .hover(move |d| d.bg(c.hover).border_color(c.focus))
                        .focus_visible(move |s| s.border_color(c.focus))
                        .child(name.to_owned())
                        .on_click(cx.listener(move |r, e: &ClickEvent, w, cx| {
                            r.open_builtin(i, e.click_count() == 1, w, cx)
                        })),
                );
            }
            rows = rows.child(div().text_color(c.muted).py(px(6.)).child(tr("本地模板")));
        }
        let legacy = if part == "files" {
            "script_rules"
        } else {
            "scripts"
        };
        let query = self.tree.query[self.part].read(cx).value().to_lowercase();
        let mut has_legacy = false;
        if part != "templates"
            && let Some(drafts) = self.workspace["drafts"].as_object()
        {
            for (i, (id, draft)) in drafts.iter().enumerate() {
                if draft["part"] != legacy || !draft["entry"].is_object() {
                    continue;
                }
                let label = path(
                    text(&draft["entry"]["group"]),
                    text(&draft["entry"]["name"]),
                );
                if !label.to_lowercase().contains(&query) {
                    continue;
                }
                if !has_legacy {
                    has_legacy = true;
                    rows = rows.child(
                        div()
                            .text_color(c.muted)
                            .py(px(6.))
                            .child(tr("旧版草稿（只读）")),
                    );
                }
                let id = id.clone();
                rows = rows.child(
                    div()
                        .id(("legacy", i))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .px(px(8.))
                        .hover(move |d| d.bg(c.chrome))
                        .child(div().truncate().child(label))
                        .on_click(cx.listener(move |r, _, w, cx| r.open_legacy(part, &id, w, cx))),
                );
            }
        }
        if part != "templates" && nodes.is_empty() && !has_legacy {
            rows = rows.child(
                div()
                    .p(px(8.))
                    .text_color(c.muted)
                    .child(tr(if part == "values" {
                        "暂无规则资源"
                    } else {
                        "暂无规则"
                    })),
            );
        }
        for (i, n) in nodes.into_iter().enumerate() {
            let indent = if n.group.is_empty() {
                0
            } else {
                n.group.split('/').count()
            };
            let selected = self.tree.selected.contains(&n.key)
                || self.tree.selected.is_empty() && n.key == self.active;
            let id = n.key.clone();
            let mut row = div()
                .id(("rule", i))
                .group("rule-row")
                .h(px(28.))
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .pr(px(8.))
                .pl(px(2. + 16. * indent as f32))
                .border_l_2()
                .border_color(if selected {
                    c.focus
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .focusable()
                .when(selected, |s| s.bg(c.selected))
                .when(!selected, |s| s.hover(move |h| h.bg(c.chrome)))
                .focus_visible(move |s| s.border_color(c.focus));
            if n.folder {
                let closed = self.tree.folded.contains(&path(&n.group, &n.name));
                row = row.child(div().w(px(16.)).child(if closed { "▶" } else { "▼" }));
            } else if part == "files" {
                row = row.child(
                    Button::new(("enable-rule", i))
                        .ghost()
                        .xsmall()
                        .w(px(20.))
                        .px_0()
                        .child(glyph(if n.enabled { "\u{e834}" } else { "\u{e835}" }))
                        .tooltip(tr("启用"))
                        .disabled(n.dirty || busy)
                        .on_click(cx.listener(move |r, _, _, cx| {
                            cx.stop_propagation();
                            r.toggle(&id);
                            cx.notify();
                        })),
                );
            } else {
                let draft = &self.workspace["drafts"][&n.key]["entry"];
                let item = if draft.is_null() {
                    self.stored_entry(part, &n.key)
                } else {
                    draft
                };
                row = row.child(glyph(
                    if matches!(text(&item["kind"]), "python" | "javascript") {
                        "\u{e86f}"
                    } else {
                        "\u{e873}"
                    },
                ));
            }
            let click = n.clone();
            let target = n.clone();
            let folder = n.folder;
            let zone = std::rc::Rc::new(Cell::new(DropZone::Before));
            let drag_move = zone.clone();
            let paint = zone.clone();
            let drag_count = if self.tree.selected.contains(&n.key) {
                self.tree.selected.len()
            } else {
                1
            };
            let delete = n.key.clone();
            let view = cx.weak_entity();
            rows = rows.child(
                row.child(div().min_w_0().truncate().child(n.name.clone()))
                    .when(n.dirty, |s| s.child("*"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .when(!selected, |e| {
                                e.invisible().group_hover("rule-row", |s| s.visible())
                            })
                            .child(
                                Button::new(("delete", i))
                                    .ghost()
                                    .xsmall()
                                    .child(glyph("\u{e872}"))
                                    .tooltip(tr("删除"))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |r, _, w, cx| {
                                        cx.stop_propagation();
                                        r.tree.selected = BTreeSet::from([delete.clone()]);
                                        r.prompt("delete", w, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |r, e, w, cx| {
                        w.focus(&r.tree.focus, cx);
                        r.tree.cursor = click.key.clone();
                        r.select_node(&click, e, w, cx);
                        cx.notify();
                    }))
                    .on_drag_move::<Drag>(move |event, w, _| {
                        if !event.bounds.contains(&event.event.position) {
                            return;
                        }
                        let y = (event.event.position.y - event.bounds.origin.y)
                            / event.bounds.size.height;
                        let next = drop_zone(y, folder);
                        if drag_move.replace(next) != next {
                            w.refresh();
                        }
                    })
                    .drag_over::<Drag>(move |style, _, _, _| match paint.get() {
                        DropZone::Before => style.border_t_2().border_color(c.focus),
                        DropZone::After => style.border_b_2().border_color(c.focus),
                        DropZone::Into => style.bg(c.selected).border_1().border_color(c.focus),
                    })
                    .on_drag(Drag(n.clone(), drag_count), |payload, _, _, cx| {
                        cx.new(|_| Drag(payload.0.clone(), payload.1))
                    })
                    .on_drop(cx.listener(move |r, payload: &Drag, w, cx| {
                        r.drop_node(&payload.0, &target, zone.get());
                        w.focus(&r.tree.focus, cx);
                        cx.notify();
                    }))
                    .context_menu(move |menu, w, cx| {
                        let mut menu = Some(menu.min_w(px(180.)));
                        let _ = view.update(cx, |r, ctx| {
                            if !r.tree.selected.contains(&n.key) {
                                r.tree.selected = BTreeSet::from([n.key.clone()]);
                                ctx.notify();
                            }
                        });
                        let Some(r) = view.upgrade() else {
                            return menu.take().unwrap();
                        };
                        let batch = r.read(cx).tree.selected.len() > 1;
                        let groups = r.read(cx).nodes(part);
                        let moving = r.read(cx).selection();
                        let action = |label: &'static str, op: &'static str| {
                            let weak = view.clone();
                            let n = n.clone();
                            menu_item(tr(label), busy, None).on_click(move |_, w, cx| {
                                let _ = weak.update(cx, |r, cx| {
                                    r.node_action(&n, op, w, cx);
                                    cx.notify();
                                });
                            })
                        };
                        let siblings = groups
                            .iter()
                            .filter(|node| node.group == n.group)
                            .collect::<Vec<_>>();
                        let first = siblings.first().is_none_or(|node| node.key == n.key);
                        let last = siblings.last().is_none_or(|node| node.key == n.key);
                        let weak = view.clone();
                        let up_node = n.clone();
                        let moved_count = moving.len();
                        let moves =
                            move |mut m: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                                if !batch {
                                    for (label, op, disabled) in
                                        [("上移", "up", first), ("下移", "down", last)]
                                    {
                                        let weak = weak.clone();
                                        let n = up_node.clone();
                                        m = m.item(
                                            menu_item(tr(label), disabled || busy, None).on_click(
                                                move |_, w, cx| {
                                                    let _ = weak.update(cx, |r, cx| {
                                                        r.node_action(&n, op, w, cx);
                                                        cx.notify();
                                                    });
                                                },
                                            ),
                                        );
                                    }
                                }
                                let weak = weak.clone();
                                let label = if batch {
                                    format!("{} {} {}", tr("移动"), moved_count, tr("项…"))
                                } else {
                                    tr("移动到…").into()
                                };
                                m.item(menu_item(label, busy, None).on_click(move |_, w, cx| {
                                    let _ = weak.update(cx, |r, cx| r.prompt("move", w, cx));
                                }))
                            };
                        let menu = menu.take().unwrap();
                        if batch {
                            let weak = view.clone();
                            let label = format!("{} {} {}", tr("删除"), moved_count, tr("项…"));
                            return moves(menu, w, cx).separator().item(
                                menu_item(label, busy, None).on_click(move |_, w, cx| {
                                    let _ = weak.update(cx, |r, cx| {
                                        r.prompt("delete", w, cx);
                                        cx.notify();
                                    });
                                }),
                            );
                        }
                        if n.folder && part == "templates" {
                            return menu
                                .item(action("重命名分组…", "rename"))
                                .item(action("删除分组…", "delete"));
                        }
                        if n.folder {
                            let operation = action;
                            return menu
                                .submenu(tr("操作"), w, cx, moves)
                                .item(
                                    operation("保存", "save")
                                        .disabled(busy || !moving.iter().any(|n| n.dirty)),
                                )
                                .submenu(tr("新建"), w, cx, {
                                    let weak = view.clone();
                                    move |mut menu, _, _| {
                                        let choices: &[(&'static str, &'static str)] =
                                            if part == "values" {
                                                &[
                                                    ("普通内容", "text"),
                                                    ("Python", "python"),
                                                    ("JavaScript", "javascript"),
                                                    ("文件夹", "folder"),
                                                ]
                                            } else {
                                                &[("规则", "rule"), ("文件夹", "folder")]
                                            };
                                        for &(title, kind) in choices {
                                            let weak = weak.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(tr(title))
                                                    .disabled(busy)
                                                    .on_click(move |_, w, cx| {
                                                        let _ = weak.update(cx, |r, cx| {
                                                            r.prompt(kind, w, cx);
                                                            cx.notify();
                                                        });
                                                    }),
                                            );
                                        }
                                        menu
                                    }
                                })
                                .item(operation("重命名", "rename"))
                                .item(operation("删除", "delete"))
                                .item(operation("导入", "import"))
                                .item(operation("导出", "export"));
                        }
                        let menu = menu
                            .item(action("重命名…", "rename"))
                            .item(action("创建副本", "duplicate"))
                            .item(action("复制内容", "copy"));
                        moves(menu, w, cx).item(action("删除", "delete"))
                    }),
            );
        }
        sidebar.child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{json, key, under};
    #[test]
    fn drag_depends_on_target_midpoint_and_folder_center() {
        use super::{DropZone::*, drop_zone};
        assert!(drop_zone(0.49, false) == Before && drop_zone(0.5, false) == After);
        assert!(
            drop_zone(0.15, true) == Before
                && drop_zone(0.5, true) == Into
                && drop_zone(0.9, true) == After
        );
    }
    #[test]
    fn builtin_template_switches_language_without_mutating_original() {
        super::ENGLISH.set(false);
        let original = super::builtins()[0].clone();
        super::ENGLISH.set(true);
        let english = &super::builtins()[0];
        assert_eq!(english["name"], "Python request example");
        assert_eq!(english["id"], original["id"]);
        assert!(
            super::text(&english["content"]["text"])
                .contains("Set query parameters and request headers")
        );
        super::ENGLISH.set(false);
        assert_eq!(super::builtins()[0], original);
    }
    #[test]
    fn folder_boundaries_and_keys() {
        assert!(!under("services-two", "services"));
        assert!(under("services/dev", "services"));
        assert_eq!(
            key("files", &json!({"name":"a"})),
            r#"["files","[\"\",\"a\"]"]"#
        );
        assert_eq!(
            key("values", &json!({"id":"x","group":"g"})),
            r#"["values","x"]"#
        );
    }
}
