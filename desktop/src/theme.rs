use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ThemeColor {
    #[default]
    Monochrome,
    Green,
    Blue,
    Purple,
    Berry,
    Orange,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Appearance {
    #[default]
    System,
    Dark,
    Light,
}

impl Appearance {
    pub(super) const OPTIONS: [(Self, &str); 3] = [
        (Self::System, "跟随系统"),
        (Self::Dark, "深"),
        (Self::Light, "浅"),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Theme {
    pub(super) color: ThemeColor,
    pub(super) appearance: Appearance,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedTheme {
    Current(Theme),
    Legacy(String),
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) bg: Color32,
    pub(super) side: Color32,
    pub(super) chrome: Color32,
    code: Color32,
    pub(super) line: Color32,
    pub(super) text: Color32,
    pub(super) muted: Color32,
    pub(super) accent: Color32,
    pub(super) selected: Color32,
    pub(super) green: Color32,
    pub(super) red: Color32,
    pub(super) warning: Color32,
    pub(super) key: Color32,
}

pub(super) const CONTROL_HEIGHT: f32 = 32.0;
pub(super) const CONTROL_RADIUS: u8 = 5;
pub(super) const TITLE_BAR_HEIGHT: f32 = if cfg!(windows) { 36.0 } else { 32.0 };

pub(super) fn control_row(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
    let widgets = &mut ui.visuals_mut().widgets;
    for style in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        style.corner_radius = egui::CornerRadius::same(CONTROL_RADIUS);
        style.expansion = 0.0;
    }
}

pub(super) fn checkbox<'a>(
    checked: &'a mut bool,
    label: impl egui::IntoAtoms<'a>,
) -> impl egui::Widget + 'a {
    let checkbox = egui::Checkbox::new(checked, label);
    move |ui: &mut egui::Ui| {
        let original = ui.visuals().widgets.clone();
        let colors = Theme::current_palette(ui.ctx());
        let widgets = &mut ui.visuals_mut().widgets;
        for (state, color) in [
            (&mut widgets.noninteractive, colors.muted),
            (&mut widgets.inactive, colors.muted),
            (&mut widgets.hovered, colors.accent),
            (&mut widgets.active, colors.accent),
        ] {
            state.bg_stroke = egui::Stroke::new(1.0, color);
            state.corner_radius = egui::CornerRadius::same(3);
        }
        let response = ui.add(checkbox);
        ui.visuals_mut().widgets = original;
        response
    }
}

pub(super) fn paint_workbench_tab(
    ui: &mut egui::Ui,
    mut frame: egui::containers::frame::Prepared,
    selected: bool,
    title: &egui::Response,
    close: Option<&egui::Response>,
) {
    let rect = frame.allocate_space(ui).rect;
    let hovered = ui.rect_contains_pointer(rect);
    frame.frame.corner_radius = egui::CornerRadius::same(CONTROL_RADIUS);
    if selected || hovered {
        frame.frame.fill = ui.visuals().selection.bg_fill;
    }
    frame.paint(ui);

    let painter = ui.painter();
    let focus_stroke = ui.visuals().widgets.hovered.bg_stroke;
    if hovered || title.has_focus() {
        painter.rect_stroke(rect, CONTROL_RADIUS, focus_stroke, egui::StrokeKind::Inside);
    } else {
        if !selected {
            let line = Theme::current_palette(ui.ctx()).line;
            painter.rect_stroke(
                rect,
                CONTROL_RADIUS,
                egui::Stroke::new(1.0, line),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(close) = close.filter(|button| button.has_focus()) {
            painter.rect_stroke(
                close.rect,
                CONTROL_RADIUS,
                focus_stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
}

pub(super) fn dialog_header(
    ui: &mut egui::Ui,
    title: impl Into<egui::RichText>,
    enabled: bool,
) -> bool {
    dialog_header_with_help(ui, title, enabled, None)
}

pub(super) fn dialog_header_with_help(
    ui: &mut egui::Ui,
    title: impl Into<egui::RichText>,
    enabled: bool,
    help: Option<&str>,
) -> bool {
    control_row(ui);
    let close = ui
        .horizontal(|ui| {
            Theme::dialog_title(ui, title);
            if let Some(help) = help {
                ui.label(egui::RichText::new("?").weak())
                    .on_hover_text(help);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = ui.add_enabled(
                    enabled,
                    egui::Button::new(egui::RichText::new("×").size(19.0))
                        .frame_when_inactive(false)
                        .min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                );
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "关闭")
                });
                button.on_hover_text("关闭").clicked()
            })
            .inner
        })
        .inner;
    ui.add_space(6.0);
    close
}

pub(super) fn dialog_footer<R>(ui: &mut egui::Ui, actions: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space(6.0);
    ui.separator();
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), CONTROL_HEIGHT),
        egui::Layout::right_to_left(egui::Align::Center),
        actions,
    )
    .inner
}

pub(super) fn dialog_columns<R>(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    sidebar: impl FnOnce(&mut egui::Ui) -> R,
    content: impl FnOnce(&mut egui::Ui, R),
) {
    let colors = Theme::current_palette(ui.ctx());
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.take_available_space();
        let selection = egui::Panel::left(ui.make_persistent_id("dialog_sidebar"))
            .exact_size(132.0)
            .frame(egui::Frame::new().fill(colors.side).inner_margin(8))
            .show(ui, sidebar)
            .inner;
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.take_available_space();
                content(ui, selection);
            });
    });
}

pub(super) struct Dialog {
    id: egui::Id,
    frame: egui::Frame,
}

#[derive(Clone, Copy, Default)]
struct DialogState {
    frame_number: u64,
    bounds: Option<egui::Rect>,
    position: Option<egui::Pos2>,
    size: Option<egui::Vec2>,
    drag_origin: Option<egui::Rect>,
}

const DIALOG_EDGES: [(i8, i8); 8] = [
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];

impl Dialog {
    pub(super) fn show<R>(
        self,
        ctx: &egui::Context,
        content: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::ModalResponse<R> {
        let state_id = self.id.with("dialog_state");
        let frame_number = ctx.cumulative_frame_nr();
        let mut state = ctx
            .data(|data| data.get_temp::<DialogState>(state_id))
            .filter(|state| frame_number.saturating_sub(state.frame_number) <= 1)
            .unwrap_or_default();
        let margins = self.frame.total_margin().sum();
        let viewport = ctx.content_rect();
        let active_drag = [(0, 0)].into_iter().chain(DIALOG_EDGES).find_map(|edge| {
            let response = ctx.read_response(self.id.with(edge))?;
            Some((edge, response.total_drag_delta()?))
        });
        if let Some(((x, y), delta)) = active_drag
            && let Some(bounds) = state.bounds
        {
            let origin = *state.drag_origin.get_or_insert(bounds);
            if (x, y) == (0, 0) {
                state.position = Some(origin.min + delta);
            } else {
                let minimum = egui::vec2(240.0, 112.0).min(origin.size());
                let mut next = origin;
                if x < 0 {
                    next.min.x = (origin.min.x + delta.x)
                        .max(viewport.left())
                        .min(origin.right() - minimum.x);
                } else if x > 0 {
                    next.max.x = (origin.max.x + delta.x)
                        .min(viewport.right())
                        .max(origin.left() + minimum.x);
                }
                if y < 0 {
                    next.min.y = (origin.min.y + delta.y)
                        .max(viewport.top())
                        .min(origin.bottom() - minimum.y);
                } else if y > 0 {
                    next.max.y = (origin.max.y + delta.y)
                        .min(viewport.bottom())
                        .max(origin.top() + minimum.y);
                }
                state.position = Some(next.min);
                state.size = Some(next.size() - margins);
            }
        } else {
            state.drag_origin = None;
        }
        state.frame_number = frame_number;
        state.size = state
            .size
            .map(|size| size.min(viewport.size() - margins).max(egui::Vec2::ZERO));
        ctx.data_mut(|data| data.insert_temp(state_id, state));

        let mut area = egui::Modal::default_area(self.id).movable(false);
        if let Some(position) = state.position {
            area = egui::Area::new(self.id)
                .kind(egui::UiKind::Modal)
                .sense(egui::Sense::hover())
                .order(egui::Order::Foreground)
                .current_pos(position)
                .movable(false);
        }
        let reply = egui::Modal::new(self.id)
            .area(area)
            .frame(self.frame)
            .show(ctx, |ui| {
                if let Some(size) = state.size {
                    ui.set_width(size.x);
                    ui.set_height(size.y);
                }
                if let Some(bounds) = state.bounds {
                    let width = state.size.map_or(bounds.width() - margins.x, |size| size.x);
                    let fill_margin = self.frame.inner_margin;
                    let title = egui::Rect::from_min_size(
                        ui.min_rect().min - fill_margin.left_top(),
                        egui::vec2(width + fill_margin.sum().x, TITLE_BAR_HEIGHT),
                    );
                    ui.interact(title, self.id.with((0_i8, 0_i8)), egui::Sense::drag());
                }
                let header = ui.painter().add(egui::Shape::Noop);
                let result = content(ui);
                let fill = self.frame.fill_rect(ui.min_rect());
                let header_rect = fill.with_max_y(fill.top() + TITLE_BAR_HEIGHT);
                let colors = Theme::current_palette(ctx);
                let radius = egui::CornerRadius {
                    sw: 0,
                    se: 0,
                    ..self.frame.corner_radius
                };
                ui.painter().set(
                    header,
                    egui::Shape::Vec(vec![
                        egui::Shape::rect_filled(header_rect, radius, colors.chrome),
                        egui::Shape::line_segment(
                            [header_rect.left_bottom(), header_rect.right_bottom()],
                            egui::Stroke::new(1.0, colors.line),
                        ),
                    ]),
                );
                let bounds = self.frame.outer_rect(ui.min_rect());
                let corner = bounds.right_bottom() - egui::vec2(5.0, 5.0);
                ui.painter().line_segment(
                    [corner - egui::vec2(6.0, 0.0), corner - egui::vec2(0.0, 6.0)],
                    ui.visuals().window_stroke,
                );
                let extent = |edge: i8, min: f32, max: f32| match edge {
                    -1 => (min - 3.0, min + 7.0),
                    1 => (max - 7.0, max + 3.0),
                    _ => (min + 7.0, max - 7.0),
                };
                for (x, y) in DIALOG_EDGES {
                    let (left, right) = extent(x, bounds.left(), bounds.right());
                    let (top, mut bottom) = extent(y, bounds.top(), bounds.bottom());
                    if x == 0 && y == -1 {
                        bottom = bounds.top() + 3.0;
                    }
                    let hit =
                        egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
                    let cursor = match (x, y) {
                        (0, _) => egui::CursorIcon::ResizeVertical,
                        (_, 0) => egui::CursorIcon::ResizeHorizontal,
                        _ if x == y => egui::CursorIcon::ResizeNwSe,
                        _ => egui::CursorIcon::ResizeNeSw,
                    };
                    ui.interact(hit, self.id.with((x, y)), egui::Sense::drag())
                        .on_hover_and_drag_cursor(cursor);
                }
                result
            });
        state.bounds = Some(reply.response.rect);
        ctx.data_mut(|data| data.insert_temp(state_id, state));
        reply
    }
}

impl Palette {
    pub(super) fn dialog_action(self, label: &str, fill: Color32) -> egui::Button<'_> {
        egui::Button::new(egui::RichText::new(label).color(self.bg))
            .fill(fill)
            .min_size(egui::vec2(66.0, CONTROL_HEIGHT))
    }

    pub(super) fn input_frame(self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.bg)
            .stroke(egui::Stroke::new(1.0, self.line))
            .corner_radius(CONTROL_RADIUS)
    }

    pub(super) fn input_stroke(self, response: &egui::Response) -> egui::Stroke {
        egui::Stroke::new(
            1.0,
            if response.hovered() || response.has_focus() {
                self.accent
            } else {
                self.line
            },
        )
    }
}

pub(super) fn input_text<'a>(
    value: &'a mut String,
    label: &'static str,
    width: f32,
) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(value)
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 0)))
        .vertical_align(egui::Align::Center)
        .hint_text(label)
        .min_size(egui::vec2(width, CONTROL_HEIGHT - 2.0))
        .desired_width(width)
}

fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

impl ThemeColor {
    pub(super) const OPTIONS: [(Self, &str); 6] = [
        (Self::Monochrome, "黑白"),
        (Self::Green, "绿"),
        (Self::Blue, "蓝"),
        (Self::Purple, "紫色"),
        (Self::Berry, "莓红"),
        (Self::Orange, "橙"),
    ];

    fn palette(self, appearance: egui::Theme) -> Palette {
        match (self, appearance) {
            (Self::Monochrome, egui::Theme::Dark) => Palette {
                bg: rgb(0x121212),
                side: rgb(0x191919),
                chrome: rgb(0x212121),
                code: rgb(0x1c1c1c),
                line: rgb(0x383838),
                text: rgb(0xe8e8e8),
                muted: rgb(0xb5b5b5),
                accent: rgb(0xf9f9f9),
                selected: rgb(0x323232),
                green: rgb(0x98d8ae),
                red: rgb(0xff9498),
                warning: rgb(0xeac681),
                key: rgb(0xadcbf5),
            },
            (Self::Monochrome, egui::Theme::Light) => Palette {
                bg: rgb(0xfcfcfc),
                side: rgb(0xf4f4f4),
                chrome: rgb(0xeeeeee),
                code: rgb(0xf7f7f7),
                line: rgb(0xd5d5d5),
                text: rgb(0x262626),
                muted: rgb(0x575757),
                accent: rgb(0x121212),
                selected: rgb(0xe2e2e2),
                green: rgb(0x216648),
                red: rgb(0xa52c37),
                warning: rgb(0x795100),
                key: rgb(0x31578b),
            },
            (Self::Purple, egui::Theme::Dark) => Palette {
                bg: rgb(0x191620),
                side: rgb(0x211c2a),
                chrome: rgb(0x261f31),
                code: rgb(0x241d2e),
                line: rgb(0x3f354f),
                text: rgb(0xf1edf8),
                muted: rgb(0xbfb4cf),
                accent: rgb(0xc7b4f2),
                selected: rgb(0x392c53),
                green: rgb(0x98d8ae),
                red: rgb(0xff9498),
                warning: rgb(0xeac681),
                key: rgb(0xadcbf5),
            },
            (Self::Purple, egui::Theme::Light) => Palette {
                bg: rgb(0xfbfafe),
                side: rgb(0xf5f2fa),
                chrome: rgb(0xeeecf7),
                code: rgb(0xf3f0f9),
                line: rgb(0xdad2e7),
                text: rgb(0x2a2237),
                muted: rgb(0x5f546d),
                accent: rgb(0x6542a4),
                selected: rgb(0xe7ddf5),
                green: rgb(0x216648),
                red: rgb(0xa52c37),
                warning: rgb(0x795100),
                key: rgb(0x31578b),
            },
            (Self::Berry, egui::Theme::Dark) => Palette {
                bg: rgb(0x1d1518),
                side: rgb(0x251a1f),
                chrome: rgb(0x2b1e24),
                code: rgb(0x291d22),
                line: rgb(0x4b343f),
                text: rgb(0xf8edf0),
                muted: rgb(0xcbb6be),
                accent: rgb(0xe8a4ba),
                selected: rgb(0x452b36),
                green: rgb(0x98d8ae),
                red: rgb(0xff9498),
                warning: rgb(0xeac681),
                key: rgb(0xadcbf5),
            },
            (Self::Berry, egui::Theme::Light) => Palette {
                bg: rgb(0xfdf9fa),
                side: rgb(0xf8f0f3),
                chrome: rgb(0xf2e8ec),
                code: rgb(0xf8eef1),
                line: rgb(0xe1cfd6),
                text: rgb(0x33232b),
                muted: rgb(0x685560),
                accent: rgb(0x8a3558),
                selected: rgb(0xf0dbe4),
                green: rgb(0x216648),
                red: rgb(0xa52c37),
                warning: rgb(0x795100),
                key: rgb(0x31578b),
            },
            (Self::Orange, egui::Theme::Dark) => Palette {
                bg: rgb(0x1e1c1a),
                side: rgb(0x221f1d),
                chrome: rgb(0x26221f),
                code: rgb(0x29241f),
                line: rgb(0x413933),
                text: rgb(0xf3eae0),
                muted: rgb(0xbdb0a3),
                accent: rgb(0xffab79),
                selected: rgb(0x3d2c23),
                green: rgb(0x93d3aa),
                red: rgb(0xff9ea2),
                warning: rgb(0xe2c27d),
                key: rgb(0xaac6f0),
            },
            (Self::Orange, egui::Theme::Light) => Palette {
                bg: rgb(0xfffdfa),
                side: rgb(0xfaf6f0),
                chrome: rgb(0xf7f2eb),
                code: rgb(0xf9f4ee),
                line: rgb(0xded4c8),
                text: rgb(0x2a231d),
                muted: rgb(0x675b50),
                accent: rgb(0x9b4317),
                selected: rgb(0xf4e1d1),
                green: rgb(0x216344),
                red: rgb(0xa32f3e),
                warning: rgb(0x855500),
                key: rgb(0x31588a),
            },
            (Self::Blue, egui::Theme::Dark) => Palette {
                bg: rgb(0x141f30),
                side: rgb(0x192739),
                chrome: rgb(0x182435),
                code: rgb(0x1c2b40),
                line: rgb(0x31445c),
                text: rgb(0xecf4ff),
                muted: rgb(0xa9bfd6),
                accent: rgb(0xa0cdff),
                selected: rgb(0x213c58),
                green: rgb(0x8bd5b4),
                red: rgb(0xff9fb1),
                warning: rgb(0xefc77e),
                key: rgb(0xafcaff),
            },
            (Self::Blue, egui::Theme::Light) => Palette {
                bg: rgb(0xfcfdff),
                side: rgb(0xf7faff),
                chrome: rgb(0xf0f5fa),
                code: rgb(0xf2f6fb),
                line: rgb(0xd1deea),
                text: rgb(0x152d48),
                muted: rgb(0x4d637b),
                accent: rgb(0x1b5295),
                selected: rgb(0xdceaf9),
                green: rgb(0x1c6749),
                red: rgb(0xa4314d),
                warning: rgb(0x7d510b),
                key: rgb(0x305a9a),
            },
            (Self::Green, egui::Theme::Dark) => Palette {
                bg: rgb(0x14221b),
                side: rgb(0x1b2a23),
                chrome: rgb(0x1b2a22),
                code: rgb(0x1a2b23),
                line: rgb(0x354c3e),
                text: rgb(0xebf5ed),
                muted: rgb(0xa8c3b2),
                accent: rgb(0xa6e0b6),
                selected: rgb(0x284536),
                green: rgb(0x9bdab3),
                red: rgb(0xffa4ad),
                warning: rgb(0xecc681),
                key: rgb(0xadc9ef),
            },
            (Self::Green, egui::Theme::Light) => Palette {
                bg: rgb(0xfbfdf9),
                side: rgb(0xf2f7f1),
                chrome: rgb(0xedf4ed),
                code: rgb(0xf5f9f3),
                line: rgb(0xceddce),
                text: rgb(0x1d362b),
                muted: rgb(0x4e6659),
                accent: rgb(0x22634c),
                selected: rgb(0xdcece0),
                green: rgb(0x21654a),
                red: rgb(0xa13043),
                warning: rgb(0x7e5108),
                key: rgb(0x325a85),
            },
        }
    }
}

impl Theme {
    pub(super) fn palette(self, ctx: &egui::Context) -> Palette {
        self.color.palette(ctx.theme())
    }

    pub(super) fn current_palette(ctx: &egui::Context) -> Palette {
        let color: ThemeColor = ctx
            .data(|data| data.get_temp(egui::Id::new("recho-theme-color")))
            .unwrap_or_default();
        color.palette(ctx.theme())
    }

    pub(super) fn modal(ctx: &egui::Context, id: egui::Id) -> Dialog {
        let mut frame = egui::Frame::window(&ctx.global_style());
        frame.inner_margin.top = 0;
        Dialog { id, frame }
    }

    pub(super) fn dialog_width(ui: &mut egui::Ui, initial: f32) -> f32 {
        let width = Self::dialog_size(ui).map_or(initial, |size| size.x);
        ui.set_width(width);
        width
    }

    pub(super) fn dialog_title(ui: &mut egui::Ui, title: impl Into<egui::RichText>) {
        ui.allocate_ui_with_layout(
            egui::vec2(0.0, TITLE_BAR_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(TITLE_BAR_HEIGHT);
                ui.add(
                    egui::Label::new(title.into().heading())
                        .extend()
                        .selectable(false),
                );
            },
        );
    }

    pub(super) fn dialog_height(ui: &egui::Ui, initial: f32, footer_space: f32) -> f32 {
        Self::dialog_size(ui).map_or(initial, |_| {
            (ui.available_height() - footer_space).max(48.0)
        })
    }

    pub(super) fn dialog_min_width(ui: &mut egui::Ui, initial: f32) {
        if let Some(size) = Self::dialog_size(ui) {
            ui.set_width(size.x);
        } else {
            ui.set_min_width(initial);
        }
    }

    fn dialog_size(ui: &egui::Ui) -> Option<egui::Vec2> {
        ui.ctx()
            .data(|data| data.get_temp::<DialogState>(ui.layer_id().id.with("dialog_state")))?
            .size
    }

    pub(super) fn compact_window<'a, R>(
        ctx: &egui::Context,
        title: impl egui::IntoAtoms<'a>,
        configure: impl FnOnce(egui::Window<'a>) -> egui::Window<'a>,
        content: impl FnOnce(&mut egui::Ui) -> R,
    ) {
        let style = ctx.global_style();
        let chrome = Self::current_palette(ctx).chrome;
        let heading = egui::TextStyle::Heading.resolve(&style);
        let font_height = ctx.fonts_mut(|fonts| fonts.row_height(&heading));
        let padding = (TITLE_BAR_HEIGHT - font_height).round().max(0.0) as i8;
        let mut title_frame = egui::Frame::window(&style)
            .fill(chrome)
            .stroke(egui::Stroke::NONE)
            .inner_margin(egui::Margin::symmetric(12, padding / 2));
        title_frame.inner_margin.bottom = padding - title_frame.inner_margin.top;
        let window = egui::Window::new(title)
            .drag_area(egui::WindowDrag::TitleBar)
            .title_frame(title_frame);
        // egui uses the open-widget fill for the focused window's title bar.
        ctx.global_style_mut(|style| style.visuals.widgets.open.weak_bg_fill = chrome);
        configure(window).show(ctx, |ui| {
            ui.set_style(style.clone());
            content(ui)
        });
        ctx.set_global_style(style);
    }

    pub(super) fn apply(self, ctx: &egui::Context) {
        ctx.set_theme(match self.appearance {
            Appearance::System => egui::ThemePreference::System,
            Appearance::Dark => egui::ThemePreference::Dark,
            Appearance::Light => egui::ThemePreference::Light,
        });
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("recho-theme-color"), self.color));
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let p = self.color.palette(theme);
            ctx.style_mut_of(theme, |style| {
                style.animation_time = 0.0;
                style.spacing.item_spacing = egui::vec2(6.0, 4.0);
                style.spacing.button_padding = egui::vec2(7.0, 4.0);
                style.spacing.window_margin = egui::Margin::same(18);
                let visuals = &mut style.visuals;
                visuals.panel_fill = p.bg;
                visuals.window_fill = p.bg;
                visuals.window_corner_radius = egui::CornerRadius::same(10);
                visuals.extreme_bg_color = p.bg;
                visuals.faint_bg_color = p.side;
                visuals.code_bg_color = p.code;
                visuals.window_stroke = egui::Stroke::new(1.0, p.line);
                visuals.selection.bg_fill = p.selected;
                visuals.selection.stroke.color = p.accent;
                visuals.text_cursor.stroke.color = p.accent;
                visuals.override_text_color = Some(p.text);
                visuals.weak_text_color = Some(p.muted);
                visuals.hyperlink_color = p.accent;
                visuals.warn_fg_color = p.warning;
                visuals.error_fg_color = p.red;
                let widgets = &mut visuals.widgets;
                for (visual, fill, stroke) in [
                    (&mut widgets.noninteractive, p.side, p.line),
                    (&mut widgets.inactive, p.chrome, p.line),
                    (&mut widgets.hovered, p.selected, p.accent),
                    (&mut widgets.active, p.selected, p.accent),
                    (&mut widgets.open, p.selected, p.accent),
                ] {
                    visual.bg_fill = fill;
                    visual.weak_bg_fill = fill;
                    visual.bg_stroke.color = stroke;
                    visual.fg_stroke.color = p.text;
                }
            });
        }
        ctx.request_repaint();
    }

    pub(super) fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice(&bytes)
                .map_err(|error| format!("主题设置读取失败：{error}"))?
            {
                SavedTheme::Current(theme) => Ok(theme),
                SavedTheme::Legacy(name) => {
                    use Appearance::{Dark, Light};
                    use ThemeColor::{Blue, Green, Orange};
                    let (color, appearance) = match name.as_str() {
                        "green-dark" => (Green, Dark),
                        "green-light" => (Green, Light),
                        "blue-dark" => (Blue, Dark),
                        "blue-light" => (Blue, Light),
                        "orange-dark" => (Orange, Dark),
                        "orange-light" => (Orange, Light),
                        _ => return Err(format!("主题设置读取失败：未知主题 {name}")),
                    };
                    Ok(Self { color, appearance })
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("主题设置读取失败：{error}")),
        }
    }

    pub(super) fn save(self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self).map_err(|error| error.to_string())?;
        recho_core::native::write_local_file(path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbench_tab_hover_highlights_the_whole_tab() {
        let ctx = egui::Context::default();
        let theme = Theme {
            color: ThemeColor::Purple,
            appearance: Appearance::Light,
        };
        theme.apply(&ctx);
        let render = |pointer: Option<egui::Pos2>| {
            let mut title_rect = egui::Rect::NOTHING;
            let mut close_rect = egui::Rect::NOTHING;
            let output = ctx.run_ui(
                egui::RawInput {
                    events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| {
                        let mut frame = egui::Frame::new().begin(ui);
                        let title = frame.content_ui.button("Tab");
                        let close = frame.content_ui.button("×");
                        title_rect = title.rect;
                        close_rect = close.rect;
                        paint_workbench_tab(ui, frame, false, &title, Some(&close));
                    });
                },
            );
            (output, title_rect, close_rect)
        };
        let (idle, title, close) = render(None);
        let fill = theme.palette(&ctx).selected;
        let has_hover_fill = |mut output: egui::FullOutput| {
            output.textures_delta.clear();
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == fill
                    && rect.rect.contains(title.center()) && rect.rect.contains(close.center()))
            })
        };
        assert!(!has_hover_fill(idle));
        let gap = egui::pos2((title.right() + close.left()) * 0.5, title.center().y);
        for pointer in [title.center(), gap, close.center()] {
            assert!(has_hover_fill(render(Some(pointer)).0), "{pointer:?}");
        }
    }

    #[test]
    fn missing_and_legacy_preferences_load_and_round_trip() {
        use Appearance::{Dark, Light, System};
        use ThemeColor::{Blue, Green, Monochrome, Orange};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-theme.json");
        let default = Theme {
            color: Monochrome,
            appearance: System,
        };
        assert_eq!(Theme::load(&path).unwrap(), default);

        for (legacy, color, appearance) in [
            ("green-dark", Green, Dark),
            ("green-light", Green, Light),
            ("blue-dark", Blue, Dark),
            ("blue-light", Blue, Light),
            ("orange-dark", Orange, Dark),
            ("orange-light", Orange, Light),
        ] {
            let expected = Theme { color, appearance };
            std::fs::write(&path, serde_json::to_vec(legacy).unwrap()).unwrap();
            assert_eq!(Theme::load(&path).unwrap(), expected);
            expected.save(&path).unwrap();
            assert_eq!(Theme::load(&path).unwrap(), expected);
        }

        for (color, _) in ThemeColor::OPTIONS {
            for (appearance, _) in Appearance::OPTIONS {
                let expected = Theme { color, appearance };
                expected.save(&path).unwrap();
                assert_eq!(Theme::load(&path).unwrap(), expected);
            }
        }
    }

    #[test]
    fn modal_moves_resizes_and_reopens_at_its_initial_size() {
        let ctx = egui::Context::default();
        let theme = Theme {
            color: ThemeColor::Orange,
            appearance: Appearance::Light,
        };
        theme.apply(&ctx);
        let chrome = theme.palette(&ctx).chrome;
        let mut bounds = egui::Rect::NOTHING;
        let cursor = std::cell::Cell::new(egui::CursorIcon::Default);
        let closed = std::cell::Cell::new(false);
        let header_visible = std::cell::Cell::new(false);
        let mut render = |events, open| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    if open {
                        bounds = Theme::modal(&ctx, egui::Id::new("modal_test"))
                            .show(&ctx, |ui| {
                                Theme::dialog_width(ui, 330.0);
                                closed.set(dialog_header(ui, "Title", true));
                                let height = Theme::dialog_height(ui, 150.0, 0.0);
                                ui.allocate_space(egui::vec2(0.0, height));
                            })
                            .response
                            .rect;
                    }
                },
            );
            output.textures_delta.clear();
            cursor.set(output.platform_output.cursor_icon);
            header_visible.set(output.shapes.iter().any(|shape| {
                let egui::Shape::Vec(shapes) = &shape.shape else {
                    return false;
                };
                matches!(shapes.first(), Some(egui::Shape::Rect(rect)) if rect.fill == chrome && rect.rect.height() == TITLE_BAR_HEIGHT)
            }));
            bounds
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![], true);
        render(vec![], true);
        let initial = render(vec![], true);
        assert!(header_visible.get());
        assert_eq!(initial.center(), egui::pos2(500.0, 350.0));

        let title = initial.min + egui::vec2(24.0, 30.0);
        render(
            vec![egui::Event::PointerMoved(title), button(title, true)],
            true,
        );
        assert_eq!(cursor.get(), egui::CursorIcon::Default);
        let drop = title + egui::vec2(35.0, 20.0);
        let moved = render(vec![egui::Event::PointerMoved(drop)], true);
        assert_eq!(moved, initial.translate(drop - title));
        render(vec![button(drop, false)], true);

        let corner = moved.right_bottom() - egui::vec2(3.0, 3.0);
        render(
            vec![egui::Event::PointerMoved(corner), button(corner, true)],
            true,
        );
        let grown_corner = corner + egui::vec2(70.0, 50.0);
        let grown = render(vec![egui::Event::PointerMoved(grown_corner)], true);
        assert_eq!(grown.min, moved.min);
        assert_eq!(grown.size(), moved.size() + (grown_corner - corner));
        render(vec![button(grown_corner, false)], true);

        let left = egui::pos2(grown.left() + 2.0, grown.center().y);
        render(
            vec![egui::Event::PointerMoved(left), button(left, true)],
            true,
        );
        let inset = left + egui::vec2(40.0, 0.0);
        let shrunk = render(vec![egui::Event::PointerMoved(inset)], true);
        assert_eq!(shrunk.max, grown.max);
        assert_eq!(shrunk.min, grown.min + (inset - left));
        render(vec![button(inset, false)], true);

        render(vec![], false);
        render(vec![], true);
        render(vec![], true);
        assert_eq!(render(vec![], true), initial);

        let close = initial.right_top() + egui::vec2(-34.0, 18.0);
        render(
            vec![egui::Event::PointerMoved(close), button(close, true)],
            true,
        );
        assert_eq!(cursor.get(), egui::CursorIcon::Default);
        render(vec![button(close, false)], true);
        assert!(closed.get());
    }

    #[test]
    fn compact_window_uses_the_same_title_chrome() {
        let ctx = egui::Context::default();
        let theme = Theme {
            color: ThemeColor::Orange,
            appearance: Appearance::Light,
        };
        theme.apply(&ctx);
        let colors = theme.palette(&ctx);
        let render = || {
            ctx.run_ui(egui::RawInput::default(), |_| {
                Theme::compact_window(
                    &ctx,
                    "Title",
                    |window| window,
                    |ui| {
                        assert_eq!(ui.visuals().widgets.open.weak_bg_fill, colors.selected);
                        ui.label("Body");
                    },
                );
            })
        };
        render().textures_delta.clear();
        let mut output = render();
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == colors.chrome && (rect.rect.height() - TITLE_BAR_HEIGHT).abs() <= 0.5)
        }));
        assert_eq!(
            ctx.global_style().visuals.widgets.open.weak_bg_fill,
            colors.selected
        );
    }

    #[test]
    fn current_palette_tracks_system_only_in_system_mode() {
        use egui::Theme::{Dark, Light};

        let ctx = egui::Context::default();
        let mut theme = Theme::default();
        for (color, _) in ThemeColor::OPTIONS {
            theme.color = color;
            for (appearance, fixed) in [
                (Appearance::System, None),
                (Appearance::Dark, Some(Dark)),
                (Appearance::Light, Some(Light)),
            ] {
                theme.appearance = appearance;
                theme.apply(&ctx);
                for system_theme in [Light, Dark, Light] {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            system_theme: Some(system_theme),
                            ..Default::default()
                        },
                        |ui| {
                            let expected = color.palette(fixed.unwrap_or(system_theme));
                            assert_eq!(ui.visuals().panel_fill, expected.bg);
                            assert_eq!(ui.visuals().code_bg_color, expected.code);
                            assert_eq!(theme.palette(&ctx).accent, expected.accent);
                            assert_eq!(Theme::current_palette(&ctx).accent, expected.accent);
                        },
                    );
                    output.textures_delta.clear();
                }
            }
        }
    }

    #[test]
    fn checkboxes_paint_an_outline_in_all_enabled_states() {
        let ctx = egui::Context::default();
        Theme::default().apply(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (enabled, mut checked) in [(true, false), (true, true), (false, false)] {
                ui.add_enabled(enabled, checkbox(&mut checked, "选项"));
            }
            assert!(ui.visuals().widgets.inactive.bg_stroke.is_empty());
        });
        output.textures_delta.clear();
        assert_eq!(
            output.shapes.iter().filter(|clipped| matches!(&clipped.shape,
                egui::Shape::Rect(rect) if rect.stroke.width == 1.0 && rect.rect.width() == rect.rect.height()
            )).count(),
            3
        );
    }
}
