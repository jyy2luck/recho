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

impl LiveDetails {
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
        self.0.lock().unwrap().remove(id);
    }

    pub(crate) fn clear(&self) {
        *self.0.lock().unwrap() = Recent::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
