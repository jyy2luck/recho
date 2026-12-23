use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Client, Response, Url, header::LOCATION, redirect::Policy};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tempfile::{Builder, TempPath};
use tokio::io::AsyncWriteExt as _;

const PUBLIC_KEY: &str = include_str!("../../../scripts/update-public-key.txt");
const MANIFEST: &str = "recho-update.json";
const SIGNATURE: &str = "recho-update.json.sig";
const MAX_MANIFEST_BYTES: usize = 512 * 1024;
const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Source {
    #[default]
    Github,
    Gitee,
}

impl Source {
    pub(super) fn other(self) -> Self {
        match self {
            Self::Github => Self::Gitee,
            Self::Gitee => Self::Github,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Github => "GitHub",
            Self::Gitee => "Gitee",
        }
    }

    fn releases(self) -> &'static str {
        match self {
            Self::Github => "https://github.com/jyy2luck/recho/releases",
            Self::Gitee => "https://gitee.com/inuyashajyy/recho/releases",
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    notes: String,
    assets: HashMap<String, Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Clone)]
pub(super) struct Update {
    pub version: String,
    pub notes: String,
    pub source: Source,
    asset: Asset,
}

fn parse_version(value: &str) -> Option<[u64; 3]> {
    let mut parts = value.split('.');
    let mut version = [0; 3];
    for part in &mut version {
        let text = parts.next()?;
        if !text.bytes().all(|byte| byte.is_ascii_digit())
            || (text.len() > 1 && text.starts_with('0'))
        {
            return None;
        }
        *part = text.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

fn allowed_url(source: Source, url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && match source {
            Source::Github => matches!(
                url.host_str(),
                Some(
                    "github.com"
                        | "release-assets.githubusercontent.com"
                        | "objects.githubusercontent.com"
                )
            ),
            Source::Gitee => matches!(url.host_str(), Some("gitee.com" | "foruda.gitee.com")),
        }
}

fn network_error(error: reqwest::Error) -> String {
    // Asset redirects contain short-lived credentials.
    error.without_url().to_string()
}

fn client(source: Source) -> Result<Client, String> {
    let latest = format!("{}/latest", source.releases());
    Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(25))
        .user_agent(concat!("Recho/", env!("CARGO_PKG_VERSION")))
        .redirect(Policy::custom(move |attempt| {
            if attempt.previous().len() >= 5 || !allowed_url(source, attempt.url()) {
                return attempt.error("Disallowed update download redirect");
            }
            if attempt.previous().len() == 1 && attempt.previous()[0].as_str() == latest {
                return attempt.stop();
            }
            attempt.follow()
        }))
        .build()
        .map_err(network_error)
}

fn release_version(source: Source, url: &Url) -> Result<&str, String> {
    let prefix = format!("{}/tag/v", source.releases());
    url.as_str()
        .strip_prefix(&prefix)
        .filter(|version| parse_version(version).is_some())
        .ok_or_else(|| "Invalid latest release tag".into())
}

async fn latest_version(client: &Client, source: Source) -> Result<String, String> {
    // Both hosts redirect /latest to a versioned release without needing their rate-limited APIs.
    let response = client
        .head(format!("{}/latest", source.releases()))
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(network_error)?;
    let location = response
        .headers()
        .get(LOCATION)
        .filter(|_| response.status().is_redirection())
        .ok_or("Missing latest release tag")?
        .to_str()
        .map_err(|_| "Invalid latest release tag")?;
    let url = response
        .url()
        .join(location)
        .map_err(|_| "Invalid latest release tag")?;
    Ok(release_version(source, &url)?.to_owned())
}

fn download_url(source: Source, version: &str, asset: &str) -> String {
    format!("{}/download/v{version}/{asset}", source.releases())
}

async fn checked_response(response: Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut response = response.error_for_status().map_err(network_error)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len() + chunk.len() > limit {
            return Err("Update metadata exceeds its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn verified_manifest(bytes: &[u8], signature: &[u8], key: &str) -> Result<Manifest, String> {
    let key = STANDARD.decode(key.trim()).map_err(|e| e.to_string())?;
    let signature = std::str::from_utf8(signature).map_err(|e| e.to_string())?;
    let signature = STANDARD
        .decode(signature.trim())
        .map_err(|e| e.to_string())?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(bytes, &signature)
        .map_err(|_| "Update signature verification failed".to_string())?;
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}

fn select_update(
    mut manifest: Manifest,
    current: &str,
    kind: &str,
    source: Source,
) -> Result<Option<Update>, String> {
    let version = parse_version(&manifest.version).ok_or("Invalid update version")?;
    let current = parse_version(current).ok_or("Invalid current version")?;
    if version <= current {
        return Ok(None);
    }
    let asset = manifest
        .assets
        .remove(kind)
        .ok_or("Missing package for this installation")?;
    let (platform, extension) = match kind {
        "windows-installed" => ("windows", "exe"),
        "windows-portable" => ("windows", "zip"),
        "macos" => ("macos", "zip"),
        _ => return Err("Unsupported update package".into()),
    };
    if asset.name != format!("recho-{platform}-{}.{extension}", manifest.version)
        || asset.size == 0
        || asset.size > MAX_PACKAGE_BYTES
        || asset.sha256.len() != 64
        || !asset
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("Invalid update package metadata".into());
    }
    Ok(Some(Update {
        version: manifest.version,
        notes: manifest.notes,
        source,
        asset,
    }))
}

pub(super) async fn check(kind: &str, source: Source) -> Result<Option<Update>, String> {
    let client = client(source)?;
    tokio::time::timeout(Duration::from_secs(30), async {
        let version = latest_version(&client, source).await?;
        let response = client
            .get(download_url(source, &version, MANIFEST))
            .send()
            .await
            .map_err(network_error)?;
        let bytes = checked_response(response, MAX_MANIFEST_BYTES).await?;
        let signature = client
            .get(download_url(source, &version, SIGNATURE))
            .send()
            .await
            .map_err(network_error)?;
        let signature = checked_response(signature, 1024).await?;
        let manifest = verified_manifest(&bytes, &signature, PUBLIC_KEY)?;
        if manifest.version != version {
            return Err("Update manifest version does not match the release tag".into());
        }
        select_update(manifest, env!("CARGO_PKG_VERSION"), kind, source)
    })
    .await
    .map_err(|_| "Checking for updates timed out".to_string())?
}

pub(super) async fn download(
    update: &Update,
    source: Source,
    progress: impl Fn(u64, u64),
) -> Result<TempPath, String> {
    let client = client(source)?;
    let asset = &update.asset;
    let mut response = client
        .get(download_url(source, &update.version, &asset.name))
        .timeout(Duration::from_secs(20 * 60))
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(network_error)?;
    if response
        .content_length()
        .is_some_and(|size| size != asset.size)
    {
        return Err("Update package size does not match".into());
    }
    let suffix = if asset.name.ends_with(".exe") {
        ".exe"
    } else {
        ".zip"
    };
    let (file, path) = Builder::new()
        .prefix("recho-download-")
        .suffix(suffix)
        .tempfile()
        .map_err(|e| e.to_string())?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    let mut bytes = 0;
    let mut digest = Sha256::new();
    let mut last_progress = Instant::now();
    progress(0, asset.size);
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        bytes += chunk.len() as u64;
        if bytes > asset.size {
            return Err("Update package size does not match".into());
        }
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        digest.update(&chunk);
        if bytes < asset.size && last_progress.elapsed() >= Duration::from_millis(250) {
            progress(bytes, asset.size);
            last_progress = Instant::now();
        }
    }
    if bytes != asset.size || format!("{:x}", digest.finalize()) != asset.sha256 {
        return Err("Update package integrity verification failed".into());
    }
    file.sync_all().await.map_err(|e| e.to_string())?;
    drop(file);
    progress(asset.size, asset.size);
    Ok(path)
}

#[cfg(test)]
mod tests {
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair as _},
    };

    use super::*;

    #[test]
    fn trusts_only_a_signed_newer_release_with_the_expected_asset() {
        let source = Source::Gitee;
        let document = br#"{
            "version": "1.10.0", "notes": "Release notes",
            "assets": {"windows-installed": {
                "name": "recho-windows-1.10.0.exe", "size": 100,
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            }}
        }"#;
        let generated = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let signer = Ed25519KeyPair::from_pkcs8(generated.as_ref()).unwrap();
        let public_key = STANDARD.encode(signer.public_key().as_ref());
        let signature = STANDARD.encode(signer.sign(document).as_ref());
        let manifest = || verified_manifest(document, signature.as_bytes(), &public_key).unwrap();
        assert!(verified_manifest(b"{}", signature.as_bytes(), &public_key).is_err());
        assert!(
            select_update(manifest(), "1.9.9", "windows-installed", source)
                .unwrap()
                .unwrap()
                .source
                == source
        );
        assert!(
            select_update(manifest(), "1.10.0", "windows-installed", source)
                .unwrap()
                .is_none()
        );
        assert!(
            select_update(manifest(), "2.0.0", "windows-installed", source)
                .unwrap()
                .is_none()
        );
        assert!(select_update(manifest(), "1.9.9", "macos", source).is_err());
        let mut wrong = manifest();
        wrong.assets.get_mut("windows-installed").unwrap().name = "../setup.exe".into();
        assert!(select_update(wrong, "1.9.9", "windows-installed", source).is_err());
    }

    #[test]
    fn redirects_stay_on_https_hosts_of_the_selected_source() {
        for (source, host) in [
            (Source::Github, "github.com"),
            (Source::Github, "release-assets.githubusercontent.com"),
            (Source::Github, "objects.githubusercontent.com"),
            (Source::Gitee, "gitee.com"),
            (Source::Gitee, "foruda.gitee.com"),
        ] {
            let url = Url::parse(&format!("https://{host}/download")).unwrap();
            assert!(allowed_url(source, &url));
            assert!(!allowed_url(source.other(), &url));
            for url in [
                format!("http://{host}/download"),
                format!("https://{host}:444/download"),
                format!("https://{host}.example.org"),
                format!("https://name@{host}/download"),
            ] {
                assert!(!allowed_url(source, &Url::parse(&url).unwrap()));
            }
        }
    }

    #[test]
    fn latest_release_must_be_a_versioned_tag_in_the_selected_repository() {
        for source in [Source::Github, Source::Gitee] {
            let tag = format!("{}/tag/v1.2.3", source.releases());
            let url = Url::parse(&tag).unwrap();
            assert_eq!(release_version(source, &url).unwrap(), "1.2.3");
            assert!(release_version(source.other(), &url).is_err());
            for tag in [
                format!("{}/tag/v01.2.3", source.releases()),
                format!("{}/tag/v1.2.3-beta", source.releases()),
                format!("{}/tag/v1.2.3?x=y", source.releases()),
                format!("{}/download/v1.2.3", source.releases()),
            ] {
                assert!(release_version(source, &Url::parse(&tag).unwrap()).is_err());
            }
            assert_eq!(
                download_url(source, "1.2.3", MANIFEST),
                format!("{}/download/v1.2.3/recho-update.json", source.releases())
            );
        }
    }
}
