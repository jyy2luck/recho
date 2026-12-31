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
    pub switch: Hsla,
    pub nav_active: Hsla,
    pub nav_text: Hsla,
    pub ok: Hsla,
    pub json: [Hsla; 4],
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
        THEME.with_borrow(|theme| {
            Self::palette(
                theme[if dark { "dark_theme" } else { "light_theme" }]
                    .as_str()
                    .unwrap_or_default(),
                dark,
            )
        })
    }

    pub(super) fn palette(name: &str, dark: bool) -> Self {
        Self::config(name, dark).1
    }
    pub(super) fn config(
        name: &str,
        dark: bool,
    ) -> (std::rc::Rc<gpui_kit::component::ThemeConfig>, Self) {
        THEMES.with(|all| {
            all.iter()
                .find(|(cfg, _)| cfg.name.as_ref() == name && cfg.mode.is_dark() == dark)
                .unwrap_or_else(|| {
                    all.iter()
                        .find(|(cfg, _)| {
                            cfg.name.as_ref() == if dark { "Hybrid Dark" } else { "Aurora Light" }
                        })
                        .unwrap()
                })
                .clone()
        })
    }
}

// GPUI Kit 1.2.0, upstream themes/*.json at 418ca9386eed10fc33e1d2bf778fb987180366b5.
type Palette = (std::rc::Rc<gpui_kit::component::ThemeConfig>, Colors);
thread_local! {
    pub(super) static THEMES: Vec<Palette> = bundled_themes();
}

fn luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b) + 0.05
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let ratio = luminance(a) / luminance(b);
    ratio.max(1. / ratio)
}

fn readable(color: Hsla, bg: Hsla) -> Hsla {
    ensure_contrast(color, bg, 4.5)
}

// Keep hue and saturation. Find the smallest lightness change that meets the target.
pub(super) fn ensure_contrast(mut color: Hsla, bg: Hsla, target: f32) -> Hsla {
    color.a = 1.;
    if contrast(color, bg) >= target {
        return color;
    }
    let mut low = color.l;
    let mut high = if luminance(bg) > 0.229 { 0. } else { 1. };
    for _ in 0..12 {
        color.l = (low + high) / 2.;
        if contrast(color, bg) >= target + 0.02 {
            high = color.l
        } else {
            low = color.l
        }
    }
    color.l = high;
    color
}

fn bundled_themes() -> Vec<Palette> {
    use gpui_kit::component::{Theme, ThemeSet};
    let set: ThemeSet =
        serde_json::from_str(include_str!("themes.json")).expect("bundled Kit themes");
    set.themes
        .into_iter()
        .map(|cfg| {
            let cfg = std::rc::Rc::new(cfg);
            let mut theme = Theme::default();
            theme.apply_config(&cfg);
            let c = theme.colors;
            let hover = c.background.blend(c.list_hover);
            let mut selected = c.background.blend(c.list_active);
            // Some Kit palettes use a nearly transparent selection on a tinted sidebar.
            for _ in 0..12 {
                if [hover, c.sidebar, c.background]
                    .iter()
                    .all(|&base| contrast(selected, base) >= 1.14)
                {
                    break;
                }
                selected = selected.blend(c.foreground.opacity(0.04));
            }
            let bg = [c.background, c.sidebar, c.tab_bar, selected]
                .into_iter()
                .min_by(|a, b| contrast(*a, c.foreground).total_cmp(&contrast(*b, c.foreground)))
                .unwrap();
            let json = if cfg.mode.is_dark() {
                [0x91b8df, 0x78b892, 0xe2af76, 0xc7b4f2]
            } else {
                [0x315a91, 0x28734d, 0xa15c18, 0x7952a3]
            }
            .map(|hex| readable(rgb(hex).into(), bg));
            let focus = readable(c.primary, bg);
            let switch = [selected, c.sidebar, hover, c.background].into_iter().fold(
                c.background
                    .blend(c.switch.blend(focus.opacity(0.4)).opacity(0.5)),
                |track, surface| ensure_contrast(track, surface, 1.5),
            );
            let nav_active = if contrast(c.sidebar_primary, c.sidebar) >= 3. {
                c.sidebar_primary
            } else {
                readable(c.sidebar_primary, c.sidebar)
            };
            (
                cfg,
                Colors {
                    surface: c.background,
                    side: c.sidebar,
                    chrome: c.tab_bar,
                    code: c.background,
                    line: c.border,
                    text: c.foreground,
                    muted: c.muted_foreground,
                    focus,
                    selected,
                    switch,
                    nav_active,
                    nav_text: readable(c.sidebar_primary_foreground, nav_active),
                    ok: json[1],
                    json,
                    bad: c.danger,
                    warning: c.warning,
                    key: readable(c.link, bg),
                    hover,
                    tab_hover: ensure_contrast(c.tab_bar.blend(c.list_hover), c.tab_bar, 1.1),
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Colors, THEMES, contrast};
    #[test]
    fn readable_accents() {
        THEMES.with(|all| {
            for (cfg, c) in all {
                assert!(contrast(c.tab_hover, c.chrome) >= 1.1, "{}", cfg.name);
                for bg in [c.surface, c.side, c.chrome, c.selected] {
                    for fg in [c.focus, c.key].into_iter().chain(c.json) {
                        assert!(
                            contrast(fg, bg) >= 4.5,
                            "{} {:?} {:?} {}",
                            cfg.name,
                            fg,
                            bg,
                            contrast(fg, bg)
                        );
                    }
                }
                assert!(
                    contrast(c.selected, c.hover) >= 1.13
                        && contrast(c.selected, c.side) >= 1.13
                        && contrast(c.nav_active, c.side) >= 3.
                        && contrast(c.nav_active, c.nav_text) >= 4.5,
                    "{}",
                    cfg.name
                );
                for bg in [c.selected, c.side, c.hover, c.surface] {
                    assert!(contrast(c.switch, bg) >= 1.5, "{}", cfg.name);
                }
            }
        });
    }
    #[test]
    fn bundled_themes_resolve_by_name_and_mode() {
        THEMES.with(|all| {
            assert_eq!(all.len(), 36);
            for (cfg, _) in all {
                assert_eq!(
                    Colors::config(&cfg.name, cfg.mode.is_dark()).0.name,
                    cfg.name
                );
            }
            assert_eq!(Colors::config("", true).0.name, "Hybrid Dark");
            assert_eq!(Colors::config("", false).0.name, "Aurora Light");
        });
    }
}
