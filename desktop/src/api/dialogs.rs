use super::*;
use crate::settings::{btn, choice};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    WindowExt,
    dialog::DialogId,
    input::{EditorState, TextDecorationCollection},
};

pub(super) struct Code {
    api: WeakEntity<Api>,
    draft: Value,
    formats: Vec<(String, String)>,
    format: String,
    editor: Entity<EditorState>,
    syntax: TextDecorationCollection,
    wrap: bool,
    generation: Option<u64>,
    busy: bool,
    message: String,
}

impl Code {
    fn generate(&mut self, format: &str, cx: &mut Context<Self>) {
        self.format = format.into();
        self.generation = None;
        self.busy = true;
        self.message.clear();
        let view = cx.weak_entity();
        let _ = self.api.update(cx, |api, _| {
            api.workspace(
                json!({"type":"request_code","draft":self.draft,"format":format}),
                Pending::Code(view),
            );
        });
    }

    pub(super) fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        self.message = text(&msg["error"]).into();
        let code = text(&msg["data"]["text"]);
        self.generation = msg["data"]["generation"].as_u64();
        self.editor
            .update(cx, |editor, cx| editor.set_value(code.to_owned(), w, cx));
        self.syntax
            .set(crate::rules::syntax(code, "code", Colors::new(w)), cx);
        cx.notify();
    }
}

impl Render for Code {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let format = choice(
            "客户端",
            &self.format,
            self.formats.clone(),
            246.,
            self.busy,
            cx,
            |v, id, _, cx| {
                if id != v.format || v.generation.is_none() {
                    v.generate(id, cx);
                }
            },
        );
        let output = |label, action: &'static str| {
            btn(label)
                .disabled(self.generation.is_none())
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(generation) = v.generation {
                        let _ = v.api.update(cx, |api, _| {
                            api.workspace(
                                json!({"type":action,"generation":generation}),
                                Pending::Ack,
                            )
                        });
                    }
                }))
        };
        stack()
            .gap(px(12.))
            .child(
                row()
                    .child(tr("客户端"))
                    .child(format)
                    .child(div().flex_1())
                    .child(
                        Checkbox::new("wrap-code")
                            .label(tr("自动换行"))
                            .checked(self.wrap)
                            .on_change(cx.listener(|v, wrap: &bool, w, cx| {
                                v.wrap = *wrap;
                                v.editor.update(cx, |s, cx| s.set_soft_wrap(*wrap, w, cx));
                                cx.notify();
                            })),
                    )
                    .child(output("下载", "save_request_code").h(px(30.))),
            )
            .child(
                crate::chrome::source_editor(&self.editor, c)
                    .aria_label(tr("代码预览"))
                    .readonly(true)
                    .w_full()
                    .h(px(440.).min(w.viewport_size().height * 0.54)),
            )
            .child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .text_color(if self.busy { c.muted } else { c.bad })
                            .child(if self.busy {
                                tr("正在生成代码…").to_owned()
                            } else {
                                error_message(&self.message)
                            }),
                    )
                    .child(btn("关闭").on_click(|_, w, cx| w.close_dialog(cx)))
                    .child(output("复制", "copy_request_code").primary()),
            )
    }
}

impl Api {
    pub(super) fn code_dialog(&mut self, data: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let formats = items(data)
            .iter()
            .map(|f| (text(&f[0]).to_owned(), text(&f[1]).to_owned()))
            .collect();
        let editor = cx.new(|cx| {
            EditorState::new(w, cx)
                .scroll_beyond_last_line(Some(1))
                .line_number(true)
                .soft_wrap(true)
                .searchable(true)
        });
        let syntax = editor.update(cx, |e, cx| e.create_decorations_collection(vec![], cx));
        let api = cx.weak_entity();
        let draft = self.current().draft.clone();
        let preview = cx.new(|_| Code {
            api,
            draft,
            formats,
            format: "python-httpx".into(),
            editor,
            syntax,
            generation: None,
            wrap: true,
            busy: true,
            message: String::new(),
        });
        self.workspace(
            json!({"type":"request_code","draft":self.current().draft,"format":"python-httpx"}),
            Pending::Code(preview.downgrade()),
        );
        w.open_dialog(cx, move |d, w, cx| {
            crate::chrome::style_dialog(d, w, cx, false)
                .centered()
                .width(px(820.).min(w.viewport_size().width - px(48.)))
                .title(tr("生成代码"))
                .child(preview.clone())
        });
    }

    pub(super) fn variables_dialog(&self, data: &Value, w: &mut Window, cx: &mut Context<Self>) {
        let data = data.clone();
        w.open_dialog(cx, move |d, w, cx| {
            let c = Colors::new(w);
            let mut body = stack().text_size(crate::ui_font());
            for (key, label) in [
                ("missing", "缺失变量"),
                ("unknown", "未知变量"),
                ("resolved", "已解析"),
                ("dynamic", "动态变量"),
                ("temporary", "最近一次外部调用的临时变量（仅该次有效）"),
                ("builtins", "可用动态变量（每次引用独立生成）"),
            ] {
                let values = items(&data[key]);
                if values.is_empty() {
                    continue;
                }
                body = body.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(matches!(key, "missing" | "unknown"), |el| {
                            el.text_color(c.bad)
                        })
                        .child(tr(label)),
                );
                for item in values {
                    let name = text(item);
                    let source = match text(&data["sources"][name]) {
                        "global" => tr("全局"),
                        source => source,
                    };
                    body = body.child(
                        row()
                            .child(div().flex_1().font_family(CODE).child(name.to_owned()))
                            .child(div().text_color(c.muted).child(source.to_owned())),
                    );
                }
            }
            crate::chrome::style_dialog(d, w, cx, false)
                .centered()
                .width(px(580.))
                .title(tr("请求变量"))
                .child(
                    div()
                        .id("request-variables")
                        .max_h(w.viewport_size().height * 0.6)
                        .overflow_y_scrollbar()
                        .child(body),
                )
                .footer(
                    row()
                        .justify_end()
                        .child(btn("关闭").on_click(|_, w, cx| w.close_dialog(cx))),
                )
        });
    }
}

pub(super) struct Save {
    api: WeakEntity<Api>,
    tab: u64,
    copy: bool,
    name: Entity<InputState>,
    create: Option<Entity<InputState>>,
    folder: String,
    error: String,
    busy: bool,
}

impl Api {
    pub(super) fn save_dialog(&self, copy: bool, w: &mut Window, cx: &mut Context<Self>) {
        let name = text(&self.current().draft["name"]).to_owned();
        let name = cx.new(|cx| InputState::new(w, cx).default_value(name));
        let api = cx.entity();
        let save = cx.new(|cx| {
            cx.observe(&api, |_, _, cx| cx.notify()).detach();
            cx.observe(&name, |_, _, cx| cx.notify()).detach();
            Save {
                api: api.downgrade(),
                tab: self.current().tab,
                copy,
                name,
                create: None,
                folder: self.folder.clone(),
                error: String::new(),
                busy: false,
            }
        });
        w.open_dialog(cx, move |d, w, cx| {
            crate::chrome::style_dialog(d, w, cx, false)
                .centered()
                .width(px(580.))
                .title(tr("保存 API"))
                .on_ok({
                    let save = save.clone();
                    move |_, w, cx| {
                        save.update(cx, |s, cx| s.submit(w, cx));
                        false
                    }
                })
                .child(save.clone())
        });
    }
}

impl Save {
    pub(super) fn received(&mut self, msg: &Value, folder: bool, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = text(&msg["error"]).into();
        if folder && let Some(id) = msg["data"]["id"].as_str() {
            self.folder = id.into();
            self.create = None;
        }
        cx.notify();
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let view = cx.weak_entity();
        if let Some(input) = &self.create {
            let name = input.read(cx).value().trim().to_owned();
            if name.is_empty() || name.contains('/') || name.len() > 512 {
                self.error = tr("请输入有效的文件夹名称").into();
            } else {
                let _ = self.api.update(cx, |api, _| {
                    api.collection(
                        json!({"type":"create_folder","parent":self.folder,"name":name}),
                        Pending::NewDestination(view),
                    )
                });
                self.busy = true;
            }
        } else if let Some(id) = w.active_dialog(cx) {
            let name = self.name.read(cx).value().trim().to_owned();
            if name.is_empty() || self.folder.is_empty() {
                return;
            }
            let _=self.api.update(cx,|api,_| {
                if api.requests.get(api.active).is_none_or(|r|r.tab!=self.tab){
                    self.error=tr("列表已更新，请重试").into();
                    return;
                }
                let request=api.current();
                api.workspace(json!({"type":"save_api","draft":request.draft,"name":name,"folder":self.folder,"new_copy":self.copy}),
                    Pending::SaveDialog(request.version,id,view));
                self.busy=true;
            });
        }
        cx.notify();
    }
}

impl Render for Save {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let root = self.folder.is_empty();
        let creating = self.create.is_some();
        let up = btn("返回上一级")
            .disabled(root || creating || self.busy)
            .on_click(cx.listener(|s, _, _, cx| {
                s.folder = s.folder.rsplit_once('/').map_or("", |(p, _)| p).to_owned();
                s.error.clear();
                cx.notify();
            }));
        let add = btn(if root {
            "新建集合"
        } else {
            "新建文件夹"
        })
        .disabled(creating || self.busy)
        .on_click(cx.listener(|s, _, w, cx| {
            let field = cx.new(|cx| InputState::new(w, cx).placeholder(tr("名称")));
            field.update(cx, |f, cx| f.focus(w, cx));
            s.create = Some(field);
            s.error.clear();
            cx.notify();
        }));
        let mut paths = stack().gap_0();
        let mut valid = false;
        let mut count = 0;
        if let Some(api) = self.api.upgrade() {
            for (i, item) in items(&api.read(cx).catalog["folders"]).iter().enumerate() {
                let path = text(&item["id"]);
                valid |= !root && path == self.folder;
                if text(&item["parent"]) != self.folder {
                    continue;
                }
                count += 1;
                let path = path.to_owned();
                let title = text(&item["name"]).to_owned();
                paths = paths.child(
                    crate::list_item(("destination", i))
                        .disabled(self.busy || creating)
                        .accessibility_label(path.clone())
                        .child(
                            row()
                                .child(crate::folder_icon(false))
                                .child(div().min_w_0().truncate().child(title)),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.folder = path.clone();
                            s.error.clear();
                            cx.notify();
                        })),
                );
            }
        }
        if count == 0 {
            paths = paths.child(div().p(px(8.)).text_color(c.muted).child(tr(if root {
                "请先新建集合"
            } else {
                "没有子文件夹"
            })));
        }
        stack()
            .gap(px(12.))
            .child(tr("名称"))
            .child(
                Input::new(&self.name)
                    .small()
                    .h(px(30.))
                    .bg(c.surface)
                    .disabled(self.busy)
                    .aria_label(tr("名称")),
            )
            .child(
                row()
                    .child(tr("保存位置"))
                    .child(div().flex_1())
                    .child(up)
                    .child(add),
            )
            .child(div().truncate().child(if root {
                tr("集合根目录").to_owned()
            } else {
                self.folder.replace('/', " / ")
            }))
            .when_some(self.create.as_ref(), |el, f| {
                el.child(
                    row()
                        .id("new-folder-row")
                        .child(
                            Input::new(f)
                                .small()
                                .bg(c.surface)
                                .aria_label(tr("文件夹名称"))
                                .disabled(self.busy),
                        )
                        .child(btn("取消").disabled(self.busy).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.create = None;
                                s.error.clear();
                                cx.notify();
                            },
                        )))
                        .child(
                            btn("新建")
                                .disabled(self.busy)
                                .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx))),
                        ),
                )
            })
            .child(
                div()
                    .id("destinations")
                    .h(px(164.).min(w.viewport_size().height * 0.21))
                    .bg(c.surface)
                    .rounded(px(6.))
                    .overflow_y_scrollbar()
                    .child(paths),
            )
            .when(!self.error.is_empty(), |e| {
                e.child(div().text_color(c.bad).child(error_message(&self.error)))
            })
            .child(
                row()
                    .justify_end()
                    .child(
                        btn("取消")
                            .disabled(self.busy)
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    )
                    .child(
                        btn("保存")
                            .primary()
                            .disabled(
                                self.busy
                                    || creating
                                    || !valid
                                    || self.name.read(cx).value().trim().is_empty(),
                            )
                            .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx))),
                    ),
            )
    }
}

pub(super) struct Import {
    api: WeakEntity<Api>,
    source: Entity<TextareaState>,
    error: String,
    busy: bool,
}

impl Api {
    pub(super) fn import_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        let api = cx.weak_entity();
        let source = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(6)
                .placeholder(tr("粘贴集合内容"))
        });
        let import = cx.new(|cx| {
            cx.observe(&source, |_, _, cx| cx.notify()).detach();
            Import {
                api,
                source,
                error: String::new(),
                busy: false,
            }
        });
        w.open_dialog(cx, move |d, w, cx| {
            crate::chrome::style_dialog(d, w, cx, false)
                .centered()
                .width(px(560.))
                .title(tr("导入集合"))
                .child(import.clone())
        });
    }
}

fn read_collection(path: &std::path::Path) -> Result<String, &'static str> {
    use std::io::Read;
    const LIMIT: u64 = 16 * 1024 * 1024;
    let error = "无法读取文件，请选择 UTF-8 文本格式的集合文件";
    if !path.is_file() {
        return Err(error);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| error)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error)?;
    if bytes.len() as u64 > LIMIT {
        return Err("导入文件超过 16 MiB");
    }
    String::from_utf8(bytes).map_err(|_| "请选择 UTF-8 文本格式的集合文件")
}

impl Import {
    fn start(&mut self, source: Option<String>, dialog: DialogId, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        self.busy = true;
        self.error.clear();
        let _ = self.api.update(cx, |api, _| {
            api.collection(
                json!({"type":"import","text":source}),
                Pending::ImportDialog(dialog, view),
            )
        });
        cx.notify();
    }

    fn drop_file(&mut self, files: &ExternalPaths, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let [path] = files.paths() else {
            self.error = tr("每次可导入一个集合文件").into();
            cx.notify();
            return;
        };
        let Some(id) = w.active_dialog(cx) else {
            return;
        };
        self.busy = true;
        self.error.clear();
        cx.notify();
        let path = path.clone();
        cx.spawn(async move |view, cx| {
            let source = cx
                .background_spawn(async move { read_collection(&path) })
                .await;
            let _ = view.update(cx, |v, cx| match source {
                Ok(source) => v.start(Some(source), id, cx),
                Err(message) => v.failed(message, cx),
            });
        })
        .detach();
    }

    pub(super) fn failed(&mut self, error: &str, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = error.into();
        cx.notify();
    }
}

impl Render for Import {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        stack()
            .gap(px(12.))
            .child(
                div()
                    .id("collection-drop")
                    .on_drop(cx.listener(Self::drop_file))
                    .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(c.selected))
                    .child(
                        btn("选择文件")
                            .accessibility_label(tr("拖拽集合文件到此处"))
                            .w_full()
                            .h(px(86.))
                            .disabled(self.busy)
                            .child(crate::glyph("\u{e890}"))
                            .child(tr("拖拽集合文件到此处"))
                            .on_click(cx.listener(|v, _, w, cx| {
                                if let Some(id) = w.active_dialog(cx) {
                                    v.start(None, id, cx)
                                }
                            })),
                    ),
            )
            .child(div().text_color(c.muted).child(tr(
                "支持 Recho、Postman、Insomnia、Swagger / OpenAPI 和 HAR。单个文件最大 16 MiB。",
            )))
            .when(!self.error.is_empty(), |e| {
                e.child(div().text_color(c.bad).child(error_message(&self.error)))
            })
            .child(
                Textarea::new(&self.source)
                    .aria_label(tr("粘贴集合内容"))
                    .bg(c.surface)
                    .h(px(130.))
                    .w_full(),
            )
            .child(
                row()
                    .justify_end()
                    .child(btn("取消").on_click(|_, w, cx| w.close_dialog(cx)))
                    .child(
                        btn("导入")
                            .primary()
                            .disabled(self.busy || self.source.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|v, _, w, cx| {
                                if let Some(id) = w.active_dialog(cx) {
                                    v.start(Some(v.source.read(cx).value().to_string()), id, cx)
                                }
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dropped_collection_must_be_a_utf8_file() {
        let directory = tempfile::tempdir().unwrap();
        assert!(super::read_collection(directory.path()).is_err());
        let path = directory.path().join("collection.json");
        std::fs::write(&path, [0xff]).unwrap();
        assert!(super::read_collection(&path).is_err());
        std::fs::write(&path, "{}").unwrap();
        assert_eq!(super::read_collection(&path).unwrap(), "{}");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(16 * 1024 * 1024 + 1)
            .unwrap();
        assert_eq!(super::read_collection(&path), Err("导入文件超过 16 MiB"));
    }
}
