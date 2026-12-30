use super::{Detail, OriginalDetail, Phase, RuleChange, RuleSource};
use crate::{
    storage::{OriginalMessage, Session},
    wire::{decoded, parse_headers},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 256;

#[derive(Clone)]
struct Message {
    headers: String,
    trailers: String,
    body: Arc<[u8]>,
    notice: Option<&'static str>,
}

struct Entry {
    id: String,
    messages: [Option<Message>; 2],
    originals: [(OriginalMessage, Option<Arc<[u8]>>); 2],
    sources: Vec<RuleSource>,
    changes: Vec<RuleChange>,
    size: usize,
}

#[derive(Default)]
struct Recent {
    display: VecDeque<DisplayJob>,
    entries: VecDeque<Entry>,
    bytes: usize,
}

impl Recent {
    fn remove(&mut self, id: &str) -> Option<Entry> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        let entry = self.entries.remove(index)?;
        self.bytes -= entry.size;
        Some(entry)
    }
}

#[derive(Clone, Default)]
pub struct LiveDetails(Arc<Mutex<Recent>>);

struct DisplayJob {
    id: String,
    phase: Phase,
    result: tokio::sync::watch::Receiver<Option<Arc<Display>>>,
}
struct Display {
    headers: Option<String>,
    body: Option<Vec<u8>>,
    changes: Vec<RuleChange>,
}

impl LiveDetails {
    // Only desktop detail reads this cache. Archives, replay and exports keep wire bytes.
    pub(crate) fn schedule_display(
        &self,
        session: &Session,
        rules: Arc<crate::rules::Rules>,
        selected: Vec<crate::rules::Rule>,
        req: &[u8],
        res: Option<&[u8]>,
        limit: usize,
    ) {
        use crate::{
            rules::RulePart,
            wire::{RequestData, ResponseData, header_text, script_body},
        };
        let phase = if res.is_some() {
            Phase::Response
        } else {
            Phase::Request
        };
        let Ok(headers) = parse_headers(&session.request_headers) else {
            return;
        };
        let mut request = RequestData {
            method: session.method.clone(),
            url: session.url.clone(),
            headers,
            body: None,
            binary_body: None,
        };
        let mut response = ResponseData {
            status: session.status,
            headers: parse_headers(&session.response_headers).unwrap_or_default(),
            body: None,
            binary_body: None,
        };
        let (tx, rx) = tokio::sync::watch::channel(None);
        {
            let mut recent = self.0.lock().unwrap();
            if recent.display.len() >= MAX_RECORDS {
                recent.display.pop_front();
            }
            recent.display.push_back(DisplayJob {
                id: session.id.clone(),
                phase,
                result: rx,
            });
        }
        let req = req.to_vec();
        let res = res.map(<[u8]>::to_vec);
        let cache = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            let Ok(body) = script_body(&req, &request.headers, limit) else {
                return;
            };
            (request.body, request.binary_body) = body;
            let mut shared = serde_json::json!({});
            let mut changes = vec![];
            let (headers, text, binary) = if let Some(res) = res {
                let Ok(body) = script_body(&res, &response.headers, limit) else {
                    return;
                };
                (response.body, response.binary_body) = body;
                for rule in selected {
                    if tx.is_closed() {
                        return;
                    }
                    if let Ok(updated) = rules
                        .apply_response_flow(
                            &request,
                            response.clone(),
                            &[rule],
                            &mut shared,
                            &mut changes,
                        )
                        .await
                    {
                        response = updated;
                    }
                }
                (response.headers, response.body, response.binary_body)
            } else {
                for rule in selected {
                    if tx.is_closed() {
                        return;
                    }
                    if let Ok((updated, _)) = rules
                        .apply_request_flow(request.clone(), &[rule], &mut shared, &mut changes)
                        .await
                    {
                        request = updated;
                    }
                }
                (request.headers, request.body, request.binary_body)
            };
            if changes.is_empty() {
                return;
            }
            let changed = |part| changes.iter().any(|c| c.parts.contains(&part));
            let headers = changed(RulePart::Headers).then(|| header_text(&headers));
            let body = changed(RulePart::Body)
                .then(|| binary.unwrap_or_else(|| text.unwrap_or_default().into_bytes()));
            let Some(cache) = cache.upgrade() else { return };
            let mut recent = cache.lock().unwrap();
            let _ = tx.send(Some(Arc::new(Display {
                headers,
                body,
                changes,
            })));
            let mut size = 0;
            let keep = recent
                .display
                .iter()
                .rev()
                .take_while(|job| {
                    if let Some(view) = job.result.borrow().as_ref() {
                        size += view.body.as_ref().map_or(0, Vec::len)
                            + view.headers.as_ref().map_or(0, String::len);
                    }
                    size <= MAX_CACHE_BYTES.max(limit)
                })
                .count();
            let remove = recent.display.len() - keep;
            recent.display.drain(..remove);
        });
    }

    pub async fn display_detail(&self, detail: Detail) -> (Detail, Option<OriginalDetail>) {
        let Some(mut rx) = self
            .0
            .lock()
            .unwrap()
            .display
            .iter()
            .find(|job| job.id == detail.id && job.phase == detail.phase)
            .map(|job| job.result.clone())
        else {
            return (detail, None);
        };
        if rx.borrow().is_none() {
            let _ = rx.changed().await;
        }
        self.apply_display(detail)
    }

    pub fn apply_display(&self, mut detail: Detail) -> (Detail, Option<OriginalDetail>) {
        let view = self
            .0
            .lock()
            .unwrap()
            .display
            .iter()
            .find(|job| job.id == detail.id && job.phase == detail.phase)
            .and_then(|job| job.result.borrow().clone());
        let Some(view) = view else {
            return (detail, None);
        };
        let mut transmitted = OriginalDetail::default();
        if let Some(headers) = &view.headers {
            let wire = std::mem::replace(&mut detail.headers, headers.clone());
            if detail.original.headers.is_some() {
                transmitted.headers = Some(wire)
            } else {
                detail.original.headers = Some(wire)
            }
        }
        if let Some(bytes) = &view.body {
            let wire = std::mem::replace(&mut detail.bytes, bytes.clone());
            if detail.original.bytes.is_some() || detail.original.body_notice.is_some() {
                transmitted.bytes = Some(wire)
            } else {
                detail.original.bytes = Some(wire)
            }
            detail.notice = None;
        }
        detail.rule_changes.extend_from_slice(&view.changes);
        let intermediate =
            (transmitted.headers.is_some() || transmitted.bytes.is_some()).then_some(transmitted);
        (detail, intermediate)
    }

    pub fn get(&self, id: &str, phase: Phase) -> Option<Detail> {
        self.get_with_encoded_body(id, phase, false)
    }

    pub fn get_with_encoded_body(&self, id: &str, phase: Phase, encoded: bool) -> Option<Detail> {
        let (message, original, original_body, rule_sources, rule_changes) = {
            let recent = self.0.lock().unwrap();
            let entry = recent.entries.iter().rev().find(|entry| entry.id == id)?;
            let index = usize::from(phase == Phase::Response);
            let message = entry.messages[index].clone()?;
            let (original, original_body) = &entry.originals[index];
            if original.body_complete == Some(true) && original_body.is_none() {
                return None;
            }
            let changes = entry
                .changes
                .iter()
                .filter(|change| change.response == (phase == Phase::Response))
                .cloned()
                .collect();
            (
                message,
                original.clone(),
                original_body.clone(),
                entry.sources.clone(),
                changes,
            )
        };
        if encoded && message.notice.is_some() {
            return None;
        }
        let bytes = if encoded || message.notice.is_some() {
            message.body.to_vec()
        } else {
            let headers = parse_headers(&message.headers).ok()?;
            decoded(&message.body, &headers, MAX_BODY_BYTES).ok()?
        };
        let original = OriginalDetail::from_capture(
            original,
            original_body.as_deref(),
            MAX_BODY_BYTES,
            encoded,
        );
        if original_body.is_some() && original.body_notice.is_some() {
            return None;
        }
        Some(Detail {
            id: id.into(),
            phase,
            headers: message.headers,
            trailers: message.trailers,
            bytes,
            notice: message.notice.map(str::to_owned),
            rule_sources,
            rule_changes,
            original,
        })
    }

    pub(crate) fn publish(&self, session: &Session, bodies: [Option<Arc<[u8]>>; 4]) {
        let [request, response, original_request, original_response] = bodies;
        let mut recent = self.0.lock().unwrap();
        let previous = recent.remove(&session.id);
        let mut previous_originals = previous
            .as_ref()
            .into_iter()
            .flat_map(|entry| &entry.originals);
        let originals = [
            (session.original_request.clone(), original_request),
            (session.original_response.clone(), original_response),
        ]
        .map(|(original, body)| {
            let cached = previous_originals.next();
            let bytes = body.or_else(|| cached.and_then(|(_, bytes)| bytes.clone()));
            (
                original,
                bytes.filter(|bytes| bytes.len() <= MAX_BODY_BYTES),
            )
        });
        let mut previous = previous
            .map_or([None, None], |entry| entry.messages)
            .into_iter();
        let messages = [
            (
                &session.request_headers,
                &session.request_trailers,
                &session.request_body,
                session.request_body_complete,
                request,
            ),
            (
                &session.response_headers,
                &session.response_trailers,
                &session.response_body,
                session.response_body_complete,
                response,
            ),
        ]
        .map(|(headers, trailers, preview, complete, body)| {
            let cached = previous.next().flatten();
            let (body, notice) = match complete {
                Some(true) => {
                    let body = body.or_else(|| {
                        cached
                            .filter(|message| {
                                message.notice.is_none() && &message.headers == headers
                            })
                            .map(|message| message.body)
                    })?;
                    if body.len() > MAX_BODY_BYTES {
                        return None;
                    }
                    (body, None)
                }
                Some(false) => return None,
                None if session.error.is_some() || session.method == "CONNECT" => (
                    Arc::from(preview.as_bytes()),
                    Some("仅显示预览：完整正文不可用。"),
                ),
                None => (
                    Arc::from(preview.as_bytes()),
                    Some("正在接收，当前显示已收到的内容。"),
                ),
            };
            Some(Message {
                headers: headers.clone(),
                trailers: trailers.clone(),
                body,
                notice,
            })
        });
        let size = session.id.len()
            + messages
                .iter()
                .flatten()
                .map(|message| message.headers.len() + message.trailers.len() + message.body.len())
                .sum::<usize>()
            + originals
                .iter()
                .map(|(message, body)| message.size() + body.as_deref().map_or(0, <[u8]>::len))
                .sum::<usize>()
            + session
                .rule_sources
                .iter()
                .map(|source| source.file.len() + source.text.len())
                .sum::<usize>()
            + session
                .rule_changes
                .iter()
                .map(|change| change.name.len() + std::mem::size_of::<RuleChange>())
                .sum::<usize>();
        if size > MAX_CACHE_BYTES || messages.iter().all(Option::is_none) {
            return;
        }
        while recent.bytes + size > MAX_CACHE_BYTES || recent.entries.len() == MAX_RECORDS {
            recent.bytes -= recent.entries.pop_front().unwrap().size;
        }
        recent.bytes += size;
        recent.entries.push_back(Entry {
            id: session.id.clone(),
            messages,
            originals,
            sources: session.rule_sources.clone(),
            changes: session.rule_changes.clone(),
            size,
        });
    }

    pub(crate) fn remove(&self, id: &str) {
        let mut recent = self.0.lock().unwrap();
        recent.remove(id);
        recent.display.retain(|job| job.id != id);
    }

    pub(crate) fn clear(&self) {
        *self.0.lock().unwrap() = Recent::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn display_scripts_are_isolated_from_wire_and_replay() {
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let rules = crate::rules::Rules::open(dir.path(), 1000, 2000);
        rules.set_values(json!([
            {"id":"js","name":"decode","kind":"javascript","text":"request.body='shown';"},
            {"id":"py","name":"inspect","kind":"python","text":"def onResponse(context,response):\n    raise Exception('wrong hook')\ndef afterResponse(context,response):\n    response.body='plain'\n    return response\n"}
        ]),&json!([])).unwrap();
        rules.set_files(json!({"expected":{"enabled":true,"files":[]},"enabled":true,"files":[{"name":"Display","text":"* afterReqScript://{decode} afterResScript://{inspect} includeFilter://reqH:x-test"}]})).unwrap();
        let req = serde_json::from_value(
            json!({"url":"https://example.test/","method":"POST","headers":{"x-test":"yes"}}),
        )
        .unwrap();
        let (_, selected, _, _) = rules.prepare_with_files(req, &mut vec![]).unwrap();
        assert_eq!(selected.len(), 1);
        assert!(selected[0].display_only());
        let session = Session {
            id: "abc".into(),
            method: "POST".into(),
            url: "https://example.test/".into(),
            status: 200,
            request_body_complete: Some(true),
            response_body_complete: Some(true),
            ..Default::default()
        };
        let cache = LiveDetails::default();
        cache.publish(
            &session,
            [
                Some(Arc::from(&b"wire"[..])),
                Some(Arc::from(&b"cipher"[..])),
                None,
                None,
            ],
        );
        cache.schedule_display(
            &session,
            rules.clone(),
            selected.clone(),
            b"wire",
            None,
            1024,
        );
        cache.schedule_display(&session, rules, selected, b"wire", Some(b"cipher"), 1024);
        for (phase, wire, shown) in [
            (Phase::Request, "wire", "shown"),
            (Phase::Response, "cipher", "plain"),
        ] {
            let (view, _) = cache.display_detail(cache.get("abc", phase).unwrap()).await;
            let mut changed = cache.get("abc", phase).unwrap();
            changed.original.bytes = Some(b"before".to_vec());
            let (both, middle) = cache.apply_display(changed);
            assert_eq!(both.original.bytes.unwrap(), b"before");
            assert_eq!(middle.unwrap().bytes.unwrap(), wire.as_bytes());
            assert_eq!(view.bytes, shown.as_bytes());
            assert_eq!(view.original.bytes.unwrap(), wire.as_bytes());
            assert_eq!(cache.get("abc", phase).unwrap().bytes, wire.as_bytes());
        }
    }

    #[test]
    fn live_details_replaces_preview_and_keeps_exact_binary() {
        let cache = LiveDetails::default();
        let mut session = Session {
            id: "recent".into(),
            response_body: "preview".into(),
            ..Default::default()
        };
        cache.publish(&session, std::array::from_fn(|_| None));
        let preview = cache.get(&session.id, Phase::Response).unwrap();
        assert_eq!(preview.bytes, b"preview");
        assert!(preview.notice.is_some());
        assert!(
            cache
                .get_with_encoded_body(&session.id, Phase::Response, true)
                .is_none()
        );

        session.response_body_complete = Some(true);
        cache.publish(
            &session,
            [None, Some(Arc::from([0xff, 0, 0x20])), None, None],
        );
        let complete = cache.get(&session.id, Phase::Response).unwrap();
        assert_eq!(complete.bytes, [0xff, 0, 0x20]);
        assert!(complete.notice.is_none());
        cache.publish(&session, std::array::from_fn(|_| None));
        assert_eq!(
            cache.get(&session.id, Phase::Response).unwrap().bytes,
            [0xff, 0, 0x20]
        );

        cache.publish(
            &session,
            [
                None,
                Some(Arc::from(vec![0; MAX_BODY_BYTES + 1])),
                None,
                None,
            ],
        );
        assert!(cache.get(&session.id, Phase::Response).is_none());
        cache.remove(&session.id);
        assert!(cache.get(&session.id, Phase::Request).is_none());
    }

    #[test]
    fn live_details_preserves_content_encoding() {
        use std::io::Write;
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(b"text").unwrap();
        let encoded = gzip.finish().unwrap();
        let session = Session {
            id: "gzip".into(),
            response_headers: "content-encoding: gzip".into(),
            response_body_complete: Some(true),
            ..Default::default()
        };
        let cache = LiveDetails::default();
        cache.publish(
            &session,
            [None, Some(Arc::from(encoded.clone())), None, None],
        );
        assert_eq!(
            cache.get(&session.id, Phase::Response).unwrap().bytes,
            b"text"
        );
        assert_eq!(
            cache
                .get_with_encoded_body(&session.id, Phase::Response, true)
                .unwrap()
                .bytes,
            encoded
        );
    }
}
