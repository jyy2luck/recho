use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use eframe::egui::{self, Color32, FontId, TextBuffer, TextFormat, text::LayoutJob};

#[derive(Clone, Copy)]
enum Ink {
    Text,
    Url,
    File,
    Host,
    Request,
    Response,
    Include,
    Exclude,
    Pattern,
    Comment,
    Keyword,
    String,
    Number,
}

impl Ink {
    fn color(self, dark: bool, plain: Color32) -> Color32 {
        // The reference URL color is darkened in light mode for legibility.
        let (light, night) = match self {
            Self::Text => return plain,
            Self::Url => (0xb64010, 0xffa570),
            Self::File => (0x3b00a8, 0xc5a3ff),
            Self::Host => (0x116644, 0x8edad0),
            Self::Request => (0x0055aa, 0x91caff),
            Self::Response => (0x227722, 0x90d885),
            Self::Include => (0x221199, 0xb4afff),
            Self::Exclude => (0xaa2222, 0xff9696),
            Self::Pattern => (0x0033cc, 0xefa6e1),
            Self::Comment => (0xaa5500, 0xc5aa8e),
            Self::Keyword => (0x2359a4, 0x91caff),
            Self::String => (0x116644, 0x8edad0),
            Self::Number => (0x6542a4, 0xc7b4f2),
        };
        let rgb: u32 = if dark { night } else { light };
        let [_, red, green, blue] = rgb.to_be_bytes();
        Color32::from_rgb(red, green, blue)
    }
}

fn token_ink(token: &str) -> Ink {
    if let Some((scheme, _)) = token.split_once("://") {
        return match scheme {
            "http" | "https" | "ws" | "wss" | "tunnel" => Ink::Url,
            "host" => Ink::Host,
            "reqHeaders" => Ink::Request,
            "resHeaders" | "replaceStatus" => Ink::Response,
            "includeFilter" => Ink::Include,
            "excludeFilter" | "lineProps" => Ink::Exclude,
            "file" | "statusCode" => Ink::File,
            s if s.starts_with(['$', '^']) => Ink::Pattern,
            _ => Ink::Text,
        };
    }
    if token.starts_with(['$', '^', '*']) {
        return Ink::Pattern;
    }
    if token.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
        || token.parse::<SocketAddr>().is_ok()
    {
        return Ink::Host;
    }
    let windows_path = token
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && matches!(token.as_bytes().get(1..3), Some(b":\\" | b":/"));
    if windows_path
        || token.starts_with('/') && !token.starts_with("//")
        || token.starts_with(r"\\")
        || token.starts_with(['{', '(', '<'])
    {
        return Ink::File;
    }
    Ink::Text
}

fn highlight(text: &str, font: FontId, plain: Color32, dark: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut append = |s: &str, ink: Ink| {
        if !s.is_empty() || text.is_empty() {
            job.append(
                s,
                0.0,
                TextFormat::simple(font.clone(), ink.color(dark, plain)),
            );
        }
    };
    let mut embedded = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("```") && (!embedded || trimmed == "```") {
            embedded = !embedded;
            append(line, Ink::File);
            continue;
        }
        if embedded {
            append(line, Ink::Text);
            continue;
        }
        let (code, comment) = line.split_at(line.find('#').unwrap_or(line.len()));
        let mut start = 0;
        for token in code.split_whitespace() {
            let leading = code[start..].len() - code[start..].trim_start().len();
            append(&code[start..start + leading], Ink::Text);
            append(token, token_ink(token));
            start += leading + token.len();
        }
        append(&code[start..], Ink::Text);
        if !comment.is_empty() {
            append(comment, Ink::Comment);
        }
    }
    if text.is_empty() {
        append("", Ink::Text);
    }
    job
}

pub(super) fn layout(ui: &egui::Ui, buf: &dyn TextBuffer, wrap_width: f32) -> Arc<egui::Galley> {
    layout_for(ui, buf, wrap_width, highlight)
}

pub(super) fn numbered_editor(
    ui: &mut egui::Ui,
    line_count: usize,
    editor: egui::TextEdit<'_>,
) -> egui::text_edit::TextEditOutput {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let output = ui
        .horizontal_top(|ui| {
            let width = (line_count.max(1).ilog10() + 2) as f32 * font.size;
            ui.add_space(width);
            editor.desired_width(f32::INFINITY).show(ui)
        })
        .inner;
    let mut line = 1usize;
    let mut first_row = true;
    for row in &output.galley.rows {
        let rect = row.rect().translate(output.galley_pos.to_vec2());
        if first_row && ui.clip_rect().y_range().intersects(rect.y_range()) {
            ui.painter().text(
                egui::pos2(output.response.rect.left() - 5.0, rect.top()),
                egui::Align2::RIGHT_TOP,
                line,
                font.clone(),
                ui.visuals().weak_text_color(),
            );
        }
        first_row = row.ends_with_newline;
        if first_row {
            line += 1;
        }
    }
    output
}

pub(super) fn script_editor(
    ui: &mut egui::Ui,
    text: &mut String,
    python: bool,
    rows: usize,
    min_height: f32,
) -> egui::Response {
    let line_count = text.lines().count();
    let mut layouter = |ui: &egui::Ui, buf: &dyn TextBuffer, wrap_width| {
        layout_for(ui, buf, wrap_width, |text, font, plain, dark| {
            highlight_script(text, font, plain, dark, python)
        })
    };
    let editor = egui::TextEdit::multiline(text)
        .frame(crate::theme::Theme::current_palette(ui.ctx()).input_frame())
        .font(egui::TextStyle::Monospace)
        .desired_rows(rows)
        .min_size(egui::vec2(0.0, min_height))
        .layouter(&mut layouter);
    let response = numbered_editor(ui, line_count, editor).response.response;
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(if python {
            "Python 源码"
        } else {
            "JavaScript 源码"
        });
    });
    response
}

fn layout_for(
    ui: &egui::Ui,
    buf: &dyn TextBuffer,
    wrap_width: f32,
    highlight: impl FnOnce(&str, FontId, Color32, bool) -> LayoutJob,
) -> Arc<egui::Galley> {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let line_height = ui.fonts_mut(|f| f.row_height(&font)) + ui.spacing().extra_text_line_spacing;
    let mut job = highlight(
        buf.as_str(),
        font,
        ui.visuals().text_color(),
        ui.visuals().dark_mode,
    );
    job.wrap.max_width = wrap_width;
    job.keep_trailing_whitespace = true;
    for section in &mut job.sections {
        section.format.line_height = Some(line_height);
    }
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

fn highlight_script(
    text: &str,
    font: FontId,
    plain: Color32,
    dark: bool,
    python: bool,
) -> LayoutJob {
    let keywords = if python {
        "False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield"
    } else {
        "async await break case catch class const continue debugger default delete do else export extends false finally for function if import in instanceof let new null of return static super switch this throw true try typeof undefined var void while with yield"
    };
    let mut job = LayoutJob::default();
    if text.is_empty() {
        job.append("", 0.0, TextFormat::simple(font.clone(), plain));
    }
    let mut remaining = text;
    while let Some(first) = remaining.chars().next() {
        let (length, ink) = if (python && first == '#') || (!python && remaining.starts_with("//"))
        {
            (
                remaining.find('\n').unwrap_or(remaining.len()),
                Ink::Comment,
            )
        } else if !python && remaining.starts_with("/*") {
            (
                remaining[2..]
                    .find("*/")
                    .map_or(remaining.len(), |end| end + 4),
                Ink::Comment,
            )
        } else if matches!(first, '\'' | '"') || (!python && first == '`') {
            (quoted_length(remaining, first, python), Ink::String)
        } else if first.is_ascii_digit()
            || (first == '.' && remaining.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        {
            (number_length(remaining, python), Ink::Number)
        } else if first.is_alphabetic() || first == '_' || (!python && first == '$') {
            let identifier = remaining.trim_start_matches(|ch: char| {
                ch.is_alphanumeric() || ch == '_' || (!python && ch == '$')
            });
            let length = remaining.len() - identifier.len();
            let word = &remaining[..length];
            if let Some(quote @ ('\'' | '"')) = identifier.chars().next()
                && python
                && matches!(
                    word.to_ascii_lowercase().as_str(),
                    "r" | "u" | "f" | "b" | "br" | "rb" | "fr" | "rf" | "t" | "tr" | "rt"
                )
            {
                (
                    length + quoted_length(identifier, quote, python),
                    Ink::String,
                )
            } else {
                let ink = if keywords
                    .split_ascii_whitespace()
                    .any(|keyword| keyword == word)
                {
                    Ink::Keyword
                } else {
                    Ink::Text
                };
                (length, ink)
            }
        } else {
            (first.len_utf8(), Ink::Text)
        };
        let color = ink.color(dark, plain);
        if let Some(section) = job.sections.last_mut()
            && section.format.color == color
        {
            job.text.push_str(&remaining[..length]);
            section.byte_range.end = job.text.len().into();
        } else {
            job.append(
                &remaining[..length],
                0.0,
                TextFormat::simple(font.clone(), color),
            );
        }
        remaining = &remaining[length..];
    }
    job
}

// shortcut: interpolation and JavaScript regex syntax need a language parser for nested highlighting.
fn quoted_length(text: &str, quote: char, python: bool) -> usize {
    let bytes = text.as_bytes();
    let triple = python
        && bytes
            .get(..3)
            .is_some_and(|start| start == [quote as u8; 3]);
    let delimiter = if triple { 3 } else { 1 };
    let mut index = delimiter;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if bytes.get(index..index + delimiter) == bytes.get(..delimiter) {
            return index + delimiter;
        }
        if byte == b'\n' && !triple && quote != '`' {
            return index;
        }
        index += 1;
    }
    text.len()
}

fn number_length(text: &str, python: bool) -> usize {
    let digits = |ch: char| ch.is_ascii_digit() || ch == '_';
    let mut rest = if let Some(prefix) = text
        .get(..2)
        .filter(|prefix| matches!(*prefix, "0x" | "0X" | "0o" | "0O" | "0b" | "0B"))
    {
        text[prefix.len()..].trim_start_matches(|ch: char| ch.is_ascii_hexdigit() || ch == '_')
    } else {
        let rest = text.trim_start_matches(digits);
        let rest = rest
            .strip_prefix('.')
            .map_or(rest, |fraction| fraction.trim_start_matches(digits));
        rest.strip_prefix(['e', 'E']).map_or(rest, |exponent| {
            exponent
                .strip_prefix(['+', '-'])
                .unwrap_or(exponent)
                .trim_start_matches(digits)
        })
    };
    rest = if python {
        rest.strip_prefix(['j', 'J']).unwrap_or(rest)
    } else {
        rest.strip_prefix('n').unwrap_or(rest)
    };
    text.len() - rest.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_colors_preserve_the_editable_source() {
        let url = "https://api-pan.xunlei.com/drive/v1/share?page_token";
        let path = r"d:\responses\rn分享详情.json";
        let text = format!("{url}\t{path}  # 注释\r\n");
        for dark in [false, true] {
            let plain = if dark { Color32::WHITE } else { Color32::BLACK };
            let job = highlight(&text, FontId::monospace(14.0), plain, dark);
            assert_eq!(job.text, text);
            let color_at = |token: &str| {
                let offset = job.text.find(token).unwrap().into();
                job.sections
                    .iter()
                    .find(|s| s.byte_range.contains(&offset))
                    .unwrap()
                    .format
                    .color
            };
            assert_ne!(color_at(url), color_at(path));
            assert_ne!(color_at(path), color_at("#"));
            if dark {
                assert_eq!(color_at(url), Color32::from_rgb(255, 165, 112));
            } else {
                assert_eq!(color_at(url), Color32::from_rgb(182, 64, 16));
                assert_eq!(color_at("分享"), Color32::from_rgb(59, 0, 168));
            }
        }
    }

    #[test]
    fn script_layout_colors_tokens_without_changing_the_source() {
        for (python, keyword, number, string, comment, text) in [
            (
                true,
                "return",
                "1.25e-3",
                "r'''你好#\ntext'''",
                "# comment",
                "def hook():\n  return 1.25e-3, r'''你好#\ntext''' # comment\n",
            ),
            (
                false,
                "return",
                "0xABCn",
                "`https://你好`",
                "/* comment\nmore */",
                "function hook() { return [0xABCn, `https://你好`] /* comment\nmore */ }",
            ),
        ] {
            let job =
                highlight_script(text, FontId::monospace(14.0), Color32::BLACK, false, python);
            assert_eq!(job.text, text);
            for (token, ink) in [
                (keyword, Ink::Keyword),
                (number, Ink::Number),
                (string, Ink::String),
                (comment, Ink::Comment),
            ] {
                let start = text.find(token).unwrap();
                let section = job
                    .sections
                    .iter()
                    .find(|section| section.byte_range.contains(&start.into()))
                    .unwrap();
                assert!(
                    section
                        .byte_range
                        .contains(&(start + token.len() - 1).into())
                );
                assert_eq!(section.format.color, ink.color(false, Color32::BLACK));
            }
        }
    }
}
