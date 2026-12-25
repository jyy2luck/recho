//! Render the actual workbench in a temporary loopback-only session.
use super::*;
use gpui_kit::component::WindowExt;

fn click(w: &mut Window, cx: &mut App, x: f32, y: f32, button: MouseButton) {
    let position = point(px(x), px(y));
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers: Default::default(),
            click_count: 1,
        }),
        cx,
    );
}
use std::time::Duration;

pub(super) fn run(window: &Window, cx: &Context<Workbench>) {
    let dest =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../app/build/parity/native");
    std::fs::create_dir_all(&dest).unwrap();
    cx.spawn_in(window, async move |view, cx| {
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if view
                .update_in(cx, |v, _, _| v.status["port"].is_number())
                .unwrap_or(false)
            {
                break;
            }
        }
        for page in [
            "first-https",
            "live",
            "collections",
            "environments",
            "history",
            "rules",
            "resources",
            "templates",
            "toolbox",
            "collections_seeded",
            "environment_seeded",
            "settings",
            "connection",
            "certificate",
            "mcp",
            "tokens",
            "about",
            "http",
            "rawHTTP",
            "websocket",
            "grpc",
            "protobuf",
            "library",
            "ssl",
            "upstream_tls",
            "report_server",
            "access",
            "upstream",
            "network_condition",
            "gateway",
            "mirror",
            "reverse",
            "breakpoints",
            "script_logs",
            "rule_editor",
            "resource_editor",
            "script_editor",
            "template_editor",
            "sidebar_hover",
            "sidebar_closed",
            "sidebar_reopened",
            "capture_selected",
            "capture_detail",
            "request_editor",
            "highlights",
            "proxy_terminal",
            "toolbox_aes",
            "toolbox_base64",
            "toolbox_color",
            "toolbox_hash",
            "toolbox_hex",
            "toolbox_hmac",
            "toolbox_image",
            "toolbox_ip",
            "toolbox_json",
            "toolbox_json_escape",
            "toolbox_jwt",
            "toolbox_qr",
            "toolbox_regex",
            "toolbox_timestamp",
            "toolbox_unicode",
            "toolbox_url",
            "toolbox_uuid",
            "toolbox_xml",
        ] {
            if cx
                .update(|w, cx| {
                    if w.has_active_dialog(cx) {
                        w.close_dialog(cx);
                        true
                    } else {
                        false
                    }
                })
                .unwrap()
            {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
            }
            if page.starts_with("sidebar_") {
                cx.update(|w, cx| {
                    if page == "sidebar_hover" {
                        w.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: point(px(312.), px(470.)),
                                ..Default::default()
                            }),
                            cx,
                        );
                    } else {
                        click(
                            w,
                            cx,
                            if page == "sidebar_closed" { 312. } else { 52. },
                            470.,
                            MouseButton::Left,
                        );
                    }
                })
                .unwrap();
            }
            let port = view
                .update_in(cx, |v, w, cx| {
                    if page == "first-https" {
                        v.settings.update(cx, |s, cx| s.first_https(w, cx))
                    } else if page.starts_with("sidebar_") {
                    } else if page == "capture_detail" {
                        v.live.update(cx, |v, cx| v.open_fixture(cx));
                    } else if page == "live" {
                        v.hidden = false;
                    } else if page == "proxy_terminal" {
                        v.open("terminal", Value::Null, w, cx)
                    } else if page == "request_editor" {
                        let data = v.live.read(cx).record();
                        v.open("edit_request", data, w, cx);
                    } else if page.ends_with("_editor") {
                        v.active = match page {
                            "rule_editor" => "rules",
                            "template_editor" => "templates",
                            _ => "resources",
                        };
                        v.hidden = false;
                        v.tabs.open(Page::Rules);
                        v.rules.update(cx, |r, cx| r.fixture(page, w, cx));
                    } else if page.ends_with("_seeded") {
                        v.open(
                            if page == "collections_seeded" {
                                "collections"
                            } else {
                                "environments"
                            },
                            Value::Null,
                            w,
                            cx,
                        );
                    } else if let Some(kind) = page.strip_prefix("toolbox_") {
                        v.confirm = None;
                        v.hidden = false;
                        v.active = "toolbox";
                        v.settings.update(cx, |s, cx| s.fixture(kind, w, cx));
                    } else {
                        v.open(
                            if page == "capture_selected" {
                                "live"
                            } else {
                                page
                            },
                            Value::Null,
                            w,
                            cx,
                        );
                    }
                    cx.notify();
                    v.status["port"].as_u64().expect("engine status") as u16
                })
                .unwrap();
            if page.ends_with("_seeded") {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                view.update_in(cx, |v, w, cx| v.api.update(cx, |a, cx| a.fixture(w, cx)))
                    .unwrap();
            }
            if page == "capture_selected" {
                tokio::spawn(traffic::local_request(port))
                    .await
                    .unwrap()
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                view.update_in(cx, |v, _, cx| v.live.update(cx, |v, cx| v.fixture(cx)))
                    .unwrap();
            }
            cx.update(|w, cx| {
                w.refresh();
                w.draw(cx).clear(cx);
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            if page.starts_with("sidebar_") {
                assert_eq!(
                    view.update_in(cx, |v, _, _| v.hidden).unwrap(),
                    page == "sidebar_closed"
                );
            }
            cx.update(|w, cx| {
                w.refresh();
                w.draw(cx).clear(cx);
                w.render_to_image()
                    .unwrap()
                    .save(dest.join(format!("{page}.png")))
                    .unwrap();
            })
            .unwrap();
            let menus: &[(&str, f32, f32)] = match page {
                "live" => &[("tab_context", 95., 54.), ("column_context", 348., 267.)],
                "capture_detail" => &[("capture_context", 512., 296.)],
                "collections_seeded" => &[
                    ("collection_context", 152., 160.),
                    ("request_context", 120., 188.),
                ],
                "environment_seeded" => &[("environment_context", 108., 152.)],
                "rule_editor" => &[("rule_context", 156., 220.)],
                "resource_editor" => &[("resource_context", 156., 212.)],
                "script_editor" => &[("script_context", 156., 242.)],
                _ => &[],
            };
            for &(name, x, y) in menus {
                cx.update(|w, cx| click(w, cx, x, y, MouseButton::Right))
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                cx.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                    w.render_to_image()
                        .unwrap()
                        .save(dest.join(format!("{name}.png")))
                        .unwrap();
                    click(w, cx, 1350., 54., MouseButton::Left);
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                cx.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                })
                .unwrap();
            }
        }
        view.update_in(cx, |v, _, _| v.close()).unwrap();
    })
    .detach();
}
