use super::*;

const ZH: &str = include_str!("../../../../docs/mcp-prompts.zh-CN.md");
const EN: &str = include_str!("../../../../docs/mcp-prompts.md");
const CLIENT_DIRS: [(&str, &str, &str); 3] = [
    ("codex", "Codex", ".agents"),
    ("claude", "Claude Code", ".claude"),
    ("cursor", "Cursor", ".cursor"),
];

struct Prompt {
    title: &'static str,
    scope: &'static str,
    text: &'static str,
    expected: &'static str,
    follow_up: &'static str,
}

// The published guide is also the offline catalog. Each numbered section has five nonempty lines.
fn prompts(source: &'static str) -> Vec<Prompt> {
    source
        .split("\n### ")
        .skip(1)
        .map(|section| {
            let mut lines = section.lines().filter(|s| !s.trim().is_empty());
            let mut next = || lines.next().expect("incomplete MCP scenario");
            Prompt {
                title: next(),
                scope: next().split("**").nth(1).unwrap(),
                text: next().strip_prefix("> ").unwrap(),
                expected: next().split_once("** ").unwrap().1,
                follow_up: next().split_once("** ").unwrap().1,
            }
        })
        .collect()
}

struct Guide {
    scenario: usize,
    client: String,
    installing: bool,
    notice: String,
    error: String,
}

pub(super) fn button(client: &'static str) -> Button {
    btn("MCP 使用指南").on_click(move |_, w, cx| {
        let guide = cx.new(|_| Guide {
            scenario: 0,
            client: client.into(),
            installing: false,
            notice: String::new(),
            error: String::new(),
        });
        w.open_dialog(cx, move |dialog, w, cx| {
            crate::chrome::style_dialog(dialog, w, cx, false)
                .centered()
                .width(px(600.))
                .title(tr("MCP 使用指南"))
                .child(
                    div()
                        .id("mcp-guide")
                        .max_h(w.viewport_size().height * 0.65)
                        .overflow_y_scrollbar()
                        .child(guide.clone()),
                )
        });
    })
}

impl Guide {
    fn install(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((_, _, directory)) = CLIENT_DIRS.iter().find(|(id, _, _)| *id == self.client)
        else {
            return;
        };
        let Some(home) = std::env::home_dir() else {
            self.error = tr("无法定位用户主目录。").into();
            cx.notify();
            return;
        };
        let target = home.join(directory).join("skills").join("recho");
        let view = cx.weak_entity();
        confirm(
            "安装 Recho Skill",
            format!(
                "{}\n\n{}",
                tr(
                    "将内置 Skill 安装到下列目录，供本机当前用户使用。不会覆盖已有目录或写入访问令牌。"
                ),
                target.display()
            ),
            "安装",
            false,
            w,
            cx,
            move |w, cx| {
                let target = target.clone();
                let _ = view.update(cx, |s, cx| {
                    s.installing = true;
                    s.notice.clear();
                    s.error.clear();
                    cx.notify();
                    let task = cx.background_spawn(async move { super::skill::install(&target) });
                    cx.spawn_in(w, async move |view, cx| {
                        let result = task.await;
                        let _ = view.update_in(cx, |s, _, cx| {
                            s.installing = false;
                            match result {
                                Ok(()) => {
                                    s.notice =
                                        tr("Skill 已安装。请在客户端新建对话，必要时重启客户端。")
                                            .into()
                                }
                                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                                    s.error = tr("目标已存在，未覆盖。请检查现有 Skill。").into()
                                }
                                Err(e) => s.error = format!("{} {e}", tr("Skill 安装失败。")),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                });
            },
        );
    }
}

impl Render for Guide {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let catalog = prompts(if ENGLISH.get() { EN } else { ZH });
        let prompt = &catalog[self.scenario];
        let scenarios = catalog
            .iter()
            .enumerate()
            .map(|(i, p)| (i.to_string(), p.title.to_owned()))
            .collect();
        let selector = choice(
            "使用场景",
            &self.scenario.to_string(),
            scenarios,
            None,
            false,
            cx,
            |s, v, _, _| s.scenario = v.parse().unwrap_or_default(),
        );
        let copy_prompt = copy("copy-mcp-prompt", prompt.text.to_owned())
            .label(tr("复制提示词"))
            .accessibility_label(tr("复制提示词"))
            .primary();
        let client = choice(
            "Skill 安装目标",
            &self.client,
            CLIENT_DIRS
                .iter()
                .map(|(id, name, _)| (id.to_string(), name.to_string()))
                .collect(),
            160.,
            self.installing,
            cx,
            |s, v, _, _| {
                s.client = v.into();
                s.notice.clear();
                s.error.clear();
            },
        );
        let install = btn("安装 Recho Skill…")
            .disabled(self.installing || !CLIENT_DIRS.iter().any(|(id, _, _)| *id == self.client))
            .on_click(cx.listener(|s, _, w, cx| s.install(w, cx)));
        let skill = stack()
            .pt(px(12.))
            .border_t_1()
            .border_color(c.line)
            .child(label("可选的 Recho Skill"))
            .child(hint(
                "帮助助手选择工具和分析证据。安装后仍需连接 MCP，原有权限保持不变。",
                c,
            ))
            .child(row().child(tr("安装到")).child(client).child(install))
            .when(self.installing, |el| el.child(hint("正在处理…", c)))
            .when(!self.notice.is_empty(), |el| el.child(self.notice.clone()))
            .when(!self.error.is_empty(), |el| {
                el.child(div().text_color(c.bad).child(self.error.clone()))
            });
        stack()
            .text_size(ui_font())
            .child(hint(
                "选择场景，复制提示词并替换方括号中的内容，再发给已连接的助手。",
                c,
            ))
            .child(selector)
            .child(
                row()
                    .justify_between()
                    .child(format!("{}   {}", tr("最低工具范围"), prompt.scope))
                    .child(copy_prompt),
            )
            .child(
                div()
                    .p(px(12.))
                    .rounded(px(6.))
                    .bg(c.surface)
                    .child(prompt.text),
            )
            .child(format!("{}   {}", tr("预期结果"), prompt.expected))
            .child(format!("{}   {}", tr("继续追问"), prompt.follow_up))
            .child(hint(
                "只读令牌限于 test-sessions。minimal 可发请求和创建规则，all 可修改已有规则。",
                c,
            ))
            .child(skill)
    }
}

#[cfg(test)]
mod tests {
    use super::{EN, ZH, prompts};

    #[test]
    fn both_guides_copy_only_the_corresponding_prompt() {
        let zh = prompts(ZH);
        let en = prompts(EN);
        assert_eq!(zh.len(), 24);
        assert_eq!(en.len(), zh.len());
        for (left, right) in zh.iter().zip(&en) {
            assert_eq!(
                left.title.split_whitespace().next(),
                right.title.split_whitespace().next()
            );
            for p in [left, right] {
                assert!(p.scope.contains(" · "));
                assert!(!p.text.is_empty() && !p.text.starts_with('>'));
                assert!(!p.expected.is_empty() && !p.follow_up.is_empty());
            }
        }
        assert!(zh[23].text.contains("{{runId}}"));
    }
}
