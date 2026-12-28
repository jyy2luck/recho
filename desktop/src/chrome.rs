use super::*;
use gpui_kit::component::{Theme, ThemeMode, dialog::Dialog};

pub(super) fn style_dialog(dialog: Dialog, w: &Window, cx: &mut App, settings: bool) -> Dialog {
    let c = Colors::new(w);
    let overlay = black().opacity(if settings { 1. / 3. } else { 0.4 });
    if Theme::global(cx).overlay != overlay {
        Theme::global_mut(cx).colors.overlay = overlay;
    }
    dialog
        .bg(if settings { c.surface } else { c.side })
        .rounded(px(8.))
}

pub(super) fn workspace_dialog(
    dialog: Dialog,
    title: &'static str,
    w: &Window,
    cx: &mut App,
) -> Dialog {
    use gpui_kit::component::WindowExt;
    let c = Colors::new(w);
    style_dialog(dialog, w, cx, false)
        .p_0()
        .gap_0()
        .bg(c.chrome)
        .on_ok(|_, _, _| false)
        .close_button(false)
        .centered()
        .entrance(gpui_kit::component::dialog::DialogEntrance::None)
        .overlay(true)
        .title(
            div()
                .flex()
                .items_center()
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
                    Button::new("dialog-close")
                        .small()
                        .w(px(34.))
                        .h(px(28.))
                        .child(glyph("\u{e5cd}"))
                        .tooltip(tr("关闭"))
                        .accessibility_label(tr("关闭"))
                        .on_click(|_, w, cx| w.close_dialog(cx)),
                ),
        )
        .footer(
            div()
                .flex()
                .items_center()
                .justify_end()
                .py(px(8.))
                .pr(px(22.))
                .child(
                    crate::settings::btn("关闭")
                        .h(px(26.))
                        .on_click(|_, w, cx| w.close_dialog(cx)),
                ),
        )
}

pub(super) fn source_editor(
    state: &Entity<gpui_kit::component::input::EditorState>,
    c: Colors,
) -> gpui_kit::component::input::Editor {
    use gpui_kit::component::input::{Editor, GutterStyle};
    Editor::new(state)
        .font_family(CODE)
        .text_size(px(12.))
        .line_height(px(20.))
        .rounded(px(5.))
        .bg(c.surface)
        .gutter_style(
            GutterStyle::default()
                .with_gap(px(8.))
                .with_line_number_font_family(CODE)
                .with_line_number_font_size(px(12.))
                .with_line_number_color(c.muted)
                .with_active_line_number_color(c.muted),
        )
}

pub(super) fn form_row(label: &'static str, field: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap(px(8.))
        .min_w_0()
        .child(div().w(relative(0.35)).child(tr(label)))
        .child(div().flex_1().min_w_0().child(field))
}

pub(super) fn menu_item(
    label: impl Into<SharedString>,
    disabled: bool,
    shortcut: Option<String>,
) -> PopupMenuItem {
    icon_menu_item("", label, disabled, shortcut)
}

pub(super) fn icon_menu_item(
    icon: &'static str,
    label: impl Into<SharedString>,
    disabled: bool,
    shortcut: Option<String>,
) -> PopupMenuItem {
    menu_row(label.into(), disabled, shortcut, Some(icon))
}

pub(super) fn check_menu_item(label: &'static str, checked: bool, disabled: bool) -> PopupMenuItem {
    icon_menu_item(
        if checked { "\u{e834}" } else { "\u{e835}" },
        tr(label),
        disabled,
        None,
    )
}

pub(super) fn capture_menu_item(label: &'static str, disabled: bool) -> PopupMenuItem {
    menu_row(label.into(), disabled, None, None)
}

fn menu_row(
    label: SharedString,
    disabled: bool,
    shortcut: Option<String>,
    icon: Option<&'static str>,
) -> PopupMenuItem {
    let name = label.clone();
    PopupMenuItem::element(move |w, _| {
        let c = Colors::new(w);
        div()
            .flex()
            .flex_1()
            .items_center()
            // PopupMenu already adds a 2px gap and 8px horizontal padding.
            .h(px(if icon.is_none() { 27. } else { 28. }))
            .text_size(px(13.))
            .when_some(icon, |el, icon| {
                el.pr(px(10.)).child(
                    glyph(icon)
                        .w(px(20.))
                        .flex_none()
                        .when(icon == "\u{e834}", |el| el.text_color(c.focus))
                        .when(icon == "\u{e835}", |el| el.text_color(c.muted)),
                )
            })
            .child(div().flex_1().child(label.clone()))
            .when_some(shortcut.clone(), |e, text| {
                e.child(div().ml(px(12.)).text_color(c.muted).child(text))
            })
    })
    .accessibility_label(name)
    .disabled(disabled)
}

impl Colors {
    pub(super) fn apply(w: &mut Window, cx: &mut App) {
        let c = Self::new(w);
        let mode = if Self::is_dark(w) {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        if Theme::global(cx).mode != mode {
            Theme::change(mode, Some(w), cx);
        }
        c.apply_to(Theme::global_mut(cx));
        Theme::sync_base(cx);
    }

    fn apply_to(self, theme: &mut Theme) {
        let c = self;
        theme.font_family = "Geist".into();
        theme.radius = px(5.);
        let colors = &mut theme.colors;
        colors.background = c.surface;
        colors.foreground = c.text;
        colors.muted_foreground = c.muted;
        colors.border = c.line;
        colors.input = c.line;
        colors.ring = c.focus;
        colors.primary = c.focus;
        colors.primary_foreground = c.focus;
        colors.accent = c.hover;
        colors.accent_foreground = c.text;
        colors.button = c.chrome;
        colors.button_hover = c.hover;
        colors.button_active = c.selected;
        colors.button_foreground = c.text;
        colors.button_primary = c.focus;
        colors.button_primary_foreground = c.surface;
        colors.button_primary_hover = c.focus.blend(c.surface.opacity(0.08));
        colors.button_primary_active = colors.button_primary_hover;
        colors.button_secondary = c.chrome;
        colors.button_secondary_foreground = c.text;
        colors.button_secondary_hover = c.hover;
        colors.button_secondary_active = c.selected;
        colors.button_danger = c.bad;
        colors.button_danger_foreground = c.surface;
        colors.button_danger_hover = c.bad.blend(c.surface.opacity(0.08));
        colors.button_danger_active = colors.button_danger_hover;
        colors.secondary_active = c.selected;
        colors.secondary_foreground = c.text;
        colors.selection = c.key.opacity(0.24);
        colors.caret = c.text;
        colors.link = c.key;
        colors.link_hover = c.key;
        colors.link_active = c.key;
        colors.list_active = c.selected;
        colors.list_active_border = c.focus;
        colors.list_hover = c.hover;
        colors.list_highlight_foreground = c.focus;
        colors.popover = c.side;
        colors.popover_foreground = c.text;
        colors.danger = c.bad;
        colors.success = c.ok;
        colors.warning = c.warning;
        colors.overlay = black().opacity(0.4);
        theme.tokens = theme.colors.into();
        // Checkbox fill is the selection color, while the check and border use the accent.
        theme.tokens.primary.background = c.selected.into();

        let editor = &mut std::sync::Arc::make_mut(&mut theme.highlight_theme).style;
        editor.editor_background = Some(c.surface);
        editor.editor_foreground = Some(c.text);
        editor.editor_line_number = Some(c.muted);
        editor.editor_active_line_number = Some(c.muted);
        editor.editor_gutter_background = Some(c.chrome);
    }
}

pub(super) fn nav_icon(kind: &str, icon: &'static str, c: Colors) -> Div {
    let frame = div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center();
    let outline = div()
        .relative()
        .size(px(14.))
        .rounded(px(2.))
        .border_1()
        .border_color(c.text);
    let line = |x, y, width, height| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .h(px(height))
            .bg(c.text)
    };
    frame.child(match kind {
        "rules" => outline
            .child(line(7., 3., 4., 1.))
            .child(line(7., 7., 4., 1.))
            .child(line(2., 7., 4., 1.))
            .child(
                glyph("\u{e5ca}")
                    .absolute()
                    .left_0()
                    .top_0()
                    .text_size(px(7.))
                    .line_height(px(7.)),
            ),
        "resources" => outline
            .h(px(12.))
            .child(line(0., 3., 12., 1.))
            .child(line(4., 6., 4., 1.)),
        "templates" => outline
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(2.))
                    .w(px(8.))
                    .h(px(7.))
                    .border_1()
                    .border_color(c.text),
            )
            .child(line(6., 4., 1., 6.)),
        _ => glyph(icon),
    })
}

#[derive(Default)]
pub(super) struct Sidebar {
    pub width: Option<f32>,
    pub scroll: ScrollHandle,
}
impl Sidebar {
    pub fn width(&self) -> f32 {
        self.width.unwrap_or(260.)
    }
    pub fn resize(&mut self, delta: f32) {
        self.width = Some((self.width() + delta).clamp(180., 400.))
    }
}

struct Resize {
    id: &'static str,
    last: Cell<Pixels>,
}
pub(super) struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

// Keep the drag hit area separate from the middle button, even when collapsed.
pub(super) fn divider<V: 'static>(
    id: &'static str,
    horizontal: bool,
    expanded: bool,
    label: String,
    c: Colors,
    resize: impl Fn(&mut V, f32) + Copy + 'static,
    toggle: impl Fn(&mut V) + 'static,
    cx: &mut Context<V>,
) -> Div {
    let compact = id == "catalog-divider";
    let backwards = expanded == (id == "sidebar" || compact);
    let arrow = match (horizontal, backwards) {
        (false, true) => "\u{e5cb}",
        (false, false) => "\u{e5cc}",
        (true, true) => "\u{e5ce}",
        (true, false) => "\u{e5cf}",
    };
    let coordinate = move |pos: Point<Pixels>| if horizontal { pos.y } else { pos.x };
    div()
        .flex_none()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .bg(c.chrome)
        .map(|el| {
            if compact {
                el.w(px(0.)).h_full()
            } else if horizontal {
                el.h(px(16.)).w_full().border_y_1()
            } else {
                el.w(px(16.)).h_full().border_x_1()
            }
        })
        .border_color(c.line)
        .when(expanded, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .map(|el| {
                        if horizontal {
                            el.top(relative(0.5))
                        } else {
                            el.left(relative(0.5))
                        }
                    })
                    .child(
                        gpui_kit::component::resizable::resize_handle(
                            id,
                            if horizontal {
                                Axis::Vertical
                            } else {
                                Axis::Horizontal
                            },
                        )
                        .focusable()
                        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                            let delta = match (horizontal, e.keystroke.key.as_str()) {
                                (true, "up") | (false, "left") => -12.,
                                (true, "down") | (false, "right") => 12.,
                                _ => return,
                            };
                            resize(v, delta);
                            cx.stop_propagation();
                            cx.notify()
                        }))
                        .on_drag(
                            Resize {
                                id,
                                last: Cell::new(px(0.)),
                            },
                            move |drag, _, w, cx| {
                                drag.last.set(coordinate(w.mouse_position()));
                                cx.new(|_| Empty)
                            },
                        )
                        .on_drag_move::<Resize>(cx.listener(
                            move |v, e: &DragMoveEvent<Resize>, _, cx| {
                                let drag = e.drag(cx);
                                if drag.id != id {
                                    return;
                                }
                                let pos = coordinate(e.event.position);
                                resize(v, (pos - drag.last.replace(pos)).into());
                                cx.notify()
                            },
                        )),
                    ),
            )
        })
        .child(
            Button::new((
                "pane-toggle",
                if compact {
                    2usize
                } else if id == "sidebar" {
                    0
                } else {
                    1
                },
            ))
            .xsmall()
            .occlude()
            .map(|button| {
                if compact {
                    button.w(px(12.)).h(px(34.))
                } else if horizontal {
                    button.w(px(34.)).h_full()
                } else {
                    button.h(px(34.)).w_full()
                }
            })
            .p_0()
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(glyph(arrow).text_size(px(12.)).line_height(px(12.)))
            .on_click(cx.listener(move |v, _, _, cx| {
                toggle(v);
                cx.notify()
            }))
            .map(|button| {
                if compact {
                    div()
                        .flex_none()
                        .opacity(0.)
                        .hover(|s| s.opacity(1.))
                        .in_focus(|s| s.opacity(1.))
                        .child(button)
                        .into_any_element()
                } else {
                    button.into_any_element()
                }
            }),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn primary_button_and_checkbox_use_distinct_theme_backgrounds() {
        let c = super::Colors::palette("purple", true);
        let mut theme = super::Theme::default();
        c.apply_to(&mut theme);
        assert_eq!(theme.tokens.button_primary.background, c.focus.into());
        assert_eq!(theme.colors.button_primary_foreground, c.surface);
        assert_eq!(theme.tokens.primary.background, c.selected.into());
        assert_eq!(theme.colors.primary_foreground, c.focus);
        assert_eq!(theme.tokens.accent.background, c.hover.into());
    }

    #[test]
    fn terminal_quoting() {
        assert_eq!(super::command_value("A", "a'b", true), "$env:A = 'a''b'");
        assert_eq!(
            super::command_value("A", "a'b", false),
            "export A='a'\"'\"'b'"
        );
    }
    #[test]
    fn independent_sidebar_limits() {
        let mut a = super::Sidebar::default();
        let b = super::Sidebar::default();
        assert_eq!(a.width(), 260.);
        for (d, expected) in [(12., 272.), (510., 400.), (-12., 388.), (-800., 180.)] {
            a.resize(d);
            assert_eq!(a.width(), expected)
        }
        assert_eq!(b.width(), 260.);
    }
}

pub(super) struct Terminal {
    pub client: Client,
    pub port: u64,
    pub path: String,
    pub powershell: bool,
}
fn command_value(name: &str, value: &str, powershell: bool) -> String {
    if powershell {
        format!("$env:{name} = '{}'", value.replace('\'', "''"))
    } else {
        format!("export {name}='{}'", value.replace('\'', "'\"'\"'"))
    }
}
impl Render for Terminal {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(w);
        let proxy = format!("http://127.0.0.1:{}", self.port);
        let command = [
            ("http_proxy", &proxy),
            ("https_proxy", &proxy),
            ("CURL_CA_BUNDLE", &self.path),
            ("REQUESTS_CA_BUNDLE", &self.path),
            ("NODE_EXTRA_CA_CERTS", &self.path),
        ]
        .map(|(k, v)| command_value(k, v, self.powershell))
        .join("\n");
        let view = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().w(px(204.)).child("Shell"))
                    .child(
                        Button::new("shell")
                            .small()
                            .flex_1()
                            .label(if self.powershell {
                                "PowerShell"
                            } else {
                                "Bash / Zsh"
                            })
                            .dropdown_menu(move |mut m, _, _| {
                                for name in ["Bash / Zsh", "PowerShell"] {
                                    let view = view.clone();
                                    m = m.item(PopupMenuItem::new(name).on_click(
                                        move |_, _, cx| {
                                            let _ = view.update(cx, |v, cx| {
                                                v.powershell = name == "PowerShell";
                                                cx.notify()
                                            });
                                        },
                                    ))
                                }
                                m
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().w(px(204.)).child(tr("命令")))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(CODE)
                            .border_1()
                            .border_color(c.line)
                            .rounded(px(5.))
                            .p(px(6.))
                            .id("command")
                            .h(px(92.))
                            .overflow_scroll()
                            .child(command.clone()),
                    ),
            )
            .child(
                div()
                    .text_color(c.muted)
                    .child(tr("在专用终端运行。关闭该终端即可清除这些环境变量。")),
            )
            .child(
                Button::new("launch")
                    .small()
                    .label(tr("打开代理终端"))
                    .on_click(cx.listener(|v, _, _, _| {
                        v.client
                            .send(json!({"type":"proxy_terminal","port":v.port}))
                    })),
            )
            .child(
                Button::new("copy-command")
                    .small()
                    .label(tr("复制命令"))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()))
                    }),
            )
    }
}
