//! DrawingML charts use native series, never embedded previews. Only read
//! package-local data. No formula evaluation or external link traversal.
use super::{
    graphics::{block, caption, path, rule},
    theme::{Theme, flag},
    *,
};
mod colors;
mod data;
mod extended;
mod picture;
use picture::PictureFill;
mod read;
pub(in crate::office) use read::{area as chart_area, range as chart_range};
mod plot;
mod variants;
pub use variants::{BarShape, ChartView3D, PieDetail, PieSplit};
mod write;
pub(super) use read::read;
pub(super) use write::store;

const MAX_POINTS: usize = 16_384;
const MAX_SERIES: usize = 128;
const MAX_VALUES: usize = 65_536;
const COLORS: [u32; 8] = [
    0x2673c5, 0xe68442, 0x169988, 0xeeb641, 0x7956b3, 0x4aa2cd, 0xd45e72, 0x50647b,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
    Bubble,
    Radar,
    Combo,
    Stock,
    Surface,
    BoxWhisker,
    Sunburst,
    TreeMap,
    Waterfall,
    Funnel,
    Histogram,
    Pareto,
}
impl ChartKind {
    pub const INSERT: [Self; 12] = [
        Self::Column,
        Self::Bar,
        Self::Line,
        Self::Area,
        Self::Pie,
        Self::Doughnut,
        Self::Scatter,
        Self::Bubble,
        Self::Radar,
        Self::Combo,
        Self::Stock,
        Self::Surface,
    ];
    pub const EXTENDED: [Self; 7] = [
        Self::BoxWhisker,
        Self::Sunburst,
        Self::TreeMap,
        Self::Waterfall,
        Self::Funnel,
        Self::Histogram,
        Self::Pareto,
    ];
    pub fn binned(self) -> bool {
        matches!(self, Self::Histogram | Self::Pareto)
    }
    pub fn extended(self) -> bool {
        Self::EXTENDED.contains(&self)
    }
    pub fn single(self) -> bool {
        self == Self::Pie || self.extended() && self != Self::BoxWhisker
    }
    pub fn hierarchy(self) -> bool {
        matches!(self, Self::TreeMap | Self::Sunburst)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Column => "柱形图",
            Self::Bar => "条形图",
            Self::Line => "折线图",
            Self::Area => "面积图",
            Self::Pie => "饼图",
            Self::Doughnut => "圆环图",
            Self::Scatter => "散点图",
            Self::Bubble => "气泡图",
            Self::Radar => "雷达图",
            Self::Combo => "组合图",
            Self::Stock => "股价图",
            Self::Surface => "曲面图",
            Self::BoxWhisker => "箱线图",
            Self::Sunburst => "旭日图",
            Self::TreeMap => "矩形树图",
            Self::Waterfall => "瀑布图",
            Self::Funnel => "漏斗图",
            Self::Histogram => "直方图",
            Self::Pareto => "帕累托图",
        }
    }
    pub fn xy(self) -> bool {
        matches!(self, Self::Scatter | Self::Bubble)
    }
    pub fn pie(self) -> bool {
        matches!(self, Self::Pie | Self::Doughnut)
    }
    pub fn stackable(self) -> bool {
        matches!(self, Self::Column | Self::Bar | Self::Line | Self::Area)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ChartGrouping {
    #[default]
    Clustered,
    Stacked,
    Percent,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Legend {
    None,
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct ChartAxis {
    pub title: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub reversed: bool,
    pub hidden: bool,
    pub grid: bool,
    pub format: String,
    pub log: Option<f64>,
    pub cross: Option<f64>,
}
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Binning {
    pub width: Option<f64>,
    pub count: Option<usize>,
    pub lower: Option<f64>,
    pub upper: Option<f64>,
    pub left_closed: bool,
    pub by_category: bool,
}
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ChartLabels {
    pub value: bool,
    pub category: bool,
    pub percent: bool,
    pub name: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSeries {
    // Series title, categories or X, Y, bubble area. Only local range
    // formulas can be created by the editor. Other producer links are inert.
    pub(crate) references: [Option<String>; 4],
    pub name: String,
    pub kind: ChartKind,
    pub color: u32,
    pub values: Vec<Option<f64>>,
    pub x: Vec<Option<f64>>,
    pub sizes: Vec<Option<f64>>,
    pub grouping: ChartGrouping,
    pub secondary: bool,
    pub marker: bool,
    pub smooth: bool,
    pub line: bool,
    pub mean_marker: bool,
    pub mean_line: bool,
    pub inner_points: bool,
    pub outliers: bool,
    pub connectors: bool,
    pub point_colors: BTreeMap<usize, u32>,
    pub format: String,
    pub labels: Option<ChartLabels>,
    pub filled: bool,
    pub(crate) stroke: f32,
    pub(crate) dashed: bool,
    pub(crate) marker_size: f32,
    pub(crate) vary: bool,
    pub(crate) label_pos: String,
    pub(crate) explosion: f32,
    pub(crate) alpha: f32,
    pub(crate) point_labels: BTreeMap<usize, String>,
}
impl ChartSeries {
    pub fn new(
        kind: ChartKind,
        name: impl Into<String>,
        color: u32,
        values: Vec<Option<f64>>,
    ) -> Self {
        Self {
            references: Default::default(),
            name: name.into(),
            kind,
            color,
            values,
            x: Vec::new(),
            sizes: Vec::new(),
            grouping: ChartGrouping::Clustered,
            secondary: false,
            marker: matches!(
                kind,
                ChartKind::Line | ChartKind::Scatter | ChartKind::Radar
            ),
            smooth: false,
            line: !matches!(kind, ChartKind::Scatter | ChartKind::Stock),
            mean_marker: true,
            mean_line: false,
            inner_points: false,
            outliers: true,
            connectors: true,
            point_colors: BTreeMap::new(),
            format: String::new(),
            labels: None,
            filled: false,
            stroke: 2.25,
            dashed: false,
            marker_size: 5.,
            vary: kind.pie(),
            label_pos: String::new(),
            explosion: 0.,
            alpha: 1.,
            point_labels: BTreeMap::new(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub bins: Binning,
    pub levels: Vec<Vec<String>>,
    pub subtotals: Vec<usize>,
    pub exclusive: bool,
    pub kind: ChartKind,
    pub title: String,
    pub categories: Vec<String>,
    pub series: Vec<ChartSeries>,
    pub legend: Legend,
    pub labels: ChartLabels,
    pub x_axis: ChartAxis,
    pub y_axis: ChartAxis,
    pub secondary_axis: ChartAxis,
    pub contour: bool,
    pub wireframe: bool,
    pub stock_up: u32,
    pub stock_down: u32,
    pub hole: f32,
    pub start_angle: f32,
    pub gap: f32,
    pub overlap: f32,
    pub palette: [u32; 8],
    background_image: Option<PictureFill>,
    plot_image: Option<PictureFill>,
    pub(crate) background: Option<u32>,
    pub(crate) edge: Option<(u32, f32)>,
    pub(crate) plot_fill: Option<u32>,
    pub(crate) ink: u32,
    pub(crate) font: String,
    pub(crate) title_size: Option<f32>,
    pub(crate) font_size: Option<f32>,
    pub(crate) blanks: String,
    pub(crate) imported_empty: bool,
    pub(crate) source: Option<String>,
    pub view_3d: Option<ChartView3D>,
    pub pie_detail: Option<PieDetail>,
}
impl Chart {
    pub fn new(kind: ChartKind) -> Self {
        let mut chart = Self {
            bins: Default::default(),
            levels: vec![],
            subtotals: vec![],
            exclusive: true,
            kind,
            title: "季度对比".into(),
            categories: ["一季度", "二季度", "三季度", "四季度"]
                .map(String::from)
                .to_vec(),
            series: vec![],
            legend: Legend::Bottom,
            labels: ChartLabels {
                percent: kind.pie(),
                ..Default::default()
            },
            x_axis: ChartAxis::default(),
            y_axis: ChartAxis {
                grid: true,
                ..Default::default()
            },
            secondary_axis: ChartAxis::default(),
            contour: false,
            wireframe: false,
            stock_up: 0xffffff,
            stock_down: 0x344253,
            hole: 55.,
            start_angle: 0.,
            gap: 90.,
            overlap: 0.,
            palette: COLORS,
            background_image: None,
            plot_image: None,
            background: Some(0xffffff),
            edge: None,
            plot_fill: None,
            ink: 0x344253,
            font: String::new(),
            title_size: None,
            font_size: None,
            blanks: "gap".into(),
            imported_empty: false,
            source: None,
            view_3d: None,
            pie_detail: None,
        };
        if kind == ChartKind::Stock {
            chart.title = "周内价格".into();
            chart.categories = ["周一", "周二", "周三", "周四", "周五"]
                .map(String::from)
                .to_vec();
            chart.legend = Legend::None;
            for (i, (name, values)) in [
                ("开盘", [26., 29., 27., 31., 34.]),
                ("最高", [31., 30., 32., 36., 35.]),
                ("最低", [25., 26., 25., 30., 32.]),
                ("收盘", [29., 27., 31., 34., 33.]),
            ]
            .into_iter()
            .enumerate()
            {
                chart.series.push(ChartSeries::new(
                    kind,
                    name,
                    COLORS[i],
                    values.map(Some).to_vec(),
                ));
            }
            return chart;
        }
        if kind == ChartKind::Surface {
            chart.title = "温度分布".into();
            chart.categories = ["08:00", "10:00", "12:00", "14:00", "16:00", "18:00"]
                .map(String::from)
                .to_vec();
            for (i, values) in [
                [26., 28., 29., 33., 29., 28.],
                [25., 31., 39., 37., 31., 26.],
                [20., 23., 31., 35., 30., 24.],
                [18., 21., 23., 25., 23., 19.],
            ]
            .into_iter()
            .enumerate()
            {
                chart.series.push(ChartSeries::new(
                    kind,
                    format!("区域 {}", i + 1),
                    COLORS[i],
                    values.map(Some).to_vec(),
                ));
            }
            chart.legend = Legend::Right;
            chart.palette = [
                0x3c66af, 0x3689ca, 0x40b3cf, 0x31b99e, 0x8ecb69, 0xe8cb53, 0xf09250, 0xc65753,
            ];
            return chart;
        }
        for (j, values) in [[26., 37., 32., 51.], [21., 29., 39., 45.]]
            .into_iter()
            .enumerate()
        {
            if (kind.pie() || kind.single()) && j > 0 {
                break;
            }
            let mut s = ChartSeries::new(
                kind,
                if j == 0 { "本期" } else { "上期" },
                COLORS[j],
                values.map(Some).to_vec(),
            );
            if kind.xy() {
                s.x = vec![Some(1.), Some(2.), Some(3.), Some(4.)];
                if kind == ChartKind::Bubble {
                    s.sizes = vec![Some(8.), Some(13.), Some(7.), Some(11.)];
                }
            }
            if kind == ChartKind::Combo {
                s.kind = if j == 0 {
                    ChartKind::Column
                } else {
                    ChartKind::Line
                };
                s.marker = j == 1;
            }
            chart.series.push(s);
        }
        if kind.hierarchy() {
            chart.levels = vec![
                ["上半年", "上半年", "下半年", "下半年"]
                    .map(String::from)
                    .to_vec(),
            ];
            chart.labels.category = true;
            chart.legend = Legend::None;
        }
        if kind.binned() {
            chart.gap = 0.;
            chart.legend = Legend::None;
        }
        if kind == ChartKind::BoxWhisker || kind.binned() {
            chart.categories = vec!["一组".into(); 10];
            for (i, s) in chart.series.iter_mut().enumerate() {
                s.values = [10., 8., 12., 7., 9., 17., 10., 13., 34., 15.]
                    .map(|v| Some(v + 5. * i as f64))
                    .to_vec();
            }
        }
        if kind == ChartKind::Waterfall {
            chart.categories = ["期初", "新增", "减少", "期末"].map(String::from).to_vec();
            chart.series[0].values = [48., 33., -17., 64.].map(Some).to_vec();
            chart.subtotals = vec![0, 3];
        }
        if kind == ChartKind::Funnel {
            chart.labels.value = true;
            chart.legend = Legend::None;
            chart.categories = ["访问", "咨询", "试用", "成交"].map(String::from).to_vec();
            chart.series[0].values = [86., 68., 45., 22.].map(Some).to_vec();
        }
        chart
    }
    pub fn points(&self) -> usize {
        self.series
            .iter()
            .map(|s| s.values.len())
            .max()
            .unwrap_or(0)
            .max(self.categories.len())
    }
    pub fn label(&self, i: usize) -> String {
        self.categories
            .get(i)
            .cloned()
            .unwrap_or_else(|| (i + 1).to_string())
    }
    /// In Office the optional volume column is a column plot with its own
    /// value scale. Prices must stay in HLC or OHLC order on a single axis.
    pub fn has_volume(&self) -> bool {
        self.kind == ChartKind::Stock
            && self
                .series
                .first()
                .is_some_and(|s| s.kind == ChartKind::Column)
    }
    pub fn set_volume(&mut self, volume: bool) -> Result<()> {
        let n = self.series.len();
        ensure!(
            self.kind == ChartKind::Stock
                && if volume {
                    matches!(n, 4 | 5)
                } else {
                    matches!(n, 3 | 4)
                },
            "股价图需提供最高、最低、收盘，可在前面添加开盘价和成交量"
        );
        for (i, s) in self.series.iter_mut().enumerate() {
            s.kind = if i == 0 && volume {
                ChartKind::Column
            } else {
                ChartKind::Stock
            };
            s.secondary = volume && i != 0;
            s.line = false;
            s.marker = false;
            s.grouping = ChartGrouping::Clustered;
        }
        Ok(())
    }
    pub fn set_kind(&mut self, kind: ChartKind) -> Result<()> {
        if self.kind == kind {
            return Ok(());
        }
        ensure!(
            kind != ChartKind::Stock || (3..=5).contains(&self.series.len()),
            "股价图需提供最高、最低、收盘，可在前面添加开盘价和成交量"
        );
        ensure!(
            kind != ChartKind::Surface || self.series.len() >= 2 && self.points() >= 2,
            "曲面图需要至少两行、两列数值"
        );
        ensure!(
            !kind.single() || self.series.len() == 1,
            "该图表只支持一个数值系列，请先保留一列数据"
        );
        ensure!(
            kind != ChartKind::Combo || self.series.len() >= 2,
            "组合图至少需要两个系列"
        );
        if self.kind.xy() && !kind.xy() && !self.series.is_empty() {
            self.categories = self.series[0].x.iter().map(|v| number_text(*v)).collect();
        }
        for (i, s) in self.series.iter_mut().enumerate() {
            s.kind = if kind == ChartKind::Combo {
                if i == 0 {
                    ChartKind::Column
                } else {
                    ChartKind::Line
                }
            } else {
                kind
            };
            s.vary = s.kind.pie();
            s.marker = matches!(
                s.kind,
                ChartKind::Line | ChartKind::Radar | ChartKind::Scatter
            );
            s.line = s.kind != ChartKind::Scatter;
            s.secondary = false;
            s.grouping = ChartGrouping::Clustered;
            if kind.xy() && s.x.is_empty() {
                s.x = (0..s.values.len())
                    .map(|j| {
                        Some(
                            self.categories
                                .get(j)
                                .and_then(|c| c.parse().ok())
                                .unwrap_or((j + 1) as f64),
                        )
                    })
                    .collect();
            }
            if kind == ChartKind::Bubble && s.sizes.is_empty() {
                s.sizes = vec![Some(1.); s.values.len()];
            }
        }
        if !kind.hierarchy() {
            self.levels.clear();
        }
        if kind != ChartKind::Waterfall {
            self.subtotals.clear();
        }
        if !kind.binned() {
            self.bins = Default::default();
        } else if !self.kind.binned() {
            self.gap = 0.;
        }
        self.kind = kind;
        self.labels.percent = kind.pie();
        if kind.hierarchy() {
            self.labels.category = true;
        }
        if kind == ChartKind::Funnel {
            self.labels.value = true;
        }
        if kind.extended() {
            self.y_axis.reversed = false;
            self.x_axis.reversed = false;
            self.y_axis.log = None;
        }
        self.view_3d = None;
        self.pie_detail = None;
        if kind == ChartKind::Stock {
            self.set_volume(self.series.len() == 5)?;
        }
        Ok(())
    }
    fn pareto_axis(&self) -> ChartAxis {
        let mut axis = self.secondary_axis.clone();
        axis.min.get_or_insert(0.);
        axis.max.get_or_insert(1.);
        axis.step.get_or_insert(0.2);
        if axis.format.is_empty() {
            axis.format = "0%".into();
        }
        axis
    }
    pub fn set_labels(&mut self, labels: ChartLabels) {
        self.labels = labels;
        for s in &mut self.series {
            s.labels = None;
        }
    }
    pub fn set_grouping(&mut self, grouping: ChartGrouping) {
        for s in &mut self.series {
            if s.kind.stackable() {
                s.grouping = grouping;
            }
        }
        self.overlap = if grouping == ChartGrouping::Clustered {
            0.
        } else {
            100.
        };
    }
    pub fn palette_color(&self, i: usize) -> u32 {
        self.palette[i % self.palette.len()]
    }
    pub fn set_palette(&mut self, colors: [u32; 8]) {
        self.palette = colors;
        for (i, s) in self.series.iter_mut().enumerate() {
            s.color = colors[i % 8];
            s.point_colors.clear();
        }
    }
    pub fn linked(&self) -> bool {
        self.series
            .iter()
            .any(|s| s.references.iter().any(Option::is_some))
    }
    pub fn tsv(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
        let xy = self.kind.xy();
        let bubble = self.kind == ChartKind::Bubble;
        let mut lines = Vec::new();
        for i in 0..=self.points() {
            let mut row = vec![];
            if !xy {
                row.push(if i == 0 {
                    "类别".to_string()
                } else {
                    let mut labels = self
                        .levels
                        .iter()
                        .rev()
                        .filter_map(|v| v.get(i - 1))
                        .map(|s| clean(s))
                        .collect::<Vec<_>>();
                    labels.push(clean(&self.label(i - 1)));
                    labels.join(" › ")
                });
            }
            for s in &self.series {
                let output =
                    |v: &[Option<f64>]| number_text(v.get(i.saturating_sub(1)).copied().flatten());
                if xy {
                    row.push(if i == 0 { "X".into() } else { output(&s.x) });
                }
                row.push(if i == 0 {
                    clean(&s.name)
                } else {
                    output(&s.values)
                });
                if bubble {
                    row.push(if i == 0 {
                        "大小".into()
                    } else {
                        output(&s.sizes)
                    });
                }
            }
            lines.push(row.join("\t"));
        }
        lines.join("\n")
    }
    /// Interpret pasted values as data only. A leading '=' in a category or
    /// series name remains literal even in the embedded Excel worksheet.
    pub fn replace_tsv(&mut self, data: &str) -> Result<()> {
        ensure!(data.len() <= 4 * 1024 * 1024, "粘贴的数据过大");
        let xy = self.kind.xy();
        let bubble = self.kind == ChartKind::Bubble;
        let stride = if bubble {
            3
        } else if xy {
            2
        } else {
            1
        };
        let base = usize::from(!xy);
        let mut lines = data.lines();
        let header = lines
            .next()
            .context("缺少首行系列名称")?
            .split('\t')
            .collect::<Vec<_>>();
        ensure!(
            header.len() > base && (header.len() - base).is_multiple_of(stride),
            "请检查数据列数和制表符"
        );
        let count = (header.len() - base) / stride;
        ensure!(count <= MAX_SERIES, "系列过多");
        ensure!(!self.kind.single() || count == 1, "该图表只支持一个系列");
        let mut series = (0..count)
            .map(|i| {
                let mut s = self.series.get(i).cloned().unwrap_or_else(|| {
                    ChartSeries::new(
                        if self.kind == ChartKind::Combo {
                            ChartKind::Line
                        } else {
                            self.kind
                        },
                        "",
                        self.palette_color(i),
                        vec![],
                    )
                });
                s.name = header[base + i * stride + usize::from(xy)].to_string();
                s.values.clear();
                s.x.clear();
                s.sizes.clear();
                s.references = Default::default();
                s
            })
            .collect::<Vec<_>>();
        let mut cats = Vec::new();
        for (i, line) in lines.enumerate() {
            ensure!(
                i < MAX_POINTS && (i + 1) * count <= MAX_VALUES,
                "数据点过多"
            );
            let row = line.split('\t').collect::<Vec<_>>();
            ensure!(row.len() <= header.len(), "第 {} 行比表头多出数据列", i + 2);
            let parse = |j: usize| data::numeric(row.get(j).copied().unwrap_or(""), i + 1, j);
            if !xy {
                cats.push(row[0].to_string());
            }
            for (j, s) in series.iter_mut().enumerate() {
                let start = base + j * stride;
                if xy {
                    s.x.push(parse(start)?);
                }
                s.values.push(parse(start + usize::from(xy))?);
                if bubble {
                    s.sizes.push(parse(start + 2)?);
                }
            }
        }
        let mut next = self.clone();
        next.series = series;
        next.levels.clear();
        if self.kind == ChartKind::Stock {
            next.set_volume(count == 5 || count == 4 && self.has_volume())?;
        }
        if self.kind == ChartKind::Surface {
            ensure!(
                count >= 2 && cats.len() >= 2,
                "曲面图需要至少两行、两列数值"
            );
        }
        if self.kind == ChartKind::Combo {
            ensure!(count >= 2, "组合图至少需要两个系列");
        }
        if self.kind.hierarchy() {
            let depth = cats
                .iter()
                .map(|c| c.matches(" › ").count())
                .max()
                .unwrap_or(0);
            ensure!(depth <= 15, "图表层级过多");
            next.levels = vec![vec![String::new(); cats.len()]; depth];
            for (i, s) in cats.iter_mut().enumerate() {
                let mut labels = s.rsplit(" › ");
                let leaf = labels.next().unwrap_or_default().to_owned();
                for level in &mut next.levels {
                    level[i] = labels.next().unwrap_or("").to_owned();
                }
                *s = leaf;
            }
        }
        next.categories = cats;
        let points = next.points();
        next.subtotals.retain(|&i| i < points);
        for s in &mut next.series {
            s.point_labels.retain(|&i, _| i < points);
            s.point_colors.retain(|&i, _| i < points);
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        let n = self.points();
        ensure!(
            n > 0
                && n <= MAX_POINTS
                && !self.series.is_empty()
                && self.series.len() <= MAX_SERIES
                && n * self.series.len() <= MAX_VALUES,
            "图表需要 1–{MAX_SERIES} 个系列，每系列最多 {MAX_POINTS} 个数据点，总计最多 {MAX_VALUES} 个"
        );
        if self.kind == ChartKind::Stock {
            let price_count = self
                .series
                .iter()
                .filter(|s| s.kind == ChartKind::Stock)
                .count();
            ensure!((3..=4).contains(&price_count), "股价图需要三列或四列价格");
        }
        if self.kind == ChartKind::Surface && self.source.is_none() {
            ensure!(
                n >= 2 && self.series.len() >= 2,
                "曲面图需要至少两行、两列数值"
            );
        }
        ensure!(
            self.source.is_some()
                || self.imported_empty
                || self
                    .series
                    .iter()
                    .any(|s| s.values.iter().any(Option::is_some)),
            "图表至少需要一个有效数值"
        );
        ensure!(
            self.levels.len() <= 15
                && self
                    .levels
                    .iter()
                    .all(|l| l.len() <= MAX_POINTS && l.iter().all(|v| v.len() <= 8192)),
            "图表层级超出限制"
        );
        ensure!(
            self.categories.iter().all(|s| s.len() <= 8192) && self.title.len() <= 32768,
            "图表文字过长"
        );
        for s in &self.series {
            ensure!(
                s.name.len() <= 8192 && s.x.len() <= MAX_POINTS && s.sizes.len() <= MAX_POINTS,
                "图表系列过大"
            );
            ensure!(
                s.values
                    .iter()
                    .chain(&s.x)
                    .chain(&s.sizes)
                    .flatten()
                    .all(|v| valid(*v)),
                "图表数值超出范围"
            );
        }
        if self.kind.binned() {
            let b = self.bins;
            ensure!(
                b.width.is_none_or(|v| valid(v) && v > 0.)
                    && b.count.is_none_or(|n| (1..=16384).contains(&n))
                    && (b.width.is_none() || b.count.is_none()),
                "分组宽度或组数无效"
            );
            ensure!(
                b.lower.is_none_or(valid)
                    && b.upper.is_none_or(valid)
                    && b.lower.zip(b.upper).is_none_or(|(l, h)| l < h),
                "下溢界限需小于上溢界限"
            );
        }
        self.validate_variant()?;
        for a in [&self.x_axis, &self.y_axis, &self.secondary_axis] {
            ensure!(
                a.min.is_none_or(valid)
                    && a.max.is_none_or(valid)
                    && a.step.is_none_or(valid)
                    && a.min.zip(a.max).is_none_or(|(min, max)| min < max)
                    && a.step.is_none_or(|v| v > 0.),
                "坐标轴范围或刻度无效"
            );
        }
        Ok(())
    }
    pub(super) fn render(&self, size: [f32; 2]) -> Result<Group> {
        self.validate()?;
        plot::draw(self, size)
    }
}
fn valid(v: f64) -> bool {
    v.is_finite() && v.abs() <= 1e100
}
fn number_text(value: Option<f64>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}
