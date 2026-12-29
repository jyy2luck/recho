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
                            cfg.name.as_ref() == if dark { "Ayu Dark" } else { "Ayu Light" }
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
                    focus: c.primary,
                    selected: c.background.blend(c.list_active),
                    ok: c.success,
                    bad: c.danger,
                    warning: c.warning,
                    key: c.link,
                    hover: c.background.blend(c.list_hover),
                    tab_hover: c.tab_bar.blend(c.list_hover),
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Colors, THEMES};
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
            assert_eq!(Colors::config("", true).0.name, "Ayu Dark");
            assert_eq!(Colors::config("", false).0.name, "Ayu Light");
        });
    }
}
