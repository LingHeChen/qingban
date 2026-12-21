//! Editable OOXML builds. One outer parallel container per click, one inner
//! container per effect. Store only standard PresentationML. A group is
//! editable again on reopen only if the entire XML can be reproduced.
use super::*;
const NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildKind {
    Appear,
    Fade,
    Wipe,
    Fly,
    FadeOut,
    Disappear,
    Zoom,
    Spin,
}
impl BuildKind {
    pub fn instant(self) -> bool {
        matches!(self, Self::Appear | Self::Disappear)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildStart {
    #[default]
    Click,
    With,
    After,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub target: u32,
    pub kind: BuildKind,
    pub millis: u32,
    pub start: BuildStart,
    pub delay: u32,
}
impl Build {
    pub(super) fn normalized(
        target: u32,
        kind: BuildKind,
        millis: u32,
        start: BuildStart,
        delay: u32,
    ) -> Self {
        Self {
            target,
            kind,
            start,
            delay: delay.min(60_000),
            millis: if kind.instant() {
                0
            } else {
                millis.clamp(50, 60_000)
            },
        }
    }
    pub(super) fn append(self, anim: &mut Animation) {
        use BuildKind::*;
        if anim.steps.is_empty() {
            anim.steps.push(Step::default())
        }
        if self.start == BuildStart::Click {
            anim.steps.push(Step::default())
        }
        let step = anim.steps.last_mut().unwrap();
        let duration = self.millis as f64 / 1000.;
        let offset = step.effects.last().map_or(0., |prev| match self.start {
            BuildStart::Click => 0.,
            BuildStart::With => prev.delay,
            BuildStart::After => prev.end(),
        });
        let delay = offset + self.delay as f64 / 1000.;
        let change = match self.kind {
            Appear | Disappear => Change::Appear,
            Fade | FadeOut => Change::Fade,
            Fly => Change::Fly(Direction::Down),
            Wipe => Change::Wipe(Direction::Right),
            Zoom => Change::Transform {
                scale: [0., 0.],
                rotation: 0.,
                fade: false,
            },
            Spin => Change::Transform {
                scale: [1., 1.],
                rotation: 360.,
                fade: false,
            },
        };
        let phase = match self.kind {
            FadeOut | Disappear => Phase::Exit,
            Spin => Phase::Emphasis,
            _ => Phase::Enter,
        };
        step.duration = step.duration.max(delay + duration);
        step.effects.push(Effect {
            target: self.target,
            phase,
            change,
            paragraphs: None,
            delay,
            duration,
            reverse: false,
            repeats: 1.,
            accel: 0.,
            decel: 0.,
            reset: false,
        });
    }
    fn effect(self, first: u32, offset: u32) -> String {
        use BuildKind::*;
        let (preset, sub, filter) = match self.kind {
            Appear | Disappear => (1, 0, ""),
            Fade | FadeOut => (10, 0, "fade"),
            Fly => (2, 4, "slide(fromBottom)"),
            Wipe => (22, 2, "wipe(right)"),
            Zoom => (23, 0, ""),
            Spin => (8, 0, ""),
        };
        let (class, dir, visibility, delay) = match self.kind {
            FadeOut | Disappear => ("exit", "out", "hidden", self.millis),
            Spin => ("emph", "", "", 0),
            _ => ("entr", "in", "visible", 0),
        };
        let start = match self.start {
            BuildStart::Click => "clickEffect",
            BuildStart::With => "withEffect",
            BuildStart::After => "afterEffect",
        };
        let target = format!(r#"<p:tgtEl><p:spTgt spid="{}"/></p:tgtEl>"#, self.target);
        let ct = format!(
            r#"<p:cTn id="{}" dur="{}" fill="hold"/>"#,
            first + 4,
            self.millis
        );
        let behavior = match self.kind {
            Appear | Disappear => String::new(),
            Spin => format!(
                r#"<p:animRot by="21600000"><p:cBhvr>{ct}{target}<p:attrNameLst><p:attrName>r</p:attrName></p:attrNameLst></p:cBhvr></p:animRot>"#
            ),
            Zoom => format!(
                r#"<p:animScale><p:cBhvr>{ct}{target}</p:cBhvr><p:from x="0" y="0"/><p:to x="100000" y="100000"/></p:animScale>"#
            ),
            _ => format!(
                r#"<p:animEffect transition="{dir}" filter="{filter}"><p:cBhvr>{ct}{target}</p:cBhvr></p:animEffect>"#
            ),
        };
        let set = if self.kind == Spin {
            String::new()
        } else {
            format!(
                r#"<p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst></p:cTn>{target}<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="{visibility}"/></p:to></p:set>"#,
                first + 3
            )
        };
        let effect = format!(
            r#"<p:par><p:cTn id="{}" presetID="{preset}" presetClass="{class}" presetSubtype="{sub}" fill="hold" nodeType="{start}"><p:stCondLst><p:cond delay="{}"/></p:stCondLst><p:childTnLst>{set}{behavior}</p:childTnLst></p:cTn></p:par>"#,
            first + 2,
            self.delay
        );
        format!(
            r#"<p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="{offset}"/></p:stCondLst><p:childTnLst>{effect}</p:childTnLst></p:cTn></p:par>"#,
            first + 1
        )
    }
    fn parse(c: Node) -> Option<Self> {
        use BuildKind::*;
        let start = match attr(c, "nodeType")? {
            "withEffect" => BuildStart::With,
            "afterEffect" => BuildStart::After,
            "clickEffect" => BuildStart::Click,
            _ => return None,
        };
        let target = attr(desc(c, "spTgt")?, "spid")?.parse().ok()?;
        let kind = match (attr(c, "presetClass")?, attr(c, "presetID")?) {
            ("entr", "1") => Appear,
            ("exit", "1") => Disappear,
            ("entr", "2") => Fly,
            ("entr", "10") => Fade,
            ("exit", "10") => FadeOut,
            ("entr", "22") => Wipe,
            ("entr", "23") => Zoom,
            ("emph", "8") => Spin,
            _ => return None,
        };
        let delay = attr(child(child(c, "stCondLst")?, "cond")?, "delay")?
            .parse()
            .ok()?;
        let millis = c
            .descendants()
            .find(|n| matches!(n.tag_name().name(), "animEffect" | "animRot" | "animScale"))
            .and_then(|e| attr(desc(e, "cTn")?, "dur")?.parse().ok())
            .unwrap_or(0);
        Some(Self::normalized(target, kind, millis, start, delay))
    }
}
pub(super) fn groups(builds: &[Build]) -> impl DoubleEndedIterator<Item = &[Build]> {
    builds.chunk_by(|_, next| next.start != BuildStart::Click)
}
pub(super) fn group_xml(group: &[Build], first: u32, main: u32) -> String {
    let begin = if group[0].start == BuildStart::Click {
        String::new()
    } else {
        format!(r#"<p:cond evt="onBegin" delay="0"><p:tn val="{main}"/></p:cond>"#)
    };
    let mut children = String::new();
    let (mut previous, mut end) = (0, 0);
    for (i, b) in group.iter().enumerate() {
        let offset = match b.start {
            BuildStart::Click => 0,
            BuildStart::With => previous,
            BuildStart::After => end,
        };
        children.push_str(&b.effect(first + 4 * i as u32, offset));
        previous = offset + b.delay;
        end = previous + b.millis;
    }
    format!(
        r#"<p:par xmlns:p="{NS}"><p:cTn id="{first}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/>{begin}</p:stCondLst><p:childTnLst>{children}</p:childTnLst></p:cTn></p:par>"#
    )
}
pub(super) fn parse_group(par: Node) -> Option<Vec<Build>> {
    if !tag(par, "par") || raw(par).len() > 2_048_000 || !opening(par).contains("xmlns:p=") {
        return None;
    }
    let id = attr(child(par, "cTn")?, "id")?.parse::<u32>().ok()?;
    let mut group = vec![];
    for e in par
        .descendants()
        .filter(|e| tag(*e, "cTn") && attr(*e, "presetClass").is_some())
    {
        if group.len() >= 1000 {
            return None;
        }
        let build = Build::parse(e)?;
        if !group.is_empty() && build.start == BuildStart::Click {
            return None;
        }
        group.push(build);
    }
    id.checked_add(4 * group.len() as u32)?;
    let main = if group.first()?.start == BuildStart::Click {
        0
    } else {
        attr(par.parent()?.parent()?, "id")?.parse().ok()?
    };
    (group_xml(&group, id, main) == raw(par)).then_some(group)
}
