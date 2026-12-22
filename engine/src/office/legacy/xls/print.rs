//! Map only simple local print areas and title rows. Never execute names.
use super::*;

pub(super) fn name(record: &[u8], tabs: &[Tab], links: &[Option<String>]) -> Option<String> {
    if word(record, 0).ok()? & 0x20 == 0 || byte(record, 3).ok()? != 1 {
        return None;
    }
    let local = word(record, 8).ok()?.checked_sub(1)?;
    let index = tabs.iter().position(|t| t.index == local)?;
    let start = 16 + (byte(record, 14).ok()? & 1) as usize;
    let kind = byte(record, 15).ok()?;
    let tokens = slice(record, start, word(record, 4).ok()?).ok()?;
    if tokens.len() != 11 || tokens[0] != 0x3b {
        return None;
    }
    let prefix = links.get(word(tokens, 1).ok()?)?.as_deref()?;
    if prefix != format!("'{}'!", tabs[index].name.replace('\'', "''")) {
        return None;
    }
    let a = word(tokens, 3).ok()? + 1;
    let b = word(tokens, 5).ok()? + 1;
    let c = word(tokens, 7).ok()?;
    let d = word(tokens, 9).ok()?;
    if a > b || c > d || d > 255 {
        return None;
    }
    let (key, range) = match kind {
        6 => (
            "Print_Area",
            format!("${}${a}:${}${b}", column(c), column(d)),
        ),
        7 if c == 0 && d == 255 => ("Print_Titles", format!("${a}:${b}")),
        _ => return None,
    };
    Some(format!(
        r#"<definedName name="_xlnm.{key}" localSheetId="{index}">{}{range}</definedName>"#,
        esc(prefix)
    ))
}

#[derive(Default)]
pub(super) struct Page {
    setup: Option<(usize, &'static str)>,
    margins: [Option<f64>; 6],
    breaks: BTreeSet<usize>,
}
impl Page {
    pub fn accept(&mut self, kind: usize, b: &[u8]) -> Result<()> {
        match kind {
            0x26..=0x29 => self.margins[kind - 0x26] = Some(number(b, 0)?),
            0xa1 => {
                let flags = word(b, 10)?;
                let paper = word(b, 0)?;
                if flags & 4 == 0 && paper > 0 {
                    self.setup = Some((
                        paper,
                        if flags & 2 != 0 {
                            "portrait"
                        } else {
                            "landscape"
                        },
                    ));
                }
                if b.len() >= 32 {
                    self.margins[4] = Some(number(b, 16)?);
                    self.margins[5] = Some(number(b, 24)?);
                }
            }
            0x1b => {
                for entry in slice(b, 2, 6 * word(b, 0)?)?.chunks_exact(6) {
                    let row = word(entry, 0)?;
                    if row != 0 && self.breaks.len() < 1000 {
                        self.breaks.insert(row);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn write(&self, out: &mut dyn Write) -> Result<()> {
        if self.margins[..4].iter().any(Option::is_some) {
            let margin = |i: usize, f| {
                self.margins[i]
                    .filter(|v| (0.0..=100.).contains(v))
                    .unwrap_or(f)
            };
            write!(
                out,
                r#"<pageMargins left="{}" right="{}" top="{}" bottom="{}" header="{}" footer="{}"/>"#,
                margin(0, 0.7),
                margin(1, 0.7),
                margin(2, 0.75),
                margin(3, 0.75),
                margin(4, 0.3),
                margin(5, 0.3)
            )?;
        }
        if let Some((paper, orientation)) = self.setup {
            write!(
                out,
                r#"<pageSetup paperSize="{paper}" orientation="{orientation}"/>"#
            )?;
        }
        let n = self.breaks.len();
        if n != 0 {
            write!(out, r#"<rowBreaks count="{n}" manualBreakCount="{n}">"#)?;
            for r in &self.breaks {
                write!(out, r#"<brk id="{r}" max="16383" man="1"/>"#)?;
            }
            out.write_all(b"</rowBreaks>")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_must_reference_the_same_internal_sheet() {
        let tabs = [Tab {
            chart: false,
            offset: 0,
            name: "Sheet1".into(),
            state: "visible",
            index: 0,
        }];
        let links = [Some("'Sheet1'!".to_string())];
        let mut area = [
            32, 0, 0, 1, 11, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 6, 0x3b, 0, 0, 0, 0, 4, 0, 0, 0, 2, 0,
        ];
        assert!(
            name(&area, &tabs, &links)
                .unwrap()
                .contains("'Sheet1'!$A$1:$C$5")
        );
        assert!(name(&area, &tabs, &[None]).is_none());
        area[15] = 7;
        area[25] = 255;
        assert!(
            name(&area, &tabs, &links)
                .unwrap()
                .contains("'Sheet1'!$1:$5")
        );
    }
}
