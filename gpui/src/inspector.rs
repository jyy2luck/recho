use super::{Colors, column, strip, tab};
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Default)]
pub struct Inspector {
    pub response: bool,
    pub url: String,
    pub headers: String,
    pub body: String,
    pub notice: String,
    lines: Vec<Line>,
    raw: bool,
    collapsed: HashSet<usize>,
    scroll: UniformListScrollHandle,
}

impl Inspector {
    pub fn load(&mut self, headers: String, bytes: Vec<u8>, notice: String) {
        self.headers = headers;
        self.notice = notice;
        self.collapsed.clear();
        self.scroll = UniformListScrollHandle::new();
        self.lines.clear();
        // shortcut: limit the inspector's decoded preview until it can stream large bodies.
        const LIMIT: usize = 512 * 1024;
        self.body = if bytes.len() > LIMIT {
            self.notice = format!(
                "仅预览前 512 KiB，共 {} 字节。 {}",
                bytes.len(),
                self.notice
            );
            String::from_utf8_lossy(&bytes[..LIMIT]).into_owned()
        } else if let Ok(text) = String::from_utf8(bytes) {
            if let Ok(json) = serde_json::from_str(&text) {
                tree(&json, "JSON".into(), 0, &mut self.lines);
            }
            text
        } else {
            "二进制正文".into()
        };
    }
}

struct Line {
    depth: usize,
    label: String,
    value: String,
    branch: bool,
}

fn tree(value: &Value, key: String, depth: usize, lines: &mut Vec<Line>) {
    let summary = match value {
        Value::Array(items) => format!("[{}]", items.len()),
        Value::Object(map) => format!("{{{}}}", map.len()),
        _ => value.to_string(),
    };
    let branch = value.is_object() || value.is_array();
    lines.push(Line {
        depth,
        label: key,
        value: summary,
        branch,
    });
    match value {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                tree(item, format!("[{i}]"), depth + 1, lines);
            }
        }
        Value::Object(map) => {
            for (k, item) in map {
                tree(item, k.clone(), depth + 1, lines);
            }
        }
        _ => {}
    }
}

fn visible_lines(lines: &[Line], closed: &HashSet<usize>) -> Vec<usize> {
    let mut hidden = usize::MAX;
    let mut visible = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.depth >= hidden {
            continue;
        }
        visible.push(index);
        hidden = if closed.contains(&index) {
            line.depth + 1
        } else {
            usize::MAX
        };
    }
    visible
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Colors::new(window);
        if self.url.is_empty() {
            return column()
                .items_center()
                .justify_center()
                .text_color(colors.muted)
                .child("选择一条请求查看详情");
        }
        let as_tree = !self.lines.is_empty() && !self.raw;
        let visible = if as_tree {
            visible_lines(&self.lines, &self.collapsed)
        } else {
            vec![]
        };
        let list = uniform_list(
            "body",
            visible.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let index = visible[index];
                        let line = &this.lines[index];
                        let branch = line.branch.then_some(index);
                        div()
                            .id(("line", index))
                            .flex()
                            .items_center()
                            .h(px(24.))
                            .pl(px(12. + line.depth as f32 * 16.))
                            .when(as_tree, |el| {
                                el.child(div().w(px(16.)).text_color(colors.muted).child(
                                    match branch {
                                        Some(k) if this.collapsed.contains(&k) => "▸",
                                        Some(_) => "▾",
                                        None => "",
                                    },
                                ))
                            })
                            .when_some(branch, |el, k| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(colors.chrome))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.collapsed.remove(&k) {
                                            this.collapsed.insert(k);
                                        }
                                        cx.notify();
                                    }))
                            })
                            .when(as_tree, |el| {
                                el.child(
                                    div()
                                        .text_color(colors.key)
                                        .child(format!("{}: ", line.label)),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .when(line.value.starts_with('"'), |el| {
                                        el.text_color(colors.ok)
                                    })
                                    .child(line.value.clone()),
                            )
                    })
                    .collect()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        column()
            .child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(8.))
                    .bg(colors.side)
                    .border_b_1()
                    .border_color(colors.line)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(self.url.clone()),
                    ),
            )
            .child(
                div()
                    .max_h(px(160.))
                    .flex_shrink(1.)
                    .id("headers")
                    .overflow_y_scroll()
                    .px(px(12.))
                    .py(px(8.))
                    .font_family(super::CODE)
                    .line_height(px(20.))
                    .child(self.headers.clone()),
            )
            .child(
                strip(colors)
                    .border_t_1()
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(
                        if self.response {
                            "响应体"
                        } else {
                            "请求体"
                        },
                    ))
                    .when(!self.lines.is_empty(), |el| {
                        el.children([(false, "JSON"), (true, "原文")].map(|(raw, label)| {
                            tab(label, self.raw == raw, colors).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.raw = raw;
                                    this.scroll = UniformListScrollHandle::new();
                                    cx.notify();
                                },
                            ))
                        }))
                    })
                    .when(!self.body.is_empty(), |el| {
                        el.child(Button::new("copy").small().ghost().label("复制").on_click(
                            cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(this.body.clone()))
                            }),
                        ))
                    }),
            )
            .when(!self.notice.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .text_color(colors.bad)
                        .child(self.notice.clone()),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .font_family(super::CODE)
                    .when(self.body.is_empty(), |el| {
                        el.child(div().p(px(12.)).text_color(colors.muted).child("无正文"))
                    })
                    .when(as_tree, |el| {
                        el.child(list).vertical_scrollbar(&self.scroll)
                    })
                    .when(!as_tree && !self.body.is_empty(), |el| {
                        el.child(
                            div()
                                .id("raw")
                                .size_full()
                                .overflow_scroll()
                                .p(px(12.))
                                .line_height(px(20.))
                                .child(self.body.clone()),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{HashSet, tree, visible_lines};
    #[test]
    fn folding_preserves_siblings() {
        let root = serde_json::json!({"a":[1,2],"b":true});
        let mut lines = Vec::new();
        tree(&root, String::new(), 0, &mut lines);
        assert_eq!(lines.len(), 5);
        assert_eq!(visible_lines(&lines, &HashSet::from([1])), vec![0, 1, 4]);
        assert_eq!(visible_lines(&lines, &HashSet::from([0])), vec![0]);
    }
}
