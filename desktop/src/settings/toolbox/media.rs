use super::*;
use ::image::{ImageFormat as Format, ImageReader};
use std::io::{Cursor, Read};

pub(crate) fn qr_png(code: &Value) -> Result<Vec<u8>, String> {
    let size = code["size"]
        .as_u64()
        .filter(|n| (1..=177).contains(n))
        .ok_or("二维码无效")? as u32;
    let modules = code["modules"]
        .as_array()
        .filter(|arr| arr.len() == (size * size) as usize)
        .ok_or("二维码无效")?;
    let side = (size + 8) * 4;
    let pixels = ::image::GrayImage::from_fn(side, side, |x, y| {
        let i = x / 4;
        let j = y / 4;
        let black = (4..size + 4).contains(&i)
            && (4..size + 4).contains(&j)
            && modules[((j - 4) * size + i - 4) as usize] == true;
        ::image::Luma([if black { 0 } else { 255 }])
    });
    let mut bytes = Cursor::new(Vec::new());
    pixels
        .write_to(&mut bytes, Format::Png)
        .map_err(|e| e.to_string())?;
    Ok(bytes.into_inner())
}
pub(super) fn ip_result(data: &Value) -> String {
    let mut lines = vec![];
    for (title, key) in [
        ("IP 地址", "/ip"),
        ("类型", "/type"),
        ("国家", "/country"),
        ("地区", "/region"),
        ("城市", "/city"),
        ("纬度", "/latitude"),
        ("经度", "/longitude"),
        ("组织", "/connection/org"),
        ("运营商", "/connection/isp"),
        ("ASN", "/connection/asn"),
        ("时区", "/timezone/id"),
    ] {
        if let Some(v) = data.pointer(key).filter(|v| !v.is_null()) {
            let value = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            if !value.is_empty() {
                lines.push(format!("{}  {value}", tr(title)));
            }
        }
    }
    lines.join("\n")
}
pub(super) const COLOR_FIELDS: [&str; 3] = ["HEX", "RGB", "HSL"];
pub(super) fn parse_color(value: &str) -> Result<Hsla, String> {
    let err = tr("请输入 3 或 6 位 HEX、RGB 或 HSL 颜色。");
    let v = value.trim().to_ascii_lowercase();
    let hex = v.strip_prefix('#').unwrap_or(&v);
    if matches!(hex.len(), 3 | 6) && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Rgba::try_from(format!("#{hex}").as_str())
            .map(Into::into)
            .map_err(|_| err.into());
    }
    let (kind, body) = v.split_once('(').ok_or(err)?;
    let body = body.strip_suffix(')').ok_or(err)?;
    let parts: Vec<_> = if body.contains(',') {
        body.split(',').map(str::trim).collect()
    } else {
        body.split_whitespace().collect()
    };
    if parts.len() != 3 {
        return Err(err.into());
    }
    let number = |s: &str| {
        s.chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+'))
            .then(|| s.parse::<f32>().ok())
            .flatten()
            .filter(|n| n.is_finite())
            .ok_or(err.to_string())
    };
    let percent =
        |s: &str| number(s.strip_suffix('%').ok_or(err)?).map(|n| (n / 100.).clamp(0., 1.));
    let channel = |s: &str| {
        if s.ends_with('%') {
            percent(s)
        } else {
            number(s).map(|n| (n / 255.).clamp(0., 1.))
        }
    };
    match kind {
        "rgb" => Ok(Rgba {
            r: channel(parts[0])?,
            g: channel(parts[1])?,
            b: channel(parts[2])?,
            a: 1.,
        }
        .into()),
        "hsl" => Ok(hsla(
            number(parts[0])?.rem_euclid(360.) / 360.,
            percent(parts[1])?,
            percent(parts[2])?,
            1.,
        )),
        _ => Err(err.into()),
    }
}
pub(super) fn color_values(color: Hsla) -> [String; 3] {
    let rgba: Rgba = color.into();
    let [r, g, b] = [rgba.r, rgba.g, rgba.b].map(|n| (n * 255.).round() as u8);
    [
        format!("#{r:02X}{g:02X}{b:02X}"),
        format!("rgb({r}, {g}, {b})"),
        format!(
            "hsl({}, {:.0}%, {:.0}%)",
            (color.h * 360.).round() as u16 % 360,
            color.s * 100.,
            color.l * 100.
        ),
    ]
}

const MAX_IMAGE: usize = 16 * 1024 * 1024;
impl Tool {
    pub(super) fn set_color(&mut self, color: Hsla, w: &mut Window, cx: &mut Context<Self>) {
        let rgb: Rgba = color.into();
        let byte = |x: f32| (x * 255.).round() / 255.;
        let color: Hsla = Rgba {
            r: byte(rgb.r),
            g: byte(rgb.g),
            b: byte(rgb.b),
            a: 1.,
        }
        .into();
        self.picker
            .as_ref()
            .unwrap()
            .update(cx, |picker, cx| picker.set_value(color, w, cx));
        for (key, text) in COLOR_FIELDS.into_iter().zip(color_values(color)) {
            self.fields[key].update(cx, |s, cx| s.set_value(text, w, cx));
        }
        self.error.clear();
        cx.notify();
    }

    pub(super) fn color_panel(&self, c: Colors, window: &Window, cx: &Context<Self>) -> Div {
        let picker = self.picker.as_ref().unwrap();
        let color = picker.read(cx).value().unwrap_or(c.surface);
        let width = (window.viewport_size().width - px(60.)).min(px(572.)) * 0.65 - px(20.);
        let swatch = gpui_kit::component::Icon::empty()
            .w(width)
            .h(px(14.))
            .bg(color)
            .border_1()
            .border_color(c.muted);
        stack()
            .gap(px(6.))
            .child(form_row(
                "颜色",
                div()
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(5.))
                    .cursor_pointer()
                    .bg(c.surface)
                    .p(px(5.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .hover(|el| el.border_color(c.focus))
                    .child(
                        ColorPicker::new(picker)
                            .accessibility_label(tr("颜色"))
                            .icon(swatch),
                    ),
            ))
            .children(COLOR_FIELDS.map(|key| {
                let label = format!("{}{key}", tr("复制 "));
                row()
                    .my(px(6.))
                    .child(div().flex_1().min_w_0().child(self.field(c, key)))
                    .child(
                        Button::new(key)
                            .small()
                            .h(px(26.))
                            .label(label.clone())
                            .accessibility_label(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    s.fields[key].read(cx).value().to_string(),
                                ));
                            })),
                    )
            }))
    }

    fn show_image(&mut self, bytes: Vec<u8>) -> Result<String, String> {
        if bytes.len() > MAX_IMAGE {
            return Err(tr("图片超过 16 MiB。").into());
        }
        let reader = ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let format = match reader.format() {
            Some(Format::Png) => ImageFormat::Png,
            Some(Format::Jpeg) => ImageFormat::Jpeg,
            Some(Format::Gif) => ImageFormat::Gif,
            Some(Format::WebP) => ImageFormat::Webp,
            Some(Format::Bmp) => ImageFormat::Bmp,
            Some(Format::Ico) => ImageFormat::Ico,
            _ => return Err(tr("无法识别图片格式。").into()),
        };
        let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 || w.saturating_mul(h) > 32 * 1024 * 1024 {
            return Err(tr("图片超过预览上限。").into());
        }
        let url = format!(
            "data:{};base64,{}",
            format.mime_type(),
            STANDARD.encode(&bytes)
        );
        self.image_size = (w, h);
        self.image = Some(Arc::new(Image::from_bytes(format, bytes)));
        Ok(url)
    }
    pub(super) fn preview(&mut self, text: &str) -> Result<String, String> {
        if text.len() > 24 * 1024 * 1024 {
            return Err(tr("图片超过预览上限。").into());
        }
        self.show_image(image_bytes(text)?)
    }
    pub(super) fn load_file(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("打开图片").into()),
        });
        self.pending = Some(self.client.id());
        cx.notify();
        cx.spawn_in(w, async move |view, cx| {
            let result = async {
                let paths = picked
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                let Some(file) = paths.and_then(|files| files.into_iter().next()) else {
                    return Ok::<_, String>(None);
                };
                cx.background_spawn(async move {
                    let mut data = vec![];
                    std::fs::File::open(file)
                        .and_then(|file| file.take((MAX_IMAGE + 1) as u64).read_to_end(&mut data))
                        .map_err(|e| e.to_string())?;
                    Ok(Some(data))
                })
                .await
            }
            .await;
            let _ = view.update_in(cx, |s, w, cx| {
                s.pending = None;
                match result.and_then(|data| data.map(|bytes| s.show_image(bytes)).transpose()) {
                    Err(err) => s.error = err,
                    Ok(Some(url)) => {
                        s.error.clear();
                        s.input
                            .update(cx, |input, cx| input.set_value(url.clone(), w, cx));
                        s.output(url, w, cx);
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn image_bytes(text: &str) -> Result<Vec<u8>, String> {
    let err = tr("请输入图片的 Base64 或 Data URL。");
    let encoded = text.split_whitespace().collect::<String>();
    let body = if let Some((prefix, data)) = encoded.split_once(',') {
        let prefix = prefix.to_ascii_lowercase();
        let mime = prefix
            .strip_prefix("data:")
            .and_then(|s| s.strip_suffix(";base64"))
            .ok_or(err)?;
        if mime.is_empty()
            || !mime
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.+/-".contains(&c))
        {
            return Err(err.into());
        }
        data
    } else {
        &encoded
    };
    if body.is_empty() || body.contains(['-', '_']) {
        return Err(err.into());
    }
    decode(body).map_err(|_| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::{color_values, parse_color, qr_png};
    use serde_json::json;
    #[test]
    fn normalize_opaque_color() {
        for s in ["#f00", "RGB(255, 0, 0)", "hsl(360 100% 50%)"] {
            assert_eq!(color_values(parse_color(s).unwrap())[0], "#FF0000");
        }
        assert!(parse_color("#ffaa0099").is_err());
        assert!(parse_color("rgb(1,,2,3)").is_err());
        assert!(parse_color("rgb(1e2 0 0)").is_err());
        assert_eq!(
            color_values(parse_color("#4A74D7").unwrap()),
            ["#4A74D7", "rgb(74, 116, 215)", "hsl(222, 64%, 57%)"]
        );
    }
    #[test]
    fn image_input_rejects_invalid_prefix_and_empty_data() {
        for text in [
            "AQI",
            "data:image/png;base64, AQI=",
            "DATA:image/x-icon;BASE64,AQI=",
        ] {
            assert_eq!(super::image_bytes(text).unwrap(), [1, 2]);
        }
        for text in [
            "",
            "foo,AQI=",
            "data:image/png,AQI=",
            "data:;base64,AQI=",
            "AQI_",
        ] {
            assert!(super::image_bytes(text).is_err());
        }
    }
    #[test]
    fn qr_quiet_zone_and_module_size() {
        let data = qr_png(&json!({"size":1,"modules":[true]})).unwrap();
        let pixels = ::image::load_from_memory(&data).unwrap().to_luma8();
        assert_eq!(pixels.dimensions(), (36, 36));
        assert_eq!(pixels.get_pixel(15, 15)[0], 255);
        assert_eq!(pixels.get_pixel(16, 16)[0], 0);
    }
}
