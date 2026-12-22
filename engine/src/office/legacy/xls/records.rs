use super::*;

#[derive(Clone, Copy)]
pub(super) struct Records<'a>(pub &'a [u8]);
impl<'a> Records<'a> {
    pub fn read(&mut self) -> Result<(usize, &'a [u8])> {
        let kind = word(self.0, 0)?;
        let len = word(self.0, 2)?;
        let payload = slice(self.0, 4, len)?;
        self.0 = &self.0[4 + len..];
        Ok((kind, payload))
    }
    pub fn peek(&self) -> Option<usize> {
        word(self.0, 0).ok()
    }
    pub fn start(&mut self, section: usize) -> Result<()> {
        let (kind, head) = self.read()?;
        ensure!(
            kind == 0x809 && word(head, 0)? == 0x600,
            "目前支持 Excel 97–2003（BIFF8）工作簿"
        );
        ensure!(word(head, 2)? == section, "工作簿分区与目录不匹配");
        Ok(())
    }
}

// The first byte of a CONTINUE is an encoding switch only *within*
// character data. A split between strings, formatting runs or extensions
// has no such byte. Keep the UTF-16 units together across record boundaries.
pub(super) struct Strings<'a> {
    pub data: &'a [u8],
    pub rest: Records<'a>,
}
impl<'a> Strings<'a> {
    pub fn new(data: &'a [u8], rest: Records<'a>) -> Self {
        Self { data, rest }
    }
    fn next(&mut self) -> Result<()> {
        let (id, more) = self.rest.read()?;
        ensure!(id == 0x3c && !more.is_empty(), "工作簿文本续行缺失");
        self.data = more;
        Ok(())
    }
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        if self.data.is_empty() {
            self.next()?;
        }
        let b = slice(self.data, 0, len)?;
        self.data = &self.data[len..];
        Ok(b)
    }
    fn skip(&mut self, mut n: usize) -> Result<()> {
        while n != 0 {
            if self.data.is_empty() {
                self.next()?;
            }
            let m = n.min(self.data.len());
            self.data = &self.data[m..];
            n -= m;
        }
        Ok(())
    }
    pub fn read(&mut self, short: bool) -> Result<String> {
        let mut n = if short {
            self.take(1)?[0] as usize
        } else {
            word(self.take(2)?, 0)?
        };
        let flags = self.take(1)?[0];
        let runs = if flags & 8 != 0 {
            word(self.take(2)?, 0)?
        } else {
            0
        };
        let extra = if flags & 4 != 0 {
            dword(self.take(4)?, 0)?
        } else {
            0
        };
        let mut wide = flags & 1 != 0;
        let mut chars = Vec::with_capacity(n.min(4096));
        while n > 0 {
            if self.data.is_empty() {
                self.next()?;
                wide = self.take(1)?[0] & 1 != 0;
            }
            let width = if wide { 2 } else { 1 };
            let count = (self.data.len() / width).min(n);
            ensure!(count > 0, "工作簿字符被截断");
            let bytes = self.take(count * width)?;
            if wide {
                chars.extend(
                    bytes
                        .chunks_exact(2)
                        .map(|s| u16::from_le_bytes([s[0], s[1]])),
                );
            } else {
                chars.extend(bytes.iter().map(|b| *b as u16));
            }
            n -= count;
        }
        self.skip(4 * runs + extra)?;
        Ok(String::from_utf16_lossy(&chars))
    }
}
pub(super) fn string(data: &[u8], pos: usize, short: bool) -> Result<String> {
    Strings::new(data.get(pos..).context("工作簿字符串缺失")?, Records(&[])).read(short)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switched_encoding_and_rich_text_continuations() {
        let records = Records(&[
            0x3c, 0, 4, 0, 1, 0x2d, 0x4e, 3, 0x3c, 0, 3, 0, 0, 0, 0, 0x3c, 0, 4, 0, 1, 0, 0, 65,
        ]);
        let mut s = Strings::new(&[2, 0, 8, 1, 0, 66], records);
        assert_eq!(s.read(false).unwrap(), "B中");
        assert_eq!(s.read(false).unwrap(), "A");
        assert!(s.read(false).is_err());
    }
}
