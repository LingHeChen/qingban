//! List and hierarchy layouts used by Office diagrams without a drawing
//! cache. All coordinates use the current host's frame, in points.
use super::*;
use SmartLayout::*;
use grouped::{lighten, rounded};

impl Canvas<'_> {
    fn caption_group(&mut self, group: Range<usize>, [x, y, w, h]: Rect, bg: u32) {
        let i = group.start;
        let count = group.len();
        let line = (h / count as f32).min(self.model.font_size * 1.56);
        self.label(i, [x, y, w, line], bg, true);
        if count > 1 {
            self.items(
                i + 1..group.end,
                [
                    x + w * 0.024,
                    y + line,
                    w * 0.976,
                    line * (count - 1) as f32,
                ],
                bg,
            );
        }
    }
    pub(super) fn illustrated(&mut self) {
        let groups = self.roots();
        let [w, h] = self.size;
        let count = groups.len() as f32;
        let layout = self.model.layout;
        let base = self.model.color(0);
        let pic = self.model.decoration("fgImgPlace1", lighten(base, 0.63));
        if layout == PictureCaption {
            let r = [0., 0., w, h * 0.45];
            self.panel(
                r,
                rounded(r),
                Some(
                    self.model
                        .decoration("alignAccFollowNode1", lighten(base, 0.73)),
                ),
                None,
            );
        }
        let max_items = groups.iter().map(Range::len).max().unwrap_or(1);
        // Link line height across picture captions, including their bullet
        // positions, rather than shrinking the text after placing each group.
        let caption_line = (h * 0.50 / max_items as f32).min(self.model.font_size * 1.56);
        for (k, group) in groups.into_iter().enumerate() {
            let i = group.start;
            let color = self.model.color(i);
            let k = k as f32;
            match layout {
                PictureCaption => {
                    let width = w * 0.94 / (count + (count - 1.) * 0.20);
                    let x = w * 0.03 + k * width * 1.2;
                    let r = [x, h * 0.45, width, h * 0.55];
                    self.panel(r, rounded(r), Some(color), None);
                    self.panel([x, r[1], width, h * 0.09], Geometry::Box, Some(color), None);
                    self.picture_panel(i, [x, h * 0.06, width, h * 0.33], pic);
                    let height = caption_line * group.len() as f32;
                    self.caption_group(
                        group,
                        [x + width * 0.035, h * 0.466, width * 0.93, height],
                        color,
                    );
                }
                PictureBlocks => {
                    let height = h / (count + (count - 1.) * 0.1);
                    let y = k * height * 1.1;
                    let r = [0., y, w, height];
                    self.panel(r, rounded(r), Some(color), None);
                    self.picture_panel(
                        i,
                        [w * 0.05, y + height * 0.1, w * 0.21, height * 0.80],
                        pic,
                    );
                    let tall = (height * 0.86 / max_items as f32).min(self.model.font_size * 1.56)
                        * group.len() as f32;
                    self.caption_group(
                        group,
                        [w * 0.28, y + (height - tall) * 0.5, w * 0.68, tall],
                        color,
                    );
                }
                BoxList => {
                    let height = h / count;
                    let y = k * height;
                    let cap = height * 0.465;
                    let head = [w * 0.05, y, w * 0.70, cap];
                    self.panel(head, rounded(head), Some(color), None);
                    self.label(i, head, color, true);
                    let body = [0., y + height * 0.51, w, height * 0.434];
                    self.panel(body, Geometry::Box, Some(0xffffff), Some((color, 0.92)));
                    self.items(
                        i + 1..group.end,
                        [w * 0.055, body[1], w * 0.90, body[3]],
                        0xffffff,
                    );
                }
                AccentProcess => {
                    let unit = w / (count + (count - 1.) * 0.35);
                    let x = k * unit * 1.35;
                    let outer = [x, 0., unit * 0.81, h * 0.71];
                    let inner = [x + unit * 0.19, h * 0.24, unit * 0.81, h * 0.76];
                    if k + 1. < count {
                        let gap = unit * 0.35;
                        let y = h * 0.48;
                        self.arrow(
                            [x + unit * 0.8, y],
                            [x + unit + gap * 0.96, y],
                            (h * 0.25).min(gap * 0.48),
                            self.model.decoration("sibTrans2D1", lighten(color, 0.54)),
                        );
                    }
                    self.panel(outer, rounded(outer), Some(color), None);
                    self.label(
                        i,
                        [x + unit * 0.04, h * 0.01, unit * 0.73, h * 0.21],
                        color,
                        true,
                    );
                    self.panel(inner, rounded(inner), Some(0xffffff), Some((color, 1.)));
                    self.items(
                        i + 1..group.end,
                        [x + unit * 0.24, h * 0.30, unit * 0.71, h * 0.64],
                        0xffffff,
                    );
                }
                _ => unreachable!(),
            }
        }
    }
    pub(super) fn levels(&mut self) {
        let nodes = &self.model.nodes;
        let [w, h] = self.size;
        if self.model.layout == LevelHierarchy {
            let n = nodes.len();
            let gaps = nodes.iter().skip(1).filter(|n| n.level == 0).count();
            let row = h / (n as f32 + 0.72 * gaps as f32);
            let mut y = 0.;
            for (i, node) in nodes.iter().enumerate() {
                if i > 0 && node.level == 0 {
                    y += row * 0.72;
                }
                let width = w * 0.80 * (1. - 0.18 * node.level.min(4) as f32);
                let card = [(w - width) / 2., y + row * 0.11, width, row * 0.78];
                self.card(i, card, Geometry::Box, 1.);
                y += row;
            }
            return;
        }
        // The block hierarchy partitions each parent horizontally amongst
        // its immediate children. A leaf keeps its own share of the width.
        let levels = nodes.iter().map(|n| n.level).max().unwrap_or_default() + 1;
        let mut parent = vec![nodes.len(); levels + 1];
        let mut boxes = vec![(0., w); nodes.len() + 1];
        let mut count = vec![0usize; nodes.len() + 1];
        let mut ancestors = Vec::with_capacity(nodes.len());
        for (i, node) in nodes.iter().enumerate() {
            let p = parent[node.level];
            count[p] += 1;
            ancestors.push(p);
            parent[node.level + 1] = i;
        }
        let mut placed = vec![0usize; count.len()];
        let first = if levels == 1 {
            h
        } else {
            2. * h / (levels + 1) as f32
        };
        for (i, node) in nodes.iter().enumerate() {
            let p = ancestors[i];
            let width = boxes[p].1 / count[p] as f32;
            let x = boxes[p].0 + placed[p] as f32 * width;
            placed[p] += 1;
            boxes[i] = (x, width);
            let y = if node.level == 0 {
                0.
            } else {
                first * (node.level + 1) as f32 * 0.5
            };
            let height = if node.level == 0 { first } else { first * 0.5 };
            let pad = (width.min(height) * 0.012).min(1.8);
            let r = [x + pad, y + pad, width - 2. * pad, height - 2. * pad];
            self.card(i, r, rounded(r), 1.);
        }
    }
}
