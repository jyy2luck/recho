mod engine;

use engine::{Command, Message};
use std::path::PathBuf;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};
use tokio::sync::mpsc;
use wry::{NewWindowResponse, WebView, WebViewBuilder};

pub(super) fn run(directory: PathBuf, port: Option<u16>) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop = EventLoopBuilder::<Message>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("recho · WebView")
        .with_inner_size(LogicalSize::new(1450.0, 900.0))
        .with_min_inner_size(LogicalSize::new(1050.0, 600.0))
        .build(&event_loop)?;
    let (commands, inbox) = mpsc::channel(32);
    let ipc_commands = commands.clone();
    let replies = event_loop.create_proxy();
    let ipc_replies = replies.clone();
    #[cfg(windows)]
    let mut context = wry::WebContext::new(Some(directory.join("webview2")));
    #[cfg(windows)]
    let builder = WebViewBuilder::new_with_web_context(&mut context);
    #[cfg(target_os = "macos")]
    let builder = WebViewBuilder::new();
    let webview = builder
        .with_html(include_str!("webview.html"))
        .with_incognito(true)
        .with_navigation_handler(|url| url == "about:blank")
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_drag_drop_handler(|_| true)
        .with_ipc_handler(move |request| {
            if request.body().len() > 1024 {
                return;
            }
            let Ok(command) = serde_json::from_str::<Command>(request.body()) else {
                return;
            };
            let request = match &command {
                Command::Detail { request, .. } => Some(*request),
                _ => None,
            };
            // Leave one slot for closing the window even if detail requests pile up.
            if ipc_commands.capacity() <= 1 || ipc_commands.try_send(command).is_err() {
                let _ = ipc_replies.send_event(Message::Error {
                    message: "抓包引擎暂时无法接收请求，请重试。".into(),
                    request,
                });
            }
        })
        .build(&window)?;
    let worker = engine::start(directory, port, inbox, move |message| {
        let _ = replies.send_event(message);
    })?;
    let mut closing = false;
    event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } if !closing => match commands.try_send(Command::Close) {
                Ok(()) => closing = true,
                Err(_) => *control_flow = ControlFlow::Exit,
            },
            Event::UserEvent(Message::Closed) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(Message::CloseFailed { message }) => {
                closing = false;
                deliver(
                    &webview,
                    &Message::Error {
                        message,
                        request: None,
                    },
                );
            }
            Event::UserEvent(message) => deliver(&webview, &message),
            _ => {}
        }
    });
    drop(webview);
    drop(commands);
    worker
        .join()
        .map_err(|_| std::io::Error::other("抓包引擎异常退出").into())
}

fn deliver(webview: &WebView, message: &Message) {
    let result = serde_json::to_string(message)
        .map_err(|error| error.to_string())
        .and_then(|json| {
            webview
                .evaluate_script(&format!("window.rechoReceive({json})"))
                .map_err(|error| error.to_string())
        });
    if let Err(error) = result {
        eprintln!("WebView: {error}");
    }
}
