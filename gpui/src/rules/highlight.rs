use super::*;
use gpui_kit::component::input::{
    LineDecoration, LineDecorationProvider, TextDecoration, TextDecorationCollection,
};
use regex::Regex;
use std::{ops::Range, rc::Rc};

pub(super) fn syntax(value: &str, language: &str, c: Colors) -> Vec<TextDecoration> {
    static RULES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)(?P<comment>^\s*#[^\n]*|[ \t]#[^\n]*)|(?P<keyword>\b(?:req\w+|res\w+|after\w+|includeFilter|excludeFilter|lineProps|breakpoint|host|method|delete|headerReplace|statusCode|file|urlParams)://)|(?P<string>\{[^{}\n]+\})").unwrap()
    });
    static JSON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?P<string>"(?:[^"\\]|\\.)*")|(?P<keyword>\b(?:true|false|null)\b)|(?P<number>-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b)"#).unwrap()
    });
    static CODE_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)(?P<comment>\#[^\n]*|//[^\n]*)|(?P<string>"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*')|(?P<keyword>\b(?:async|await|def|class|function|import|from|as|export|const|let|var|return|if|else|elif|for|while|in|is|of|and|or|not|break|continue|try|catch|except|throw|raise|delete|new|true|false|null|True|False|None)\b)|(?P<number>\b\d+(?:\.\d+)?\b)"#).unwrap()
    });
    let regex = match language {
        "rules" => &*RULES,
        "json" => &*JSON,
        "python" | "javascript" => &*CODE_TOKENS,
        _ => return vec![],
    };
    regex
        .captures_iter(value)
        .map(|cap| {
            let span = cap.get(0).unwrap().range();
            let keyword = cap.name("keyword").is_some();
            let color = if keyword {
                c.key
            } else if cap.name("comment").is_some() {
                c.muted
            } else if cap.name("string").is_some() {
                c.ok
            } else {
                c.bad
            };
            TextDecoration::new(
                span,
                HighlightStyle {
                    color: Some(color),
                    font_weight: keyword.then_some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            )
        })
        .collect()
}

pub(super) fn decorate(
    editor: &Entity<EditorState>,
    language: &str,
    c: Colors,
    cx: &mut Context<Rules>,
) -> TextDecorationCollection {
    editor.update(cx, |e, cx| {
        e.create_decorations_collection(syntax(&e.value(), language, c), cx)
    })
}

struct ChangedLines {
    rows: BTreeSet<usize>,
    color: Hsla,
}
impl LineDecorationProvider for ChangedLines {
    fn line_decorations(&self, range: Range<usize>, _: &App) -> Vec<LineDecoration> {
        self.rows
            .range(range)
            .map(|&row| LineDecoration::new(row).with_background(self.color))
            .collect()
    }
}

fn changed_lines(diff: &str) -> [BTreeSet<usize>; 2] {
    let mut rows = [BTreeSet::new(), BTreeSet::new()];
    let (mut i, mut j) = (0, 0);
    for line in diff.lines() {
        if line.starts_with("- ") {
            rows[0].insert(i);
            i += 1;
        } else if line.starts_with("+ ") {
            rows[1].insert(j);
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    rows
}

pub(super) struct Comparison {
    pub version: Value,
    pub before: Entity<EditorState>,
    pending: Option<u64>,
    debounce: Option<Task<()>>,
}

impl Rules {
    pub(super) fn compare_edits(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return;
        };
        let version = self.stored_entry(doc.part, &doc.key).clone();
        let before = source(text(&version["text"]), text(&version["kind"]), w, cx);
        decorate(&before, doc.language(), Colors::new(w), cx);
        self.compare = Some(Comparison {
            version,
            before,
            pending: None,
            debounce: None,
        });
        self.send_diff();
    }

    pub(super) fn schedule_diff(&mut self, cx: &mut Context<Self>) {
        let Some(diff) = self.compare.as_mut() else {
            return;
        };
        diff.pending = None;
        diff.debounce = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let _ = view.update(cx, |r, _| r.send_diff());
        }));
    }

    fn send_diff(&mut self) {
        let Some(diff) = self.compare.as_mut() else {
            return;
        };
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return;
        };
        let id = self.client.id();
        diff.pending = Some(id);
        self.client.send(json!({"type":"rule_workspace","request":id,"action":{"type":"compare_text","before":text(&diff.version["text"]),"after":text(&doc.entry["text"])}}));
    }

    pub(super) fn receive_diff(&mut self, msg: &Value, w: &Window, cx: &mut Context<Self>) -> bool {
        let Some(diff) = self.compare.as_mut() else {
            return false;
        };
        if diff.pending.is_none_or(|id| msg["request"] != id) {
            return false;
        }
        diff.pending = None;
        let Some(doc) = self.docs.iter().find(|doc| doc.key == self.active) else {
            return true;
        };
        let c = Colors::new(w);
        let [minus, plus] = changed_lines(text(&msg["data"]));
        if msg["data"].is_null() {
            self.notice = msg["error"]
                .as_str()
                .unwrap_or(tr("内容过长，无法标记差异行"))
                .to_owned();
        }
        let before = diff.before.clone();
        let after = doc.body.clone();
        self.clear_diff_colors(cx);
        for (editor, rows, color) in [(before, minus, c.bad), (after, plus, c.ok)] {
            let layer = editor.update(cx, |e, cx| {
                e.create_line_decorations_collection(
                    Rc::new(ChangedLines {
                        rows,
                        color: color.opacity(0.16),
                    }),
                    cx,
                )
            });
            self.diff_colors.push(layer);
        }
        cx.notify();
        true
    }
    pub(super) fn clear_diff_colors(&mut self, cx: &mut Context<Self>) {
        for layer in self.diff_colors.drain(..) {
            layer.dispose(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::changed_lines;
    #[test]
    fn token_ranges_are_aligned_to_utf8() {
        let color = gpui_kit::transparent_black();
        let palette = super::Colors {
            surface: color,
            text: color,
            side: color,
            chrome: color,
            line: color,
            muted: color,
            focus: color,
            selected: color,
            hover: color,
            key: color,
            ok: color,
            bad: color,
        };
        for (language, source) in [
            ("rules", "* reqBody://{正文}"),
            ("python", "def onRequest(context, request): # 说明"),
            ("javascript", "const x = 2;"),
            ("json", r#"{"名称":"Recho"}"#),
        ] {
            let marks = super::syntax(source, language, palette);
            assert!(marks.len() >= 2);
            assert!(
                marks
                    .iter()
                    .all(|mark| source.get(mark.range.clone()).is_some())
            );
        }
    }
    #[test]
    fn compare_text_tracks_different_left_and_right_line_numbers() {
        let [left, right] = changed_lines("  x\n- old\n- removed\n+ new\n  same\n+ appended\n");
        assert_eq!(left.into_iter().collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(right.into_iter().collect::<Vec<_>>(), vec![1, 3]);
    }
}
