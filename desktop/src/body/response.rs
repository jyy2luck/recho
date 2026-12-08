use super::{Content, hex_row};
use crate::files;
use std::fmt::Write as _;
use tokio::sync::oneshot;

pub type SaveHandle = oneshot::Receiver<Result<bool, String>>;

pub(crate) fn request_text(head: &str, content: &Content) -> String {
    let mut text = head.to_owned();
    if !head.is_empty() && !content.bytes().is_empty() {
        text.push_str("\r\n\r\n");
    }
    match content {
        Content::Text(body) => text.push_str(body),
        Content::Binary(bytes) => {
            for row in 0..bytes.len().div_ceil(16) {
                if row > 0 {
                    text.push_str("\r\n");
                }
                text.push_str(&hex_row(bytes, row));
            }
        }
    }
    text
}

pub(crate) fn clipboard_text(content: &Content) -> String {
    match content {
        Content::Text(text) => text.clone(),
        Content::Binary(bytes) => {
            let mut text = String::with_capacity(bytes.len() * 2);
            for byte in bytes {
                let _ = write!(text, "{byte:02x}");
            }
            text
        }
    }
}

pub(crate) fn prepare_json(bytes: &[u8]) -> Result<String, String> {
    use std::io::Write;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("结构化视图支持最多 8 MiB，完整正文可在 Raw / Hex 查看".into());
    }
    let value: &serde_json::value::RawValue =
        serde_json::from_slice(bytes).map_err(|error| format!("正文不是有效 JSON：{error}"))?;
    let mut buffer = CappedJson(Vec::new());
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut previous = 0;
    let limit = |_| "格式化视图超过 1 MiB，请切换到树或原始正文。".to_owned();
    for byte in value.get().bytes() {
        if quoted {
            buffer.write_all(&[byte]).map_err(limit)?;
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
                previous = byte;
            }
            continue;
        }
        if byte.is_ascii_whitespace() {
            continue;
        }
        let closing = matches!(byte, b']' | b'}');
        let opening = matches!(previous, b'[' | b'{');
        if closing {
            depth -= 1;
        }
        if (closing && !opening) || (!closing && opening) || previous == b',' {
            buffer.write_all(b"\n").map_err(limit)?;
            for _ in 0..depth {
                buffer.write_all(b"  ").map_err(limit)?;
            }
        }
        buffer.write_all(&[byte]).map_err(limit)?;
        if byte == b':' {
            buffer.write_all(b" ").map_err(limit)?;
        } else if matches!(byte, b'[' | b'{') {
            depth += 1;
        }
        quoted = byte == b'"';
        previous = byte;
    }
    Ok(String::from_utf8(buffer.0).expect("serialized JSON is UTF-8"))
}

struct CappedJson(Vec<u8>);

impl std::io::Write for CappedJson {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + buffer.len() > 1024 * 1024 {
            return Err(std::io::Error::other("Formatted JSON size limit"));
        }
        self.0.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn save_response(content: &Content, mime: &str, preview: bool) -> SaveHandle {
    let extension = match mime {
        "application/json" => "json",
        "text/html" => "html",
        "text/css" => "css",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "application/pdf" => "pdf",
        _ if matches!(content, Content::Text(_)) => "txt",
        _ => "bin",
    };
    let name = if preview {
        "response-preview"
    } else {
        "response"
    };
    save(content.bytes().to_vec(), extension, name)
}

pub(crate) fn save(bytes: Vec<u8>, extension: &'static str, name: &str) -> SaveHandle {
    let pick = files::pick_named(extension, name.into());
    let (send, result) = oneshot::channel();
    std::thread::spawn(move || {
        let saved = pick
            .blocking_recv()
            .map_err(|error| error.to_string())
            .and_then(|result| result)
            .and_then(|path| {
                if let Some(path) = path {
                    recho_core::native::write_local_file(&path, &bytes)?;
                    return Ok(true);
                }
                Ok(false)
            });
        let _ = send.send(saved);
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_copy_supports_raw_and_formatted_json() {
        let original = r#"{"field":[1,2]}"#;
        let content = Content::new(original.as_bytes().to_vec());
        assert_eq!(clipboard_text(&content), original);
        assert_eq!(
            prepare_json(content.bytes()).unwrap(),
            "{\n  \"field\": [\n    1,\n    2\n  ]\n}"
        );
        assert!(prepare_json(b"{").is_err());
        assert_eq!(
            prepare_json(br#"{"orderId":9007199254740993,"max":18446744073709551615,"exp":1e999,"text":"[{}]","empty":[]}"#).unwrap(),
            "{\n  \"orderId\": 9007199254740993,\n  \"max\": 18446744073709551615,\n  \"exp\": 1e999,\n  \"text\": \"[{}]\",\n  \"empty\": []\n}"
        );
    }

    #[test]
    fn raw_request_export_includes_headers_and_binary_rows() {
        let content = Content::Binary(vec![0xff, 0xfe]);
        let head = "POST https://example.test HTTP/2.0\r\nhost: example.test";
        assert_eq!(
            request_text(head, &content),
            format!("{head}\r\n\r\n{}", hex_row(content.bytes(), 0))
        );
    }
}
