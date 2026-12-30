use crate::rules_ui::label;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Client {
    Claude,
    Cursor,
    Codex,
    VsCode,
    Windsurf,
    Copilot,
    Kiro,
    Gemini,
    Trae,
    Qoder,
    CodeBuddy,
    Other,
}

#[derive(serde::Deserialize)]
pub(crate) struct WebConfig {
    client: Client,
    http: bool,
    host: Option<String>,
    token: Option<String>,
    all_tools: bool,
    action: WebConfigAction,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum WebConfigAction {
    Preview,
    CopyCommand,
    CopyConfig,
    Install,
    OpenFolder,
    WriteCodex,
}

impl WebConfig {
    pub(crate) fn perform(self, access: &Value, local_port: u16) -> Result<Value, String> {
        use WebConfigAction::*;
        let codex_path = (self.client == Client::Codex && self.http)
            .then(codex_config_path)
            .flatten();
        if self.action == OpenFolder {
            let directory = codex_path
                .as_deref()
                .and_then(Path::parent)
                .ok_or("无法定位 Codex 配置文件夹")?;
            open_config_folder(directory)?;
            return Ok(Value::Null);
        }
        let (host, port) = match self.host.as_deref() {
            None | Some("127.0.0.1") => ("127.0.0.1", local_port),
            Some(host)
                if access["remoteEnabled"] == true
                    && access["addresses"].as_array().is_some_and(|items| {
                        items.iter().any(|address| address.as_str() == Some(host))
                    }) =>
            {
                let port = access["remotePort"]
                    .as_u64()
                    .and_then(|port| u16::try_from(port).ok());
                (host, port.ok_or("远程 MCP 端口尚未就绪")?)
            }
            Some(_) => return Err("连接地址不可用".into()),
        };
        let selected_token = self
            .token
            .as_deref()
            .map(|id| {
                access["tokens"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| item["id"].as_str() == Some(id))
                    .filter(|item| {
                        item["token"]
                            .as_str()
                            .is_some_and(|token| !token.is_empty())
                    })
                    .ok_or("访问令牌不存在")
            })
            .transpose()?;
        let secret = selected_token.and_then(|item| item["token"].as_str());
        let token = match self.action {
            Preview => secret.unwrap_or("<ACCESS_TOKEN>"),
            _ => secret.ok_or("请选择访问令牌")?,
        };
        let scope = if selected_token.is_some_and(|item| item["scope"] == "test-sessions") {
            "test-sessions"
        } else {
            scope(self.all_tools)
        };
        let executable = std::env::current_exe().ok();
        let path = executable.as_deref().and_then(Path::to_str);
        let config = Config::new(self.client, self.http, host, port, scope, path, token)
            .ok_or("等待代理端口或 Stdio 辅助程序可用")?;
        match self.action {
            Preview => Ok(json!({
                "instructions": self.client.config_instructions(self.http),
                "command": config.command(),
                "config": config.text(),
                "address": if self.http {
                    config.connection_url(secret)
                } else {
                    path.unwrap_or_default().to_owned()
                },
                "codex_path": codex_path.as_ref().map(|path| path.to_string_lossy()),
                "installable": matches!(self.client, Client::Cursor | Client::VsCode),
            })),
            CopyCommand => Ok(json!({"copy": config.command().ok_or("此客户端没有终端命令")?})),
            CopyConfig => Ok(json!({"copy": config.text()})),
            Install => {
                let link = config.install_link().ok_or("请复制配置后手动安装")?;
                if !open_install_link(&link) {
                    return Err(format!(
                        "无法打开 {}。可复制配置后手动安装。",
                        self.client.name()
                    ));
                }
                Ok(Value::Null)
            }
            WriteCodex => {
                let path = codex_path.ok_or("无法定位 Codex 配置文件")?;
                write_codex_config(&path, &config.text())?;
                Ok(json!({"notice": "已写入 Codex 配置。"}))
            }
            OpenFolder => unreachable!(),
        }
    }
}

impl Client {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Codex => "Codex",
            Self::VsCode => "VS Code",
            Self::Windsurf => "Windsurf",
            Self::Copilot => "Copilot",
            Self::Kiro => "Kiro",
            Self::Gemini => "Gemini CLI",
            Self::Trae => "TRAE",
            Self::Qoder => "Qoder",
            Self::CodeBuddy => "CodeBuddy",
            Self::Other => "更多客户端",
        }
    }

    fn instructions(self) -> &'static str {
        match self {
            Self::Claude => "在终端运行命令，或将配置合并到项目的 .mcp.json。",
            Self::Cursor => "将配置合并到 ~/.cursor/mcp.json 或项目的 .cursor/mcp.json。",
            Self::Codex => "在终端运行命令，或将配置合并到 ~/.codex/config.toml。",
            Self::VsCode => "在命令面板打开用户 MCP 配置，或编辑项目的 .vscode/mcp.json。",
            Self::Windsurf => {
                "在 Windsurf 设置中编辑 MCP，或打开 ~/.codeium/windsurf/mcp_config.json。"
            }
            Self::Copilot => "在终端运行命令，或将配置合并到 ~/.copilot/mcp-config.json。",
            Self::Kiro => "在 Kiro 设置中打开 MCP Servers，或编辑项目的 .kiro/settings/mcp.json。",
            Self::Gemini => {
                "在终端运行命令，或将配置合并到 ~/.gemini/settings.json 或项目的 .gemini/settings.json。"
            }
            Self::Trae => "打开头像下的设置 → MCP，选择添加 → 手动添加。",
            Self::Qoder => "在 Qoder 设置中打开 MCP，选择手动添加。",
            Self::CodeBuddy => "在 CodeBuddy 侧栏打开设置 → MCP，选择添加 MCP。",
            Self::Other => "将配置合并到客户端的 MCP 设置。若客户端使用表单，可分别填写下方字段。",
        }
    }

    fn config_instructions(self, http: bool) -> &'static str {
        if self == Self::Codex && http {
            "复制下方配置并保存到 Codex 配置文件。已有 [mcp_servers.recho] 时，请替换该段。"
        } else {
            self.instructions()
        }
    }
}

fn scope(all_tools: bool) -> &'static str {
    if all_tools { "all" } else { "minimal" }
}

fn codex_config_path() -> Option<PathBuf> {
    let directory = std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".codex")))?;
    std::path::absolute(directory.join("config.toml")).ok()
}

fn open_config_folder(directory: &Path) -> Result<(), String> {
    match fs::metadata(directory) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Err("Codex 配置文件夹路径指向一个文件。".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(
                "Codex 配置文件夹尚未创建。可先启动 Codex，或使用「写入本机 Codex 配置…」。".into(),
            );
        }
        Err(error) => return Err(format!("无法访问 Codex 配置文件夹：{error}")),
    }
    #[cfg(windows)]
    let opened = {
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::null;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

        let path: Vec<_> = directory.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                null(),
                path.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
                > 32
        }
    };
    #[cfg(not(windows))]
    let opened = url::Url::from_directory_path(directory).is_ok_and(|url| open_install_link(&url));
    opened
        .then_some(())
        .ok_or_else(|| "无法打开 Codex 配置文件夹，可复制上方路径手动打开。".into())
}

fn write_codex_config(path: &Path, snippet: &str) -> Result<(), String> {
    let path = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => {
            fs::canonicalize(path).map_err(|error| format!("无法解析 Codex 配置路径：{error}"))?
        }
        Ok(_) => path.to_path_buf(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(error) => return Err(format!("无法读取 Codex 配置：{error}")),
    };
    let read = || match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => fs::read_to_string(&path).map(Some),
        Ok(_) => Err(io::Error::other("配置路径不是普通文件")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let original = read().map_err(|error| format!("无法读取 Codex 配置：{error}"))?;
    let mut document = original
        .as_deref()
        .unwrap_or_default()
        .parse::<DocumentMut>()
        .map_err(|_| "Codex 配置不是有效的 TOML。请先修复原文件，再重试。")?;
    let mut snippet = snippet
        .parse::<DocumentMut>()
        .map_err(|_| "无法解析 Recho 配置片段。")?;
    let mut entry = snippet
        .get_mut("mcp_servers")
        .and_then(Item::as_table_mut)
        .and_then(|servers| servers.remove("recho"))
        .and_then(|entry| entry.into_table().ok())
        .ok_or("Recho 配置片段缺少 mcp_servers.recho。")?;
    let servers = document.entry("mcp_servers").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let group_position = servers.as_table().and_then(Table::position);
    let servers = servers
        .as_table_like_mut()
        .ok_or("Codex 配置中的 mcp_servers 不是表。请手动合并配置。")?;
    let previous = servers.get("recho").and_then(Item::as_table);
    // Table positions belong to the destination document.
    entry.set_position(
        previous
            .and_then(Table::position)
            .filter(|position| group_position.is_none_or(|group| *position > group)),
    );
    if let Some(previous) = previous {
        *entry.decor_mut() = previous.decor().clone();
    }
    servers.insert("recho", Item::Table(entry));
    if read().map_err(|error| format!("无法读取 Codex 配置：{error}"))? != original {
        return Err("Codex 配置刚被修改，请重新确认后再试。".into());
    }
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)
            .map_err(|error| format!("无法创建 Codex 配置目录：{error}"))?;
    }
    recho_core::native::write_local_file(&path, document.to_string().as_bytes())
        .map_err(|error| format!("无法写入 Codex 配置：{error}"))
}

struct Config {
    client: Client,
    http: bool,
    server: Value,
}

impl Config {
    fn new(
        client: Client,
        http: bool,
        host: &str,
        port: u16,
        scope: &str,
        path: Option<&str>,
        token: &str,
    ) -> Option<Self> {
        if port == 0 {
            return None;
        }
        let server = if http {
            let host = url::Host::parse(host).ok()?;
            let endpoint = format!("http://{host}:{port}/mcp?scope={scope}");
            let mut server =
                json!({"url": endpoint, "headers": {"Authorization": format!("Bearer {token}")}});
            let endpoint_key = match client {
                Client::Gemini => "httpUrl",
                Client::Windsurf => "serverUrl",
                _ => "url",
            };
            if endpoint_key != "url" {
                let endpoint = server.as_object_mut()?.remove("url")?;
                server[endpoint_key] = endpoint;
            }
            match client {
                Client::Claude
                | Client::Cursor
                | Client::VsCode
                | Client::Copilot
                | Client::CodeBuddy => server["type"] = json!("http"),
                Client::Qoder => server["type"] = json!("streamable-http"),
                _ => {}
            }
            server
        } else {
            let mut server = json!({ "command": path?, "args": ["--mcp", "--host", host, "--port", &port.to_string(), "--scope", scope], "env": {"RECHO_TOKEN": token} });
            if matches!(
                client,
                Client::Claude | Client::VsCode | Client::Copilot | Client::CodeBuddy
            ) {
                server["type"] = json!("stdio");
            }
            server
        };
        let mut config = Self {
            client,
            http,
            server,
        };
        match client {
            Client::Copilot => config.server["tools"] = json!(["*"]),
            Client::Kiro => config.server["disabled"] = json!(false),
            _ => {}
        }
        Some(config)
    }

    fn endpoint(&self) -> &str {
        label(
            &self.server[match self.client {
                Client::Gemini => "httpUrl",
                Client::Windsurf => "serverUrl",
                _ => "url",
            }],
        )
    }

    fn connection_url(&self, token: Option<&str>) -> String {
        let mut url = url::Url::parse(self.endpoint()).expect("generated MCP endpoint");
        if let Some(token) = token {
            url.query_pairs_mut().append_pair("access_token", token);
        }
        url.into()
    }

    fn text(&self) -> String {
        if self.client == Client::Codex {
            if self.http {
                format!(
                    "[mcp_servers.recho]\nurl = {}\nhttp_headers = {{ Authorization = {} }}",
                    self.server["url"], self.server["headers"]["Authorization"]
                )
            } else {
                format!(
                    "[mcp_servers.recho]\ncommand = {}\nargs = {}\nenv = {{ RECHO_TOKEN = {} }}",
                    self.server["command"], self.server["args"], self.server["env"]["RECHO_TOKEN"]
                )
            }
        } else {
            let root = if self.client == Client::VsCode {
                "servers"
            } else {
                "mcpServers"
            };
            serde_json::to_string_pretty(&json!({root: {"recho": self.server}}))
                .expect("JSON values are serializable")
        }
    }

    fn command(&self) -> Option<String> {
        if self.http {
            let url = shell_quote(self.endpoint());
            let authorization = label(&self.server["headers"]["Authorization"]);
            let header = shell_quote(&format!("Authorization: {authorization}"));
            match self.client {
                Client::Claude => Some(format!(
                    "claude mcp add --transport http recho {url} --header {header}"
                )),
                Client::Gemini => Some(format!(
                    "gemini mcp add --transport http --header {header} recho {url}"
                )),
                _ => None,
            }
        } else {
            let command = shell_quote(label(&self.server["command"]));
            let args = self.server["args"]
                .as_array()?
                .iter()
                .map(|arg| shell_quote(label(arg)))
                .collect::<Vec<_>>()
                .join(" ");
            let env = shell_quote(&format!(
                "RECHO_TOKEN={}",
                label(&self.server["env"]["RECHO_TOKEN"])
            ));
            let launch = if cfg!(windows) { "& " } else { "" };
            match self.client {
                Client::Claude => Some(format!(
                    "claude mcp add --transport stdio recho --env {env} -- {command} {args}"
                )),
                Client::Gemini => Some(format!(
                    "gemini mcp add --transport stdio --env {env} recho {command} -- {args}"
                )),
                Client::Codex => Some(format!(
                    "codex mcp add recho --env {env} -- {command} {args}"
                )),
                Client::Other => {
                    let token = shell_quote(label(&self.server["env"]["RECHO_TOKEN"]));
                    let setup = if cfg!(windows) {
                        "$env:RECHO_TOKEN = "
                    } else {
                        "export RECHO_TOKEN="
                    };
                    Some(format!("{setup}{token}\n{launch}{command} {args}"))
                }
                _ => None,
            }
        }
    }

    fn install_link(&self) -> Option<url::Url> {
        match self.client {
            Client::Cursor => {
                let mut url =
                    url::Url::parse("cursor://anysphere.cursor-deeplink/mcp/install").ok()?;
                url.query_pairs_mut()
                    .append_pair("name", "recho")
                    .append_pair("config", &STANDARD.encode(self.server.to_string()));
                Some(url)
            }
            Client::VsCode => {
                let mut server = self.server.clone();
                server["name"] = json!("recho");
                let payload = url::form_urlencoded::byte_serialize(server.to_string().as_bytes())
                    .collect::<String>()
                    .replace('+', "%20");
                url::Url::parse(&format!("vscode:mcp/install?{payload}")).ok()
            }
            _ => None,
        }
    }
}

fn shell_quote(value: &str) -> String {
    if cfg!(windows) {
        format!("'{}'", value.replace('\'', "''"))
    } else {
        format!("'{}'", value.replace('\'', "'\"'\"'"))
    }
}

#[cfg(target_os = "macos")]
fn open_install_link(url: &url::Url) -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};
    NSURL::URLWithString(&NSString::from_str(url.as_str()))
        .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}

#[cfg(target_os = "windows")]
fn open_install_link(url: &url::Url) -> bool {
    // PowerShell's call operator uses the URI as data, including any query separators.
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Process -FilePath $env:RECHO_MCP_INSTALL_URI",
        ])
        .env("RECHO_MCP_INSTALL_URI", url.as_str())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_client_config_uses_selected_token_and_validates_remote_addresses() {
        let access = json!({
            "remoteEnabled": true,
            "remotePort": 8081,
            "addresses": ["192.0.2.1"],
            "tokens": [{"id": "fixture-id", "token": "fixture-secret"}],
        });
        let config = |action: &str, host: &str, token: Option<&str>| -> WebConfig {
            serde_json::from_value(json!({
                "client": "codex",
                "http": true,
                "host": host,
                "token": token,
                "all_tools": false,
                "action": action,
            }))
            .unwrap()
        };
        let mut stdio = config("preview", "127.0.0.1", Some("fixture-id"));
        stdio.http = false;
        let result = stdio.perform(&access, 8080).unwrap();
        for field in ["command", "config"] {
            assert!(result[field].as_str().unwrap().contains("fixture-secret"));
        }
        let preview = config("preview", "192.0.2.1", Some("fixture-id"))
            .perform(&access, 8080)
            .unwrap();
        assert_eq!(
            preview["address"],
            "http://192.0.2.1:8081/mcp?scope=minimal&access_token=fixture-secret"
        );
        assert!(
            preview["config"]
                .as_str()
                .unwrap()
                .contains("Bearer fixture-secret")
        );
        let copied = config("copy_config", "192.0.2.1", Some("fixture-id"))
            .perform(&access, 8080)
            .unwrap();
        assert_eq!(copied["copy"], preview["config"]);
        let without_token = config("preview", "127.0.0.1", None)
            .perform(&access, 8080)
            .unwrap();
        assert_eq!(
            without_token["address"],
            "http://127.0.0.1:8080/mcp?scope=minimal"
        );
        assert!(
            without_token["config"]
                .as_str()
                .unwrap()
                .contains("<ACCESS_TOKEN>")
        );
        assert!(
            config("preview", "192.0.2.2", Some("fixture-id"))
                .perform(&access, 8080)
                .is_err()
        );
    }

    #[test]
    fn clients_share_the_authenticated_endpoint_and_use_their_config_keys() {
        let fixture = |client, http| {
            Config::new(
                client,
                http,
                "127.0.0.1",
                9988,
                "minimal",
                Some("/App 'path'/recho"),
                "fixture",
            )
            .unwrap()
        };
        for client in [
            Client::Claude,
            Client::Cursor,
            Client::VsCode,
            Client::Windsurf,
            Client::Copilot,
            Client::Kiro,
            Client::Gemini,
            Client::Trae,
            Client::Qoder,
            Client::CodeBuddy,
            Client::Other,
        ] {
            let stdio = fixture(client, false);
            let value: Value = serde_json::from_str(&stdio.text()).unwrap();
            let root = if client == Client::VsCode {
                "servers"
            } else {
                "mcpServers"
            };
            assert_eq!(
                value[root]["recho"]["args"],
                json!([
                    "--mcp",
                    "--host",
                    "127.0.0.1",
                    "--port",
                    "9988",
                    "--scope",
                    "minimal"
                ])
            );
            assert_eq!(value[root]["recho"]["env"]["RECHO_TOKEN"], "fixture");
            let http = fixture(client, true);
            let value: Value = serde_json::from_str(&http.text()).unwrap();
            let field = match client {
                Client::Gemini => "httpUrl",
                Client::Windsurf => "serverUrl",
                _ => "url",
            };
            assert_eq!(
                value[root]["recho"][field],
                "http://127.0.0.1:9988/mcp?scope=minimal"
            );
            assert_eq!(
                value[root]["recho"]["headers"]["Authorization"],
                "Bearer fixture"
            );
        }
        let codex = fixture(Client::Codex, true);
        assert!(codex.text().contains("Bearer fixture"));
        assert!(codex.command().is_none());
        let cursor = fixture(Client::Cursor, false);
        let link = cursor.install_link().unwrap();
        let payload = link
            .query_pairs()
            .find(|(key, _)| key == "config")
            .unwrap()
            .1;
        let decoded: Value =
            serde_json::from_slice(&STANDARD.decode(payload.as_bytes()).unwrap()).unwrap();
        assert_eq!(decoded, cursor.server);
        let vscode = fixture(Client::VsCode, true).install_link().unwrap();
        assert!(vscode.query().unwrap().contains("Bearer%20fixture"));
    }

    #[test]
    fn codex_http_config_creates_and_replaces_only_recho() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(".codex").join("config.toml");
        let config_for_port = |port| {
            Config::new(
                Client::Codex,
                true,
                "127.0.0.1",
                port,
                "all",
                None,
                "fixture",
            )
            .unwrap()
            .text()
        };
        let snippet = config_for_port(9988);
        let snippet = snippet.as_str();

        write_codex_config(&path, snippet).unwrap();
        let initial = fs::read_to_string(&path).unwrap();
        let initial = initial.parse::<DocumentMut>().unwrap();
        assert_eq!(
            initial["mcp_servers"]["recho"]["http_headers"]["Authorization"].as_str(),
            Some("Bearer fixture")
        );

        let previous = "# Codex preferences\nmodel = 'fixture-model'\n\n[mcp_servers.recho]\ncommand = 'recho'\nargs = ['--mcp']\nenv = { RECHO_TOKEN = 'old' }\n\n[mcp_servers.other]\ncommand = 'other' # Keep this comment\n";
        fs::write(&path, previous).unwrap();
        write_codex_config(&path, snippet).unwrap();
        let updated = fs::read_to_string(&path).unwrap();
        let config = updated.parse::<DocumentMut>().unwrap();
        assert_eq!(config["model"].as_str(), Some("fixture-model"));
        assert_eq!(
            config["mcp_servers"]["other"]["command"].as_str(),
            Some("other")
        );
        assert!(updated.contains("# Codex preferences"));
        assert!(updated.contains("# Keep this comment"));
        assert!(config["mcp_servers"]["recho"].get("command").is_none());
        assert_eq!(
            config["mcp_servers"]["recho"]["url"].as_str(),
            Some("http://127.0.0.1:9988/mcp?scope=all")
        );
        write_codex_config(&path, snippet).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);

        write_codex_config(&path, &config_for_port(9090)).unwrap();
        let moved = fs::read_to_string(&path).unwrap();
        let config = moved.parse::<DocumentMut>().unwrap();
        assert_eq!(
            config["mcp_servers"]["recho"]["url"].as_str(),
            Some("http://127.0.0.1:9090/mcp?scope=all")
        );
        assert_eq!(moved, updated.replace(":9988/mcp", ":9090/mcp"));
    }

    #[test]
    fn codex_http_config_keeps_recho_with_the_mcp_servers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let snippet = "[mcp_servers.recho]\nurl = 'http://127.0.0.1:9090/mcp'";
        let group = "[mcp_servers]\n\n[mcp_servers.other]\ncommand = 'other'\n\n[mcp_servers.other.env]\nVALUE = 'keep'\n\n";
        let previous =
            "# Recho comment\n[mcp_servers.recho]\nurl = 'http://127.0.0.1:9988/mcp'\n\n";
        for (layout, before) in [
            (format!("{group}{previous}"), "[mcp_servers.other.env]"),
            (format!("{previous}{group}"), "[mcp_servers]"),
            (group.to_owned(), "[mcp_servers.other.env]"),
        ] {
            fs::write(
                &path,
                format!("[model_providers.demo]\nname = 'Demo'\n\n{layout}[projects.demo]\ntrust_level = 'trusted'\n"),
            ).unwrap();
            write_codex_config(&path, snippet).unwrap();
            let updated = fs::read_to_string(&path).unwrap();
            let recho = updated.find("[mcp_servers.recho]").unwrap();
            assert!(updated.find(before).unwrap() < recho);
            assert!(recho < updated.find("[projects.demo]").unwrap());
            if layout.contains("# Recho comment") {
                assert!(updated.contains("# Recho comment\n[mcp_servers.recho]"));
            }
        }
    }

    #[test]
    fn codex_http_config_leaves_invalid_files_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let snippet = "[mcp_servers.recho]\nurl = 'http://127.0.0.1:9988/mcp'";
        for original in ["invalid = [", "mcp_servers = 42"] {
            fs::write(&path, original).unwrap();
            assert!(write_codex_config(&path, snippet).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn opening_codex_config_folder_reports_a_missing_directory() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing");
        assert!(open_config_folder(&path).unwrap_err().contains("尚未创建"));
        assert!(!path.exists());
    }
}
