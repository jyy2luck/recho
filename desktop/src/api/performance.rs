use super::*;
use chrono::{DateTime, Local};

fn measured(timestamps: &[Option<i64>; 4], index: usize) -> Option<(i64, i64)> {
    let start = timestamps[0]?;
    let from = timestamps[index]?;
    let to = timestamps[index + 1]?;
    (from >= start && to >= from).then_some((from - start, to - from))
}
pub(super) fn size(bytes: Option<u64>) -> String {
    match bytes {
        None => "—".to_owned(),
        Some(n) if n < 1024 => format!("{n} B"),
        Some(n) if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.),
        Some(n) => format!("{:.1} MB", n as f64 / (1024. * 1024.)),
    }
}
fn sum(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a?.checked_add(b?)
}

pub(super) fn performance(r: &Value, c: Colors, cx: &Context<Api>) -> Div {
    let stamps: [Option<i64>; 4] = std::array::from_fn(|i| {
        DateTime::parse_from_rfc3339(text(&r["timestamps"][i]))
            .ok()
            .map(|d| d.timestamp_millis())
    });
    let timing = stamps[0]
        .and_then(DateTime::from_timestamp_millis)
        .map(|d| {
            d.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        });
    let label = |name: &'static str| {
        div()
            .flex_none()
            .w(px(114.))
            .text_color(c.muted)
            .child(tr(name))
    };
    let id = text(&r["request_id"]).to_owned();
    let mut pane = stack();
    for (name, value) in [
        ("请求 ID", id.as_str()),
        ("协议", text(&r["protocol"])),
        ("请求时间", timing.as_deref().unwrap_or_default()),
    ] {
        pane = pane.child(
            row()
                .child(label(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(if value.is_empty() { "—" } else { value }.to_owned()),
                )
                .when(name == "请求 ID" && !value.is_empty(), |line| {
                    let copy = id.clone();
                    line.child(
                        button("copy-id", "复制请求 ID", cx, move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        })
                        .ghost(),
                    )
                }),
        );
    }
    let heading = |name: &'static str, value: String| {
        row()
            .border_t_1()
            .border_color(c.line)
            .mt(px(6.))
            .pt(px(10.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().flex_1().child(tr(name)))
            .child(value)
    };
    let elapsed = stamps[3]
        .zip(stamps[0])
        .and_then(|(last, first)| u64::try_from(last - first).ok());
    let duration = r["duration"].as_u64().or(elapsed);
    let total = duration
        .unwrap_or_default()
        .max(elapsed.unwrap_or_default())
        .max(1) as f32;
    pane = pane.child(heading(
        "用时",
        duration.map_or_else(|| "—".into(), |n| format!("{n} ms")),
    ));
    for (name, index) in [
        ("DNS 解析", None),
        ("Socket 连接", None),
        ("TLS 握手", None),
        ("请求阶段", Some(0)),
        ("等待响应", Some(1)),
        ("接收响应", Some(2)),
    ] {
        let sample = index.and_then(|idx| measured(&stamps, idx));
        let track = div()
            .flex_1()
            .relative()
            .h(px(8.))
            .rounded(px(4.))
            .bg(c.chrome)
            .overflow_hidden()
            .when_some(sample, |track, (offset, duration)| {
                track.child(
                    div()
                        .absolute()
                        .h_full()
                        .left(relative((offset as f32 / total).min(1.)))
                        .w(relative((duration as f32 / total).min(1.)))
                        .min_w(px(1.))
                        .rounded(px(4.))
                        .bg(c.key),
                )
            });
        pane = pane.child(
            row().child(label(name)).child(track).child(
                div()
                    .w(px(88.))
                    .text_right()
                    .child(sample.map_or_else(|| "—".into(), |(_, n)| format!("{n} ms"))),
            ),
        );
    }
    let req_head = r["request_header_bytes"].as_u64();
    let req_body = r["request_body_bytes"].as_u64();
    let res_head = r["header_bytes"].as_u64();
    let res_body = r["body_bytes"].as_u64();
    let uploaded = sum(req_head, req_body);
    let downloaded = sum(res_head, res_body);
    pane = pane.child(heading("报文流量", size(sum(uploaded, downloaded))));
    for (name, count) in [
        ("上传", uploaded),
        ("请求头文本", req_head),
        ("请求体", req_body),
        ("下载", downloaded),
        ("响应头文本", res_head),
        ("响应体（传输）", res_body),
        ("响应体（解码）", r["decoded_body_bytes"].as_u64()),
    ] {
        pane = pane.child(
            row()
                .child(label(name))
                .child(div().flex_1().text_right().child(size(count))),
        );
    }
    pane
}

#[cfg(test)]
mod tests {
    use super::{measured, size, sum};
    #[test]
    fn missing_phase_and_negative_durations_are_not_fabricated() {
        let t = [Some(100), Some(101), Some(150), Some(157)];
        assert_eq!(measured(&t, 0), Some((0, 1)));
        assert_eq!(measured(&t, 1), Some((1, 49)));
        assert_eq!(measured(&t, 2), Some((50, 7)));
        assert_eq!(measured(&[Some(10), None, Some(20), Some(30)], 1), None);
        assert_eq!(measured(&[Some(10), Some(15), Some(14), Some(20)], 1), None);
        assert_eq!(size(sum(None, Some(42))), "—");
        assert_eq!(size(sum(Some(0), Some(0))), "0 B");
    }
}
