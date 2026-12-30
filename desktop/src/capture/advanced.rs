use super::*;

use gpui_kit::component::{checkbox::Checkbox, tooltip::Tooltip};
use std::rc::Rc;

const MAX_ROWS: usize = 32;
struct ResizeFilter(EntityId);
#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Before,
    Inside,
    After,
}

fn area(is_group: bool, root: bool, y: f32) -> Zone {
    if root || (is_group && (0.25..=0.75).contains(&y)) {
        Zone::Inside
    } else if y < 0.5 {
        Zone::Before
    } else {
        Zone::After
    }
}

fn group<'a>(mut root: &'a ConditionSet, path: &[usize]) -> Option<&'a ConditionSet> {
    for &i in path {
        root = root.items.get(i)?.group.as_ref()?;
    }
    Some(root)
}
fn group_count(set: &ConditionSet) -> usize {
    set.items
        .iter()
        .filter_map(|i| i.group.as_ref())
        .map(|g| 1 + group_count(g))
        .sum()
}
fn destination(set: &ConditionSet, target: &[usize], zone: Zone) -> Option<Vec<usize>> {
    let mut to = target.to_vec();
    match zone {
        Zone::Inside => to.push(group(set, target)?.items.len()),
        Zone::Before => {}
        Zone::After => *to.last_mut()? += 1,
    }
    Some(to)
}
fn keyboard_destination(set: &ConditionSet, path: &[usize], key: &str) -> Option<Vec<usize>> {
    let (&i, owner) = path.split_last()?;
    let parent = group(set, owner)?;
    let mut dest = owner.to_vec();
    match key {
        "up" if i > 0 => dest.push(i - 1),
        "down" if i + 1 < parent.items.len() => dest.push(i + 2),
        "left" if !owner.is_empty() => *dest.last_mut()? += 1,
        "right" if i > 0 => {
            dest.push(i - 1);
            dest.push(parent.items.get(i - 1)?.group.as_ref()?.items.len());
        }
        _ => return None,
    }
    Some(dest)
}

// Drop slots refer to the tree before removal. The destination's ancestor can also shift.
fn relocate(set: &mut ConditionSet, from: &[usize], mut to: Vec<usize>) -> Option<Vec<usize>> {
    let (&i, owner) = from.split_last()?;
    let (&slot, container) = to.split_last()?;
    if container.starts_with(from) || slot > group(set, container)?.items.len() {
        return None;
    }
    if container == owner && (slot == i || slot == i + 1) {
        return None;
    }
    let parent = group_mut(set, owner)?;
    if i >= parent.items.len() {
        return None;
    }
    if to.starts_with(owner) && to.len() > owner.len() && to[owner.len()] > i {
        to[owner.len()] -= 1;
    }
    let row = parent.items.remove(i);
    let (&slot, container) = to.split_last()?;
    group_mut(set, container)?.items.insert(slot, row);
    Some(to)
}
fn pair(set: &mut ConditionSet, index: usize) {
    if set
        .items
        .get(index..index + 2)
        .is_none_or(|siblings| siblings.iter().any(|s| s.group.is_some()))
    {
        return;
    }
    let items = set.items.drain(index..index + 2).collect();
    set.items.insert(
        index,
        Condition {
            group: Some(ConditionSet { any: false, items }),
            ..Default::default()
        },
    );
}
fn flatten(set: &mut ConditionSet, index: usize) {
    if set.items.get(index).is_none_or(|row| row.group.is_none()) {
        return;
    }
    let removed = set.items.remove(index);
    if let Some(mut child) = removed.group {
        if set.items.is_empty() {
            set.any = child.any;
        }
        if !removed.enabled {
            for item in &mut child.items {
                item.enabled = false;
            }
        }
        set.items.splice(index..index, child.items);
    }
}

#[derive(Clone)]
struct DragCondition {
    origin: EntityId,
    from: Vec<usize>,
    name: String,
}
impl Render for DragCondition {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        div()
            .bg(c.surface)
            .text_color(c.text)
            .text_size(crate::ui_font())
            .px(px(8.))
            .py(px(4.))
            .shadow_md()
            .rounded(px(6.))
            .max_w(px(280.))
            .truncate()
            .child(self.name.clone())
    }
}

#[derive(Default, Clone)]
struct Editor {
    rows_full: bool,
    groups_full: bool,
    focus: Rc<RefCell<Option<Vec<usize>>>>,
}

fn group_button(add: bool, c: Colors) -> Button {
    let title = tr(if add {
        "添加条件组"
    } else {
        "与下一条成组"
    });
    let lines = div()
        .absolute()
        .top(px(3.))
        .left(px(if add { 1. } else { 8. }))
        .w(px(10.))
        .h(px(12.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .when(add, |e| e.border_1().rounded(px(2.)).border_color(c.text))
        .children((0..2).map(|_| div().w(px(6.)).h(px(1.)).bg(c.text)));
    Button::new(title)
        .small()
        .w(px(28.))
        .h(px(26.))
        .px_0()
        .tooltip(title)
        .accessibility_label(title)
        .child(
            div()
                .relative()
                .size(px(18.))
                .flex_none()
                .child(lines)
                .when(add, |e| {
                    e.child(
                        glyph("\u{e145}")
                            .absolute()
                            .text_size(px(12.))
                            .line_height(px(12.))
                            .right(px(-3.))
                            .top_0(),
                    )
                })
                .when(!add, |e| {
                    e.child(
                        div()
                            .absolute()
                            .left(px(1.))
                            .text_size(px(17.))
                            .line_height(px(18.))
                            .child("{"),
                    )
                }),
        )
}

fn icon(id: &'static str, g: &'static str) -> Button {
    Button::new(id)
        .small()
        .w(px(28.))
        .h(px(26.))
        .px_0()
        .tooltip(tr(id))
        .accessibility_label(tr(id))
        .child(glyph(g))
}

impl Editor {
    fn grip(
        &self,
        path: &[usize],
        name: String,
        c: Colors,
        w: &mut Window,
        cx: &mut Context<Capture>,
    ) -> Stateful<Div> {
        let handle = w
            .use_keyed_state(
                SharedString::from(format!("filter-grip-{path:?}")),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            )
            .read(cx)
            .clone();
        if self.focus.borrow().as_deref() == Some(path) {
            self.focus.take();
            let target = handle.clone();
            w.on_next_frame(move |w, cx| w.focus(&target, cx));
        }
        let drag = DragCondition {
            origin: cx.entity_id(),
            from: path.to_vec(),
            name,
        };
        let key = path.to_vec();
        let focus = self.focus.clone();
        div()
            .id("grip")
            .track_focus(&handle)
            .h(px(26.))
            .w(px(18.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_grab()
            .text_color(c.muted)
            .hover(move |s| s.bg(c.chrome).text_color(c.text))
            .focus_visible(move |s| s.border_2().border_color(c.focus))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&handle, cx))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                let action = e.keystroke.key.as_str();
                if action == "escape" && cx.stop_active_drag(w) {
                    cx.stop_propagation();
                    return;
                }
                if let Some(to) = keyboard_destination(v.conditions(), &key, action) {
                    v.reorder(&key, to, &focus, cx);
                    cx.stop_propagation();
                }
            }))
            .on_drag(drag, |payload, _, _, cx| cx.new(|_| payload.clone()))
            .tooltip(|w, cx| {
                Tooltip::new(tr("拖到组标题中间移入，上下键排序，左右方向键移出或移入"))
                    .build(w, cx)
            })
            .child(glyph("\u{e945}"))
    }
    fn target(
        &self,
        row: Div,
        path: Vec<usize>,
        header: bool,
        c: Colors,
        w: &mut Window,
        cx: &mut Context<Capture>,
    ) -> Stateful<Div> {
        let root = path.is_empty();
        let origin = cx.entity_id();
        let marker = w
            .use_keyed_state(
                SharedString::from(format!("filter-target-{path:?}")),
                cx,
                |_, _| Rc::new(Cell::new(area(header, root, 0.5))),
            )
            .read(cx)
            .clone();
        let moving = marker.clone();
        let paint = marker.clone();
        let focus = self.focus.clone();
        let target = path.clone();
        row.id(SharedString::from(format!("filter-row-{path:?}")))
            .on_drag_move::<DragCondition>(move |event, w, _| {
                if !event.bounds.contains(&event.event.position) {
                    return;
                }
                let y = (event.event.position.y - event.bounds.origin.y) / event.bounds.size.height;
                let z = area(header, root, y);
                if moving.replace(z) != z {
                    w.refresh();
                }
            })
            .can_drop(move |any, _, _| {
                any.downcast_ref::<DragCondition>()
                    .is_some_and(|p| p.origin == origin && !target.starts_with(&p.from))
            })
            .drag_over::<DragCondition>(move |style, _, _, _| match paint.get() {
                Zone::Before => style.border_t_2().border_color(c.focus),
                Zone::After => style.border_b_2().border_color(c.focus),
                Zone::Inside => style.bg(c.selected).border_1().border_color(c.focus),
            })
            .on_drop(cx.listener(move |v, payload: &DragCondition, _, cx| {
                if payload.origin == origin
                    && let Some(to) = destination(v.conditions(), &path, marker.get())
                {
                    v.reorder(&payload.from, to, &focus, cx);
                }
            }))
    }
}

fn group_mut<'a>(mut root: &'a mut ConditionSet, path: &[usize]) -> Option<&'a mut ConditionSet> {
    for &i in path {
        root = root.items.get_mut(i)?.group.as_mut()?
    }
    Some(root)
}

fn condition_text(item: &Condition, english: bool) -> String {
    match &item.values {
        Some(values) => values
            .iter()
            .map(|value| {
                if item.field.choices().contains(&value.as_str()) {
                    crate::tr_language(value, english)
                } else {
                    value
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        None => item.value.clone(),
    }
}

fn translated_choice(item: &Condition, text: &str, english: bool) -> Option<String> {
    let values = item.values.as_ref()?;
    if !matches!(item.field, Field::Highlight | Field::Interceptor)
        || values.is_empty()
        || values
            .iter()
            .any(|v| !item.field.choices().contains(&v.as_str()))
        || text != condition_text(item, !english)
    {
        return None;
    }
    Some(condition_text(item, english))
}

fn condition_values(field: Field, text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            field
                .choices()
                .iter()
                .copied()
                .find(|&key| tr(key) == s)
                .unwrap_or(s)
                .to_owned()
        })
        .collect()
}

impl Capture {
    pub(super) fn translate_conditions(&self, w: &mut Window, cx: &mut Context<Self>) {
        let conditions = if self.highlight {
            &self.pending_highlights
        } else {
            &self.filters.conditions
        };
        for (path, input) in &self.editor_inputs {
            input.update(cx, |s, cx| {
                s.set_placeholder(tr("匹配内容"), w, cx);
                if let Some((&index, owner)) = path.split_last()
                    && let Some(item) = group(conditions, owner).and_then(|g| g.items.get(index))
                    && let Some(text) = translated_choice(item, &s.value(), self.english)
                {
                    s.set_value(text, w, cx);
                }
            });
        }
    }
    fn conditions(&mut self) -> &mut ConditionSet {
        if self.highlight {
            &mut self.pending_highlights
        } else {
            &mut self.filters.conditions
        }
    }
    fn change(
        &mut self,
        path: &[usize],
        edit: impl FnOnce(&mut ConditionSet),
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = group_mut(self.conditions(), path) {
            edit(group)
        }
        self.editor_inputs.clear();
        self.refresh(cx);
        self.persist()
    }
    pub(super) fn preset_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.weak_entity();
        let entries = self.presets.clone();
        Button::new("presets").small().mt(px(1.)).w(px(35.)).h(px(26.)).child(glyph("\u{e867}")).tooltip(tr("已保存搜索")).accessibility_label(tr("已保存搜索")).dropdown_menu(move|mut menu,w,cx|{
            for label in ["保存搜索","导入搜索"]{
                let view=weak.clone();
                menu=menu.item(PopupMenuItem::new(tr(label)).on_click(move|_,w,cx|{
                    let _=view.update(cx,|v,cx|v.modal(label,"",w,cx));
                }))
            }
            for (name,value) in entries.as_object().into_iter().flatten(){
                let name=name.clone();let value=value.clone();let view=weak.clone();
                menu=menu.submenu(name.clone(),w,cx,move|mut m,_,_|{
                    for (action,label) in [("load","应用"),("copy","复制"),("remove","删除")]{
                        let val=value.clone();let view=view.clone();let key=name.clone();
                        m=m.item(PopupMenuItem::new(tr(label)).on_click(move|_,w,cx|{
                            if action=="remove"{
                                let view=view.clone();let key=key.clone();
                                crate::settings::confirm("删除已保存搜索",key.clone(),"删除",true,w,cx,move|_,cx|{
                                    let _=view.update(cx,|v,_|v.client.send(json!({"type":"search_presets","action":"remove","name":key})));
                                });
                                return;
                            }
                            let _=view.update(cx,|v,cx|{
                                if action=="load"{
                                    if let Ok(conditions)=serde_json::from_value(val.clone()){
                                        v.filters.conditions=conditions;v.filters.paused=false;v.highlight=false;v.editor_inputs.clear();v.refresh(cx);v.persist()
                                    }
                                }else{v.client.send(json!({"type":"search_presets","action":action,"name":key}))}
                            });
                        }))
                    }m
                })
            }
            menu
        })
    }
    fn resize_filter(&mut self, delta: f32, w: &Window, cx: &mut Context<Self>) {
        let bounds = self.filter_scroll.bounds();
        let available = w.viewport_size().height - bounds.top() - px(140.);
        let max = (bounds.size.height + self.filter_scroll.max_offset().y).min(available);
        self.filter_height =
            Some(f32::from(bounds.size.height + px(delta)).clamp(56., f32::from(max).max(56.)));
        cx.notify()
    }
    pub(super) fn filter_divider(&self, c: Colors, cx: &Context<Self>) -> impl IntoElement + use<> {
        div()
            .h(px(10.))
            .flex_none()
            .bg(c.chrome)
            .flex()
            .items_center()
            .relative()
            .child(div().w_full().h(px(2.)).bg(c.line))
            .child(
                div().absolute().inset_0().top(relative(0.5)).child(
                    gpui_kit::component::resizable::resize_handle("filter-resize", Axis::Vertical)
                        .focusable()
                        .tooltip(|w, cx| {
                            Tooltip::new(tr("拖动或用上下方向键调整高度")).build(w, cx)
                        })
                        .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                            let delta = match e.keystroke.key.as_str() {
                                "up" => -12.,
                                "down" => 12.,
                                _ => return,
                            };
                            v.resize_filter(delta, w, cx);
                            cx.stop_propagation()
                        }))
                        .on_drag(ResizeFilter(cx.entity_id()), |_, _, _, cx| {
                            cx.new(|_| crate::chrome::Empty)
                        })
                        .on_drag_move::<ResizeFilter>(cx.listener(
                            |v, e: &DragMoveEvent<ResizeFilter>, w, cx| {
                                if e.drag(cx).0 == cx.entity_id() {
                                    v.resize_filter(
                                        (e.event.position.y - e.bounds.center().y).into(),
                                        w,
                                        cx,
                                    )
                                }
                            },
                        )),
                ),
            )
    }
    pub(super) fn advanced_panel(
        &mut self,
        c: Colors,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = div()
            .id("filter")
            .w_full()
            .max_h(px(self.filter_height.unwrap_or(
                (f32::from(w.viewport_size().height) * 0.35).min(240.) - 8.,
            )))
            .min_h(px(56.))
            .track_scroll(&self.filter_scroll)
            .overflow_y_scroll()
            .vertical_scrollbar(&self.filter_scroll)
            .bg(c.side)
            .px(px(10.))
            .py(px(7.));
        let mut group = self.conditions().clone();
        if group.items.is_empty() {
            group.items.push(Condition::default());
            *self.conditions() = group.clone();
        }

        let focus = w
            .use_keyed_state("filter-focus", cx, |_, _| {
                Rc::new(RefCell::new(None::<Vec<usize>>))
            })
            .read(cx)
            .clone();
        let editor = Editor {
            rows_full: group.leaves().len() >= MAX_ROWS,
            groups_full: group_count(&group) >= MAX_ROWS,
            focus,
        };
        panel
            .child(self.group_ui(&group, vec![], &editor, c, w, cx))
            .into_any_element()
    }

    fn reorder(
        &mut self,
        from: &[usize],
        to: Vec<usize>,
        focus: &Rc<RefCell<Option<Vec<usize>>>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = relocate(self.conditions(), from, to) {
            *focus.borrow_mut() = Some(path);
            self.editor_inputs.clear();
            self.refresh(cx);
            self.persist();
        }
    }

    fn group_ui(
        &mut self,
        set: &ConditionSet,
        path: Vec<usize>,
        editor: &Editor,
        c: Colors,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let nested = !path.is_empty();
        let p = path.clone();
        let add = icon("添加条件", "\u{e145}")
            .disabled(editor.rows_full)
            .on_click(cx.listener(move |v, _, _, cx| {
                v.change(&p, |g| g.items.push(Condition::default()), cx)
            }));
        let p = path.clone();
        let rows_full = editor.rows_full;
        let add_group = group_button(true, c)
            .disabled(editor.groups_full)
            .on_click(cx.listener(move |v, _, _, cx| {
                v.change(
                    &p,
                    |g| {
                        g.items.push(Condition {
                            group: Some(ConditionSet {
                                any: false,
                                items: if rows_full {
                                    Vec::new()
                                } else {
                                    vec![Condition::default()]
                                },
                            }),
                            ..Default::default()
                        })
                    },
                    cx,
                )
            }));
        let p = path.clone();
        let mode = crate::settings::choice(
            "分组匹配方式",
            if set.any { "Or" } else { "And" },
            vec![
                ("And".into(), tr("全部满足 (AND)").into()),
                ("Or".into(), tr("任一满足 (OR)").into()),
            ],
            None,
            false,
            cx,
            move |v, s, _, cx| v.change(&p, |g| g.any = s == "Or", cx),
        );
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(26.))
            .flex_none()
            .when(nested, |row| {
                row.child(
                    editor.grip(
                        &path,
                        tr(if set.any {
                            "任一满足 (OR)"
                        } else {
                            "全部满足 (AND)"
                        })
                        .into(),
                        c,
                        w,
                        cx,
                    ),
                )
            })
            .child(
                div()
                    .w(px(if ENGLISH.get() { 164. } else { 136. }))
                    .child(mode),
            )
            .child(add)
            .child(add_group);
        if let Some((&index, owner)) = path.split_last() {
            let p = owner.to_vec();
            let p2 = p.clone();
            header = header
                .child(icon("解除分组", "\u{e236}").on_click(
                    cx.listener(move |v, _, _, cx| v.change(&p, |g| flatten(g, index), cx)),
                ))
                .child(
                    icon("删除条件组", "\u{e872}").on_click(cx.listener(move |v, _, _, cx| {
                        v.change(
                            &p2,
                            |g| {
                                g.items.remove(index);
                            },
                            cx,
                        )
                    })),
                );
        }
        let mut parent = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .flex_none()
            .when(nested, |row| {
                row.pl(px(12.)).border_l_1().border_color(c.line)
            })
            .child(editor.target(header, path.clone(), true, c, w, cx));
        for (i, item) in set.items.iter().enumerate() {
            let mut key = path.clone();
            key.push(i);
            if let Some(group) = &item.group {
                parent = parent.child(self.group_ui(group, key, editor, c, w, cx));
                continue;
            }
            let p = path.clone();
            let remove = icon("删除条件", "\u{e872}").on_click(cx.listener(move |v, _, _, cx| {
                v.change(
                    &p,
                    |g| {
                        g.items.remove(i);
                    },
                    cx,
                )
            }));
            let p = path.clone();
            let disabled =
                editor.groups_full || set.items.get(i + 1).is_none_or(|next| next.group.is_some());
            let combine = group_button(false, c)
                .disabled(disabled)
                .on_click(cx.listener(move |v, _, _, cx| v.change(&p, |g| pair(g, i), cx)));
            let input = if let Some(s) = self.editor_inputs.get(&key) {
                s.clone()
            } else {
                let initial = condition_text(item, self.english);
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(initial)
                        .validate(|s, _| s.encode_utf16().count() <= 1000)
                        .placeholder(tr("匹配内容"))
                });
                let p = path.clone();
                cx.subscribe(&input, move |v, state, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    if let Some(row) =
                        group_mut(v.conditions(), &p).and_then(|g| g.items.get_mut(i))
                    {
                        row.value = state.read(cx).value().to_string();
                        if !row.field.choices().is_empty() {
                            let values = condition_values(row.field, &row.value);
                            row.value = values.join(", ");
                            row.values = Some(values);
                        }
                        v.refresh(cx);
                        v.persist();
                    }
                })
                .detach();
                self.editor_inputs.insert(key.clone(), input.clone());
                input
            };
            let p = path.clone();
            let field = item.field;
            let options = Field::ALL.into_iter().chain(Field::LEGACY);
            let choice = |label: &'static str| (label.into(), tr(label).into());
            let fields = crate::settings::choice(
                "字段",
                field.label(),
                options.clone().map(|f| choice(f.label())).collect(),
                None,
                false,
                cx,
                move |v, key, _, cx| {
                    if let Some(next) = options.clone().find(|f| f.label() == key && *f != field) {
                        v.change(
                            &p,
                            |g| {
                                let row = &mut g.items[i];
                                row.set_field(next);
                                row.deep &= next.supports_deep();
                            },
                            cx,
                        );
                    }
                },
            );
            let p = path.clone();
            let operators = crate::settings::choice(
                "匹配方式",
                item.operator.label(),
                field
                    .operators()
                    .iter()
                    .map(|op| choice(op.label()))
                    .collect(),
                None,
                false,
                cx,
                move |v, key, _, cx| {
                    if let Some(&op) = field.operators().iter().find(|op| op.label() == key) {
                        v.change(&p, |g| g.items[i].operator = op, cx);
                    }
                },
            );

            let handle = editor.grip(
                &key,
                format!(
                    "{} {} {}",
                    tr(field.label()),
                    tr(item.operator.label()),
                    condition_text(item, self.english)
                ),
                c,
                w,
                cx,
            );
            let toggle = |label: &'static str, enabled| {
                let p = path.clone();
                Checkbox::new(label)
                    .small()
                    .checked(enabled)
                    .accessibility_label(tr(label))
                    .disabled(label == "深入" && !field.supports_deep())
                    .when(label == "启用条件", |cb| cb.tooltip(tr(label)))
                    .when(label != "启用条件", |cb| cb.label(tr(label)))
                    .on_change(cx.listener(move |v, checked: &bool, _, cx| {
                        v.change(
                            &p,
                            |g| {
                                let row = &mut g.items[i];
                                match label {
                                    "启用条件" => row.enabled = *checked,
                                    "区分大小写" => row.sensitive = *checked,
                                    _ => row.deep = *checked,
                                }
                            },
                            cx,
                        )
                    }))
            };
            let mut value = div().flex().items_center().flex_1().min_w(px(96.)).child(
                div().flex_1().min_w_0().child(
                    Input::new(&input)
                        .bg(c.surface)
                        .small()
                        .h(px(26.))
                        .aria_label(tr("匹配内容")),
                ),
            );
            if !field.choices().is_empty() {
                let current = item
                    .values
                    .clone()
                    .unwrap_or_else(|| vec![item.value.clone()]);
                let view = cx.weak_entity();
                let owner = path.clone();
                value = value.child(icon("请选择", "\u{e5c5}").dropdown_menu(
                    move |mut menu, _, _| {
                        for &entry in field.choices() {
                            let checked = current.iter().any(|s| s == entry);
                            let view = view.clone();
                            let owner = owner.clone();
                            menu =
                                menu.item(PopupMenuItem::new(tr(entry)).checked(checked).on_click(
                                    move |_, _, cx| {
                                        let _ = view.update(cx, |v, cx| {
                                            v.change(
                                                &owner,
                                                |g| {
                                                    let row = &mut g.items[i];
                                                    let values =
                                                        row.values.get_or_insert_with(|| {
                                                            if row.value.is_empty() {
                                                                vec![]
                                                            } else {
                                                                vec![row.value.clone()]
                                                            }
                                                        });
                                                    if checked {
                                                        values.retain(|s| s != entry)
                                                    } else {
                                                        values.push(entry.to_owned())
                                                    }
                                                    row.value = values.join(", ");
                                                },
                                                cx,
                                            )
                                        });
                                    },
                                ));
                        }
                        menu
                    },
                ));
            }
            let row = div()
                .flex()
                .items_center()
                .gap(px(5.))
                .flex_wrap()
                .min_h(px(26.))
                .ml(px(4.))
                .pl(px(12.))
                .border_l_1()
                .border_color(c.line)
                .flex_none()
                .child(handle)
                .child(toggle("启用条件", item.enabled))
                .child(
                    div()
                        .w(px(if ENGLISH.get() { 166. } else { 112. }))
                        .child(fields),
                )
                .child(
                    div()
                        .w(px(if ENGLISH.get() { 184. } else { 132. }))
                        .child(operators),
                )
                .child(value)
                .child(toggle("区分大小写", item.sensitive))
                .child(toggle("深入", field.supports_deep() && item.deep))
                .child(combine)
                .child(remove);
            parent = parent.child(editor.target(row, key, false, c, w, cx));
        }
        parent
    }
}
#[cfg(test)]
mod tests {
    use super::{
        Condition, ConditionSet, Zone, area, destination, flatten, group, group_count, group_mut,
        keyboard_destination, pair, relocate,
    };

    fn rows(names: &[&str]) -> ConditionSet {
        ConditionSet {
            any: false,
            items: names
                .iter()
                .map(|name| Condition {
                    value: name.to_string(),
                    ..Default::default()
                })
                .collect(),
        }
    }
    fn keyboard(set: &mut ConditionSet, from: &[usize], key: &str) -> Option<Vec<usize>> {
        let to = keyboard_destination(set, from, key)?;
        relocate(set, from, to)
    }

    #[test]
    fn translated_choice_text_round_trips_without_translating_search_terms() {
        use super::{ENGLISH, Field, condition_text, condition_values, translated_choice};
        let mut item = Condition {
            field: Field::Highlight,
            values: Some(vec!["红色".into(), "绿色".into()]),
            ..Default::default()
        };
        assert_eq!(
            translated_choice(&item, "红色, 绿色", true).as_deref(),
            Some("Red, Green")
        );
        assert_eq!(
            translated_choice(&item, "Red, Green", false).as_deref(),
            Some("红色, 绿色")
        );
        assert_eq!(translated_choice(&item, "红色, 绿色, ", true), None);
        assert_eq!(translated_choice(&item, "红色, 绿色 ", true), None);
        ENGLISH.set(true);
        let text = condition_text(&item, true);
        let values = condition_values(item.field, &text);
        item.values = None;
        item.field = Field::All;
        item.value = "红色".into();
        let term = condition_text(&item, true);
        ENGLISH.set(false);
        assert_eq!(text, "Red, Green");
        assert_eq!(values, ["红色", "绿色"]);
        assert_eq!(term, "红色");
    }
    #[test]
    fn handle_moves_one_sibling_and_keeps_focus_on_the_moved_row() {
        let mut set = rows(&["a", "b", "c"]);
        assert_eq!(keyboard(&mut set, &[0], "up"), None);
        assert_eq!(keyboard(&mut set, &[2], "down"), None);
        assert_eq!(keyboard(&mut set, &[0], "down"), Some(vec![1]));
        assert_eq!(set, rows(&["b", "a", "c"]));
        assert_eq!(keyboard(&mut set, &[1], "up"), Some(vec![0]));
        assert_eq!(set, rows(&["a", "b", "c"]));
    }

    #[test]
    fn indent_requires_previous_group_and_outdent_follows_parent() {
        let mut set = rows(&["a", "b", "c", "d"]);
        assert_eq!(keyboard(&mut set, &[2], "right"), None);
        assert_eq!(keyboard(&mut set, &[2], "left"), None);
        pair(&mut set, 0);
        let original = set.clone();
        assert_eq!(keyboard(&mut set, &[1], "right"), Some(vec![0, 2]));
        assert_eq!(group(&set, &[0]), Some(&rows(&["a", "b", "c"])));
        assert_eq!(keyboard(&mut set, &[0, 2], "left"), Some(vec![1]));
        assert_eq!(set, original);
    }

    #[test]
    fn dropping_onto_a_later_group_corrects_its_position_after_removal() {
        let mut set = rows(&["a", "b", "c", "d"]);
        pair(&mut set, 1);
        let to = destination(&set, &[1], Zone::Inside).unwrap();
        assert_eq!(relocate(&mut set, &[0], to), Some(vec![0, 2]));
        assert_eq!(group(&set, &[0]), Some(&rows(&["b", "c", "a"])));
        let unchanged = set.clone();
        assert_eq!(relocate(&mut set, &[0], vec![0, 1]), None);
        assert_eq!(relocate(&mut set, &[1], vec![0, 4]), None);
        assert_eq!(set, unchanged);
    }

    #[test]
    fn group_header_accepts_middle_drops_and_root_always_appends() {
        assert!(area(true, false, 0.1) == Zone::Before);
        assert!(area(true, false, 0.25) == Zone::Inside);
        assert!(area(true, false, 0.75) == Zone::Inside);
        assert!(area(true, false, 0.8) == Zone::After);
        assert!(area(true, true, 0.) == Zone::Inside);
        assert!(area(false, false, 0.45) == Zone::Before);
        assert!(area(false, false, 0.5) == Zone::After);
    }

    #[test]
    fn only_adjacent_leaves_pair_and_only_a_sole_group_passes_its_mode_up() {
        let mut set = rows(&["a", "b"]);
        pair(&mut set, 0);
        group_mut(&mut set, &[0]).unwrap().any = true;
        let mut two = set.clone();
        two.items.insert(0, Condition::default());
        pair(&mut two, 0);
        assert_eq!(group_count(&two), 1);
        flatten(&mut two, 1);
        assert!(!two.any);
        flatten(&mut set, 0);
        assert!(set.any);
        assert_eq!(set.items, rows(&["a", "b"]).items);
    }
}
