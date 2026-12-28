//! Native DrawingML groups. A display list for a chart, SmartArt, a table or
//! a vector image is not an editable group and must never be flattened.
use super::*;
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Copy, Default)]
pub(super) struct Grouping {
    native: bool,
    no_group: bool,
    pub(super) keep: bool,
}

impl Grouping {
    pub(super) fn read(n: Node, nv: Option<Node>) -> Self {
        let locked = |name| {
            nv.is_some_and(|v| {
                v.descendants().any(|c| {
                    c.is_element()
                        && c.tag_name().name().ends_with("Locks")
                        && theme::flag(c, name) == Some(true)
                })
            })
        };
        let native = tag(n, "grpSp");
        let keep = native
            && (locked("noUngrp")
            || nv.is_some_and(|v| desc(v, "hlinkClick").is_some() || desc(v, "hlinkHover").is_some())
            || child(n, "grpSpPr").is_some_and(|p| {
                p.children().any(|c| c.is_element() && !tag(c, "xfrm"))
            })
            || n.children().filter(Node::is_element).any(|c| !matches!(c.tag_name().name(),
                "nvGrpSpPr" | "grpSpPr" | "sp" | "pic" | "cxnSp" | "grpSp" | "graphicFrame"))
            // Local namespaces must not disappear when a child is lifted.
            || n.parent().is_some_and(|parent| n.namespaces().any(|ns|
                parent.lookup_namespace_uri(ns.name()) != Some(ns.uri()))));
        Self {
            native,
            no_group: tag(n, "graphicFrame") || locked("noGrp"),
            keep,
        }
    }
}

impl Shape {
    pub fn is_group(&self) -> bool {
        self.grouping.native && self.design.group.is_some()
    }

    /// Fields are evaluated on load. A plain text editor must not turn slide
    /// numbers or dates into literals, including on a nested group.
    pub fn editable_member_text(&self) -> bool {
        self.editable
            && !self.design.hidden
            && !self.design.locked
            && self.design.text.as_ref().is_none_or(|t| {
                t.paragraphs
                    .iter()
                    .flat_map(|p| &p.runs)
                    .all(|r| r.field.is_none())
            })
    }

    pub fn set_member_text(&mut self, path: &[usize], value: String) -> Result<()> {
        let mut target = self;
        ensure!(!path.is_empty(), "请先选择组内的文本框");
        for &index in path {
            ensure!(
                target.is_group() && !target.design.locked && !target.design.hidden,
                "无法编辑此组合"
            );
            target = Arc::make_mut(&mut target.design)
                .group
                .as_mut()
                .and_then(|g| g.objects.get_mut(index))
                .context("组内对象不存在")?;
        }
        ensure!(target.editable_member_text(), "组内文字受保护");
        target.text = value;
        target.sync_text();
        Ok(())
    }

    pub fn can_group(&self) -> bool {
        !self.grouping.no_group
            && !self.design.hidden
            && !self.design.locked
            && self.design.placeholder.is_none()
            && self.media.is_none()
            && self.graphic().is_none()
            && (self.design.group.is_none() || self.is_group())
    }

    pub(super) fn index_source(&mut self, next: &mut usize, protected: &HashSet<u32>) {
        self.origin = Some(*next);
        *next += 1;
        if self.is_group() {
            self.grouping.keep |= protected.contains(&self.shape_id());
            if let Some(g) = &mut Arc::make_mut(&mut self.design).group {
                for child in &mut g.objects {
                    child.index_source(next, protected);
                }
            }
        }
    }

    fn fits_group(&self, depth: u8) -> bool {
        depth < 48
            && (!self.is_group()
                || self
                    .design
                    .group
                    .as_ref()
                    .is_some_and(|g| g.objects.iter().all(|s| s.fits_group(depth + 1))))
    }

    // Match the canvas transform: child coordinates are expressed in chOff /
    // chExt. A reflection in one axis also reverses the local rotation.
    fn lift_child(&self, child: &mut Shape, space: [f32; 4]) -> Result<()> {
        let [x, y, w, h] = space;
        let (sx, sy) = (self.w / w, self.h / h);
        let d = &self.design;
        if !d.flip_x && !d.flip_y && d.rotation == 0. {
            if self.rect() == space {
                return Ok(());
            }
            child.x = self.x + (child.x - x) * sx;
            child.y = self.y + (child.y - y) * sy;
        } else {
            let dx =
                ((child.x + child.w / 2. - x) * sx - self.w / 2.) * if d.flip_x { -1. } else { 1. };
            let dy =
                ((child.y + child.h / 2. - y) * sy - self.h / 2.) * if d.flip_y { -1. } else { 1. };
            let (sin, cos) = d.rotation.to_radians().sin_cos();
            child.x = self.x + self.w / 2. + dx * cos - dy * sin - child.w * sx / 2.;
            child.y = self.y + self.h / 2. + dx * sin + dy * cos - child.h * sy / 2.;
            let local = Arc::make_mut(&mut child.design);
            let sign = if d.flip_x ^ d.flip_y { -1. } else { 1. };
            local.rotation = (d.rotation + sign * local.rotation).rem_euclid(360.);
            local.flip_x ^= d.flip_x;
            local.flip_y ^= d.flip_y;
        }
        child.w *= sx;
        child.h *= sy;
        ensure!(
            child
                .rect()
                .iter()
                .all(|n| n.is_finite() && n.abs() <= 32000.)
                && child.w > 0.
                && child.h > 0.,
            "组合内的对象尺寸超出范围，已保留组合"
        );
        Ok(())
    }
}

impl Slide {
    pub(super) fn source_objects<'a>(
        &self,
        tree: Node<'a, 'a>,
    ) -> Result<Vec<(Node<'a, 'a>, &Shape)>> {
        fn visit<'a, 's>(
            n: Node<'a, 'a>,
            shapes: &'s [Shape],
            out: &mut Vec<(Node<'a, 'a>, &'s Shape)>,
        ) -> Result<()> {
            let mut nodes = drawing_nodes(n);
            for shape in shapes {
                let node = nodes.next().context("源对象已丢失")?;
                ensure!(shape.origin == Some(out.len()), "源对象编号不匹配");
                out.push((node, shape));
                if shape.is_group()
                    && let Some(g) = &shape.design.group
                {
                    visit(node, &g.objects, out)?;
                }
            }
            ensure!(nodes.next().is_none(), "源对象数量不匹配");
            Ok(())
        }
        let mut out = vec![];
        if let Some(source) = &self.original {
            visit(tree, &source.shapes, &mut out)?;
        }
        Ok(out)
    }

    /// Collect in paint order and occupy the topmost selected slot. Unselected
    /// shapes retain their relative order, including locked and hidden objects.
    pub fn group_objects(&mut self, indices: &[usize]) -> Result<usize> {
        let ids: BTreeSet<_> = indices.iter().copied().collect();
        ensure!(ids.len() >= 2, "请先选择至少两个对象");
        let mut left = f32::INFINITY;
        let mut top = left;
        let (mut right, mut bottom) = (-left, -left);
        for &i in &ids {
            let o = self.shapes.get(i).context("对象不存在")?;
            ensure!(
                o.can_group(),
                "请选择可组合的形状、文本框或图片，避开占位符和受保护对象"
            );
            ensure!(o.fits_group(1), "组合层级过多");
            let (sin, cos) = o.design.rotation.to_radians().sin_cos();
            let (w, h) = (
                o.w * cos.abs() + o.h * sin.abs(),
                o.h * cos.abs() + o.w * sin.abs(),
            );
            left = left.min(o.x + (o.w - w) / 2.);
            top = top.min(o.y + (o.h - h) / 2.);
            right = right.max(o.x + (o.w + w) / 2.);
            bottom = bottom.max(o.y + (o.h + h) / 2.);
        }
        let id = self
            .max_source_id()
            .checked_add(1)
            .context("对象编号超出范围")?;
        let mut shape = Shape::textbox(left, top, right - left, bottom - top, "");
        let space = shape.rect();
        ensure!(
            space.iter().all(|n| n.is_finite() && n.abs() <= 32000.)
                && shape.w > 0.
                && shape.h > 0.,
            "组合尺寸超出范围"
        );
        let slot = ids.last().copied().unwrap() + 1 - ids.len();
        let mut objects = Vec::with_capacity(ids.len());
        let mut remaining = Vec::with_capacity(self.shapes.len() - ids.len() + 1);
        for (i, o) in std::mem::take(&mut self.shapes).into_iter().enumerate() {
            if ids.contains(&i) {
                objects.push(o);
            } else {
                remaining.push(o);
            }
        }
        shape.editable = false;
        shape.grouping.native = true;
        let design = Arc::make_mut(&mut shape.design);
        design.id = id;
        design.name = format!("组合 {id}");
        design.group = Some(Group { space, objects });
        remaining.insert(slot, shape);
        self.shapes = remaining;
        Ok(slot)
    }

    /// Detach one level only. Validate *all* children before modifying the
    /// slide so a failed extraction never leaves a partial selection behind.
    pub fn ungroup_object(&mut self, index: usize) -> Result<Vec<usize>> {
        let shape = self.shapes.get(index).context("对象不存在")?;
        ensure!(
            shape.is_group() && !shape.design.locked && !shape.design.hidden,
            "请先选择一个组合"
        );
        let group = shape.design.group.as_ref().context("此对象不是组合")?;
        ensure!(
            !group.objects.is_empty() && !shape.grouping.keep && shape.design.jump.is_none(),
            "此组合包含受保护的格式或引用，已保留组合"
        );
        let id = shape.shape_id();
        let a = &self.scene.animation;
        ensure!(
            !a.triggers.contains_key(&id)
                && !a
                    .steps
                    .iter()
                    .chain(a.triggers.values().flatten())
                    .any(|step| step.effects.iter().any(|e| e.target == id)),
            "请先移除组合自身的动画"
        );
        let mut children = group.objects.clone();
        for child in &mut children {
            ensure!(!child.design.locked, "组合内包含受保护对象，无法拆分");
            shape.lift_child(child, group.space)?;
        }
        let selected = children
            .iter()
            .enumerate()
            .filter_map(|(i, o)| (!o.design.hidden).then_some(index + i))
            .collect();
        self.shapes.splice(index..=index, children);
        Ok(selected)
    }
}
