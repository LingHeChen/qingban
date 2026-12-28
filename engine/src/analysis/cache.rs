//! Opt-in, local column snapshots. Every lookup is tied to the full input
//! digest and read options. Only selected columns are opened. Cache files are
//! disposable and contain plaintext; the format isn't a user document format.
use super::{
    column::{Data, Kind, Text},
    source::Source,
};
use anyhow::{Context, Result, ensure};
use blake3::Hasher;
use bytemuck::{cast_slice, cast_slice_mut};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;

const MAGIC: &[u8; 8] = b"QBCOL001";
// A single very large column still works directly from the source.
const MAX_PAYLOAD: usize = 512 * 1024 * 1024;
const HEADER: usize = 8 + 32 + 1 + 4 * 4;
const TRAILER: usize = 4;

pub struct Cache {
    directory: PathBuf,
    digest: [u8; 32],
    stamp: (u64, SystemTime),
}
pub struct Entry {
    key: [u8; 32],
    path: PathBuf,
}
#[derive(Clone, Copy, Default)]
pub struct Formulas {
    pub count: u32,
    pub missing: u32,
    // Desktop-only statistic. Offline archive imports only read saved values.
    pub calculated: u32,
}

fn stamp(path: &Path) -> Result<(u64, SystemTime)> {
    let m = path.metadata()?;
    Ok((m.len(), m.modified()?))
}
impl Cache {
    pub fn open(root: &Path, path: &Path, spec: &Source, extension: &str) -> Result<Self> {
        let stamp = stamp(path)?;
        let mut hash = Hasher::new();
        let mut reader = File::open(path)?;
        let mut block = vec![0u8; 2 * 1024 * 1024];
        loop {
            let n = reader.read(&mut block)?;
            if n == 0 {
                break;
            }
            hash.update_rayon(&block[..n]);
        }
        hash.update(MAGIC);
        hash.update(&stamp.0.to_le_bytes());
        hash.update(&[cfg!(target_endian = "little") as u8]);
        hash.update(&serde_json::to_vec(&(
            extension.to_ascii_lowercase(),
            &spec.sheet,
            spec.header,
            spec.delimiter,
            spec.gbk,
        ))?);
        let digest = hash.finalize().into();
        let directory = root.join("qingban-columns-v1");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory).context("无法创建列缓存目录")?;
        Ok(Self {
            directory,
            digest,
            stamp,
        })
    }
    pub fn validate_source(&self, path: &Path) -> Result<()> {
        ensure!(
            stamp(path)? == self.stamp,
            "读取期间源文件已改变，请重新运行"
        );
        Ok(())
    }
    pub fn column(&self, name: &str, kind: Option<Kind>) -> Entry {
        let mut hash = Hasher::new();
        hash.update(&self.digest);
        hash.update(&[kind.map_or(255, tag)]);
        hash.update(name.as_bytes());
        let key = hash.finalize();
        Entry {
            path: self.directory.join(format!("{key}.qbc")),
            key: key.into(),
        }
    }
}

fn tag(kind: Kind) -> u8 {
    match kind {
        Kind::Int(scale) => scale,
        Kind::Float => 19,
        Kind::Text => 20,
    }
}
fn parts(data: &Data) -> (&[u8], &[u8], &[u8]) {
    match data {
        Data::Ints { values, valid, .. } => (cast_slice(values), cast_slice(valid), &[]),
        Data::Floats(values) => (cast_slice(values), &[], &[]),
        Data::Text(t) => (cast_slice(&t.ends), t.bytes.as_bytes(), &[]),
        Data::Dictionary { labels, codes } => {
            (cast_slice(&labels.ends), labels.bytes.as_bytes(), codes)
        }
    }
}
fn crc(header: &[u8], data: &Data) -> [u8; 4] {
    let (first, second, codes) = parts(data);
    let mut hasher = crc32fast::Hasher::new();
    for bytes in [header, first, second, codes] {
        hasher.update(bytes);
    }
    hasher.finalize().to_le_bytes()
}
impl Entry {
    pub fn save(&self, data: &Data, formulas: Formulas) -> Result<bool> {
        if data.bytes() > MAX_PAYLOAD {
            return Ok(false);
        }
        let (first, second, codes) = parts(data);
        let mut head = Vec::with_capacity(HEADER);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&self.key);
        head.push(if codes.is_empty() {
            tag(data.kind())
        } else {
            21
        });
        for x in [
            data.len() as u32,
            formulas.count,
            formulas.missing,
            second.len() as u32,
        ] {
            head.extend_from_slice(&x.to_le_bytes());
        }
        let mut temp = NamedTempFile::new_in(self.path.parent().unwrap())?;
        for bytes in [&head[..], first, second, codes, &crc(&head, data)] {
            temp.write_all(bytes)?;
        }
        temp.flush()?;
        temp.persist(&self.path)?;
        Ok(true)
    }
    /// A missing, truncated, stale or corrupt column is a miss, never a
    /// partial result. Verify sizes before allocating any row arrays.
    pub fn load(&self, requested: Option<Kind>) -> Result<(Data, Formulas)> {
        let mut f = File::open(&self.path)?;
        let size = usize::try_from(f.metadata()?.len())?;
        let mut head = [0; HEADER];
        f.read_exact(&mut head)?;
        ensure!(
            &head[..8] == MAGIC && head[8..40] == self.key,
            "缓存标识不符"
        );
        let num = |offset: usize| u32::from_le_bytes(head[offset..offset + 4].try_into().unwrap());
        let n = num(41) as usize;
        let formulas = Formulas {
            count: num(45),
            missing: num(49),
            calculated: 0,
        };
        let extra = num(53) as usize;
        let kind = match head[40] {
            s @ 0..=18 => Kind::Int(s),
            19 => Kind::Float,
            20 | 21 => Kind::Text,
            _ => anyhow::bail!("缓存类型无效"),
        };
        let dictionary = head[40] == 21;
        let offsets = if dictionary {
            let bytes = size
                .checked_sub(HEADER + extra + n + TRAILER)
                .context("缓存字典长度不符")?;
            ensure!(
                (4..=1024).contains(&bytes) && bytes % 4 == 0,
                "缓存字典偏移无效"
            );
            bytes / 4
        } else {
            n
        };
        let len = match kind {
            Kind::Int(_) => {
                ensure!(extra == n, "整数列长度不符");
                9 * n
            }
            Kind::Float => {
                ensure!(extra == 0, "浮点列长度不符");
                8 * n
            }
            Kind::Text => 4 * offsets + extra + if dictionary { n } else { 0 },
        };
        ensure!(
            requested.is_none_or(|k| k == kind)
                && formulas.missing <= formulas.count
                && formulas.count as usize <= n
                && len <= MAX_PAYLOAD
                && size == HEADER + len + TRAILER,
            "缓存长度或类型不符"
        );
        let data = match kind {
            Kind::Int(scale) => {
                let mut values = vec![0i64; n];
                f.read_exact(cast_slice_mut(&mut values))?;
                let mut bits = vec![0u8; n];
                f.read_exact(&mut bits)?;
                ensure!(bits.iter().all(|&b| b <= 1), "缓存有效标记无效");
                let valid = bits.into_iter().map(|b| b == 1).collect();
                Data::Ints {
                    scale,
                    values,
                    valid,
                }
            }
            Kind::Float => {
                let mut values = vec![0f64; n];
                f.read_exact(cast_slice_mut(&mut values))?;
                ensure!(values.iter().all(|f| !f.is_infinite()), "浮点缓存无效");
                Data::Floats(values)
            }
            Kind::Text => {
                let mut ends = vec![0u32; offsets];
                f.read_exact(cast_slice_mut(&mut ends))?;
                let mut bytes = vec![0u8; extra];
                f.read_exact(&mut bytes)?;
                let bytes = String::from_utf8(bytes)?;
                ensure!(
                    ends.last().copied().unwrap_or(0) as usize == extra
                        && ends.is_sorted()
                        && ends.iter().all(|i| bytes.is_char_boundary(*i as usize)),
                    "文本列偏移无效"
                );
                let labels = Text { ends, bytes };
                if dictionary {
                    let mut codes = vec![0u8; n];
                    f.read_exact(&mut codes)?;
                    ensure!(
                        codes.iter().all(|&c| usize::from(c) < offsets),
                        "文本字典索引无效"
                    );
                    Data::Dictionary { labels, codes }
                } else {
                    Data::Text(labels)
                }
            }
        };
        let mut checksum = [0; TRAILER];
        f.read_exact(&mut checksum)?;
        ensure!(crc(&head, &data) == checksum, "缓存校验失败");
        Ok((data, formulas))
    }
}
