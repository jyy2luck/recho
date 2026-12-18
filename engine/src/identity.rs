pub const NAME: &str = "Recho";
pub const SLUG: &str = "recho";
#[cfg(target_os = "macos")]
pub const DATA_DIRECTORY: &str = "Library/Application Support/Recho";
#[cfg(windows)]
pub const DATA_DIRECTORY: &str = "Recho";
#[cfg(all(not(target_os = "macos"), not(windows)))]
pub const DATA_DIRECTORY: &str = ".local/share/Recho";
pub fn is_ca_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("cert.recho") || host.eq_ignore_ascii_case("cert.recho.local")
}
pub const CA_PATH: &str = "/ca";
pub const CERTIFICATE_DOWNLOAD_URL: &str = "http://cert.recho/ca";
pub const CA_VERIFY_PATH: &str = "/verify";
pub const CERTIFICATE_VERIFY_URL: &str = "https://cert.recho/verify";
pub const CA_NAME: &str = "Recho Local CA";
pub const CA_FILENAME: &str = "recho-ca.crt";
