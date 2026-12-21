//! Random reads in a DEFLATE member. Keep a handful of plain blocks and a
//! decoder snapshot every few MiB, never an uncompressed copy of the sheet.
//! Earlier blocks can be revisited without restarting at the ZIP header.
use super::*;
use miniz_oxide::{
    DataFormat, MZFlush, MZStatus,
    inflate::stream::{InflateState, inflate},
};
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Seek, SeekFrom, Take},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};
use zip::CompressionMethod;

const BLOCK: usize = 128 * 1024;
const CACHE_BLOCKS: usize = 4;
const STEP: u64 = 2 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Member(Arc<Inner>);
struct Inner {
    source: Source,
    offset: u64,
    compressed: u64,
    size: u64,
    crc: u32,
    deflate: bool,
    cache: Mutex<Cache>,
    reached: AtomicU64,
}
#[derive(Default)]
struct Cache {
    blocks: VecDeque<(u64, Arc<Vec<u8>>)>,
    // Marks are added only in sequence. The first one is at STEP.
    marks: Vec<Mark>,
    live: Option<Decoder>,
}
#[derive(Clone)]
struct Mark {
    input: u64,
    output: u64,
    state: Option<Box<InflateState>>,
    checksum: crc32fast::Hasher,
}
struct Decoder {
    mark: Mark,
    input: BufReader<Take<SourceCursor>>,
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

impl Inner {
    fn restart(&self, mark: Option<&Mark>) -> io::Result<Decoder> {
        let mark = mark.cloned().unwrap_or_else(|| Mark {
            input: 0,
            output: 0,
            state: self
                .deflate
                .then(|| InflateState::new_boxed(DataFormat::Raw)),
            checksum: crc32fast::Hasher::new(),
        });
        let mut cur = self.source.cursor();
        cur.seek(SeekFrom::Start(self.offset + mark.input))?;
        Ok(Decoder {
            input: BufReader::with_capacity(32 * 1024, cur.take(self.compressed - mark.input)),
            mark,
        })
    }
    fn next_block(&self, decoder: &mut Decoder, target: &mut [u8]) -> io::Result<()> {
        let m = &mut decoder.mark;
        let final_block = m.output + target.len() as u64 == self.size;
        if let Some(state) = &mut m.state {
            let mut n = 0;
            loop {
                let src = decoder.input.fill_buf()?;
                // A full last buffer may still need to consume the end marker.
                let mut sentinel = [0; 1];
                let out = if n == target.len() {
                    &mut sentinel[..]
                } else {
                    &mut target[n..]
                };
                let step = inflate(state, src, out, MZFlush::None);
                m.input += step.bytes_consumed as u64;
                decoder.input.consume(step.bytes_consumed);
                n += step.bytes_written;
                if n > target.len() {
                    return Err(invalid("工作表超出声明的长度"));
                }
                match step.status {
                    Ok(MZStatus::StreamEnd) => {
                        if !final_block || n != target.len() || m.input != self.compressed {
                            return Err(invalid("压缩的工作表长度异常"));
                        }
                        break;
                    }
                    Ok(MZStatus::Ok) if step.bytes_consumed + step.bytes_written > 0 => {
                        if n == target.len() && !final_block {
                            break;
                        }
                    }
                    _ => return Err(invalid("工作表压缩数据损坏")),
                }
            }
        } else {
            decoder.input.read_exact(target)?;
            m.input += target.len() as u64;
        }
        m.output += target.len() as u64;
        m.checksum.update(target);
        if final_block && m.checksum.clone().finalize() != self.crc {
            return Err(invalid("工作表 CRC 校验失败"));
        }
        Ok(())
    }
}
impl Member {
    pub fn new(pkg: &Package, name: &str) -> Result<Self> {
        let mut zip = pkg.archive();
        let file = zip.by_name(name)?;
        let offset = file.data_start();
        let compressed = file.compressed_size();
        let size = file.size();
        ensure!(
            size <= u32::MAX as u64
                && offset
                    .checked_add(compressed)
                    .is_some_and(|n| n <= pkg.0.len()),
            "工作表范围异常"
        );
        let deflate = match file.compression() {
            CompressionMethod::Deflated => true,
            CompressionMethod::Stored if size == compressed => false,
            _ => bail!("不支持的工作表压缩格式"),
        };
        Ok(Self(Arc::new(Inner {
            source: pkg.0.clone(),
            offset,
            compressed,
            size,
            crc: file.crc32(),
            deflate,
            cache: Mutex::default(),
            reached: AtomicU64::default(),
        })))
    }
    pub fn len(&self) -> u64 {
        self.0.size
    }
    pub fn reached(&self) -> u64 {
        self.0.reached.load(Relaxed)
    }
    pub fn reader(&self) -> MemberReader {
        MemberReader {
            member: self.clone(),
            pos: 0,
            block: None,
        }
    }
    fn block(&self, start: u64) -> io::Result<Arc<Vec<u8>>> {
        let inner = &self.0;
        let mut cache = inner
            .cache
            .lock()
            .map_err(|_| invalid("工作表缓存不可用"))?;
        if let Some((_, bytes)) = cache.blocks.iter().find(|x| x.0 == start) {
            return Ok(bytes.clone());
        }
        inner.source.check()?;
        let point = (start / STEP).min(cache.marks.len() as u64);
        let mut decoder = match cache.live.take() {
            Some(d) if d.mark.output <= start && d.mark.output >= point * STEP => d,
            _ => inner.restart(if point == 0 {
                None
            } else {
                cache.marks.get(point as usize - 1)
            })?,
        };
        let mut data = vec![0; BLOCK];
        loop {
            let at = decoder.mark.output;
            let n = (inner.size - at).min(BLOCK as u64) as usize;
            inner.next_block(&mut decoder, &mut data[..n])?;
            let end = decoder.mark.output;
            if end == (cache.marks.len() as u64 + 1) * STEP && end < inner.size {
                cache.marks.push(decoder.mark.clone());
            }
            inner.reached.fetch_max(end, Relaxed);
            if at == start {
                data.truncate(n);
                break;
            }
        }
        cache.live = Some(decoder);
        let data = Arc::new(data);
        if cache.blocks.len() == CACHE_BLOCKS {
            cache.blocks.pop_front();
        }
        cache.blocks.push_back((start, data.clone()));
        Ok(data)
    }
    pub fn read_exact_at(&self, mut out: &mut [u8], mut pos: u64) -> io::Result<()> {
        if !pos
            .checked_add(out.len() as u64)
            .is_some_and(|e| e <= self.len())
        {
            return Err(invalid("工作表读取越界"));
        }
        while !out.is_empty() {
            let inner = (pos % BLOCK as u64) as usize;
            let block = self.block(pos - inner as u64)?;
            let n = out.len().min(block.len() - inner);
            out[..n].copy_from_slice(&block[inner..inner + n]);
            pos += n as u64;
            out = &mut out[n..];
        }
        Ok(())
    }
}
pub(super) struct MemberReader {
    member: Member,
    pos: u64,
    block: Option<Arc<Vec<u8>>>,
}
impl BufRead for MemberReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.pos >= self.member.len() {
            return Ok(&[]);
        }
        let off = (self.pos % BLOCK as u64) as usize;
        if self.block.is_none() {
            self.block = Some(self.member.block(self.pos - off as u64)?);
        }
        Ok(&self.block.as_ref().unwrap()[off..])
    }
    fn consume(&mut self, n: usize) {
        self.pos += n as u64;
        if self.pos.is_multiple_of(BLOCK as u64) || self.pos >= self.member.len() {
            self.block = None;
        }
    }
}
impl Read for MemberReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.fill_buf()?.read(out)?;
        self.consume(n);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corruption_after_a_valid_first_block_surfaces_on_demand() -> Result<()> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            "part",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        zip.write_all(&vec![7; BLOCK + 128])?;
        let mut bytes = zip.finish()?.into_inner();
        let start = ZipArchive::new(Cursor::new(&bytes))?
            .by_name("part")?
            .data_start();
        bytes[start as usize + BLOCK + 30] ^= 1;
        let pkg = Package::workbook(bytes)?;
        let part = Member::new(&pkg, "part")?;
        let mut buf = [0; 8];
        part.read_exact_at(&mut buf, 0)?;
        assert_eq!(buf, [7; 8]);
        let error = part.read_exact_at(&mut buf, BLOCK as u64).unwrap_err();
        assert!(error.to_string().contains("CRC"));
        Ok(())
    }
    #[test]
    fn random_reads_resume_from_checkpoints() -> Result<()> {
        for size in [BLOCK, 5 * 1024 * 1024 + 1] {
            let bytes: Vec<_> = (0..size)
                .map(|x| ((x.rotate_right(8) ^ x.wrapping_mul(137)) & 255) as u8)
                .collect();
            for method in [CompressionMethod::Deflated, CompressionMethod::Stored] {
                let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
                zip.start_file(
                    "part",
                    SimpleFileOptions::default().compression_method(method),
                )?;
                zip.write_all(&bytes)?;
                let pkg = Package::workbook(zip.finish()?.into_inner())?;
                let part = Member::new(&pkg, "part")?;
                assert_eq!(part.reached(), 0);
                for start in [0, size - 1024, size / 2, 1, size - 4096, size / 3] {
                    let mut out = [0; 1024];
                    part.read_exact_at(&mut out, start as u64)?;
                    assert!(bytes[start..start + 1024] == out);
                    if start == 0 {
                        assert_eq!(part.reached(), BLOCK as u64);
                    }
                }
                let mut out = Vec::new();
                part.reader().read_to_end(&mut out)?;
                assert!(out == bytes);
                let cache = part.0.cache.lock().unwrap();
                assert_eq!(cache.marks.len(), (size - 1) / STEP as usize);
                assert!(cache.blocks.len() <= CACHE_BLOCKS);
            }
        }
        Ok(())
    }
}
