use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Application {
    pub pid: i32,
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
}

pub(crate) fn infer_client(request_headers: &str) -> Option<&'static str> {
    let mut agents = request_headers.lines().filter_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("user-agent")
            .then(|| value.trim())
    });
    let agent = agents.next()?;
    if agents.next().is_some() {
        return None;
    }
    let agent = agent.to_ascii_lowercase();
    let named_clients: &[(&[&str], &str)] = &[
        (&["wework/", "wxwork/"], "企业微信"),
        (&["micromessenger"], "微信"),
        (&["qq/"], "QQ"),
        (&["alipay", "%e6%94%af%e4%bb%98%e5%ae%9d/"], "支付宝"),
        (&["%e6%b7%98%e5%ae%9d/", "taobao"], "淘宝"),
        (&["%e5%a4%a9%e7%8c%ab/", "tmall"], "天猫"),
        (&["jd4", "jdmall"], "京东"),
        (&["pinduoduo"], "拼多多"),
        (&["dingtalk", "%e9%92%89%e9%92%89/"], "钉钉"),
        (&["amap_sdk"], "高德地图"),
        (&["weibo"], "微博"),
        (&["ciccwm/", "zztapp"], "中金财富"),
        (&["baidu"], "百度"),
        (&["whistleclient/"], "Whistle"),
        (&["electron/"], "Electron"),
        (
            &["ucbrowser/", "uc%e6%b5%8f%e8%a7%88%e5%99%a8/"],
            "UC 浏览器",
        ),
        (&["samsungbrowser/"], "三星浏览器"),
        (&["edg/", "edge/", "edga/", "edgios/"], "Edge"),
        (&["firefox/", "fxios/"], "Firefox"),
        (&["brave/"], "Brave"),
        (&["opera/", "opr/"], "Opera"),
        (&["chrome/", "crmo/", "crios/"], "Chrome"),
        (&["chromium/"], "Chromium"),
        (&["postmanruntime/"], "Postman"),
        (&["curl/"], "curl"),
        (&["python-requests/", "python-httpx/"], "Python"),
    ];
    if let Some((_, label)) = named_clients
        .iter()
        .find(|(tokens, _)| tokens.iter().any(|token| agent.contains(token)))
    {
        return Some(label);
    }
    let contains = |token| agent.contains(token);
    if agent.starts_with("chrome ") {
        Some("Chrome")
    } else if contains("version/") && contains("safari/") {
        Some("Safari")
    } else if contains("harmonyos") {
        Some("HarmonyOS")
    } else if contains("android") {
        Some("Android")
    } else if contains("hmscore") || contains("huawei") {
        Some("Huawei")
    } else if contains("ipad") || (contains("macintosh") && contains("mobile/")) {
        Some("iPadOS")
    } else if contains("iphone") || contains("ipod") {
        Some("iOS")
    } else if contains("windows nt")
        || contains("windows phone")
        || contains("microsoft ncsi")
        || contains("win64")
        || contains("win32")
        || contains("windows 10")
        || contains("windows 11")
    {
        Some("Windows")
    } else if contains("macintosh") {
        Some("macOS")
    } else if contains("cfnetwork/") {
        Some("CFNetwork")
    } else if contains("okhttp/") {
        Some("OkHttp")
    } else if contains("cronet/") {
        Some("Cronet")
    } else if contains("linux") {
        Some("Linux")
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn bundle_id(path: &std::path::Path) -> Option<String> {
    use std::ffi::{CStr, CString, c_char};
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn recho_bundle_identifier(path: *const c_char, buffer: *mut c_char, capacity: u32) -> i32;
    }
    let bundle = path
        .ancestors()
        .find(|part| part.extension().is_some_and(|ext| ext == "app"))?;
    let bundle = CString::new(bundle.as_os_str().as_bytes()).ok()?;
    let mut buffer = [0 as c_char; 1024];
    // The helper writes a bounded, null-terminated UTF-8 result on success.
    if unsafe { recho_bundle_identifier(bundle.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
        == 0
    {
        return None;
    }
    unsafe { CStr::from_ptr(buffer.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

pub async fn identify(peer: SocketAddr, local: SocketAddr) -> Option<Application> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        use std::sync::OnceLock;
        use tokio::sync::Semaphore;
        static LOOKUPS: OnceLock<std::sync::Arc<Semaphore>> = OnceLock::new();
        // Bound the blocking OS queries even under a burst of new connections.
        let permit = LOOKUPS
            .get_or_init(|| std::sync::Arc::new(Semaphore::new(2)))
            .clone()
            .try_acquire_owned()
            .ok()?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            lookup(peer, local)
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (peer, local);
        None
    }
}

#[cfg(target_os = "macos")]
fn lookup(peer: SocketAddr, local: SocketAddr) -> Option<Application> {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn recho_socket_application(
            client_ip: u32,
            client_port: u16,
            proxy_ip: u32,
            proxy_port: u16,
            path: *mut c_char,
            path_size: u32,
            name: *mut c_char,
            name_size: u32,
        ) -> i32;
    }
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return None;
    };
    let mut path = [0 as c_char; 4096];
    let mut name = [0 as c_char; 1024];
    // The C helper uses SDK structs, checks their returned sizes, and writes
    // only to these bounded, zero-terminated buffers. Addresses are wire order.
    let pid = unsafe {
        recho_socket_application(
            u32::from_ne_bytes(peer.ip().octets()),
            peer.port().to_be(),
            u32::from_ne_bytes(local.ip().octets()),
            local.port().to_be(),
            path.as_mut_ptr(),
            path.len() as u32,
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if pid <= 0 {
        return None;
    }
    let path = unsafe { CStr::from_ptr(path.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    Some(Application {
        pid,
        name: unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into_owned(),
        bundle_id: bundle_id(std::path::Path::new(&path)),
        path,
    })
}

#[cfg(target_os = "windows")]
fn lookup(peer: SocketAddr, local: SocketAddr) -> Option<Application> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        NetworkManagement::IpHelper::{
            GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
        },
        Networking::WinSock::AF_INET,
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
    };
    let (SocketAddr::V4(peer), SocketAddr::V4(local)) = (peer, local) else {
        return None;
    };
    let mut size = 0;
    unsafe {
        GetExtendedTcpTable(
            std::ptr::null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        );
    }
    if size < 4 || size > 16 * 1024 * 1024 {
        return None;
    }
    // DWORD storage provides the alignment required by the Windows table structures.
    let mut table = vec![0u32; (size as usize).div_ceil(4)];
    let capacity = table.len() * 4;
    if unsafe {
        GetExtendedTcpTable(
            table.as_mut_ptr().cast(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    } != 0
    {
        return None;
    }
    let count = table[0] as usize;
    if 4 + count.checked_mul(std::mem::size_of::<MIB_TCPROW_OWNER_PID>())? > capacity {
        return None;
    }
    for index in 0..count {
        let row = unsafe {
            std::ptr::read_unaligned(
                table
                    .as_ptr()
                    .cast::<u8>()
                    .add(4 + index * std::mem::size_of::<MIB_TCPROW_OWNER_PID>())
                    .cast::<MIB_TCPROW_OWNER_PID>(),
            )
        };
        if row.dwLocalAddr != u32::from_ne_bytes(peer.ip().octets())
            || u16::from_be(row.dwLocalPort as u16) != peer.port()
            || row.dwRemoteAddr != u32::from_ne_bytes(local.ip().octets())
            || u16::from_be(row.dwRemotePort as u16) != local.port()
        {
            continue;
        }
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.dwOwningPid) };
        if process.is_null() {
            return None;
        }
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) };
        unsafe {
            CloseHandle(process);
        }
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&path[..length as usize]);
        let name = std::path::Path::new(&path)
            .file_stem()?
            .to_string_lossy()
            .into_owned();
        return Some(Application {
            pid: row.dwOwningPid as i32,
            name,
            path,
            bundle_id: None,
        });
    }
    None
}

#[cfg(target_os = "linux")]
fn proc_address(value: &str) -> Option<SocketAddr> {
    let (address, port) = value.split_once(':')?;
    let word = |s| u32::from_str_radix(s, 16).ok().map(u32::to_ne_bytes);
    let ip = match address.len() {
        8 => std::net::IpAddr::V4(word(address)?.into()),
        32 => {
            let mut bytes = [0u8; 16];
            for (index, chunk) in bytes.chunks_exact_mut(4).enumerate() {
                chunk.copy_from_slice(&word(address.get(index * 8..index * 8 + 8)?)?);
            }
            std::net::IpAddr::V6(bytes.into())
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
}

#[cfg(target_os = "linux")]
fn lookup(peer: SocketAddr, local: SocketAddr) -> Option<Application> {
    use std::{
        fs,
        io::{BufRead, BufReader, Read},
        os::unix::fs::MetadataExt,
        time::{Duration, Instant},
    };
    let deadline = Instant::now() + Duration::from_millis(150);
    let table = if peer.is_ipv4() { "tcp" } else { "tcp6" };
    let file = fs::File::open(format!("/proc/net/{table}")).ok()?;
    let mut inode = None;
    for line in BufReader::new(file.take(4 * 1024 * 1024)).lines().skip(1) {
        if Instant::now() >= deadline {
            return None;
        }
        let line = line.ok()?;
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.len() > 9
            && fields[3] == "01"
            && proc_address(fields[1]) == Some(peer)
            && proc_address(fields[2]) == Some(local)
        {
            let value = fields[9].parse::<u64>().ok()?;
            if value != 0 {
                inode = Some(format!("socket:[{value}]"));
                break;
            }
        }
    }
    let inode = inode?;
    let uid = fs::metadata("/proc/self").ok()?.uid();
    let current = std::process::id();
    let processes = fs::read_dir("/proc")
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok());
    let mut descriptors = 0;
    // shortcut: bounded proc scans can miss transient sockets; use inet_diag if stronger coverage is needed.
    for pid in std::iter::once(current).chain(processes.filter(|pid| *pid != current)) {
        if Instant::now() >= deadline {
            return None;
        }
        let directory = std::path::PathBuf::from(format!("/proc/{pid}"));
        if fs::metadata(&directory).ok().is_none_or(|v| v.uid() != uid) {
            continue;
        }
        let Ok(fds) = fs::read_dir(directory.join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            descriptors += 1;
            if descriptors > 16_384 || Instant::now() >= deadline {
                return None;
            }
            if !fs::read_link(fd.path()).is_ok_and(|v| v.to_str() == Some(inode.as_str())) {
                continue;
            }
            let path = fs::read_link(directory.join("exe")).ok()?;
            if fs::read_link(fd.path()).ok()?.to_str() != Some(inode.as_str()) {
                return None;
            }
            return Some(Application {
                pid: i32::try_from(pid).ok()?,
                name: path.file_stem()?.to_string_lossy().into_owned(),
                path: path.to_string_lossy().into_owned(),
                bundle_id: None,
            });
        }
    }
    None
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod tests {
    #[test]
    fn infers_apps_and_platforms_from_connect_headers() {
        let cases = [
            ("Android 15", Some("Android")),
            ("iPhone; CPU iPhone OS 18_0", Some("iOS")),
            (
                "Macintosh; Intel Mac OS X 10_15_7) Mobile/15E148",
                Some("iPadOS"),
            ),
            ("Android; HarmonyOS", Some("HarmonyOS")),
            ("Android; HUAWEI; HMSCore", Some("Android")),
            ("Huawei; HMSCore", Some("Huawei")),
            (
                "Chrome/124.0 Mobile Safari/537.36 MicroMessenger/8.0",
                Some("微信"),
            ),
            ("MicroMessenger/8.0 wxwork/4.0", Some("企业微信")),
            ("iPhone EdgiOS/136.0 Safari/605.1", Some("Edge")),
            ("iPhone CriOS/136.0 Safari/605.1", Some("Chrome")),
            ("Wallet/1 CFNetwork/3860.300 Darwin/24.5", Some("CFNetwork")),
            ("CustomClient/1.0", None),
        ];
        for (agent, expected) in cases {
            let session = crate::storage::Session {
                source: "proxy".into(),
                method: "CONNECT".into(),
                request_headers: format!("Host: test.local\nUSER-AGENT: {agent}"),
                ..Default::default()
            };
            let row = crate::native::Row::from(&session);
            assert_eq!(session.application_label(), expected);
            assert_eq!(row.application, expected.unwrap_or("未知来源"));
            assert_eq!(row.application_inferred, expected.is_some());
            assert!(row.application_id.is_none());
            assert!(row.application_path.is_none());
        }
        assert_eq!(super::infer_client("Host: test.local"), None);
        assert_eq!(
            super::infer_client("User-Agent: Android\nuser-agent: iPhone"),
            None
        );
    }

    #[test]
    fn preserves_native_process_and_original_header_precedence() {
        let mut session = crate::storage::Session {
            source: "proxy".into(),
            request_headers: "User-Agent: Android".into(),
            original_request: crate::storage::OriginalMessage {
                headers: Some("User-Agent: iPhone".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(session.application_label(), Some("iOS"));
        session.application = Some(super::Application {
            pid: 42,
            name: "Local Browser".into(),
            path: "/path/to/browser".into(),
            bundle_id: Some("example.browser".into()),
        });
        let row = crate::native::Row::from(&session);
        assert_eq!(row.application, "Local Browser");
        assert!(!row.application_inferred);
        assert_eq!(row.application_id.as_deref(), Some("example.browser"));
        assert_eq!(row.application_path.as_deref(), Some("/path/to/browser"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_bundle_identifier_of_an_app_executable() {
        let directory = tempfile::tempdir().unwrap();
        let app = directory.path().join("Example.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <plist version="1.0"><dict>
              <key>CFBundleIdentifier</key><string>org.example.recho-fixture</string>
            </dict></plist>"#,
        )
        .unwrap();
        assert_eq!(
            super::bundle_id(&app.join("Contents/MacOS/Example")).as_deref(),
            Some("org.example.recho-fixture"),
        );
        assert!(super::bundle_id(&directory.path().join("plain-executable")).is_none());
    }

    #[tokio::test]
    async fn identifies_the_client_socket_not_the_proxy_socket() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (server, peer) = listener.accept().await.unwrap();
        let app = super::identify(peer, server.local_addr().unwrap())
            .await
            .expect("current user's client must be readable");
        assert_eq!(app.pid, std::process::id() as i32);
        assert_eq!(app.path, std::env::current_exe().unwrap().to_str().unwrap());
        assert!(
            super::identify(
                "192.0.2.1:1234".parse().unwrap(),
                server.local_addr().unwrap()
            )
            .await
            .is_none()
        );
        drop(client);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_kernel_socket_addresses_and_rejects_malformed_rows() {
        assert_eq!(
            super::proc_address("0100007F:1F90"),
            Some("127.0.0.1:8080".parse().unwrap())
        );
        assert_eq!(
            super::proc_address("00000000000000000000000001000000:01BB"),
            Some("[::1]:443".parse().unwrap())
        );
        for invalid in ["", "0100007F", "GG00007F:0050", "0100007F:10000"] {
            assert!(super::proc_address(invalid).is_none());
        }
    }
}
