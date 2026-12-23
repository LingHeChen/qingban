//! Only fetch fixed-origin, signed, short-lived storage URLs. No automatic
//! redirects. The editor owns cancellation and the one-time full retry.
use super::{Asset, ORIGIN, PUBLISHABLE, Prepared, Release, archive, client, install::Package};
use anyhow::{Context, Result, ensure};
use std::{
    io::{ErrorKind, Read},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(super) fn valid_key(key: &str) -> bool {
    key.strip_suffix(".zip").is_some_and(|stem| {
        (1..=128).contains(&stem.len())
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn signed_url(key: &str) -> Result<String> {
    ensure!(valid_key(key), "无效的更新包标识。");
    let endpoint = format!("{ORIGIN}/v1/storages/object/sign/play-assets/{key}");
    let mut response = client(Duration::from_secs(10))
        .post(&endpoint)
        .header("Authorization", format!("Bearer {}", PUBLISHABLE.trim()))
        .header("Connection", "close")
        .header("Content-Type", "application/json")
        .send(r#"{"expiresIn":600}"#)
        .map_err(|_| anyhow::anyhow!("无法获取下载链接，请重新检查更新。"))?;
    ensure!(response.status() == 200, "下载链接暂不可用。");
    let bytes = response
        .body_mut()
        .with_config()
        .limit(24 * 1024)
        .read_to_vec()
        .map_err(|_| anyhow::anyhow!("无法读取下载链接。"))?;
    let data: serde_json::Value = serde_json::from_slice(&bytes)?;
    let url = data["fullSignedURL"].as_str().context("未返回下载链接。")?;
    // Reject arbitrary hosts, object keys, redirects and non-HTTPS URLs.
    ensure!(
        url.strip_prefix(&format!("{endpoint}?token="))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b'#')),
        "下载地址与发布站不符。"
    );
    Ok(url.to_owned())
}

pub(super) fn download(
    asset: &Asset,
    cancelled: &AtomicBool,
    report: impl FnMut(u64),
) -> Result<Vec<u8>> {
    ensure!(
        (1..=archive::LIMIT).contains(&asset.size),
        "更新包大小异常。"
    );
    ensure!(!cancelled.load(Ordering::Relaxed), "已取消");
    let url = signed_url(&asset.key)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    read_download(asset.size, cancelled, report, |offset| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "下载超时，请稍后重试。");
        let mut request = client(remaining)
            .get(&url)
            .header("Connection", "close")
            .header("Accept-Encoding", "identity");
        if offset > 0 {
            request = request.header("Range", format!("bytes={offset}-"));
        }
        request
            .call()
            .map(|response| response.map(ureq::Body::into_reader))
            .map_err(|_| anyhow::anyhow!("网络连接失败，请稍后重试。"))
    })
}

// A gateway may close a large download before the last TLS record arrives.
// Retry only the missing suffix once, within the original time and size limits.
// The caller still verifies the signature over the entire assembled ZIP.
fn read_download<R: Read>(
    size: u64,
    cancelled: &AtomicBool,
    mut report: impl FnMut(u64),
    mut get: impl FnMut(u64) -> Result<ureq::http::Response<R>>,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(size as usize);
    let mut buffer = [0; 64 * 1024];
    let mut next = 0;
    loop {
        ensure!(!cancelled.load(Ordering::Relaxed), "已取消");
        let offset = bytes.len() as u64;
        let response = get(offset)?;
        if offset == 0 {
            ensure!(response.status() == 200, "下载请求未成功。");
        } else {
            let range = format!("bytes {offset}-{}/{size}", size - 1);
            ensure!(
                response.status() == 206
                    && response
                        .headers()
                        .get("Content-Range")
                        .and_then(|v| v.to_str().ok())
                        == Some(range.as_str()),
                "续传范围不匹配，请重新下载。"
            );
        }
        if let Some(length) = response.headers().get("Content-Length") {
            ensure!(
                length.to_str().ok().and_then(|s| s.parse::<u64>().ok()) == Some(size - offset),
                "下载文件大小与发布记录不符。"
            );
        }
        let mut reader = response.into_body().take(size - offset + 1);
        loop {
            ensure!(!cancelled.load(Ordering::Relaxed), "已取消");
            let count = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::UnexpectedEof
                            | ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionAborted
                    ) =>
                {
                    break;
                }
                Err(e) => return Err(e).context("下载中断，请重试。"),
            };
            ensure!(
                bytes.len() + count <= size as usize,
                "下载文件超过预期大小。"
            );
            bytes.extend_from_slice(&buffer[..count]);
            if bytes.len() >= next || bytes.len() == size as usize {
                report(bytes.len() as u64);
                next = bytes.len() + buffer.len();
            }
        }
        if bytes.len() as u64 == size {
            return Ok(bytes);
        }
        ensure!(offset == 0 && !bytes.is_empty(), "下载中断，请重试。");
    }
}

// Hold only the selected (bounded) compressed route. Do not touch an
// installation until all downloads match their catalog size and digest.
pub(crate) fn prepare(
    release: &Release,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(usize, u64),
) -> Result<Prepared> {
    let packages = collect(release, cancelled, &mut progress)?;
    let total = release.size();
    Prepared::verify(packages, &release.version, cancelled, |index| {
        progress(index, total)
    })
}

pub(super) fn collect<'a>(
    release: &'a Release,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(usize, u64),
) -> Result<Vec<Package<'a>>> {
    let total = release.size();
    ensure!((1..=archive::LIMIT).contains(&total), "更新包总大小异常");
    let mut received = 0;
    let mut packages = Vec::new();
    let mut fetch = |index, asset: &Asset| -> Result<Vec<u8>> {
        progress(index, received);
        let data = download(asset, cancelled, |n| progress(index, received + n))?;
        ensure!(!cancelled.load(Ordering::Relaxed), "已取消");
        ensure!(
            archive::digest(&data) == asset.sha256,
            "更新包与发布记录不符"
        );
        received += asset.size;
        Ok(data)
    };
    if release.deltas.is_empty() {
        packages.push(Package {
            from: None,
            to: &release.version,
            bytes: fetch(1, release.full.as_ref().context("缺少完整更新包")?)?,
        });
    } else {
        for (i, delta) in release.deltas.iter().enumerate() {
            packages.push(Package {
                from: Some(&delta.from),
                to: &delta.to,
                bytes: fetch(i + 1, &delta.asset)?,
            });
        }
    }
    Ok(packages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::http::Response;

    #[test]
    fn truncated_body_requests_only_the_missing_suffix() {
        struct Disconnected;
        impl Read for Disconnected {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(ErrorKind::UnexpectedEof.into())
            }
        }
        let mut offsets = Vec::new();
        let mut progress = Vec::new();
        let body = read_download(
            6,
            &AtomicBool::new(false),
            |n| progress.push(n),
            |offset| -> Result<Response<Box<dyn Read>>> {
                offsets.push(offset);
                if offset == 0 {
                    let closed = b"abc".as_slice().chain(Disconnected);
                    Ok(Response::builder()
                        .header("Content-Length", 6)
                        .body(Box::new(closed) as Box<dyn Read>)?)
                } else {
                    Ok(Response::builder()
                        .status(206)
                        .header("Content-Range", "bytes 3-5/6")
                        .header("Content-Length", 3)
                        .body(Box::new(&b"def"[..]) as Box<dyn Read>)?)
                }
            },
        )
        .unwrap();
        assert_eq!(body, b"abcdef");
        assert_eq!(offsets, [0, 3]);
        assert_eq!(progress, [3, 6]);
    }

    #[test]
    fn refuses_misaligned_or_incomplete_retries() {
        for (status, range, body) in [
            (200, "bytes 3-5/6", "abcdef"),
            (206, "bytes 2-5/6", "def"),
            (206, "bytes 3-5/7", "def"),
            (206, "bytes 3-5/6", "de"),
            (206, "bytes 3-5/6", "defg"),
            (206, "", "def"),
        ] {
            let mut offsets = Vec::new();
            let result = read_download(
                6,
                &AtomicBool::new(false),
                |_| {},
                |offset| {
                    offsets.push(offset);
                    if offset == 0 {
                        Ok(Response::new(&b"abc"[..]))
                    } else {
                        Ok(Response::builder()
                            .status(status)
                            .header("Content-Range", range)
                            .body(body.as_bytes())?)
                    }
                },
            );
            assert!(result.is_err());
            assert_eq!(offsets, [0, 3]);
        }
    }

    #[test]
    fn no_retry_after_cancellation_bad_metadata_or_an_empty_body() {
        for (status, length, body, cancel) in [
            (200, 6, "abc", true),
            (200, 6, "", false),
            (200, 3, "abc", false),
            (200, 6, "abcdefg", false),
            (403, 6, "abc", false),
        ] {
            let cancelled = AtomicBool::new(false);
            let mut calls = 0;
            let result = read_download(
                6,
                &cancelled,
                |_| cancelled.store(cancel, Ordering::Relaxed),
                |_offset| {
                    calls += 1;
                    Ok(Response::builder()
                        .status(status)
                        .header("Content-Length", length)
                        .body(body.as_bytes())?)
                },
            );
            assert!(result.is_err());
            assert_eq!(calls, 1);
        }
    }

    #[test]
    fn object_key_is_only_a_zip_name() {
        assert!(valid_key("test-123.zip"));
        for bad in [
            "file.exe",
            "/file.zip",
            "..\\file.zip",
            "abc#x.zip",
            "../1.zip",
            "https://bad.zip",
            ".zip",
        ] {
            assert!(!valid_key(bad));
        }
    }
}
