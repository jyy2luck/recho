use super::{CODE, Colors, column, strip, tab, tr};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        input::{Editor, EditorState, Input, InputEvent, InputState},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Default)]
enum View {
    #[default]
    Auto,
    Raw,
    Json,
    Tree,
}

#[derive(Default)]
pub struct Inspector {
    pub response: bool,
    pub url: String,
    pub headers: String,
    pub body: String,
    pub notice: String,
    view: View,
    valid_json: bool,
    header: Option<Entity<EditorState>>,
    editor: Option<Entity<EditorState>>,
    lines: Vec<Line>,
    visible: Vec<usize>,
    collapsed: HashSet<usize>,
    scroll: UniformListScrollHandle,
    find: Option<Entity<InputState>>,
    matches: Vec<usize>,
    current: usize,
}

impl Inspector {
    pub fn load(&mut self, headers: String, bytes: Vec<u8>, notice: String) {
        self.headers = headers;
        self.notice = notice;
        self.header = None;
        self.body = String::from_utf8(bytes).unwrap_or_else(|_| tr("二进制正文").into());
        // The engine already pages large bodies. Validate without a second copy of the JSON tree.
        self.valid_json = serde_json::from_str::<&serde_json::value::RawValue>(&self.body).is_ok();
        self.reset_body();
    }
    fn reset_body(&mut self) {
        self.scroll = UniformListScrollHandle::new();
        self.collapsed.clear();
        self.editor = None;
        self.lines = vec![];
        self.visible = vec![];
        self.find = None;
        self.matches = vec![];
        self.current = 0;
    }
    fn active(&self) -> View {
        if !self.valid_json {
            return View::Raw;
        }
        match self.view {
            View::Auto if self.response && self.body.len() <= 1024 * 1024 => View::Json,
            View::Auto => View::Raw,
            v => v,
        }
    }
    fn tree_match(&mut self, step: isize, cx: &mut Context<Self>) {
        if !self.matches.is_empty() {
            self.current =
                (self.current as isize + step).rem_euclid(self.matches.len() as isize) as usize;
            let target = self.matches[self.current];
            if self.visible.binary_search(&target).is_err() {
                let mut depth = self.lines[target].depth;
                for i in (0..target).rev() {
                    if depth == 0 {
                        break;
                    }
                    if self.lines[i].depth < depth {
                        self.collapsed.remove(&i);
                        depth -= 1;
                    }
                }
                self.visible = visible_lines(&self.lines, &self.collapsed);
            }
            if let Ok(pos) = self.visible.binary_search(&target) {
                self.scroll.scroll_to_item(pos, ScrollStrategy::Center);
            }
        }
        cx.notify();
    }
    fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.active() != View::Tree {
            if let Some(editor) = &self.editor {
                editor.update(cx, |e, cx| {
                    e.focus(w, cx);
                    e.open_search(false, cx);
                });
            }
            return;
        }
        let input = self.find.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索正文")));
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_lowercase();
                    this.matches.clear();
                    if !query.is_empty() {
                        for (i, line) in this.lines.iter().enumerate() {
                            if line.text(&this.body).to_lowercase().contains(&query) {
                                this.matches.push(i);
                            }
                        }
                    }
                    this.current = 0;
                    this.tree_match(0, cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    this.tree_match(if *shift { -1 } else { 1 }, cx)
                }
                _ => {}
            })
            .detach();
            input
        });
        input.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx);
        });
        cx.notify();
    }
    fn tree_row(&self, pos: usize, c: Colors, cx: &Context<Self>) -> Stateful<Div> {
        let i = self.visible[pos];
        let line = &self.lines[i];
        let branch = line.open != 0;
        let key = self.matches.get(self.current) == Some(&i);
        let value = line.text(&self.body);
        let summary = if branch {
            if line.open == b'[' { "[…]" } else { "{…}" }
        } else {
            ""
        };
        div()
            .id(("json-line", i))
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(12. + 16. * line.depth as f32))
            .when(key, |el| el.bg(c.selected))
            .when(!key, |el| el.hover(move |s| s.bg(c.chrome)))
            .child(div().w(px(14.)).text_color(c.muted).child(if !branch {
                ""
            } else if self.collapsed.contains(&i) {
                "▸"
            } else {
                "▾"
            }))
            .when(branch, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !s.collapsed.remove(&i) {
                            s.collapsed.insert(i);
                        }
                        s.visible = visible_lines(&s.lines, &s.collapsed);
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(if branch { c.key } else { c.text })
                    .child(if branch {
                        format!("{}{summary}", &value[..value.len() - 1])
                    } else {
                        value.to_string()
                    }),
            )
            .child(
                Button::new(("copy-node", i))
                    .xsmall()
                    .ghost()
                    .tooltip(tr("复制"))
                    .accessibility_label(tr("复制"))
                    .child(super::glyph("\u{e14d}"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(line) = s.lines.get(i) {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                s.body[line.value as usize..line.end as usize].to_owned(),
                            ));
                        }
                    })),
            )
    }
}

// Keep byte ranges into the validated source to preserve duplicate keys and exact numeric tokens.
struct Line {
    start: u32,
    value: u32,
    end: u32,
    open: u8,
    depth: u16,
}
impl Line {
    fn text<'a>(&self, source: &'a str) -> &'a str {
        let end = if self.open == 0 {
            self.end
        } else {
            self.value + 1
        };
        &source[self.start as usize..end as usize]
    }
}
fn tree(source: &str) -> Vec<Line> {
    let mut lines = Vec::<Line>::new();
    let mut parents = Vec::<usize>::new();
    let mut key = None;
    let mut i = 0;
    let bytes = source.as_bytes();
    while i < bytes.len() {
        let start = i;
        let token = bytes[i];
        i += 1;
        match token {
            b',' | b':' | b'\n' | b'\r' | b'\t' | b' ' => continue,
            b'}' | b']' => {
                if let Some(n) = parents.pop() {
                    lines[n].end = i as u32;
                }
                continue;
            }
            b'"' => {
                while i < bytes.len() {
                    let c = bytes[i];
                    i += 1;
                    if c == b'"' {
                        break;
                    }
                    if c == b'\\' {
                        i += 1;
                    }
                }
                if source[i..].trim_start().starts_with(':') {
                    key = Some(start);
                    continue;
                }
            }
            b'{' | b'[' => {}
            _ => {
                while i < bytes.len()
                    && !matches!(bytes[i], b',' | b'}' | b']' | b'\r' | b'\n' | b'\t' | b' ')
                {
                    i += 1;
                }
            }
        }
        let branch = matches!(token, b'{' | b'[');
        lines.push(Line {
            start: key.take().unwrap_or(start) as u32,
            value: start as u32,
            end: i as u32,
            open: if branch { token } else { 0 },
            depth: parents.len() as u16,
        });
        if branch {
            parents.push(lines.len() - 1);
        }
    }
    lines
}
fn visible_lines(lines: &[Line], closed: &HashSet<usize>) -> Vec<usize> {
    let mut hidden = u16::MAX;
    let mut visible = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.depth >= hidden {
            continue;
        }
        visible.push(i);
        hidden = if closed.contains(&i) {
            line.depth + 1
        } else {
            u16::MAX
        };
    }
    visible
}

impl Render for Inspector {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        if self.url.is_empty() {
            return column()
                .items_center()
                .justify_center()
                .text_color(c.muted)
                .child(tr("选择一条请求查看详情"))
                .into_any_element();
        }
        let active = self.active();
        let mut panel = column()
            .id("inspect-panel")
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let k = &e.keystroke;
                if k.key == "f" && (k.modifiers.control || k.modifiers.platform) {
                    s.find(w, cx);
                    cx.stop_propagation();
                } else if k.key == "escape" && s.find.is_some() {
                    s.find = None;
                    s.matches.clear();
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .px(px(12.))
                    .h(px(32.))
                    .bg(c.side)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.url.clone()),
                    )
                    .child(
                        Button::new("copy-url")
                            .small()
                            .ghost()
                            .child(super::glyph("\u{e14d}"))
                            .accessibility_label(tr("复制 URL"))
                            .tooltip(tr("复制 URL"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(s.url.clone()))
                            })),
                    ),
            );
        if !self.headers.is_empty() {
            let header = self.header.get_or_insert_with(|| {
                cx.new(|cx| {
                    EditorState::new(w, cx)
                        .line_number(false)
                        .soft_wrap(true)
                        .default_value(self.headers.clone())
                })
            });
            let h = (self.headers.lines().count() as f32 * 20. + 16.).clamp(44., 144.);
            panel = panel.child(
                div()
                    .h(px(h))
                    .min_h(px(36.))
                    .flex_shrink(1.)
                    .font_family(CODE)
                    .child(
                        Editor::new(header)
                            .readonly(true)
                            .bordered(false)
                            .h(relative(1.)),
                    ),
            );
        }
        let mut bar = strip(c)
            .px(px(8.))
            .gap(px(4.))
            .h(px(36.))
            .border_t_1()
            .child(div().flex_1().truncate().child(tr(if self.response {
                "响应体"
            } else {
                "请求体"
            })));
        let options = if self.response {
            [
                (View::Json, "JSON"),
                (View::Tree, "Tree"),
                (View::Raw, "Raw"),
            ]
        } else {
            [
                (View::Raw, "Raw"),
                (View::Json, "JSON"),
                (View::Tree, "Tree"),
            ]
        };
        for (view, title) in options {
            if view == View::Raw || self.valid_json {
                bar = bar.child(tab(title, active == view, c).on_click(cx.listener(
                    move |s, _, _, cx| {
                        if s.active() != view {
                            s.reset_body();
                            s.view = view;
                            cx.notify();
                        }
                    },
                )));
            }
        }
        if !self.body.is_empty() {
            bar = bar.child(
                Button::new("find-body")
                    .small()
                    .ghost()
                    .child(super::glyph("\u{e8b6}"))
                    .tooltip(tr("搜索正文"))
                    .accessibility_label(tr("搜索正文"))
                    .on_click(cx.listener(|s, _, w, cx| s.find(w, cx))),
            );
        }
        panel = panel.child(bar);
        if !self.notice.is_empty() {
            panel = panel.child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .text_color(c.bad)
                    .child(self.notice.clone()),
            );
        }
        if self.body.is_empty() {
            return panel
                .child(div().p(px(12.)).text_color(c.muted).child(tr("无正文")))
                .into_any_element();
        }
        if active != View::Tree {
            let editor = self.editor.get_or_insert_with(|| {
                let value = if active == View::Json {
                    super::rules::format_json(&self.body, true)
                        .unwrap_or_else(|_| self.body.clone())
                } else {
                    self.body.clone()
                };
                cx.new(|cx| {
                    EditorState::new(w, cx)
                        .line_number(true)
                        .soft_wrap(active == View::Json)
                        .default_value(value)
                })
            });
            return panel
                .child(
                    div().font_family(CODE).flex_1().min_h_0().child(
                        Editor::new(editor)
                            .readonly(true)
                            .bordered(false)
                            .h(relative(1.)),
                    ),
                )
                .into_any_element();
        }
        if self.lines.is_empty() {
            self.lines = tree(&self.body);
            self.visible = visible_lines(&self.lines, &self.collapsed);
        }
        if let Some(find) = &self.find {
            let count = if self.matches.is_empty() {
                tr("无匹配").to_owned()
            } else {
                format!("{} / {}", self.current + 1, self.matches.len())
            };
            panel = panel.child(
                strip(c)
                    .child(div().flex_1().child(Input::new(find)))
                    .child(count)
                    .children([(-1, "上一处"), (1, "下一处")].map(|(step, label)| {
                        Button::new(label)
                            .small()
                            .label(tr(label))
                            .on_click(cx.listener(move |s, _, _, cx| s.tree_match(step, cx)))
                    }))
                    .child(
                        Button::new("hide-find")
                            .small()
                            .ghost()
                            .label("×")
                            .tooltip(tr("关闭"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.find = None;
                                s.matches.clear();
                                cx.notify();
                            })),
                    ),
            );
        }
        let list = uniform_list(
            "json-tree",
            self.visible.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range.map(|pos| s.tree_row(pos, c, cx)).collect()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        panel
            .child(
                div()
                    .id("tree-body")
                    .focusable()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .font_family(CODE)
                    .child(list)
                    .vertical_scrollbar(&self.scroll),
            )
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::{HashSet, Inspector, View, tree, visible_lines};
    #[test]
    fn folding_preserves_siblings_and_source() {
        let root = r#"{"a":[1, 2],"a":"x\"y","c":123456789012345678902}"#;
        let lines = tree(root);
        assert_eq!(lines.len(), 6);
        assert_eq!(visible_lines(&lines, &HashSet::from([1])), vec![0, 1, 4, 5]);
        assert_eq!(visible_lines(&lines, &HashSet::from([0])), vec![0]);
        assert_eq!(
            &root[lines[1].value as usize..lines[1].end as usize],
            "[1, 2]"
        );
        assert_eq!(lines[5].text(root), r#""c":123456789012345678902"#);
    }
    #[test]
    fn body_keeps_engine_page_even_when_larger_than_half_a_megabyte() {
        let mut inspector = Inspector::default();
        let text = "文".repeat(300_000);
        inspector.load(String::new(), text.clone().into_bytes(), String::new());
        assert_eq!(inspector.body, text);
        assert!(inspector.active() == View::Raw);
        assert!(inspector.notice.is_empty());
    }
}
