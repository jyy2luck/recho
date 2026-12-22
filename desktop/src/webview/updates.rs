use super::{UiEvent, deliver, engine::Command, update, update_install};
use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;
use tokio::sync::mpsc;
use wry::WebView;

pub(super) enum Event {
    Checked(Result<Option<update::Update>, String>),
    Progress(u64, u64),
    Prepared(Result<update_install::PreparedUpdate, String>),
}

pub(super) struct Updates {
    events: EventLoopProxy<UiEvent>,
    available: Option<update::Update>,
    prepared: Option<update_install::PreparedUpdate>,
    busy: bool,
}

pub(super) fn status(webview: &WebView, state: &str, mut data: Value) {
    data["type"] = json!("update_status");
    data["state"] = json!(state);
    deliver(webview, &data);
}

impl Updates {
    pub(super) fn new(events: EventLoopProxy<UiEvent>) -> Self {
        Self {
            events,
            available: None,
            prepared: None,
            busy: false,
        }
    }

    fn start(
        &mut self,
        webview: &WebView,
        state: &str,
        data: Value,
        job: impl AsyncFnOnce(EventLoopProxy<UiEvent>) -> Event + Send + 'static,
        runtime_error: fn(String) -> Event,
    ) {
        let events = self.events.clone();
        let worker = std::thread::Builder::new()
            .name("recho-update".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map(|runtime| runtime.block_on(job(events.clone())))
                    .unwrap_or_else(|error| runtime_error(error.to_string()));
                let _ = events.send_event(UiEvent::Update(result));
            });
        match worker {
            Ok(_) => {
                self.busy = true;
                status(webview, state, data);
            }
            Err(error) => status(webview, "error", json!({ "message": error.to_string() })),
        }
    }

    pub(super) fn check(&mut self, webview: &WebView, background: bool) {
        if self.busy || (background && self.prepared.is_some()) {
            return;
        }
        self.start(
            webview,
            "checking",
            json!({}),
            async |_| {
                Event::Checked(match update_install::asset_kind() {
                    Ok(kind) => update::check(kind).await,
                    Err(error) => Err(error.to_string()),
                })
            },
            |error| Event::Checked(Err(error)),
        );
    }

    pub(super) fn download(&mut self, webview: &WebView) {
        if self.busy || self.prepared.is_some() {
            return;
        }
        let Some(update) = self.available.clone() else {
            return;
        };
        let data = json!({ "version": update.version, "notes": update.notes });
        self.start(
            webview,
            "downloading",
            data,
            async move |events| {
                let result = update::download(&update, |received, total| {
                    let _ = events.send_event(UiEvent::Update(Event::Progress(received, total)));
                })
                .await
                .and_then(|path| update_install::prepare(path).map_err(|error| error.to_string()));
                Event::Prepared(result)
            },
            |error| Event::Prepared(Err(error)),
        );
    }

    pub(super) fn receive(&mut self, webview: &WebView, event: Event) {
        let (state, mut data) = match event {
            Event::Progress(received, total) => {
                let mut data = json!({ "received": received, "total": total });
                if let Some(update) = &self.available {
                    data["version"] = json!(update.version);
                }
                status(webview, "downloading", data);
                return;
            }
            Event::Checked(Ok(available)) => {
                if self.available.as_ref().map(|value| &value.version)
                    != available.as_ref().map(|value| &value.version)
                {
                    self.prepared = None;
                }
                self.available = available;
                let state = if self.prepared.is_some() {
                    "ready"
                } else if self.available.is_some() {
                    "available"
                } else {
                    "current"
                };
                (state, json!({}))
            }
            Event::Prepared(Ok(prepared)) => {
                self.prepared = Some(prepared);
                ("ready", json!({}))
            }
            Event::Checked(Err(message)) | Event::Prepared(Err(message)) => {
                ("error", json!({ "message": message }))
            }
        };
        self.busy = false;
        if let Some(update) = &self.available {
            data["version"] = json!(update.version);
            data["notes"] = json!(update.notes);
        }
        status(webview, state, data);
    }

    pub(super) fn install(&mut self, commands: &mpsc::Sender<Command>) -> Result<(), &'static str> {
        let Some(update) = self.prepared.take() else {
            return Err("Download the update before installing it.");
        };
        if let Err(error) = commands.try_send(Command::InstallUpdate(update)) {
            if let Command::InstallUpdate(update) = error.into_inner() {
                self.prepared = Some(update);
            }
            return Err("Please wait for the current operation to finish.");
        }
        Ok(())
    }
}
