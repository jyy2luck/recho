use super::*;

#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub surface: Hsla,
    pub side: Hsla,
    pub chrome: Hsla,
    pub code: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub focus: Hsla,
    pub selected: Hsla,
    pub ok: Hsla,
    pub bad: Hsla,
    pub warning: Hsla,
    pub key: Hsla,
    pub hover: Hsla,
    pub tab_hover: Hsla,
}

impl Colors {
    pub(super) fn is_dark(window: &Window) -> bool {
        THEME.with_borrow(|theme| match theme["appearance"].as_str() {
            Some("dark") => true,
            Some("light") => false,
            _ => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        })
    }

    pub(super) fn new(window: &Window) -> Self {
        let dark = Self::is_dark(window);
        THEME.with_borrow(|theme| Self::palette(theme["color"].as_str().unwrap_or_default(), dark))
    }

    pub(super) fn palette(name: &str, dark: bool) -> Self {
        // These values come from the WebView theme in Recho 0.1.0.
        // Surface, sidebar, chrome, code, border, text, muted, focus, selection,
        // success, danger, warning, syntax/links.
        let [
            surface,
            side,
            chrome,
            code,
            line,
            text,
            muted,
            focus,
            selected,
            ok,
            bad,
            warning,
            key,
        ] = match (name, dark) {
            ("green", false) => [
                0xfbfdf9, 0xf2f7f1, 0xedf4ed, 0xf5f9f3, 0xceddce, 0x1d362b, 0x4e6659, 0x22634c,
                0xdcece0, 0x21654a, 0xa13043, 0x7e5108, 0x325a85,
            ],
            ("green", true) => [
                0x14221b, 0x1b2a23, 0x1b2a22, 0x1a2b23, 0x354c3e, 0xebf5ed, 0xa8c3b2, 0xa6e0b6,
                0x284536, 0x9bdab3, 0xffa4ad, 0xecc681, 0xadc9ef,
            ],
            ("blue", false) => [
                0xfcfdff, 0xf7faff, 0xf0f5fa, 0xf2f6fb, 0xd1deea, 0x152d48, 0x4d637b, 0x1b5295,
                0xdceaf9, 0x1c6749, 0xa4314d, 0x7d510b, 0x305a9a,
            ],
            ("blue", true) => [
                0x141f30, 0x192739, 0x182435, 0x1c2b40, 0x31445c, 0xecf4ff, 0xa9bfd6, 0xa0cdff,
                0x213c58, 0x8bd5b4, 0xff9fb1, 0xefc77e, 0xafcaff,
            ],
            ("purple", false) => [
                0xfbfafe, 0xf5f2fa, 0xeeecf7, 0xf3f0f9, 0xdad2e7, 0x2a2237, 0x5f546d, 0x6542a4,
                0xe7ddf5, 0x216648, 0xa52c37, 0x795100, 0x31578b,
            ],
            ("purple", true) => [
                0x191620, 0x211c2a, 0x261f31, 0x241d2e, 0x3f354f, 0xf1edf8, 0xbfb4cf, 0xc7b4f2,
                0x392c53, 0x98d8ae, 0xff9498, 0xeac681, 0xadcbf5,
            ],
            ("berry", false) => [
                0xfdf9fa, 0xf8f0f3, 0xf2e8ec, 0xf8eef1, 0xe1cfd6, 0x33232b, 0x685560, 0x8a3558,
                0xf0dbe4, 0x216648, 0xa52c37, 0x795100, 0x31578b,
            ],
            ("berry", true) => [
                0x1d1518, 0x251a1f, 0x2b1e24, 0x291d22, 0x4b343f, 0xf8edf0, 0xcbb6be, 0xe8a4ba,
                0x452b36, 0x98d8ae, 0xff9498, 0xeac681, 0xadcbf5,
            ],
            ("orange", false) => [
                0xfffdfa, 0xfaf6f0, 0xf7f2eb, 0xf9f4ee, 0xded4c8, 0x2a231d, 0x675b50, 0x9b4317,
                0xf4e1d1, 0x216344, 0xa32f3e, 0x855500, 0x31588a,
            ],
            ("orange", true) => [
                0x1e1c1a, 0x221f1d, 0x26221f, 0x29241f, 0x413933, 0xf3eae0, 0xbdb0a3, 0xffab79,
                0x3d2c23, 0x93d3aa, 0xff9ea2, 0xe2c27d, 0xaac6f0,
            ],
            (_, false) => [
                0xfcfcfc, 0xf4f4f4, 0xeeeeee, 0xf7f7f7, 0xd5d5d5, 0x262626, 0x575757, 0x121212,
                0xe2e2e2, 0x216648, 0xa52c37, 0x795100, 0x31578b,
            ],
            (_, true) => [
                0x121212, 0x191919, 0x212121, 0x1c1c1c, 0x383838, 0xe8e8e8, 0xb5b5b5, 0xf9f9f9,
                0x323232, 0x98d8ae, 0xff9498, 0xeac681, 0xadcbf5,
            ],
        }
        .map(|color| Hsla::from(rgb(color)));
        Self {
            surface,
            side,
            chrome,
            code,
            line,
            text,
            muted,
            focus,
            selected,
            ok,
            bad,
            warning,
            key,
            hover: surface.blend(selected.opacity(0.6)),
            tab_hover: chrome.blend(white().opacity(if dark { 0.04 } else { 0.4 })),
        }
    }
}
