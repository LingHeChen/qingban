use super::*;

// Keep row and column labels as text. In particular, a CSV label beginning
// with '=' must not be turned into an executable workbook formula.
fn label(sh: &mut Sheet, at: Coord, s: &str) -> Result<()> {
    ensure!(
        s.encode_utf16().count() <= 32_767,
        "分组标签过长，请缩小范围"
    );
    let text = if s.is_empty() {
        "（空白）".into()
    } else if s.starts_with(['=', '\'']) || numeric(s) {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    ensure!(
        sh.set_input(at, text),
        "不能写入 {}，已取消汇总",
        address(at)
    );
    Ok(())
}
fn put(sh: &mut Sheet, at: Coord, n: Option<f64>) -> Result<()> {
    if let Some(n) = n {
        let raw = n.to_string();
        let raw = if numeric(&raw) {
            raw
        } else {
            format!("{n:.14e}")
        };
        ensure!(
            numeric(&raw) && sh.set_input(at, raw),
            "{} 的汇总值超出精度范围",
            address(at)
        );
    }
    Ok(())
}

impl Table {
    pub(super) fn write(&self, spec: Pivot, sh: &mut Sheet, p: &Progress) -> Result<()> {
        let rows = self.rows.sorted(spec.sort, spec.aggregate);
        let cols = self.columns.sorted(Sort::Name, spec.aggregate);
        let right = cols.len() + usize::from(spec.totals && spec.split.is_some());
        let bottom = rows.len() + usize::from(spec.totals);
        let header = Format {
            bold: true,
            color: 0xffffff,
            fill: Some(0x147963),
            align: Some(Align::Center),
            vertical: Vertical::Center,
            ..Format::default()
        };
        let emphasis = Format {
            bold: true,
            color: 0x125d50,
            fill: Some(0xe2f3ee),
            vertical: Vertical::Center,
            ..Format::default()
        };
        let caption = format!("{} · {}", self.value_name, spec.aggregate.caption());
        let key = if spec.split.is_some() {
            format!("{} / {caption}", self.group_name)
        } else {
            self.group_name.clone()
        };
        label(sh, (0, 0), &key)?;
        sh.set_width(
            0,
            (key.chars().count() as f32 * 15. + 28.).clamp(190., 340.),
        );
        for (j, &(name, _)) in cols.iter().enumerate() {
            let heading = if spec.split.is_some() { name } else { &caption };
            label(sh, (0, j + 1), heading)?;
            sh.set_width(
                j + 1,
                (heading.chars().count() as f32 * 14. + 20.).clamp(136., 260.),
            );
        }
        if right > cols.len() {
            label(sh, (0, right), "总计")?;
            sh.set_width(right, 148.);
        }
        for c in 0..=right {
            sh.set_style((0, c), header);
        }
        for (i, &(name, row)) in rows.iter().enumerate() {
            if i.is_multiple_of(64) {
                p.check()?;
            }
            label(sh, (i + 1, 0), name)?;
            for (j, &(_, col)) in cols.iter().enumerate() {
                let stat = self.cells.get(&(row, col));
                put(
                    sh,
                    (i + 1, j + 1),
                    stat.and_then(|s| s.value(spec.aggregate)),
                )?;
            }
            if right > cols.len() {
                let at = (i + 1, right);
                put(sh, at, self.rows.totals[row].value(spec.aggregate))?;
                sh.set_style(at, emphasis);
            }
        }
        if spec.totals {
            label(sh, (bottom, 0), "总计")?;
            for (j, &(_, col)) in cols.iter().enumerate() {
                put(
                    sh,
                    (bottom, j + 1),
                    self.columns.totals[col].value(spec.aggregate),
                )?;
            }
            if right > cols.len() {
                put(sh, (bottom, right), self.total.value(spec.aggregate))?;
            }
            for c in 0..=right {
                sh.set_style((bottom, c), emphasis);
            }
        }
        sh.set_frozen_panes((1, 1));
        Ok(())
    }
}
