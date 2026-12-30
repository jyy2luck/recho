use super::{temporary::PreviewSetup, *};
use crate::{
    storage::{History, OriginalMessage, Session},
    text_rules::PreviewMatch,
    wire,
};

const MAX_EVALUATED: usize = 2_000;
const MAX_REPORTED: usize = 100;
const MAX_REPORT_BYTES: usize = 2 * 1024 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_BODY_BUDGET: usize = 16 * MAX_BODY_BYTES;
const MAX_DISPLAY_BYTES: usize = 2_048;

struct Evidence {
    request: Option<RequestData>,
    response: Option<ResponseData>,
    skipped: BTreeSet<&'static str>,
}

struct Simulation {
    request: RequestData,
    response: Option<ResponseData>,
    changes: Vec<RuleChange>,
    skipped: BTreeSet<&'static str>,
}

impl Rules {
    pub(crate) async fn run_rule_preview(
        self: &Arc<Self>,
        history: &Mutex<History>,
        input: &Value,
    ) -> Result<Value> {
        let source = input["source"]
            .as_str()
            .ok_or_else(|| Error::bad("Missing rule draft text"))?;
        let mut captures = history.lock().unwrap().test_sessions(
            "records",
            &json!({"id":input["sessionId"],"publicOnly":input["publicOnly"] == true}),
        )?;
        let setup = self.prepare_rule_preview(source, input["sourceName"].as_str())?;
        let missing = captures["missingCount"].as_u64().unwrap_or_default() as usize;
        let rows = captures["records"].as_array_mut().unwrap();
        let total = rows.len() + missing;
        let evaluated = rows.len().min(MAX_EVALUATED);
        let mut output = Vec::new();
        let mut omitted = rows.len() - evaluated;
        let mut bytes = 0;
        let mut budget = MAX_BODY_BUDGET;
        let mut hits = 0;
        let mut overlaps = 0;
        let mut conflicts = 0;
        let mut skipped_count = 0;
        for record in rows.drain(..evaluated) {
            let id = record["id"].as_str().unwrap();
            let mut evidence = load_evidence(history, id, &mut budget, &setup);
            let mut matched = Vec::new();
            let mut actual = None;
            let mut hit = false;
            let mut overlap = false;
            let mut conflict_fields = BTreeSet::new();
            if let Some(request) = evidence.request.as_ref() {
                if !setup.candidate.preview_draft_matches(
                    request,
                    &setup.draft,
                    setup.settings.rewrite_enabled,
                    true,
                ) {
                    continue;
                }
                let original_url = parse_url(&request.url)?;
                let can_select = request.body.is_some()
                    || request.binary_body.is_some()
                    || !(setup.candidate.needs_filter_body(&original_url)
                        || setup.legacy.iter().any(|rule| {
                            rule.enabled
                                && rule
                                    .compiled_scripts
                                    .iter()
                                    .any(|line| line.needs_body(&original_url))
                        }));
                if can_select {
                    matched = setup
                        .candidate
                        .preview_matches(request, setup.settings.rewrite_enabled);
                    hit = matched.iter().any(|line| is_draft(line, &setup.draft));
                    if hit {
                        for line in &matched {
                            evidence.skipped.extend(&line.skipped);
                        }
                        let existing_text =
                            matched.iter().any(|line| !is_draft(line, &setup.draft));
                        let baseline = if existing_text || !setup.legacy.is_empty() {
                            Some(
                                self.simulate_preview(
                                    &setup.base,
                                    &setup.legacy,
                                    &setup.settings,
                                    &evidence,
                                )
                                .await,
                            )
                        } else {
                            None
                        };
                        overlap = matched.len() > 1
                            || setup.legacy.iter().any(|rule| rule.matches(request))
                            || baseline
                                .as_ref()
                                .and_then(|run| run.as_ref().ok())
                                .is_some_and(|baseline| {
                                    !baseline.changes.is_empty() || !baseline.skipped.is_empty()
                                });
                        match self
                            .simulate_preview(
                                &setup.candidate,
                                &setup.legacy,
                                &setup.settings,
                                &evidence,
                            )
                            .await
                        {
                            Ok(simulation) => {
                                if overlap {
                                    conflict_fields = assignment_conflicts(&matched, &setup.draft);
                                    if let Some(Ok(baseline)) = baseline {
                                        conflict_fields.extend(overwritten_fields(
                                            &evidence,
                                            &baseline,
                                            &simulation,
                                        ));
                                    }
                                }
                                evidence.skipped.extend(&simulation.skipped);
                                actual = Some(simulation);
                            }
                            Err(_) => {
                                evidence.skipped.insert("cannotSimulate");
                            }
                        }
                    }
                } else {
                    evidence.skipped.insert("requestBodyNeededForMatch");
                }
            }
            let conflict = !conflict_fields.is_empty();
            hits += usize::from(hit);
            overlaps += usize::from(overlap);
            conflicts += usize::from(conflict);
            skipped_count += usize::from(!evidence.skipped.is_empty());
            if !hit && evidence.skipped.is_empty() {
                continue;
            }
            let changes = actual
                .as_ref()
                .map_or(&[][..], |value| value.changes.as_slice());
            let steps = preview_steps(changes, &matched, &setup.draft);
            let item = json!({
                "id":id, "method":record["method"], "url":record["url"],
                "hit":hit, "overlap":overlap, "conflict":conflict,
                "conflictFields":conflict_fields, "skippedReasons":evidence.skipped,
                "original":{
                    "request":evidence.request.as_ref().map(request_view),
                    "response":evidence.response.as_ref().map(response_view),
                },
                "preview":actual.as_ref().map(|actual| json!({
                    "request":request_view(&actual.request),
                    "response":actual.response.as_ref().map(response_view),
                })),
                "changes":changes,
                "steps":steps,
            });
            let size = serde_json::to_vec(&item)?.len();
            if output.len() < MAX_REPORTED && size <= MAX_REPORT_BYTES - bytes {
                bytes += size;
                output.push(item);
            } else {
                omitted += 1;
            }
        }

        let preview_id = if input["register"] == false {
            None
        } else {
            Some(self.complete_rule_preview(setup)?)
        };
        Ok(json!({
            "previewId":preview_id,
            "total":total,
            "evaluatedCount":evaluated,
            "missingCount":missing,
            "hitCount":hits,
            "overlapCount":overlaps,
            "conflictCount":conflicts,
            "skippedCount":skipped_count,
            "omittedRecordCount":omitted,
            "records":output,
        }))
    }

    async fn simulate_preview(
        self: &Arc<Self>,
        files: &Compiled,
        legacy: &[Rule],
        settings: &crate::settings::Settings,
        evidence: &Evidence,
    ) -> Result<Simulation> {
        let original = evidence.request.as_ref().unwrap();
        let mut request = original.clone();
        let mut changes = Vec::new();
        let mut skipped = BTreeSet::new();
        let mut resolved = files.resolve_enabled(&request, settings.rewrite_enabled);
        let script_url = Self::script_url(legacy, &request);
        let redirected = resolved.rewrite_url(&mut request, &mut changes)?;
        let (mut request, mut selected) = Self::prepare_legacy(
            legacy.to_vec(),
            request,
            &mut changes,
            redirected,
            script_url,
        )?;
        if !settings.breakpoint_enabled {
            resolved.scripts.retain(|rule| {
                !rule
                    .script_operations()
                    .any(|operation| operation == "breakpoint")
            });
        }
        selected.append(&mut resolved.scripts);
        for rule in &mut selected {
            if rule.display_only() {
                skipped.insert("displayScript");
            }
            for (response, action) in [(false, &mut rule.request), (true, &mut rule.response)] {
                if let Some(action) = action {
                    sanitize(action, response, evidence, &mut skipped);
                }
            }
        }
        if request.body.is_none() && request.binary_body.is_none() {
            if resolved.replaces_request_body() || resolved.needs_body_edit(false) {
                skipped.insert("requestBodyUnavailable");
            }
            resolved.preview_without_body(false);
        }
        resolved.rewrite_request_body(&mut request, &mut changes);
        let mut context = json!({});
        let (mut request, mock) = self
            .apply_request_flow(request, &selected, &mut context, &mut changes)
            .await?;
        resolved.rewrite_headers(false, &mut request.headers, &mut changes);
        resolved.modify_request(&mut request, &mut changes)?;
        normalize_rewritten_body(
            &mut request.headers,
            message_body(request.body.as_deref(), request.binary_body.as_deref()),
            message_body(original.body.as_deref(), original.binary_body.as_deref()),
        );
        let mut response = if resolved.preview_requires_local_file() {
            skipped.insert("localFile");
            None
        } else {
            let mock = resolved
                .take_direct(&mut changes, MAX_BODY_BYTES)
                .await?
                .or(mock);
            if mock.is_none()
                && (request.url != original.url
                    || request.method != original.method
                    || resolved.host.is_some())
            {
                skipped.insert("upstreamNotReplayed");
            }
            mock.or_else(|| evidence.response.clone())
        };
        if let Some(response) = response.as_mut() {
            let original = response.clone();
            let known = response.body.is_some() || response.binary_body.is_some();
            if !known {
                if resolved.replaces_response_body() || resolved.needs_body_edit(true) {
                    skipped.insert("responseBodyUnavailable");
                }
                resolved.preview_without_body(true);
            }
            *response = self
                .apply_response_flow(
                    &request,
                    response.clone(),
                    &selected,
                    &mut context,
                    &mut changes,
                )
                .await?;
            resolved.rewrite_headers(true, &mut response.headers, &mut changes);
            resolved.rewrite_status(response, &mut changes);
            let allow_body = evidence.request.as_ref().unwrap().method != "HEAD"
                && !matches!(response.status, 204 | 205 | 304);
            if allow_body {
                resolved.rewrite_body(response, &mut changes);
            }
            resolved.modify_response(response, allow_body, &mut changes)?;
            normalize_rewritten_body(
                &mut response.headers,
                message_body(response.body.as_deref(), response.binary_body.as_deref()),
                message_body(original.body.as_deref(), original.binary_body.as_deref()),
            );
            if !allow_body {
                response.body = Some(String::new());
                response.binary_body = None;
                if response.status == 204 {
                    response.headers.remove("content-length");
                } else if response.status == 205 {
                    response.headers.insert("content-length".into(), json!("0"));
                }
            }
        }
        Ok(Simulation {
            request,
            response,
            changes,
            skipped,
        })
    }
}

fn sanitize(
    action: &mut Action,
    response: bool,
    evidence: &Evidence,
    skipped: &mut BTreeSet<&'static str>,
) {
    if action.script().is_some() || action.python().is_some() {
        skipped.insert("script");
    }
    if action.breakpoint == Some(true) {
        skipped.insert("breakpoint");
    }
    if action.body_file.take().is_some() {
        skipped.insert("localFile");
    }
    action.script = None;
    action.resolved.script = None;
    action.python = None;
    action.resolved.python = None;
    action.breakpoint = None;
    let body_known = if response {
        evidence
            .response
            .as_ref()
            .is_some_and(|res| res.body.is_some() || res.binary_body.is_some())
    } else {
        evidence
            .request
            .as_ref()
            .is_some_and(|req| req.body.is_some() || req.binary_body.is_some())
    };
    if !body_known && action.rewrites_body() {
        skipped.insert(if response {
            "responseBodyUnavailable"
        } else {
            "requestBodyUnavailable"
        });
        action.body = None;
        action.resolved.body = None;
        action.replace = None;
        action.body_replacements = None;
        if let Some(edits) = action.edits.as_mut() {
            edits.retain(|edit| edit.r#type != "body");
        }
    }
}

fn normalize_rewritten_body(headers: &mut Headers, body: &[u8], original: &[u8]) {
    if body != original {
        headers.remove("content-encoding");
        headers.insert("content-length".into(), json!(body.len().to_string()));
    }
}

fn is_draft(line: &PreviewMatch<'_>, draft: &RuleFile) -> bool {
    line.source.file == draft.name && line.source.group == draft.group
}

fn assignment_conflicts(matches: &[PreviewMatch<'_>], draft: &RuleFile) -> BTreeSet<String> {
    let mut fields = BTreeSet::new();
    for pending in matches.iter().filter(|line| is_draft(line, draft)) {
        for live in matches.iter().filter(|line| line.source != pending.source) {
            for (field, value) in &pending.assignments {
                if live
                    .assignments
                    .get(field)
                    .is_some_and(|other| other != value)
                {
                    fields.insert(field.clone());
                }
            }
        }
    }
    fields
}

fn overwritten_fields(
    original: &Evidence,
    base: &Simulation,
    candidate: &Simulation,
) -> BTreeSet<String> {
    let mut previous = BTreeSet::new();
    let mut overwritten = BTreeSet::new();
    if let Some(request) = &original.request {
        request_fields(request, &base.request, &mut previous);
        request_fields(&base.request, &candidate.request, &mut overwritten);
    }
    if let Some((before, (base, candidate))) = original
        .response
        .as_ref()
        .zip(base.response.as_ref().zip(candidate.response.as_ref()))
    {
        response_fields(before, base, &mut previous);
        response_fields(base, candidate, &mut overwritten);
    }
    previous.intersection(&overwritten).cloned().collect()
}

fn request_fields(before: &RequestData, after: &RequestData, output: &mut BTreeSet<String>) {
    if before.method != after.method {
        output.insert("request.method".into());
    }
    if before.url != after.url {
        let parsed = parse_url(&before.url).ok().zip(parse_url(&after.url).ok());
        if let Some((mut left, mut right)) = parsed {
            let params = |url: &url::Url| {
                let mut params = BTreeMap::<String, Vec<String>>::new();
                for (name, value) in url.query_pairs() {
                    params
                        .entry(name.into_owned())
                        .or_default()
                        .push(value.into_owned());
                }
                params
            };
            let left_params = params(&left);
            let right_params = params(&right);
            for key in left_params.keys().chain(right_params.keys()) {
                if left_params.get(key) != right_params.get(key) {
                    output.insert(format!("request.query/{key}"));
                }
            }
            left.set_query(None);
            right.set_query(None);
            if left != right {
                output.insert("request.url".into());
            }
        }
    }
    header_fields("request", &before.headers, &after.headers, output);
    body_fields(
        "request.body",
        before.body.as_deref(),
        after.body.as_deref(),
        output,
    );
}

fn response_fields(before: &ResponseData, after: &ResponseData, output: &mut BTreeSet<String>) {
    if before.status != after.status {
        output.insert("response.status".into());
    }
    header_fields("response", &before.headers, &after.headers, output);
    body_fields(
        "response.body",
        before.body.as_deref(),
        after.body.as_deref(),
        output,
    );
}

fn header_fields(phase: &str, before: &Headers, after: &Headers, output: &mut BTreeSet<String>) {
    for name in before.keys().chain(after.keys()) {
        if matches!(
            name.as_str(),
            "content-length" | "content-encoding" | "transfer-encoding"
        ) {
            continue;
        }
        let changed = after.get(name).map_or_else(
            || before.contains_key(name),
            |after| header_changed(before.get(name), after),
        );
        if changed {
            output.insert(format!("{phase}.headers/{name}"));
        }
    }
}

fn body_fields(
    path: &str,
    before: Option<&str>,
    after: Option<&str>,
    output: &mut BTreeSet<String>,
) {
    if before == after {
        return;
    }
    if let Some((before, after)) = before
        .and_then(|body| serde_json::from_str::<Value>(body).ok())
        .zip(after.and_then(|body| serde_json::from_str::<Value>(body).ok()))
    {
        value_fields(path, Some(&before), Some(&after), output);
    }
}

fn value_fields(
    path: &str,
    before: Option<&Value>,
    after: Option<&Value>,
    output: &mut BTreeSet<String>,
) {
    if before == after || output.len() >= 256 {
        return;
    }
    if let (Some(Value::Object(before)), Some(Value::Object(after))) = (before, after) {
        for name in before.keys().chain(after.keys()) {
            let path = format!("{path}/{}", name.replace('~', "~0").replace('/', "~1"));
            value_fields(&path, before.get(name), after.get(name), output);
        }
    } else {
        output.insert(path.to_owned());
    }
}

fn preview_steps(
    changes: &[RuleChange],
    matched: &[PreviewMatch<'_>],
    draft: &RuleFile,
) -> Vec<Value> {
    let name =
        |line: &PreviewMatch<'_>| format!("{} · 第 {} 行", line.source.file, line.source.line);
    let names = matched
        .iter()
        .map(|line| (name(line), line))
        .collect::<BTreeMap<_, _>>();
    let mut items = changes
        .iter()
        .map(|change| {
            json!({
                "rule":change.name,"name":change.name,
                "phase":if change.response { "response" } else { "request" },
                "parts":change.parts,
                "state":"applied",
                "draft":names.get(&change.name).is_some_and(|line| is_draft(line, draft)),
            })
        })
        .collect::<Vec<_>>();
    for line in matched {
        let name = name(line);
        if !changes.iter().any(|change| change.name == name) {
            items.push(json!({"rule":name,"name":name,"phase":"match",
                "state":"matched","draft":is_draft(line, draft),"parts":[],"operations":line.operations}));
        }
    }
    items
}

fn load_evidence(
    history: &Mutex<History>,
    id: &str,
    budget: &mut usize,
    setup: &PreviewSetup,
) -> Evidence {
    let history = history.lock().unwrap();
    let mut skipped = BTreeSet::new();
    let Ok(Some(session)) = history.get(id) else {
        return Evidence {
            request: None,
            response: None,
            skipped: BTreeSet::from(["captureUnavailable"]),
        };
    };
    let mut request = request_original(&session);
    let mut response = None;
    if let Some(request) = &mut request {
        if setup.candidate.preview_draft_matches(
            request,
            &setup.draft,
            setup.settings.rewrite_enabled,
            true,
        ) {
            (request.body, request.binary_body) = original_body(
                &history,
                &session,
                false,
                &session.original_request,
                &request.headers,
                budget,
                &mut skipped,
            );
            if request.body.is_none() && request.binary_body.is_none() {
                skipped.insert("requestBodyUnavailable");
            }
            if setup.candidate.preview_draft_matches(
                request,
                &setup.draft,
                setup.settings.rewrite_enabled,
                false,
            ) {
                response = response_original(&history, &session, budget, &mut skipped);
            }
        }
    } else {
        skipped.insert("originalRequestUnavailable");
    }
    Evidence {
        request,
        response,
        skipped,
    }
}

fn changed(session: &Session, response: bool, part: RulePart) -> bool {
    session
        .rule_changes
        .iter()
        .any(|change| change.response == response && change.parts.contains(&part))
}

fn request_original(session: &Session) -> Option<RequestData> {
    let original = &session.original_request;
    let (mut method, mut url) = (session.method.clone(), session.url.clone());
    if let Some(line) = &original.start_line {
        let mut fields = line.split_whitespace();
        method = fields.next()?.to_owned();
        let target = fields.next()?;
        url = if target.starts_with('/') {
            parse_url(&url).ok()?.join(target).ok()?.to_string()
        } else {
            target.to_owned()
        };
    } else if changed(session, false, RulePart::StartLine) {
        return None;
    }
    parse_url(&url).ok()?;
    let headers = original_headers(session, false, original)?;
    Some(RequestData {
        method,
        url,
        headers,
        body: None,
        binary_body: None,
    })
}

fn response_original(
    history: &History,
    session: &Session,
    budget: &mut usize,
    skipped: &mut BTreeSet<&'static str>,
) -> Option<ResponseData> {
    let result = (|| {
        let original = &session.original_response;
        let status = if let Some(line) = &original.start_line {
            line.split_whitespace()
                .find_map(|part| part.parse::<u16>().ok())
                .filter(|status| (100..=599).contains(status))?
        } else if changed(session, true, RulePart::StartLine) || session.status == 0 {
            return None;
        } else {
            session.status
        };
        let headers = original_headers(session, true, original)?;
        let (body, binary_body) =
            original_body(history, session, true, original, &headers, budget, skipped);
        if body.is_none() && binary_body.is_none() {
            skipped.insert("responseBodyUnavailable");
        }
        Some(ResponseData {
            status,
            headers,
            body,
            binary_body,
        })
    })();
    if result.is_none() {
        skipped.insert("originalResponseUnavailable");
    }
    result
}

fn original_headers(
    session: &Session,
    response: bool,
    original: &OriginalMessage,
) -> Option<Headers> {
    let headers = if let Some(headers) = &original.headers {
        headers
    } else if changed(session, response, RulePart::Headers) {
        return None;
    } else if response {
        &session.response_headers
    } else {
        &session.request_headers
    };
    wire::parse_headers(headers).ok()
}

fn original_body(
    history: &History,
    session: &Session,
    response: bool,
    original: &OriginalMessage,
    headers: &Headers,
    budget: &mut usize,
    skipped: &mut BTreeSet<&'static str>,
) -> (Option<String>, Option<Vec<u8>>) {
    let use_original = original.body_complete.is_some()
        || original.body_notice.is_some()
        || original.body_preview.is_some();
    if use_original && original.body_complete != Some(true)
        || !use_original && changed(session, response, RulePart::Body)
    {
        return (None, None);
    }
    let Ok(size) = history.body_size(session, response, use_original) else {
        return (None, None);
    };
    if size > MAX_BODY_BYTES || size > *budget {
        skipped.insert(if size > MAX_BODY_BYTES {
            "bodyTooLarge"
        } else {
            "bodyBudget"
        });
        return (None, None);
    }
    let bytes = if use_original {
        history.original_body(session, response).ok().flatten()
    } else {
        history
            .session_body(session, response)
            .ok()
            .map(|(body, _)| body)
    };
    let Some(bytes) = bytes else {
        return (None, None);
    };
    let limit = (*budget).min(MAX_BODY_BYTES);
    if bytes.len() > limit {
        *budget = budget.saturating_sub(bytes.len());
        skipped.insert(if bytes.len() > MAX_BODY_BYTES {
            "bodyTooLarge"
        } else {
            "bodyBudget"
        });
        return (None, None);
    }
    match wire::script_body(&bytes, headers, limit) {
        Ok((text, binary)) => {
            let size = message_body(text.as_deref(), binary.as_deref())
                .len()
                .max(bytes.len());
            *budget -= size;
            (text, binary)
        }
        Err(error) => {
            if error.status == 413 {
                skipped.insert(if limit == MAX_BODY_BYTES {
                    "bodyTooLarge"
                } else {
                    "bodyBudget"
                });
            }
            *budget = budget.saturating_sub(limit);
            (None, None)
        }
    }
}

fn request_view(request: &RequestData) -> Value {
    let mut view = body_view(
        &request.headers,
        request.body.as_deref(),
        request.binary_body.as_deref(),
    );
    view["method"] = json!(request.method);
    view["url"] = json!(request.url);
    view
}

fn response_view(response: &ResponseData) -> Value {
    let mut view = body_view(
        &response.headers,
        response.body.as_deref(),
        response.binary_body.as_deref(),
    );
    view["status"] = json!(response.status);
    view
}

fn body_view(headers: &Headers, body: Option<&str>, binary: Option<&[u8]>) -> Value {
    let prefix = |value: &str| {
        value[..value.floor_char_boundary(value.len().min(MAX_DISPLAY_BYTES))].to_owned()
    };
    let headers = wire::header_text(headers);
    json!({
        "headers":prefix(&headers),
        "headersTruncated":headers.len() > MAX_DISPLAY_BYTES,
        "body":body.map(prefix),
        "bodyTruncated":body.is_some_and(|body| body.len() > MAX_DISPLAY_BYTES),
        "bodyAvailable":body.is_some() || binary.is_some(),
        "bodyEncoding":if binary.is_some() { "binary" } else { "utf8" },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Recording;

    fn capture(history: &Arc<Mutex<History>>, path: &str, rewritten: bool) -> String {
        let mut recording = Recording::new_hidden(
            history.clone(),
            "proxy",
            "GET",
            &format!("http://example.test/{path}"),
            Headers::new(),
            1024,
            false,
        );
        recording.session.status = 200;
        recording
            .response_headers
            .insert("content-type".into(), json!("application/json"));
        recording.session.response_headers = wire::header_text(&recording.response_headers);
        recording.response.add(br#"{"code":0}"#);
        if rewritten {
            recording.session.rule_changes.push(RuleChange {
                name: "Earlier rewrite".into(),
                script: false,
                response: true,
                parts: vec![RulePart::Body],
            });
        }
        recording.finish(None).id
    }

    fn setup() -> (tempfile::TempDir, Arc<Rules>, Arc<Mutex<History>>, Value) {
        let directory = tempfile::tempdir().unwrap();
        let rules = Rules::open(directory.path(), 1000, 1000);
        let history = Arc::new(Mutex::new(History::open(directory.path(), 200).unwrap()));
        let id = history
            .lock()
            .unwrap()
            .test_sessions("start", &json!({}))
            .unwrap()["id"]
            .clone();
        (directory, rules, history, id)
    }

    #[tokio::test]
    async fn rule_preview_keeps_status_separate_and_exposes_precedence_conflicts() {
        let (_directory, rules, history, id) = setup();
        let saved = rules.get_files();
        rules.set_files(json!({
            "enabled":true,
            "files":[{"name":"Baseline","text":"example.test/orders resHeaders://x-baseline=yes\nexample.test/overlap replaceStatus://401"}],
            "expected":{"enabled":saved["enabled"],"files":saved["files"]},
        })).unwrap();
        rules
            .set_values(
                json!([{"id":"script-source","name":"previewScript","kind":"javascript",
            "text":"response.body = '{\"executed\":true}';"}]),
                &json!([]),
            )
            .unwrap();
        let before = rules.get_files();
        let order = capture(&history, "orders", false);
        let overlapping = capture(&history, "overlap", false);
        capture(&history, "unaffected", false);
        history
            .lock()
            .unwrap()
            .test_sessions("stop", &json!({"id":id}))
            .unwrap();

        let result = rules
            .run_rule_preview(
                &history,
                &json!({
                    "sessionId":id,"register":false,
                    "source":concat!(
                        "example.test/orders resMerge://({\"code\":500})\n",
                        "example.test/orders resScript://{previewScript}\n",
                        "example.test/overlap replaceStatus://500",
                    ),
                }),
            )
            .await
            .unwrap();
        assert_eq!(result["previewId"], Value::Null);
        assert_eq!(result["total"], 3);
        assert_eq!(result["hitCount"], 2);
        assert_eq!(result["overlapCount"], 2);
        assert_eq!(result["conflictCount"], 1);
        let reports = result["records"].as_array().unwrap();
        let order = reports.iter().find(|report| report["id"] == order).unwrap();
        assert_eq!(order["original"]["response"]["status"], 200);
        assert_eq!(order["preview"]["response"]["status"], 200);
        assert_eq!(order["original"]["response"]["body"], r#"{"code":0}"#);
        assert_eq!(order["preview"]["response"]["body"], r#"{"code":500}"#);
        assert_eq!(order["conflict"], false);
        assert_eq!(order["skippedReasons"], json!(["script"]));
        let overlap = reports
            .iter()
            .find(|report| report["id"] == overlapping)
            .unwrap();
        assert_eq!(overlap["conflictFields"], json!(["response.status"]));
        assert_eq!(overlap["preview"]["response"]["status"], 401);
        assert_eq!(rules.get_files(), before);
        assert_eq!(
            history
                .lock()
                .unwrap()
                .body(order["id"].as_str().unwrap(), "response")
                .unwrap()
                .0,
            br#"{"code":0}"#
        );
    }

    #[tokio::test]
    async fn rule_preview_does_not_use_rewritten_body_as_original_evidence() {
        let (_directory, rules, history, id) = setup();
        let evidence = capture(&history, "missing-original", true);
        let result = rules.run_rule_preview(&history, &json!({
            "sessionId":id, "source":"example.test/missing-original resMerge://({\"code\":500})",
        })).await.unwrap();
        assert!(result["previewId"].is_string());
        assert_eq!(result["hitCount"], 1);
        assert_eq!(result["skippedCount"], 1);
        let report = &result["records"][0];
        assert_eq!(report["id"], evidence);
        assert_eq!(report["original"]["response"]["bodyAvailable"], false);
        assert_eq!(report["preview"]["response"]["bodyAvailable"], false);
        assert_eq!(report["skippedReasons"], json!(["responseBodyUnavailable"]));
    }

    #[tokio::test]
    async fn rule_preview_bounds_the_original_body_by_its_stored_size() {
        let (directory, rules, history, id) = setup();
        let evidence = capture(&history, "oversized", true);
        {
            let mut store = history.lock().unwrap();
            let mut session = store.get(&evidence).unwrap().unwrap();
            session.original_response.body_complete = Some(true);
            store.save(&session);
        }
        let db =
            rusqlite::Connection::open(directory.path().join(crate::storage::HISTORY_DATABASE))
                .unwrap();
        db.execute(
            "INSERT INTO capture_bodies(session_id, phase, body, codec, original_len)
             VALUES (?1, 'original-response', X'', 0, ?2)",
            rusqlite::params![evidence, MAX_BODY_BYTES + 1],
        )
        .unwrap();
        let result = rules.run_rule_preview(&history, &json!({
            "sessionId":id, "source":"example.test/oversized resMerge://({\"code\":500})", "register":false,
        })).await.unwrap();
        let record = &result["records"][0];
        assert_eq!(record["id"], evidence);
        assert_eq!(record["original"]["response"]["bodyAvailable"], false);
        assert_eq!(record["preview"]["response"]["bodyAvailable"], false);
        assert_eq!(
            record["skippedReasons"],
            json!(["bodyTooLarge", "responseBodyUnavailable"])
        );
    }
}
