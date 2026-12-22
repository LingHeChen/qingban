//! Import, no-op save, edit, reopen and optional PDF checks for one local
//! document. Output is aggregate counts only, never text or sheet contents.
use anyhow::{Context, Result, ensure};
use qingban_engine::{
    Body,
    office::slides::{ChartKind, Graphic, Shape, SmartLayout, TableSpan},
};
use serde_json::json;
use std::path::Path;

const MARK: &str = "QB · 校验 <&>";
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Read,
    Rename,
    Restructure,
}

/// Kept only in memory. Compare actual values, series order, merged
/// rectangles, node levels and pictures, not just aggregate counts.
#[derive(PartialEq)]
enum Payload {
    Table(Vec<Vec<String>>, Vec<TableSpan>),
    Chart(ChartKind, String, String, Vec<(ChartKind, bool)>),
    Diagram(SmartLayout, Vec<(String, usize, bool, bool)>),
}
fn payload(g: &Graphic) -> Payload {
    match g {
        Graphic::Table(t) => {
            let mut spans = t.spans().to_vec();
            spans.sort_by_key(|s| (s.row, s.col));
            Payload::Table(
                t.cells
                    .iter()
                    .map(|r| r.iter().map(|c| c.body.text.clone()).collect())
                    .collect(),
                spans,
            )
        }
        Graphic::Chart(c) => Payload::Chart(
            c.kind,
            c.title.clone(),
            c.tsv(),
            c.series.iter().map(|s| (s.kind, s.secondary)).collect(),
        ),
        Graphic::SmartArt(a) => Payload::Diagram(
            a.layout,
            a.nodes
                .iter()
                .map(|p| (p.text.clone(), p.level, p.assistant, p.picture().is_some()))
                .collect(),
        ),
    }
}
fn compare(expected: &Counts, got: &Counts) -> Result<()> {
    ensure!(
        expected.contents.len() == got.contents.len(),
        "回存后图形数量变化"
    );
    for (i, (a, b)) in expected.contents.iter().zip(&got.contents).enumerate() {
        if a != b {
            let issue = match (a, b) {
                (Payload::Table(x, s), Payload::Table(y, t)) => {
                    if s != t {
                        "合并区域"
                    } else if x.len() != y.len() {
                        "表格行数"
                    } else {
                        "表格文字"
                    }
                }
                (Payload::Chart(k, n, v, _), Payload::Chart(l, m, w, _)) => {
                    if k != l {
                        "图表类型"
                    } else if n != m {
                        "标题"
                    } else if v != w {
                        "图表数据"
                    } else {
                        "系列或坐标轴"
                    }
                }
                (Payload::Diagram(x, p), Payload::Diagram(y, q)) => {
                    if x != y {
                        "SmartArt 布局"
                    } else if p.len() != q.len() {
                        "节点数"
                    } else {
                        "节点文字、层级或图片"
                    }
                }
                _ => "对象类型",
            };
            anyhow::bail!("第 {} 个图形回存后{issue}变化", i + 1);
        }
    }
    Ok(())
}
#[derive(Default)]
struct Counts {
    contents: Vec<Payload>,
    tables: usize,
    charts: usize,
    diagrams: usize,
    cached: usize,
    ink: usize,
    locked: usize,
    edits: usize,
    verified: usize,
    nodes: usize,
    values: usize,
    empty: usize,
    cells: usize,
}
impl Counts {
    fn visit(&mut self, s: &Shape, mode: Mode) -> Result<Option<Graphic>> {
        let Some(g) = s.graphic() else {
            if let Some(group) = &s.design.group {
                for child in &group.objects {
                    self.visit(child, Mode::Read)?;
                }
            }
            return Ok(None);
        };
        let group = s.design.group.as_ref().context("图形没有绘图列表")?;
        ensure!(!group.objects.is_empty(), "绘图列表为空");
        for el in &group.objects {
            ensure!(
                [el.x, el.y, el.w, el.h].iter().all(|v| v.is_finite()),
                "绘图坐标异常"
            );
        }
        self.ink += group.objects.len();
        let mut g = g.clone();
        let edit = mode != Mode::Read && !s.design.locked;
        let already = match &mut g {
            Graphic::Table(t) => {
                self.tables += 1;
                self.cells += t.rows() * t.cols();
                let c = &mut t.cells[0][0];
                let already = c.body.text == MARK;
                if mode == Mode::Rename && edit {
                    c.set_text(MARK);
                }
                if mode == Mode::Restructure && edit {
                    let end = t.rows();
                    t.insert_row(end)?;
                    t.cells[end][0].set_text("合计");
                }
                already
            }
            Graphic::Chart(c) => {
                self.charts += 1;
                let n = c
                    .series
                    .iter()
                    .map(|s| s.values.iter().flatten().count())
                    .sum::<usize>();
                self.empty += usize::from(n == 0);
                self.values += n;
                let already = c.title == MARK;
                if mode == Mode::Rename && edit {
                    c.title = MARK.into();
                }
                if mode == Mode::Restructure && edit {
                    **c = c.with_cell(1, 1, "12345.625")?;
                }
                already
            }
            Graphic::SmartArt(a) => {
                self.diagrams += 1;
                self.nodes += a.nodes.len();
                self.cached += usize::from(a.has_drawing());
                let already = a.nodes[0].text == MARK;
                if mode == Mode::Rename && edit {
                    a.nodes[0].text = MARK.into();
                }
                if mode == Mode::Restructure && edit {
                    let at = a.add_after(0, false)?;
                    a.nodes[at].text = "新增 · 校验".into();
                }
                already
            }
        };
        self.verified += usize::from(already);
        self.locked += usize::from(s.design.locked);
        self.contents.push(payload(&g));
        if !edit {
            return Ok(None);
        }
        self.edits += 1;
        Ok(Some(g))
    }
    fn scan(body: &mut Body, mode: Mode) -> Result<Self> {
        let mut out = Self::default();
        match body {
            Body::Slides(d) => {
                for page in &mut d.slides {
                    for s in &mut page.shapes {
                        if let Some(g) = out.visit(s, mode)? {
                            s.set_graphic(g)?;
                        }
                    }
                }
            }
            Body::Word(d) => {
                for p in &mut d.lines {
                    for item in &mut p.drawings {
                        if let Some(o) = item.object()
                            && let Some(g) = out.visit(o.shape(), mode)?
                        {
                            item.update_object(g)?;
                        }
                    }
                }
            }
            Body::Sheet(b) => {
                for sh in &mut b.sheets {
                    let count = sh.drawings().len();
                    if let Some(e) = sh.drawing_error() {
                        anyhow::bail!("工作表绘图读取失败 {e}");
                    }
                    for i in 0..count {
                        if let Some(g) = out.visit(
                            sh.drawings()[i].object.shape(),
                            if !sh.readonly() || sh.chart_sheet() {
                                mode
                            } else {
                                Mode::Read
                            },
                        )? {
                            sh.update_graphic(i, g)?;
                        }
                    }
                }
            }
            _ => anyhow::bail!("文件格式不匹配"),
        }
        Ok(out)
    }
    fn total(&self) -> [usize; 3] {
        [self.tables, self.charts, self.diagrams]
    }
}
fn inspect(path: &Path) -> Result<()> {
    let original = std::fs::read(path)?;
    let legacy = qingban_engine::office::legacy::target(path).is_some();
    let mut body = Body::open(path)?;
    let baseline = if legacy {
        let bytes = body.bytes()?;
        body = Body::read(body.kind(), bytes.clone())?;
        bytes
    } else {
        original.clone()
    };
    let unchanged = body.bytes()? == baseline;
    let before = Counts::scan(&mut body, Mode::Read)?;
    let dir = std::env::var_os("QINGBAN_DRAWING_REPORTS");
    let name = path.file_name().context("文件名无效")?;
    let mut pdf = false;
    if let Some(dir) = &dir {
        let folder = Path::new(dir).join("pdf");
        std::fs::create_dir_all(&folder)?;
        let output = folder.join(format!("{}.pdf", name.to_string_lossy()));
        let bytes = qingban_engine::export::pdf(&body)?;
        pdf = bytes.starts_with(b"%PDF");
        std::fs::write(output, bytes)?;
    }
    let stats = Counts::scan(&mut body, Mode::Rename)?;
    let bytes = body.bytes()?;
    if let Some(dir) = &dir {
        let folder = Path::new(dir).join("edited");
        std::fs::create_dir_all(&folder)?;
        ensure!(
            path.canonicalize()? != folder.canonicalize()?.join(name),
            "禁止覆盖源文件"
        );
        let saved = if legacy {
            folder.join(format!("{}.{}", name.to_string_lossy(), body.kind().ext()))
        } else {
            folder.join(name)
        };
        std::fs::write(saved, &bytes)?;
    }
    let mut check = Body::read(body.kind(), bytes)?;
    let after = Counts::scan(&mut check, Mode::Read)?;
    compare(&stats, &after).context("文字编辑")?;
    let mut restructured = 0;
    if stats.edits != 0 && std::env::var_os("QINGBAN_STRUCTURAL_EDITS").is_some() {
        let expected = Counts::scan(&mut check, Mode::Restructure)?;
        let mut again = Body::read(check.kind(), check.bytes()?)?;
        let result = Counts::scan(&mut again, Mode::Read)?;
        compare(&expected, &result).context("改结构或改数值")?;
        restructured = expected.edits;
    }
    ensure!(original == std::fs::read(path)?, "测试源文件被改动");
    let stable = before.total() == after.total()
        && stats.edits == after.verified
        && before.nodes == after.nodes
        && before.values == after.values
        && before.cells == after.cells
        && before.empty == after.empty;
    println!(
        "{}",
        json!({"converted":legacy,"counts":before.total(),"restructured":restructured,"nodes":before.nodes,"cells":before.cells,"values":before.values,"empty":before.empty,"ink":before.ink,"cached":before.cached,"locked":before.locked,"edits":stats.edits,"verified":after.verified,"stable":stable,"unchanged":unchanged,"pdf":pdf})
    );
    ensure!(stable && unchanged, "保存结果与原稿不一致");
    Ok(())
}
fn main() -> Result<()> {
    let arg = std::env::args_os()
        .nth(1)
        .context("请提供一份本地 Office 文件")?;
    inspect(Path::new(&arg))
}
