use super::*;
use crate::capture_spaces::{CAPTURE_ARCHIVE_INTERVALS, CaptureSaveMode, LIVE_CAPTURE_LIMITS};
use crate::certificate_ui::Page as CertificatePage;
use crate::theme::{
    CONTROL_HEIGHT, CONTROL_RADIUS, Palette, Theme, checkbox, control_row, dialog_footer,
    dialog_header, paint_workbench_tab,
};
use egui_extras::{Column, TableBuilder};
use recho_core::native::{RuleChange, RulePart};
use std::borrow::Cow;

const NEW_HTTP: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::T);
const CLEAR_CAPTURE: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::X);

fn clear_capture_pressed(input: &mut egui::InputState) -> bool {
    if input.consume_shortcut(&CLEAR_CAPTURE) {
        return true;
    }
    // egui-winit translates Ctrl+X to a clipboard event on Windows and Linux.
    let ctrl_only = |modifiers: egui::Modifiers| {
        modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.mac_cmd
    };
    let ctrl_x = ctrl_only(input.modifiers) || input.events.iter().any(|event| {
        matches!(event, egui::Event::Key { key: egui::Key::X, pressed: false, modifiers, .. } if ctrl_only(*modifiers))
    });
    if !ctrl_x {
        return false;
    }
    let Some(index) = input
        .events
        .iter()
        .position(|event| matches!(event, egui::Event::Cut))
    else {
        return false;
    };
    input.events.remove(index);
    true
}

#[cfg(not(target_os = "macos"))]
pub(super) const MENU_HEIGHT: f32 = if cfg!(windows) { 32.0 } else { 30.0 };
#[cfg(not(target_os = "macos"))]
const MENU_WIDTH: f32 = if cfg!(windows) { 48.0 } else { 46.0 };
#[cfg(windows)]
const MENU_FONT_SIZE: f32 = 15.0;
#[cfg(windows)]
const MENU_CONTENT_WIDTH: f32 = 138.0;

pub(super) fn icon(code: &str) -> RichText {
    RichText::new(code).font(egui::FontId::new(
        19.0,
        egui::FontFamily::Name("icons".into()),
    ))
}
fn icon_button(ui: &mut egui::Ui, code: &str, title: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(icon(code)).min_size(egui::vec2(28.0, 28.0)),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, title));
    response.on_hover_text(title)
}

fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong())
        .default_open(true)
        .show(ui, body);
}

pub(super) fn sidebar_row<'a>(
    ui: &mut egui::Ui,
    title: impl egui::IntoAtoms<'a>,
    selected: Option<bool>,
) -> egui::Response {
    let button = match selected {
        Some(selected) => egui::Button::selectable(selected, title),
        None => egui::Button::new(title).frame_when_inactive(false),
    };
    ui.add(
        button
            .right_text(())
            .min_size(egui::vec2(ui.available_width(), 0.0))
            .wrap_mode(egui::TextWrapMode::Truncate),
    )
}

fn action_menu(popup: egui::Popup<'_>, content: impl FnOnce(&mut egui::Ui)) {
    let ctx = popup.ctx();
    let colors = crate::theme::Theme::current_palette(ctx);
    let frame = egui::Frame::popup(&ctx.style_of(ctx.theme()))
        .inner_margin(5)
        .corner_radius(7)
        .fill(colors.side)
        .stroke(egui::Stroke::new(1.0, colors.line));
    popup
        .width(210.0)
        .frame(frame)
        .style(outlined_menu_style)
        .show(|ui| {
            ui.set_min_width(198.0);
            ui.spacing_mut().button_padding = egui::vec2(9.0, 4.0);
            ui.spacing_mut().interact_size.y = 26.0;
            ui.spacing_mut().item_spacing.y = 2.0;
            content(ui);
        });
}

fn menu_item(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| sidebar_row(ui, label, None))
        .inner
        .clicked()
}

#[cfg(not(target_os = "macos"))]
fn checkable_menu_item<'a>(ui: &egui::Ui, label: &'a str) -> egui::Button<'a> {
    let spacing = ui.spacing();
    let inset = spacing.icon_width - spacing.button_padding.x;
    let check_space = egui::Atom::custom(egui::Id::new("menu_check_space"), egui::vec2(inset, 0.0));
    egui::Button::new((check_space, label))
}

#[cfg(all(test, not(target_os = "macos")))]
#[test]
fn menu_buttons_align_with_checkbox_labels() {
    let ctx = egui::Context::default();
    let mut checked = true;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        top_menu_style(ui.style_mut());
        ui.add(checkable_menu_item(ui, "Regular"));
        ui.add(checkbox(&mut checked, "Checkbox"));
        ui.add(checkable_menu_item(ui, "Submenu").right_text("⏵"));
    });
    output.textures_delta.clear();
    let positions: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| {
            if let egui::Shape::Text(text) = &shape.shape
                && matches!(text.galley.text(), "Regular" | "Checkbox" | "Submenu")
            {
                Some(text.pos.x)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(positions.len(), 3);
    assert!(
        positions.iter().all(|&x| (x - positions[0]).abs() <= 1.0),
        "{positions:?}"
    );
}

pub(super) fn outlined_menu_style(style: &mut egui::Style) {
    let stroke = style.visuals.widgets.hovered.bg_stroke;
    egui::containers::menu::menu_style(style);
    let widgets = &mut style.visuals.widgets;
    for state in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        state.bg_stroke = stroke;
        state.corner_radius = egui::CornerRadius::same(CONTROL_RADIUS);
        state.expansion = 0.0;
    }
}

#[cfg(not(target_os = "macos"))]
fn top_menu_style(style: &mut egui::Style) {
    outlined_menu_style(style);
    #[cfg(windows)]
    {
        style.override_font_id = Some(egui::FontId::proportional(MENU_FONT_SIZE));
        style.wrap_mode = Some(egui::TextWrapMode::Extend);
        style.spacing.interact_size.y = 30.0;
        style.spacing.button_padding = egui::vec2(10.0, 0.0);
        style.spacing.item_spacing.y = 0.0;
    }
}

#[cfg(not(target_os = "macos"))]
fn show_menu_titles<const N: usize>(
    ui: &mut egui::Ui,
    titles: [&str; N],
    mut show_contents: impl FnMut(usize, &mut egui::Ui),
) -> f32 {
    ui.spacing_mut().item_spacing.x = 0.0;
    let ids: [egui::Id; N] = std::array::from_fn(|index| ui.make_persistent_id(("menu", index)));
    let active = ids
        .iter()
        .position(|&id| egui::Popup::is_id_open(ui.ctx(), id));
    let buttons: [egui::Response; N] = std::array::from_fn(|index| {
        let title = RichText::new(titles[index]);
        #[cfg(windows)]
        let title = title.size(MENU_FONT_SIZE);
        ui.add(
            egui::Button::new(title)
                .min_size(egui::vec2(MENU_WIDTH, MENU_HEIGHT))
                .selected(active == Some(index))
                .frame_when_inactive(false)
                .corner_radius(CONTROL_RADIUS),
        )
    });
    let next = match buttons.iter().position(egui::Response::clicked) {
        Some(index) => (active != Some(index)).then_some(index),
        None => active.map(|index| {
            buttons
                .iter()
                .position(egui::Response::contains_pointer)
                .unwrap_or(index)
        }),
    };
    if next != active {
        if let Some(index) = active {
            egui::Popup::close_id(ui.ctx(), ids[index]);
        }
        if let Some(index) = next {
            egui::Popup::open_id(ui.ctx(), ids[index]);
        }
    }
    if let Some(index) = next {
        use egui::containers::menu::MenuConfig;
        egui::Popup::menu(&buttons[index])
            .id(ids[index])
            .open_memory(None)
            .style(top_menu_style)
            .info(egui::UiStackInfo::new(egui::UiKind::Menu).with_tag_value(
                MenuConfig::MENU_CONFIG_TAG,
                MenuConfig::new().style(top_menu_style),
            ))
            .show(|ui| {
                #[cfg(windows)]
                ui.set_min_width(MENU_CONTENT_WIDTH);
                show_contents(index, ui);
            });
    }
    ui.cursor().min.x
}

#[cfg(all(test, not(target_os = "macos")))]
#[test]
fn top_menus_switch_on_hover_after_a_click() {
    for scale in [1.0, 1.25, 1.5] {
        check_top_menus_at_scale(scale);
    }
}

#[cfg(all(test, not(target_os = "macos")))]
fn check_top_menus_at_scale(scale: f32) {
    let ctx = egui::Context::default();
    Theme::default().apply(&ctx);
    let accent = Theme::current_palette(&ctx).accent;
    let frame = |events| {
        let mut shown = None;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 240.0),
            )),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&input.viewport_id)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        let mut output = ctx.run_ui(input, |ui| {
            shown = None;
            assert_eq!(ui.ctx().pixels_per_point(), scale);
            ui.horizontal(|ui| {
                show_menu_titles(ui, ["A", "B", "C"], |index, ui| {
                    shown = Some(index);
                    assert_eq!(ui.visuals().widgets.hovered.bg_stroke.color, accent);
                    let short = ui.button("MCP");
                    let long = ui.button("Install the CA certificate on this computer");
                    #[cfg(windows)]
                    {
                        assert_eq!(
                            ui.style().override_font_id,
                            Some(egui::FontId::proportional(MENU_FONT_SIZE))
                        );
                        let pixel = 1.0 / scale;
                        assert!(short.rect.height() + pixel >= 30.0);
                        if !ui.is_sizing_pass() {
                            assert!(short.rect.width() + pixel >= MENU_CONTENT_WIDTH);
                        }
                        assert!(long.rect.width() > MENU_CONTENT_WIDTH);
                    }
                    let _ = (short, long);
                });
            });
        });
        output.textures_delta.clear();
        shown
    };
    let middle = egui::pos2(MENU_WIDTH * 1.5, MENU_HEIGHT / 2.0);
    let click = |pressed| egui::Event::PointerButton {
        pos: middle,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    assert_eq!(frame(vec![]), None);
    assert_eq!(frame(vec![egui::Event::PointerMoved(middle)]), None);
    assert_eq!(frame(vec![click(true)]), None);
    assert_eq!(frame(vec![click(false)]), Some(1));
    assert_eq!(frame(vec![]), Some(1));
    assert_eq!(
        frame(vec![egui::Event::PointerMoved(egui::pos2(
            MENU_WIDTH * 0.5,
            middle.y,
        ))]),
        Some(0)
    );
    assert_eq!(
        frame(vec![egui::Event::PointerMoved(egui::pos2(
            MENU_WIDTH * 2.5,
            middle.y,
        ))]),
        Some(2)
    );
    frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert_eq!(frame(vec![]), None);
}

pub(super) fn show(app: &mut Recho, ui: &mut egui::Ui) {
    if ui
        .ctx()
        .input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::G))
        && app.ready
    {
        app.toggle_capture();
    }
    for (key, navigation) in [
        (egui::Key::F1, Navigation::Capture),
        (egui::Key::F2, Navigation::Collections),
        (egui::Key::F3, Navigation::Environments),
        (egui::Key::F4, Navigation::History),
    ] {
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key)) {
            app.navigate(navigation);
            if navigation == Navigation::Capture {
                app.composer.show_capture();
            }
        }
    }
    if ui.input_mut(|input| {
        input.consume_key(egui::Modifiers::COMMAND, egui::Key::N)
            || (!cfg!(target_os = "macos") && input.consume_shortcut(&NEW_HTTP))
    }) && app.ready
    {
        app.composer.open_new();
        if matches!(app.navigation, Navigation::History | Navigation::Rules) {
            app.navigate(Navigation::Capture);
        }
    }
    #[cfg(target_os = "macos")]
    crate::native_menu::show(app, ui);
    let colors = app.theme.palette(ui.ctx());
    #[cfg(not(target_os = "macos"))]
    let menus = egui::Panel::top("menus");
    #[cfg(windows)]
    let menus = menus.exact_size(crate::title_bar::HEIGHT);
    #[cfg(not(target_os = "macos"))]
    menus
        .frame(
            egui::Frame::new()
                .fill(colors.chrome)
                .inner_margin(if cfg!(windows) {
                    egui::Margin::ZERO
                } else {
                    egui::Margin::symmetric(8, 1)
                }),
        )
        .show(ui, |ui| {
            #[cfg(windows)]
            let row = ui.available_rect_before_wrap();
            #[cfg(windows)]
            let mut menu_ui = crate::title_bar::TitleBar::menu_ui(ui, row);
            let mut draw_menus = |ui: &mut egui::Ui| {
                type MenuAction = fn(&mut Recho, &mut egui::Ui);
                let menus: [(&str, MenuAction); 8] = [
                    ("文件", |app, ui| {
                        if ui
                            .add_enabled(app.ready, egui::Button::new("新建 API 请求"))
                            .clicked()
                        {
                            app.composer.open_new();
                            if matches!(app.navigation, Navigation::History | Navigation::Rules) {
                                app.navigate(Navigation::Capture);
                            }
                            ui.close();
                        }
                        if ui
                            .add_enabled(app.ready, egui::Button::new("新建原始请求"))
                            .clicked()
                        {
                            app.composer.open_raw();
                            if matches!(app.navigation, Navigation::History | Navigation::Rules) {
                                app.navigate(Navigation::Capture);
                            }
                            ui.close();
                        }
                        if ui
                            .add_enabled(app.ready, egui::Button::new("导入 HAR"))
                            .clicked()
                        {
                            app.choose_har(ui.ctx(), false);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                !app.selection.is_empty(),
                                egui::Button::new("导出所选 HAR"),
                            )
                            .clicked()
                        {
                            app.choose_har(ui.ctx(), true);
                            ui.close();
                        }
                        if ui.button("退出").clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }),
                    ("编辑", |app, ui| {
                        if ui.button("复制所选 URL").clicked() {
                            copy_url(app, ui);
                            ui.close();
                        }
                    }),
                    ("视图", |app, ui| {
                        use egui::containers::menu::SubMenuButton;

                        if ui.add(checkable_menu_item(ui, "规则")).clicked() {
                            app.navigate(Navigation::Rules);
                            ui.close();
                        }
                        ui.add(checkbox(&mut app.sidebar_visible, "显示侧边栏"));
                        let theme =
                            checkable_menu_item(ui, "主题").right_text(SubMenuButton::RIGHT_ARROW);
                        SubMenuButton::from_button(theme).ui(ui, |ui| {
                            #[cfg(windows)]
                            ui.set_min_width(MENU_CONTENT_WIDTH);
                            for (color, label) in theme::ThemeColor::OPTIONS {
                                if ui
                                    .selectable_label(app.theme.color == color, label)
                                    .clicked()
                                {
                                    app.set_theme(theme::Theme { color, ..app.theme }, ui.ctx());
                                    ui.close();
                                }
                            }
                        });
                        let appearance =
                            checkable_menu_item(ui, "外观").right_text(SubMenuButton::RIGHT_ARROW);
                        SubMenuButton::from_button(appearance).ui(ui, |ui| {
                            #[cfg(windows)]
                            ui.set_min_width(MENU_CONTENT_WIDTH);
                            for (appearance, label) in theme::Appearance::OPTIONS {
                                if ui
                                    .selectable_label(app.theme.appearance == appearance, label)
                                    .clicked()
                                {
                                    app.set_theme(
                                        theme::Theme {
                                            appearance,
                                            ..app.theme
                                        },
                                        ui.ctx(),
                                    );
                                    ui.close();
                                }
                            }
                        });
                    }),
                    ("工具", |app, ui| {
                        if ui.button("MCP").clicked() {
                            app.mcp.open();
                            ui.close();
                        }
                        if ui.button("访问令牌").clicked() {
                            app.mcp.open_tokens();
                            ui.close();
                        }
                    }),
                    ("调试", |app, ui| {
                        use crate::{network_ui::NetworkSection, rules_ui::RuleCategory};

                        if ui
                            .add_enabled(
                                app.ready,
                                checkable_menu_item(
                                    ui,
                                    if app.running {
                                        "停止调试"
                                    } else {
                                        "启动调试"
                                    },
                                )
                                .shortcut_text("Ctrl+G"),
                            )
                            .clicked()
                        {
                            app.toggle_capture();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                app.can_archive_capture_space(),
                                checkable_menu_item(ui, "归档捕获"),
                            )
                            .clicked()
                        {
                            app.archive_capture_space();
                            ui.close();
                        }
                        if ui
                            .add_enabled(app.ready, checkable_menu_item(ui, "清空捕获"))
                            .clicked()
                        {
                            app.clear_capture_space();
                            ui.close();
                        }
                        ui.add_enabled_ui(app.ready && app.spaces.settings.is_none(), |ui| {
                            ui.menu_button("抓包保存", |ui| capture_save_menu(app, ui));
                        });
                        ui.separator();
                        for section in [
                            NetworkSection::Ssl,
                            NetworkSection::Mirror,
                            NetworkSection::Gateway,
                        ] {
                            if ui.add(checkable_menu_item(ui, section.label())).clicked() {
                                app.open_network(section);
                                ui.close();
                            }
                        }
                        ui.separator();
                        for category in [
                            RuleCategory::Rewrite,
                            RuleCategory::Breakpoint,
                            RuleCategory::Script,
                        ] {
                            if ui.add(checkable_menu_item(ui, category.label())).clicked() {
                                app.rules.open(category);
                                ui.close();
                            }
                        }
                        if ui
                            .add_enabled(
                                app.spaces.current().is_some(),
                                checkable_menu_item(ui, "自动高亮"),
                            )
                            .clicked()
                        {
                            app.edit_highlights();
                            ui.close();
                        }
                        ui.separator();
                        for section in [NetworkSection::Reverse, NetworkSection::Access] {
                            if ui.add(checkable_menu_item(ui, section.label())).clicked() {
                                app.open_network(section);
                                ui.close();
                            }
                        }
                    }),
                    ("代理", |app, ui| {
                        if ui.add(checkable_menu_item(ui, "连接设置")).clicked() {
                            app.connection_open = true;
                            ui.close();
                        }
                        let mut enabled = app.system_proxy.0;
                        if ui
                            .add_enabled(app.ready, checkbox(&mut enabled, "系统代理"))
                            .changed()
                        {
                            app.send(Command::SystemProxy(enabled));
                        }
                        if app.system_proxy.1
                            && !app.system_proxy.0
                            && ui.add(checkable_menu_item(ui, "恢复系统代理")).clicked()
                        {
                            app.send(Command::SystemProxy(false));
                        }
                        ui.separator();
                        proxy_preferences(app, ui, true);
                    }),
                    ("证书", |app, ui| {
                        for (page, label) in CertificatePage::MENU {
                            if ui
                                .add_enabled(app.ready, egui::Button::new(label))
                                .clicked()
                            {
                                app.certificates.open(page);
                                ui.close();
                            }
                        }
                        ui.menu_button("导出 CA 证书", |ui| {
                            #[cfg(windows)]
                            ui.set_min_width(MENU_CONTENT_WIDTH);
                            for (format, label) in CertificatePage::EXPORTS {
                                if ui
                                    .add_enabled(app.ready, egui::Button::new(label))
                                    .clicked()
                                {
                                    app.certificates.export(ui.ctx(), format);
                                    ui.close();
                                }
                            }
                        });
                    }),
                    ("帮助", |app, ui| {
                        if ui.button("关于 recho").clicked() {
                            app.about_open = true;
                            ui.close();
                        }
                    }),
                ];
                ui.horizontal_centered(|ui| {
                    #[cfg(windows)]
                    app.title_bar.icon(ui, 22.0);
                    #[cfg(not(windows))]
                    ui.label(RichText::new("recho").strong().color(colors.accent));
                    ui.add_space(2.0);
                    show_menu_titles(ui, menus.map(|(label, _)| label), |index, ui| {
                        (menus[index].1)(app, ui);
                    })
                })
                .inner
            };
            #[cfg(windows)]
            {
                let menu_end = draw_menus(&mut menu_ui);
                app.title_bar.show(ui, row, menu_end);
            }
            #[cfg(not(windows))]
            draw_menus(ui);
        });
    egui::Panel::bottom("status")
        .frame(
            egui::Frame::new()
                .fill(colors.chrome)
                .inner_margin(egui::Margin::symmetric(8, 3)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if icon_button(ui, "\u{e8f4}", "展开或收起侧边栏", true).clicked() {
                    app.sidebar_visible = !app.sidebar_visible;
                }
                if app.rules.pending_count() > 0 {
                    ui.colored_label(colors.accent, format!("断点 {}", app.rules.pending_count()));
                }
                if icon_button(ui, "\u{e869}", "调试工具", true)
                    .on_hover_text("调试工具")
                    .clicked()
                {
                    app.navigate(Navigation::Tools);
                }
                if app.navigation != Navigation::Rules {
                    ui.label(format!(
                        "共 {} 项 · 已选择 {}",
                        if let Some(tab) = app.active_history() {
                            tab.rows.len()
                        } else {
                            app.visible.len()
                        },
                        app.selection.len()
                    ));
                }
                if let Some(notice) = &app.notice {
                    ui.label(notice);
                    if ui.small_button("×").clicked() {
                        app.notice = None;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak("0.1.0 · 本地");
                });
            });
            for error in [&app.history_error, &app.error, &app.spaces.error]
                .into_iter()
                .flatten()
            {
                ui.colored_label(colors.red, error);
            }
            if app.navigation == Navigation::Capture && app.capture_evictions > 0 {
                ui.label(format!(
                    "实时缓冲区已满，已移出 {} 条记录",
                    app.capture_evictions
                ));
            }
            if app.error.is_some() && ui.small_button("关闭提示").clicked() {
                app.error = None;
            }
        });
    egui::Panel::left("rail")
        .exact_size(40.0)
        .frame(egui::Frame::new().fill(colors.chrome).inner_margin(4))
        .show(ui, |ui| {
            for (icon, title, page) in [
                ("\u{e871}", "工作台 (F1)", Navigation::Capture),
                ("\u{e53b}", "集合 (F2)", Navigation::Collections),
                ("\u{e24a}", "环境变量 (F3)", Navigation::Environments),
                ("\u{e889}", "历史 (F4)", Navigation::History),
                ("\u{e241}", "规则", Navigation::Rules),
                ("\u{e869}", "调试工具", Navigation::Tools),
            ] {
                let response = ui.add(
                    egui::Button::selectable(app.navigation == page, self::icon(icon))
                        .min_size(egui::vec2(30.0, 34.0)),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                });
                if response.on_hover_text(title).clicked() {
                    app.navigate(page);
                    if page == Navigation::Capture {
                        app.composer.show_capture();
                    }
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(icon("\u{e8b8}")))
                    .on_hover_text("连接设置")
                    .clicked()
                {
                    app.connection_open = true;
                }
            });
        });
    if app.sidebar_visible && app.navigation != Navigation::Rules {
        egui::Panel::left("sidebar")
            .default_size(260.0)
            .min_size(180.0)
            .max_size(400.0)
            .resizable(true)
            .frame(
                egui::Frame::new()
                    .fill(colors.side)
                    .inner_margin(egui::Margin::symmetric(10, 7)),
            )
            .show(ui, |ui| {
                if app.navigation == Navigation::Capture {
                    with_faster_vertical_scroll(ui, |ui| sidebar(app, ui));
                } else {
                    sidebar(app, ui);
                }
            });
    }
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(colors.bg)
                .inner_margin(egui::Margin::symmetric(14, 0)),
        )
        .show(ui, |ui| {
            proxy_bar(app, ui);
            if app.navigation == Navigation::Rules && !app.library.is_open() {
                ui.separator();
                if app.ready {
                    app.rules.workspace(ui, &app.worker, app.sidebar_visible);
                } else {
                    ui.spinner();
                }
                return;
            }
            egui::ScrollArea::horizontal()
                .id_salt("tabs")
                .show(ui, |ui| {
                    control_row(ui);
                    ui.horizontal(|ui| {
                        capture_tabs(app, ui);
                        app.composer.show_tabs(ui, &app.worker);
                        history_tabs(app, ui);
                        let add = ui.add_enabled(
                            app.ready,
                            egui::Button::new("＋").min_size(egui::Vec2::splat(CONTROL_HEIGHT)),
                        );
                        action_menu(
                            egui::Popup::menu(&add)
                                .id(ui.make_persistent_id("new_workbench_tab"))
                                .gap(4.0),
                            |ui| {
                                let shortcut = ui.ctx().format_shortcut(&NEW_HTTP);
                                if ui
                                    .add(egui::Button::new("新建 HTTP").shortcut_text(shortcut))
                                    .clicked()
                                {
                                    if app.navigation == Navigation::History {
                                        app.navigate(Navigation::Capture);
                                    }
                                    app.composer.open_new();
                                    ui.close();
                                }
                                if menu_item(ui, "新建 HTTP 报文", true) {
                                    if app.navigation == Navigation::History {
                                        app.navigate(Navigation::Capture);
                                    }
                                    app.composer.open_raw();
                                    ui.close();
                                }
                                if menu_item(ui, "新建 WebSocket", true) {
                                    app.composer.open_websocket();
                                    ui.close();
                                }
                                if menu_item(ui, "新建 gRPC", true) {
                                    app.composer.open_grpc();
                                    ui.close();
                                }
                                ui.menu_button("Protobuf 规范", |ui| {
                                    ui.set_width(120.0);
                                    ui.spacing_mut().interact_size.y = 26.0;
                                    app.composer.show_specifications(ui);
                                });
                                ui.separator();
                                if menu_item(ui, "新建临时捕获", true) {
                                    app.navigate(Navigation::Capture);
                                    app.composer.show_capture();
                                    app.new_capture_space();
                                    ui.close();
                                }
                                ui.separator();
                                if menu_item(ui, "从剪贴板导入", true) {
                                    app.composer.import_clipboard(ui.ctx());
                                    ui.close();
                                }
                            },
                        );
                    })
                });
            ui.separator();
            if app.library.is_open() {
                if let Some(captured) = app.library.show(ui, &app.worker) {
                    app.library.close();
                    app.composer.open_library_capture(captured);
                    if app.navigation == Navigation::Rules {
                        app.navigate(Navigation::Capture);
                    }
                }
                return;
            }
            if app.composer.active() {
                if app.navigation == Navigation::History {
                    app.navigate(Navigation::Capture);
                }
                app.composer.show(ui, &app.worker, app.port);
                return;
            }
            ui.push_id(app.history_scope.clone(), |ui| {
                filters(app, ui);
                crate::capture_filter_ui::show(app, ui);
                if app.active_history().is_some() {
                    history(app, ui);
                } else {
                    capture_panes(app, ui, None);
                }
            });
        });
    dialogs(app, ui.ctx());
    app.composer.show_dialogs(ui.ctx(), &app.worker);
    app.rules.dialogs(ui.ctx(), &app.worker);
    if let Some(source) = app.rules.take_file_source() {
        app.navigate(Navigation::Rules);
        app.rules
            .open_source(&source.file, source.line, &source.text);
    }
    app.mcp.show(ui.ctx(), &app.worker, app.port, app.ready);
}

fn sidebar(app: &mut Recho, ui: &mut egui::Ui) {
    match app.navigation {
        Navigation::Collections | Navigation::Environments => {
            app.composer
                .show_sidebar(ui, &app.worker, app.navigation == Navigation::Environments);
            return;
        }
        Navigation::History => {
            history_sidebar(app, ui);
            return;
        }
        _ => {}
    }
    ui.weak(if app.navigation == Navigation::Tools {
        "调试工具"
    } else {
        "工作台"
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.visuals_mut().collapsing_header_frame = true;
            if app.navigation == Navigation::Tools {
                section(ui, "调试", |ui| {
                    if sidebar_row(ui, "自动高亮", None).clicked() {
                        app.edit_highlights();
                    }
                    use crate::rules_ui::RuleCategory;
                    for (label, category) in [
                        ("全部规则", RuleCategory::All),
                        ("重写", RuleCategory::Rewrite),
                        ("断点", RuleCategory::Breakpoint),
                        ("脚本", RuleCategory::Script),
                    ] {
                        if sidebar_row(ui, label, None).clicked() {
                            app.rules.open(category);
                        }
                    }
                });
                section(ui, "代理", |ui| {
                    use crate::network_ui::NetworkSection;
                    for (label, section) in [
                        ("SSL 配置", NetworkSection::Ssl),
                        ("访问控制", NetworkSection::Access),
                        ("二级代理", NetworkSection::Upstream),
                        ("网关", NetworkSection::Gateway),
                        ("镜像", NetworkSection::Mirror),
                        ("反向代理", NetworkSection::Reverse),
                    ] {
                        if sidebar_row(ui, label, None).clicked() {
                            app.open_network(section);
                        }
                    }
                });
                section(ui, "本地工具", |ui| {
                    if sidebar_row(ui, "MCP", None).clicked() {
                        app.mcp.open();
                    }
                    if sidebar_row(ui, "访问令牌", None).clicked() {
                        app.mcp.open_tokens();
                    }
                    if sidebar_row(ui, "安装 CA 证书", None).clicked() {
                        app.certificates.open(CertificatePage::Local);
                    }
                });
            } else {
                app.library.show_sidebar(ui, &app.worker);
                section(ui, "设备", |ui| {
                    if sidebar_row(ui, "安装 CA 证书", None).clicked() {
                        app.certificates.open(CertificatePage::Local);
                    }
                });
                let mut apps = BTreeMap::<_, BTreeSet<_>>::new();
                for row in &app.rows {
                    let paths = apps.entry(row.application.as_str()).or_default();
                    if let Some(path) = row.application_path.as_deref().filter(|p| !p.is_empty()) {
                        paths.insert(path);
                    }
                }
                let mut app_filter = None;
                section(ui, "应用程序", |ui| {
                    if apps.is_empty() {
                        ui.weak("暂无应用程序");
                    }
                    if !app.app_filter.is_empty() && sidebar_row(ui, "全部应用", None).clicked()
                    {
                        app_filter = Some("");
                    }
                    for (name, paths) in apps {
                        let mut title = egui::Atoms::new(name);
                        if let Some(texture) = paths.into_iter().find_map(|path| {
                            app.application_icons
                                .get(ui.ctx(), Some(path))
                                .map(|icon| icon.id())
                        }) {
                            title.push_left(egui::Image::new((texture, egui::Vec2::splat(14.0))));
                        }
                        let selected = app.app_filter == name;
                        if sidebar_row(ui, title, Some(selected))
                            .on_hover_text(name)
                            .clicked()
                        {
                            app_filter = Some(if selected { "" } else { name });
                        }
                    }
                });
                if let Some(filter) = app_filter {
                    app.app_filter = filter.to_owned();
                    app.refilter();
                }
                let hosts: BTreeSet<_> = app
                    .rows
                    .iter()
                    .map(|row| row.host.clone())
                    .filter(|host| !host.is_empty())
                    .collect();
                section(ui, "域名", |ui| {
                    if !app.host_filter.is_empty() && sidebar_row(ui, "全部域名", None).clicked()
                    {
                        app.host_filter.clear();
                        app.refilter();
                    }
                    for host in hosts {
                        if sidebar_row(ui, &host, Some(app.host_filter == host))
                            .on_hover_text(&host)
                            .clicked()
                        {
                            app.host_filter = if app.host_filter == host {
                                String::new()
                            } else {
                                host
                            };
                            app.refilter();
                        }
                    }
                });
            }
        });
}

fn proxy_bar(app: &mut Recho, ui: &mut egui::Ui) {
    let colors = app.theme.palette(ui.ctx());
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(0, 8))
        .show(ui, |ui| {
            let size = egui::vec2(ui.available_width(), 34.0);
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(size, layout, |ui| {
                let address_ready = app.ready && app.port != 0;
                let text = if address_ready {
                    format!("代理地址  {}", app.proxy_address())
                } else {
                    "启动中…".into()
                };
                let stop_width = 75.0;
                let action_width = 33.0;
                let mode_width = 100.0;
                let gap = ui.spacing().item_spacing.x;
                let address = egui::Frame::new()
                    .fill(colors.chrome)
                    .stroke(egui::Stroke::new(1.0, colors.line))
                    .corner_radius(4)
                    .inner_margin(egui::Margin::symmetric(10, 2));
                let address_width =
                    ui.available_width() - stop_width - mode_width - 2.0 * action_width - 4.0 * gap;
                let address_height = address
                    .show(ui, |ui| {
                        let width = (address_width - address.total_margin().sum().x).max(120.0);
                        ui.allocate_ui_with_layout(egui::vec2(width, 28.0), layout, |ui| {
                            let status = if address_ready && app.running {
                                colors.green
                            } else {
                                colors.muted
                            };
                            let (dot, painter) =
                                ui.allocate_painter(egui::vec2(6.0, 6.0), egui::Sense::hover());
                            painter.circle_filled(dot.rect.center(), 3.0, status);
                            let text_width = (ui.available_width() - 4.0 * (28.0 + gap)).max(0.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(text_width, 28.0),
                                layout,
                                |ui| {
                                    let label = ui.add(
                                        egui::Label::new(RichText::new(&text).color(status))
                                            .truncate(),
                                    );
                                    label.on_hover_text(&text);
                                },
                            );
                            let edit = ui.add_enabled(
                                address_ready,
                                egui::Button::new(icon("\u{e3c9}"))
                                    .min_size(egui::vec2(28.0, 28.0))
                                    .frame_when_inactive(false),
                            );
                            edit.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    address_ready,
                                    "修改端口号",
                                )
                            });
                            if edit.on_hover_text("修改端口号").clicked() {
                                app.port_dialog = Some(network_ui::PortDialog::new(app.port));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if icon_button(ui, "\u{e9e0}", "安装 CA 证书", true).clicked()
                                    {
                                        app.certificates.open(CertificatePage::Local);
                                    }
                                    let (active, pending) = app.system_proxy;
                                    let title = if active {
                                        "系统代理已启用，点击恢复"
                                    } else if pending {
                                        "恢复系统代理"
                                    } else {
                                        "启用系统代理"
                                    };
                                    let enabled = app.ready && (app.running || pending);
                                    let button = egui::Button::selectable(
                                        active,
                                        if active {
                                            icon("\u{e894}").color(colors.bg)
                                        } else {
                                            icon("\u{e894}")
                                        },
                                    )
                                    .min_size(egui::vec2(28.0, 28.0));
                                    let proxy = ui.add_enabled(
                                        enabled,
                                        if active {
                                            button.fill(colors.accent)
                                        } else {
                                            button
                                        },
                                    );
                                    proxy.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::WidgetType::Button,
                                            enabled,
                                            active,
                                            title,
                                        )
                                    });
                                    if proxy.on_hover_text(title).clicked() {
                                        app.send(Command::SystemProxy(!active && !pending));
                                    }
                                    if icon_button(ui, "\u{e14d}", "复制代理地址", address_ready)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(app.proxy_address());
                                    }
                                },
                            );
                        });
                    })
                    .response
                    .rect
                    .height();
                let capture_button = if app.running {
                    egui::Button::new((icon("\u{e047}"), "停止"))
                } else {
                    egui::Button::new((icon("\u{e037}"), "调试"))
                };
                if ui
                    .add_enabled(
                        app.ready,
                        capture_button.min_size(egui::vec2(stop_width, address_height)),
                    )
                    .clicked()
                {
                    app.toggle_capture();
                }
                capture_save_mode(app, ui, mode_width, address_height);
                let can_archive = app.can_archive_capture_space();
                let archive = ui.add_enabled(
                    can_archive,
                    egui::Button::new(icon("\u{e149}"))
                        .min_size(egui::vec2(action_width, address_height)),
                );
                archive.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, can_archive, "归档捕获")
                });
                if archive
                    .on_hover_text("归档当前捕获，保留实时列表")
                    .on_disabled_hover_text(if app.spaces.incognito {
                        "无痕抓包时无法归档"
                    } else {
                        "当前没有可归档的捕获"
                    })
                    .clicked()
                {
                    app.archive_capture_space();
                }
                let clear = ui.add_enabled(
                    app.ready,
                    egui::Button::new(icon("\u{e92e}"))
                        .min_size(egui::vec2(action_width, address_height)),
                );
                clear.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, app.ready, "清空捕获")
                });
                if clear
                    .on_hover_text("清空捕获（Ctrl+X），丢弃未归档记录")
                    .clicked()
                {
                    app.clear_capture_space();
                }
            });
        });
}

fn capture_save_mode(app: &mut Recho, ui: &mut egui::Ui, width: f32, height: f32) {
    let current = app.spaces.save_mode();
    let button = ui
        .add_enabled(
            app.ready && app.spaces.settings.is_none(),
            egui::Button::new((current.label(), icon("\u{e5cf}")))
                .min_size(egui::vec2(width, height)),
        )
        .on_hover_text(current.description());
    action_menu(egui::Popup::menu(&button), |ui| capture_save_menu(app, ui));
}

fn capture_save_menu(app: &mut Recho, ui: &mut egui::Ui) {
    let current = app.spaces.save_mode();
    let check_id = egui::Id::new("capture_save_mode_check");
    for mode in CaptureSaveMode::ALL {
        let selected = current == mode;
        let check_space = egui::Atom::custom(check_id, egui::vec2(14.0, 14.0));
        let row = egui::Button::selectable(selected, (check_space, mode.label())).atom_ui(ui);
        if selected && let Some(rect) = row.rect(check_id) {
            let center = rect.center();
            ui.painter().line(
                vec![
                    center + egui::vec2(-4.0, 0.0),
                    center + egui::vec2(-1.0, 3.0),
                    center + egui::vec2(4.0, -3.0),
                ],
                ui.style().interact(&row.response).fg_stroke,
            );
        }
        if row.response.on_hover_text(mode.description()).clicked() {
            app.set_capture_save_mode(mode);
            ui.close_kind(egui::UiKind::Menu);
        }
    }
    ui.separator();
    let limit = app.spaces.live_capture_limit;
    ui.menu_button(format!("实时列表上限 · {limit} 条"), |ui| {
        for value in LIVE_CAPTURE_LIMITS {
            if ui
                .selectable_label(limit == value, format!("{value} 条"))
                .clicked()
            {
                app.set_live_capture_limit(value);
                ui.close_kind(egui::UiKind::Menu);
            }
        }
    })
    .response
    .on_hover_text("超过上限后批量处理最早的已完成记录。");
    let interval = app.spaces.capture_archive_interval_secs;
    ui.add_enabled_ui(current == CaptureSaveMode::Automatic, |ui| {
        ui.menu_button(format!("自动归档间隔 · {interval} 秒"), |ui| {
            for seconds in CAPTURE_ARCHIVE_INTERVALS {
                if ui
                    .selectable_label(interval == seconds, format!("{seconds} 秒"))
                    .clicked()
                {
                    app.set_capture_archive_interval(seconds);
                    ui.close_kind(egui::UiKind::Menu);
                }
            }
        })
        .response
    })
    .inner
    .on_hover_text("自动归档等待成批保存的最长时间，达到批量上限时提前保存。")
    .on_disabled_hover_text("切换到自动归档模式即可调整。");
}

fn filters(app: &mut Recho, ui: &mut egui::Ui) {
    let history = app.history_scope.is_some();
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 6.0;
        ui.spacing_mut().item_spacing.x = 5.0;
        let quick = match &app.history_scope {
            Some(scope) => &mut app.history_tabs.get_mut(scope).unwrap().quick,
            None => &mut app.quick_filters,
        };
        if ui.selectable_label(!quick.active(), "All").clicked() {
            *quick = QuickFilters::default();
            changed = true;
        }
        ui.separator();
        for (filter, choices) in [
            (
                &mut quick.protocol,
                &["HTTP", "HTTPS", "WebSocket", "SSE"][..],
            ),
            (&mut quick.version, &["HTTP1", "HTTP2", "HTTP3"][..]),
        ] {
            for &choice in choices {
                if ui.selectable_label(*filter == choice, choice).clicked() {
                    *filter = if *filter == choice {
                        String::new()
                    } else {
                        choice.into()
                    };
                    changed = true;
                }
            }
            ui.separator();
        }
        for (label, content_type) in [
            ("JSON", "json"),
            ("XML", "xml"),
            ("文本", "text/plain"),
            ("HTML", "html"),
            ("JS", "javascript"),
            ("图片", "image/"),
            ("媒体", "video/"),
            ("二进制", "binary"),
        ] {
            if ui
                .selectable_label(quick.content_type == content_type, label)
                .clicked()
            {
                quick.content_type = if quick.content_type == content_type {
                    String::new()
                } else {
                    content_type.into()
                };
                changed = true;
            }
        }
        ui.separator();
        for status in 1..=5 {
            if ui
                .selectable_label(quick.status == status, format!("{status}xx"))
                .clicked()
            {
                quick.status = if quick.status == status { 0 } else { status };
                changed = true;
            }
        }
        crate::capture_filter_ui::presets(app, ui);
        if !history && !app.capture_filters.is_empty() {
            ui.weak(format!("MCP 筛选 ({})", app.capture_filters.len()));
        }
    });
    if changed {
        if history {
            app.select(None);
            app.load_history(0);
        } else {
            app.refilter();
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn copy_url(app: &Recho, ui: &egui::Ui) {
    if let Some(row) = app
        .active_rows()
        .iter()
        .find(|row| app.selected.as_ref() == Some(&row.id))
    {
        ui.ctx().copy_text(row.url.clone());
    }
}
fn capture_tabs(app: &mut Recho, ui: &mut egui::Ui) {
    let colors = app.theme.palette(ui.ctx());
    if app.spaces.items.is_empty() {
        ui.weak("调试");
        return;
    }
    let mut next = None;
    let mut remove = None;
    let mut groups: Vec<_> = app.spaces.items.keys().cloned().collect();
    if let Some(default) = groups.iter().position(|id| id == "default") {
        groups[..=default].rotate_right(1);
    }
    for id in groups {
        let space = app.spaces.items.get_mut(&id).unwrap();
        let current = id == app.spaces.group;
        let selected = current && !app.composer.active() && app.history_scope.is_none();
        let label = if current {
            format!("◉  {} ({})", space.name, app.rows.len())
        } else {
            space.name.clone()
        };
        let mut frame = egui::Frame::new().begin(ui);
        let response = frame.content_ui.add(
            egui::Button::selectable(
                selected,
                RichText::new(label).color(if current {
                    colors.accent
                } else {
                    ui.visuals().text_color()
                }),
            )
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE)
            .min_size(egui::vec2(100.0, CONTROL_HEIGHT))
            .wrap_mode(egui::TextWrapMode::Extend),
        );
        action_menu(
            egui::Popup::context_menu(&response)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            |ui| {
                ui.label("会话名称");
                ui.add(
                    egui::TextEdit::singleline(&mut space.name)
                        .desired_width(f32::INFINITY)
                        .char_limit(80),
                );
                ui.separator();
                if menu_item(ui, "关闭会话标签", id != "default") {
                    remove = Some(id.clone());
                    ui.close();
                }
            },
        );
        if response.clicked() {
            next = Some(id.clone());
        }
        let close = if id != "default" {
            let close = frame.content_ui.add(
                egui::Button::new("×")
                    .min_size(egui::vec2(26.0, CONTROL_HEIGHT))
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(egui::Stroke::NONE),
            );
            close.ctx.accesskit_node_builder(close.id, |node| {
                node.set_label(format!("关闭 {}", space.name))
            });
            let close = close.on_hover_text("关闭会话标签");
            if close.clicked() {
                remove = Some(id.clone());
            }
            Some(close)
        } else {
            None
        };
        paint_workbench_tab(ui, frame, selected, &response, close.as_ref());
    }
    if let Some(id) = remove {
        app.close_capture_space(&id);
    }
    if let Some(id) = next {
        app.navigate(Navigation::Capture);
        app.composer.show_capture();
        app.activate_capture(id);
    }
}

fn select_all_pressed(input: &mut egui::InputState) -> bool {
    input.consume_key(egui::Modifiers::COMMAND, egui::Key::A)
        || input.consume_key(egui::Modifiers::CTRL, egui::Key::A)
}

fn history_tabs(app: &mut Recho, ui: &mut egui::Ui) {
    let mut next = None;
    let mut remove = None;
    for scope in app.history_tabs.keys() {
        ui.push_id(scope, |ui| {
            let label = scope.date().unwrap_or("全部历史");
            let selected = !app.composer.active() && app.history_scope.as_ref() == Some(scope);
            let mut frame = egui::Frame::new().begin(ui);
            let response = frame.content_ui.add(
                egui::Button::selectable(selected, label)
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(egui::Stroke::NONE)
                    .min_size(egui::vec2(100.0, CONTROL_HEIGHT))
                    .wrap_mode(egui::TextWrapMode::Extend),
            );
            if response.clicked() {
                next = Some(scope.clone());
            }
            let close = frame.content_ui.add(
                egui::Button::new("×")
                    .min_size(egui::vec2(26.0, CONTROL_HEIGHT))
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(egui::Stroke::NONE),
            );
            close.ctx.accesskit_node_builder(close.id, |node| {
                node.set_label(format!("关闭 {label}"));
            });
            let close = close.on_hover_text("关闭历史标签");
            if close.clicked() {
                remove = Some(scope.clone());
            }
            paint_workbench_tab(ui, frame, selected, &response, Some(&close));
        });
    }
    if let Some(scope) = remove {
        app.close_history(&scope);
    }
    if let Some(scope) = next {
        app.open_history(scope);
    }
}

fn history_sidebar(app: &mut Recho, ui: &mut egui::Ui) {
    let focus_id = ui.make_persistent_id("history_dates_focus");
    ui.interact(
        egui::Rect::NOTHING,
        focus_id,
        egui::Sense::focusable_noninteractive(),
    );
    let delete_enabled = !app.history_delete_pending && app.history_delete.is_none();
    if delete_enabled
        && ui.memory(|memory| memory.has_focus(focus_id))
        && ui.input_mut(select_all_pressed)
    {
        app.history_selected_dates = app
            .history_days
            .iter()
            .map(|day| day.date.clone())
            .collect();
        if app.history_date_anchor.is_none() {
            app.history_date_anchor = app.history_days.first().map(|day| day.date.clone());
        }
    }
    ui.horizontal(|ui| {
        ui.strong("历史");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(
                    delete_enabled && !app.history_selected_dates.is_empty(),
                    egui::Button::new("删除所选"),
                )
                .clicked()
            {
                app.prepare_history_delete(HistoryDeletion::Dates(
                    app.history_selected_dates.iter().cloned().collect(),
                ));
            }
        });
    });
    let mut open = None;
    let mut delete_day = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let all_selected = app.history_scope == Some(HistoryScope::All)
                && app.history_selected_dates.is_empty();
            if sidebar_row(ui, "全部日期", Some(all_selected)).clicked() {
                ui.memory_mut(|memory| memory.request_focus(focus_id));
                open = Some(HistoryScope::All);
                app.history_selected_dates.clear();
                app.history_date_anchor = None;
            }
            for day in &app.history_days {
                ui.push_id(&day.date, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let delete = ui.add_enabled(
                                delete_enabled,
                                egui::Button::new(icon("\u{e92e}").size(16.0))
                                    .frame_when_inactive(false),
                            );
                            delete.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    delete_enabled,
                                    format!("删除 {}", day.date),
                                )
                            });
                            if delete.on_hover_text("删除这一天").clicked() {
                                delete_day = Some(day.date.clone());
                            }
                            let selected = app.history_selected_dates.contains(&day.date);
                            if sidebar_row(
                                ui,
                                format!("{}  ({})", day.date, day.total),
                                Some(selected),
                            )
                            .clicked()
                            {
                                ui.memory_mut(|memory| memory.request_focus(focus_id));
                                let modifiers = ui.input(|input| input.modifiers);
                                let order = if modifiers.shift {
                                    app.history_days
                                        .iter()
                                        .map(|day| day.date.as_str())
                                        .collect()
                                } else {
                                    Vec::new()
                                };
                                select_list_item(
                                    &mut app.history_selected_dates,
                                    &mut app.history_date_anchor,
                                    &day.date,
                                    modifiers,
                                    &order,
                                );
                                if !modifiers.command && !modifiers.ctrl && !modifiers.shift {
                                    open = Some(HistoryScope::Day(day.date.clone()));
                                }
                            }
                        },
                    );
                });
            }
        });
    if let Some(day) = delete_day {
        app.prepare_history_delete(HistoryDeletion::Dates(vec![day]));
    }
    if let Some(scope) = open {
        app.open_history(scope);
    }
}

fn history(app: &mut Recho, ui: &mut egui::Ui) {
    const RETENTION_OPTIONS: [(u32, &str); 4] =
        [(3, "3 天"), (7, "7 天"), (30, "30 天"), (0, "永久")];
    let tab = app.active_history().unwrap();
    let (offset, has_more, loading) = (tab.offset, tab.has_more, tab.load.is_some());
    let spacing = ui.spacing();
    let previous_height = spacing.interact_size.y;
    let control_height = ui
        .text_style_height(&egui::TextStyle::Button)
        .max(spacing.icon_width)
        + 2.0 * spacing.button_padding.y;
    ui.spacing_mut().interact_size.y = previous_height.max(control_height);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !app.selection.is_empty()
                    && !app.history_delete_pending
                    && app.history_delete.is_none(),
                egui::Button::new("删除所选"),
            )
            .clicked()
        {
            app.prepare_history_delete(HistoryDeletion::Selected(
                app.selection.iter().cloned().collect(),
            ));
        }
        if ui.button("刷新").clicked() {
            app.load_history(offset);
        }
        if ui
            .add_enabled(!loading && offset > 0, egui::Button::new("上一页"))
            .clicked()
        {
            app.select(None);
            app.load_history(offset.saturating_sub(100));
        }
        if ui
            .add_enabled(!loading && has_more, egui::Button::new("下一页"))
            .clicked()
        {
            app.select(None);
            app.load_history(offset + 100);
        }
        ui.weak(format!("第 {} 页", offset / 100 + 1));
        if let Some(current) = app.history_retention_days {
            let mut days = current;
            let label = if current == 0 {
                "永久保留".into()
            } else {
                format!("保留 {current} 天")
            };
            ui.add_enabled_ui(
                app.history_retention_save.is_none()
                    && !app.history_delete_pending
                    && app.history_delete.is_none(),
                |ui| {
                    egui::ComboBox::from_id_salt("history_retention")
                        .selected_text(label)
                        .width(84.0)
                        .show_ui(ui, |ui| {
                            for (value, text) in RETENTION_OPTIONS {
                                ui.selectable_value(&mut days, value, text);
                            }
                        })
                        .response
                        .on_hover_text("设置历史记录的保留时间");
                },
            );
            if days != current {
                if days != 0 && (current == 0 || days < current) {
                    app.history_retention_confirmation = Some((current, days));
                } else {
                    app.save_history_retention(current, days);
                }
            }
        }
    });
    ui.spacing_mut().interact_size.y = previous_height;
    let tab = app.active_history().unwrap();
    if tab.load.is_some() {
        ui.spinner();
    } else if tab.rows.is_empty() {
        ui.label(if tab.loaded {
            "没有匹配的历史记录"
        } else {
            "历史尚未加载"
        });
    }
    let divider_top = ui.separator().rect.center().y;
    capture_panes(app, ui, Some(divider_top));
}

fn capture_panes(app: &mut Recho, ui: &mut egui::Ui, divider_top: Option<f32>) {
    let panel_id = egui::Id::new(("details", &app.history_scope));
    let sash_id = panel_id.with("sash");
    let available = ui.available_rect_before_wrap();
    let width = available.width();
    let minimum = (width * 0.4).min(330.0);
    let mut ratio: f32 = ui.data_mut(|data| data.get_temp(panel_id)).unwrap_or(0.5);
    let sash = ui.ctx().read_response(sash_id);
    if let Some(response) = &sash
        && (response.dragged() || response.drag_stopped())
        && let Some(pointer) = response.interact_pointer_pos()
        && width > 0.0
    {
        ratio = (available.right() - pointer.x).clamp(minimum, width - minimum) / width;
        ui.data_mut(|data| data.insert_temp(panel_id, ratio));
    }
    let size = (width * ratio).clamp(minimum, width - minimum);
    let fit_size = sash.is_some_and(|response| response.double_clicked());
    let panel = egui::Panel::right(panel_id)
        .exact_size(size)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(0, 2)))
        .show(ui, |ui| {
            ui.take_available_space();
            details(app, ui);
        });
    let rect = panel.response.rect;
    egui::CentralPanel::no_frame().show(ui, |ui| {
        with_faster_vertical_scroll(ui, |ui| capture_table(app, ui, fit_size));
    });
    let radius = ui.style().interaction.resize_grab_radius_side;
    let hit = egui::Rect::from_min_max(
        egui::pos2(rect.left() - radius, rect.top()),
        egui::pos2(rect.left() + radius, rect.bottom()),
    );
    let response = ui.interact(hit, sash_id, egui::Sense::click_and_drag());
    let widgets = &ui.visuals().widgets;
    let mut stroke = if response.dragged() {
        widgets.active.fg_stroke
    } else if response.hovered() {
        widgets.hovered.fg_stroke
    } else {
        widgets.noninteractive.bg_stroke
    };
    stroke.width = 3.0;
    ui.painter().vline(
        rect.left() + stroke.width / 2.0,
        divider_top.unwrap_or(rect.top() - ui.spacing().item_spacing.y)..=rect.bottom(),
        stroke,
    );
    if response.hovered() || response.dragged() {
        ui.set_cursor_icon(egui::CursorIcon::ResizeColumn);
    }
}

const CAPTURE_HEADER_HEIGHT: f32 = 28.0;
const CAPTURE_ROW_HEIGHT: f32 = 26.0;

fn capture_table(app: &mut Recho, ui: &mut egui::Ui, fit_size: bool) {
    let colors = app.theme.palette(ui.ctx());
    let history = app.history_scope.is_some();
    let all_history_dates = app.history_scope == Some(HistoryScope::All);
    let focus_id = ui.make_persistent_id(("capture_focus", history));
    if !history
        && ui.memory(|memory| memory.focused().is_none() || memory.has_focus(focus_id))
        && ui.input_mut(clear_capture_pressed)
    {
        app.clear_capture_space();
    }
    if history && app.active_rows().is_empty() {
        return;
    }
    if !history && app.rows.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.strong(if app.running {
                    "停止调试                 ⌘ / Ctrl + G"
                } else {
                    "开始调试                 ⌘ / Ctrl + G"
                });
                if ui.button("连接设置").clicked() {
                    app.connection_open = true;
                }
            });
        });
        return;
    }
    ui.interact(
        egui::Rect::NOTHING,
        focus_id,
        egui::Sense::focusable_noninteractive(),
    );
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            focus_id,
            egui::EventFilter {
                vertical_arrows: true,
                ..Default::default()
            },
        )
    });
    let mut scroll_to = None;
    let focused = ui.memory(|memory| memory.has_focus(focus_id));
    if focused {
        if history && app.history_delete.is_none() && ui.input_mut(select_all_pressed) {
            app.selection = app.active_rows().iter().map(|row| row.id.clone()).collect();
            if app.selection_anchor.is_none() {
                app.selection_anchor = app.active_rows().first().map(|row| row.id.clone());
            }
        }
        let page = ((ui.available_height() - CAPTURE_HEADER_HEIGHT - ui.spacing().item_spacing.y)
            / (CAPTURE_ROW_HEIGHT + ui.spacing().item_spacing.y))
            .floor()
            .max(1.0) as isize;
        let movement = ui.input_mut(|input| capture_navigation(input, page));
        if movement != 0 {
            let ids = visible_rows(
                &app.rows,
                &app.visible,
                app.active_history().map(|tab| tab.rows.as_slice()),
            );
            let current = app
                .selected
                .as_ref()
                .and_then(|id| ids.iter().position(|row| &row.id == id));
            if let Some(index) = moved_index(ids.len(), current, movement) {
                let id = ids[index].id.clone();
                app.select(Some(id));
                ui.ctx().request_discard("Show selected capture details");
                scroll_to = Some(index);
            }
        }
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            app.select(None);
            ui.ctx().request_discard("Clear selected capture details");
        }
        if ui.input_mut(|input| {
            input.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::C,
            )
        }) {
            if let Some(id) = app.selected.clone() {
                app.copy_curl(id);
            }
        }
    }
    if ui.available_width() <= 0.0 {
        return;
    }
    let mut choose = None;
    let mut sort = None;
    let mut curl = None;
    let mut edit = None;
    let mut hide = false;
    let mut export = false;
    let mut keep = None;
    let mut rule = None;
    let mut file_rule = None;
    let modifiers = ui.input(|input| input.modifiers);
    let archived = app
        .history_scope
        .as_ref()
        .and_then(|scope| app.history_tabs.get(scope))
        .map(|tab| tab.rows.as_slice());
    let rows = visible_rows(&app.rows, &app.visible, archived);
    if !history && rows.is_empty() {
        ui.weak("没有符合当前筛选条件的请求");
    }
    let application_icons = &mut app.application_icons;
    egui::ScrollArea::horizontal()
        .id_salt(("table_horizontal", history))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.visuals_mut().widgets.hovered.bg_fill = colors.chrome;
            ui.visuals_mut().widgets.noninteractive.bg_stroke.color =
                colors.bg.lerp_to_gamma(colors.line, 0.55);
            let cyan = if ui.visuals().dark_mode {
                egui::Color32::from_rgb(107, 216, 225)
            } else {
                egui::Color32::from_rgb(0, 104, 117)
            };
            let header_painter = ui.painter().clone();
            let header_gap = ui.spacing().item_spacing.x;
            let mut sort_headers = Vec::with_capacity(9);
            let fit = |ui: &egui::Ui, index| {
                fitted_capture_width(
                    ui,
                    &rows,
                    index,
                    history,
                    all_history_dates,
                    app.sort_column == index,
                )
            };
            let columns = CaptureColumns::new(ui, history, all_history_dates, fit_size, fit);
            let table = columns.table(ui);
            let table = if let Some(row) = scroll_to {
                table.scroll_to_row(row, None)
            } else {
                table
            };
            let mut hover_outline = None;
            let mut focus_outline = None;
            table
                .header(CAPTURE_HEADER_HEIGHT, |mut row| {
                    let titles = capture_column_titles(all_history_dates);
                    for (index, title) in titles.into_iter().enumerate() {
                        row.col(|ui| {
                            if !history {
                                let mut rect = ui.max_rect();
                                if index + 1 < titles.len() {
                                    rect.max.x += header_gap;
                                }
                                sort_headers.push((
                                    index,
                                    title,
                                    rect,
                                    header_painter.add(egui::Shape::Noop),
                                ));
                            }
                            capture_cell(ui, index, |ui| {
                                let title = RichText::new(title).font(crate::semibold_font(13.0));
                                if history {
                                    ui.add(egui::Label::new(title).truncate());
                                    return;
                                }
                                let active = app.sort_column == index;
                                let mut label = egui::Atoms::new(title);
                                if active {
                                    let chevron = if app.ascending {
                                        "\u{e5ce}"
                                    } else {
                                        "\u{e5cf}"
                                    };
                                    label.push_right(icon(chevron).size(12.0).color(colors.muted));
                                }
                                ui.spacing_mut().item_spacing.x = 1.0;
                                ui.spacing_mut().button_padding.x = 3.0;
                                ui.add(
                                    egui::Button::new(label)
                                        .frame(false)
                                        .sense(egui::Sense::hover())
                                        .truncate(),
                                );
                            })
                        });
                    }
                })
                .body(|mut body| {
                    let ui = body.ui_mut();
                    let painter = ui.painter().clone();
                    let hover_stroke = ui.visuals().widgets.hovered.bg_stroke;
                    let pointer_present = ui.ctx().pointer_hover_pos().is_some();
                    body.rows(CAPTURE_ROW_HEIGHT, rows.len(), |mut table_row| {
                        let row = rows[table_row.index()];
                        table_row.set_selected(app.selection.contains(&row.id));
                        let color = if row.error.is_some() || row.status >= 400 {
                            colors.red
                        } else {
                            colors.green
                        };
                        let highlight = (!history && app.spaces.marked.contains(&row.id))
                            .then(|| app.spaces.current().map(|space| space.highlight_color()))
                            .flatten();
                        let marked_color = match highlight {
                            Some("红色") => Some(colors.red),
                            Some("黄色") => Some(colors.warning),
                            Some("绿色") => Some(colors.green),
                            Some("蓝色") => Some(colors.key),
                            Some("青色") => Some(cyan),
                            _ => None,
                        };
                        let mut row_rect = egui::Rect::NOTHING;
                        for index in 0..CAPTURE_COLUMN_COUNT {
                            table_row.col(|ui| {
                                row_rect = row_rect.union(ui.max_rect());
                                capture_cell(ui, index, |ui| {
                                    let text =
                                        capture_column_text(row, index, history, all_history_dates);
                                    let mut text = RichText::new(text)
                                        .font(capture_cell_font())
                                        .color(if index == 5 {
                                            color
                                        } else {
                                            marked_color.unwrap_or(colors.text)
                                        });
                                    if highlight == Some("划线") {
                                        text = text.strikethrough();
                                    }
                                    if index == 4 {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        let size = egui::Vec2::splat(14.0);
                                        if let Some(texture) = application_icons
                                            .get(ui.ctx(), row.application_path.as_deref())
                                        {
                                            ui.image((texture.id(), size));
                                        } else {
                                            ui.add_sized(
                                                size,
                                                egui::Label::new(
                                                    icon("\u{e069}")
                                                        .size(size.y)
                                                        .color(colors.muted),
                                                )
                                                .selectable(false),
                                            );
                                        }
                                    }
                                    ui.add(egui::Label::new(text).truncate().selectable(false));
                                });
                                if index == 0 && row.rule_hit {
                                    let rect = ui.max_rect();
                                    let center = egui::pos2(rect.left() + 4.0, rect.center().y);
                                    ui.painter().circle_filled(center, 2.5, colors.accent);
                                    immediate_tooltip(
                                        ui,
                                        ui.id().with("capture_rule_hit"),
                                        egui::Rect::from_center_size(
                                            center,
                                            egui::Vec2::splat(8.0),
                                        ),
                                        "命中本地规则",
                                    );
                                }
                            });
                        }
                        if pointer_present
                            && painter.ctx().rect_contains_pointer(
                                painter.layer_id(),
                                row_rect.intersect(painter.clip_rect()),
                            )
                        {
                            hover_outline = Some((painter.clone(), row_rect, hover_stroke));
                        }
                        if focused && app.selected.as_ref() == Some(&row.id) {
                            focus_outline = Some((painter.clone(), row_rect));
                        }
                        let response = table_row.response();
                        if response.clicked() {
                            choose = Some((row.id.clone(), modifiers));
                        }
                        if response.secondary_clicked() && !app.selection.contains(&row.id) {
                            choose = Some((row.id.clone(), egui::Modifiers::NONE));
                        }
                        action_menu(egui::Popup::context_menu(&response), |ui| {
                            if menu_item(ui, "编辑并重发", true) {
                                edit = Some(row.id.clone());
                                ui.close();
                            }
                            ui.separator();
                            if menu_item(ui, "复制 URL", true) {
                                ui.ctx().copy_text(row.url.clone());
                                ui.close();
                            }
                            if menu_item(ui, "复制 cURL", true) {
                                curl = Some(row.id.clone());
                                ui.close();
                            }
                            if menu_item(ui, "导出所选 HAR", true) {
                                export = true;
                                ui.close();
                            }
                            ui.separator();
                            if menu_item(
                                ui,
                                "创建规则文件草稿",
                                row.url.starts_with("http://") || row.url.starts_with("https://"),
                            ) {
                                file_rule = Some((row.method.clone(), row.url.clone()));
                                ui.close();
                            }
                            for (caption, category) in [
                                ("添加重写规则", crate::rules_ui::RuleCategory::Rewrite),
                                ("添加断点", crate::rules_ui::RuleCategory::Breakpoint),
                                ("添加脚本", crate::rules_ui::RuleCategory::Script),
                            ] {
                                if menu_item(ui, caption, true) {
                                    rule = Some((category, row.method.clone(), row.url.clone()));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            for (caption, compare, now) in [
                                ("添加书签", false, false),
                                ("添加到对比池", true, false),
                                ("对比所选", true, true),
                            ] {
                                if menu_item(
                                    ui,
                                    caption,
                                    !row.incognito && (!now || app.selection.len() >= 2),
                                ) {
                                    keep = Some((compare, now));
                                    ui.close();
                                }
                            }
                            if !history {
                                ui.separator();
                                if menu_item(ui, "从此会话移除所选", true) {
                                    hide = true;
                                    ui.close();
                                }
                            }
                        });
                    });
                });
            columns.dividers(ui, fit);
            for (index, title, rect, background) in sort_headers {
                let mut click_rect = rect;
                let inset =
                    (ui.style().interaction.resize_grab_radius_side - header_gap * 0.5).max(0.0);
                if index > 0 {
                    click_rect.min.x += inset;
                }
                if index + 1 < CAPTURE_COLUMN_COUNT {
                    click_rect.max.x -= inset + header_gap;
                }
                let response = ui.interact(
                    click_rect,
                    ui.id().with(("capture_sort", index)),
                    egui::Sense::click(),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                });
                if response.hovered() {
                    header_painter.set(
                        background,
                        egui::Shape::rect_filled(rect, 0.0, colors.chrome),
                    );
                }
                if response.clicked() {
                    sort = Some(index);
                }
            }
            // Keep the outline continuous over the table's column separators.
            if let Some((painter, rect, stroke)) = hover_outline {
                painter.rect_stroke(rect, CONTROL_RADIUS, stroke, egui::StrokeKind::Inside);
            }
            if let Some((painter, rect)) = focus_outline {
                let stroke = egui::Stroke::new(1.5, colors.accent);
                painter.rect_stroke(rect, CONTROL_RADIUS, stroke, egui::StrokeKind::Inside);
            }
        });
    if let Some(column) = sort {
        if app.sort_column == column {
            app.ascending = !app.ascending;
        } else {
            app.sort_column = column;
            app.ascending = true;
        }
        app.refilter();
    }
    if let Some((id, modifiers)) = choose {
        let previous = app.selected.clone();
        app.select_row(id, modifiers);
        if app.selected != previous {
            ui.ctx().request_discard("Show selected capture details");
        }
        ui.memory_mut(|memory| memory.request_focus(focus_id));
    }
    if let Some(id) = curl {
        app.copy_curl(id);
    }
    if let Some(id) = edit {
        app.edit_capture(&id);
    }
    if hide {
        app.hide_selection();
    }
    if export {
        app.choose_har(ui.ctx(), true);
    }
    if let Some((compare, now)) = keep {
        let rows = match &app.history_scope {
            Some(scope) => &app.history_tabs[scope].rows,
            None => &app.rows,
        };
        let rows = rows
            .iter()
            .filter(|row| app.selection.contains(&row.id))
            .collect::<Vec<_>>();
        app.library.add(&app.worker, &rows, compare, now);
    }
    if let Some((method, url)) = file_rule {
        app.navigate(Navigation::Rules);
        app.rules.file_for_capture(method, url);
    }
    if let Some((category, method, url)) = rule {
        app.rules.new_for_capture(category, &method, &url);
    }
}

const CAPTURE_COLUMN_COUNT: usize = 9;
const CAPTURE_URL_COLUMN: usize = 3;
const CAPTURE_SIZE_COLUMN: usize = CAPTURE_COLUMN_COUNT - 1;
const CAPTURE_URL_MIN_WIDTH: f32 = 64.0;
const CAPTURE_CELL_PADDING: i8 = 7;

struct CaptureColumns {
    id: egui::Id,
    start: egui::Pos2,
    gap: f32,
    layout: CaptureColumnLayout,
}

#[derive(Clone, Copy)]
struct CaptureColumnLayout {
    available: f32,
    widths: [f32; CAPTURE_COLUMN_COUNT],
    url_cap: Option<f32>,
}

impl CaptureColumnLayout {
    fn resize(&mut self, available: f32, fit: impl Fn(usize) -> f32) {
        let mut delta = available - self.widths.iter().sum::<f32>();
        if available < self.available && delta < 0.0 {
            for (index, width) in self.widths.iter_mut().enumerate().rev() {
                if index == CAPTURE_URL_COLUMN {
                    continue;
                }
                let reduction = (*width - fit(index)).max(0.0).min(-delta);
                *width -= reduction;
                delta += reduction;
                if delta >= 0.0 {
                    break;
                }
            }
        } else if available > self.available && delta > 0.0 {
            for (index, width) in self.widths.iter_mut().enumerate() {
                if index == CAPTURE_URL_COLUMN {
                    continue;
                }
                let increase = (fit(index) - *width).max(0.0).min(delta);
                *width += increase;
                delta -= increase;
                if delta <= 0.0 {
                    break;
                }
            }
        }
        let minimum = self
            .url_cap
            .unwrap_or(CAPTURE_URL_MIN_WIDTH)
            .min(CAPTURE_URL_MIN_WIDTH);
        let url = &mut self.widths[CAPTURE_URL_COLUMN];
        *url = (*url + delta).clamp(minimum, self.url_cap.unwrap_or(f32::INFINITY));
        self.available = available;
    }
}

impl CaptureColumns {
    fn new(
        ui: &egui::Ui,
        history: bool,
        all_history_dates: bool,
        fit_size: bool,
        fit: impl Fn(&egui::Ui, usize) -> f32,
    ) -> Self {
        let id = ui
            .id()
            .with(("capture_columns", history, all_history_dates));
        let gap = ui.spacing().item_spacing.x;
        let available = ui.available_width()
            - ui.spacing().scroll.allocated_width()
            - gap * CAPTURE_SIZE_COLUMN as f32;
        let previous: Option<CaptureColumnLayout> = ui.data_mut(|data| data.get_temp(id));
        let mut layout = previous.unwrap_or_else(|| {
            let id_width = if all_history_dates { 132.0 } else { 60.0 };
            let widths = [
                id_width,
                60.0,
                80.0,
                CAPTURE_URL_MIN_WIDTH,
                108.0,
                65.0,
                112.0,
                75.0,
                75.0,
            ];
            CaptureColumnLayout {
                available: widths.iter().sum(),
                widths,
                url_cap: None,
            }
        });
        if fit_size {
            layout.widths[CAPTURE_SIZE_COLUMN] = fit(ui, CAPTURE_SIZE_COLUMN);
        }
        if previous.is_none() || available != layout.available || fit_size {
            layout.resize(available, |index| fit(ui, index));
            ui.data_mut(|data| data.insert_temp(id, layout));
        }
        Self {
            id,
            start: ui.cursor().min,
            gap,
            layout,
        }
    }

    fn table<'a>(&self, ui: &'a mut egui::Ui) -> TableBuilder<'a> {
        let mut table = TableBuilder::new(ui)
            .id_salt(self.id)
            .striped(true)
            .sense(egui::Sense::click())
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        for width in self.layout.widths {
            table = table.column(Column::exact(width));
        }
        table
    }

    fn dividers(&self, ui: &mut egui::Ui, fit: impl Fn(&egui::Ui, usize) -> f32) {
        let mut x = self.start.x - self.gap * 0.5;
        let bottom = ui.min_rect().bottom();
        let radius = ui.style().interaction.resize_grab_radius_side;
        for (index, width) in self.layout.widths[..CAPTURE_SIZE_COLUMN].iter().enumerate() {
            x += width + self.gap;
            let line = [egui::pos2(x, self.start.y), egui::pos2(x, bottom)];
            let mut hit = egui::Rect::from_min_max(line[0], line[1]).expand(radius);
            hit.max.x = hit.max.x.min(ui.clip_rect().right() - radius);
            let response = ui.interact(hit, self.id.with(index), egui::Sense::click_and_drag());
            let fit_requested = response.double_clicked();
            let new_width = if fit_requested {
                Some(fit(ui, index))
            } else if response.dragged() || response.drag_stopped() {
                ui.ctx()
                    .pointer_latest_pos()
                    .map(|pointer| width + pointer.x - x)
            } else {
                None
            };
            let minimum = if fit_requested {
                0.0
            } else if index == CAPTURE_URL_COLUMN {
                CAPTURE_URL_MIN_WIDTH
            } else {
                28.0
            };
            if let Some(new_width) = new_width.map(|value| value.max(minimum))
                && (new_width != *width || fit_requested)
            {
                let mut layout = self.layout;
                layout.widths[index] = new_width;
                if index == CAPTURE_URL_COLUMN {
                    layout.url_cap = fit_requested.then_some(new_width);
                } else if new_width < *width {
                    let available = layout.available;
                    layout.resize(available, |index| fit(ui, index));
                }
                ui.data_mut(|data| data.insert_temp(self.id, layout));
                ui.request_repaint();
            }
            if response.hovered() || response.dragged() {
                ui.set_cursor_icon(egui::CursorIcon::ResizeColumn);
            }
            let visuals = &ui.visuals().widgets;
            let stroke = if response.dragged() {
                visuals.active.bg_stroke
            } else if response.hovered() {
                visuals.hovered.bg_stroke
            } else {
                visuals.noninteractive.bg_stroke
            };
            ui.painter().line_segment(line, stroke);
        }
    }
}

fn capture_column_titles(all_history_dates: bool) -> [&'static str; CAPTURE_COLUMN_COUNT] {
    [
        if all_history_dates {
            "日期 / ID"
        } else {
            "ID"
        },
        "图标",
        "方法",
        "URL",
        "应用程序",
        "状态码",
        "服务器 IP",
        "时长",
        "大小",
    ]
}

fn capture_cell_font() -> egui::FontId {
    egui::FontId::new(13.0, egui::FontFamily::Name(crate::TABULAR_FAMILY.into()))
}

fn capture_column_text(
    row: &Row,
    index: usize,
    history: bool,
    all_history_dates: bool,
) -> Cow<'_, str> {
    match index {
        0 if history => match (row.history_id, row.history_date.as_deref()) {
            (Some(id), Some(date)) if all_history_dates => format!("{date} / {id}").into(),
            (Some(id), _) => id.to_string().into(),
            _ => "—".into(),
        },
        0 => row.live_id.map_or("—".into(), |id| id.to_string().into()),
        1 if row.url.starts_with("https:") => "♢".into(),
        1 => "↔".into(),
        2 => row.method.as_str().into(),
        CAPTURE_URL_COLUMN => row.url.as_str().into(),
        4 => row.application.as_str().into(),
        5 if row.status == 0 => "…".into(),
        5 => row.status.to_string().into(),
        6 => row.server_ip.as_str().into(),
        7 => format!("{} ms", row.duration_ms).into(),
        CAPTURE_SIZE_COLUMN => format!("{} B", row.response_bytes).into(),
        _ => unreachable!(),
    }
}

fn fitted_capture_width(
    ui: &egui::Ui,
    rows: &[&Row],
    index: usize,
    history: bool,
    all_history_dates: bool,
    sorted: bool,
) -> f32 {
    let header = capture_column_titles(all_history_dates)[index];
    let cell_font = capture_cell_font();
    let width = ui.fonts_mut(|fonts| {
        let mut header_width = fonts
            .layout_no_wrap(
                header.into(),
                crate::semibold_font(13.0),
                egui::Color32::WHITE,
            )
            .size()
            .x;
        if !history {
            header_width += 6.0;
            if sorted {
                header_width += 13.0;
            }
        }
        rows.iter().fold(header_width, |width, row| {
            let text = capture_column_text(row, index, history, all_history_dates);
            let text_width = fonts
                .layout_no_wrap(text.into(), cell_font.clone(), egui::Color32::WHITE)
                .size()
                .x;
            width.max(text_width + if index == 4 { 19.0 } else { 0.0 })
        })
    });
    (width + f32::from(CAPTURE_CELL_PADDING) * 2.0).ceil()
}

fn capture_cell(ui: &mut egui::Ui, column: usize, contents: impl FnOnce(&mut egui::Ui)) {
    let layout = match column {
        0 | 1 | 5 => egui::Layout::top_down(egui::Align::Center)
            .with_main_align(egui::Align::Center)
            .with_main_justify(true),
        7 | 8 => egui::Layout::right_to_left(egui::Align::Center),
        _ => egui::Layout::left_to_right(egui::Align::Center),
    };
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(CAPTURE_CELL_PADDING, 0))
        .show(ui, |ui| {
            ui.with_layout(layout, contents);
        });
}

pub(super) fn visible_rows<'a>(
    rows: &'a [Row],
    visible: &[usize],
    archived: Option<&'a [Row]>,
) -> Vec<&'a Row> {
    if let Some(archived) = archived {
        archived.iter().collect()
    } else {
        visible.iter().map(|&index| &rows[index]).collect()
    }
}

fn moved_index(len: usize, current: Option<usize>, step: isize) -> Option<usize> {
    let end = len.checked_sub(1)?;
    Some(match current {
        Some(index) => index.saturating_add_signed(step).min(end),
        None if step < 0 => end.saturating_sub(step.unsigned_abs() - 1),
        None => (step as usize - 1).min(end),
    })
}

fn capture_navigation(input: &mut egui::InputState, page: isize) -> isize {
    use egui::{Key, Modifiers};
    let home = input.consume_key(Modifiers::NONE, Key::Home);
    let end = input.consume_key(Modifiers::NONE, Key::End);
    let mut count = |key| input.count_and_consume_key(Modifiers::NONE, key) as isize;
    let rows = count(Key::ArrowDown) - count(Key::ArrowUp);
    let pages = count(Key::PageDown) - count(Key::PageUp);
    match (home, end) {
        (true, _) => isize::MIN,
        (_, true) => isize::MAX,
        _ => rows + pages * page,
    }
}

#[cfg(test)]
mod selection_tests {
    use super::{
        CAPTURE_COLUMN_COUNT, CAPTURE_SIZE_COLUMN, CAPTURE_URL_COLUMN, CAPTURE_URL_MIN_WIDTH,
        CaptureColumnLayout, CaptureColumns, Row, clear_capture_pressed, egui,
        fitted_capture_width, moved_index, select_list_item,
    };

    #[test]
    fn narrow_capture_keeps_column_layout_and_scrolls_horizontally() {
        let ctx = egui::Context::default();
        for width in [1200.0, 900.0, 700.0, 550.0, 280.0] {
            for scroll in [0.0, 400.0] {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 300.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let viewport = ui.available_width();
                        let table = egui::ScrollArea::horizontal()
                            .horizontal_scroll_offset(scroll)
                            .show(ui, |ui| {
                                let columns =
                                    CaptureColumns::new(ui, false, false, false, |_, index| {
                                        [60.0, 60.0, 80.0, 64.0, 108.0, 65.0, 112.0, 75.0, 75.0]
                                            [index]
                                    });
                                columns
                                    .table(ui)
                                    .header(28.0, |mut row| {
                                        for _ in 0..CAPTURE_COLUMN_COUNT {
                                            row.col(|_| {});
                                        }
                                    })
                                    .body(|body| {
                                        let widths = body.widths();
                                        assert_eq!(&widths[..3], &[60.0, 60.0, 80.0]);
                                        assert_eq!(&widths[4..], &[108.0, 65.0, 112.0, 75.0, 75.0]);
                                        let full_width =
                                            widths.iter().sum::<f32>() + columns.gap * 8.0;
                                        if width >= 900.0 {
                                            assert!((full_width - viewport).abs() <= 1.0);
                                        } else {
                                            assert_eq!(
                                                widths[CAPTURE_URL_COLUMN],
                                                CAPTURE_URL_MIN_WIDTH
                                            );
                                            assert!(full_width > viewport);
                                        }
                                    });
                            });
                        if width < 600.0 {
                            assert!(table.content_size.x > viewport);
                            let end = table.content_size.x - table.inner_rect.width();
                            assert!((table.state.offset.x - scroll.min(end)).abs() <= 1.0);
                        }
                    },
                )
                .textures_delta
                .clear();
            }
        }
    }

    #[test]
    fn pane_resize_favors_non_url_fit_before_adjusting_url() {
        let mut layout = CaptureColumnLayout {
            available: 660.0,
            widths: [55.0, 50.0, 66.0, 210.0, 67.0, 60.0, 66.0, 40.0, 46.0],
            url_cap: None,
        };
        let fits = [45.0, 50.0, 60.0, 120.0, 67.0, 60.0, 66.0, 40.0, 35.0];
        layout.resize(640.0, |index| fits[index]);
        assert_eq!(layout.widths[CAPTURE_URL_COLUMN], 210.0);
        assert_eq!(layout.widths[CAPTURE_SIZE_COLUMN], 35.0);
        layout.resize(600.0, |index| fits[index]);
        assert_eq!(layout.widths[CAPTURE_URL_COLUMN], 177.0);
        layout.resize(420.0, |index| fits[index]);
        assert_eq!(layout.widths[CAPTURE_URL_COLUMN], CAPTURE_URL_MIN_WIDTH);
        assert!(layout.widths.iter().sum::<f32>() > 420.0);
        layout.widths[0] = 34.0;
        layout.resize(600.0, |index| fits[index]);
        assert_eq!(layout.widths[0], fits[0]);
        assert_eq!(layout.widths[CAPTURE_URL_COLUMN], 177.0);
        layout.widths[CAPTURE_URL_COLUMN] = 120.0;
        layout.url_cap = Some(120.0);
        layout.resize(720.0, |index| fits[index]);
        assert_eq!(layout.widths[CAPTURE_URL_COLUMN], 120.0);
        assert_eq!(layout.widths[CAPTURE_SIZE_COLUMN], 35.0);
    }

    #[test]
    fn capture_column_resize_stops_when_the_pointer_stops() {
        for column in [3, 4] {
            check_column_drag(column);
        }
    }

    fn check_column_drag(column: usize) {
        let ctx = egui::Context::default();
        let frame = |events| {
            let mut width = 0.0;
            let mut separator = egui::Pos2::ZERO;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        let gap = ui.spacing().item_spacing.x;
                        let columns = CaptureColumns::new(ui, false, false, false, |_, _| 0.0);
                        columns
                            .table(ui)
                            .header(28.0, |mut row| {
                                for index in 0..CAPTURE_COLUMN_COUNT {
                                    row.col(|ui| {
                                        if index == column {
                                            let cell = ui.max_rect();
                                            separator = egui::pos2(
                                                cell.right() + gap / 2.0,
                                                cell.center().y,
                                            );
                                        }
                                    });
                                }
                            })
                            .body(|body| width = body.widths()[column]);
                        columns.dividers(ui, |_, _| unreachable!());
                    });
                },
            )
            .textures_delta
            .clear();
            (width, separator)
        };

        let (initial_width, initial_separator) = frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(initial_separator),
            egui::Event::PointerButton {
                pos: initial_separator,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let distance = 40.0;
        let pointer = initial_separator + egui::vec2(distance, 0.0);
        frame(vec![egui::Event::PointerMoved(pointer)]);
        for _ in 0..3 {
            let (width, separator) = frame(vec![]);
            assert!((width - initial_width - distance).abs() < 1.0, "{width}");
            assert!((separator.x - pointer.x).abs() < 1.0, "{separator:?}");
        }
    }

    #[test]
    fn double_click_fits_capture_url_to_the_longest_row() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::desktop_fonts());
        let short = Row {
            url: "https://example.org/short".into(),
            ..Default::default()
        };
        let long = Row {
            url: format!("https://example.org/{}", "segment/".repeat(12)),
            ..Default::default()
        };
        let mut time = 0.0;
        let mut frame = |rows: &[&Row], events, elapsed| {
            time += elapsed;
            let mut actual = 0.0;
            let mut fitted = 0.0;
            let mut divider = egui::Pos2::ZERO;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 400.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        let columns = CaptureColumns::new(ui, false, false, false, |_, _| 0.0);
                        fitted =
                            fitted_capture_width(ui, rows, CAPTURE_URL_COLUMN, false, false, false);
                        actual = columns.layout.widths[CAPTURE_URL_COLUMN];
                        divider = columns.start
                            + egui::vec2(
                                columns.layout.widths[..=CAPTURE_URL_COLUMN]
                                    .iter()
                                    .sum::<f32>()
                                    + (CAPTURE_URL_COLUMN as f32 + 0.5) * columns.gap,
                                14.0,
                            );
                        ui.set_min_height(28.0);
                        columns.dividers(ui, |_, index| {
                            assert_eq!(index, CAPTURE_URL_COLUMN);
                            fitted
                        });
                    });
                },
            )
            .textures_delta
            .clear();
            (actual, fitted, divider)
        };
        for rows in [&[&short, &long][..], &[&short][..]] {
            let (before, fitted, divider) = frame(rows, vec![], 1.0);
            if rows.len() == 2 {
                assert!(fitted > before);
            } else {
                assert!(fitted < before);
            }
            frame(rows, vec![egui::Event::PointerMoved(divider)], 0.04);
            for pressed in [true, false, true, false] {
                frame(
                    rows,
                    vec![egui::Event::PointerButton {
                        pos: divider,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    0.04,
                );
            }
            let (after, _, _) = frame(rows, vec![], 0.04);
            assert_eq!(after, fitted);
        }
    }

    #[test]
    fn capture_navigation_does_not_wrap_and_can_start_without_selection() {
        assert_eq!(moved_index(0, None, -1), None);
        assert_eq!(moved_index(4, None, -1), Some(3));
        assert_eq!(moved_index(4, None, 1), Some(0));
        assert_eq!(moved_index(4, Some(0), -1), Some(0));
        assert_eq!(moved_index(4, Some(3), 1), Some(3));
        assert_eq!(moved_index(80, Some(15), 45), Some(60));
    }

    #[test]
    fn details_tabs_show_both_versions_and_explain_the_star() {
        use super::{MessageTab, message_versions};
        let ctx = egui::Context::default();
        let mut current = MessageTab::Raw;
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    time: Some(0.0),
                    ..Default::default()
                },
                |ui| {
                    ui.add_space(80.0);
                    ui.horizontal(|ui| {
                        message_versions(
                            ui,
                            &mut current,
                            (MessageTab::Headers, MessageTab::OriginalHeaders),
                            "响应头",
                            true,
                            "Rule name",
                        );
                    });
                },
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let tabs = frame(vec![]);
        assert!(tabs.iter().any(|text| text.galley.text() == "响应头"));
        let actual = tabs
            .iter()
            .find(|text| text.galley.text() == "响应头*")
            .unwrap();
        let position = actual.pos + actual.galley.size() / 2.0;
        frame(vec![egui::Event::PointerMoved(position)]);
        let tooltip = frame(vec![])
            .into_iter()
            .find(|text| text.galley.text() == "Rule name")
            .unwrap();
        assert!(
            tooltip.pos.y + tooltip.galley.size().y < actual.pos.y,
            "tooltip at {:?}, tab label at {:?}",
            tooltip.pos,
            actual.pos
        );
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(current == MessageTab::Headers);
    }

    #[test]
    fn capture_navigation_handles_home_end_and_page_keys() {
        for (key, target) in [
            (egui::Key::Home, 0),
            (egui::Key::End, 99),
            (egui::Key::PageUp, 30),
            (egui::Key::PageDown, 70),
        ] {
            egui::Context::default()
                .run_ui(
                    egui::RawInput {
                        events: vec![egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    },
                    |ui| {
                        let step = ui.input_mut(|input| super::capture_navigation(input, 20));
                        assert_eq!(moved_index(100, Some(50), step), Some(target));
                    },
                )
                .textures_delta
                .clear();
        }
    }

    #[test]
    fn clear_shortcut_accepts_windows_cut_event_with_ctrl() {
        for (modifiers, expected) in [
            (
                egui::Modifiers {
                    command: true,
                    ..egui::Modifiers::CTRL
                },
                true,
            ),
            (egui::Modifiers::SHIFT, false),
        ] {
            let ctx = egui::Context::default();
            ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Cut],
                    ..Default::default()
                },
                |ui| {
                    assert_eq!(ui.input_mut(clear_capture_pressed), expected);
                },
            )
            .textures_delta
            .clear();
        }
    }

    #[test]
    fn list_selection_toggles_rows_and_extends_in_display_order() {
        let order = ["newest", "second", "third", "oldest"];
        let mut selected = std::collections::BTreeSet::new();
        let mut anchor = None;
        select_list_item(
            &mut selected,
            &mut anchor,
            "newest",
            egui::Modifiers::NONE,
            &order,
        );
        select_list_item(
            &mut selected,
            &mut anchor,
            "third",
            egui::Modifiers::CTRL,
            &order,
        );
        assert_eq!(selected, ["newest".into(), "third".into()].into());
        select_list_item(
            &mut selected,
            &mut anchor,
            "oldest",
            egui::Modifiers::SHIFT,
            &order,
        );
        assert_eq!(selected, ["oldest".into(), "third".into()].into());
        select_list_item(
            &mut selected,
            &mut anchor,
            "third",
            egui::Modifiers::CTRL,
            &order,
        );
        assert_eq!(selected, ["oldest".into()].into());
    }
}

const DETAIL_INSET: i8 = 8;

fn detail_content(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(DETAIL_INSET, 0))
        .show(ui, content);
}

fn detail_separator(ui: &mut egui::Ui) {
    ui.add(egui::Separator::default().grow(f32::from(DETAIL_INSET)));
}

fn detail_divider_style(ui: &mut egui::Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.noninteractive.bg_stroke.width = 3.0;
    widgets.hovered.fg_stroke.width = 3.0;
    widgets.active.fg_stroke.width = 3.0;
}

fn details(app: &mut Recho, ui: &mut egui::Ui) {
    let Some(row) = app
        .active_rows()
        .iter()
        .find(|row| app.selected.as_ref() == Some(&row.id))
    else {
        ui.centered_and_justified(|ui| ui.weak("选择一条抓包查看详情"));
        return;
    };
    let panel = &app.messages[0];
    let url = if matches!(
        panel.tab,
        MessageTab::OriginalOverview | MessageTab::OriginalRaw
    ) {
        let original = panel
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.detail.original.start_line.as_deref());
        request_target(row, original).1
    } else {
        &row.url
    };
    let colors = app.theme.palette(ui.ctx());
    detail_content(ui, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), body::response::ACTION_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                body::response::copy(ui, "复制 URL", !url.is_empty(), || url.to_owned());
                ui.vertical(|ui| {
                    ui.take_available_width();
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    ui.add(egui::Label::new(url_layout(url, font, colors)).wrap());
                });
            },
        );
        detail_separator(ui);
    });
    let response_gap = 8.0;
    let height = (ui.available_height() - response_gap).max(0.0);
    let minimum = 120.0_f32.min(height / 2.0);
    let style = ui.style().clone();
    detail_divider_style(ui);
    egui::Panel::top("request")
        .default_size(height * 0.48)
        .min_size(minimum)
        .max_size(height - minimum)
        .resizable(true)
        .frame(egui::Frame::side_top_panel(&style).inner_margin(egui::Margin::symmetric(0, 2)))
        .show(ui, |ui| {
            ui.set_style(style.clone());
            ui.take_available_space();
            detail_content(ui, |ui| message(app, ui, 0));
        });
    ui.set_style(style);
    ui.add_space(response_gap);
    detail_content(ui, |ui| message(app, ui, 1));
}

fn url_layout(url: &str, font: egui::FontId, colors: Palette) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut append = |text: &str, color| {
        if !text.is_empty() {
            job.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
        }
    };

    let (address, fragment) = url
        .split_once('#')
        .map_or((url, None), |(address, fragment)| (address, Some(fragment)));
    let (address, query) = address
        .split_once('?')
        .map_or((address, None), |(address, query)| (address, Some(query)));
    let address = match address.split_once("://") {
        Some((scheme, address)) if !scheme.is_empty() && !scheme.contains('/') => {
            append(scheme, colors.green);
            append("://", colors.text);
            address
        }
        _ => address,
    };
    let (host, path) = address.split_at(address.find('/').unwrap_or(address.len()));
    append(host, colors.accent);
    append(path, colors.key);

    if let Some(query) = query {
        append("?", colors.text);
        for (index, param) in query.split('&').enumerate() {
            if index > 0 {
                append("&", colors.text);
            }
            if let Some((key, value)) = param.split_once('=') {
                append(key, colors.red);
                append("=", colors.text);
                append(value, colors.warning);
            } else {
                append(param, colors.red);
            }
        }
    }
    if let Some(fragment) = fragment {
        append("#", colors.text);
        append(fragment, colors.muted);
    }
    job
}

#[cfg(test)]
#[test]
fn url_layout_preserves_encoded_and_repeated_parameters() {
    use egui::epaint::text::ByteRangeExt;

    let colors = Theme::default().palette(&egui::Context::default());
    let url = "https://[::1]:8080/订单?key=%2F&key=a=b&&flag&empty=#原样?";
    let job = url_layout(url, egui::FontId::default(), colors);
    assert_eq!(job.text, url);
    let sections: Vec<_> = job
        .sections
        .iter()
        .map(|section| (section.byte_range.slice(&job.text), section.format.color))
        .collect();
    for (text, color) in [
        ("https", colors.green),
        ("[::1]:8080", colors.accent),
        ("/订单", colors.key),
        ("key", colors.red),
        ("%2F", colors.warning),
        ("a=b", colors.warning),
        ("flag", colors.red),
    ] {
        assert!(sections.contains(&(text, color)));
    }
}

fn request_target<'a>(row: &'a Row, original: Option<&'a str>) -> (&'a str, &'a str) {
    original
        .and_then(|line| line.split_once(' '))
        .unwrap_or((&row.method, &row.url))
}

pub(crate) fn raw_head(row: &Row, request: bool, original: Option<&str>, headers: &str) -> String {
    fn version(protocol: &str) -> &str {
        match protocol {
            "HTTP/2" => "HTTP/2.0",
            "HTTP/3" => "HTTP/3.0",
            _ => protocol,
        }
    }

    let (mut head, header_name, url) = if request {
        let (method, url) = request_target(row, original);
        (
            format!("{method} {url} {}", version(&row.protocol))
                .trim_end()
                .to_owned(),
            "host",
            url,
        )
    } else {
        let original = original.unwrap_or_default();
        let (protocol, status) = original
            .split_once(' ')
            .filter(|(protocol, _)| protocol.starts_with("HTTP/"))
            .unwrap_or((&row.protocol, original));
        let (code, phrase) = status.split_once(' ').unwrap_or((status, ""));
        let code = code.parse().unwrap_or(row.status);
        let line = if code == 0 {
            String::new()
        } else {
            let phrase = if phrase.is_empty() {
                http::StatusCode::from_u16(code)
                    .ok()
                    .and_then(|status| status.canonical_reason())
                    .unwrap_or_default()
            } else {
                phrase
            };
            format!("{} {code} {phrase}", version(protocol))
                .trim()
                .to_owned()
        };
        (line, "date", "")
    };
    let mut append = |line: &str| {
        if !head.is_empty() {
            head.push_str("\r\n");
        }
        head.push_str(line);
    };
    let preferred = headers.lines().enumerate().find(|(_, line)| {
        line.split_once(':')
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case(header_name))
    });
    if let Some((_, line)) = preferred {
        append(line);
    } else if request
        && let Ok(url) = url::Url::parse(url)
        && url.has_host()
    {
        let authority = &url[url::Position::BeforeHost..url::Position::AfterPort];
        append(&format!("host: {authority}"));
    }
    for (index, line) in headers.lines().enumerate() {
        if preferred.is_none_or(|(preferred, _)| index != preferred) {
            append(line);
        }
    }
    head
}

#[cfg(test)]
#[test]
fn raw_message_heads_place_host_and_date_after_start_lines() {
    let row = Row {
        method: "GET".into(),
        url: "https://[::1]:8443/path?q=1".into(),
        protocol: "HTTP/2".into(),
        status: 200,
        ..Default::default()
    };
    assert_eq!(
        raw_head(&row, true, None, "accept: */*"),
        "GET https://[::1]:8443/path?q=1 HTTP/2.0\r\nhost: [::1]:8443\r\naccept: */*"
    );
    assert_eq!(
        raw_head(
            &row,
            true,
            Some("POST https://original.test/"),
            "accept: */*\r\nHost: override.test"
        ),
        "POST https://original.test/ HTTP/2.0\r\nHost: override.test\r\naccept: */*"
    );
    assert_eq!(
        raw_head(
            &row,
            false,
            None,
            "set-cookie: a\r\ndate: now\r\nset-cookie: b"
        ),
        "HTTP/2.0 200 OK\r\ndate: now\r\nset-cookie: a\r\nset-cookie: b"
    );
    assert_eq!(
        raw_head(&row, false, Some("404"), ""),
        "HTTP/2.0 404 Not Found"
    );
    assert_eq!(
        raw_head(&row, false, Some("HTTP/1.1 418 Custom"), ""),
        "HTTP/1.1 418 Custom"
    );
}

fn message(app: &mut Recho, ui: &mut egui::Ui, index: usize) {
    let colors = app.theme.palette(ui.ctx());
    let request = index == 0;
    let history = app.history_scope.is_some();
    let rows = match &app.history_scope {
        Some(scope) => &app.history_tabs[scope].rows,
        None => &app.rows,
    };
    let Some(row) = rows
        .iter()
        .find(|row| app.selected.as_ref() == Some(&row.id))
    else {
        return;
    };
    let panel = &mut app.messages[index];
    let changes = panel
        .viewer
        .as_ref()
        .map_or(&[][..], |viewer| viewer.detail.rule_changes.as_slice());
    let original = panel.viewer.as_ref().map(|viewer| &viewer.detail.original);
    let original_line = original.and_then(|original| original.start_line.as_deref());
    let original_headers = original.and_then(|original| original.headers.as_deref());
    let original_body = panel.viewer.as_ref().is_some_and(|viewer| {
        viewer.original_content.is_some() || viewer.detail.original.body_notice.is_some()
    });
    let original_raw = original_line.is_some() || original_headers.is_some() || original_body;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(if request { "请求" } else { "响应" }).font(crate::semibold_font(14.0)),
        );
        if !request {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let more =
                    body::response::action(ui, "\u{e5d3}", "更多响应操作", panel.viewer.is_some());
                if let Some(viewer) = &panel.viewer {
                    action_menu(egui::Popup::menu(&more), |ui| {
                        if menu_item(ui, "复制响应头", !viewer.detail.headers.is_empty()) {
                            ui.ctx().copy_text(viewer.detail.headers.clone());
                            ui.close();
                        }
                        let text = match &viewer.content {
                            Content::Text { text, .. } if viewer.detail.notice.is_none() => {
                                Some(text)
                            }
                            _ => None,
                        };
                        if menu_item(ui, "复制响应头和正文", text.is_some()) {
                            if let Some(text) = text {
                                ui.ctx().copy_text(format!(
                                    "{}\r\n\r\n{text}",
                                    viewer.detail.headers.trim_end_matches(['\r', '\n']),
                                ));
                            }
                            ui.close();
                        }
                    });
                }
                if row.status > 0 {
                    let color = if row.error.is_some() || row.status >= 400 {
                        colors.red
                    } else {
                        colors.green
                    };
                    let names = rule_names(changes, &[RulePart::StartLine]);
                    if !names.is_empty() {
                        let mark = ui.colored_label(colors.accent, "*");
                        immediate_tooltip(ui, mark.id, mark.rect, &names);
                    }
                    response_badge(ui, row.status.to_string(), color, colors.bg, "HTTP 状态码");
                }
                if !row.protocol.is_empty() {
                    let protocol = match row.protocol.as_str() {
                        "HTTP/2" | "HTTP/2.0" => "h2",
                        "HTTP/3" | "HTTP/3.0" => "h3",
                        protocol => protocol,
                    };
                    response_badge(ui, protocol, colors.green, colors.bg, &row.protocol);
                }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        if request {
            message_versions(
                ui,
                &mut panel.tab,
                (MessageTab::Overview, MessageTab::OriginalOverview),
                "总览",
                original_line.is_some(),
                &rule_names(changes, &[RulePart::StartLine]),
            );
        }
        message_versions(
            ui,
            &mut panel.tab,
            (MessageTab::Raw, MessageTab::OriginalRaw),
            "原始",
            original_raw,
            &rule_names(
                changes,
                &[RulePart::StartLine, RulePart::Headers, RulePart::Body],
            ),
        );
        for (tabs, label, part, available) in [
            (
                (MessageTab::Headers, MessageTab::OriginalHeaders),
                if request { "请求头" } else { "响应头" },
                RulePart::Headers,
                original_headers.is_some(),
            ),
            (
                (MessageTab::Body, MessageTab::OriginalBody),
                if request { "请求体" } else { "响应体" },
                RulePart::Body,
                original_body,
            ),
        ] {
            message_versions(
                ui,
                &mut panel.tab,
                tabs,
                label,
                available,
                &rule_names(changes, &[part]),
            );
        }
    });
    detail_separator(ui);
    if let Some(error) = &panel.error {
        let title = if history {
            "读取归档失败"
        } else {
            "读取详情失败"
        };
        ui.add(
            egui::Label::new(RichText::new(format!("{title}：{error}")).color(colors.red)).wrap(),
        );
    }
    if matches!(
        panel.tab,
        MessageTab::Overview | MessageTab::OriginalOverview
    ) {
        let (method, _) = request_target(
            row,
            original_line.filter(|_| panel.tab == MessageTab::OriginalOverview),
        );
        let mut open_source = None;
        egui::ScrollArea::vertical()
            .id_salt("request_overview")
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = &row.error {
                    ui.colored_label(colors.red, error);
                }
                for (key, value) in [
                    ("方法", method),
                    ("协议", row.protocol.as_str()),
                    ("应用程序", row.application.as_str()),
                    ("服务器 IP", row.server_ip.as_str()),
                    ("状态", &row.status.to_string()),
                ] {
                    ui.horizontal(|ui| {
                        ui.add_sized([85.0, 20.0], egui::Label::new(RichText::new(key).weak()));
                        ui.add(egui::Label::new(value).wrap());
                    });
                }
                if let Some(viewer) = &panel.viewer
                    && !viewer.detail.rule_sources.is_empty()
                {
                    detail_separator(ui);
                    ui.strong("命中的规则");
                    for source in &viewer.detail.rule_sources {
                        if ui
                            .link(format!("{} · 第 {} 行", source.file, source.line))
                            .clicked()
                        {
                            open_source = Some(source.clone());
                        }
                        ui.add(egui::Label::new(RichText::new(&source.text).monospace()).wrap());
                    }
                }
            });
        if let Some(source) = open_source {
            app.navigate(Navigation::Rules);
            app.rules
                .open_source(&source.file, source.line, &source.text);
        }
        return;
    }
    if !request {
        ui.horizontal(|ui| {
            ui.weak(format!("{} ms", row.duration_ms));
            ui.separator();
            ui.weak(format!("{} bytes", row.response_bytes));
        });
    }
    if let Some(error) = &row.error {
        ui.colored_label(colors.red, error);
    }
    if !request || row.error.is_some() {
        detail_separator(ui);
    }
    let Some(viewer) = &mut panel.viewer else {
        if panel.load.is_some() {
            ui.label(if history {
                "正在读取归档…"
            } else {
                "正在加载正文…"
            });
        }
        return;
    };
    if !request || matches!(panel.tab, MessageTab::Raw | MessageTab::OriginalRaw) {
        ui.spacing_mut().scroll.fade.strength = 0.0;
    }
    if matches!(panel.tab, MessageTab::Headers | MessageTab::OriginalHeaders) {
        let headers = if panel.tab == MessageTab::OriginalHeaders {
            viewer
                .detail
                .original
                .headers
                .as_deref()
                .unwrap_or_default()
        } else {
            &viewer.detail.headers
        };
        egui::ScrollArea::both()
            .id_salt(("headers", index, panel.tab == MessageTab::OriginalHeaders))
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new(("header_grid", index))
                    .striped(true)
                    .show(ui, |ui| {
                        for line in headers.lines() {
                            let (name, value) = line.split_once(':').unwrap_or((line, ""));
                            ui.label(RichText::new(name).color(colors.key));
                            ui.label(value.trim());
                            ui.end_row();
                        }
                        for line in viewer.detail.trailers.lines() {
                            ui.weak("Trailer");
                            ui.monospace(line);
                            ui.end_row();
                        }
                    });
            });
        return;
    }
    let raw = matches!(panel.tab, MessageTab::Raw | MessageTab::OriginalRaw);
    let original = matches!(
        panel.tab,
        MessageTab::OriginalRaw | MessageTab::OriginalBody
    );
    let raw_head = raw.then(|| {
        let original = original.then_some(&viewer.detail.original);
        raw_head(
            row,
            request,
            original.and_then(|message| message.start_line.as_deref()),
            original
                .and_then(|message| message.headers.as_deref())
                .unwrap_or(&viewer.detail.headers),
        )
    });
    let empty = Content::Binary(Vec::new());
    let (content, notice) = if original && original_body {
        let notice = viewer.detail.original.body_notice.as_deref();
        (viewer.original_content.as_ref().unwrap_or(&empty), notice)
    } else {
        (&viewer.content, viewer.detail.notice.as_deref())
    };
    if viewer.message_mode != Some(panel.tab) {
        viewer.message_mode = Some(panel.tab);
        viewer.structured = None;
        viewer.response = body::response::View::default();
    }
    if !request {
        if raw {
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.floating = false;
            scroll.bar_width = 6.0;
            scroll.bar_inner_margin = 4.0;
        }
        let mime = if original {
            viewer
                .detail
                .original
                .headers
                .as_deref()
                .and_then(|headers| {
                    headers
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find_map(|(name, value)| {
                            name.eq_ignore_ascii_case("content-type")
                                .then_some(value.trim())
                        })
                })
                .unwrap_or(&row.content_type)
        } else {
            &row.content_type
        };
        ui.push_id((&viewer.detail.id, "response", original, raw), |ui| {
            viewer.response.show(
                ui,
                &mut panel.format,
                content,
                notice,
                raw_head.as_deref(),
                mime,
                &mut app.response_save,
            );
        });
        return;
    }
    if let Some(head) = raw_head {
        ui.push_id((&viewer.detail.id, "request_raw", original), |ui| {
            viewer
                .response
                .show_raw_request(ui, &head, content, notice, &mut app.response_save);
        });
        return;
    }
    if content.bytes().is_empty() {
        ui.centered_and_justified(|ui| {
            if let Some(notice) = notice {
                ui.colored_label(colors.warning, notice);
            } else {
                ui.weak("无请求体");
            }
        });
        return;
    }
    let format = panel.format.get_or_insert(BodyFormat::Raw);
    let is_text = matches!(content, Content::Text { .. });
    if !is_text {
        *format = BodyFormat::Hex;
    }
    {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(2, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (option, label) in [
                        (BodyFormat::Raw, "Raw"),
                        (BodyFormat::Json, "JSON"),
                        (BodyFormat::Tree, "Tree"),
                        (BodyFormat::Hex, "Hex"),
                    ] {
                        if ui
                            .add_enabled(
                                is_text || option == BodyFormat::Hex,
                                egui::Button::selectable(*format == option, label)
                                    .min_size(egui::vec2(38.0, 27.0)),
                            )
                            .clicked()
                        {
                            *format = option;
                        }
                    }
                    if let Content::Text { text, .. } = content {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if notice.is_none() {
                                "复制完整正文"
                            } else {
                                "复制预览"
                            };
                            if ui
                                .add(
                                    egui::Button::new(label)
                                        .min_size(egui::vec2(0.0, 27.0))
                                        .frame_when_inactive(false),
                                )
                                .clicked()
                            {
                                ui.ctx().copy_text(text.clone());
                            }
                        });
                    }
                });
            });
    }
    if let Some(notice) = notice {
        ui.colored_label(colors.warning, notice);
    }
    if matches!(*format, BodyFormat::Json | BodyFormat::Tree) {
        let parsed = viewer.structured.get_or_insert_with(|| {
            let bytes = content.bytes();
            if bytes.len() > 8 * 1024 * 1024 {
                return Err("结构化视图支持最多 8 MiB，完整正文可在 Raw / Hex 查看".into());
            }
            serde_json::from_slice(bytes).map_err(|error| format!("正文不是有效 JSON：{error}"))
        });
        match parsed {
            Ok(value) => {
                ui.push_id((&viewer.detail.id, index), |ui| {
                    body::show_structured(ui, value, *format == BodyFormat::Tree);
                });
            }
            Err(error) => {
                ui.label(error.as_str());
            }
        }
        return;
    }
    if *format == BodyFormat::Raw {
        if let Content::Text { text, .. } = content {
            viewer.response.raw.show(
                ui,
                egui::ScrollArea::vertical()
                    .id_salt(("body", index, &viewer.detail.id, original, false))
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, false]),
                text,
                None,
                false,
            );
        }
        return;
    }
    let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
    let count = content.bytes().len().div_ceil(16);
    egui::ScrollArea::both()
        .id_salt(("body", index, &viewer.detail.id, original, true))
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
        .show_rows(ui, row_height, count, |ui, range| {
            for row in range {
                ui.add(
                    egui::Label::new(RichText::new(hex_row(content.bytes(), row)).monospace())
                        .extend(),
                );
            }
        });
}

fn message_versions(
    ui: &mut egui::Ui,
    current: &mut MessageTab,
    (actual, original): (MessageTab, MessageTab),
    label: &str,
    available: bool,
    rules: &str,
) {
    if available {
        message_tab(ui, current, original, label, "");
    } else if *current == original {
        *current = actual;
    }
    let rules = if available && rules.is_empty() {
        "规则处理后的报文"
    } else {
        rules
    };
    message_tab(ui, current, actual, label, rules);
}

fn message_tab(
    ui: &mut egui::Ui,
    current: &mut MessageTab,
    tab: MessageTab,
    label: &str,
    rules: &str,
) -> egui::Response {
    let label = if rules.is_empty() {
        label.to_owned()
    } else {
        format!("{label}*")
    };
    let button = ui.add(
        egui::Button::selectable(*current == tab, label).min_size(egui::vec2(0.0, CONTROL_HEIGHT)),
    );
    if !rules.is_empty() {
        immediate_tooltip(ui, button.id, button.rect, rules);
    }
    if button.clicked() {
        *current = tab;
    }
    button
}

fn immediate_tooltip(ui: &egui::Ui, id: egui::Id, rect: egui::Rect, text: &str) {
    let rect = rect.intersect(ui.clip_rect());
    if ui.ctx().rect_contains_pointer(ui.layer_id(), rect) {
        let mut tooltip = egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), id, rect);
        tooltip.popup = tooltip.popup.align(egui::RectAlign::TOP_START).gap(8.0);
        tooltip.show(|ui| ui.label(text));
    }
}

fn rule_names(changes: &[RuleChange], parts: &[RulePart]) -> String {
    let mut names = Vec::new();
    for change in changes {
        let name = change.name.as_str();
        if change.parts.iter().any(|part| parts.contains(part)) && !names.contains(&name) {
            names.push(name);
        }
    }
    names.join("\n")
}

fn response_badge(
    ui: &mut egui::Ui,
    text: impl Into<String>,
    foreground: egui::Color32,
    background: egui::Color32,
    title: &str,
) {
    egui::Frame::new()
        .fill(background.lerp_to_gamma(foreground, 0.13))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(foreground))
        })
        .response
        .on_hover_text(title);
}

fn dialogs(app: &mut Recho, ctx: &egui::Context) {
    #[cfg(not(target_os = "macos"))]
    if app.about_open {
        let modal = Theme::modal(ctx, egui::Id::new("about_recho")).show(ctx, |ui| {
            Theme::dialog_width(ui, 280.0);
            let close = dialog_header(ui, "关于 recho", true);
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                #[cfg(windows)]
                app.title_bar.icon(ui, 64.0);
                ui.heading("recho");
                ui.label(concat!("版本 ", env!("CARGO_PKG_VERSION")));
                ui.add_space(16.0);
            });
            close
        });
        if modal.inner || modal.should_close() {
            app.about_open = false;
        }
    }
    app.network.show(ctx, &app.worker);
    crate::capture_filter_ui::highlight_dialog(app, ctx);
    if app.connection_open {
        let modal = Theme::modal(ctx, egui::Id::new("connection_settings")).show(ctx, |ui| {
            Theme::dialog_width(ui, 480.0);
            let close = dialog_header(ui, "连接设置", true);
            let address_ready = app.ready && app.port != 0;
            ui.horizontal(|ui| {
                ui.label(if address_ready {
                    format!("代理地址  {}", app.proxy_address())
                } else {
                    "正在启动引擎…".into()
                });
                if ui
                    .add_enabled(address_ready, egui::Button::new("修改端口号"))
                    .clicked()
                {
                    app.port_dialog = Some(network_ui::PortDialog::new(app.port));
                }
                if ui
                    .add_enabled(address_ready, egui::Button::new("复制代理地址"))
                    .clicked()
                {
                    ctx.copy_text(app.proxy_address());
                }
            });
            ui.separator();
            let (active, pending) = app.system_proxy;
            let label = if active || pending {
                "恢复系统代理"
            } else {
                "启用系统代理"
            };
            if ui
                .add_enabled(
                    app.ready && (app.running || pending),
                    egui::Button::new(label),
                )
                .clicked()
            {
                app.send(Command::SystemProxy(!pending && !active));
            }
            proxy_preferences(app, ui, false);
            ui.label("客户端可使用上方代理地址。解密 HTTPS 时需信任本地 CA。");
            if ui.button("安装 CA 证书").clicked() {
                app.certificates.open(CertificatePage::Local);
            }
            close
        });
        if app.port_dialog.is_none()
            && !app.confirm_proxy_auto
            && (modal.inner || modal.should_close())
        {
            app.connection_open = false;
        }
    }
    if let Some(dialog) = &mut app.port_dialog
        && dialog.show(ctx, &app.worker, app.theme.palette(ctx), app.port)
    {
        app.port_dialog = None;
    }
    if let Some(intercept_tls) = app.certificates.show(
        ctx,
        app.theme.palette(ctx),
        app.port,
        app.running,
        app.ready,
    ) {
        app.send(Command::Configure {
            running: None,
            intercept_tls: Some(intercept_tls),
        });
    }
    if app.confirm_proxy_auto {
        let modal = Theme::modal(ctx, egui::Id::new("proxy_auto_confirmation")).show(ctx, |ui| {
            Theme::dialog_width(ui, 400.0);
            let close = dialog_header(ui, "随调试启动启用系统代理", true);
            ui.label("下次启动 recho 或恢复调试时，recho 会将选中的协议指向本机监听端口。暂停、退出或手动恢复时会恢复原设置。");
            let colors = app.theme.palette(ctx);
            dialog_footer(ui, |ui| {
                let enable = ui.add(colors.dialog_action("启用", colors.accent)).clicked();
                let cancel = ui.button("取消").clicked();
                (enable, close || cancel)
            })
        });
        if modal.inner.0 {
            app.set_proxy_preferences(platform::ProxyPreferences {
                auto: true,
                ..app.proxy_preferences
            });
            app.confirm_proxy_auto = false;
        } else if modal.inner.1 || modal.should_close() {
            app.confirm_proxy_auto = false;
        }
    }
    if let Some(plan) = &app.history_delete {
        let modal = Theme::modal(ctx, egui::Id::new("delete_history")).show(ctx, |ui| {
            Theme::dialog_title(ui, "永久删除历史记录");
            let count = plan.count();
            ui.label(match plan.dates.as_slice() {
                [] => format!("永久删除所选的 {count} 条记录及正文？"),
                [date] => format!("永久删除 {date} 的全部 {count} 条记录及正文？"),
                dates => format!(
                    "永久删除所选 {} 天的全部 {count} 条记录及正文？",
                    dates.len()
                ),
            });
            if plan.active > 0 {
                ui.label(format!("其中 {} 条会同时从实时列表移除。", plan.active));
            }
            ui.horizontal(|ui| (ui.button("永久删除").clicked(), ui.button("取消").clicked()))
                .inner
        });
        if modal.inner.0 {
            let plan = app.history_delete.take().unwrap();
            app.confirm_history_delete(plan);
        } else if modal.inner.1 || modal.should_close() {
            app.history_delete = None;
        }
    }
    if let Some((previous, days)) = app.history_retention_confirmation {
        let modal = Theme::modal(ctx, egui::Id::new("shorten_history_retention")).show(ctx, |ui| {
            Theme::dialog_title(ui, "缩短历史保留时间");
            ui.label(format!(
                "保留时间将设为 {days} 天，超过期限的历史记录及正文将永久删除。"
            ));
            ui.horizontal(|ui| {
                (
                    ui.button("确认并保存").clicked(),
                    ui.button("取消").clicked(),
                )
            })
            .inner
        });
        if modal.inner.0 {
            app.history_retention_confirmation = None;
            app.save_history_retention(previous, days);
        } else if modal.inner.1 || modal.should_close() {
            app.history_retention_confirmation = None;
        }
    }
}

fn proxy_preferences(app: &mut Recho, ui: &mut egui::Ui, in_menu: bool) {
    use platform::ProxyProtocol;
    ui.add_enabled_ui(app.ready && !app.proxy_preferences_saving, |ui| {
        let mut protocols = |ui: &mut egui::Ui| {
            for protocol in ProxyProtocol::ALL {
                let mut checked = protocol.enabled(app.proxy_preferences);
                if ui
                    .add_enabled(
                        protocol.supported(),
                        checkbox(&mut checked, protocol.label()),
                    )
                    .on_disabled_hover_text("Windows 系统代理使用 WinINet，不能保证 SOCKS5")
                    .on_hover_text("下次启用系统代理时生效")
                    .changed()
                {
                    app.set_proxy_preferences(protocol.toggled(app.proxy_preferences));
                }
            }
        };
        if in_menu {
            protocols(ui);
        } else {
            ui.horizontal_wrapped(protocols);
        }
        let mut automatic = app.proxy_preferences.auto;
        if ui
            .add(checkbox(&mut automatic, "随调试启动启用系统代理"))
            .changed()
        {
            app.toggle_proxy_auto();
        }
    });
}
