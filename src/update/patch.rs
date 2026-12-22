//! Apply the BSDIFF40 payload produced by the site publisher.
use super::archive::LIMIT;
use anyhow::{Context, Result, ensure};
use bzip2::read::BzDecoder;
use std::io::Read;
// BSDIFF40 uses signed-magnitude little-endian integers, not two's complement.
fn number(stream: &mut impl Read) -> Result<i64> {
    let mut bytes = [0u8; 8];
    stream.read_exact(&mut bytes)?;
    let negative = bytes[7] & 0x80 != 0;
    bytes[7] &= 0x7f;
    let n = i64::from_le_bytes(bytes);
    Ok(if negative { -n } else { n })
}

pub(super) fn apply_patch(old: &[u8], patch: &[u8], size: usize) -> Result<Vec<u8>> {
    ensure!(patch.starts_with(b"BSDIFF40"), "差分格式错误");
    let mut data = &patch[8..];
    let n = usize::try_from(number(&mut data)?)?;
    let m = usize::try_from(number(&mut data)?)?;
    ensure!(number(&mut data)? == size as i64, "目标大小不匹配");
    let (control, tail) = data.split_at_checked(n).context("差分控制块缺失")?;
    let (diff, extra) = tail.split_at_checked(m).context("差分数据块缺失")?;
    let mut control = BzDecoder::new(control).take(LIMIT);
    let mut diff = BzDecoder::new(diff);
    let mut extra = BzDecoder::new(extra);
    let mut out = vec![0_u8; size];
    let mut pos = 0;
    let mut offset = 0i64;
    while pos < size {
        let add = usize::try_from(number(&mut control)?)?;
        let literal = usize::try_from(number(&mut control)?)?;
        let seek = number(&mut control)?;
        ensure!(
            add <= size - pos && literal <= size - pos - add,
            "差分块越界"
        );
        diff.read_exact(&mut out[pos..pos + add])?;
        let end = offset.checked_add(add as i64).context("差分偏移错误")?;
        // Bytes outside the previous file represent zero, per bspatch.
        let start = offset.max(0);
        let stop = end.min(old.len() as i64);
        if start < stop {
            let at = pos + (start - offset) as usize;
            for (delta, byte) in out[at..]
                .iter_mut()
                .zip(&old[start as usize..stop as usize])
            {
                *delta = delta.wrapping_add(*byte);
            }
        }
        offset = end.checked_add(seek).context("差分偏移错误")?;
        pos += add;
        extra.read_exact(&mut out[pos..pos + literal])?;
        pos += literal;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bzip2::{Compression, write::BzEncoder};
    use std::io::Write;

    fn compress(data: &[u8]) -> Vec<u8> {
        let mut buf = BzEncoder::new(Vec::new(), Compression::fast());
        buf.write_all(data).unwrap();
        buf.finish().unwrap()
    }

    #[test]
    fn restores_negative_seeks_wrapping_add_and_extra_bytes_with_bounds() {
        let control = [2_u64, 1, (1 << 63) | 2, 1, 0, 0];
        let ctrl = compress(
            &control
                .into_iter()
                .flat_map(u64::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        let diff = compress(&[1, 255, 2]);
        let mut patch = b"BSDIFF40".to_vec();
        for n in [ctrl.len(), diff.len(), 4] {
            patch.extend_from_slice(&(n as u64).to_le_bytes());
        }
        patch.extend(ctrl);
        patch.extend(diff);
        patch.extend(compress(b"!"));
        assert_eq!(apply_patch(b"ab", &patch, 4).unwrap(), b"ba!c");
        for n in [0, 10, 32, patch.len() / 2] {
            assert!(apply_patch(b"ab", &patch[..n], 4).is_err());
        }
        assert!(apply_patch(b"ab", &patch, 3).is_err());
        patch[24] = 2;
        assert!(apply_patch(b"ab", &patch, 2).is_err());
        patch[8..16].fill(255);
        assert!(apply_patch(b"ab", &patch, 2).is_err());
    }
}
