//! Chart data is taken from an entire analyzed report, never from its JSON
//! preview. Only the chosen columns can travel to the insertion dialog.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use qingban::{
    analysis::output::ChartSource,
    office::{
        DrawingObject,
        sheet::{self, Sheet},
        slides::{Chart, ChartKind, ChartLabels, Graphic},
    },
};
mod cache;
mod insert;
pub(super) use cache::{Cache, RESULT_BUDGET};
pub(super) use insert::{Insert, Pending, targets};

pub(super) const KINDS: &[(&str, ChartKind)] = &[
    ("column", ChartKind::Column),
    ("bar", ChartKind::Bar),
    ("line", ChartKind::Line),
    ("area", ChartKind::Area),
    ("pie", ChartKind::Pie),
    ("doughnut", ChartKind::Doughnut),
    ("scatter", ChartKind::Scatter),
    ("bubble", ChartKind::Bubble),
    ("radar", ChartKind::Radar),
    ("combo", ChartKind::Combo),
    ("stock", ChartKind::Stock),
    ("surface", ChartKind::Surface),
    ("box_whisker", ChartKind::BoxWhisker),
    ("sunburst", ChartKind::Sunburst),
    ("treemap", ChartKind::TreeMap),
    ("waterfall", ChartKind::Waterfall),
    ("funnel", ChartKind::Funnel),
    ("histogram", ChartKind::Histogram),
    ("pareto", ChartKind::Pareto),
];

fn kind(name: &str) -> Result<ChartKind> {
    KINDS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, k)| *k)
        .context("不支持该图表类型，请查看 analysis_help")
}
fn valid_text(s: &str, limit: usize) -> bool {
    s.len() <= limit && !s.trim().is_empty() && clean(s, limit) == s
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Create {
    pub grant_id: String,
    pub result_id: String,
    #[serde(default = "default_kind")]
    kind: String,
    category: Option<String>,
    series: Vec<String>,
    title: Option<String>,
    #[serde(default)]
    show_values: bool,
}

fn default_kind() -> String {
    "column".into()
}

impl Create {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.result_id.len() == 32 && self.result_id.bytes().all(|b| b.is_ascii_hexdigit()),
            "请使用 run_analysis 返回的 result_id"
        );
        let k = kind(&self.kind)?;
        ensure!(
            self.title.as_ref().is_none_or(|s| valid_text(s, 512)),
            "标题不能为空、包含控制符或超过 512 字节"
        );
        ensure!(
            (1..=32).contains(&self.series.len()),
            "请选择 1 到 32 个数值列"
        );
        ensure!(
            self.category
                .as_ref()
                .is_some_and(|name| valid_text(name, 512))
                || k.binned() && self.category.is_none(),
            "请指定类别列 category，散点图和气泡图使用 X 轴列"
        );
        ensure!(
            !k.binned() || self.category.is_none(),
            "直方图和帕累托图只使用一个数值列，无需 category"
        );
        for (i, s) in self.series.iter().enumerate() {
            ensure!(
                valid_text(s, 512)
                    && !self.series[..i].contains(s)
                    && self.category.as_ref() != Some(s),
                "请指定有效且不重复的结果列名"
            );
        }
        Ok(())
    }
}

/// Serializable only on the authenticated desktop connection. No formulas,
/// paths, OOXML fragments or unselected report columns are passed through.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Data {
    source: String,
    kind: String,
    title: String,
    headers: Vec<String>,
    columns: Vec<Vec<String>>,
    show_values: bool,
}

impl Data {
    pub fn new(spec: &Create, source: &ChartSource, book: &str) -> Result<Self> {
        spec.validate()?;
        let headers: Vec<_> = spec.category.iter().chain(&spec.series).cloned().collect();
        let columns = headers
            .iter()
            .map(|name| {
                let i = source
                    .names
                    .iter()
                    .position(|n| n == name)
                    .with_context(|| {
                        format!("分析结果中没有「{name}」列，请使用 reports 中实际的列名")
                    })?;
                Ok(source.columns[i].clone())
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            source: clean(book, 160),
            kind: spec.kind.clone(),
            title: spec.title.clone().unwrap_or_else(|| {
                if spec.series.len() == 1 {
                    spec.series[0].clone()
                } else {
                    "数据对比".into()
                }
            }),
            headers,
            columns,
            show_values: spec.show_values,
        })
    }

    fn rows(&self) -> usize {
        self.columns.first().map_or(0, Vec::len)
    }

    /// Rebuild literal worksheet cells so Excel links and PowerPoint's
    /// embedded workbook share one validation and chart conversion path.
    fn build(&self, name: &str) -> Result<(Sheet, Chart)> {
        let k = kind(&self.kind)?;
        let n = self.rows();
        let w = self.columns.len();
        ensure!(
            self.headers.len() == w
                && (if k.binned() {
                    w == 1
                } else {
                    (2..=33).contains(&w)
                })
                && self.columns.iter().all(|col| col.len() == n),
            "图表数据列不匹配"
        );
        ensure!(
            n > 0 && n <= 16384 && n * w <= 32768,
            "图表数据过多或为空，请先汇总或 limit 后再试"
        );
        ensure!(
            valid_text(&self.title, 512) && self.headers.iter().all(|s| valid_text(s, 512)),
            "图表标题或列名无效"
        );
        ensure!(
            serde_json::to_vec(self)?.len() <= 512 * 1024,
            "图表数据超过 512 KiB，请缩小结果范围"
        );
        let mut sheet = Sheet::default();
        sheet.name = name.to_owned();
        for (j, (label, column)) in self.headers.iter().zip(&self.columns).enumerate() {
            // Force headers and category labels to literal text, even if a
            // source label starts with '=' or looks like a numeric identifier.
            sheet.set((0, j), format!("'{label}"));
            let mut style = sheet.style((0, j));
            style.bold = true;
            style.fill = Some(0xe2f2ef);
            sheet.set_style((0, j), style);
            let numeric = j != 0 || k.xy() || k.binned();
            let mut width = label.chars().count();
            let mut any = false;
            for (i, cell) in column.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                any = true;
                ensure!(
                    cell.len() <= 8192
                        && !cell
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')),
                    "图表第 {} 行含过长文字或无效控制符",
                    i + 1
                );
                let value = if numeric {
                    let x = cell
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite())
                        .with_context(|| {
                            format!("「{label}」第 {} 行不是数值，请在分析中指定数值类型", i + 1)
                        })?;
                    let plain = x.to_string();
                    if plain.bytes().filter(u8::is_ascii_digit).count() <= 15 {
                        plain
                    } else {
                        // Excel stores 15 significant decimal digits. Refuse
                        // long integer IDs rather than silently rounding them.
                        ensure!(
                            cell.trim()
                                .trim_start_matches(['+', '-'])
                                .contains(['.', 'e', 'E']),
                            "「{label}」第 {} 行整数过长，请用作类别或先换算单位",
                            i + 1
                        );
                        let s = format!("{x:.14e}");
                        ensure!(
                            s.parse::<f64>().is_ok_and(f64::is_finite),
                            "数值超出可用范围"
                        );
                        s
                    }
                } else {
                    format!("'{cell}")
                };
                width = width.max(cell.chars().count());
                ensure!(sheet.set((i + 1, j), value), "图表数据写入失败");
            }
            ensure!(!numeric || any, "「{label}」没有数值");
            sheet.set_width(j, (width as f32 * 14. + 24.).clamp(106., 242.));
        }
        let mut chart = sheet.chart_from_range((0, 0), (n, w - 1), k)?;
        chart.title = self.title.clone();
        if self.show_values {
            chart.set_labels(ChartLabels {
                value: true,
                ..Default::default()
            });
        }
        chart.validate()?;
        Ok((sheet, chart))
    }
    pub fn describe(&self, id: &str) -> Result<Value> {
        let (_, chart) = self.build("图表数据")?;
        let names = chart
            .series
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>();
        let mut out = json!({"chart_id":id,"kind":self.kind,"title":self.title,"rows":self.rows(),
            "series":names,"columns":self.headers,"editable":true,"inserted":false,
            "next":"用 list_chart_targets 选择目标，再调用 insert_chart。授权、连接和图表需有效，写入后由用户保存。"});
        let obj = DrawingObject::new(Graphic::chart(chart), [480., 270.])?;
        // Windows may lack a usable PDFium in a development build. The
        // editable native chart and the approval preview still work there.
        for width in [800, 480] {
            if let Ok(png) = qingban::printing::drawing_preview(&obj, width)
                && png.len() <= 240 * 1024
            {
                out["preview_png"] = Value::String(STANDARD.encode(png));
                return Ok(out);
            }
        }
        out["preview_notice"] = json!("未生成 PNG，插入前可在轻办中查看原生图表预览");
        Ok(out)
    }
}

#[test]
fn chart_data_keeps_text_labels_and_numeric_gaps() {
    let data = Data {
        source: "示例".into(),
        kind: "line".into(),
        title: "平均值".into(),
        show_values: false,
        headers: vec!["编号".into(), "平均值".into()],
        columns: vec![
            vec!["001".into(), "=1+2".into(), "'原文".into()],
            vec![(1.0_f64 / 3.).to_string(), String::new(), "0".into()],
        ],
    };
    let (sh, chart) = data.build("结果").unwrap();
    assert_eq!(chart.categories, ["001", "=1+2", "'原文"]);
    assert!(!sh.is_formula((2, 0)));
    let values = &chart.series[0].values;
    assert!((values[0].unwrap() - 1. / 3.).abs() < 1e-14);
    assert_eq!(&values[1..], &[None, Some(0.)]);
}
