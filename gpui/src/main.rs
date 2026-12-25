#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod inspector;
mod traffic;

use gpui_kit::{
    component::{
        Sizable,
        button::Button,
        input::{Input, InputEvent, InputState},
        resizable::{h_resizable, resizable_panel},
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use inspector::Inspector;
use recho_core::native::{DesktopEngine, Phase, Row};
use std::{borrow::Cow, sync::Arc, time::Duration};
use traffic::Traffic;

const CODE: &str = if cfg!(windows) { "Consolas" } else { "Menlo" };

// Monochrome tokens from desktop/src/webview/shell.css.
#[derive(Clone, Copy)]
struct Colors {
    surface: Hsla,
    text: Hsla,
    side: Hsla,
    chrome: Hsla,
    line: Hsla,
    muted: Hsla,
    focus: Hsla,
    selected: Hsla,
    key: Hsla,
    ok: Hsla,
    bad: Hsla,
}
impl Colors {
    fn new(window: &Window) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let color = |a, b| Hsla::from(rgb(if dark { b } else { a }));
        Self {
            surface: color(0xfcfcfc, 0x121212),
            text: color(0x262626, 0xe8e8e8),
            side: color(0xf4f4f4, 0x191919),
            chrome: color(0xeeeeee, 0x212121),
            line: color(0xd5d5d5, 0x383838),
            muted: color(0x575757, 0xb5b5b5),
            focus: color(0x121212, 0xf9f9f9),
            selected: color(0xe2e2e2, 0x323232),
            key: color(0x31578b, 0xadcbf5),
            ok: color(0x216648, 0x98d8ae),
            bad: color(0xa52c37, 0xff9498),
        }
    }
}

fn column() -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
}
fn strip(c: Colors) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .h(px(42.))
        .border_b_1()
        .border_color(c.line)
}
fn tab(label: &'static str, active: bool, c: Colors) -> Stateful<Div> {
    div()
        .id(label)
        .h_full()
        .flex()
        .items_center()
        .px(px(8.))
        .cursor_pointer()
        .focusable()
        .border_b_2()
        .border_color(if active {
            c.focus
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if active { c.text } else { c.muted })
        .when(active, |el| el.font_weight(FontWeight::SEMIBOLD))
        .hover(move |s| s.bg(c.chrome))
        .focus_visible(move |s| s.bg(c.selected))
        .child(label)
}

struct Workbench {
    engine: Arc<DesktopEngine>,
    port: u16,
    data: Traffic,
    search: Entity<InputState>,
    detail: Entity<Inspector>,
    selected: Option<usize>,
    phase: Phase,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    error: Option<String>,
    pending: bool,
    read: Option<Task<()>>,
}

impl Workbench {
    fn new(
        engine: Arc<DesktopEngine>,
        port: u16,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("筛选网址、方法或状态码"));
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.data.query = input.read(cx).value().to_string();
                this.refresh(cx);
            }
        })
        .detach();
        let mut view = Self {
            engine: engine.clone(),
            port,
            data: Traffic::default(),
            search,
            detail: cx.new(|_| Inspector::default()),
            selected: None,
            phase: Phase::Response,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            error: None,
            pending: false,
            read: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        tokio::spawn(async move {
            while !tx.is_closed() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let batch = engine.capture_batch(&group, false);
                if !matches!(batch, Ok(None)) && tx.send(batch).await.is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |view, cx| {
            while let Some(batch) = rx.recv().await {
                if view
                    .update(cx, |this, cx| {
                        match batch {
                            Ok(Some(batch)) => {
                                let changed = batch.replace
                                    || batch
                                        .rows
                                        .values()
                                        .any(|r| r.live_id.map(|n| n as usize) == this.selected);
                                this.data.apply(batch);
                                if this.data.live {
                                    this.data.refilter();
                                    if changed
                                        || !this
                                            .selected
                                            .is_some_and(|id| this.data.visible.contains(&id))
                                    {
                                        let key = this
                                            .selected
                                            .filter(|id| this.data.visible.contains(id))
                                            .or(this.data.visible.first().copied());
                                        this.select(key, cx);
                                    }
                                }
                            }
                            Err(e) => this.error = Some(e),
                            _ => {}
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        view.refresh(cx);
        view
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.data.refilter();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.select(self.data.visible.first().copied(), cx);
    }

    fn select(&mut self, key: Option<usize>, cx: &mut Context<Self>) {
        self.selected = key;
        self.read = None;
        cx.notify();
        let Some(key) = key else {
            self.detail.update(cx, |d, cx| {
                *d = Inspector::default();
                cx.notify();
            });
            return;
        };
        let phase = self.phase;
        let row = self.data.row(key);
        self.detail.update(cx, |d, cx| {
            d.response = phase == Phase::Response;
            d.url = row.url.clone();
            if self.data.live {
                d.load(String::new(), vec![], "正在读取…".into());
            } else {
                let (headers, bytes) = traffic::sample_detail(&row, phase);
                d.load(headers, bytes, String::new());
            }
            cx.notify();
        });
        if self.data.live {
            let engine = self.engine.clone();
            let id = row.id.clone();
            let task = tokio::task::spawn_blocking(move || engine.detail(&id, phase));
            self.read = Some(cx.spawn(async move |view, cx| {
                let result = task.await.map_err(|e| e.to_string()).and_then(|r| r);
                let _ = view.update(cx, |this, cx| {
                    this.detail.update(cx, |d, cx| {
                        match result {
                            Ok(v) => d.load(v.headers, v.bytes, v.notice.unwrap_or_default()),
                            Err(e) => d.load(String::new(), vec![], e),
                        }
                        cx.notify();
                    })
                });
            }));
        }
    }

    fn send_test(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.error = None;
        let task = tokio::spawn(traffic::local_request(self.port));
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = view.update(cx, |this, cx| {
                this.pending = false;
                this.error = result.err();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list_row(&self, index: usize, c: Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = self.data.visible[index];
        let row = self.data.row(key);
        let selected = self.selected == Some(key);
        div()
            .id(("capture", key))
            .flex()
            .items_center()
            .h(px(26.))
            .w_full()
            .bg(if selected {
                c.selected
            } else if index % 2 == 1 {
                c.side
            } else {
                c.surface
            })
            .border_b_1()
            .border_color(c.line)
            .hover(move |s| {
                s.bg(if selected { c.selected } else { c.chrome })
                    .border_color(c.focus)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.select(Some(key), cx);
            }))
            .children(cells(Some(&row), c))
    }

    fn keyboard(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.data.visible.len().checked_sub(1) else {
            return;
        };
        let index = self
            .data
            .visible
            .binary_search(&self.selected.unwrap_or(0))
            .unwrap_or(0);
        let next = match event.keystroke.key.as_str() {
            "up" => index.saturating_sub(1),
            "down" => (index + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        self.select(Some(self.data.visible[next]), cx);
    }
}

fn cells(row: Option<&Row>, c: Colors) -> [Div; 6] {
    let cell = |width: f32| {
        div()
            .px(px(7.))
            .truncate()
            .min_w_0()
            .when(width > 0., |el| el.flex_none().w(px(width)))
            .when(width == 0., |el| el.flex_1())
    };
    let Some(r) = row else {
        return [
            cell(64.).child("序号"),
            cell(74.).child("方法"),
            cell(56.).child("状态"),
            cell(160.).child("主机"),
            cell(0.).child("路径"),
            cell(78.).child("耗时"),
        ];
    };
    let path = r
        .url
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or(&r.url);
    let status = if r.status > 0 {
        r.status.to_string()
    } else if r.pending {
        "…".into()
    } else {
        "失败".into()
    };
    [
        cell(64.)
            .text_color(c.muted)
            .child(r.live_id.unwrap_or_default().to_string()),
        cell(74.).child(r.method.clone()),
        cell(56.)
            .text_color(if r.status >= 400 || r.error.is_some() {
                c.bad
            } else if r.status / 100 == 2 {
                c.ok
            } else {
                c.muted
            })
            .child(status),
        cell(160.).child(r.host.clone()),
        cell(0.).child(path.to_owned()),
        cell(78.)
            .text_color(c.muted)
            .child(format!("{} ms", r.duration_ms)),
    ]
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);
        let live = self.data.live;
        let len = self.data.visible.len();
        let toolbar = strip(c)
            .children(
                [(false, "示例流量"), (true, "实时抓包")].map(|(mode, label)| {
                    tab(label, live == mode, c).on_click(cx.listener(move |this, _, window, cx| {
                        if this.data.live == mode {
                            return;
                        }
                        this.data.live = mode;
                        this.data.filter.status = 0;
                        this.data.query.clear();
                        this.search.update(cx, |v, cx| v.set_value("", window, cx));
                        this.refresh(cx);
                    }))
                }),
            )
            .child(div().flex_1())
            .when(live, |el| {
                el.child(
                    Button::new("send")
                        .small()
                        .label(if self.pending {
                            "发送中…"
                        } else {
                            "发送本机请求"
                        })
                        .on_click(cx.listener(Self::send_test)),
                )
            })
            .child(
                div()
                    .w(px(244.))
                    .child(Input::new(&self.search).small().cleanable(true)),
            )
            .children(
                [(0, "全部"), (2, "2xx"), (3, "3xx"), (4, "4xx"), (5, "5xx")].map(
                    |(code, label)| {
                        tab(label, self.data.filter.status == code, c).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.data.filter.status = code;
                                this.refresh(cx);
                            },
                        ))
                    },
                ),
            );
        let table = column()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(28.))
                    .border_b_1()
                    .border_color(c.line)
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(cells(None, c)),
            )
            .child(
                div()
                    .id("grid")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::keyboard))
                    .when(len == 0, |el| {
                        el.child(
                            column()
                                .items_center()
                                .justify_center()
                                .text_color(c.muted)
                                .child(if live && self.data.rows.is_empty() {
                                    "点击「发送本机请求」试抓一条 HTTP 请求"
                                } else {
                                    "没有匹配的请求"
                                }),
                        )
                    })
                    .when(len > 0, |el| {
                        el.child(
                            uniform_list(
                                "traffic",
                                len,
                                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                    range.map(|i| this.list_row(i, c, cx)).collect()
                                }),
                            )
                            .track_scroll(&self.scroll)
                            .size_full(),
                        )
                        .vertical_scrollbar(&self.scroll)
                    }),
            );
        let detail =
            column()
                .border_l_1()
                .border_color(c.line)
                .child(strip(c).children(
                    [(Phase::Request, "请求"), (Phase::Response, "响应")].map(|(phase, label)| {
                        tab(label, self.phase == phase, c).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.phase = phase;
                                this.select(this.selected, cx);
                            },
                        ))
                    }),
                ))
                .child(div().flex_1().min_h_0().child(self.detail.clone()));
        let footer = div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(28.))
            .px(px(12.))
            .gap(px(12.))
            .bg(c.side)
            .border_t_1()
            .border_color(c.line)
            .text_color(c.muted)
            .child(format!("{} / {} 条", len, self.data.total()))
            .when_some(self.error.clone(), |el, e| {
                el.child(div().text_color(c.bad).truncate().child(e))
            })
            .child(div().flex_1())
            .child(if live {
                format!("本机代理  127.0.0.1:{}    ·    临时会话", self.port)
            } else {
                format!(
                    "示例数据    ·    已捕获 {} 条本机请求",
                    self.data.rows.len()
                )
            });
        column()
            .bg(c.surface)
            .text_color(c.text)
            .font_family("Geist")
            .text_size(px(13.))
            .child(toolbar)
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("capture-layout")
                        .child(
                            resizable_panel()
                                .size_range(px(528.)..Pixels::MAX)
                                .child(table),
                        )
                        .child(
                            resizable_panel()
                                .size(px(500.))
                                .size_range(px(320.)..Pixels::MAX)
                                .child(detail),
                        ),
                ),
            )
            .child(footer)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let runtime = tokio::runtime::Runtime::new()?;
    let _entered = runtime.enter();
    let engine = Arc::new(runtime.block_on(DesktopEngine::start_loopback(dir.path().into()))?);
    let status = runtime.block_on(engine.status());
    let backend = engine.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.text_system()
                .add_fonts(vec![
                    Cow::Borrowed(include_bytes!(
                        "../../desktop/assets/fonts/Geist-Regular.ttf"
                    )),
                    Cow::Borrowed(include_bytes!(
                        "../../desktop/assets/fonts/Geist-SemiBold.ttf"
                    )),
                ])
                .expect("Recho fonts");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1280.), px(800.)), cx)),
                window_min_size: Some(size(px(920.), px(500.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("recho  ·  GPUI Fast 预览".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.activate_window();
                cx.new(|cx| Workbench::new(backend, status.port, status.group, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    runtime.block_on(engine.prepare_close())?;
    Ok(())
}
