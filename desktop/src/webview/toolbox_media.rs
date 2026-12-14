use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{net::IpAddr, process::Command};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Action {
    Qr { text: String },
    SaveQr { png: String },
    Ip { address: String },
}

impl Action {
    pub(super) fn execute(self) -> Result<Value, String> {
        match self {
            Self::Qr { text } => qr(&text),
            Self::SaveQr { png } => save_qr(&png),
            Self::Ip { address } => ip(&address),
        }
    }
}

fn qr(text: &str) -> Result<Value, String> {
    if text.is_empty() {
        return Err("请输入二维码内容".into());
    }
    let code = qrcode::QrCode::new(text).map_err(|_| "内容太长，无法生成二维码")?;
    Ok(json!({
        "size": code.width(),
        "modules": code.into_colors().into_iter().map(|color| color == qrcode::Color::Dark).collect::<Vec<_>>(),
    }))
}

fn save_qr(png: &str) -> Result<Value, String> {
    let png = STANDARD.decode(png).map_err(|_| "二维码图片编码无效")?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("二维码图片格式无效".into());
    }
    let selected = crate::files::pick_named("png", "recho-qrcode.png".into())
        .blocking_recv()
        .map_err(|error| error.to_string())??;
    if let Some(path) = selected {
        recho_core::native::write_local_file(&path, &png)?;
        return Ok(json!(true));
    }
    Ok(json!(false))
}

fn ip_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok("https://ipwho.is/".into());
    }
    let address = input
        .parse::<IpAddr>()
        .map_err(|_| "请输入有效的 IPv4 或 IPv6 地址")?;
    Ok(format!("https://ipwho.is/{address}"))
}

fn ip(input: &str) -> Result<Value, String> {
    let url = ip_url(input)?;
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/curl");
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let directory = std::env::var_os("SystemRoot").ok_or("无法找到 Windows 系统目录")?;
        let mut command = Command::new(std::path::Path::new(&directory).join("System32/curl.exe"));
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    };
    let output = command
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--proto",
            "=https",
            "--max-time",
            "10",
            "--max-filesize",
            "65536",
            &url,
        ])
        .output()
        .map_err(|error| format!("无法运行查询程序：{error}"))?;
    if !output.status.success() {
        return Err("无法连接 IPWHO.IS，请稍后重试".into());
    }
    let data: Value = serde_json::from_slice(&output.stdout).map_err(|_| "IP 查询结果格式无效")?;
    if data["success"] != true {
        return Err("IPWHO.IS 无法查询该地址，请检查是否为公网地址".into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_urls_allow_only_literal_addresses_and_own_ip() {
        assert_eq!(ip_url(" ").unwrap(), "https://ipwho.is/");
        assert_eq!(ip_url("8.8.8.8").unwrap(), "https://ipwho.is/8.8.8.8");
        assert_eq!(
            ip_url("2001:db8::1").unwrap(),
            "https://ipwho.is/2001:db8::1"
        );
        assert!(ip_url("8.8.8.8?x").is_err());
        assert!(ip_url("https://localhost").is_err());
    }

    #[test]
    fn encodes_local_qr_matrix_and_rejects_empty_content() {
        let data = qr("你好 Recho").unwrap();
        let size = data["size"].as_u64().unwrap() as usize;
        let modules = data["modules"].as_array().unwrap();
        assert_eq!(modules.len(), size * size);
        assert_eq!(modules[0], true);
        assert!(qr("").is_err());
    }
}
