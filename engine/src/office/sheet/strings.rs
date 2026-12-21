//! Shared text is a forward-only XML table. Stop at the requested id and
//! resume from the existing decoder when a later row needs more text.
use super::{
    member::{Member, MemberReader},
    *,
};
use quick_xml::{Reader, events::Event};
use std::sync::Mutex;

const PART: &str = "xl/sharedStrings.xml";
#[derive(Default)]
pub(super) struct Strings(Mutex<Table>);
#[derive(Default)]
struct Table {
    reader: Option<Reader<MemberReader>>,
    scratch: Vec<u8>,
    values: Vec<String>,
    failed: Option<String>,
}
impl Strings {
    pub fn new(pkg: &Package) -> Result<Self> {
        if pkg.1.index_for_name(PART).is_none() {
            return Ok(Self::default());
        }
        let member = Member::new(pkg, PART)?;
        ensure!(member.len() <= 256 * 1024 * 1024, "共享文本过大");
        Ok(Self(Mutex::new(Table {
            reader: Some(Reader::from_reader(member.reader())),
            ..Default::default()
        })))
    }
    pub fn len(&self) -> usize {
        self.0.lock().map_or(0, |t| t.values.len())
    }
    pub fn get(&self, id: usize) -> Result<String> {
        ensure!(id < 5_000_000, "工作簿中共享文本索引超出范围");
        let mut t = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("无法读取共享文本"))?;
        while t.values.len() <= id {
            if let Some(err) = &t.failed {
                bail!("{err}")
            }
            match t.next() {
                Ok(text) => t.values.push(text),
                Err(e) => {
                    t.failed = Some(e.to_string());
                    return Err(e);
                }
            }
        }
        Ok(t.values[id].clone())
    }
}
impl Table {
    fn next(&mut self) -> Result<String> {
        let xml = self.reader.as_mut().context("工作簿缺少共享文本表")?;
        let mut current = String::new();
        let (mut in_text, mut pronunciation) = (false, false);
        loop {
            self.scratch.clear();
            match xml.read_event_into(&mut self.scratch)? {
                Event::Start(t) => match t.local_name().as_ref() {
                    "rPh" => pronunciation = true,
                    "t" => in_text = !pronunciation,
                    _ => (),
                },
                Event::Empty(t) if t.local_name().as_ref() == "si" => return Ok(current),
                Event::End(t) => match t.local_name().as_ref() {
                    "t" => in_text = false,
                    "rPh" => pronunciation = false,
                    "si" => return Ok(current),
                    _ => (),
                },
                Event::Text(t) if in_text => current.push_str(&t.xml10_content()),
                Event::CData(t) if in_text => current.push_str(&t),
                Event::GeneralRef(r) if in_text => {
                    if let Some(ch) = r.resolve_char_ref()? {
                        current.push(ch)
                    } else {
                        current.push_str(
                            quick_xml::escape::resolve_predefined_entity(&r)
                                .context("无法识别工作表中的字符实体")?,
                        )
                    }
                }
                Event::DocType(_) => bail!("不支持包含 DTD 的电子表格"),
                Event::Eof => bail!("工作簿共享文本索引无效"),
                _ => (),
            }
            ensure!(current.len() <= 2 * 1024 * 1024, "工作簿中共享文本过长");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progressive_shared_strings_with_rich_text() -> Result<()> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(PART, SimpleFileOptions::default())?;
        let s = r#"<sst><si><t> A&amp;B &#x4E2D;&#25991; </t></si><si/><si><r><t>富</t></r><rPh><t>拼音</t></rPh><r><t><![CDATA[文本]]></t></r></si></sst>"#;
        zip.write_all(s.as_bytes())?;
        let pkg = Package::workbook(zip.finish()?.into_inner())?;
        let strings = Strings::new(&pkg)?;
        assert_eq!(strings.len(), 0);
        assert_eq!(strings.get(0)?, " A&B 中文 ");
        assert_eq!(strings.len(), 1);
        assert_eq!(strings.get(2)?, "富文本");
        assert_eq!(strings.get(1)?, "");
        assert_eq!(strings.len(), 3);
        assert!(strings.get(3).is_err());
        assert_eq!(strings.get(0)?, " A&B 中文 ");
        Ok(())
    }
}
