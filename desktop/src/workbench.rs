use recho_core::native::Row;

fn request_target<'a>(row: &'a Row, original: Option<&'a str>) -> (&'a str, &'a str) {
    original
        .and_then(|line| line.split_once(' '))
        .unwrap_or((&row.method, &row.url))
}

pub(crate) fn raw_head(row: &Row, request: bool, original: Option<&str>, headers: &str) -> String {
    fn version(protocol: &str) -> &str {
        match protocol {
            "HTTP/2" => "HTTP/2.0",
            "HTTP/3" => "HTTP/3.0",
            _ => protocol,
        }
    }

    let (mut head, header_name, url) = if request {
        let (method, url) = request_target(row, original);
        (
            format!("{method} {url} {}", version(&row.protocol))
                .trim_end()
                .to_owned(),
            "host",
            url,
        )
    } else {
        let original = original.unwrap_or_default();
        let (protocol, status) = original
            .split_once(' ')
            .filter(|(protocol, _)| protocol.starts_with("HTTP/"))
            .unwrap_or((&row.protocol, original));
        let (code, phrase) = status.split_once(' ').unwrap_or((status, ""));
        let code = code.parse().unwrap_or(row.status);
        let line = if code == 0 {
            String::new()
        } else {
            let phrase = if phrase.is_empty() {
                http::StatusCode::from_u16(code)
                    .ok()
                    .and_then(|status| status.canonical_reason())
                    .unwrap_or_default()
            } else {
                phrase
            };
            format!("{} {code} {phrase}", version(protocol))
                .trim()
                .to_owned()
        };
        (line, "date", "")
    };
    let mut append = |line: &str| {
        if !head.is_empty() {
            head.push_str("\r\n");
        }
        head.push_str(line);
    };
    let preferred = headers.lines().enumerate().find(|(_, line)| {
        line.split_once(':')
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case(header_name))
    });
    if let Some((_, line)) = preferred {
        append(line);
    } else if request
        && let Ok(url) = url::Url::parse(url)
        && url.has_host()
    {
        let authority = &url[url::Position::BeforeHost..url::Position::AfterPort];
        append(&format!("host: {authority}"));
    }
    for (index, line) in headers.lines().enumerate() {
        if preferred.is_none_or(|(preferred, _)| index != preferred) {
            append(line);
        }
    }
    head
}

#[cfg(test)]
#[test]
fn raw_message_heads_place_host_and_date_after_start_lines() {
    let row = Row {
        method: "GET".into(),
        url: "https://[::1]:8443/path?q=1".into(),
        protocol: "HTTP/2".into(),
        status: 200,
        ..Default::default()
    };
    assert_eq!(
        raw_head(&row, true, None, "accept: */*"),
        "GET https://[::1]:8443/path?q=1 HTTP/2.0\r\nhost: [::1]:8443\r\naccept: */*"
    );
    assert_eq!(
        raw_head(
            &row,
            true,
            Some("POST https://original.test/"),
            "accept: */*\r\nHost: override.test"
        ),
        "POST https://original.test/ HTTP/2.0\r\nHost: override.test\r\naccept: */*"
    );
    assert_eq!(
        raw_head(
            &row,
            false,
            None,
            "set-cookie: a\r\ndate: now\r\nset-cookie: b"
        ),
        "HTTP/2.0 200 OK\r\ndate: now\r\nset-cookie: a\r\nset-cookie: b"
    );
    assert_eq!(
        raw_head(&row, false, Some("404"), ""),
        "HTTP/2.0 404 Not Found"
    );
    assert_eq!(
        raw_head(&row, false, Some("HTTP/1.1 418 Custom"), ""),
        "HTTP/1.1 418 Custom"
    );
}
