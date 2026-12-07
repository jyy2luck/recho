pub mod response;

pub enum Content {
    Text(String),
    Binary(Vec<u8>),
}

impl Content {
    pub fn new(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Self::Text(text),
            Ok(text) => Self::Binary(text.into_bytes()),
            Err(error) => Self::Binary(error.into_bytes()),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Binary(bytes) => bytes,
        }
    }
}

pub fn hex_row(bytes: &[u8], row: usize) -> String {
    use std::fmt::Write;
    let offset = row * 16;
    let slice = &bytes[offset..(offset + 16).min(bytes.len())];
    let mut text = format!("{offset:08x}  ");
    for i in 0..16 {
        if let Some(byte) = slice.get(i) {
            write!(text, "{byte:02x} ").unwrap();
        } else {
            text.push_str("   ");
        }
    }
    text.push(' ');
    for byte in slice {
        text.push(if byte.is_ascii_graphic() || *byte == b' ' {
            *byte as char
        } else {
            '.'
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_and_hex_are_lossless() {
        for bytes in [vec![0, 1, 255, b'A'], b"hello\n".to_vec()] {
            let content = Content::new(bytes.clone());
            assert_eq!(content.bytes(), bytes);
        }
        let bytes: Vec<u8> = (0..255).collect();
        assert!(hex_row(&bytes, 15).starts_with("000000f0  f0 f1"));
        assert_eq!(
            hex_row(b"test", 0),
            "00000000  74 65 73 74                                      test"
        );
    }
}
