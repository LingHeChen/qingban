//! GPUI has its own catalog channel and package format. The public catalog
//! may advertise an update, but only a signed GPUI delta can be installed.
mod archive;
mod install;
mod layout;
mod patch;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::fixture_release;
mod transfer;
pub(crate) use install::{Prepared, acknowledge_launch};
pub(crate) use transfer::prepare;

use semver::Version;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const DOWNLOAD_PAGE: &str = "https://fuyaten.online/#work/qingban";
const ORIGIN: &str = "https://personal-site-d4gayolsqb0054875.api.tcloudbasegateway.com";
const CATALOG: &str = "/v1/rdb/rest/play_catalog?select=works%3Acontent-%3Eworks,sizes%3Acontent-%3Esizes&slot=eq.live&limit=1";
// Public web client key, role "anon". Access to the live slot is enforced
// by the site's row-level security policy. No account or service credentials.
const PUBLISHABLE: &str = include_str!("../assets/fuyaten.publishable");
const MAX_BYTES: u64 = 1024 * 1024;
pub const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub delta: Option<Asset>,
    pub full_size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    key: String,
    sha256: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Network,
    Catalog,
}

pub type Check = Result<Option<Release>, Error>;

pub fn check() -> Check {
    available(
        &fetch()?,
        CURRENT,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

fn client(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(timeout.min(Duration::from_secs(8))))
        .user_agent("Qingban")
        .build()
        .new_agent()
}

fn fetch() -> Result<Vec<u8>, Error> {
    let agent = client(TIMEOUT / 2);
    with_retry(|| {
        let mut response = agent
            .get(format!("{ORIGIN}{CATALOG}"))
            .header("Authorization", format!("Bearer {}", PUBLISHABLE.trim()))
            // This is the only request on this connection. An explicit EOF
            // also keeps Schannel-compatible transports from waiting for
            // another TLS record after receiving the catalog.
            .header("Connection", "close")
            .header("Accept", "application/json")
            .header("Cache-Control", "no-cache")
            .call()?;
        if response.status() != 200 {
            return Err(ureq::Error::StatusCode(response.status().as_u16()));
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
    })
}

fn with_retry(mut get: impl FnMut() -> Result<Vec<u8>, ureq::Error>) -> Result<Vec<u8>, Error> {
    use std::io::ErrorKind;
    // Two half-budgets for an idempotent GET. Never retry a server rejection,
    // certificate failure, invalid response, or unavailable network.
    let response = match get() {
        Err(ureq::Error::Timeout(_)) => get(),
        Err(ureq::Error::Io(e))
            if matches!(
                e.kind(),
                ErrorKind::TimedOut | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) =>
        {
            get()
        }
        other => other,
    };
    response.map_err(|e| match e {
        ureq::Error::BodyExceedsLimit(_) => Error::Catalog,
        _ => Error::Network,
    })
}

const MAC: &str = "macos-arm64-notarized";
const WIN: &str = "windows-x64";
const CHANNEL: &str = "qingban-gpui";

fn version(s: &str) -> Result<Version, Error> {
    let raw = s.trim().strip_prefix('v').unwrap_or(s.trim());
    if raw.len() > 32 {
        return Err(Error::Catalog);
    }
    Version::parse(raw).map_err(|_| Error::Catalog)
}

fn is_hash(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|c| c.is_ascii_hexdigit())
}

// The version selector on the website includes archived builds and retains
// legacy packages. Never pick a package from history or from the old updater.
fn available(bytes: &[u8], current: &str, os: &str, arch: &str) -> Check {
    let data: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::Catalog)?;
    let item = data[0]["works"]
        .as_array()
        .and_then(|list| list.iter().find(|w| w["id"] == "qingban"))
        .ok_or(Error::Catalog)?;
    let current = version(current)?;
    let latest = version(item["version"].as_str().ok_or(Error::Catalog)?)?;
    if !latest.pre.is_empty() || !latest.build.is_empty() || latest.cmp_precedence(&current).is_le()
    {
        return Ok(None);
    }
    let (platform, target, standalone, suffix) = match (os, arch) {
        ("macos", "aarch64") => ("GPUI macOS", MAC, "macOS", "macOS-arm64.dmg"),
        ("windows", "x86_64") => ("GPUI Windows", WIN, "Windows", "windows-x64.zip"),
        _ => return Ok(None),
    };
    let prefix = format!("Qingban-{latest}-{target}-update");
    let full = format!("{prefix}.zip");
    let patch = format!("{prefix}-from-{current}.zip");
    let installer = format!("Qingban-{latest}-{suffix}");
    let setup = format!("Qingban-{latest}-windows-x64-setup.exe");
    let mut manual = false;
    let mut full_size = None;
    let mut delta = None;
    let mut duplicate = false;
    for file in item["downloads"].as_array().ok_or(Error::Catalog)? {
        if file["version"] != item["version"] {
            continue;
        }
        let Some(key) = file["file"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(name) = file["filename"].as_str() else {
            continue;
        };
        if file["platform"] == standalone && (name == installer || (target == WIN && name == setup))
        {
            manual = true;
            continue;
        }
        if file["channel"] != CHANNEL || file["platform"] != platform || !transfer::valid_key(key) {
            continue;
        }
        let Some(size) = data[0]["sizes"][key]
            .as_u64()
            .filter(|s| (1..=archive::LIMIT).contains(s))
        else {
            continue;
        };
        let Some(hash) = file["sha256"].as_str().filter(|s| is_hash(s)) else {
            continue;
        };
        if name == full && file["from"].is_null() {
            full_size = Some(size);
        } else if name == patch
            && file["from"].as_str().and_then(|s| version(s).ok()).as_ref() == Some(&current)
        {
            duplicate |= delta.is_some();
            delta = Some(Asset {
                key: key.to_owned(),
                size,
                sha256: hash.to_ascii_lowercase(),
            });
        }
    }
    if !manual && full_size.is_none() && delta.is_none() {
        return Ok(None);
    }
    let delta = delta.filter(|d| !duplicate && full_size.is_none_or(|n| d.size < n));
    let notes = item["releaseNotes"]
        .as_str()
        .unwrap_or_default()
        .split("\nSHA-256")
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(1800)
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    Ok(Some(Release {
        version: latest,
        notes,
        delta,
        full_size,
    }))
}
