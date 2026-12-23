//! Verify the entire signed GPUI V2 envelope before reading any ZIP member.
//! Only bytes for known installation files are returned. No ZIP path is ever
//! used as a filesystem destination.
use super::{CHANNEL, MAC, Version, WIN, is_hash, layout::*, patch::apply_patch};
use anyhow::{Context, Result, ensure};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use zip::ZipArchive;

pub(super) const LIMIT: u64 = 64 * 1024 * 1024;
const PUBLIC_KEY: &str = include_str!("../../assets/qingban-update.pub");

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Manifest {
    format: u32,
    channel: String,
    target: String,
    version: Version,
    from: Option<Version>,
    base_sha256: Option<String>,
    release_sha256: String,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    method: Method,
    mode: u32,
    size: u64,
    sha256: String,
    source: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Method {
    Full,
    Copy,
    Bsdiff,
}

pub(super) struct Item {
    pub name: &'static str,
    pub data: Vec<u8>,
    pub mode: u32,
    pub link: Option<&'static str>,
    pub original: String,
}

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn hex<const N: usize>(s: &[u8]) -> Option<[u8; N]> {
    if s.len() != N * 2 || !s.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut bytes = [0; N];
    for (b, part) in bytes.iter_mut().zip(s.chunks_exact(2)) {
        *b = u8::from_str_radix(std::str::from_utf8(part).ok()?, 16).ok()?;
    }
    Some(bytes)
}

pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn verify(bytes: &[u8], key: &str) -> Result<()> {
    const INVALID: &str = "更新包签名无效，请使用轻办发布的更新包。";
    ensure!(bytes.len() as u64 <= LIMIT && bytes.len() > 128, INVALID);
    let (message, signature) = bytes.split_at(bytes.len() - 128);
    let sig = Signature::from_bytes(&hex(signature).context(INVALID)?);
    let key =
        VerifyingKey::from_bytes(&hex(key.trim().as_bytes()).context(INVALID)?).context(INVALID)?;
    key.verify_strict(message, &sig).context(INVALID)
}

fn member(archive: &mut Archive<'_>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = archive.by_name(name).context("更新包缺少文件。")?;
    ensure!(
        !file.is_dir() && file.size() > 0 && file.size() <= limit,
        "更新包文件大小异常。"
    );
    let len = file.size();
    let mut data = Vec::with_capacity(len as usize);
    file.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 == len, "更新包不完整。");
    Ok(data)
}

pub(super) fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "文件类型或大小不符合要求。"
    );
    let mut data = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 == meta.len(),
        "文件在读取过程中发生变化。"
    );
    Ok(data)
}

pub(super) fn directory(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(meta.is_dir(), "安装目录异常");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(meta.file_attributes() & 0x400 == 0, "安装目录含有重解析点");
    }
    Ok(())
}

pub(super) fn installed(root: &Path, name: &str, link: Option<&str>) -> Result<Vec<u8>> {
    let mut path = root.to_path_buf();
    for component in Path::new(name).components() {
        directory(&path)?;
        path.push(component);
    }
    if let Some(expected) = link {
        ensure!(
            fs::read_link(&path)?.as_os_str() == expected,
            "媒体库链接与发布版不一致"
        );
        return Ok(expected.as_bytes().to_vec());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            fs::symlink_metadata(&path)?.file_attributes() & 0x400 == 0,
            "程序文件含有重解析点"
        );
    }
    read_file(&path, LIMIT / 2)
}

pub(super) struct Expected<'a> {
    pub target: &'a str,
    pub from: Option<&'a Version>,
    pub to: &'a Version,
    // For every hop after the first, bind to the previously signed release.
    pub prior_digest: Option<&'a str>,
}

pub(super) struct Decoded {
    pub items: Vec<Item>,
    pub release_digest: String,
}

pub(super) fn unpack(
    bytes: &[u8],
    expected: Expected<'_>,
    root: &Path,
    stop: &AtomicBool,
) -> Result<Decoded> {
    verify(bytes, PUBLIC_KEY)?;
    let Expected {
        target,
        from,
        to,
        prior_digest,
    } = expected;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).context("更新包格式不正确")?;
    let m: Manifest = serde_json::from_slice(&member(&mut zip, "manifest.json", 64 * 1024)?)
        .context("不支持此更新包的格式")?;
    ensure!(
        m.format == 2
            && m.channel == CHANNEL
            && m.target == target
            && matches!(target, MAC | WIN)
            && m.from.as_ref() == from
            && m.version == *to
            && m.version.pre.is_empty()
            && m.version.build.is_empty()
            && is_hash(&m.release_sha256),
        "更新包与当前版本或系统不匹配"
    );
    let suffix = if let Some(base) = from {
        ensure!(
            to.cmp_precedence(base).is_gt()
                && m.base_sha256.as_deref().is_some_and(is_hash)
                && prior_digest.is_none_or(|sha| Some(sha) == m.base_sha256.as_deref()),
            "增量包与上一步还原的版本不匹配"
        );
        format!("-from-{base}")
    } else {
        ensure!(
            prior_digest.is_none()
                && m.base_sha256.is_none()
                && m.files
                    .iter()
                    .all(|e| e.method == Method::Full && e.source.is_none()),
            "完整更新包不能依赖旧版数据"
        );
        String::new()
    };
    let tag = format!(
        "QINGBAN-GPUI-V2:Qingban-{to}-{target}-update{suffix}.zip:{}:{}:",
        m.release_sha256,
        m.base_sha256.as_deref().unwrap_or("-")
    );
    let comment = zip.comment();
    ensure!(
        comment.strip_prefix(tag.as_bytes()) == Some(&bytes[bytes.len() - 128..])
            && bytes.ends_with(comment),
        "更新包标识与版本不匹配"
    );
    let length = if target == MAC {
        SOURCE.len() + MAC_FILES.len()
    } else {
        WIN_FILES.len()
    };
    ensure!(
        m.files.len() == length
            && zip.len() == 1 + m.files.iter().filter(|e| e.method != Method::Copy).count(),
        "更新清单与安装目录不匹配"
    );
    let mut items = Vec::new();
    let mut remaining = LIMIT * 2;
    for (i, e) in m.files.into_iter().enumerate() {
        ensure!(!stop.load(Ordering::Relaxed), "已取消");
        ensure!(
            (1..=LIMIT / 2).contains(&e.size) && e.size <= remaining && is_hash(&e.sha256),
            "文件大小或摘要不正确"
        );
        remaining -= e.size;
        // The separate DMG license and FFmpeg sources do not exist in Applications.
        // They are authenticated by the signature, never read or installed next to the app.
        if target == MAC && i < SOURCE.len() {
            ensure!(
                e.name == SOURCE[i] && e.mode == 0o100644,
                "映像附带文件异常"
            );
            continue;
        }
        let (name, mode, link) = if target == MAC {
            MAC_FILES[i - SOURCE.len()]
        } else {
            (WIN_FILES[i], 0o100644, None)
        };
        let prefix = if target == MAC {
            "轻办.app/"
        } else {
            "Qingban/"
        };
        ensure!(
            e.name.strip_prefix(prefix) == Some(name) && e.mode == mode,
            "不支持此应用目录结构"
        );
        let before = installed(root, name, link).context("当前安装缺少文件或已被修改")?;
        let original = digest(&before);
        ensure!(
            if e.method == Method::Full {
                e.source.is_none()
            } else {
                e.source.as_ref() == Some(&original)
            },
            "当前安装与增量包的起始版本不一致"
        );
        let data = match e.method {
            Method::Copy => before,
            Method::Full => member(&mut zip, &e.name, e.size)?,
            Method::Bsdiff => apply_patch(
                &before,
                &member(&mut zip, &format!("patch/{i}"), LIMIT / 2)?,
                e.size as usize,
            )
            .context("增量包无法还原")?,
        };
        ensure!(
            data.len() as u64 == e.size
                && digest(&data) == e.sha256
                && link.is_none_or(|l| l.as_bytes() == data),
            "还原后的文件校验失败"
        );
        items.push(Item {
            name,
            data,
            mode,
            link,
            original,
        });
    }
    Ok(Decoded {
        items,
        release_digest: m.release_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn the_entire_envelope_must_match_the_release_key() {
        // A local fixture key only. Production accepts the embedded public key.
        let key = SigningKey::from_bytes(&[7; 32]);
        let public = key
            .verifying_key()
            .as_bytes()
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        let mut data = b"PK fixture QINGBAN-GPUI-V2:metadata:".to_vec();
        let sig = key.sign(&data);
        for v in sig.to_bytes() {
            data.extend_from_slice(format!("{v:02x}").as_bytes());
        }
        verify(&data, &public).unwrap();
        assert!(verify(&data, PUBLIC_KEY).is_err());
        for index in [0, 15, data.len() - 129, data.len() - 1] {
            let mut changed = data.clone();
            changed[index] ^= 1;
            assert!(verify(&changed, &public).is_err());
        }
        for n in [0, 127, 128, data.len() - 1] {
            assert!(verify(&data[..n], &public).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuse_to_follow_links_outside_the_verified_installation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("test");
        fs::create_dir(&root)?;
        fs::write(dir.path().join("file"), "data")?;
        std::os::unix::fs::symlink("..", root.join("redirect"))?;
        std::os::unix::fs::symlink("../file", root.join("link"))?;
        assert!(installed(&root, "redirect/file", None).is_err());
        assert!(installed(&root, "link", None).is_err());
        assert!(installed(&root, "link", Some("file")).is_err());
        Ok(())
    }
}
