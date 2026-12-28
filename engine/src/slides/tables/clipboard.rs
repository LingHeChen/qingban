//! Convert the displayed values of a spreadsheet selection to a single native
//! table. A slide has a fixed canvas, so reject an oversized selection before
//! building a drawing or mutating the page. Never truncate rows to fit.
use super::*;

const TOO_LARGE: &str = "所选区域过大，请分批粘贴到不同幻灯片";

impl Shape {
    /// A trusted size is available only for an in-app spreadsheet transfer.
    /// Plain multiline text and irregular, tab-indented prose remain text.
    pub fn from_spreadsheet(
        text: &str,
        extent: Option<(usize, usize)>,
        [width, height]: [f32; 2],
    ) -> Result<Option<Self>> {
        if extent == Some((1, 1)) || extent.is_none() && !text.contains('\t') {
            return Ok(None);
        }
        ensure!(text.len() <= 256 * 1024, TOO_LARGE);
        let mut rows: Vec<Vec<String>> = Vec::new();
        sheet::read_tsv(text, |r, c, s| {
            ensure!(r < 128 && c < 128 && (r + 1) * (c + 1) <= 2048, TOO_LARGE);
            if r == rows.len() {
                rows.push(Vec::new());
            }
            rows[r].push(if s.contains('\r') {
                s.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                s
            });
            Ok(())
        })?;
        let nr = rows.len();
        let nc = rows.first().map_or(0, Vec::len);
        let regular = nr > 0 && nc > 0 && rows.iter().all(|row| row.len() == nc);
        if let Some(size) = extent {
            ensure!(regular && size == (nr, nc), "复制区域已变化，请重新复制");
        } else if !regular || nc == 1 || rows.iter().all(|row| row[0].trim().is_empty()) {
            return Ok(None);
        }
        let mut table = SlideTable::new(nr, nc)?;
        if nr == 1 || rows[0].iter().any(|s| numeric(s)) {
            table.apply_style(table.accent, false, true);
        }
        for (cells, row) in table.cells.iter_mut().zip(rows) {
            for (cell, text) in cells.iter_mut().zip(row) {
                if numeric(&text) {
                    cell.body.style.align = Align::Right;
                }
                cell.set_text(text);
            }
        }
        let [w, h] = fit(&mut table, width * 0.88, height * 0.8)?;
        let rect = [(width - w) * 0.5, (height - h) * 0.5, w, h];
        Shape::from_graphic(rect, Graphic::Table(table)).map(Some)
    }
}

fn numeric(s: &str) -> bool {
    let s = s.trim().trim_end_matches(['%', '％']);
    s.parse::<f64>().is_ok_and(f64::is_finite)
}

fn em(c: char) -> f32 {
    match c {
        '\t' => 4.,
        'A'..='Z' | 'w' | 'm' => 0.78,
        _ if c.is_ascii() => 0.62,
        _ => 1.05,
    }
}

fn lines(text: &str, width: f32) -> usize {
    let mut count = 1;
    let mut used = 0.;
    for ch in text.chars() {
        if ch == '\n' {
            count += 1;
            used = 0.;
        } else {
            let advance = em(ch);
            if used + advance > width && used > 0. {
                count += 1;
                used = 0.;
            }
            used += advance;
        }
    }
    count
}

fn fit(table: &mut SlideTable, max_w: f32, max_h: f32) -> Result<[f32; 2]> {
    // Resolve the widths of short columns first, giving long labels the
    // remaining space. Estimate wrapping in ems including explicit breaks.
    let mut units = vec![5.5_f32; table.cols()];
    for row in &table.cells {
        for (col, cell) in row.iter().enumerate() {
            for line in cell.body.text.split('\n') {
                units[col] = units[col].max(line.chars().map(em).sum::<f32>() + 1.3);
            }
        }
    }
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_unstable_by(|&i, &j| units[i].total_cmp(&units[j]));
    for size in (8..=16).rev() {
        let size = size as f32;
        if max_w < size * 3. * units.len() as f32 {
            continue;
        }
        let mut remaining = max_w;
        for (index, &col) in order.iter().enumerate() {
            let w = (units[col] * size).min(remaining / (units.len() - index) as f32);
            table.widths[col] = w;
            remaining -= w;
        }
        for (h, row) in table.heights.iter_mut().zip(&table.cells) {
            let n = row
                .iter()
                .zip(&table.widths)
                .map(|(c, w)| lines(&c.body.text, w / size - 1.))
                .max()
                .unwrap_or(1);
            *h = size * (1.32 * n as f32 + 0.75);
        }
        let height = table.heights.iter().sum::<f32>();
        if height <= max_h {
            for cell in table.cells.iter_mut().flatten() {
                cell.margins = [size * 0.45, size * 0.22, size * 0.45, size * 0.22];
                cell.body.style.size = size;
                cell.body.sync_text();
            }
            return Ok([table.widths.iter().sum(), height]);
        }
    }
    bail!("整块数据无法在这一页清晰显示，请缩小复制范围")
}
