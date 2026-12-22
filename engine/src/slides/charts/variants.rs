//! Variants keep the same series and workbook cells when changing appearance.
use super::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarShape {
    #[default]
    Box,
    Cylinder,
    Cone,
    ConeToMax,
    Pyramid,
    PyramidToMax,
}
impl BarShape {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Cylinder => "cylinder",
            Self::Cone => "cone",
            Self::ConeToMax => "coneToMax",
            Self::Pyramid => "pyramid",
            Self::PyramidToMax => "pyramidToMax",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartView3D {
    pub elevation: i16,
    pub rotation: u16,
    pub depth: u16,
    pub gap_depth: u16,
    pub right_angles: bool,
    pub perspective: u8,
    pub shape: BarShape,
    pub separate_series: bool,
}
impl Default for ChartView3D {
    fn default() -> Self {
        Self {
            elevation: 15,
            rotation: 20,
            depth: 100,
            gap_depth: 150,
            right_angles: true,
            perspective: 30,
            shape: BarShape::Box,
            separate_series: false,
        }
    }
}
impl ChartView3D {
    pub(super) fn read(ch: Node, g: Node) -> Self {
        let view = child(ch, "view3D");
        let num = |key, base| view.and_then(|n| read::num(n, key)).unwrap_or(base);
        let shape = match read::value(g, "shape")
            .or_else(|| child(g, "ser").and_then(|s| read::value(s, "shape")))
        {
            Some("cylinder") => BarShape::Cylinder,
            Some("cone") => BarShape::Cone,
            Some("coneToMax") => BarShape::ConeToMax,
            Some("pyramid") => BarShape::Pyramid,
            Some("pyramidToMax") => BarShape::PyramidToMax,
            _ => BarShape::Box,
        };
        Self {
            elevation: num("rotX", 15.).clamp(-90., 90.) as i16,
            rotation: num("rotY", 20.).clamp(0., 360.) as u16,
            depth: num("depthPercent", 100.).clamp(20., 2000.) as u16,
            gap_depth: read::num(g, "gapDepth").unwrap_or(150.).clamp(0., 500.) as u16,
            right_angles: view.is_none_or(|v| read::num(v, "rAngAx") != Some(0.)),
            perspective: num("perspective", 30.).clamp(0., 240.) as u8,
            shape,
            separate_series: tag(g, "bar3DChart") && read::value(g, "grouping") == Some("standard"),
        }
    }
    pub(super) fn xml(&self) -> String {
        format!(
            r#"<c:view3D><c:rotX val="{}"/><c:rotY val="{}"/><c:depthPercent val="{}"/><c:rAngAx val="{}"/><c:perspective val="{}"/></c:view3D>"#,
            self.elevation, self.rotation, self.depth, self.right_angles as u8, self.perspective
        )
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum PieSplit {
    #[default]
    Auto,
    Last(usize),
    Percent(f64),
    Below(f64),
    Selected(Vec<usize>),
}
#[derive(Clone, Debug, PartialEq)]
pub struct PieDetail {
    pub bar: bool,
    pub split: PieSplit,
    pub size: u16,
    pub connectors: bool,
}
impl Default for PieDetail {
    fn default() -> Self {
        Self {
            bar: false,
            split: PieSplit::Auto,
            size: 75,
            connectors: true,
        }
    }
}
impl PieDetail {
    pub(super) fn read(n: Node) -> Self {
        let at = read::num(n, "splitPos").unwrap_or(0.);
        let split = match read::value(n, "splitType") {
            Some("pos") => PieSplit::Last((at as usize).min(MAX_POINTS)),
            Some("val") => PieSplit::Below(at),
            Some("percent") => PieSplit::Percent(at),
            Some("cust") => PieSplit::Selected(
                child(n, "custSplit")
                    .into_iter()
                    .flat_map(|p| p.children())
                    .filter(|p| tag(*p, "secondPiePt"))
                    .filter_map(|n| attr(n, "val")?.parse().ok())
                    .take(MAX_POINTS)
                    .collect(),
            ),
            _ => PieSplit::Auto,
        };
        Self {
            bar: read::value(n, "ofPieType") == Some("bar"),
            split,
            size: read::num(n, "secondPieSize").unwrap_or(75.).clamp(5., 200.) as u16,
            connectors: child(n, "serLines").is_none_or(|v| desc(v, "noFill").is_none()),
        }
    }
    pub(super) fn xml(&self, gap: f32) -> String {
        let (mode, pos) = match self.split {
            PieSplit::Auto => ("auto", None),
            PieSplit::Last(n) => ("pos", Some(n as f64)),
            PieSplit::Percent(v) => ("percent", Some(v)),
            PieSplit::Below(v) => ("val", Some(v)),
            PieSplit::Selected(_) => ("cust", None),
        };
        let mut xml = format!(
            r#"<c:gapWidth val="{}"/><c:splitType val="{mode}"/>"#,
            gap.round().clamp(0., 500.)
        );
        if let Some(n) = pos {
            xml.push_str(&format!(r#"<c:splitPos val="{n}"/>"#));
        }
        if let PieSplit::Selected(ref indices) = self.split
            && !indices.is_empty()
        {
            xml.push_str("<c:custSplit>");
            for n in indices {
                xml.push_str(&format!(r#"<c:secondPiePt val="{n}"/>"#));
            }
            xml.push_str("</c:custSplit>");
        }
        xml.push_str(&format!(r#"<c:secondPieSize val="{}"/>"#, self.size));
        xml.push_str(if self.connectors {
            "<c:serLines/>"
        } else {
            "<c:serLines><c:spPr><a:ln><a:noFill/></a:ln></c:spPr></c:serLines>"
        });
        xml
    }
}
impl Chart {
    pub(super) fn validate_variant(&self) -> Result<()> {
        if let Some(v) = self.view_3d {
            ensure!(
                self.kind.has_3d() && self.pie_detail.is_none(),
                "该图表不支持三维视图"
            );
            ensure!(
                (-90..=90).contains(&v.elevation)
                    && v.rotation <= 360
                    && (20..=2000).contains(&v.depth)
                    && v.gap_depth <= 500
                    && v.perspective <= 240,
                "三维旋转或深度无效"
            );
        }
        if let Some(p) = &self.pie_detail {
            ensure!(
                self.kind == ChartKind::Pie && (5..=200).contains(&p.size),
                "复合饼图大小无效"
            );
            ensure!(
                match &p.split {
                    PieSplit::Auto => true,
                    PieSplit::Last(n) => *n <= MAX_POINTS,
                    PieSplit::Percent(n) | PieSplit::Below(n) => valid(*n),
                    PieSplit::Selected(v) =>
                        v.len() <= MAX_POINTS && v.iter().all(|&i| i < MAX_POINTS),
                },
                "复合饼图分组无效"
            );
        }
        Ok(())
    }
}
impl ChartKind {
    pub fn has_3d(self) -> bool {
        matches!(
            self,
            Self::Bar | Self::Column | Self::Pie | Self::Area | Self::Line
        )
    }
}
