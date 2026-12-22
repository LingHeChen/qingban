//! Read-only Office 97–2003 bridge. Only decoded content is written to a fresh
//! OOXML package. No OLE objects, VBA projects or external links are copied.
mod art;
mod doc;
mod ppt;
mod xls;

use super::{Changes, Package, esc, sheet::LoadProgress};
use crate::Kind;
use anyhow::{Context, Result, bail, ensure};
use std::{fs::File, io::Read, path::Path};

const LIMIT: usize = 256 * 1024 * 1024;
const MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

/// Keep separate from Kind::from_path: the latter also gates all save targets.
pub fn target(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "doc" => Some(Kind::Word),
        "xls" => Some(Kind::Sheet),
        "ppt" => Some(Kind::Slides),
        _ => None,
    }
}

pub struct Import {
    pub kind: Kind,
    pub bytes: Vec<u8>,
    /// A non-empty string means there is a specific loss to disclose.
    pub warning: String,
}

pub fn import(path: &Path, progress: &LoadProgress) -> Result<Import> {
    let kind = target(path).context("不支持的旧版文档后缀")?;
    progress.check()?;
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT as u64,
        "旧版 Office 文件需为 256 MiB 以内的普通文件"
    );
    let mut header = [0; 8];
    file.read_exact(&mut header).context("文件为空或已截断")?;
    ensure!(
        header == MAGIC,
        "文件与后缀不符。请确认是 Office 97–2003 二进制文档，网页、RTF 或新版文件不能只改后缀"
    );
    use std::io::Seek;
    file.rewind()?;
    let ole = cfb::CompoundFile::open(file).context("无法读取旧版 Office 文件目录")?;
    ensure!(
        !ole.is_stream("EncryptedPackage") && !ole.is_stream("EncryptionInfo"),
        "请先在原软件中解除文档加密"
    );
    let mut reader = Reader {
        ole,
        progress,
        remaining: LIMIT,
        warnings: Vec::new(),
    };
    if ["VBA", "_VBA_PROJECT_CUR", "Macros"]
        .iter()
        .any(|n| reader.ole.is_storage(n))
    {
        reader.warn("宏未导入");
    }
    progress.report(2)?;
    let bytes = match kind {
        Kind::Word => doc::convert(&mut reader),
        Kind::Sheet => xls::convert(&mut reader),
        Kind::Slides => ppt::convert(&mut reader),
        _ => unreachable!(),
    }?;
    progress.report(90)?;
    ensure!(bytes.len() <= LIMIT, "转换后的文件过大");
    Ok(Import {
        kind,
        bytes,
        warning: reader.warnings.join("；"),
    })
}

struct Reader<'a> {
    ole: cfb::CompoundFile<File>,
    progress: &'a LoadProgress,
    remaining: usize,
    warnings: Vec<String>,
}
impl Reader<'_> {
    fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }
    fn stream(&mut self, name: &str) -> Result<Vec<u8>> {
        self.progress.check()?;
        let mut input = self
            .ole
            .open_stream(name)
            .with_context(|| format!("文件类型不匹配或缺少 {name} 数据流"))?;
        let len = usize::try_from(input.len())?;
        self.remaining = self.remaining.checked_sub(len).context("旧文档内容过大")?;
        let mut bytes = Vec::with_capacity(len.min(1024 * 1024));
        while bytes.len() < len {
            self.progress.check()?;
            let start = bytes.len();
            bytes.resize((start + 256 * 1024).min(len), 0);
            input
                .read_exact(&mut bytes[start..])
                .context("文档数据流不完整")?;
        }
        Ok(bytes)
    }
}

fn slice(data: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    data.get(offset..)
        .and_then(|s| s.get(..len))
        .context("旧文档记录越界或不完整")
}
fn byte(data: &[u8], p: usize) -> Result<u8> {
    data.get(p).copied().context("旧文档记录不完整")
}
fn word(data: &[u8], p: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(slice(data, p, 2)?.try_into()?) as usize)
}
fn dword(data: &[u8], p: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(slice(data, p, 4)?.try_into()?) as usize)
}
fn wide(data: &[u8]) -> String {
    char::decode_utf16(
        data.chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]])),
    )
    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
    .collect()
}
fn compressed(data: &[u8]) -> String {
    data.iter().copied().map(char::from).collect()
}
