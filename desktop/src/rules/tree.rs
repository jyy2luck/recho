use super::editor::{identity, key};
use super::*;
use gpui_kit::component::scroll::ScrollableElement as _;
const SORTS: [&str; 4] = ["名称升序", "名称降序", "修改时间升序", "修改时间降序"];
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
                    if let Some(label) = comment.or_else(|| {
                        content
                            .strip_prefix("raise ValueError(\"")
                            .and_then(|s| s.strip_suffix("\")"))
                    }) {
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
    visible: Option<std::rc::Rc<Vec<Node>>>,
    query: HashMap<&'static str, Entity<InputState>>,
    enabled_folds: Option<BTreeSet<String>>,
    folded: BTreeSet<String>,
    drop_target: Option<(String, DropZone)>,
    expand_task: Option<Task<()>>,
    selected: BTreeSet<String>,
    anchor: String,
    cursor: String,
    state: Entity<TreeState>,
    extras: ScrollHandle,
    focus: FocusHandle,
    pub prompt: Option<(&'static str, Entity<InputState>)>,
    undo: BTreeMap<&'static str, Vec<String>>,
}
impl Tree {
    const SEARCH_FIELDS: [(&'static str, &'static str); 3] = [
        ("files", "搜索规则"),
        ("values", "搜索规则资源"),
        ("templates", "搜索模板"),
    ];
    fn placeholder(part: &str, kind: &str) -> String {
        match kind {
            "folder" if part == "templates" => tr("分组名称").to_owned(),
            "folder" => tr("文件夹名称").to_owned(),
            "rule" => tr("规则名称").to_owned(),
            "text" => tr("{0}名称").replace("{0}", tr("规则资源")),
            "python" | "javascript" => tr("{0}名称").replace("{0}", tr("脚本")),
            _ => tr("名称").to_owned(),
        }
    }

    pub(super) fn translate(&self, part: &str, w: &mut Window, cx: &mut App) {
        if let Some((kind, field)) = &self.prompt {
            field.update(cx, |f, cx| {
                f.set_placeholder(Self::placeholder(part, kind), w, cx)
            });
        }
        for (part, label) in Self::SEARCH_FIELDS {
            self.query[part].update(cx, |f, cx| f.set_placeholder(tr(label), w, cx));
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.visible = None;
    }
    pub fn reset(&mut self) {
        self.selected.clear();
        self.prompt = None;
        self.anchor.clear();
        self.cursor.clear();
    }
    pub fn new(w: &mut Window, cx: &mut Context<Rules>) -> Self {
        let query = Self::SEARCH_FIELDS
            .into_iter()
            .map(|(part, label)| {
                let field = cx.new(|cx| InputState::new(w, cx).placeholder(tr(label)));
                cx.subscribe(&field, |r, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        r.tree.invalidate();
                    }
                    cx.notify();
                })
                .detach();
                (part, field)
            })
            .collect();
        Self {
            visible: None,
            query,
            enabled_folds: None,
            folded: BTreeSet::new(),
            drop_target: None,
            expand_task: None,
            selected: BTreeSet::new(),
            anchor: String::new(),
            cursor: String::new(),
            extras: ScrollHandle::new(),
            state: cx.new(|cx| TreeState::new(cx).multiple(true)),
            focus: cx.focus_handle(),
            prompt: None,
            undo: BTreeMap::new(),
        }
    }
    pub fn reveal(&mut self, part: &str, group: &str, w: &mut Window, cx: &mut Context<Rules>) {
        if part == "files" {
            self.enabled_folds = None;
        }
        self.invalidate();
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
fn prepare_copy(part: &str, entry: &mut Value) {
    entry["name"] = json!(format!("{}{}", text(&entry["name"]), tr(" 副本")));
    if part == "files" {
        entry["enabled"] = json!(false);
    } else {
        entry["id"] = json!(uid());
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
    script: bool,
    date: String,
}
fn filter_nodes(nodes: &mut Vec<Node>, query: &str, enabled: bool, folded: &BTreeSet<String>) {
    if enabled || !query.is_empty() {
        let matches_query = |n: &Node| {
            (!enabled || n.enabled)
                && (query.is_empty() || path(&n.group, &n.name).to_lowercase().contains(query))
        };
        let groups: BTreeSet<_> = nodes
            .iter()
            .filter(|n| matches_query(n))
            .map(|n| n.group.clone())
            .collect();
        nodes.retain(|n| {
            matches_query(n)
                || n.folder && {
                    let folder = path(&n.group, &n.name);
                    groups.iter().any(|g| under(g, &folder))
                }
        });
    }
    if query.is_empty() {
        nodes.retain(|n| !folded.iter().any(|p| under(&n.group, p)));
    }
}

struct Drag(Node, usize);
#[derive(Copy, Clone, PartialEq)]
enum DropZone {
    Before,
    Into,
    After,
}
fn drop_zone(fraction: f32, folder: bool) -> DropZone {
    if folder && (0.20..=0.80).contains(&fraction) {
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
            .mt(px(14.))
            .ml(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_1()
            .border_color(c.line)
            .shadow_sm()
            .bg(c.surface)
            .text_size(crate::list_font())
            .max_w(px(240.))
            .truncate()
            .child(
                gpui_kit::component::Icon::new(if self.0.folder {
                    gpui_kit::assets::IconName::Folder
                } else {
                    gpui_kit::assets::IconName::File
                })
                .with_size(px(16.)),
            )
            .text_color(c.text)
            .px(px(10.))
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
    pub(super) fn templates_menu(
        &self,
        part: &'static str,
        cx: &Context<Rules>,
    ) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        Button::new("templates")
            .small()
            .px(px(5.))
            .h(px(26.))
            .label(tr("脚本模板"))
            .dropdown_caret(true)
            .disabled(self.pending.is_some())
            .dropdown_menu(move |menu, _, cx| Self::template_items(&view, part, menu, cx))
    }
    fn template_items(view: &WeakEntity<Self>, part: &str, menu: PopupMenu, cx: &App) -> PopupMenu {
        let Some(rules) = view.upgrade() else {
            return menu;
        };
        let rules = rules.read(cx);
        let can_save = rules
            .docs
            .iter()
            .any(|d| d.key == rules.active && d.part == "files");
        let local = rules.stored("templates");
        let mut menu = menu.min_w(px(207.));
        for (title, entries) in [("内置模板", builtins()), ("本地模板", local)] {
            if entries.is_empty() {
                continue;
            }
            menu = menu.item(menu_item(tr(title), true, None));
            for entry in entries {
                let id = key("templates", entry);
                let label = path(text(&entry["group"]), text(&entry["name"])).replace('/', " / ");
                let view = view.clone();
                menu = menu.item(menu_item(label, false, None).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |r, cx| {
                        r.apply_template(Some(&id));
                        cx.notify();
                    });
                }));
            }
        }
        if part == "files" {
            let save = view.clone();
            menu = menu.item(
                menu_item(tr("将当前规则保存为模板…"), !can_save, None).on_click(
                    move |_, _, cx| {
                        let _ = save.update(cx, |r, cx| {
                            r.template_from_line(cx);
                            cx.notify()
                        });
                    },
                ),
            );
            let manage = view.clone();
            menu = menu.item(
                menu_item(tr("管理模板"), false, None).on_click(move |_, _, cx| {
                    let _ = manage.update(cx, |_, cx| cx.emit(Navigate("templates", Value::Null)));
                }),
            );
        }
        menu
    }
    pub(super) fn rule_menu(&self, cx: &Context<Rules>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        Button::new("rule-tools")
            .small()
            .px(px(5.))
            .h(px(26.))
            .label(tr("规则工具"))
            .dropdown_caret(true)
            .disabled(self.pending.is_some())
            .dropdown_menu(move |menu, _, _| Self::tool_items(&view, menu))
    }
    fn tool_items(view: &WeakEntity<Self>, menu: PopupMenu) -> PopupMenu {
        let mut menu = menu.min_w(px(180.));
        for (label, page) in [
            ("重写语法帮助", "rewrite_help"),
            ("脚本语法帮助", "script_help"),
            ("脚本控制台", "script_logs"),
            ("Python 环境", "script_runtime"),
        ] {
            let view = view.clone();
            menu = menu.item(menu_item(tr(label), false, None).on_click(move |_, w, cx| {
                let _ = view.update(cx, |r, cx| {
                    r.open(page, Value::Null, w, cx);
                    cx.emit(Navigate("rules_document", Value::Null));
                });
            }));
        }
        menu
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
        let mut dates = BTreeMap::<String, &str>::new();
        let mut add = |id: String, item: &Value, dirty, enabled| {
            if !keys.insert(id.clone()) {
                return;
            }
            let group = text(&item["group"]).to_owned();
            folders.insert(group.clone());
            let date = text(&self.data[part]["modified"][identity(part, item)]);
            let mut parent = group.as_str();
            while !parent.is_empty() && !date.is_empty() {
                let latest = dates.entry(parent.to_owned()).or_default();
                *latest = (*latest).max(date);
                parent = parent.rsplit_once('/').map_or("", |(p, _)| p);
            }
            nodes.push(Node {
                key: id,
                group,
                name: text(&item["name"]).into(),
                folder: false,
                enabled,
                dirty,
                script: matches!(text(&item["kind"]), "python" | "javascript"),
                date: date.into(),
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
                entry["enabled"] == true,
            );
        }
        if let Some(map) = drafts.as_object() {
            for (id, draft) in map {
                if draft["part"] == part {
                    add(id.clone(), &draft["entry"], true, false);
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
                nodes.push(Node {
                    key: json!(["folder", p]).to_string(),
                    group: group.into(),
                    name: name.into(),
                    folder: true,
                    dirty: false,
                    script: false,
                    enabled: false,
                    date: dates.remove(p).unwrap_or_default().into(),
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
    fn folds(&self) -> &BTreeSet<String> {
        if self.part() == "files"
            && let Some(folds) = &self.tree.enabled_folds
        {
            return folds;
        }
        &self.tree.folded
    }
    fn folds_mut(&mut self) -> &mut BTreeSet<String> {
        self.tree.invalidate();
        if self.part() == "files"
            && let Some(folds) = &mut self.tree.enabled_folds
        {
            return folds;
        }
        &mut self.tree.folded
    }
    fn visible(&self, cx: &App) -> Vec<Node> {
        let query = self.tree.query[self.part]
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let mut nodes = self.nodes(self.part());
        let enabled = self.part() == "files" && self.tree.enabled_folds.is_some();
        filter_nodes(&mut nodes, &query, enabled, self.folds());
        nodes
    }
    fn set_order(&mut self, part: &'static str, order: Vec<String>) {
        self.tree.invalidate();
        self.workspace["tree_order"][part] = json!(order);
        self.client
            .send(json!({"type":"rule_tree_order","part":part,"order":order}));
    }
    fn sort(&mut self, mode: usize) {
        let part = self.part();
        if mode == SORTS.len() {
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
        self.tree.invalidate();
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
        if kind == "delete" {
            let selected = self.selection();
            let Some(first) = selected.first() else {
                return;
            };
            let part = self.part;
            let selection = self.tree.selected.clone();
            let message = if part == "templates"
                && let Some(group) = selected.iter().find(|n| n.folder)
            {
                format!(
                    "{}{}{}",
                    tr("删除「"),
                    group.name,
                    tr("」？组内模板会移到顶层。")
                )
            } else if selection.len() == 1 {
                tr(if first.folder {
                    "永久删除「{0}」及其所有内容？"
                } else {
                    "永久删除「{0}」？"
                })
                .replace("{0}", &first.name)
            } else {
                format!(
                    "{}{}{}",
                    tr("永久删除所选 "),
                    selection.len(),
                    tr(" 项及其中的文件夹内容？")
                )
            };
            let view = cx.weak_entity();
            crate::settings::confirm(
                "删除所选条目",
                message,
                "删除",
                true,
                w,
                cx,
                move |_, cx| {
                    let _ = view.update(cx, |r, cx| {
                        if r.part == part && r.tree.selected == selection && r.pending.is_none() {
                            r.delete_tree();
                        } else {
                            r.error = tr("删除确认已失效，请重新选择").into();
                        }
                        cx.notify();
                    });
                },
            );
            return;
        }
        if kind == "move" {
            let selected = self
                .nodes(self.part())
                .into_iter()
                .filter(|n| self.tree.selected.contains(&n.key))
                .collect::<Vec<_>>();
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
        let placeholder = Tree::placeholder(self.part, kind);
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(placeholder)
                .default_value(initial)
        });
        cx.subscribe_in(&name, w, move |r, source, e: &InputEvent, w, cx| {
            let commit = matches!(e, InputEvent::PressEnter { .. })
                || kind == "rename" && r.part != "templates" && matches!(e, InputEvent::Blur);
            if r.pending.is_none()
                && commit
                && r.tree
                    .prompt
                    .as_ref()
                    .is_some_and(|(_, field)| field == source)
            {
                r.create(w, cx);
                cx.notify();
            }
        })
        .detach();
        name.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx);
        });
        self.tree.prompt = Some((kind, name));
    }
    fn create(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, control)) = &self.tree.prompt else {
            return;
        };
        let kind = *kind;
        let name = control.read(cx).value().trim().to_owned();
        let part = self.part();
        if kind == "sort" {
            if let Some(mode) = SORTS.iter().position(|&label| label == name) {
                self.sort(mode);
                self.tree.prompt = None;
            }
            return;
        }
        let group = self.folder();
        if kind == "move" {
            let target = control.read(cx).value().to_string();
            if !self.move_destinations().contains(&target) {
                self.error = tr("列表已更新，请重试").into();
                return;
            }
            if self.tree.selected.len() == 1
                && self.selection().first().is_some_and(|n| n.group == target)
            {
                self.tree.prompt = None;
            } else {
                self.move_nodes(&target, None, None);
            }
            return;
        }
        if name.is_empty() || name.contains(['/', '\\']) {
            self.error = tr("请输入有效名称").into();
            return;
        }
        if kind == "rename" {
            if let Some(node) = self.selection().first() {
                if node.name == name {
                    self.tree.prompt = None;
                    return;
                }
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
            let revision = self.data[part]["treeRevision"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| recho_desktop::rule_tree_revision(&self.full_entries(part)));
            json!({"type":"delete_tree","part":part,"expected":revision,"positions":positions})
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
            let folder = path(&target.group, &target.name);
            self.folds_mut().remove(&folder);
            self.move_nodes(&folder, None, None);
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
        let previous = self.full_entries(part);
        for entry in &previous {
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
            json!({"type":"save_tree","part":part,"expected":previous,"entries":saved})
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
        let previous = self.full_entries(part);
        let mut entries = previous.clone();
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
            json!({"type":"save_tree","part":part,"expected":previous,"entries":entries}),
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
                    prepare_copy(part, &mut entry);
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
        self.tree.prompt = None;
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
                if !self.folds_mut().remove(&folder) {
                    self.folds_mut().insert(folder);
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
        if let Some((kind, _)) = &self.tree.prompt {
            if matches!(*kind, "move" | "sort") && name == "enter" {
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
                if name == "left" || name == "enter" && !self.folds().contains(&folder) {
                    self.folds_mut().insert(folder);
                } else {
                    self.folds_mut().remove(&folder);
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
                self.tree
                    .state
                    .read(cx)
                    .scroll_handle()
                    .scroll_to_item(to, ScrollStrategy::Nearest);
            }
        }
        self.tree.cursor = id;
        cx.stop_propagation();
        cx.notify();
    }

    fn import_items(view: &WeakEntity<Self>, menu: PopupMenu) -> PopupMenu {
        let view = view.clone();
        menu.min_w(px(180.))
            .item(
                menu_item(tr("从文件导入…"), false, None).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |r, cx| {
                        r.start_import(false, String::new());
                        cx.notify();
                    });
                }),
            )
    }
    fn export_rules(&mut self, part: &str) {
        self.request(
            json!({"type":"export","values":part=="values"}),
            |r, data, _, _| r.notice = text(&data["name"]).into(),
        );
    }
    pub(super) fn resource_menu(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        Button::new("resource-more")
            .small()
            .label(tr("更多"))
            .dropdown_caret(true)
            .disabled(self.pending.is_some())
            .dropdown_menu(move |mut menu, _, _| {
                for label in ["导入", "导出规则资源", "刷新"] {
                    let view = view.clone();
                    menu =
                        menu.item(menu_item(tr(label), false, None).on_click(move |_, _, cx| {
                            let _ = view.update(cx, |r, cx| {
                                match label {
                                    "导入" => r.start_import(true, String::new()),
                                    "导出规则资源" => r.export_rules("values"),
                                    _ => r.sync(),
                                }
                                cx.notify();
                            });
                        }));
                }
                menu
            })
    }
    pub(super) fn file_tools(&self, mut tools: Div, part: &'static str, cx: &Context<Self>) -> Div {
        let busy = self.pending.is_some();
        if part != "templates" {
            tools = if part == "files" {
                let view = cx.weak_entity();
                tools.child(
                    Button::new("import-rules")
                        .small()
                        .h(px(26.))
                        .px(px(5.))
                        .label(tr("导入"))
                        .dropdown_caret(true)
                        .disabled(busy)
                        .dropdown_menu(move |menu, _, _| Self::import_items(&view, menu)),
                )
            } else {
                tools.child(
                    button(cx, "导入", |r, _, _| r.start_import(true, String::new()))
                        .px(px(6.))
                        .disabled(busy),
                )
            };
            tools = tools
                .child(
                    button(
                        cx,
                        if part == "files" {
                            "导出规则"
                        } else {
                            "导出规则资源"
                        },
                        move |r, _, _| r.export_rules(part),
                    )
                    .px(px(5.))
                    .disabled(busy),
                )
                .child(
                    button(cx, "刷新", move |r, _, _| r.sync())
                        .px(px(6.))
                        .disabled(busy),
                );
        }
        tools
    }
    pub(super) fn sidebar(&mut self, c: Colors, width: f32, cx: &mut Context<Self>) -> Div {
        let part = self.part();
        let busy = self.pending.is_some();
        let title = match part {
            "files" => "规则",
            "values" => "规则资源",
            _ => "模板管理",
        };
        let mut sidebar = column().bg(c.side).px(px(8.)).py(px(8.));
        let compact = part == "files" && width < 220.;
        let enabled_only = part == "files" && self.tree.enabled_folds.is_some();
        let loading = part != "templates" && self.directory_loading;
        let first = part != "templates" && self.data[part].is_null();
        let caption = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(26.))
            .child(
                div()
                    .text_size(crate::ui_font() + px(1.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(title)),
            )
            .when(loading && !first, |e| e.child(sidebar_spinner(c)))
            .when(part == "files", |e| {
                let count = self
                    .stored("files")
                    .iter()
                    .filter(|file| file["enabled"] == true)
                    .count();
                let paused = self.data["files"]["enabled"] == false;
                let status = tr(if paused { "已暂停" } else { "已启用" });
                let tip = tr(if enabled_only {
                    "显示全部规则"
                } else {
                    "只看已启用规则"
                });
                let view = cx.weak_entity();
                e.when(!first, |e| {
                    e.child(
                        Button::new("enabled-only")
                            .small()
                            .ghost()
                            .h(px(22.))
                            .px(px(4.))
                            .min_w_0()
                            .selected(enabled_only)
                            .when(enabled_only, |b| {
                                b.bg(c.selected).border_1().border_color(c.focus)
                            })
                            .when(!enabled_only && count > 0 && !paused, |b| {
                                b.bg(c.ok.opacity(0.1))
                            })
                            .when(!enabled_only && (count == 0 || paused), |b| {
                                b.bg(c.hover).text_color(c.muted)
                            })
                            .when(count > 0 && !paused, |b| {
                                b.child(div().size(px(6.)).rounded_full().bg(c.ok))
                            })
                            .child(if compact && !paused {
                                count.to_string()
                            } else if compact {
                                status.to_owned()
                            } else {
                                format!("{status} {count}")
                            })
                            .tooltip(format!("{status} {count} · {tip}"))
                            .accessibility_label(format!("{status} {count} · {tip}"))
                            .on_click(cx.listener(move |r, _, _, cx| {
                                r.tree.enabled_folds = (!enabled_only).then(BTreeSet::new);
                                r.tree.invalidate();
                                r.tree.reset();
                                cx.notify();
                            })),
                    )
                })
                .child(div().flex_1())
                .child(
                    row_button("refresh-rules", "\u{e5d5}", tr("刷新").into())
                        .disabled(busy)
                        .on_click(cx.listener(|r, _, _, cx| {
                            r.sync();
                            cx.notify();
                        })),
                )
                .child(
                    row_button("more-rules", "\u{e5d3}", tr("更多").into())
                        .disabled(busy)
                        .dropdown_menu(move |menu, w, cx| {
                            let templates = view.clone();
                            let tools = view.clone();
                            let import = view.clone();
                            let export = view.clone();
                            menu.min_w(px(175.))
                                .submenu(tr("脚本模板"), w, cx, move |m, _, cx| {
                                    Self::template_items(&templates, "files", m, cx)
                                })
                                .submenu(tr("规则工具"), w, cx, move |m, _, _| {
                                    Self::tool_items(&tools, m)
                                })
                                .separator()
                                .submenu(tr("导入规则"), w, cx, move |m, _, _| {
                                    Self::import_items(&import, m)
                                })
                                .item(menu_item(tr("导出规则"), false, None).on_click(
                                    move |_, _, cx| {
                                        let _ = export.update(cx, |r, cx| {
                                            r.export_rules("files");
                                            cx.notify();
                                        });
                                    },
                                ))
                        }),
                )
            });
        let view = cx.weak_entity();
        let control = |id: &'static str, label: &'static str, icon: &'static str| {
            if compact {
                row_button(id, icon, tr(label).into()).w(px(28.)).h(px(26.))
            } else {
                Button::new(id)
                    .small()
                    .px(px(5.))
                    .h(px(26.))
                    .label(tr(label))
                    .dropdown_caret(true)
            }
        };
        let create = control("new-rule", "新建", "\u{e145}")
            .disabled(busy)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.min_w(px(180.));
                for (title, kind) in [("新建规则", "rule"), ("新建文件夹", "folder")] {
                    let weak = view.clone();
                    menu =
                        menu.item(menu_item(tr(title), false, None).on_click(move |_, w, cx| {
                            let _ = weak.update(cx, |r, cx| {
                                if kind == "folder" {
                                    r.tree.selected.clear();
                                }
                                r.prompt(kind, w, cx);
                                cx.notify();
                            });
                        }));
                }
                menu
            });
        let undo = self.tree.undo.contains_key(part);
        let sort_view = cx.weak_entity();
        let sort = control("sort-rules", "排序", "\u{e164}")
            .disabled(busy || self.data[part].is_null())
            .dropdown_menu(move |mut menu, _, _| {
                for label in SORTS {
                    let view = sort_view.clone();
                    menu =
                        menu.item(menu_item(tr(label), false, None).on_click(move |_, w, cx| {
                            let _ = view.update(cx, |r, cx| {
                                r.tree.prompt = Some(("sort", input(label, w, cx)));
                                w.focus(&r.tree.focus, cx);
                                cx.notify();
                            });
                        }));
                }
                if undo {
                    let view = sort_view.clone();
                    menu = menu
                        .separator()
                        .item(
                            menu_item(tr("撤销排序"), false, None).on_click(move |_, _, cx| {
                                let _ = view.update(cx, |r, cx| {
                                    r.tree.prompt = None;
                                    r.sort(SORTS.len());
                                    cx.notify();
                                });
                            }),
                        );
                }
                menu
            });
        sidebar = match part {
            "values" => sidebar.child(caption).child(self.file_tools(
                flow().gap(px(4.)).mt(px(4.)),
                part,
                cx,
            )),
            _ => sidebar.child(caption),
        };
        sidebar = sidebar.child(
            flow()
                .mt(px(6.))
                .mb(px(8.))
                .gap(px(4.))
                .when(part == "files", |e| e.flex_nowrap())
                .when(part != "files", |e| {
                    e.border_t_1().border_color(c.line).pt(px(8.))
                })
                .child(
                    div()
                        .when(part == "values", |e| e.w_full().flex_none())
                        .when(part != "values", |e| e.flex_1().min_w_0())
                        .child(
                            Input::new(&self.tree.query[part])
                                .bg(c.surface)
                                .aria_label(tr("搜索"))
                                .small()
                                .h(px(if part == "files" { 26. } else { 30. }))
                                .cleanable(true),
                        ),
                )
                .map(|row| match part {
                    "templates" => row
                        .child(
                            button(cx, "新建模板", |r, w, cx| r.prompt("python", w, cx)).px(px(5.)),
                        )
                        .child(
                            button(cx, "新建分组", |r, w, cx| r.prompt("folder", w, cx)).px(px(5.)),
                        ),
                    "values" => row
                        .child(sort)
                        .child(
                            button(cx, "新建普通内容", |r, w, cx| r.prompt("text", w, cx))
                                .px(px(5.)),
                        )
                        .child(
                            button(cx, "新建脚本", |r, w, cx| r.prompt("python", w, cx)).px(px(5.)),
                        )
                        .child(
                            button(cx, "新建文件夹", |r, w, cx| {
                                r.tree.selected.clear();
                                r.prompt("folder", w, cx)
                            })
                            .px(px(5.)),
                        ),
                    _ => row.child(sort).child(create),
                }),
        );
        if part != "templates"
            && let Some(error) = &self.directory_error
        {
            sidebar = sidebar.child(sidebar_error(c, error, cx, |r, _| r.sync()));
        }
        if first && loading {
            return sidebar.child(sidebar_loading(c));
        }
        if !self.error.is_empty() {
            sidebar = sidebar.child(
                div()
                    .text_color(c.bad)
                    .child(tr_message(&self.error).to_owned()),
            );
        }
        if let Some((kind, control)) = &self.tree.prompt {
            if matches!(*kind, "move" | "sort") {
                let sorting = *kind == "sort";
                let label = if sorting { "排序方式" } else { "移动到" };
                let destinations = if sorting {
                    SORTS
                        .iter()
                        .map(|&s| (s.to_owned(), tr(s).to_owned()))
                        .collect()
                } else {
                    self.move_destinations()
                        .into_iter()
                        .map(|path| {
                            let title = if path.is_empty() {
                                tr("根目录").into()
                            } else {
                                path.clone()
                            };
                            (path, title)
                        })
                        .collect()
                };
                let value = control.read(cx).value().to_string();
                let control = control.clone();
                let submit = if sorting {
                    "应用排序"
                } else if self.tree.selected.len() > 1 {
                    "移动"
                } else {
                    "确定"
                };
                sidebar = sidebar.child(
                    flow()
                        .w_full()
                        .mb(px(14.))
                        .child(div().flex_1().child(tr(label)))
                        .child(crate::settings::choice(
                            label,
                            &value,
                            destinations,
                            140.,
                            busy,
                            cx,
                            move |_, value, w, cx| {
                                control.update(cx, |s, cx| s.set_value(value.to_owned(), w, cx))
                            },
                        ))
                        .child(
                            flow()
                                .w_full()
                                .child(
                                    button(cx, submit, Self::create)
                                        .primary()
                                        .px(px(5.))
                                        .disabled(busy),
                                )
                                .child(
                                    button(cx, "取消", |r, _, _| r.tree.prompt = None).px(px(6.)),
                                ),
                        ),
                );
            } else if part == "templates" {
                sidebar = sidebar.child(
                    controls(c)
                        .child(
                            Input::new(control)
                                .bg(c.surface)
                                .aria_label(tr("名称"))
                                .small(),
                        )
                        .child(button(cx, "取消", |r, _, _| r.tree.prompt = None))
                        .child(
                            button(
                                cx,
                                if *kind == "rename" {
                                    "重命名"
                                } else {
                                    "创建"
                                },
                                Self::create,
                            )
                            .disabled(busy),
                        ),
                );
            } else if *kind != "rename" {
                sidebar = sidebar.child(
                    flow()
                        .pr(px(8.))
                        .py(px(1.))
                        .gap(px(4.))
                        .child(
                            div().flex_1().min_w(px(64.)).child(
                                Input::new(control)
                                    .bg(c.surface)
                                    .aria_label(tr("名称"))
                                    .small()
                                    .h(px(30.)),
                            ),
                        )
                        .when(matches!(*kind, "python" | "javascript"), |row| {
                            row.child(crate::settings::choice(
                                "脚本语言",
                                kind,
                                vec![
                                    ("python".into(), "Python".into()),
                                    ("javascript".into(), "JavaScript".into()),
                                ],
                                98.,
                                busy,
                                cx,
                                |r, choice, _, _| {
                                    if let Some((active, _)) = &mut r.tree.prompt {
                                        *active = if choice == "javascript" {
                                            "javascript"
                                        } else {
                                            "python"
                                        };
                                    }
                                },
                            ))
                        })
                        .child(
                            row_button("accept-new", "\u{e5ca}", tr("新建").into())
                                .disabled(busy)
                                .on_click(cx.listener(|r, _, w, cx| {
                                    r.create(w, cx);
                                    cx.notify()
                                })),
                        )
                        .child(
                            row_button("cancel-new", "\u{e5cd}", tr("取消").into()).on_click(
                                cx.listener(|r, _, _, cx| {
                                    r.tree.prompt = None;
                                    cx.notify()
                                }),
                            ),
                        ),
                );
            }
        }
        let rebuild = self.tree.visible.is_none();
        let nodes = match &self.tree.visible {
            Some(nodes) => nodes.clone(),
            None => {
                let nodes = std::rc::Rc::new(self.visible(cx));
                self.tree.visible = Some(nodes.clone());
                nodes
            }
        };
        if enabled_only && !self.tree.selected.is_empty() {
            let visible: BTreeSet<_> = nodes.iter().map(|n| n.key.as_str()).collect();
            self.tree
                .selected
                .retain(|key| visible.contains(key.as_str()));
            if !visible.contains(self.tree.anchor.as_str()) {
                self.tree.anchor.clear();
            }
            if !visible.contains(self.tree.cursor.as_str()) {
                self.tree.cursor.clear();
            }
        }
        let query = self.tree.query[self.part]
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let mut rows = div()
            .id("rule-nodes")
            .flex()
            .flex_col()
            .track_focus(&self.tree.focus)
            .on_key_down(cx.listener(Self::keyboard_tree))
            .flex_1()
            .min_h_0();
        let mut prefix = div()
            .id("rule-extras")
            .max_h(relative(0.5))
            .track_scroll(&self.tree.extras)
            .overflow_y_scroll()
            .pr(px(12.));
        if part == "templates" {
            let heading = |title| {
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.muted)
                    .py(px(6.))
                    .px(px(4.))
                    .line_height(px(17.))
                    .child(tr(title))
            };
            let mut found = false;
            for (i, entry) in builtins().iter().enumerate() {
                let name = text(&entry["name"]);
                if !name.to_lowercase().contains(&query) {
                    continue;
                }
                if !found {
                    prefix = prefix.child(heading("内置模板"));
                    found = true;
                }
                prefix = prefix.child(
                    crate::list_item(("builtin", i))
                        .selected(self.active == key(part, entry))
                        .child(crate::SidebarLabel(name.to_owned()))
                        .on_click(cx.listener(move |r, e: &ClickEvent, w, cx| {
                            r.open_builtin(i, e.click_count() == 1, w, cx)
                        })),
                );
            }
            if query.is_empty() || !nodes.is_empty() {
                prefix = prefix.child(heading("本地模板"));
            } else if !found {
                prefix = prefix.child(heading("没有匹配的模板"));
            }
        }
        let legacy = if part == "files" {
            "script_rules"
        } else {
            "scripts"
        };
        let mut has_legacy = false;
        if part != "templates"
            && !enabled_only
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
                    prefix = prefix.child(
                        div()
                            .text_color(c.muted)
                            .py(px(6.))
                            .child(tr("旧版草稿（只读）")),
                    );
                }
                let id = id.clone();
                prefix = prefix.child(
                    crate::list_item(("legacy", i))
                        .child(crate::SidebarLabel(label))
                        .on_click(cx.listener(move |r, _, w, cx| r.open_legacy(part, &id, w, cx))),
                );
            }
        }
        if part != "templates"
            && !first
            && nodes.is_empty()
            && !has_legacy
            && matches!(self.tree.prompt, None | Some(("sort", _)))
        {
            prefix = prefix.child(div().py(px(8.)).px(px(4.)).text_color(c.muted).child(tr(
                if !query.is_empty() {
                    "没有符合搜索条件的条目"
                } else if enabled_only {
                    "暂无已启用规则"
                } else if part == "values" {
                    "暂无规则资源"
                } else {
                    "暂无规则"
                },
            )));
        }
        rows = rows.child(prefix.vertical_scrollbar(&self.tree.extras));
        let selected = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                (self.tree.selected.contains(&n.key)
                    || self.tree.selected.is_empty() && n.key == self.active)
                    .then_some(i)
            })
            .collect();
        let entries = rebuild.then(|| {
            nodes
                .iter()
                .map(|n| {
                    let depth = n.group.split('/').filter(|s| !s.is_empty()).count();
                    (
                        depth,
                        TreeItem::new(n.key.clone(), n.name.clone())
                            .folder(n.folder)
                            .expanded(
                                n.folder
                                    && (!query.is_empty()
                                        || !self.folds().contains(&path(&n.group, &n.name))),
                            ),
                    )
                })
                .collect::<Vec<_>>()
        });
        let view = cx.weak_entity();
        let tree = directory(
            &self.tree.state,
            entries,
            selected,
            cx,
            move |i, depth, cx| {
                view.update(cx, |r, cx| r.node_row(nodes[i].clone(), i, depth, c, cx))
                    .unwrap()
            },
        );
        sidebar
            .child(rows.mr(px(-8.)).child(div().flex_1().min_h_0().child(tree)))
            .on_key_down(cx.listener(|r, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" && r.tree.prompt.take().is_some() {
                    w.focus(&r.tree.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }
    fn node_row(
        &self,
        n: Node,
        i: usize,
        indent: usize,
        c: Colors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let busy = self.pending.is_some();
        let part = self.part();
        let selected = self.tree.selected.contains(&n.key)
            || self.tree.selected.is_empty() && n.key == self.active;
        let id = n.key.clone();
        let mut row = div()
            .id(("rule", i))
            .when(part == "templates" && n.folder, |el| {
                el.group("template-row")
            })
            .h(crate::list_height())
            .flex()
            .items_center()
            .gap(px(6.))
            .pr(gpui_kit::component::scroll::Scrollbar::width() + px(4.))
            .pl(px(16. * indent as f32
                + if part == "templates" && !n.folder {
                    10.
                } else {
                    2.
                }))
            .relative()
            .when(indent > 0, |row| {
                row.children((0..indent).map(|level| {
                    div()
                        .absolute()
                        .left(px(9. + 16. * level as f32))
                        .top_0()
                        .h_full()
                        .w(px(1.))
                        .bg(c.line)
                }))
            })
            .border_l_2()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer()
            .focusable()
            .when(selected, |s| s.bg(c.selected))
            .when(!selected, |s| s.hover(move |h| h.bg(c.hover)))
            .focus_visible(move |s| s.border_color(c.focus));
        if n.folder {
            let closed = self.tree.query[part].read(cx).value().trim().is_empty()
                && self.folds().contains(&path(&n.group, &n.name));
            row = row
                .when(part == "files", |e| {
                    e.child(crate::disclosure_icon(!closed))
                })
                .child(crate::folder_icon(!closed).text_color(c.muted));
        } else if part == "files" {
            row = row.pl(px(22. + 16. * indent as f32)).child(
                gpui_kit::component::Icon::new(gpui_kit::assets::IconName::File)
                    .with_size(px(16.))
                    .text_color(c.muted),
            );
        } else if part == "values" {
            row = row.child(glyph(if n.script { "\u{e86f}" } else { "\u{e873}" }));
        }
        if part != "templates"
            && selected
            && let Some(("rename", control)) = &self.tree.prompt
        {
            return row
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(control)
                            .bg(c.surface)
                            .small()
                            .aria_label(tr("重命名")),
                    ),
                )
                .into_any_element();
        }
        let click = n.clone();
        let target = n.clone();
        let folder = n.folder;
        let drop_key = n.key.clone();
        let drop_group = n.group.clone();
        let hover_key = n.key.clone();
        let directory = path(&n.group, &n.name);
        let zone = self
            .tree
            .drop_target
            .as_ref()
            .filter(|(key, _)| key == &n.key)
            .map(|(_, zone)| *zone);

        let drag_count = if self.tree.selected.contains(&n.key) {
            self.tree.selected.len()
        } else {
            1
        };
        let view = cx.weak_entity();
        let group_menu = view.clone();
        let group_key = n.key.clone();
        let row = row
            .child(crate::SidebarLabel(n.name.clone()))
            .when(n.dirty, |s| s.child(div().text_color(c.warning).child("*")))
            .child(div().flex_1())
            .when(part == "files" && !n.folder, |row| {
                row.child(
                    Switch::new(("enable-rule", i))
                        .small()
                        .checked(n.enabled)
                        .color(c.focus)
                        .when(n.dirty && !n.enabled, |s| s.rounded_full().bg(c.switch))
                        .when(!n.dirty, |s| {
                            s.tooltip(tr(if n.enabled { "停用" } else { "启用" }))
                        })
                        .accessibility_label(format!("{} {}", tr("启用"), n.name))
                        .disabled(n.dirty || busy)
                        .on_change(cx.listener(move |r, _, _, cx| {
                            cx.stop_propagation();
                            r.toggle(&id);
                            cx.notify();
                        })),
                )
            });
        row.when(part == "templates" && n.folder, |row| {
            row.child(
                div()
                    .when(!selected, |el| el.invisible())
                    .group_hover("template-row", |el| el.visible())
                    .child(
                        row_button(
                            ("template-group", i),
                            "\u{e5d3}",
                            format!("{}{}", tr("分组操作 "), n.name),
                        )
                        .disabled(busy)
                        .dropdown_menu(move |menu, _, _| {
                            let mut menu = menu.min_w(px(180.));
                            for (title, kind) in
                                [("重命名分组…", "rename"), ("删除分组…", "delete")]
                            {
                                let group_menu = group_menu.clone();
                                let group_key = group_key.clone();
                                if kind == "delete" {
                                    menu = menu.separator();
                                }
                                menu = menu.item(menu_item(tr(title), false, None).on_click(
                                    move |_, w, cx| {
                                        let _ = group_menu.update(cx, |r, cx| {
                                            r.tree.selected = BTreeSet::from([group_key.clone()]);
                                            r.prompt(kind, w, cx);
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                    ),
            )
        })
        .on_click(cx.listener(move |r, e, w, cx| {
            w.focus(&r.tree.focus, cx);
            r.tree.cursor = click.key.clone();
            r.select_node(&click, e, w, cx);
            cx.notify();
        }))
        .on_drag_move::<Drag>(cx.listener(move |r, event: &DragMoveEvent<Drag>, _, cx| {
            if !event.bounds.contains(&event.event.position) {
                if r.tree
                    .drop_target
                    .as_ref()
                    .is_some_and(|(k, _)| k == &hover_key)
                {
                    r.tree.drop_target = None;
                    r.tree.expand_task = None;
                    cx.notify();
                }
                return;
            }
            let y = (event.event.position.y - event.bounds.origin.y) / event.bounds.size.height;
            let next = drop_zone(y, folder);
            if r.tree
                .drop_target
                .as_ref()
                .is_some_and(|(key, z)| key == &hover_key && *z == next)
            {
                return;
            }
            r.tree.drop_target = Some((hover_key.clone(), next));
            r.tree.expand_task = None;
            if next == DropZone::Into && r.folds().contains(&directory) {
                let path = directory.clone();
                let delay = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(500));
                r.tree.expand_task = Some(cx.spawn(async move |this, cx| {
                    delay.await;
                    let _ = this.update(cx, |r, cx| {
                        if cx.has_active_drag() {
                            r.folds_mut().remove(&path);
                            cx.notify();
                        }
                    });
                }));
            }
            cx.notify();
        }))
        .can_drop(move |payload, _, _| {
            payload.downcast_ref::<Drag>().is_some_and(|drag| {
                drag.0.key != drop_key
                    && !(drag.0.folder && under(&drop_group, &path(&drag.0.group, &drag.0.name)))
            })
        })
        .drag_over::<Drag>(
            move |style, _, _, _| match zone.unwrap_or(DropZone::Before) {
                DropZone::Before => style.border_t_2().border_color(c.focus),
                DropZone::After => style.border_b_2().border_color(c.focus),
                DropZone::Into => style.bg(c.selected).border_1().border_color(c.focus),
            },
        )
        .on_drag(Drag(n.clone(), drag_count), |payload, _, _, cx| {
            cx.new(|_| Drag(payload.0.clone(), payload.1))
        })
        .on_drop(cx.listener(move |r, payload: &Drag, w, cx| {
            r.tree.expand_task = None;
            if let Some((key, zone)) = r.tree.drop_target.take()
                && key == target.key
            {
                r.drop_node(&payload.0, &target, zone);
            }
            w.focus(&r.tree.focus, cx);
            cx.notify();
        }))
        .context_menu(move |menu, w, cx| {
            let mut menu = Some(menu.min_w(px(180.)));
            let _ = view.update(cx, |r, ctx| {
                r.tree.prompt = None;
                if !r.tree.selected.contains(&n.key) {
                    r.tree.selected = BTreeSet::from([n.key.clone()]);
                }
                ctx.notify();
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
            let moved_count = r.read(cx).tree.selected.len();
            let moves = move |m: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                let mut m = m.min_w(px(180.));
                if !batch {
                    for (label, op, disabled) in [("上移", "up", first), ("下移", "down", last)]
                    {
                        let weak = weak.clone();
                        let n = up_node.clone();
                        m = m.item(menu_item(tr(label), disabled || busy, None).on_click(
                            move |_, w, cx| {
                                let _ = weak.update(cx, |r, cx| {
                                    r.node_action(&n, op, w, cx);
                                    cx.notify();
                                });
                            },
                        ));
                    }
                }
                let weak = weak.clone();
                let label = if batch {
                    format!("{}{}{}", tr("移动 "), moved_count, tr(" 项…"))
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
                let label = format!("{}{}{}", tr("删除 "), moved_count, tr(" 项…"));
                return moves(menu, w, cx)
                    .separator()
                    .item(menu_item(label, busy, None).on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |r, cx| {
                            r.prompt("delete", w, cx);
                            cx.notify();
                        });
                    }));
            }
            if n.folder && part == "templates" {
                return menu
                    .item(action("重命名分组…", "rename"))
                    .separator()
                    .item(action("删除分组…", "delete"));
            }
            if n.folder {
                let operation = action;
                return menu
                    .submenu(tr("操作"), w, cx, moves)
                    .item(
                        operation("保存", "save").disabled(busy || !moving.iter().any(|n| n.dirty)),
                    )
                    .submenu(tr("新建"), w, cx, {
                        let weak = view.clone();
                        move |menu, _, _| {
                            let mut menu = menu.min_w(px(180.));
                            let choices: &[(&'static str, &'static str)] = if part == "values" {
                                &[
                                    ("普通内容", "text"),
                                    ("脚本", "python"),
                                    ("文件夹", "folder"),
                                ]
                            } else {
                                &[("规则", "rule"), ("文件夹", "folder")]
                            };
                            for &(title, kind) in choices {
                                let weak = weak.clone();
                                menu = menu.item(menu_item(tr(title), busy, None).on_click(
                                    move |_, w, cx| {
                                        let _ = weak.update(cx, |r, cx| {
                                            r.prompt(kind, w, cx);
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                            menu
                        }
                    })
                    .item(operation("重命名", "rename"))
                    .separator()
                    .item(operation("导入", "import"))
                    .item(operation("导出", "export"))
                    .separator()
                    .item(operation("删除", "delete"));
            }
            let menu = menu
                .item(action("重命名…", "rename"))
                .item(action("创建副本", "duplicate"))
                .item(action("复制内容", "copy"));
            moves(menu, w, cx)
                .separator()
                .item(action("删除", "delete"))
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{json, key, under};

    #[test]
    fn enabled_filter_keeps_only_matching_ancestors_and_respects_its_own_folds() {
        let node = |name: &str, group: &str, folder, enabled| super::Node {
            key: name.into(),
            name: name.into(),
            group: group.into(),
            folder,
            enabled,
            dirty: false,
            script: false,
            date: String::new(),
        };
        let all = vec![
            node("test", "", true, false),
            node("on", "test", false, true),
            node("off", "test", false, false),
            node("other", "", true, false),
        ];
        let mut filtered = all.clone();
        super::filter_nodes(&mut filtered, "", true, &Default::default());
        assert_eq!(
            filtered.iter().map(|n| n.key.as_str()).collect::<Vec<_>>(),
            ["test", "on"]
        );
        super::filter_nodes(&mut filtered, "", true, &["test".into()].into());
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].key, "test");
        let mut none = all;
        super::filter_nodes(&mut none, "off", true, &Default::default());
        assert!(none.is_empty());
    }
    #[test]
    fn duplicates_keep_their_content_without_reusing_identity_or_enabling_rules() {
        let mut entry = json!({"name":"test","enabled":true,"text":"rule"});
        super::prepare_copy("files", &mut entry);
        assert_eq!(
            entry,
            json!({"name":"test 副本","enabled":false,"text":"rule"})
        );
        let mut resource = json!({"name":"body","id":"old","text":"value"});
        super::prepare_copy("values", &mut resource);
        assert_ne!(resource["id"], "old");
        assert_eq!(resource["text"], "value");
    }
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
        for entry in super::builtins() {
            assert!(
                !entry
                    .to_string()
                    .chars()
                    .any(|c| ('一'..='龥').contains(&c)),
                "{}",
                entry["id"]
            );
        }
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
