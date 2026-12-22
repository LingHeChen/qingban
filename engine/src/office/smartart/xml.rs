//! Standard diagram parts and a vector rendering for consumers that don't
//! implement the layout algorithm. All coordinates are local to the frame.
use super::*;
pub(super) const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const DSP: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";
const STYLE: &str = "urn:qingban:smartart:style/plain";
const PALETTE: &str = "urn:qingban:smartart:color/palette";
const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
fn id(n: usize) -> String {
    format!("{{00000000-0000-4000-8000-{n:012X}}}")
}
fn pres(i: usize) -> String {
    id(10000 + i)
}
fn emu(n: f32) -> i64 {
    (n as f64 * 12700.).round() as i64
}

fn color(rgb: u32, alpha: f32) -> String {
    let opacity = if alpha == 1. {
        String::new()
    } else {
        format!(r#"<a:alpha val="{}"/>"#, (alpha * 100000.).round() as i32)
    };
    format!(
        r#"<a:srgbClr val="{:06X}">{opacity}</a:srgbClr>"#,
        rgb & 0xffffff
    )
}
fn solid(rgb: u32, alpha: f32) -> String {
    format!("<a:solidFill>{}</a:solidFill>", color(rgb, alpha))
}
fn image(i: usize) -> String {
    format!(
        r#"<a:blipFill><a:blip xmlns:r="{REL}" r:embed="rIdImage{i}"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#
    )
}
fn run(text: &str, font: f32, ink: u32, left: bool) -> String {
    let align = if left { "l" } else { "ctr" };
    let size = (font * 100.).round().max(100.) as i32;
    let mut out = String::new();
    for line in text.split('\n') {
        out.push_str(&format!(r#"<a:p><a:pPr algn="{align}"/><a:r><a:rPr lang="zh-CN" sz="{size}">{}</a:rPr><a:t>{}</a:t></a:r><a:endParaRPr sz="{size}"/></a:p>"#,solid(ink,1.),esc(line)));
    }
    out
}
impl SmartLayout {
    fn category(self) -> &'static str {
        match self {
            Self::BoxList
            | Self::TableList
            | Self::List
            | Self::Blocks
            | Self::BlockList
            | Self::Columns
            | Self::Cards => "list",
            Self::PictureStrip | Self::PictureCaption | Self::PictureBlocks => "picture",
            Self::AccentProcess
            | Self::Process
            | Self::VerticalProcess
            | Self::Chevron
            | Self::Continuous
            | Self::Increasing => "process",
            Self::Cycle | Self::CycleMatrix | Self::Bidirectional => "cycle",
            Self::Hierarchy
            | Self::HorizontalTree
            | Self::BlockHierarchy
            | Self::LevelHierarchy => "hierarchy",
            Self::Pyramid => "pyramid",
            Self::Matrix => "matrix",
            Self::Venn | Self::Radial | Self::Inward => "relationship",
        }
    }
    fn urn(self) -> String {
        format!("urn:qingban:smartart:layout/{}", self.key())
    }
}
pub(super) fn data(model: &SmartArt, drawing_id: &str) -> String {
    let layout = model.layout.urn();
    let root = id(1);
    let presentation = pres(0);
    let dir = if model.reverse { "rev" } else { "norm" };
    let n = model.nodes.len();
    let mut points = format!(
        r#"<dgm:pt modelId="{root}" type="doc"><dgm:prSet loTypeId="{layout}" loCatId="{}" qsTypeId="{STYLE}" qsCatId="simple" csTypeId="{PALETTE}" csCatId="colorful"><dgm:presLayoutVars><dgm:dir val="{dir}"/></dgm:presLayoutVars></dgm:prSet><dgm:spPr/></dgm:pt><dgm:pt modelId="{presentation}" type="pres"><dgm:prSet presAssocID="{root}" presName="diagram" presStyleCnt="0"/><dgm:spPr/></dgm:pt>"#,
        model.layout.category()
    );
    let mut edges = format!(
        r#"<dgm:cxn modelId="{}" type="presOf" srcId="{root}" destId="{presentation}" srcOrd="0" destOrd="0" presId="{layout}"/>"#,
        id(20000)
    );
    let mut parent = [1; MAX_LEVEL + 2];
    let mut order = vec![0; n + 2];
    for (i, node) in model.nodes.iter().enumerate() {
        let index = i + 2;
        let point = id(index);
        let shape = pres(i + 1);
        let p = parent[node.level];
        let role = if node.assistant { "asst" } else { "node" };
        parent[node.level + 1] = index;
        let par = id(30000 + i);
        let sibling = id(40000 + i);
        let conn = id(50000 + i);
        let style = if node.picture().is_some() {
            image(i)
        } else {
            node.color.map(|v| solid(v, 1.)).unwrap_or_default()
        };
        let label = run(
            &node.text,
            model.font_size,
            layout::ink(model.color(i)),
            false,
        );
        points.push_str(&format!(r#"<dgm:pt modelId="{point}" type="{role}"><dgm:prSet/><dgm:spPr>{style}</dgm:spPr><dgm:t><a:bodyPr anchor="ctr"/><a:lstStyle/>{label}</dgm:t></dgm:pt><dgm:pt modelId="{par}" type="parTrans" cxnId="{conn}"><dgm:spPr/></dgm:pt><dgm:pt modelId="{sibling}" type="sibTrans" cxnId="{conn}"><dgm:spPr/></dgm:pt><dgm:pt modelId="{shape}" type="pres"><dgm:prSet presAssocID="{point}" presName="node" presStyleLbl="node0" presStyleIdx="{i}" presStyleCnt="{n}"/><dgm:spPr/></dgm:pt>"#));
        edges.push_str(&format!(r#"<dgm:cxn modelId="{conn}" type="parOf" srcId="{}" destId="{point}" srcOrd="{}" destOrd="0" parTransId="{par}" sibTransId="{sibling}"/><dgm:cxn modelId="{}" type="presOf" srcId="{point}" destId="{shape}" srcOrd="0" destOrd="0" presId="{layout}"/><dgm:cxn modelId="{}" type="presParOf" srcId="{presentation}" destId="{shape}" srcOrd="{i}" destOrd="0" presId="{layout}"/>"#,id(p),order[p],id(60000+i),id(70000+i)));
        order[p] += 1;
    }
    let bg = model.background.map(|v| solid(v, 1.)).unwrap_or_default();
    format!(
        r#"{HEAD}<dgm:dataModel xmlns:dgm="{DGM}" xmlns:a="{A}"><dgm:ptLst>{points}</dgm:ptLst><dgm:cxnLst>{edges}</dgm:cxnLst><dgm:bg>{bg}</dgm:bg><dgm:whole/><dgm:extLst><a:ext uri="{DSP}"><dsp:dataModelExt xmlns:dsp="{DSP}" relId="{drawing_id}" minVer="{DGM}"/></a:ext></dgm:extLst></dgm:dataModel>"#
    )
}
pub(super) fn layout(model: &SmartArt) -> String {
    use SmartLayout::*;
    let kind = model.layout;
    let (algorithm, shape) = match kind {
        Process | AccentProcess | Continuous | Columns | TableList | PictureCaption => {
            ("lin", "rect")
        }
        Chevron => ("lin", "chevron"),
        Increasing => ("lin", "rightArrow"),
        Inward => ("cycle", "downArrow"),
        List | VerticalProcess | BlockList | PictureStrip | PictureBlocks | BoxList => {
            ("lin", "rect")
        }
        Cycle | Venn | Radial | Bidirectional | CycleMatrix => ("cycle", "ellipse"),
        Hierarchy | HorizontalTree | BlockHierarchy | LevelHierarchy => ("hierRoot", "rect"),
        Pyramid => ("pyra", "trapezoid"),
        Matrix | Blocks | Cards => ("snake", "rect"),
    };
    let vertical = matches!(
        kind,
        List | VerticalProcess | BlockList | PictureStrip | PictureBlocks | BoxList
    );
    let direction = match (vertical, model.reverse) {
        (true, false) => "fromT",
        (true, true) => "fromB",
        (false, false) => "fromL",
        (false, true) => "fromR",
    };
    let param = if algorithm == "lin" {
        format!(r#"<dgm:param type="linDir" val="{direction}"/>"#)
    } else {
        String::new()
    };
    let shape_size = match kind {
        Cycle | Radial => 0.27,
        Venn => 0.62,
        Matrix | Blocks | Cards => 0.44,
        _ => 0.85,
    };
    let (width, height) = if algorithm == "lin" {
        if vertical {
            (1., shape_size)
        } else {
            (shape_size, 0.64)
        }
    } else {
        (shape_size, shape_size)
    };
    let title = kind.label();
    let category = kind.category();
    format!(
        r#"{HEAD}<dgm:layoutDef xmlns:dgm="{DGM}" xmlns:a="{A}" uniqueId="{}" defStyle="{STYLE}"><dgm:title val="{title}"/><dgm:desc val="{title}"/><dgm:catLst><dgm:cat type="{category}" pri="1000"/></dgm:catLst><dgm:layoutNode name="diagram"><dgm:alg type="{algorithm}">{param}</dgm:alg><dgm:shape/><dgm:presOf/><dgm:constrLst><dgm:constr type="w" for="ch" forName="node" refType="w" fact="{width}"/><dgm:constr type="h" for="ch" forName="node" refType="h" fact="{height}"/></dgm:constrLst><dgm:forEach name="items" axis="des" ptType="node"><dgm:layoutNode name="node" styleLbl="node0"><dgm:alg type="tx"/><dgm:shape type="{shape}"/><dgm:presOf/></dgm:layoutNode></dgm:forEach></dgm:layoutNode></dgm:layoutDef>"#,
        kind.urn()
    )
}
pub(super) fn colors(model: &SmartArt) -> String {
    let colors = model
        .palette
        .into_iter()
        .map(|c| color(c, 1.))
        .collect::<String>();
    let inks = model
        .palette
        .into_iter()
        .map(|c| color(layout::ink(c), 1.))
        .collect::<String>();
    format!(
        r#"{HEAD}<dgm:colorsDef xmlns:dgm="{DGM}" xmlns:a="{A}" uniqueId="{PALETTE}"><dgm:title val="配色"/><dgm:styleLbl name="node0"><dgm:fillClrLst meth="repeat">{colors}</dgm:fillClrLst><dgm:linClrLst meth="repeat">{colors}</dgm:linClrLst><dgm:txFillClrLst meth="repeat">{inks}</dgm:txFillClrLst></dgm:styleLbl></dgm:colorsDef>"#
    )
}
pub(super) fn style() -> String {
    format!(
        r#"{HEAD}<dgm:styleDef xmlns:dgm="{DGM}" xmlns:a="{A}" uniqueId="{STYLE}"><dgm:title val="简洁"/><dgm:styleLbl name="node0"><dgm:style><a:lnRef idx="0"><a:schemeClr val="phClr"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="phClr"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="phClr"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></dgm:style></dgm:styleLbl></dgm:styleDef>"#
    )
}

fn geom(geometry: &Geometry) -> String {
    let preset = match geometry {
        Geometry::Box => "rect",
        Geometry::Ellipse => "ellipse",
        Geometry::Path { points, closed } => {
            let mut path = String::new();
            for (i, [x, y]) in points.iter().enumerate() {
                let op = if i == 0 { "moveTo" } else { "lnTo" };
                path.push_str(&format!(
                    r#"<a:{op}><a:pt x="{}" y="{}"/></a:{op}>"#,
                    (x * 100000.).round() as i32,
                    (y * 100000.).round() as i32
                ));
            }
            if *closed {
                path.push_str("<a:close/>");
            }
            let mode = if *closed { "norm" } else { "none" };
            return format!(
                r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="l" t="t" r="r" b="b"/><a:pathLst><a:path w="100000" h="100000" fill="{mode}">{path}</a:path></a:pathLst></a:custGeom>"#
            );
        }
    };
    format!(r#"<a:prstGeom prst="{preset}"><a:avLst/></a:prstGeom>"#)
}
pub(super) fn drawing(model: &SmartArt, d: &Drawing) -> String {
    let mut xml = format!(
        r#"{HEAD}<dsp:drawing xmlns:dgm="{DGM}" xmlns:dsp="{DSP}" xmlns:a="{A}"><dsp:spTree><dsp:nvGrpSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/>"#
    );
    for (i, obj) in d.elements.iter().enumerate() {
        let [x, y, w, h] = obj.bounds.map(emu);
        let key = obj.node.map_or_else(|| id(80000 + i), |j| pres(j + 1));
        let n = i + 1;
        let geometry = geom(&obj.geometry);
        let fill = if let Some(j) = obj.picture {
            image(j)
        } else {
            obj.fill
                .map_or_else(|| "<a:noFill/>".to_string(), |v| solid(v, obj.alpha))
        };
        let line = if let Some((rgb, width)) = obj.stroke {
            format!(r#"<a:ln w="{}">{}</a:ln>"#, emu(width), solid(rgb, 1.))
        } else {
            "<a:ln><a:noFill/></a:ln>".into()
        };
        xml.push_str(&format!(r#"<dsp:sp modelId="{key}"><dsp:nvSpPr><dsp:cNvPr id="{n}" name="Shape {n}"/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>{geometry}{fill}{line}</dsp:spPr>"#));
        if let Some(j) = obj.node {
            let text = run(
                &model.nodes[j].text,
                obj.font_size,
                obj.text_color,
                obj.left_align,
            );
            let [l, t] = obj.inset.map(emu);
            xml.push_str(&format!(r#"<dsp:txBody><a:bodyPr wrap="square" anchor="ctr" lIns="{l}" rIns="{l}" tIns="{t}" bIns="{t}"><a:normAutofit/></a:bodyPr><a:lstStyle/>{text}</dsp:txBody>"#));
        }
        xml.push_str("</dsp:sp>");
    }
    xml.push_str("</dsp:spTree></dsp:drawing>");
    xml
}
