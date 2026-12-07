use recho_core::native::MAX_RULE_TRANSFER_BYTES;
use std::{fs::File, io::Read, path::PathBuf};

pub(crate) struct ImportFile {
    pub(crate) name: String,
    pub(crate) text: String,
}

impl ImportFile {
    pub(crate) fn read(path: PathBuf) -> Result<Self, String> {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let file = File::open(path).map_err(|error| format!("无法打开 {name}（{error}）"))?;
        let mut bytes = Vec::new();
        file.take(MAX_RULE_TRANSFER_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法读取 {name}（{error}）"))?;
        if bytes.len() > MAX_RULE_TRANSFER_BYTES {
            return Err(format!("{name} 超过 64 MiB。"));
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let text =
            std::str::from_utf8(bytes).map_err(|_| format!("{name} 需要使用 UTF-8 编码。"))?;
        Ok(Self {
            name,
            text: text.into(),
        })
    }
}
