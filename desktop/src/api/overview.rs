use super::*;
use crate::settings::btn;
use gpui_kit::component::WindowExt;

fn is_collection(source: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(source.trim()) else {
        return false;
    };
    v["format"] == "recho-collection"
        || v["info"]["schema"].is_string()
        || !v["openapi"].is_null()
        || !v["swagger"].is_null()
        || v["log"]["entries"].is_array()
        || !v["__export_format"].is_null()
        || v["type"] == "collection.insomnia.rest/5.0"
}

impl Api {
    #[cfg(feature = "parity")]
    pub fn seed_collection(&mut self, cx: &mut Context<Self>) {
        self.collection(
            json!({"type":"create_folder","name":"示例集合"}),
            Pending::Ack,
        );
        self.collection(
            json!({"type":"create_request","id":"示例集合","kind":"http"}),
            Pending::Ack,
        );
        self.list();
        cx.notify();
    }
    #[cfg(feature = "parity")]
    pub fn verify_collection(&self) {
        assert_eq!(self.catalog["folders"][0]["name"], "示例集合");
        assert_eq!(self.catalog["folders"][0]["requests"][0]["kind"], "http");
    }
    pub(super) fn transfer(&self, import: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (title, description, label) = if import {
            (
                "导入工作区",
                "新增集合、草稿和环境，保留现有条目及当前环境。上限 16 MiB。",
                "选择文件",
            )
        } else {
            (
                "导出工作区",
                "导出集合、草稿、环境和 Protobuf 规范。JSON 文件内含已保存的授权与变量值，上限 16 MiB。",
                "保存文件",
            )
        };
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, w, cx| {
            let view = view.clone();
            crate::chrome::style_dialog(d, w, cx, false)
                .centered()
                .width(px(600.))
                .title(tr(title))
                .child(div().text_size(px(13.)).child(tr(description)))
                .footer(
                    row()
                        .justify_end()
                        .child(btn("取消").on_click(|_, w, cx| w.close_dialog(cx)))
                        .child(btn(label).on_click(move |_, w, cx| {
                            w.close_dialog(cx);
                            let _ = view.update(cx, |v, _| {
                                v.flush();
                                let action = if import {
                                    json!({"type":"import","workspace":true})
                                } else {
                                    json!({"type":"export_workspace"})
                                };
                                v.collection(action, Pending::Transfer(import));
                            });
                        })),
                )
        });
    }

    fn import_text(&mut self, source: String) {
        if is_collection(&source) {
            self.collection(
                json!({"type":"import","text":source}),
                Pending::Transfer(true),
            );
        } else {
            self.workspace(
                json!({"type":"parse_request","text":source}),
                Pending::Clipboard,
            );
        }
    }
    pub(super) fn import_clipboard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(source) = cx
            .read_from_clipboard()
            .and_then(|v| v.text())
            .filter(|s| !s.trim().is_empty())
        {
            self.import_text(source);
            return;
        }
        let input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .rows(8)
                .placeholder(tr("粘贴 cURL、请求 JSON 或集合 JSON"))
        });
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, w, cx| {
            let view = view.clone();
            let input = input.clone();
            crate::chrome::style_dialog(d, w, cx, false)
                .centered()
                .width(px(600.))
                .title(tr("从剪贴板导入"))
                .child(
                    Textarea::new(&input)
                        .bg(Colors::new(w).surface)
                        .w_full()
                        .h(px(150.)),
                )
                .footer(
                    row()
                        .justify_end()
                        .child(btn("取消").on_click(|_, w, cx| w.close_dialog(cx)))
                        .child(btn("导入").on_click(move |_, w, cx| {
                            let value = input.read(cx).value().to_string();
                            if !value.trim().is_empty() {
                                w.close_dialog(cx);
                                let _ = view.update(cx, |v, _| v.import_text(value));
                            }
                        })),
                )
        });
    }

    pub(crate) fn overview(&mut self, c: Colors, cx: &Context<Self>) -> Div {
        const PAGE: usize = 200;
        let folders = items(&self.catalog["folders"]);
        let count = folders.len();
        self.overview_offset = self
            .overview_offset
            .min(count.saturating_sub(1) / PAGE * PAGE);
        let start = self.overview_offset;
        let end = (start + PAGE).min(count);
        let state = if count == 0 {
            tr("暂无记录").to_owned()
        } else {
            format!("{}–{}", start + 1, end)
        };
        let table_row = || row().h(px(36.)).border_b_1().border_color(c.line);
        let cell = |s: String| div().flex_1().min_w_0().truncate().child(s);
        let heading = |names: [&'static str; 4]| {
            table_row()
                .h(px(28.))
                .bg(c.chrome)
                .px(px(8.))
                .child(div().w(relative(0.36)).child(tr(names[0])))
                .children(names[1..].iter().map(|s| cell(tr(s).to_owned())))
        };
        let mut table = stack().gap_0();
        if self.recent_api.is_string()
            && let Some((folder, api)) = folders.iter().find_map(|f| {
                items(&f["requests"])
                    .iter()
                    .find(|r| r["id"] == self.recent_api)
                    .map(|r| (f, r))
            })
        {
            let id = self.recent_api.clone();
            let name = text(&api["name"]).to_owned();
            table = table
                .child(heading(["最近保存的 API", "方法", "URL", "保存位置"]))
                .child(
                    table_row()
                        .child(
                            div().w(relative(0.36)).child(
                                Button::new("recent-api")
                                    .ghost()
                                    .small()
                                    .label(name)
                                    .on_click(cx.listener(move |v, _, _, _| {
                                        v.collection(json!({"type":"open","id":id}), Pending::Open)
                                    })),
                            ),
                        )
                        .child(cell(text(&api["method"]).into()))
                        .child(cell(text(&api["url"]).into()))
                        .child(cell(text(&folder["id"]).replace('/', " / "))),
                );
        }
        table = table.child(heading(["名称", "目录", "详情", "状态"]));
        for (i, f) in folders[start..end].iter().enumerate() {
            let id = f["id"].clone();
            let name = Button::new(("overview-folder", i))
                .small()
                .ghost()
                .label(text(&f["name"]).to_owned())
                .on_click(cx.listener(move |v, _, _, _| {
                    let msg = json!({"type":"catalog_detail","kind":"collections","id":id});
                    v.command(msg, Pending::Detail("集合设置"));
                }));
            table = table.child(
                table_row()
                    .child(div().w(relative(0.36)).min_w_0().flex().child(name))
                    .child(cell(text(&f["parent"]).into()))
                    .child(cell(String::new()))
                    .child(cell(String::new())),
            );
        }
        column()
            .text_size(px(13.))
            .bg(c.surface)
            .text_color(c.text)
            .p(px(12.))
            .gap(px(8.))
            .child(
                row()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("集合")),
                    )
                    .child(div().flex_1())
                    .child(action("刷新", cx, Self::list))
                    .child(div().text_color(c.muted).child(state)),
            )
            .child(
                div()
                    .id("overview-scroll")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(table),
            )
            .child(
                row()
                    .child(
                        action("上一页", cx, |v| {
                            v.overview_offset = v.overview_offset.saturating_sub(PAGE)
                        })
                        .disabled(start == 0),
                    )
                    .child(
                        action("下一页", cx, |v| v.overview_offset += PAGE).disabled(end >= count),
                    ),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::is_collection;
    #[test]
    fn clipboard_routes_collections_and_requests() {
        for text in [
            r#"{"info":{"schema":"postman"}}"#,
            r#"{"log":{"entries":[]}}"#,
            r#"{"format":"recho-collection"}"#,
        ] {
            assert!(is_collection(text));
        }
        assert!(!is_collection("curl http://localhost/"));
        assert!(!is_collection(r#"{"method":"GET"}"#));
    }
}
