use crate::chrome::form_row;
mod codecs;
mod media;

use super::*;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use gpui_kit::component::{
    checkbox::Checkbox,
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Textarea, TextareaState},
};
pub(super) use media::qr_png;
use std::{collections::BTreeMap, sync::Arc};

type Group = (
    &'static str,
    &'static [(&'static str, &'static str, &'static str)],
);
const GROUPS: &[Group] = &[
    (
        "编解码",
        &[
            ("base64", "Base64", "\u{e873}"),
            ("url", "URL", "\u{e157}"),
            ("jwt", "JWT", "\u{e86f}"),
            ("json_escape", "JSON 转义", "\u{e86f}"),
            ("unicode", "Unicode", "\u{e167}"),
        ],
    ),
    (
        "哈希与加密",
        &[
            ("hash", "Hash", "\u{e3dc}"),
            ("hmac", "HMAC", "\u{e90d}"),
            ("aes", "AES", "\u{e897}"),
        ],
    ),
    (
        "视图",
        &[
            ("json", "JSON", "\u{e86f}"),
            ("xml", "XML", "\u{e86f}"),
            ("hex", "Hex", "\u{e24d}"),
            ("image", "图片", "\u{e3f4}"),
            ("color", "色彩", "\u{e40a}"),
        ],
    ),
    (
        "其他",
        &[
            ("timestamp", "时间戳", "\u{e889}"),
            ("uuid", "UUID", "\u{e0da}"),
            ("regex", "正则表达式", "\u{e8b6}"),
            ("qr", "二维码", "\u{e3b4}"),
            ("ip", "IP 查询", "\u{e8b4}"),
        ],
    ),
];

impl EventEmitter<Navigate> for Settings {}

impl Settings {
    pub fn rail(
        &mut self,
        scroll: &ScrollHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Colors::new(w);
        let mut content = stack().gap(px(10.)).px(px(8.));
        for (index, &(title, items)) in GROUPS.iter().enumerate() {
            let folded = self.folded[index];
            let toggle = div()
                .id(("tools-group", index))
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(26.))
                .hover(move |s| s.bg(c.chrome))
                .cursor_pointer()
                .focusable()
                .child(if folded { "▸" } else { "▾" })
                .child(label(title))
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.folded[index] = !folded;
                    cx.notify();
                    w.refresh();
                }));
            content = content.child(toggle);
            if folded {
                continue;
            }
            let mut grid = div()
                .grid()
                .grid_cols(3)
                .w_full()
                .gap(px(4.))
                .pt(px(6.))
                .pb(px(12.));
            for &(kind, title, icon) in items {
                let button = Button::new(kind)
                    .ghost()
                    .px(px(2.))
                    .w_full()
                    .h(px(52.))
                    .tooltip(tr(title))
                    .accessibility_label(tr(title))
                    .child(
                        stack()
                            .items_center()
                            .gap(px(4.))
                            .child(glyph(icon))
                            .child(div().truncate().child(tr(title))),
                    )
                    .on_click(
                        cx.listener(move |s, _, window, cx| s.open_tool(kind, title, window, cx)),
                    );
                grid = grid.child(div().min_w_0().child(button));
            }
            content = content.child(grid);
        }
        column()
            .bg(c.side)
            .child(
                row()
                    .px(px(8.))
                    .h(px(40.))
                    .flex_none()
                    .child(label("工具箱").flex_1().text_size(px(14.)))
                    .child(
                        Button::new("close-tools")
                            .ghost()
                            .small()
                            .label("×")
                            .tooltip(tr("收起工具箱"))
                            .accessibility_label(tr("收起工具箱"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(Navigate("toolbox_close", Value::Null))
                            })),
                    ),
            )
            .child(
                div()
                    .id("tools-list")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(scroll)
                    .overflow_y_scroll()
                    .child(content),
            )
            .into_any_element()
    }
    fn open_tool(
        &mut self,
        kind: &'static str,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tool = cx.new(|cx| Tool::new(kind, self.client.clone(), window, cx));
        self.tool = Some(tool.downgrade());
        let focus = tool.clone();
        window.open_dialog(cx, move |dialog, w, cx| {
            let c = Colors::new(w);
            crate::chrome::style_dialog(dialog, w, cx, false)
                .p_0()
                .gap_0()
                .bg(c.chrome)
                .on_ok(|_, _, _| false)
                .close_button(false)
                .width(px(if matches!(kind, "ip" | "color" | "image" | "qr") {
                    600.
                } else {
                    640.
                }))
                .centered()
                .entrance(gpui_kit::component::dialog::DialogEntrance::None)
                .overlay(true)
                .title(
                    row()
                        .justify_between()
                        .h(px(36.))
                        .px(px(12.))
                        .pt(px(8.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr(title)),
                        )
                        .child(
                            Button::new("tool-close")
                                .small()
                                .w(px(34.))
                                .h(px(28.))
                                .child(glyph("\u{e5cd}"))
                                .tooltip(tr("关闭"))
                                .accessibility_label(tr("关闭"))
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        ),
                )
                .child(tool.clone())
                .footer(
                    row().justify_end().py(px(8.)).pr(px(22.)).child(
                        btn("关闭")
                            .h(px(26.))
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    ),
                )
        });
        let tool = focus.read(cx);
        let field = match kind {
            "uuid" => Some("数量"),
            "regex" => Some("表达式"),
            "ip" => Some("IP 地址"),
            _ => None,
        };
        if let Some(key) = field {
            tool.fields[key]
                .clone()
                .update(cx, |s, cx| s.focus(window, cx));
        } else if let Some(picker) = &tool.picker {
            window.focus(&picker.focus_handle(cx), cx);
        } else if kind == "image" {
            window.focus(&tool.open_image.clone(), cx);
        } else if kind != "timestamp" {
            tool.input.clone().update(cx, |s, cx| s.focus(window, cx));
        }
    }
    #[cfg(feature = "parity")]
    pub fn check_tool(&self, input: &str, expected: &Value, cx: &App) {
        let entity = self.tool.as_ref().unwrap().upgrade().unwrap();
        let tool = entity.read(cx);
        if input == "invalid!" {
            assert!(!tool.error.is_empty());
            assert!(tool.image.is_none() && tool.output.read(cx).value().is_empty());
            return;
        }
        assert!(tool.error.is_empty(), "{}", tool.error);
        if tool.kind != "color" {
            assert_eq!(tool.input.read(cx).value().as_str(), input, "{}", tool.kind);
        }
        match tool.kind {
            "color" => assert_eq!(
                json!(media::COLOR_FIELDS.map(|key| tool.fields[key].read(cx).value().to_string())),
                *expected
            ),
            "image" => {
                assert_eq!(json!(tool.image_size), *expected);
                assert_eq!(tool.output.read(cx).value().as_str(), input);
                assert!(tool.image.is_some());
            }
            "qr" => {
                assert_eq!(tool.image_size.0, expected.as_u64().unwrap() as u32);
                assert!(tool.image.is_some());
            }
            _ => assert_eq!(
                tool.output.read(cx).value().as_str(),
                expected.as_str().unwrap(),
                "{}",
                tool.kind
            ),
        }
    }
    #[cfg(feature = "parity")]
    pub fn fixture(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(&(kind, title, _)) = GROUPS
            .iter()
            .flat_map(|(_, items)| items.iter())
            .find(|(kind, _, _)| *kind == name)
        {
            self.open_tool(kind, title, w, cx);
        }
    }
}
fn decode(text: &str) -> Result<Vec<u8>, String> {
    let input = text
        .split_whitespace()
        .collect::<String>()
        .replace('-', "+")
        .replace('_', "/");
    if input.ends_with('=') {
        STANDARD.decode(&input)
    } else {
        STANDARD_NO_PAD.decode(&input)
    }
    .map_err(|e| e.to_string())
}
fn methods(kind: &str) -> &'static [&'static str] {
    match kind {
        "base64" => &["编码", "解码", "Base64URL 编码", "Base64URL 解码"],
        "url" => &["编码", "解码", "完整 URL 编码", "完整 URL 解码"],
        "json_escape" | "unicode" => &["转义", "反转义"],
        "json" | "xml" => &["格式化", "压缩"],
        "hex" => &["查看字节", "文本转 Hex", "Hex 转文本"],
        "timestamp" => &[
            "当前时间",
            "秒时间戳 → 日期",
            "毫秒时间戳 → 日期",
            "日期 → 时间戳",
        ],
        "regex" => &["匹配", "替换"],
        "aes" => &["加密", "解密"],
        _ => &[],
    }
}
pub(super) struct Tool {
    client: Client,
    kind: &'static str,
    mode: usize,
    input: Entity<TextareaState>,
    output: Entity<TextareaState>,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    enc: [&'static str; 4],
    algo: &'static str,
    uppercase: bool,
    hyphens: bool,
    pending: Option<u64>,
    error: String,
    notice: String,
    image: Option<Arc<Image>>,
    image_size: (u32, u32),
    zoom: u32,
    picker: Option<Entity<ColorPickerState>>,
    open_image: FocusHandle,
}
impl Tool {
    fn new(
        kind: &'static str,
        client: Client,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut fields = BTreeMap::new();
        let names: &[(&str, &str)] = match kind {
            "hmac" => &[("密钥", "")],
            "aes" => &[("密钥", ""), ("IV / Nonce", "")],
            "regex" => &[("表达式", ""), ("标志", "g"), ("替换文本", "")],
            "uuid" => &[("数量", "1")],
            "ip" => &[("IP 地址", "")],
            "color" => &[("HEX", ""), ("RGB", ""), ("HSL", "")],
            _ => &[],
        };
        for &(key, value) in names {
            fields.insert(
                key,
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(key == "密钥")
                        .validate(move |s, _| key != "IP 地址" || s.encode_utf16().count() <= 45)
                        .default_value(value)
                        .placeholder(if key == "IP 地址" {
                            tr("留空查询当前公网 IP")
                        } else {
                            ""
                        })
                }),
            );
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx).rows(if matches!(kind, "image" | "qr") { 3 } else { 4 })
        });
        let output = cx.new(|cx| TextareaState::new(window, cx).rows(5));
        cx.subscribe_in(&input, window, |s, input, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Change) && s.kind == "qr" {
                let value = input.read(cx).value();
                if value.encode_utf16().count() > 3000 {
                    let units = value.encode_utf16().take(3000).collect::<Vec<_>>();
                    let text = String::from_utf16(&units)
                        .unwrap_or_else(|_| String::from_utf16_lossy(&units[..2999]));
                    input.update(cx, |s, cx| s.set_value(text, w, cx));
                }
                s.image = None;
                s.pending = None;
                s.error.clear();
                s.notice.clear();
                cx.notify();
            }
        })
        .detach();
        let picker = (kind == "color").then(|| {
            let picker = cx.new(|cx| ColorPickerState::new(window, cx));
            cx.subscribe_in(
                &picker,
                window,
                |this, _, event: &ColorPickerEvent, w, cx| {
                    if let ColorPickerEvent::Change(Some(color)) = event {
                        this.set_color(*color, w, cx);
                    }
                },
            )
            .detach();
            for (i, key) in media::COLOR_FIELDS.into_iter().enumerate() {
                cx.subscribe_in(
                    &fields[key],
                    window,
                    move |this, field, event: &InputEvent, w, cx| {
                        if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                            return;
                        }
                        let text = field.read(cx).value();
                        if matches!(event, InputEvent::Blur)
                            && this
                                .picker
                                .as_ref()
                                .and_then(|p| p.read(cx).value())
                                .is_some_and(|c| media::color_values(c)[i] == text.as_str())
                        {
                            return;
                        }
                        match media::parse_color(&text) {
                            Ok(color) => this.set_color(color, w, cx),
                            Err(message) => {
                                this.error = message;
                                cx.notify();
                            }
                        }
                    },
                )
                .detach();
            }
            picker
        });
        let mut tool = Self {
            kind,
            client,
            mode: 0,
            input,
            output,
            fields,
            enc: [
                "text",
                if kind == "aes" { "base64" } else { "hex" },
                "text",
                "text",
            ],
            algo: if kind == "aes" { "cbc" } else { "Sha256" },
            uppercase: false,
            hyphens: true,
            pending: None,
            error: String::new(),
            notice: String::new(),
            image: None,
            image_size: (0, 0),
            zoom: 0,
            picker,
            open_image: cx.focus_handle(),
        };
        if kind == "color" {
            tool.set_color(rgb(0x4a74d7).into(), window, cx);
        } else if matches!(kind, "uuid" | "timestamp") {
            tool.run(window, cx);
        }
        tool
    }
    fn output(&mut self, value: String, w: &mut Window, cx: &mut Context<Self>) {
        self.output.update(cx, |v, cx| v.set_value(value, w, cx));
    }
    fn send(&mut self, mut msg: Value) {
        if self.pending.is_some() {
            return;
        }
        let id = self.client.id();
        msg["request"] = json!(id);
        if msg.to_string().len() > 512 * 1024 {
            self.error = tr("输入超过 512 KiB 的处理上限").into();
            return;
        }
        self.pending = Some(id);
        self.client.send(msg);
    }
    pub(super) fn receive(&mut self, msg: &Value, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_none() || msg["request"].as_u64() != self.pending {
            return;
        }
        self.pending = None;
        self.notice.clear();
        self.error = string(&msg["error"]).to_string();
        let data = &msg["data"];
        if self.error.is_empty() {
            match self.kind {
                "qr" if data.is_object() => match qr_png(data) {
                    Ok(bytes) => {
                        let side = (data["size"].as_u64().unwrap() as u32 + 8) * 4;
                        self.image_size = (side, side);
                        self.image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
                    }
                    Err(error) => self.error = error,
                },
                "qr" => {
                    if data == true {
                        self.notice = tr("已保存二维码。").into();
                    }
                }
                "ip" => self.output(media::ip_result(data), w, cx),
                _ => self.output(string(&msg["result"]).to_owned(), w, cx),
            }
        }
        cx.notify();
    }
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.notice.clear();
        self.error.clear();
        self.output(String::new(), window, cx);
        self.image = None;
        let text = self.input.read(cx).value().to_string();
        let field = |name: &str| {
            self.fields
                .get(name)
                .map(|x| x.read(cx).value().to_string())
                .unwrap_or_default()
        };
        let value = match self.kind {
            "hash" | "hmac" | "aes" => {
                let op = json!({"tool":self.kind,"text":text,"input":self.enc[0],"output":self.enc[1],"key":field("密钥"),"key_encoding":self.enc[2],
                    "iv":field("IV / Nonce"),"iv_encoding":self.enc[3],"algorithm":self.algo,"mode":self.algo,"decrypt":self.mode==1});
                self.send(json!({"type":"toolbox_crypto","operation":op}));
                Ok(String::new())
            }
            "qr" => {
                self.notice = tr("正在生成…").into();
                self.send(json!({"type":"toolbox_media","action":"qr","text":text}));
                Ok(String::new())
            }
            "ip" => {
                self.send(json!({"type":"toolbox_media","action":"ip","address":field("IP 地址")}));
                Ok(String::new())
            }
            "image" => self.preview(&text),
            "uuid" => match field("数量").trim().parse::<usize>() {
                Ok(n @ 1..=1000) => Ok((0..n)
                    .map(|_| {
                        let id = uuid::Uuid::new_v4();
                        let text = if self.hyphens {
                            id.to_string()
                        } else {
                            id.simple().to_string()
                        };
                        if self.uppercase {
                            text.to_uppercase()
                        } else {
                            text
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")),
                _ => Err(tr("请输入 1 到 1000 的整数").into()),
            },
            "regex" => {
                let pattern = field("表达式");
                let flags = field("标志");
                let replace = (self.mode == 1).then(|| field("替换文本"));
                self.pending = Some(self.client.id());
                let task = cx.background_spawn(async move {
                    codecs::regex_task(&text, &pattern, &flags, replace.as_deref())
                });
                cx.spawn_in(window, async move |view, cx| {
                    let result = task.await;
                    let _ = view.update_in(cx, |s, w, cx| {
                        s.pending = None;
                        match result {
                            Ok(text) => s.output(text, w, cx),
                            Err(e) => s.error = e,
                        }
                        cx.notify();
                    });
                })
                .detach();
                Ok(String::new())
            }
            _ => codecs::convert(self.kind, self.mode, &text),
        };
        match value {
            Ok(value) if !value.is_empty() => self.output(value, window, cx),
            Err(err) => self.error = err,
            _ => {}
        }
        cx.notify();
    }
    fn field(&self, title: &'static str) -> Div {
        form_row(
            title,
            Input::new(&self.fields[title])
                .small()
                .min_h(px(29.))
                .aria_label(tr(title))
                .disabled(self.pending.is_some()),
        )
    }
    fn encoding(&self, title: &'static str, i: usize, cx: &Context<Self>) -> Div {
        const ENCODINGS: [(&str, &str); 3] =
            [("text", "UTF-8 文本"), ("hex", "Hex"), ("base64", "Base64")];
        let items = ENCODINGS
            .iter()
            .filter(|(id, _)| i != 1 || self.kind == "aes" || *id != "text")
            .map(|(id, name)| (id.to_string(), tr(name).to_string()))
            .collect();
        form_row(
            title,
            choice(
                title,
                self.enc[i],
                items,
                None,
                self.pending.is_some(),
                cx,
                move |s, v, _, _| {
                    if let Some((id, _)) = ENCODINGS.iter().find(|(id, _)| *id == v) {
                        s.enc[i] = id;
                    }
                },
            ),
        )
    }
    fn crypto(&self, cx: &Context<Self>) -> Div {
        let aes = self.kind == "aes";
        let values: &'static [(&str, &str)] = if aes {
            &[
                ("cbc", "CBC（PKCS#7）"),
                ("ecb", "ECB（PKCS#7）"),
                ("gcm", "GCM（附认证标签）"),
            ]
        } else {
            &[
                ("Md5", "MD5"),
                ("Sha1", "SHA-1"),
                ("Sha224", "SHA-224"),
                ("Sha256", "SHA-256"),
                ("Sha384", "SHA-384"),
                ("Sha512", "SHA-512"),
            ]
        };
        let title = if aes { "模式" } else { "算法" };
        stack()
            .gap(px(6.))
            .child(form_row(
                title,
                choice(
                    title,
                    self.algo,
                    values
                        .iter()
                        .map(|(v, name)| (v.to_string(), tr(name).into()))
                        .collect(),
                    None,
                    self.pending.is_some(),
                    cx,
                    move |s, value, _, _| {
                        if let Some((v, _)) = values.iter().find(|(v, _)| *v == value) {
                            s.algo = v;
                        }
                    },
                ),
            ))
            .when(aes, |el| el.child(self.operation(cx)))
            .when(self.kind != "hash", |el| {
                el.child(self.field("密钥"))
                    .child(self.encoding("密钥格式", 2, cx))
            })
            .when(aes && self.algo != "ecb", |el| {
                el.child(self.field("IV / Nonce"))
                    .child(self.encoding("IV / Nonce 格式", 3, cx))
            })
            .child(self.encoding("输入格式", 0, cx))
    }

    fn operation(&self, cx: &Context<Self>) -> Div {
        let labels = methods(self.kind);
        form_row(
            "操作",
            choice(
                "操作",
                labels[self.mode],
                labels
                    .iter()
                    .map(|&v| (v.to_string(), tr(v).to_owned()))
                    .collect(),
                None,
                self.pending.is_some(),
                cx,
                move |s, v, _, _| {
                    if let Some(i) = labels.iter().position(|&name| name == v) {
                        s.mode = i;
                        if s.kind == "aes" {
                            (s.enc[0], s.enc[1]) = if i == 0 {
                                ("text", "base64")
                            } else {
                                ("base64", "text")
                            };
                        }
                    }
                },
            ),
        )
    }
}
impl Render for Tool {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);
        let busy = self.pending.is_some();
        let mut ui = stack().gap(px(6.)).text_size(px(13.));
        if self.kind != "aes" && !methods(self.kind).is_empty() {
            ui = ui.child(self.operation(cx));
        }
        ui = match self.kind {
            "hash" | "hmac" | "aes" => ui.child(self.crypto(cx)),
            "uuid" => ui.child(self.field("数量")).children(
                [("使用大写", self.uppercase), ("显示连字符", self.hyphens)].map(
                    |(label, enabled)| {
                        form_row(
                            label,
                            Checkbox::new(label)
                                .small()
                                .checked(enabled)
                                .accessibility_label(tr(label))
                                .on_change(cx.listener(move |s, checked: &bool, _, cx| {
                                    if label == "使用大写" {
                                        s.uppercase = *checked
                                    } else {
                                        s.hyphens = *checked
                                    }
                                    cx.notify()
                                })),
                        )
                    },
                ),
            ),
            "regex" => ui
                .child(self.field("表达式"))
                .child(self.field("标志"))
                .when(self.mode == 1, |el| el.child(self.field("替换文本"))),
            "ip" => ui.child(self.field("IP 地址")).child(hint(
                "查询由 IPWHO.IS 提供。点击查询后会发送输入的 IP 地址。",
                c,
            )),
            "image" | "qr" => {
                let label = if self.kind == "image" {
                    "Base64 或图片 Data URL"
                } else {
                    "文本或网址"
                };
                ui.child(form_row(
                    label,
                    div()
                        .h(px(66.))
                        .my(px(-2.))
                        .py(px(2.))
                        .overflow_hidden()
                        .child(
                            Textarea::new(&self.input)
                                .aria_label(tr(label))
                                .h(px(62.))
                                .disabled(busy && self.kind == "image"),
                        ),
                ))
            }
            "color" => ui.child(self.color_panel(c, window, cx)),
            _ => ui,
        };
        if !matches!(self.kind, "ip" | "uuid" | "color" | "qr" | "image")
            && !(self.kind == "timestamp" && self.mode == 0)
        {
            let title = tr(match self.kind {
                "regex" => "测试文本",
                _ => "输入",
            });
            ui = ui.child(title).child(
                div().font_family(CODE).child(
                    Textarea::new(&self.input)
                        .aria_label(title)
                        .h(px(match self.kind {
                            "timestamp" => 30.,
                            _ => 90.,
                        }))
                        .disabled(busy),
                ),
            );
        }
        let title = match self.kind {
            "image" => "预览",
            "ip" => "查询",
            "qr" | "uuid" => "生成",
            "timestamp" => "转换",
            _ => "运行",
        };
        let crypto = matches!(self.kind, "hash" | "hmac" | "aes");
        let primary = crypto || matches!(self.kind, "regex" | "timestamp" | "uuid" | "qr" | "ip");
        let mut actions = row()
            .my(px(6.))
            .when(self.kind == "image", |el| {
                el.child(
                    btn("打开图片")
                        .h(px(26.))
                        .track_focus(&self.open_image)
                        .disabled(busy)
                        .on_click(cx.listener(Self::load_file)),
                )
            })
            .child(
                btn(title)
                    .when(primary, |b| b.primary())
                    .h(px(26.))
                    .disabled(busy)
                    .loading(busy)
                    .on_click(cx.listener(|s, _, w, cx| s.run(w, cx))),
            );
        if self.kind == "qr" {
            actions = actions.child(
                btn("保存 PNG")
                    .h(px(26.))
                    .disabled(self.image.is_none() || busy)
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(image) = &s.image {
                            let png = STANDARD.encode(image.bytes());
                            s.notice.clear();
                            s.send(json!({"type":"toolbox_media","action":"save_qr","png":png}));
                            cx.notify();
                        }
                    })),
            );
        } else if self.kind != "ip" || !self.output.read(cx).value().is_empty() {
            if self.kind == "image" {
                actions = actions.child(
                    div().w(px(120.)).child(choice(
                        "缩放比例",
                        &self.zoom.to_string(),
                        [0, 25, 50, 100, 200, 400]
                            .map(|n| {
                                (
                                    n.to_string(),
                                    if n == 0 {
                                        tr("适应预览区").to_owned()
                                    } else {
                                        format!("{n}%")
                                    },
                                )
                            })
                            .to_vec(),
                        None,
                        busy || self.image.is_none(),
                        cx,
                        |s, v, _, _| s.zoom = v.parse().unwrap_or(0),
                    )),
                );
            }
            let title = if self.kind == "image" {
                "复制 Data URL"
            } else if self.kind == "ip" {
                "复制查询结果"
            } else {
                "复制结果"
            };
            actions = actions.child(
                btn(title)
                    .h(px(26.))
                    .disabled(busy || self.output.read(cx).value().is_empty())
                    .on_click(cx.listener(|s, _, _, cx| {
                        let value = s.output.read(cx).value();
                        if s.kind == "image" && value.len() > 500_000 {
                            s.error =
                                tr("图片超过剪贴板传输上限，可从输入框复制完整 Data URL。").into();
                            cx.notify();
                            return;
                        }
                        cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
                    })),
            );
            if self.kind == "image" && self.image.is_some() {
                actions = actions.child(
                    div()
                        .text_color(c.muted)
                        .child(format!("{} × {} px", self.image_size.0, self.image_size.1)),
                );
            }
        }
        let mut controls = Some(actions);
        if self.kind == "color" {
            controls = None;
        } else if crypto {
            ui = ui.child(self.encoding("输出格式", 1, cx));
        } else if !matches!(self.kind, "regex" | "timestamp" | "uuid") {
            ui = ui.children(controls.take());
        }
        if let Some(image) = &self.image {
            let (width, height) = self.image_size;
            let limit = if self.kind == "qr" {
                px(240.)
            } else {
                px(554.)
            };
            let max_width = limit.min(window.viewport_size().width - px(80.));
            let scale = if self.zoom == 0 {
                (f32::from(max_width) / width as f32).min(1.)
            } else {
                self.zoom as f32 / 100.
            };
            let image = img(image.clone())
                .w(px(width as f32 * scale))
                .h(px(height as f32 * scale))
                .flex_none();
            ui = ui.child(
                div()
                    .id("tool-image")
                    .max_h(window.viewport_size().height * 0.38)
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(5.))
                    .p(px(8.))
                    .bg(c.chrome)
                    .overflow_scroll()
                    .flex()
                    .when(px(width as f32 * scale) <= max_width, |el| {
                        el.justify_center()
                    })
                    .child(image),
            );
        } else if !matches!(self.kind, "qr" | "image" | "color")
            && (self.kind != "ip" || !self.output.read(cx).value().is_empty())
        {
            ui = ui
                .child(if self.kind == "uuid" {
                    "UUID v4"
                } else {
                    tr("结果")
                })
                .child(
                    div().font_family(CODE).child(
                        Textarea::new(&self.output)
                            .readonly(true)
                            .aria_label(tr("结果"))
                            .h(px(90.)),
                    ),
                );
        }
        div()
            .id("tool-dialog")
            .max_h(window.viewport_size().height * 0.65)
            .p(px(13.))
            .bg(c.side)
            .when(
                !crypto
                    && !matches!(
                        self.kind,
                        "color" | "ip" | "qr" | "image" | "timestamp" | "uuid" | "regex"
                    )
                    && self.error.is_empty(),
                |el| el.pb(px(44.)),
            )
            .overflow_y_scroll()
            .child(ui.children(controls))
            .text_size(px(13.))
            .when(!self.error.is_empty(), |el| {
                el.child(div().text_color(c.bad).child(self.error.clone()))
            })
            .when(!self.notice.is_empty(), |el| el.child(self.notice.clone()))
    }
}
