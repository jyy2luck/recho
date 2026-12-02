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
}
