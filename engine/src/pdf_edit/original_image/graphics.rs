//! Only place images whose whole visual extent is known. Track rectangular
//! clips in view space: a subsequent cm does not move an existing clip.
use super::{Matrix, Resources, Space, numbers};
use anyhow::{Context, Result, ensure};
use lopdf::content::Operation;

pub(super) type Rect = [f32; 4];

fn aligned(m: Matrix) -> bool {
    let [a, b, c, d, _, _] = m.0;
    (b.abs() < 1e-8 && c.abs() < 1e-8) || (a.abs() < 1e-8 && d.abs() < 1e-8)
}

fn contains([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    a >= x - 0.01 && b >= y - 0.01 && a + c <= x + w + 0.01 && b + d <= y + h + 0.01
}

fn intersect([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> Rect {
    let (left, top) = (x.max(a), y.max(b));
    [
        left,
        top,
        (x + w).min(a + c) - left,
        (y + h).min(b + d) - top,
    ]
}

#[derive(Clone, Copy)]
struct State {
    ctm: Matrix,
    clip: Option<Rect>,
    visible: bool,
    masked: bool,
    text_clip: bool,
}

enum Path {
    Empty,
    Rectangle(Rect),
    Complex,
}

pub(super) struct Graphics {
    current: State,
    stack: Vec<State>,
    path: Path,
    marked: Vec<bool>,
    in_text: bool,
}

impl Graphics {
    pub fn new(space: Space) -> Self {
        let [w, h] = space.size();
        Self {
            current: State {
                ctm: Matrix::UNIT,
                clip: Some([0., 0., w, h]),
                visible: true,
                masked: false,
                text_clip: false,
            },
            stack: vec![],
            path: Path::Empty,
            marked: vec![],
            in_text: false,
        }
    }
    pub fn observe(
        &mut self,
        op: &Operation,
        resources: &Resources<'_>,
        space: Space,
    ) -> Result<()> {
        let args = op.operands.as_slice();
        let s = &mut self.current;
        match op.operator.as_str() {
            "q" => {
                ensure!(self.stack.len() < 256, "本页图形层级过深");
                self.stack.push(*s);
            }
            "Q" => *s = self.stack.pop().context("本页图形状态不完整")?,
            "cm" => s.ctm = s.ctm.concat(numbers(args)?),
            "gs" => {
                let Some(gs) = args
                    .first()
                    .and_then(|v| resources.lookup(b"ExtGState", v.as_name().ok()?))
                else {
                    s.clip = None;
                    return Ok(());
                };
                if let Ok(alpha) = gs.get(b"ca") {
                    s.visible = alpha.as_float_f64().is_ok_and(|a| a > 0.);
                }
                if let Ok(mask) = gs.get(b"SMask") {
                    s.masked = mask.as_name().ok() != Some(b"None");
                }
            }
            "re" if matches!(self.path, Path::Empty) && aligned(s.ctm) => {
                let [x, y, w, h] = numbers(args)?;
                self.path = Path::Rectangle(s.ctm.rect(space, [x, y, x + w, y + h]));
            }
            "m" | "l" | "c" | "v" | "y" | "re" => self.path = Path::Complex,
            "W" | "W*" => {
                s.clip = match (s.clip, &self.path) {
                    (Some(clip), Path::Rectangle(r)) => Some(intersect(clip, *r)),
                    _ => None,
                };
            }
            "n" | "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                self.path = Path::Empty;
            }
            "BT" => self.in_text = true,
            "ET" => self.in_text = false,
            "Tr" => {
                s.text_clip = !args
                    .first()
                    .is_some_and(|a| matches!(a.as_i64(), Ok(0..=3)))
            }
            "Tj" | "TJ" | "'" | "\"" if s.text_clip => s.clip = None,
            "BMC" | "BDC" => {
                ensure!(self.marked.len() < 256, "本页标记层级过深");
                self.marked.push(
                    args.first().and_then(|o| o.as_name().ok()) == Some(b"OC")
                        || args.get(1).is_some_and(|o| {
                            o.as_dict()
                                .ok()
                                .or_else(|| resources.lookup(b"Properties", o.as_name().ok()?))
                                .is_none_or(|d| d.has(b"ActualText") || d.has(b"OC"))
                        }),
                );
            }
            "EMC" => {
                self.marked.pop();
            }
            _ => {}
        }
        Ok(())
    }

    pub fn placement(&self, space: Space, isolated: bool, inner: Matrix) -> Option<Placement> {
        let State {
            ctm,
            clip,
            visible,
            masked,
            ..
        } = self.current;
        let image = ctm.concat(inner.0);
        if !visible || masked || self.in_text || !aligned(image) || self.marked.contains(&true) {
            return None;
        }
        let clip = clip?;
        let rect = image.rect(space, [0., 0., 1., 1.]);
        if rect[2] < 0.1 || rect[3] < 0.1 || !contains(clip, rect) {
            return None;
        }
        let parent = if isolated {
            Some(self.stack.last()?.ctm)
        } else {
            None
        };
        Some(Placement {
            ctm,
            inner,
            parent,
            rect,
            clip,
        })
    }
}

pub(super) struct Placement {
    pub ctm: Matrix,
    inner: Matrix,
    pub parent: Option<Matrix>,
    pub rect: Rect,
    clip: Rect,
}

impl Placement {
    pub(super) fn source_axes(&self, space: Space) -> [[f32; 2]; 3] {
        let matrix = self.ctm.concat(self.inner.0);
        // PDF image coordinates run bottom-up, encoded samples top-down.
        [
            matrix.point(space, 0., 1.),
            matrix.point(space, 1., 1.),
            matrix.point(space, 0., 0.),
        ]
    }
    /// Apply the viewport change outside a possible transparency group.
    /// Its own clipping rectangle and local coordinate system travel with it.
    pub fn transform(&self, space: Space, dest: Rect) -> Result<[f64; 6]> {
        ensure!(
            contains(self.clip, dest),
            "图片超出原有裁剪区域，请缩小或调整位置"
        );
        let base = self.parent.unwrap_or(self.ctm);
        let [a, b, c, d, e, f] = base.0;
        let det = a * d - b * c;
        ensure!(det.is_finite() && det.abs() > 1e-12, "无法可靠定位原图");
        let inverse = Matrix([d, -b, -c, a, c * f - d * e, b * e - a * f].map(|v| v / det));
        let bounds = |[x, y, w, h]: Rect| {
            let [l, b] = space.to_pdf([x, y]).map(f64::from);
            let [r, t] = space.to_pdf([x + w, y + h]).map(f64::from);
            [l.min(r), b.min(t), (r - l).abs(), (t - b).abs()]
        };
        let [x, y, w, h] = bounds(self.rect);
        let [u, v, width, height] = bounds(dest);
        let (sx, sy) = (width / w, height / h);
        let matrix = inverse
            .concat([sx, 0., 0., sy, u - x * sx, v - y * sy])
            .concat(self.ctm.0)
            .0;
        let check = base
            .concat(matrix)
            .concat(self.inner.0)
            .rect(space, [0., 0., 1., 1.]);
        ensure!(
            matrix.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
                && dest
                    .into_iter()
                    .zip(check)
                    .all(|(a, b)| (a - b).abs() <= 0.01),
            "图片位置精度不足，已取消操作"
        );
        Ok(matrix)
    }
}
