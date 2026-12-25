use super::*;
use regex::Regex;
use std::ops::Range;

const OPS: &[&str] = &[
    "reqBody",
    "resBody",
    "file",
    "statusCode",
    "host",
    "reqHeaders",
    "urlParams",
    "method",
    "reqReplace",
    "reqMerge",
    "reqEdits",
    "headerReplace",
    "delete",
    "resHeaders",
    "replaceStatus",
    "resReplace",
    "resMerge",
    "resEdits",
    "reqScript",
    "resScript",
    "afterReqScript",
    "afterResScript",
    "breakpoint",
    "reqDelay",
    "resDelay",
    "includeFilter",
    "excludeFilter",
    "lineProps",
];

pub(super) struct Completion {
    range: Range<usize>,
    choices: Vec<String>,
    index: usize,
    caret: usize,
    scroll: ScrollHandle,
}

fn resource_choices(values: &[Value], op: &str, prefix: &str) -> Vec<String> {
    let script = op.ends_with("Script");
    let mut folder = String::new();
    let mut names = vec![];
    let mut qualified_counts = BTreeMap::new();
    let mut absolute_counts = BTreeMap::new();
    for value in values {
        let group = text(&value["group"]);
        let path = group.replace('/', ".");
        if !group.is_empty() {
            let mut parent = String::new();
            for part in group.to_lowercase().split('/') {
                parent.push_str(part);
                parent.push('.');
                if !prefix.starts_with(&parent) {
                    break;
                }
                if folder.len() < parent.len() {
                    folder = parent.clone();
                }
            }
        }
        if matches!(text(&value["kind"]), "python" | "javascript") != script {
            continue;
        }
        let name = text(&value["name"]);
        let (qualified, absolute) = if group.is_empty() {
            (name.to_string(), format!("/{name}"))
        } else {
            (format!("{path}.{name}"), format!("/{group}/{name}"))
        };
        *qualified_counts.entry(qualified.clone()).or_insert(0) += 1;
        *absolute_counts.entry(absolute.clone()).or_insert(0) += 1;
        names.push((path, qualified, absolute));
    }
    names
        .into_iter()
        .filter_map(|(path, qualified, absolute)| {
            let search_absolute = prefix.starts_with('/');
            let candidate = if search_absolute {
                &absolute
            } else {
                &qualified
            };
            if !candidate.to_lowercase().starts_with(prefix)
                || !folder.is_empty() && !format!("{}.", path.to_lowercase()).starts_with(&folder)
            {
                return None;
            }
            let ambiguous = qualified_counts[&qualified] > 1;
            let use_absolute =
                search_absolute || qualified.starts_with('/') || !path.is_empty() && ambiguous;
            if absolute_counts[&absolute] > 1 && (use_absolute || path.is_empty() && ambiguous) {
                return None;
            }
            let name = if use_absolute { absolute } else { qualified };
            if name.contains(['{', '}', '\r', '\n']) {
                return None;
            }
            Some(format!("{{{name}}}"))
        })
        .collect()
}

fn choices(source: &str, caret: usize, values: &[Value]) -> Option<(Range<usize>, Vec<String>)> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.*\s)([A-Za-z]+)(?:://\{([^{}]*))?$").unwrap());
    static RESOURCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"://\{[^{}]*\}").unwrap());
    let before = source.get(..caret)?;
    let (prior, line) = before.rsplit_once('\n').unwrap_or(("", before));
    let m = TOKEN.captures(line)?;
    const FENCE: &str = "\x60\x60\x60";
    if m[1].trim().is_empty()
        || line.trim_start().starts_with(FENCE)
        || RESOURCE
            .replace_all(&m[1], "://{}")
            .split_whitespace()
            .any(|s| s.starts_with('#'))
    {
        return None;
    }
    let mut embedded = false;
    for row in prior.lines() {
        if if embedded {
            row.trim() == FENCE
        } else {
            row.trim_start().starts_with(FENCE)
        } {
            embedded = !embedded;
        }
    }
    if embedded {
        return None;
    }
    let rest = &source[caret..];
    let op = &m[2];
    let (range, results) = if let Some(prefix) = m.get(3) {
        if !OPS.contains(&op) || matches!(op, "includeFilter" | "excludeFilter" | "lineProps") {
            return None;
        }
        let suffix = rest
            .split_once('}')
            .filter(|(s, after)| {
                !s.contains(['{', '\r', '\n'])
                    && (after.is_empty() || after.starts_with(char::is_whitespace))
            })
            .map_or(0, |(s, _)| s.len() + 1);
        (
            caret - prefix.as_str().len() - 1..caret + suffix,
            resource_choices(values, op, &prefix.as_str().to_lowercase()),
        )
    } else {
        let suffix = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        if !rest[suffix..].is_empty() && !rest[suffix..].starts_with(char::is_whitespace) {
            return None;
        }
        let prefix = op.to_ascii_lowercase();
        (
            caret - op.len()..caret + suffix,
            OPS.iter()
                .filter(|name| name.to_ascii_lowercase().starts_with(&prefix))
                .map(|name| format!("{name}://"))
                .collect(),
        )
    };
    (!results.is_empty()).then_some((range, results))
}

impl Rules {
    pub(super) fn complete(&mut self, cx: &mut Context<Self>) {
        self.completion = None;
        let Some(doc) = self
            .docs
            .iter()
            .find(|doc| doc.key == self.active && doc.part == "files" && !doc.legacy())
        else {
            return;
        };
        let state = doc.body.read(cx);
        if !state.selected_range().is_empty() || state.is_composing() {
            return;
        }
        let caret = state.cursor();
        if let Some((range, choices)) = choices(&state.value(), caret, self.stored("values")) {
            self.completion = Some(Completion {
                range,
                choices,
                index: 0,
                caret,
                scroll: ScrollHandle::new(),
            });
        }
        cx.notify();
    }

    fn accept_completion(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.take() else {
            return;
        };
        let Some(choice) = menu.choices.get(index) else {
            return;
        };
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return;
        };
        doc.body.update(cx, |state, cx| {
            if state.cursor() != menu.caret
                || state.is_composing()
                || state.value().get(menu.range.clone()).is_none()
            {
                return;
            }
            state.focus(w, cx);
            state.set_selected_range(menu.range, cx);
            state.insert(choice.clone(), w, cx);
        });
        cx.notify();
    }

    pub(super) fn completion_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.completion.as_mut() else {
            return false;
        };
        let mods = e.keystroke.modifiers;
        if mods.control || mods.platform || mods.alt {
            return false;
        }
        let len = menu.choices.len();
        let index = menu.index;
        match e.keystroke.key.as_str() {
            "up" | "down" => {
                let step = if e.keystroke.key == "up" { len - 1 } else { 1 };
                menu.index = (index + step) % len;
                menu.scroll.scroll_to_item(menu.index);
            }
            "enter" => self.accept_completion(index, w, cx),
            "tab" if !mods.shift => self.accept_completion(index, w, cx),
            "escape" => self.completion = None,
            "left" | "right" | "home" | "end" | "pageup" | "pagedown" => {
                self.completion = None;
                cx.notify();
                return false;
            }
            _ => return false,
        }
        cx.stop_propagation();
        cx.notify();
        true
    }
    pub(super) fn completion_view(
        &self,
        editor: &Entity<EditorState>,
        c: Colors,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.completion.as_ref()?;
        let (bounds, _) = editor.read(cx).cursor_layout()?;
        let mut menu = div()
            .id("rule-completion")
            .bg(c.surface)
            .border_1()
            .border_color(c.line)
            .rounded(px(8.))
            .shadow_md()
            .w(px(300.))
            .p(px(4.))
            .max_h(px(208.))
            .overflow_y_scroll()
            .track_scroll(&popup.scroll);
        for (i, choice) in popup.choices.iter().enumerate() {
            menu = menu.child(
                div()
                    .id(("suggest", i))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .cursor_pointer()
                    .when(i == popup.index, |el| el.bg(c.selected))
                    .hover(move |d| d.bg(c.chrome))
                    .child(div().truncate().child(choice.clone()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |r, _, w, cx| {
                            cx.stop_propagation();
                            w.prevent_default();
                            r.accept_completion(i, w, cx);
                        }),
                    ),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(bounds.bottom_left())
                    .snap_to_window_with_margin(px(4.))
                    .child(menu),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::{choices, json};
    #[test]
    fn operation_and_resource_completion_are_context_sensitive() {
        for line in [
            "req",
            "* # comment req",
            "@test\n\x60\x60\x60js\n* req",
            "* includeFilter://{x",
            "* reqHeaders://x",
        ] {
            assert!(choices(line, line.len(), &[]).is_none(), "{line}");
        }
        let (range, ops) = choices("中文 reqBod", 10, &[]).unwrap();
        assert_eq!(range, 7..13);
        assert!(ops.contains(&"reqBody://".into()));
        let values = [
            json!({"name":"item","group":"test","kind":"python"}),
            json!({"name":"item","group":"test","kind":"json"}),
        ];
        let line = "* reqScript://{test.i}";
        let (span, suggestions) = choices(line, line.len() - 1, &values).unwrap();
        assert_eq!(&line[span], "{test.i}");
        assert_eq!(suggestions, ["{test.item}"]);
        let line = "* resBody://{/test/";
        assert_eq!(
            choices(line, line.len(), &values).unwrap().1,
            ["{/test/item}"]
        );
    }
}
