//! Text formats keep their encoding and line endings across a round-trip.
use anyhow::{Context, Result, ensure};
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gbk,
}

// GBK has no marker. If an edit removes the last invalid UTF-8 sequence,
// reopening can change characters even though the bytes encoded successfully.
// Test the complete stream, never individual CSV records. Carry at most the
// incomplete UTF-8 code point between encoder chunks.
#[derive(Default)]
pub(crate) struct GbkStream {
    bytes: usize,
    different: bool,
    invalid_utf8: bool,
    starts_with_bom: bool,
    carry: Vec<u8>,
}

impl GbkStream {
    pub fn written(&self) -> usize {
        self.bytes
    }

    pub fn write(&mut self, out: &mut (impl Write + ?Sized), mut text: &str) -> Result<()> {
        ensure!(!text.contains('\0'), "文本中包含空字符，请先移除");
        while !text.is_empty() {
            let (piece, rest) = text.split_at(text.floor_char_boundary(64 * 1024));
            let (bytes, _, errors) = encoding_rs::GBK.encode(piece);
            ensure!(!errors, "有字符无法保存为 GBK，请选择 UTF-8 编码");
            self.bytes += bytes.len();
            if !self.invalid_utf8 {
                self.different |= piece.as_bytes() != bytes.as_ref();
                if self.different {
                    self.carry.extend_from_slice(&bytes);
                    if self.carry.len() == self.bytes {
                        self.starts_with_bom = self.carry.starts_with(Encoding::Utf8Bom.bom());
                    }
                    match std::str::from_utf8(&self.carry) {
                        Ok(_) => self.carry.clear(),
                        Err(e) if e.error_len().is_none() => {
                            self.carry.drain(..e.valid_up_to());
                        }
                        Err(_) => self.invalid_utf8 = true,
                    }
                }
            }
            out.write_all(&bytes)?;
            text = rest;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        ensure!(
            !self.starts_with_bom
                && (!self.different || self.invalid_utf8 || !self.carry.is_empty()),
            "GBK 内容重新打开时会被误识别，请先在工具栏转为 UTF-8"
        );
        Ok(())
    }
}

impl Encoding {
    pub fn read(mut bytes: Vec<u8>) -> Result<(Self, String)> {
        let (encoding, text) =
            if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
                let le = bytes[0] == 0xff;
                let codec = if le {
                    encoding_rs::UTF_16LE
                } else {
                    encoding_rs::UTF_16BE
                };
                let text = codec
                    .decode_without_bom_handling_and_without_replacement(&bytes[2..])
                    .context("UTF-16 文本不完整，无法安全读取")?;
                (
                    if le { Self::Utf16Le } else { Self::Utf16Be },
                    text.into_owned(),
                )
            } else if bytes.starts_with(b"\xef\xbb\xbf") {
                bytes.drain(..3);
                (
                    Self::Utf8Bom,
                    String::from_utf8(bytes).context("文件包含无效的 UTF-8 字符")?,
                )
            } else {
                match String::from_utf8(bytes) {
                    Ok(text) => (Self::Utf8, text),
                    Err(e) => {
                        let text = encoding_rs::GBK
                            .decode_without_bom_handling_and_without_replacement(e.as_bytes())
                            .context("无法识别编码，请将文件转为 UTF-8 后重试")?;
                        let (roundtrip, _, errors) = encoding_rs::GBK.encode(&text);
                        ensure!(
                            !errors && roundtrip.as_ref() == e.as_bytes(),
                            "该文件无法无损保存为 GBK，请先转为 UTF-8"
                        );
                        (Self::Gbk, text.into_owned())
                    }
                }
            };
        ensure!(!text.contains('\0'), "文本文件包含二进制数据或编码不正确");
        Ok((encoding, text))
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Gbk => "GBK",
        }
    }
    pub fn bom(self) -> &'static [u8] {
        match self {
            Self::Utf8Bom => b"\xef\xbb\xbf",
            Self::Utf16Le => b"\xff\xfe",
            Self::Utf16Be => b"\xfe\xff",
            _ => &[],
        }
    }
    pub fn write(self, out: &mut (impl Write + ?Sized), text: &str) -> Result<()> {
        ensure!(!text.contains('\0'), "文本中包含空字符，请先移除");
        match self {
            Self::Utf8 | Self::Utf8Bom => out.write_all(text.as_bytes())?,
            Self::Gbk => {
                let mut stream = GbkStream::default();
                stream.write(out, text)?;
                stream.finish()?;
            }
            Self::Utf16Le | Self::Utf16Be => {
                for unit in text.encode_utf16() {
                    let pair = if self == Self::Utf16Le {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    };
                    out.write_all(&pair)?;
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn newline(s: &str) -> &'static str {
    match s.find(['\r', '\n']).map(|i| &s.as_bytes()[i..]) {
        Some([b'\r', b'\n', ..]) => "\r\n",
        Some([b'\r', ..]) => "\r",
        _ => "\n",
    }
}
