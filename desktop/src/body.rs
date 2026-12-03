use crate::theme::Theme;
use eframe::egui::{
    self,
    text::{LayoutJob, TextFormat},
};
use std::{collections::HashMap, ops::Range};

pub mod response;

const PAGE_ROWS: usize = 128;
const ROW_BYTES: usize = 512;

pub enum Content {
    Text { text: String, index: TextRows },
    Binary(Vec<u8>),
}
impl Content {
    pub fn new(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => {
                let index = TextRows::new(&text);
                Self::Text { text, index }
            }
            Ok(text) => Self::Binary(text.into_bytes()),
            Err(error) => Self::Binary(error.into_bytes()),
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Text { text, .. } => text.as_bytes(),
            Self::Binary(bytes) => bytes,
        }
    }
}

pub struct TextRows {
    checkpoints: Vec<usize>,
    pub count: usize,
}
fn end(text: &str, start: usize) -> usize {
    let mut limit = (start + ROW_BYTES).min(text.len());
    while !text.is_char_boundary(limit) {
        limit -= 1;
    }
    text.as_bytes()[start..limit]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(limit, |offset| start + offset + 1)
}
impl TextRows {
    pub fn new(text: &str) -> Self {
        Self::with_end(text, end)
    }

    fn with_end(text: &str, mut next: impl FnMut(&str, usize) -> usize) -> Self {
        let mut index = Self {
            checkpoints: Vec::new(),
            count: 0,
        };
        let mut offset = 0;
        while offset < text.len() {
            if index.count.is_multiple_of(PAGE_ROWS) {
                index.checkpoints.push(offset);
            }
            offset = next(text, offset);
            index.count += 1;
        }
        index
    }

    pub fn rows<'a>(&self, text: &'a str, range: Range<usize>) -> impl Iterator<Item = &'a str> {
        self.rows_with_offsets(text, range).map(|(_, row)| row)
    }

    fn rows_with_offsets<'a>(
        &self,
        text: &'a str,
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, &'a str)> {
        self.rows_with_end(text, range, end)
    }

    fn rows_with_end<'a>(
        &self,
        text: &'a str,
        range: Range<usize>,
        mut next: impl FnMut(&str, usize) -> usize,
    ) -> impl Iterator<Item = (usize, &'a str)> {
        let page = range.start / PAGE_ROWS;
        let mut offset = self.checkpoints.get(page).copied().unwrap_or(text.len());
        let skip = range.start % PAGE_ROWS;
        std::iter::from_fn(move || {
            if offset >= text.len() {
                return None;
            }
            let start = offset;
            offset = next(text, start);
            Some((start, &text[start..offset]))
        })
        .skip(skip)
        .take(range.len())
    }
}

pub fn hex_row(bytes: &[u8], row: usize) -> String {
    use std::fmt::Write;
    let offset = row * 16;
    let slice = &bytes[offset..(offset + 16).min(bytes.len())];
    let mut text = format!("{offset:08x}  ");
    for i in 0..16 {
        if let Some(byte) = slice.get(i) {
            write!(text, "{byte:02x} ").unwrap();
        } else {
            text.push_str("   ");
        }
    }
    text.push(' ');
    for byte in slice {
        text.push(if byte.is_ascii_graphic() || *byte == b' ' {
            *byte as char
        } else {
            '.'
        });
    }
    text
}

pub(super) fn show_raw_headers(ui: &mut egui::Ui, headers: &str, has_body: bool) {
    if headers.is_empty() {
        return;
    }
    let height = ui.available_height();
    let body_space = if has_body {
        let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
        (3.0 * (row_height + ui.spacing().item_spacing.y)).min(height / 2.0)
    } else {
        0.0
    };
    show_raw_text(
        ui,
        egui::ScrollArea::vertical()
            .id_salt("raw_message_headers")
            .max_height(height - body_space)
            .min_scrolled_height(0.0)
            .auto_shrink([false, true]),
        headers,
        None,
        false,
    );
}

pub(super) fn show_raw_text(
    ui: &mut egui::Ui,
    scroll: egui::ScrollArea,
    text: &str,
    highlight: Option<Range<usize>>,
    reveal: bool,
) {
    scroll.show(ui, |ui| {
        let colors = Theme::current_palette(ui.ctx());
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let plain = TextFormat::simple(font, colors.text);
        let mut job = LayoutJob::default();
        job.wrap.max_width = ui.available_width();
        job.keep_trailing_whitespace = true;
        if let Some(range) = &highlight {
            job.append(&text[..range.start], 0.0, plain.clone());
            job.append(
                &text[range.clone()],
                0.0,
                TextFormat {
                    background: colors.selected,
                    ..plain.clone()
                },
            );
            job.append(&text[range.end..], 0.0, plain);
        } else {
            job.append(text, 0.0, plain);
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let response = ui.add(egui::Label::new(galley.clone()));
        if reveal && let Some(range) = highlight {
            let start = egui::text::CCursor::new(text[..range.start].chars().count());
            let rect = galley
                .pos_from_cursor(start)
                .translate(response.rect.min.to_vec2());
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    });
}

#[derive(Default)]
pub(super) struct RawBody {
    wrapped: Option<WrappedRaw>,
}

impl RawBody {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        scroll: egui::ScrollArea,
        text: &str,
        highlight: Option<Range<usize>>,
        reveal: bool,
    ) {
        if text.len() <= 32 * 1024 {
            show_raw_text(ui, scroll, text, highlight, reveal);
            return;
        }
        scroll.show_viewport(ui, |ui, viewport| {
            let width = ui.available_width().floor().max(1.0);
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let pixels_per_point = ui.pixels_per_point();
            if self.wrapped.as_ref().is_none_or(|rows| {
                rows.width != width
                    || rows.font != font
                    || rows.pixels_per_point != pixels_per_point
            }) {
                self.wrapped = Some(WrappedRaw::new(ui, text, width, font, pixels_per_point));
            }
            let rows = self.wrapped.as_ref().unwrap();
            let height =
                ui.text_style_height(&egui::TextStyle::Monospace) + ui.spacing().item_spacing.y;
            let top = ui.max_rect().top();
            ui.set_height(rows.index.count as f32 * height);
            if reveal && let Some(range) = &highlight {
                let y = top + rows.row_at(text, range.start) as f32 * height;
                let rect = egui::Rect::from_min_size(
                    egui::pos2(ui.max_rect().left(), y),
                    egui::vec2(width, height),
                );
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }
            let first = ((viewport.min.y / height).floor() as usize).min(rows.index.count);
            let last = ((viewport.max.y / height).ceil() as usize + 1).min(rows.index.count);
            let rect = egui::Rect::from_x_y_ranges(
                ui.max_rect().x_range(),
                top + first as f32 * height..=top + last as f32 * height,
            );
            let selected = Theme::current_palette(ui.ctx()).selected;
            // shortcut: partial selections spanning virtual rows use egui's row separators, use source offsets if exact partial copies are needed.
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.skip_ahead_auto_ids(first);
                for (offset, line) in rows.rows(text, first..last) {
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    let mut label =
                        egui::RichText::new(if trimmed.is_empty() { " " } else { trimmed })
                            .monospace();
                    if highlight.as_ref().is_some_and(|range| {
                        range.start < offset + line.len() && range.end > offset
                    }) {
                        label = label.background_color(selected);
                    }
                    ui.add(egui::Label::new(label).extend());
                }
            });
        });
    }
}

struct WrappedRaw {
    width: f32,
    font: egui::FontId,
    pixels_per_point: f32,
    index: TextRows,
    ascii: [f32; 128],
    unicode: HashMap<char, f32>,
}

impl WrappedRaw {
    fn new(
        ui: &egui::Ui,
        text: &str,
        width: f32,
        font: egui::FontId,
        pixels_per_point: f32,
    ) -> Self {
        let (index, ascii, unicode) = ui.fonts_mut(|fonts| {
            let ascii: [f32; 128] =
                std::array::from_fn(|ch| fonts.glyph_width(&font, ch as u8 as char));
            let mut unicode = HashMap::new();
            let index = TextRows::with_end(text, |text, start| {
                wrapped_end(text, start, width, |ch| {
                    if ch.is_ascii() {
                        ascii[ch as usize]
                    } else {
                        *unicode
                            .entry(ch)
                            .or_insert_with(|| fonts.glyph_width(&font, ch))
                    }
                })
            });
            (index, ascii, unicode)
        });
        Self {
            width,
            font,
            pixels_per_point,
            index,
            ascii,
            unicode,
        }
    }

    fn rows<'a>(
        &self,
        text: &'a str,
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, &'a str)> {
        self.index.rows_with_end(text, range, |text, start| {
            wrapped_end(text, start, self.width, |ch| {
                if ch.is_ascii() {
                    self.ascii[ch as usize]
                } else {
                    self.unicode[&ch]
                }
            })
        })
    }

    fn row_at(&self, text: &str, offset: usize) -> usize {
        let page = self
            .index
            .checkpoints
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        let first = page * PAGE_ROWS;
        first
            + self
                .rows(text, first..(first + PAGE_ROWS).min(self.index.count))
                .position(|(start, line)| (start..start + line.len()).contains(&offset))
                .unwrap_or_default()
    }
}

fn wrapped_end(
    text: &str,
    start: usize,
    max_width: f32,
    mut glyph_width: impl FnMut(char) -> f32,
) -> usize {
    let mut width = 0.0;
    let mut word_break = None;
    for (offset, ch) in text[start..].char_indices() {
        if ch == '\n' {
            return start + offset + 1;
        }
        width += glyph_width(ch);
        if offset > 0 && (width > max_width || offset >= 4096) {
            return start + word_break.unwrap_or(offset);
        }
        if ch == ' ' || ch == '\t' {
            word_break = Some(offset + 1);
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_text_reflows_to_the_panel_width_and_retains_the_source() {
        let source = format!("{}\r\n第二行\r\n", "very-long-unbroken-token".repeat(6));
        let render = |width| {
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 300.0),
                    )),
                    ..Default::default()
                },
                |ui| show_raw_text(ui, egui::ScrollArea::vertical(), &source, None, false),
            );
            output.textures_delta.clear();
            let galley = output
                .shapes
                .into_iter()
                .find_map(|shape| match shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == source => Some(text.galley),
                    _ => None,
                })
                .expect("Raw text is rendered as the original selectable source");
            assert!(galley.size().x <= width);
            galley.rows.len()
        };
        assert!(render(180.0) > render(500.0));
    }

    #[test]
    fn raw_text_virtual_rows_keep_long_unicode_and_unbroken_lines() {
        let mut source = "a".repeat(1024 * 1024);
        source.push_str("\r\n末尾\ttext\r\n");
        let needle = source.find("末尾").unwrap();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let rows = WrappedRaw::new(ui, &source, 400.0, font.clone(), 1.0);
            let narrow = WrappedRaw::new(ui, &source, 180.0, font, 1.0);
            assert!(narrow.index.count > rows.index.count);
            let last = rows.row_at(&source, needle);
            assert_eq!(
                rows.rows(&source, last..last + 1).next(),
                Some((needle, "末尾\ttext\r\n"))
            );
            assert_eq!(
                rows.rows(&source, 0..rows.index.count)
                    .map(|(_, line)| line)
                    .collect::<String>(),
                source
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn sparse_rows_preserve_multibyte_text_long_lines_and_tail() {
        for text in [
            String::new(),
            "\n".repeat(5000),
            "你好🌍".repeat(1200),
            "abc\r\n".repeat(4000) + "last line",
        ] {
            let index = TextRows::new(&text);
            let mut rebuilt = String::new();
            for start in (0..index.count).step_by(17) {
                for row in index.rows(&text, start..(start + 17).min(index.count)) {
                    assert!(row.len() <= ROW_BYTES);
                    rebuilt.push_str(row);
                }
            }
            assert_eq!(rebuilt, text);
            assert_eq!(index.checkpoints.len(), index.count.div_ceil(PAGE_ROWS));
        }
    }

    #[test]
    fn binary_and_hex_are_lossless() {
        for bytes in [vec![0, 1, 255, b'A'], b"hello\n".to_vec()] {
            let content = Content::new(bytes.clone());
            assert_eq!(content.bytes(), bytes);
        }
        let bytes: Vec<u8> = (0..255).collect();
        assert!(hex_row(&bytes, 15).starts_with("000000f0  f0 f1"));
        assert_eq!(
            hex_row(b"test", 0),
            "00000000  74 65 73 74                                      test"
        );
    }

    #[test]
    fn json_highlights_escaped_keys_and_strings_across_display_rows() {
        let long = "你好\n\"".repeat(200);
        let value = serde_json::json!({"键\":": long, "number": -12.5e9, "items": [true, null]});
        let pretty = formatted_json(&value).unwrap();
        let escaped_key = serde_json::to_string("键\":").unwrap();
        let token = |kind| {
            pretty
                .tokens
                .iter()
                .find_map(|(span, found)| (*found == kind).then(|| &pretty.text[span.clone()]))
                .unwrap()
        };
        assert!(pretty.tokens.iter().any(|(span, kind)| {
            *kind == JsonToken::Key && pretty.text[span.clone()] == escaped_key
        }));
        assert_eq!(
            serde_json::from_str::<String>(token(JsonToken::String)).unwrap(),
            long
        );
        let (span, _) = pretty
            .tokens
            .iter()
            .find(|(_, kind)| *kind == JsonToken::String)
            .unwrap();
        assert!(
            pretty
                .index
                .rows_with_offsets(&pretty.text, 0..pretty.index.count)
                .filter(|(start, row)| *start >= span.start && *start + row.len() <= span.end)
                .count()
                >= 2
        );
        assert!(token(JsonToken::Number).starts_with('-'));
        assert_eq!(token(JsonToken::Literal), "true");
    }
}

pub fn show_structured(ui: &mut egui::Ui, value: &serde_json::Value, tree: bool) {
    if tree {
        let mut budget = 400;
        egui::ScrollArea::both()
            .id_salt("json_tree")
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    ui.style_mut().interaction.selectable_labels = false;
                    tree_node(ui, "$", value, &mut budget);
                    if budget == 0 {
                        ui.weak("当前展开的节点已达上限，折叠分支后可查看其他内容。");
                    }
                });
            });
        return;
    }

    // Cache one bounded pretty print per inspector instead of serializing for every repaint.
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::sync::Arc;
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    let digest = hasher.finish();
    let slot = ui.id().with("formatted_json");
    let cached = ui.data_mut(|data| data.get_temp::<(u64, Arc<FormattedJson>)>(slot));
    let content = match cached {
        Some((previous, content)) if previous == digest => content,
        _ => {
            let content = match formatted_json(value) {
                Ok(content) => Arc::new(content),
                Err(error) => {
                    ui.weak(error);
                    return;
                }
            };
            ui.data_mut(|data| data.insert_temp(slot, (digest, content.clone())));
            content
        }
    };
    let scroll = egui::ScrollArea::both()
        .id_salt("pretty_json")
        .auto_shrink([false, false]);
    content.show(ui, scroll, None);
}

struct FormattedJson {
    text: String,
    index: TextRows,
    tokens: Vec<(Range<usize>, JsonToken)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonToken {
    Key,
    String,
    Number,
    Literal,
}

impl JsonToken {
    fn color(self, colors: crate::theme::Palette, dark: bool) -> egui::Color32 {
        match self {
            Self::Key => colors.key,
            Self::String => colors.green,
            Self::Number => colors.warning,
            Self::Literal if dark => egui::Color32::from_rgb(199, 180, 242),
            Self::Literal => egui::Color32::from_rgb(101, 66, 164),
        }
    }
}

pub(super) fn json_editor_layout(
    ui: &egui::Ui,
    text: &dyn egui::TextBuffer,
    wrap_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let text = text.as_str();
    let colors = Theme::current_palette(ui.ctx());
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let mut offset = 0;
    for (token, kind) in json_tokens(text) {
        job.append(
            &text[offset..token.start],
            0.0,
            TextFormat::simple(font.clone(), colors.text),
        );
        let end = token.end;
        job.append(
            &text[token],
            0.0,
            TextFormat::simple(font.clone(), kind.color(colors, ui.visuals().dark_mode)),
        );
        offset = end;
    }
    job.append(&text[offset..], 0.0, TextFormat::simple(font, colors.text));
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

impl FormattedJson {
    fn show(&self, ui: &mut egui::Ui, scroll: egui::ScrollArea, active_row: Option<usize>) {
        let colors = Theme::current_palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let font_id = egui::TextStyle::Monospace.resolve(ui.style());
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let selection = if ui.input(|input| input.has_touch_screen()) {
            egui::Sense::click()
        } else {
            egui::Sense::click_and_drag()
        } - egui::Sense::FOCUSABLE;
        scroll.show_rows(ui, height, self.index.count, |ui, rows| {
            for (row, (start, text)) in rows
                .clone()
                .zip(self.index.rows_with_offsets(&self.text, rows))
            {
                let end = start + text.trim_end_matches(['\r', '\n']).len();
                let background = if Some(row) == active_row {
                    colors.selected
                } else {
                    egui::Color32::TRANSPARENT
                };
                let format = |color| TextFormat {
                    font_id: font_id.clone(),
                    color,
                    background,
                    ..Default::default()
                };
                let mut job = LayoutJob::default();
                let mut position = start;
                let first = self.tokens.partition_point(|(token, _)| token.end <= start);
                for (token, kind) in &self.tokens[first..] {
                    if token.start >= end {
                        break;
                    }
                    let token_start = token.start.max(start);
                    let token_end = token.end.min(end);
                    if position < token_start {
                        job.append(&self.text[position..token_start], 0.0, format(colors.text));
                    }
                    let color = kind.color(colors, dark);
                    job.append(&self.text[token_start..token_end], 0.0, format(color));
                    position = token_end;
                }
                if position < end {
                    job.append(&self.text[position..end], 0.0, format(colors.text));
                } else if start == end {
                    job.append(" ", 0.0, format(colors.text));
                }
                let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                let (id, rect) = ui.allocate_space(galley.size());
                // Extend the hit area without increasing horizontal scroll bounds.
                let mut hit_rect = rect;
                hit_rect.set_right(ui.clip_rect().right().max(rect.right()));
                let response = ui.interact(hit_rect, id, selection);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Label,
                        ui.is_enabled(),
                        galley.text(),
                    )
                });
                egui::text_selection::LabelSelectionState::label_text_selection(
                    ui,
                    &response,
                    rect.left_top(),
                    galley,
                    colors.text,
                    egui::Stroke::NONE,
                );
            }
        });
    }
}

fn json_tokens(text: &str) -> Vec<(Range<usize>, JsonToken)> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut offset = 0;
    while let Some(&byte) = bytes.get(offset) {
        let start = offset;
        offset += 1;
        let kind = match byte {
            b'"' => {
                while let Some(&byte) = bytes.get(offset) {
                    offset += 1;
                    match byte {
                        b'"' => break,
                        b'\\' => offset = (offset + 1).min(bytes.len()),
                        _ => {}
                    }
                }
                if bytes[offset..]
                    .iter()
                    .find(|byte| !byte.is_ascii_whitespace())
                    == Some(&b':')
                {
                    JsonToken::Key
                } else {
                    JsonToken::String
                }
            }
            b'-' | b'0'..=b'9' => {
                while bytes.get(offset).is_some_and(|&byte| {
                    matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                }) {
                    offset += 1;
                }
                JsonToken::Number
            }
            b't' | b'f' | b'n' => {
                while bytes.get(offset).is_some_and(u8::is_ascii_lowercase) {
                    offset += 1;
                }
                JsonToken::Literal
            }
            _ => continue,
        };
        tokens.push((start..offset, kind));
    }
    tokens
}

#[test]
fn json_editor_highlights_keys_and_preserves_incomplete_input() {
    let text = "{\"key\" : false, \"unclosed\\";
    let tokens = json_tokens(text);
    assert!(
        tokens
            .iter()
            .any(|(range, kind)| *kind == JsonToken::Key && &text[range.clone()] == "\"key\"")
    );
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        assert_eq!(
            json_editor_layout(ui, &text.to_owned(), f32::INFINITY).text(),
            text
        );
    });
    output.textures_delta.clear();
}

fn formatted_json(value: &serde_json::Value) -> Result<FormattedJson, String> {
    let mut buffer = CappedJson(Vec::new());
    serde_json::to_writer_pretty(&mut buffer, value)
        .map_err(|_| "格式化视图超过 1 MiB，请切换到树或原始正文。".to_owned())?;
    let text = String::from_utf8(buffer.0).expect("serialized JSON is UTF-8");
    let index = TextRows::new(&text);
    let tokens = json_tokens(&text);
    Ok(FormattedJson {
        text,
        index,
        tokens,
    })
}

struct CappedJson(Vec<u8>);
impl std::io::Write for CappedJson {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + buffer.len() > 1024 * 1024 {
            return Err(std::io::Error::other("Formatted JSON size limit"));
        }
        self.0.extend_from_slice(buffer);
        Ok(buffer.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn tree_node(ui: &mut eframe::egui::Ui, name: &str, value: &serde_json::Value, budget: &mut usize) {
    use eframe::egui;
    use serde_json::Value;
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let bound = |text: &str| text.floor_char_boundary(240);
    let label = if name.len() > 240 {
        format!("{}…", &name[..bound(name)])
    } else {
        name.into()
    };
    let count = match value {
        Value::Object(entries) => Some((entries.len(), "{…}")),
        Value::Array(entries) => Some((entries.len(), "[…]")),
        _ => None,
    };
    ui.push_id(name, |ui| {
        if let Some((size, kind)) = count {
            egui::CollapsingHeader::new(format!("{label}  {kind}  ({size})"))
                .default_open(name == "$")
                .show(ui, |ui| match value {
                    Value::Object(entries) => {
                        for (key, child) in entries {
                            if *budget == 0 {
                                break;
                            }
                            tree_node(ui, key, child, budget);
                        }
                    }
                    Value::Array(entries) => {
                        for (index, child) in entries.iter().enumerate() {
                            if *budget == 0 {
                                break;
                            }
                            tree_node(ui, &index.to_string(), child, budget);
                        }
                    }
                    _ => {}
                })
                .header_response
                .on_hover_cursor(egui::CursorIcon::Default);
        } else {
            let rendered = if let Value::String(text) = value {
                if text.len() > 240 {
                    format!("{:?}…", &text[..bound(text)])
                } else {
                    format!("{text:?}")
                }
            } else {
                value.to_string()
            };
            let colors = crate::theme::Theme::current_palette(ui.ctx());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("{label}:"))
                        .monospace()
                        .color(colors.key),
                );
                let text = egui::RichText::new(rendered).monospace();
                ui.label(if value.is_string() {
                    text.color(colors.green)
                } else {
                    text
                });
            });
        }
    });
}
