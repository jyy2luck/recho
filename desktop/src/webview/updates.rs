use super::{Source, UiEvent, deliver, engine::Command, update, update_install};
use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;
use tokio::sync::mpsc;
use wry::WebView;

pub(super) enum Event {
    Checking(Source),
    Checked(Source, Result<Option<update::Update>, String>),
    Progress(Source, u64, u64),
    Prepared(Source, Result<update_install::PreparedUpdate, String>),
}

pub(super) struct Updates {
    events: EventLoopProxy<UiEvent>,
    available: Option<update::Update>,
    prepared: Option<update_install::PreparedUpdate>,
    busy: bool,
    preferred: Source,
}

pub(super) fn status(webview: &WebView, state: &str, mut data: Value) {
    data["type"] = json!("update_status");
    data["state"] = json!(state);
    deliver(webview, &data);
}

async fn try_sources<T>(
    first: Source,
    mut request: impl AsyncFnMut(Source) -> Result<T, String>,
) -> (Source, Result<T, String>) {
    match request(first).await {
        Ok(value) => (first, Ok(value)),
        Err(first_error) => {
            let other = first.other();
            let result = request(other).await.map_err(|error| {
                format!(
                    "{}: {} · {}: {}",
                    first.label(),
                    first_error,
                    other.label(),
                    error
                )
            });
            (other, result)
        }
    }
}

impl Updates {
    pub(super) fn new(events: EventLoopProxy<UiEvent>, preferred: Source) -> Self {
        Self {
            events,
            available: None,
            prepared: None,
            busy: false,
            preferred,
        }
    }

    fn start(
        &mut self,
        webview: &WebView,
        state: &str,
        data: Value,
        job: impl AsyncFnOnce(EventLoopProxy<UiEvent>) -> Event + Send + 'static,
        runtime_error: impl FnOnce(String) -> Event + Send + 'static,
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

    pub(super) fn check(&mut self, webview: &WebView, background: bool, preferred: Source) {
        if self.busy {
            return;
        }
        if self.preferred != preferred {
            self.preferred = preferred;
            self.available = None;
            self.prepared = None;
        }
        if background && self.prepared.is_some() {
            return;
        }
        self.start(
            webview,
            "checking",
            json!({ "source": preferred }),
            async move |events| {
                let kind = match update_install::asset_kind() {
                    Ok(kind) => kind,
                    Err(error) => return Event::Checked(preferred, Err(error.to_string())),
                };
                let (source, result) = try_sources(preferred, async |source| {
                    let _ = events.send_event(UiEvent::Update(Event::Checking(source)));
                    update::check(kind, source).await
                })
                .await;
                Event::Checked(source, result)
            },
            move |error| Event::Checked(preferred, Err(error)),
        );
    }

    pub(super) fn download(&mut self, webview: &WebView) {
        if self.busy || self.prepared.is_some() {
            return;
        }
        let Some(update) = self.available.clone() else {
            return;
        };
        let first = update.source;
        let data = json!({ "version": update.version, "notes": update.notes, "source": first });
        self.start(
            webview,
            "downloading",
            data,
            async move |events| {
                let (source, result) = try_sources(first, async |source| {
                    let _ = events.send_event(UiEvent::Update(Event::Progress(source, 0, 0)));
                    update::download(&update, source, |received, total| {
                        let _ = events
                            .send_event(UiEvent::Update(Event::Progress(source, received, total)));
                    })
                    .await
                })
                .await;
                let result = result.and_then(|path| {
                    update_install::prepare(path).map_err(|error| error.to_string())
                });
                Event::Prepared(source, result)
            },
            move |error| Event::Prepared(first, Err(error)),
        );
    }

    pub(super) fn receive(&mut self, webview: &WebView, event: Event) {
        let (state, mut data) = match event {
            Event::Checking(source) => {
                status(webview, "checking", json!({ "source": source }));
                return;
            }
            Event::Progress(source, received, total) => {
                let mut data = json!({ "source": source, "received": received, "total": total });
                if let Some(update) = &self.available {
                    data["version"] = json!(update.version);
                }
                status(webview, "downloading", data);
                return;
            }
            Event::Checked(source, Ok(available)) => {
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
                (state, json!({ "source": source }))
            }
            Event::Prepared(source, Ok(prepared)) => {
                self.prepared = Some(prepared);
                ("ready", json!({ "source": source }))
            }
            Event::Checked(_, Err(message)) | Event::Prepared(_, Err(message)) => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tries_alternate_source_only_after_failure() {
        let mut attempts = Vec::new();
        let (source, result) = try_sources(Source::Github, async |source| {
            attempts.push(source);
            Ok::<_, String>(None::<bool>)
        })
        .await;
        assert_eq!(attempts, [Source::Github]);
        assert_eq!(source, Source::Github);
        assert_eq!(result.unwrap(), None);

        attempts.clear();
        let (source, result) = try_sources(Source::Github, async |source| {
            attempts.push(source);
            if source == Source::Github {
                Err("offline".into())
            } else {
                Ok(true)
            }
        })
        .await;
        assert_eq!(attempts, [Source::Github, Source::Gitee]);
        assert_eq!(source, Source::Gitee);
        assert!(result.unwrap());

        let (source, result) = try_sources(Source::Gitee, async |source| {
            Err::<(), _>(format!("{} unavailable", source.label()))
        })
        .await;
        assert_eq!(source, Source::Github);
        let error = result.unwrap_err();
        assert!(error.contains("Gitee unavailable"));
        assert!(error.contains("GitHub unavailable"));
    }
}
