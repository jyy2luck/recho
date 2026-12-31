//! Render the actual workbench in a temporary loopback-only session.
use super::*;
use gpui_kit::component::WindowExt;

fn click(w: &mut Window, cx: &mut App, x: f32, y: f32, button: MouseButton) {
    let position = point(px(x), px(y));
    w.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    w.draw(cx).clear(cx);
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
    w.draw(cx).clear(cx);
}
use std::time::Duration;

fn drag_tab(w: &mut Window, cx: &mut App, x: f32, target: (f32, f32), cancel: bool) {
    let button = MouseButton::Left;
    let from = point(px(x), px(21.));
    let to = point(px(target.0), px(target.1));
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: from,
            click_count: 1,
            modifiers: Default::default(),
            first_mouse: false,
        }),
        cx,
    );
    for position in [from + point(px(9.), px(0.)), to] {
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(button),
                ..Default::default()
            }),
            cx,
        );
        w.draw(cx).clear(cx);
    }
    assert!(cx.has_active_drag(), "tab did not start dragging");
    if cancel {
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
        assert!(!cx.has_active_drag(), "Escape did not cancel tab drag");
    }
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: to,
            click_count: 1,
            modifiers: Default::default(),
        }),
        cx,
    );
    w.draw(cx).clear(cx);
}

pub(super) fn run(window: &Window, cx: &Context<Workbench>) {
    const SELECT_ALL: &str = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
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
        let snapshot = |scene: &str, w: &mut Window, cx: &mut App| {
            w.refresh();
            w.draw(cx).clear(cx);
            w.render_to_image()
                .unwrap()
                .save(dest.join(format!("{scene}.png")))
                .unwrap();
        };
        let full = std::env::args().any(|arg| arg == "--full");
        let cases: Value = if full {
            serde_json::from_str(include_str!("../tests/toolbox.json")).unwrap()
        } else {
            Value::Null
        };
        let mut order = vec![];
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
            "settings",
            "connection",
            "certificate",
            "mcp",
            "tokens",
            "about",
            "http",
            "tab_hover",
            "headers_blank",
            "headers_edited",
            "rawHTTP",
            "request_split",
            "request_rejoined",
            "websocket",
            "grpc",
            "protobuf",
            "collections_seeded",
            "environment_seeded",
            "rule_editor",
            "resource_editor",
            "rule_split",
            "rule_rejoined",
            "script_editor",
            "template_editor",
            "sidebar_hover",
            "sidebar_closed",
            "sidebar_reopened",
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
            "highlights",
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
            "capture_selected",
            "capture_detail",
            "request_editor",
            "request_script",
            "proxy_terminal",
        ] {
            if !full
                && !matches!(
                    page,
                    "live"
                        | "history"
                        | "rules"
                        | "mcp"
                        | "about"
                        | "tab_hover"
                        | "resource_editor"
                        | "template_editor"
                        | "rule_editor"
                        | "script_editor"
                        | "capture_selected"
                        | "capture_detail"
                        | "library"
                        | "proxy_terminal"
                        | "request_script"
                        | "templates"
                )
            {
                continue;
            }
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
                                position: point(px(20.), w.viewport_size().height - px(16.)),
                                ..Default::default()
                            }),
                            cx,
                        );
                    } else {
                        click(
                            w,
                            cx,
                            20.,
                            f32::from(w.viewport_size().height) - 16.,
                            MouseButton::Left,
                        );
                    }
                })
                .unwrap();
            }
            let split = page.ends_with("_split");
            let join = page.ends_with("_rejoined");
            if split || join {
                let x = view
                    .update_in(cx, |v, _, _| {
                        let side = usize::from(join);
                        if split {
                            order = v.tabs.sides[0].clone();
                            assert_eq!(v.tabs.selected[0], order.last().copied());
                        }
                        let bounds = v.tab_scroll[side]
                            .bounds_for_item(v.tabs.sides[side].len() - 1)
                            .unwrap();
                        f32::from(bounds.left()) + 20.
                    })
                    .unwrap();
                cx.update(|w, cx| click(w, cx, x, 21., MouseButton::Right))
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(230))
                    .await;
                cx.update(|w, cx| {
                    snapshot("split_menu", w, cx);
                    click(w, cx, x + 40., 37., MouseButton::Left)
                })
                .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(260))
                    .await;
                view.update_in(cx, |v, _, cx| {
                    let last = *order.last().unwrap();
                    let prev = order[order.len() - 2];
                    assert!(matches!(
                        (prev, last),
                        (Page::Document(_), Page::Document(_))
                            | (Page::Request(_), Page::Request(_))
                    ));
                    if split {
                        assert_eq!(v.tabs.selected, [Some(prev), Some(last)], "{page}");
                        assert_eq!(v.tabs.sides[1], [last]);
                    } else {
                        assert_eq!(v.tabs.sides[0], order);
                        assert_eq!(v.tabs.selected, [Some(last), None]);
                    }
                    assert!(v.document(last, cx).unwrap().dirty);
                    assert!(v.document(prev, cx).unwrap().dirty);
                })
                .unwrap();
            }
            if matches!(page, "tab_hover" | "rawHTTP") {
                cx.update(|w, cx| {
                    let (x, y) = if page == "tab_hover" {
                        (120., 21.)
                    } else {
                        (650., 430.)
                    };
                    w.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: point(px(x), px(y)),
                            ..Default::default()
                        }),
                        cx,
                    );
                })
                .unwrap();
            }
            if page == "headers_blank" || page == "rawHTTP" {
                cx.update(|w, cx| {
                    click(
                        w,
                        cx,
                        if page == "headers_blank" { 474. } else { 360. },
                        131.,
                        MouseButton::Left,
                    )
                })
                .unwrap();
            }
            if page == "headers_edited" {
                for (x, y, text) in [
                    (422., 195., "X-Tag"),
                    (669., 195., "first"),
                    (422., 225., "X-Tag"),
                    (669., 225., "v:2"),
                ] {
                    cx.update(|w, cx| click(w, cx, x, y, MouseButton::Left))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(110))
                        .await;
                    cx.update(|w, cx| {
                        for c in text.chars() {
                            let key = Keystroke {
                                key: c.to_string(),
                                key_char: Some(c.to_string()),
                                ..Default::default()
                            };
                            assert!(w.dispatch_keystroke(key, cx), "header input at {x} {y}");
                        }
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(130))
                        .await;
                }
                cx.update(|w, cx| click(w, cx, 381., 199., MouseButton::Left))
                    .unwrap();
            }
            let port = view
                .update_in(cx, |v, w, cx| {
                    if page == "first-https" {
                        v.settings.update(cx, |s, cx| s.first_https(w, cx))
                    } else if page.starts_with("sidebar_")
                        || split
                        || join
                        || page == "tab_hover"
                        || page.starts_with("headers_")
                    {
                    } else if page == "capture_detail" {
                        v.live.update(cx, |v, cx| v.open_fixture(cx));
                    } else if page == "history" {
                        v.open("history", Value::Null, w, cx);
                        for date in ["2026-12-29", "2026-12-30", "2026-12-29"] {
                            v.open("history_document", json!(date), w, cx);
                        }
                        assert_eq!(v.days.len(), 2);
                        assert_eq!(
                            v.tabs.selected[0],
                            Some(Page::Day("2026-12-29".parse().unwrap()))
                        );
                    } else if page == "live" {
                        v.hidden = false;
                    } else if page == "request_script" {
                        v.open("rawHTTP", Value::Null, w, cx);
                        v.api.update(cx, |api, cx| api.script_fixture(cx));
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
                        v.rules.update(cx, |r, cx| r.fixture(page, w, cx));
                    } else if page.ends_with("_seeded") {
                        // Creating a request may already have opened the collection sidebar.
                        v.hidden = true;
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
                cx.update(|w, cx| {
                    let live = view.upgrade().unwrap().read(cx).live.clone();
                    w.refresh();
                    w.draw(cx).clear(cx);
                    let point = live.read(cx).fixture_row();
                    click(w, cx, point.x.into(), point.y.into(), MouseButton::Left);
                    assert_eq!(live.read(cx).record()["status"], 200);
                })
                .unwrap();
            }
            cx.update(|w, cx| {
                if matches!(page, "history" | "rules") {
                    snapshot(&format!("{page}_loading"), w, cx);
                } else {
                    w.refresh();
                    w.draw(cx).clear(cx);
                }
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
            cx.update(|w, cx| snapshot(page, w, cx)).unwrap();
            if matches!(page, "about" | "tab_hover") {
                cx.update(|w, cx| {
                    let previous = THEME.with_borrow_mut(|theme| theme["appearance"].take());
                    for mode in ["dark", "light"] {
                        THEME.with_borrow_mut(|theme| theme["appearance"] = json!(mode));
                        Colors::apply(w, cx);
                        snapshot(&format!("{page}_{mode}"), w, cx);
                    }
                    THEME.with_borrow_mut(|theme| theme["appearance"] = previous);
                    Colors::apply(w, cx);
                })
                .unwrap();
            }
            if page == "library" {
                for (compare, name) in [(false, "bookmark_tree"), (true, "pair_diff")] {
                    view.update_in(cx, |v, w, cx| {
                        v.library.update(cx, |lib, cx| lib.fixture(compare, w, cx))
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    cx.update(|w, cx| snapshot(name, w, cx)).unwrap();
                    if !compare {
                        let scroll = view
                            .update_in(cx, |v, _, cx| v.library.read(cx).fixture_scroll(cx))
                            .unwrap();
                        cx.update(|w, cx| {
                            let position = scroll.bounds().center();
                            w.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position,
                                    ..Default::default()
                                }),
                                cx,
                            );
                            w.dispatch_event(
                                PlatformInput::Scroll(ScrollEvent {
                                    position,
                                    delta: ScrollDelta::Lines(point(0., -4.)),
                                    ..Default::default()
                                }),
                                cx,
                            );
                        })
                        .unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                        cx.update(|w, cx| snapshot("bookmark_scroll", w, cx))
                            .unwrap();
                        assert!(
                            scroll.offset().y < px(0.),
                            "the mouse wheel must scroll the bookmark tree"
                        );
                        cx.background_executor()
                            .timer(Duration::from_millis(2600))
                            .await;
                        cx.update(|w, cx| {
                            snapshot("bookmark_idle", w, cx);
                            let bounds = scroll.bounds();
                            w.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: point(
                                        bounds.right() - px(7.),
                                        bounds.top() + px(160.),
                                    ),
                                    ..Default::default()
                                }),
                                cx,
                            );
                            w.draw(cx).clear(cx);
                        })
                        .unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(350))
                            .await;
                        cx.update(|w, cx| {
                            snapshot("bookmark_hover", w, cx);
                        })
                        .unwrap();
                    }
                }
            }
            if page == "capture_detail" {
                cx.update(|w, cx| {
                    let live = view.upgrade().unwrap().read(cx).live.clone();
                    live.update(cx, |v, cx| v.copied_fixture(cx));
                    snapshot("capture_copied", w, cx);
                })
                .unwrap();
            }
            if page == "network_condition" {
                let sample = "example.test:443";
                cx.update(|w, cx| {
                    view.upgrade()
                        .unwrap()
                        .read(cx)
                        .network
                        .read(cx)
                        .check_condition("*");
                    click(w, cx, 820., 331., MouseButton::Left);
                    w.dispatch_keystroke(Keystroke::parse(SELECT_ALL).unwrap(), cx);
                    for c in sample.chars() {
                        assert!(w.dispatch_keystroke(
                            Keystroke {
                                key: c.to_string(),
                                key_char: Some(c.to_string()),
                                ..Default::default()
                            },
                            cx
                        ));
                    }
                    w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                })
                .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(520))
                    .await;
                cx.update(|w, cx| {
                    snapshot("network_applied", w, cx);
                    view.upgrade()
                        .unwrap()
                        .read(cx)
                        .network
                        .read(cx)
                        .check_condition(sample);
                })
                .unwrap();
            }
            if page == "request_rejoined" {
                let last = *order.last().unwrap();
                for (name, side, target, cancel) in [
                    ("tab_drag_cancel", 0, (1438., 380.), true),
                    ("tab_drag_split", 0, (1438., 380.), false),
                    ("tab_drag_return", 1, (610., 21.), false),
                ] {
                    let x = view
                        .update_in(cx, |v, _, _| {
                            let i = v.tabs.sides[side].iter().position(|p| *p == last).unwrap();
                            f32::from(v.tab_scroll[side].bounds_for_item(i).unwrap().left()) + 20.
                        })
                        .unwrap();
                    cx.update(|w, cx| drag_tab(w, cx, x, target, cancel))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(230))
                        .await;
                    view.update_in(cx, |v, _, cx| {
                        if name == "tab_drag_split" {
                            assert_eq!(v.tabs.sides[1], [last]);
                            assert_eq!(v.tabs.selected[0], Some(order[order.len() - 2]));
                        } else {
                            assert_eq!(v.tabs.sides[0], order);
                            assert!(v.tabs.sides[1].is_empty());
                        }
                        assert_eq!(v.tabs.selected[v.tabs.side], Some(last));
                        assert!(v.document(last, cx).unwrap().dirty);
                    })
                    .unwrap();
                    cx.update(|w, cx| snapshot(name, w, cx)).unwrap();
                    if name == "tab_drag_split" {
                        for (side, x, url) in [
                            (0, 530., "http://left.test/a"),
                            (1, 946., "http://right.test/b"),
                        ] {
                            cx.update(|w, cx| {
                                click(
                                    w,
                                    cx,
                                    x,
                                    if side == 0 { 130. } else { 99. },
                                    MouseButton::Left,
                                )
                            })
                            .unwrap();
                            cx.background_executor()
                                .timer(Duration::from_millis(130))
                                .await;
                            cx.update(|w, cx| {
                                for ch in url.chars() {
                                    assert!(w.dispatch_keystroke(
                                        Keystroke {
                                            key: ch.to_string(),
                                            key_char: Some(ch.to_string()),
                                            ..Default::default()
                                        },
                                        cx
                                    ));
                                }
                            })
                            .unwrap();
                            cx.background_executor()
                                .timer(Duration::from_millis(300))
                                .await;
                            view.update_in(cx, |v, _, cx| {
                                assert_eq!(v.tabs.side, side);
                                let tab = v.document(v.tabs.selected[side].unwrap(), cx).unwrap();
                                assert!(tab.detail.ends_with(url), "{}", tab.detail);
                                assert_eq!(
                                    tab.label,
                                    if side == 0 { "left.test" } else { "right.test" }
                                );
                                assert!(
                                    v.document(v.tabs.selected[0].unwrap(), cx)
                                        .unwrap()
                                        .detail
                                        .ends_with("http://left.test/a")
                                );
                            })
                            .unwrap();
                        }
                        cx.update(|w, cx| snapshot("split_urls", w, cx)).unwrap();
                    }
                }
            }
            if split {
                view.update_in(cx, |v, _, _| {
                    for side in 0..2 {
                        let scroll = &v.tab_scroll[side];
                        let bounds = scroll
                            .bounds_for_item(v.tabs.sides[side].len() - 1)
                            .unwrap();
                        assert!(
                            bounds.right() + scroll.offset().x <= scroll.bounds().right() + px(1.),
                            "active tab clipped: {page}"
                        );
                    }
                })
                .unwrap();
            }
            if page.starts_with("headers_") {
                view.update_in(cx, |v, _, cx| {
                    v.api.read(cx).verify_headers(page == "headers_edited")
                })
                .unwrap();
            }
            if page == "websocket" {
                for scene in ["websocket_proxy", "websocket_direct"] {
                    cx.update(|w, cx| click(w, cx, 748., 278., MouseButton::Left))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(280))
                        .await;
                    cx.update(|w, cx| {
                        if scene == "websocket_proxy" {
                            snapshot(scene, w, cx);
                        }
                    })
                    .unwrap();
                    view.update_in(cx, |v, _, cx| v.api.read(cx).check_protocol(scene, "", cx))
                        .unwrap();
                }
            }
            if page == "protobuf" {
                let order = view
                    .update_in(cx, |v, _, _| v.tabs.sides[0].clone())
                    .unwrap();
                let source = concat!(
                    "syntax = \"proto3\";\n",
                    "message Echo { string text = 1; }\n",
                    "service Demo { rpc Ping(Echo) returns (Echo); }",
                );
                for (scene, body) in [
                    ("protobuf_invalid", "syntax = \"proto3\";\nmessage {"),
                    ("protobuf_saved", source),
                ] {
                    view.update_in(cx, |v, w, cx| {
                        v.api.update(cx, |a, cx| a.set_proto_source(body, w, cx))
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    cx.update(|w, cx| click(w, cx, 720., 569., MouseButton::Left))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(620))
                        .await;
                    cx.update(|w, cx| snapshot(scene, w, cx)).unwrap();
                    view.update_in(cx, |v, _, cx| {
                        v.api.read(cx).check_protocol(scene, body, cx);
                    })
                    .unwrap();
                }
                for scene in ["protobuf_reopened", "grpc_template"] {
                    cx.update(|w, cx| click(w, cx, 985., 643., MouseButton::Left))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(390))
                        .await;
                    cx.update(|w, cx| assert!(!w.has_active_dialog(cx)))
                        .unwrap();
                    let points: &[(f32, f32)] = if scene == "protobuf_reopened" {
                        view.update_in(cx, |v, w, cx| v.open("protobuf", Value::Null, w, cx))
                            .unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(390))
                            .await;
                        &[(739., 282.), (714., 346.)]
                    } else {
                        &[(390., 528.), (850., 309.), (790., 370.), (750., 492.)]
                    };
                    for &(x, y) in points {
                        cx.update(|w, cx| click(w, cx, x, y, MouseButton::Left))
                            .unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(390))
                            .await;
                    }
                    cx.update(|w, cx| snapshot(scene, w, cx)).unwrap();
                    view.update_in(cx, |v, _, cx| {
                        assert_eq!(v.tabs.sides[0], order);
                        assert_eq!(v.tabs.selected[0], order.last().copied());
                        v.api.read(cx).check_protocol(scene, source, cx);
                    })
                    .unwrap();
                }
            }
            if let Some(kind) = page.strip_prefix("toolbox_")
                && let Some(case) = cases.get(kind)
            {
                for state in ["result", "error"] {
                    let invalid = state == "error";
                    if invalid && !matches!(kind, "image" | "color") {
                        break;
                    }
                    let input = if invalid {
                        "invalid!"
                    } else {
                        case[0].as_str().unwrap()
                    };
                    cx.update(|w, cx| {
                        if matches!(kind, "color" | "image") {
                            let y = match (kind, invalid) {
                                ("color", _) => 421.,
                                (_, true) => 385.,
                                _ => 406.,
                            };
                            click(w, cx, 780., y, MouseButton::Left);
                            w.dispatch_keystroke(Keystroke::parse(SELECT_ALL).unwrap(), cx);
                        }
                        for c in input.chars() {
                            assert!(
                                w.dispatch_keystroke(
                                    Keystroke {
                                        key: c.to_string(),
                                        key_char: Some(c.to_string()),
                                        ..Default::default()
                                    },
                                    cx
                                ),
                                "{kind} {c}"
                            );
                        }
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    cx.update(|w, cx| {
                        let (x, y) = match kind {
                            "color" if !invalid => {
                                w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                                return;
                            }
                            "color" => {
                                let hex = view
                                    .upgrade()
                                    .unwrap()
                                    .read(cx)
                                    .settings
                                    .read(cx)
                                    .color_hex_field(cx);
                                let focus = hex.focus_handle(cx);
                                assert!(focus.is_focused(w));
                                click(w, cx, 780., 467., MouseButton::Left);
                                assert!(!focus.is_focused(w));
                                // GPUI suppresses blur events in background windows.
                                if !w.is_window_active() {
                                    hex.update(cx, |_, cx| cx.emit(InputEvent::Blur));
                                }
                                return;
                            }
                            "image" if invalid => (540., 455.),
                            "image" => (540., 485.),
                            "qr" => (460., 485.),
                            "jwt" => (444., 430.),
                            _ => (444., 450.),
                        };
                        click(w, cx, x, y, MouseButton::Left)
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    cx.update(|w, cx| {
                        snapshot(&format!("{page}_{state}"), w, cx);
                        view.upgrade()
                            .unwrap()
                            .read(cx)
                            .settings
                            .read(cx)
                            .check_tool(input, &case[1], cx);
                    })
                    .unwrap();
                }
            }
            if page == "about" {
                cx.update(|w, cx| click(w, cx, 795., 829., MouseButton::Left))
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                cx.update(|w, cx| {
                    snapshot("licenses", w, cx);
                    click(w, cx, 473., 158., MouseButton::Left);
                })
                .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                cx.update(|w, cx| snapshot("license_open", w, cx)).unwrap();
            }
            if page == "http" {
                view.update_in(cx, |v, _, cx| v.api.update(cx, |a, cx| a.body_fixture(cx)))
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                cx.update(|w, cx| click(w, cx, 873., 180., MouseButton::Left))
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                cx.update(|w, cx| snapshot("api_formatted", w, cx)).unwrap();
            }
            if page == "rule_editor" {
                cx.update(|w, cx| {
                    w.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: point(px(145.), px(128.)),
                            ..Default::default()
                        }),
                        cx,
                    );
                })
                .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(320))
                    .await;
                cx.update(|w, cx| snapshot("rule_hover", w, cx)).unwrap();
            }
            if page == "history" {
                view.update_in(cx, |v, _, cx| {
                    for date in ["2026-12-29", "2026-12-30"] {
                        v.dismiss(Page::Day(date.parse().unwrap()), cx);
                    }
                    assert!(v.days.is_empty());
                })
                .unwrap();
            }
            let menus: &[(&str, f32, f32)] = match page {
                "live" => &[("tab_context", 125., 21.), ("column_context", 365., 234.)],
                "capture_detail" => {
                    let point = view
                        .update_in(cx, |v, _, cx| v.live.read(cx).fixture_row())
                        .unwrap();
                    &[("capture_context", point.x.into(), point.y.into())]
                }
                "collections_seeded" => &[
                    ("collection_context", 176., 126.),
                    ("request_context", 144., 154.),
                ],
                "environment_seeded" => &[("environment_context", 132., 118.)],
                "rule_editor" => &[("rule_context", 161., 128.)],
                "resource_editor" => &[("resource_context", 148., 224.)],
                "script_editor" => &[("script_context", 148., 252.)],
                _ => &[],
            };
            for &(name, x, y) in menus {
                let focus = cx
                    .update(|w, cx| {
                        let focus = w.focused(cx);
                        click(w, cx, x, y, MouseButton::Right);
                        focus
                    })
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                cx.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                    if name != "column_context" {
                        assert!(
                            w.focused(cx).is_some() && w.focused(cx) != focus,
                            "{name} did not take focus"
                        );
                    }
                    w.render_to_image()
                        .unwrap()
                        .save(dest.join(format!("{name}.png")))
                        .unwrap();
                    if name == "column_context" {
                        click(w, cx, x + 40., y + 334., MouseButton::Left);
                        w.refresh();
                        w.draw(cx).clear(cx);
                        view.upgrade()
                            .unwrap()
                            .read(cx)
                            .live
                            .read(cx)
                            .check_address_column(false);
                        for enabled in [true, false] {
                            click(w, cx, x + 16., y + 361., MouseButton::Left);
                            w.refresh();
                            w.draw(cx).clear(cx);
                            view.upgrade()
                                .unwrap()
                                .read(cx)
                                .live
                                .read(cx)
                                .check_address_column(enabled);
                            if enabled {
                                snapshot("column_address", w, cx)
                            }
                        }
                        click(w, cx, x + 40., y + 334., MouseButton::Left);
                    }
                    if name == "rule_context" {
                        click(w, cx, x + 40., y + 168., MouseButton::Left);
                    } else {
                        click(w, cx, 1250., 21., MouseButton::Left);
                    }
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
                    if name == "rule_context" {
                        assert!(view.upgrade().unwrap().read(cx).rules.read(cx).moving());
                        w.render_to_image()
                            .unwrap()
                            .save(dest.join("rule_move.png"))
                            .unwrap();
                        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
                    }
                })
                .unwrap();
                if name == "rule_context" {
                    view.update_in(cx, |v, _, cx| {
                        assert!(!v.rules.read(cx).moving());
                        assert!(v.document(v.tabs.selected[0].unwrap(), cx).unwrap().dirty);
                    })
                    .unwrap();
                }
            }
        }
        if !full {
            view.update_in(cx, |v, _, _| v.close(false)).unwrap();
            return;
        }
        view.update_in(cx, |v, w, cx| {
            v.open("collections", Value::Null, w, cx);
            v.api.update(cx, |a, cx| a.seed_collection(cx));
        })
        .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(620))
            .await;
        cx.update(|w, cx| click(w, cx, 303., 60., MouseButton::Left))
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(320))
            .await;
        cx.update(|w, cx| {
            snapshot("collection_more", w, cx);
            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
        })
        .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        for (scene, y) in [("workspace_import", 179.), ("workspace_export", 206.)] {
            cx.update(|w, cx| click(w, cx, 303., 60., MouseButton::Left))
                .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            cx.update(|w, cx| click(w, cx, 325., y - 34., MouseButton::Left))
                .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(480))
                .await;
            cx.update(|w, cx| {
                assert!(w.has_active_dialog(cx));
                snapshot(scene, w, cx);
                w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(310))
                .await;
            cx.update(|w, cx| assert!(!w.has_active_dialog(cx)))
                .unwrap();
        }
        cx.update(|w, cx| click(w, cx, 303., 60., MouseButton::Left))
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        cx.update(|w, cx| click(w, cx, 325., 90., MouseButton::Left))
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(480))
            .await;
        cx.update(|w, cx| snapshot("collection_overview", w, cx))
            .unwrap();
        view.update_in(cx, |v, _, cx| {
            assert_eq!(v.tabs.selected[0], Some(Page::Collections));
            v.api.read(cx).verify_collection();
        })
        .unwrap();
        view.update_in(cx, |v, w, cx| v.confirm_close(false, true, w, cx))
            .unwrap();
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(310))
            .await;
        cx.update(|w, cx| {
            assert!(w.has_active_dialog(cx));
            snapshot("exit_confirm", w, cx);
            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
        })
        .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(310))
            .await;
        view.update_in(cx, |v, w, cx| {
            assert!(!w.has_active_dialog(cx));
            assert!(!v.confirming && !v.closing && !v.reset.get());
            v.close(false);
        })
        .unwrap();
    })
    .detach();
}
