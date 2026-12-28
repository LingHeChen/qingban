//! Preserve imported animation branches. A build we can reproduce byte for
//! byte is editable. Anything more complex stays in the source timing tree.
use super::*;

use super::builds::{group_xml, groups, parse_group};
const NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
fn list<'a>(n: Node<'a, 'a>, kind: &str) -> Option<Node<'a, 'a>> {
    child(
        n.descendants()
            .find(|e| tag(*e, "cTn") && attr(*e, "nodeType") == Some(kind))?,
        "childTnLst",
    )
}
pub(super) fn recognize(root: Node, animation: &Animation) -> (bool, bool, Vec<Build>) {
    let Some(time) = child(root, "timing") else {
        return (
            !root
                .children()
                .any(|n| tag(n, "AlternateContent") && desc(n, "timing").is_some()),
            true,
            vec![],
        );
    };
    let Some(main) = list(time, "mainSeq") else {
        return (
            list(time, "tmRoot").is_some()
                && !time
                    .descendants()
                    .any(|n| attr(n, "nodeType") == Some("mainSeq")),
            true,
            vec![],
        );
    };
    let mut managed = Vec::new();
    let mut steps = animation.steps.iter().rev();
    let mut whole = true;
    for par in main.children().rev().filter(Node::is_element) {
        let Some(group) = parse_group(par) else {
            whole = false;
            break;
        };
        let Some(step) = steps.next() else {
            whole = false;
            break;
        };
        if step.effects.len() != group.len()
            || !step
                .effects
                .iter()
                .zip(&group)
                .all(|(e, b)| e.target == b.target)
            || group[0].start != BuildStart::Click
                && par.prev_siblings().skip(1).any(|e| e.is_element())
        {
            whole = false;
            break;
        }
        managed.extend(group.into_iter().rev());
    }
    managed.reverse();
    (true, whole, managed)
}
impl Slide {
    pub fn can_append_build(&self) -> bool {
        self.original.as_ref().is_none_or(|s| s.can_append)
    }
    pub fn builds(&self) -> &[Build] {
        &self.builds
    }
    pub fn can_start_automatically(&self) -> bool {
        self.original.as_ref().is_none_or(|s| s.can_auto) && self.can_append_build()
    }
    /// Number of click steps before the editable tail of the original timeline.
    pub fn imported_clicks(&self) -> usize {
        self.scene.animation.clicks().saturating_sub(
            self.builds
                .iter()
                .filter(|b| b.start == BuildStart::Click)
                .count(),
        )
    }
    pub fn add_build(&mut self, index: usize, kind: BuildKind, millis: u32) -> Result<()> {
        self.add_timed_build(index, kind, millis, BuildStart::Click, 0)
    }
    pub fn add_timed_build(
        &mut self,
        index: usize,
        kind: BuildKind,
        millis: u32,
        start: BuildStart,
        delay: u32,
    ) -> Result<()> {
        ensure!(
            start == BuildStart::Click || !self.builds.is_empty() || self.can_start_automatically(),
            "原稿动画之后的首个新增效果应从单击开始"
        );
        ensure!(self.can_append_build(), "此页的时间轴仅支持播放");
        ensure!(self.builds.len() < 1000, "此页的动画数量超过限制");
        let highest = self.max_source_id();
        let shape = self.shapes.get_mut(index).context("未选中对象")?;
        ensure!(
            !shape.design.hidden && !shape.design.locked && shape.media.is_none(),
            "请选中可编辑的非媒体对象"
        );
        if shape.shape_id() == 0 {
            ensure!(shape.origin.is_none(), "原对象缺少有效编号");
            Arc::make_mut(&mut shape.design).id =
                highest.checked_add(1).context("对象编号超出范围")?;
        }
        Arc::make_mut(&mut self.builds).push(Build::normalized(
            shape.shape_id(),
            kind,
            millis,
            start,
            delay,
        ));
        self.refresh_animation();
        Ok(())
    }
    pub fn revise_build(&mut self, index: usize, kind: BuildKind, millis: u32) -> Result<()> {
        let old = self.builds.get(index).context("动画不存在")?;
        self.retime_build(index, kind, millis, old.start, old.delay)
    }
    pub fn retime_build(
        &mut self,
        index: usize,
        kind: BuildKind,
        millis: u32,
        start: BuildStart,
        delay: u32,
    ) -> Result<()> {
        ensure!(
            index != 0 || start == BuildStart::Click || self.can_start_automatically(),
            "不能改写原稿的播放分组"
        );
        let b = Arc::make_mut(&mut self.builds)
            .get_mut(index)
            .context("动画不存在")?;
        *b = Build::normalized(b.target, kind, millis, start, delay);
        self.refresh_animation();
        Ok(())
    }
    pub fn move_build(&mut self, from: usize, to: usize) -> Result<()> {
        ensure!(
            from < self.builds.len() && to < self.builds.len(),
            "动画不存在"
        );
        let v = Arc::make_mut(&mut self.builds);
        let b = v.remove(from);
        v.insert(to, b);
        self.refresh_animation();
        Ok(())
    }
    pub fn remove_build(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.builds.len(), "动画不存在");
        Arc::make_mut(&mut self.builds).remove(index);
        self.refresh_animation();
        Ok(())
    }
    fn program_changed(&self) -> bool {
        self.original
            .as_ref()
            .map_or(&[][..], |p| p.builds.as_slice())
            != self.builds()
    }
    pub(super) fn strip_edited_builds(&self, src: &str) -> Result<Option<String>> {
        let Some(old) = self
            .original
            .as_ref()
            .filter(|o| !o.builds.is_empty() && self.program_changed())
        else {
            return Ok(None);
        };
        let doc = Document::parse(src)?;
        let main = list(doc.root_element(), "mainSeq").context("原时间轴缺失")?;
        let mut edits = vec![];
        for (n, b) in main
            .children()
            .rev()
            .filter(Node::is_element)
            .zip(groups(&old.builds).rev())
        {
            ensure!(parse_group(n).as_deref() == Some(b), "原时间轴已变更");
            edits.push((n.range(), String::new()));
        }
        ensure!(edits.len() == groups(&old.builds).count(), "原动画数量不符");
        Ok(Some(patch(src, edits)?))
    }
    pub(super) fn write_program(&self, src: String) -> Result<String> {
        if !self.program_changed() || self.builds.is_empty() {
            return Ok(src);
        }
        let doc = Document::parse(&src)?;
        let root = doc.root_element();
        let time = child(root, "timing");
        let max = time
            .into_iter()
            .flat_map(|n| n.descendants())
            .filter(|n| tag(*n, "cTn"))
            .filter_map(|n| attr(n, "id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        let mut next = max.checked_add(1).context("时间轴编号超出范围")?;
        let seq_id = if let Some(seq) = time.and_then(|n| list(n, "mainSeq")) {
            attr(seq.parent().context("主时间轴缺失")?, "id").and_then(|s| s.parse().ok())
        } else {
            let used = u32::try_from(self.builds.len() * 4 + groups(&self.builds).count())?;
            next.checked_add(used)
        };
        let mut parts = String::new();
        for group in groups(&self.builds) {
            let start = next;
            next = next
                .checked_add(1 + 4 * u32::try_from(group.len())?)
                .context("时间轴编号超出范围")?;
            ensure!(
                group[0].start == BuildStart::Click || seq_id.is_some(),
                "原时间轴缺少编号"
            );
            parts.push_str(&group_xml(group, start, seq_id.unwrap_or_default()));
        }
        let extend = |n: Node, v: &str| -> Result<String> {
            let xml = wrap(n, &format!("{}{v}", contents(n)));
            patch(&src, vec![(n.range(), xml)])
        };
        let out = if let Some(seq) = time.and_then(|n| list(n, "mainSeq")) {
            extend(seq, &parts)?
        } else {
            let tm = next.checked_add(1).context("时间轴编号超出范围")?;
            let seq = format!(
                r#"<p:seq xmlns:p="{NS}" concurrent="1" nextAc="seek"><p:cTn id="{next}" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{parts}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq>"#
            );
            if let Some(t) = time {
                extend(list(t, "tmRoot").context("无法追加主时间轴")?, &seq)?
            } else {
                let at = tail(root)?;
                let time = format!(
                    r#"<p:timing xmlns:p="{NS}"><p:tnLst><p:par><p:cTn id="{tm}" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>{seq}</p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
                );
                patch(&src, vec![(at..at, time)])?
            }
        };
        Document::parse(&out).context("动画时间轴写入失败")?;
        Ok(out)
    }
}
fn tail(root: Node) -> Result<usize> {
    if let Some(n) = child(root, "extLst") {
        return Ok(n.range().start);
    }
    Ok(root.range().start + raw(root).rfind("</").context("缺少幻灯片结束标记")?)
}

impl Transition {
    pub fn set_kind(&mut self, kind: TransitionKind) {
        self.kind = kind;
        self.substitute = None;
        self.direction = if kind == TransitionKind::Strips {
            Direction::DownRight
        } else {
            Direction::Left
        };
        self.black = false;
        self.inward = false;
        self.vertical = false;
        if kind == TransitionKind::Cut {
            self.duration = 0.
        } else if self.duration <= 0. {
            self.duration = match kind {
                TransitionKind::Morph => 1.,
                TransitionKind::Airplane => 1.25,
                _ => 0.6,
            };
        }
    }
    fn tag(&self) -> String {
        use TransitionKind::*;
        let dir = match self.direction {
            Direction::Up => "u",
            Direction::Down => "d",
            Direction::Left => "l",
            Direction::Right => "r",
            Direction::UpLeft => "lu",
            Direction::UpRight => "ru",
            Direction::DownLeft => "ld",
            Direction::DownRight => "rd",
        };
        let shape = if self.inward { "in" } else { "out" };
        let orient = if self.vertical { "vert" } else { "horz" };
        let black = i32::from(self.black);
        let kind = match self.kind {
            Cut => format!("cut thruBlk=\"{black}\""),
            Fade => format!("fade thruBlk=\"{black}\""),
            Push => format!("push dir=\"{dir}\""),
            Wipe => format!("wipe dir=\"{dir}\""),
            Cover => format!("cover dir=\"{dir}\""),
            Pull => format!("pull dir=\"{dir}\""),
            Split => format!("split orient=\"{orient}\" dir=\"{shape}\""),
            Blinds => format!("blinds dir=\"{orient}\""),
            Strips => format!("strips dir=\"{dir}\""),
            Bars => format!("randomBar dir=\"{orient}\""),
            Dissolve => "dissolve".into(),
            Wheel => format!("wheel spokes=\"{}\"", self.spokes),
            Comb => format!("comb dir=\"{orient}\""),
            Zoom => format!("zoom dir=\"{shape}\""),
            Diamond => "diamond".into(),
            Circle => "circle".into(),
            Plus => format!("plus dir=\"{shape}\""),
            Box => format!("box dir=\"{shape}\""),
            Checker => format!("checker dir=\"{orient}\""),
            Newsflash => "newsflash".into(),
            Airplane => return r#"<p15:prstTrans prst="airplane"/>"#.into(),
            Morph => return r#"<p159:morph option="byObject"/>"#.into(),
        };
        format!("<p:{kind}/>")
    }
    fn duration_ms(&self) -> (u32, &'static str) {
        let ms = (self.duration.clamp(0., 60.) * 1000.).round() as u32;
        (
            ms,
            if ms <= 550 {
                "fast"
            } else if ms <= 850 {
                "med"
            } else {
                "slow"
            },
        )
    }
    /// Retiming must leave the source effect (including unknown Office
    /// extensions, Morph text options, sound and fallback) completely intact.
    fn retime(&self, old: &Self, block: Node) -> Result<Option<String>> {
        let mut timed = old.clone();
        timed.duration = self.duration;
        timed.on_click = self.on_click;
        timed.after = self.after;
        if timed != *self {
            return Ok(None);
        }
        const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
        let start = block.range().start;
        let (ms, speed) = self.duration_ms();
        let mut edits = vec![];
        let replace = |n: Node, precise: bool| -> Result<String> {
            let offset = n.range().start;
            let mut changes = vec![];
            let mut add = String::new();
            let mut set = |name: &str, value: Option<String>| {
                if let Some(a) = n.attributes().find(|a| {
                    a.name() == name
                        && (a.namespace().is_none() || name == "dur" && a.namespace() == Some(P14))
                }) {
                    let r = if value.is_some() {
                        a.range_value()
                    } else {
                        a.range()
                    };
                    changes.push((r.start - offset..r.end - offset, value.unwrap_or_default()));
                } else if let Some(value) = value {
                    if name == "dur" {
                        if let Some(prefix) = n.lookup_prefix(P14) {
                            add += &format!(r#" {prefix}:dur="{value}""#);
                        } else {
                            add += &format!(r#" xmlns:qb14="{P14}" qb14:dur="{value}""#);
                        }
                    } else {
                        add += &format!(r#" {name}="{value}""#);
                    }
                }
            };
            if self.after != old.after {
                set(
                    "advTm",
                    self.after
                        .map(|s| ((s.clamp(0., 86400.) * 1000.).round() as u64).to_string()),
                );
            }
            if self.on_click != old.on_click {
                set("advClick", Some(i32::from(self.on_click).to_string()));
            }
            if self.duration != old.duration {
                set("spd", Some(speed.to_string()));
                if precise || attr(n, "dur").is_some() {
                    set("dur", Some(ms.to_string()));
                }
            }
            let at = opening(n).len();
            changes.push((at..at, add));
            patch(raw(n), changes)
        };
        if tag(block, "transition") {
            let full = replace(block, true)?;
            if old.duration == self.duration || attr(block, "dur").is_some() {
                return Ok(Some(full));
            }
            let base = replace(block, false)?;
            return Ok(Some(format!(
                r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:p14="{P14}"><mc:Choice Requires="p14">{full}</mc:Choice><mc:Fallback>{base}</mc:Fallback></mc:AlternateContent>"#
            )));
        }
        for branch in block.children() {
            if let Some(n) = child(branch, "transition") {
                let r = n.range();
                edits.push((
                    r.start - start..r.end - start,
                    replace(n, tag(branch, "Choice"))?,
                ));
            }
        }
        patch(raw(block), edits).map(Some)
    }
    /// Author a standard fallback for consumers predating p14 duration or
    /// Office 2016 Morph. Preserve existing sounds and extension data.
    fn xml(&self, old: Option<Node>) -> String {
        let extras = |t: Node| {
            t.children()
                .filter(|v| tag(*v, "sndAc") || tag(*v, "extLst"))
                .map(raw)
                .collect::<String>()
        };
        let trans = old.and_then(|n| desc(n, "transition"));
        let fallback = old
            .and_then(|n| desc(n, "Fallback"))
            .and_then(|n| child(n, "transition"));
        let addition = trans.map(extras).unwrap_or_default();
        let alternative = fallback.map(extras).unwrap_or_else(|| addition.clone());
        let (ms, speed) = self.duration_ms();
        let after = self
            .after
            .map(|v| {
                format!(
                    r#" advTm="{}""#,
                    (v.clamp(0., 86400.) * 1000.).round() as u64
                )
            })
            .unwrap_or_default();
        let attrs = format!(
            r#"spd="{speed}" advClick="{}"{after}"#,
            i32::from(self.on_click)
        );
        let tag = self.tag();
        let (requires, base) = match self.kind {
            TransitionKind::Morph => ("p159", "<p:fade/>"),
            TransitionKind::Airplane => ("p15", "<p:fade/>"),
            _ => ("p14", tag.as_str()),
        };
        format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:p="{NS}" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" xmlns:p15="http://schemas.microsoft.com/office/powerpoint/2012/main" xmlns:p159="http://schemas.microsoft.com/office/powerpoint/2015/09/main" xmlns:r="{REL}"><mc:Choice Requires="{requires}"><p:transition {attrs} p14:dur="{ms}">{tag}{addition}</p:transition></mc:Choice><mc:Fallback><p:transition {attrs}>{base}{alternative}</p:transition></mc:Fallback></mc:AlternateContent>"#
        )
    }
}
impl Slide {
    pub fn transition_mut(&mut self) -> &mut Transition {
        &mut Arc::make_mut(&mut self.scene).transition
    }
    pub fn set_hidden(&mut self, hidden: bool) {
        Arc::make_mut(&mut self.scene).hidden = hidden;
    }
    pub(super) fn write_settings(&self, src: String) -> Result<String> {
        let before = self.source_scene();
        let hide_changed = before.is_some_and(|s| s.hidden) != self.scene.hidden;
        let hide_art = self.scene.suppressed_underlay.is_some();
        let art_changed = before.is_some_and(|s| s.suppressed_underlay.is_some()) != hide_art;
        let old = before.map_or_else(Transition::default, |s| s.transition.clone());
        let t = &self.scene.transition;
        if !hide_changed && !art_changed && old == *t {
            return Ok(src);
        }
        let doc = Document::parse(&src)?;
        let root = doc.root_element();
        let mut edits = vec![];
        if hide_changed || art_changed {
            let r = root.range().start;
            let mut fields = vec![];
            if hide_changed {
                fields.push(("show", (!self.scene.hidden as u8).to_string()));
            }
            if art_changed {
                fields.push(("showMasterSp", (!hide_art as u8).to_string()));
            }
            edits.push((r..r + opening(root).len(), replace_attrs(root, &fields)))
        }
        if old != *t {
            let previous = root.children().find(|n| {
                tag(*n, "transition")
                    || tag(*n, "AlternateContent")
                        && n.children().any(|v| child(v, "transition").is_some())
            });
            let at = root
                .children()
                .find(|n| {
                    tag(*n, "timing") || tag(*n, "AlternateContent") && desc(*n, "timing").is_some()
                })
                .map_or(tail(root)?, |n| n.range().start);
            let range = previous.map_or(at..at, |n| n.range());
            let retimed = previous.map(|n| t.retime(&old, n)).transpose()?.flatten();
            edits.push((range, retimed.unwrap_or_else(|| t.xml(previous))));
        }
        let result = patch(&src, edits)?;
        Document::parse(&result).context("保存切换设置失败")?;
        Ok(result)
    }
}
