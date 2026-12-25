use super::*;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use regex::Regex;
use std::fmt::Write as _;

fn url(text: &str, mode: usize) -> Result<String, String> {
    let reserved = b";,/?:@&=+$#";
    if mode % 2 == 0 {
        let mut result = String::new();
        for b in text.bytes() {
            if b.is_ascii_alphanumeric()
                || b"-_.!~*'()".contains(&b)
                || (mode == 2 && reserved.contains(&b))
            {
                result.push(b as char);
            } else {
                let _ = write!(result, "%{b:02X}");
            }
        }
        return Ok(result);
    }
    let mut bytes = text.as_bytes();
    let mut out = Vec::new();
    while !bytes.is_empty() {
        if bytes[0] != b'%' {
            out.push(bytes[0]);
            bytes = &bytes[1..];
            continue;
        }
        let b = bytes
            .get(1..3)
            .and_then(|v| std::str::from_utf8(v).ok())
            .filter(|x| x.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|v| u8::from_str_radix(v, 16).ok())
            .ok_or("URL 转义格式错误")?;
        if mode == 3 && reserved.contains(&b) {
            out.extend_from_slice(&bytes[..3]);
        } else {
            out.push(b);
        }
        bytes = &bytes[3..];
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

fn unicode(text: &str) -> Result<String, String> {
    let re = Regex::new(r"(?i)\\\\|\\u(?:\{([a-f0-9]{1,6})\}|([a-f0-9]{4}))").unwrap();
    let mut offset = 0;
    let mut units = Vec::new();
    for cap in re.captures_iter(text) {
        let m = cap.get(0).unwrap();
        units.extend(text[offset..m.start()].encode_utf16());
        if let Some(point) = cap.get(1) {
            let cp = u32::from_str_radix(point.as_str(), 16).unwrap();
            let ch = char::from_u32(cp).ok_or("Unicode 码位无效")?;
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
        } else if let Some(unit) = cap.get(2) {
            units.push(u16::from_str_radix(unit.as_str(), 16).unwrap());
        } else {
            units.extend(m.as_str().encode_utf16());
        }
        offset = m.end();
    }
    units.extend(text[offset..].encode_utf16());
    String::from_utf16(&units).map_err(|e| e.to_string())
}

fn xml(text: &str, pretty: bool) -> Result<String, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let mut changes = vec![];
    let mut todo = vec![(root, 0, false)];
    while let Some((node, depth, inherited)) = todo.pop() {
        if depth > 128 {
            return Err("XML 层级过深".into());
        }
        let preserve = match node.attribute(("http://www.w3.org/XML/1998/namespace", "space")) {
            Some("preserve") => true,
            Some("default") => false,
            _ => inherited,
        };
        let mut has_element = false;
        let mut mixed = preserve;
        for child in node.children() {
            if child.is_element() {
                has_element = true;
                todo.push((child, depth + 1, preserve));
            }
            if child.is_text() && !text[child.range()].trim().is_empty() {
                mixed = true;
            }
        }
        if mixed || !has_element {
            continue;
        }
        let mut start = None;
        for child in node.children() {
            let range = child.range();
            if child.is_text() {
                start.get_or_insert(range.start);
            } else {
                changes.push((start.unwrap_or(range.start)..range.start, depth + 1));
                start = Some(range.end);
            }
        }
        if let Some(start) = start {
            changes.push((start..node.last_child().unwrap().range().end, depth));
        }
    }
    changes.sort_unstable_by_key(|(r, _)| r.start);
    let mut out = String::new();
    let mut pos = 0;
    for (r, depth) in changes {
        out.push_str(&text[pos..r.start]);
        pos = r.end;
        if pretty {
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
        }
        if out.len() > 16 * 1024 * 1024 {
            return Err("XML 结果超过 16 MiB".into());
        }
    }
    out.push_str(&text[pos..]);
    Ok(out)
}

fn hex(text: &str, mode: usize) -> Result<String, String> {
    let digits = |b: &[u8]| {
        b.iter()
            .map(|n| format!("{n:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    if mode == 1 {
        return Ok(digits(text.as_bytes()));
    }
    let src = text.split_whitespace().collect::<String>();
    if src.len() % 2 != 0 || !src.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(tr("Hex 需要成对的十六进制数字").into());
    }
    let bytes = (0..src.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&src[i..i + 2], 16).unwrap())
        .collect::<Vec<_>>();
    if mode == 2 {
        return String::from_utf8(bytes).map_err(|e| e.to_string());
    }
    Ok(bytes
        .chunks(16)
        .enumerate()
        .map(|(i, chunk)| {
            let ascii = chunk
                .iter()
                .map(|&b| {
                    if (32..127).contains(&b) {
                        b as char
                    } else {
                        '.'
                    }
                })
                .collect::<String>();
            format!("{:08x}  {:47}  {}", i * 16, digits(chunk), ascii)
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn timestamp(text: &str, mode: usize) -> Result<String, String> {
    let value = text.trim();
    let time = match mode {
        0 => Some(Utc::now()),
        1 | 2 => {
            let n = value.parse::<f64>().map_err(|_| tr("请输入有效的时间戳"))?
                * if mode == 1 { 1000. } else { 1. };
            if !n.is_finite() || value.contains(['e', 'E']) {
                return Err(tr("请输入有效的时间戳").into());
            }
            DateTime::from_timestamp_millis(n as i64)
        }
        _ => DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|v| v.to_utc())
            .or_else(|| {
                NaiveDateTime::parse_from_str(&value.replace('T', " "), "%Y-%m-%d %H:%M:%S%.f")
                    .ok()
                    .and_then(|n| Local.from_local_datetime(&n).earliest())
                    .map(|v| v.to_utc())
            })
            .or_else(|| {
                NaiveDate::parse_from_str(value, "%Y-%m-%d")
                    .ok()
                    .and_then(|d| d.and_hms_opt(0, 0, 0))
                    .map(|v| v.and_utc())
            }),
    }
    .ok_or(tr("请输入有效的日期或时间戳"))?;
    Ok(format!(
        "{}{}\n{}{}\n{}{}\nUTC    {}",
        tr("秒     "),
        time.timestamp_millis() as f64 / 1000.,
        tr("毫秒   "),
        time.timestamp_millis(),
        tr("本地   "),
        time.with_timezone(&Local),
        time.to_rfc3339_opts(SecondsFormat::Millis, true)
    ))
}

pub(super) fn regex_task(
    text: &str,
    pattern: &str,
    flags: &str,
    replacement: Option<&str>,
) -> Result<String, String> {
    const LIMIT: usize = 512 * 1024;
    if text.len() > LIMIT || pattern.len() > 4096 || replacement.is_some_and(|v| v.len() > 4096) {
        return Err("测试文本最多 512 KiB，表达式和替换文本各最多 4096 字符".into());
    }
    if flags
        .char_indices()
        .any(|(i, f)| !"gimsu".contains(f) || flags[..i].contains(f))
    {
        return Err("标志支持 g、i、m、s、u".into());
    }
    let re = regex::RegexBuilder::new(pattern)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .build()
        .map_err(|e| e.to_string())?;
    let mut out = String::new();
    let mut pos = 0;
    let mut index = 0;
    for (i, cap) in re.captures_iter(text).enumerate() {
        let m = cap.get(0).unwrap();
        if i >= 2000 || out.len() > LIMIT {
            if replacement.is_some() {
                return Err("匹配结果太多，请缩小范围后重试".into());
            }
            out.push_str(tr("仅显示部分匹配结果"));
            break;
        }
        if let Some(replacement) = replacement {
            out.push_str(&text[pos..m.start()]);
            // Bound expansion before a replacement can repeat a large capture.
            let max = cap.iter().flatten().map(|v| v.len()).max().unwrap_or(0);
            if out.len() + replacement.len() + max * replacement.matches('$').count() > LIMIT {
                return Err("替换结果超过 512 KiB".into());
            }
            cap.expand(&replacement.replace("$&", "${0}"), &mut out);
            pos = m.end();
        } else {
            index += text[pos..m.start()].encode_utf16().count();
            pos = m.start();
            let _ = write!(out, "{}. [{}] [", i + 1, index);
            for (n, g) in cap.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                out.push_str(&json!(g.map(|v| v.as_str())).to_string());
                if out.len() > LIMIT {
                    return Err("匹配结果太多，请缩小范围后重试".into());
                }
            }
            out.push_str("]\n");
        }
        if !flags.contains('g') {
            break;
        }
    }
    if replacement.is_some() {
        out.push_str(&text[pos..]);
        if out.len() > LIMIT {
            return Err("替换结果超过 512 KiB".into());
        }
    } else if out.is_empty() {
        out.push_str(tr("没有匹配"));
    } else {
        out.pop();
    }
    Ok(out)
}

pub(super) fn convert(tool: &str, mode: usize, text: &str) -> Result<String, String> {
    let exact =
        |text: &str, pretty| crate::rules::format_json(text, pretty).map_err(|e| e.to_string());
    let jwt = |s: &str| {
        exact(
            &String::from_utf8(decode(s)?).map_err(|e| e.to_string())?,
            true,
        )
    };
    match tool {
        "base64" => match mode {
            0 => Ok(STANDARD.encode(text)),
            2 => Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text)),
            _ => String::from_utf8(decode(text)?).map_err(|e| e.to_string()),
        },
        "jwt" => {
            let token = text.trim();
            let token = token
                .split_once(char::is_whitespace)
                .filter(|(a, _)| a.eq_ignore_ascii_case("bearer"))
                .map_or(token, |(_, rest)| rest.trim());
            let parts = token.split('.').collect::<Vec<_>>();
            if parts.len() != 3
                || parts[0].is_empty()
                || parts[1].is_empty()
                || parts.iter().any(|p| {
                    p.bytes()
                        .any(|c| !c.is_ascii_alphanumeric() && !b"-_".contains(&c))
                })
            {
                return Err(tr("请输入由头部、载荷和签名组成的 JWT").into());
            }
            Ok(format!(
                "{}\n{}\n{}\n{}\n{}\n{}",
                tr("头部"),
                jwt(parts[0])?,
                tr("载荷"),
                jwt(parts[1])?,
                tr("签名（未验证）"),
                if parts[2].is_empty() {
                    tr("（空）")
                } else {
                    parts[2]
                }
            ))
        }
        "url" => url(text, mode),
        "unicode" if mode == 0 => Ok(text.encode_utf16().map(|c| format!("\\u{c:04x}")).collect()),
        "unicode" => unicode(text),
        "json_escape" if mode == 0 => {
            let escaped = json!(text).to_string();
            Ok(escaped[1..escaped.len() - 1].to_owned())
        }
        "json_escape" => serde_json::from_str::<String>(&if text.starts_with('"') {
            text.to_owned()
        } else {
            format!("\"{text}\"")
        })
        .map_err(|e| e.to_string()),
        "json" => exact(text, mode == 0),
        "xml" => xml(text, mode == 0),
        "hex" => hex(text, mode),
        "timestamp" => timestamp(text, mode),
        _ => Err("未知操作".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{convert, regex_task, timestamp, url, xml};
    #[test]
    fn reversible_encoding() {
        let value = "👋你好 &?#=+%/\n\"";
        for (tool, mode) in [
            ("base64", 0),
            ("base64", 2),
            ("url", 0),
            ("url", 2),
            ("unicode", 0),
            ("json_escape", 0),
            ("hex", 1),
        ] {
            let encoded = convert(tool, mode, value).unwrap();
            assert_eq!(convert(tool, mode + 1, &encoded).unwrap(), value);
        }
        assert_eq!(url("%2f%23%20", 3).unwrap(), "%2f%23 ");
        assert!(url("%ZZ", 1).is_err());
    }
    #[test]
    fn precision_and_significant_whitespace() {
        let value = r#"{ "n": 1234567890123456789012, "n": 1.400e-2 }"#;
        assert_eq!(
            convert("json", 1, value).unwrap(),
            r#"{"n":1234567890123456789012,"n":1.400e-2}"#
        );
        assert_eq!(
            xml("<r>   <a/> <b> x </b> </r>", true).unwrap(),
            "<r>\n  <a/>\n  <b> x </b>\n</r>"
        );
        assert_eq!(xml("<r>a <b/> c</r>", false).unwrap(), "<r>a <b/> c</r>");
        assert!(xml("<a></b>", false).is_err());
    }
    #[test]
    fn timestamp_and_matches() {
        assert!(timestamp("2025-02-29", 3).is_err());
        assert!(
            timestamp("0", 1)
                .unwrap()
                .contains("1970-01-01T00:00:00.000Z")
        );
        assert_eq!(
            regex_task("🦀Aa", "a", "gi", Some("[$&]")).unwrap(),
            "🦀[A][a]"
        );
        assert_eq!(
            regex_task("🦀Aa", "a", "i", None).unwrap(),
            "1. [2] [\"A\"]"
        );
    }
}
