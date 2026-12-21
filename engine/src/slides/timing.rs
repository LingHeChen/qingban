//! Decode PresentationML timing without evaluating formulas, following links,
//! or changing the source timing tree. Times delivered to the player are seconds.
use super::{
    theme::{Theme, flag},
    *,
};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TransitionKind {
    #[default]
    Cut,
    Fade,
    Push,
    Wipe,
    Cover,
    Pull,
    Split,
    Blinds,
    Strips,
    Bars,
    Dissolve,
    Wheel,
    Comb,
    Zoom,
    Diamond,
    Circle,
    Plus,
    Box,
    Checker,
    Airplane,
    Newsflash,
    Morph,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Left,
    Right,
    Up,
    Down,
    UpLeft,
    UpRight,
    DownLeft,
    DownRight,
}
impl Direction {
    pub fn vector(self) -> [f32; 2] {
        use Direction::*;
        match self {
            Left => [-1., 0.],
            Right => [1., 0.],
            Up => [0., -1.],
            Down => [0., 1.],
            UpLeft => [-1., -1.],
            UpRight => [1., -1.],
            DownLeft => [-1., 1.],
            DownRight => [1., 1.],
        }
    }
    pub(super) fn parse(s: &str) -> Self {
        match s {
            "u" | "up" | "fromTop" => Self::Up,
            "d" | "down" | "fromBottom" => Self::Down,
            "r" | "right" | "fromRight" => Self::Right,
            "lu" | "ul" | "fromTopLeft" => Self::UpLeft,
            "rd" | "dr" | "fromBottomRight" => Self::DownRight,
            "ld" | "dl" | "fromBottomLeft" => Self::DownLeft,
            "ru" | "ur" | "fromTopRight" => Self::UpRight,
            _ => Self::Left,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub kind: TransitionKind,
    pub direction: Direction,
    pub duration: f64,
    pub vertical: bool,
    pub inward: bool,
    pub spokes: u8,
    pub black: bool,
    pub on_click: bool,
    pub after: Option<f64>,
    pub substitute: Option<String>,
}
impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Cut,
            duration: 0.,
            direction: Direction::Left,
            vertical: false,
            inward: false,
            spokes: 1,
            black: false,
            on_click: true,
            after: None,
            substitute: None,
        }
    }
}
fn seconds(n: Node, key: &str) -> Option<f64> {
    Some((number(n, key)? as f64 / 1000.).clamp(0., 86400.))
}
fn decode(n: Node) -> Transition {
    use TransitionKind::*;
    let mut t = Transition {
        after: seconds(n, "advTm"),
        on_click: flag(n, "advClick").unwrap_or(true),
        ..Default::default()
    };
    let Some(v) = n
        .children()
        .find(|c| c.is_element() && !matches!(c.tag_name().name(), "sndAc" | "extLst"))
    else {
        return t;
    };
    t.kind = match v.tag_name().name() {
        "cut" => Cut,
        "fade" => Fade,
        "push" => Push,
        "wipe" => Wipe,
        "cover" => Cover,
        "pull" => Pull,
        "split" => Split,
        "blinds" => Blinds,
        "strips" => Strips,
        "randomBar" => Bars,
        "dissolve" => Dissolve,
        "wheel" => Wheel,
        "comb" => Comb,
        "zoom" => Zoom,
        "diamond" => Diamond,
        "circle" => Circle,
        "plus" => Plus,
        "box" => Box,
        "checker" => Checker,
        "prstTrans" if attr(v, "prst") == Some("airplane") => Airplane,
        "newsflash" => Newsflash,
        "morph" => Morph,
        other => {
            t.substitute = Some(attr(v, "prst").unwrap_or(other).to_string());
            Fade
        }
    };
    let dir = attr(v, "dir").unwrap_or("l");
    t.direction = Direction::parse(dir);
    t.vertical = dir == "vert" || attr(v, "orient") == Some("vert");
    t.inward = dir == "in";
    t.spokes = attr(v, "spokes")
        .and_then(|x| x.parse::<u8>().ok())
        .unwrap_or(1)
        .clamp(1, 16);
    t.black = flag(v, "thruBlk") == Some(true);
    if t.kind != Cut || t.black {
        t.duration = seconds(n, "dur")
            .unwrap_or_else(|| match attr(n, "spd") {
                Some("slow") => 1.,
                Some("med") => 0.75,
                _ => 0.5,
            })
            .min(60.);
    }
    t
}
pub(super) fn transition(chain: &[Node]) -> Transition {
    for &n in chain.iter().rev() {
        if let Some(t) = child(n, "transition") {
            return decode(t);
        }
        for alt in n.children().filter(|x| tag(*x, "AlternateContent")) {
            let mut best = None;
            for item in alt.children().filter_map(|c| child(c, "transition")) {
                let mut t = decode(item);
                if t.substitute.is_none() {
                    if let Some(old) = best {
                        let old: Transition = old;
                        t.substitute = old.substitute;
                        if attr(item, "dur").is_none() && t.kind != TransitionKind::Cut {
                            t.duration = old.duration;
                        }
                        t.after = t.after.or(old.after);
                        if attr(item, "advClick").is_none() {
                            t.on_click = old.on_click;
                        }
                    }
                    return t;
                }
                best.get_or_insert(t);
            }
            if let Some(t) = best {
                return t;
            }
        }
    }
    Transition::default()
}

#[derive(Default, Clone)]
pub struct Animation {
    /// Automatic group, then a group per click in source order.
    pub steps: Vec<Step>,
    /// Click sequences with an explicit trigger shape run independently.
    pub triggers: HashMap<u32, Vec<Step>>,
}
#[derive(Default, Clone, Debug)]
pub struct Step {
    pub effects: Vec<Effect>,
    pub duration: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Enter,
    Exit,
    Emphasis,
    Motion,
}
#[derive(Clone, Debug)]
pub enum Change {
    Appear,
    Fade,
    Fly(Direction),
    Wipe(Direction),
    Split(bool, bool),
    Zoom([f32; 2]),
    Keyframes(Keyframes),
    Transform {
        scale: [f32; 2],
        rotation: f32,
        fade: bool,
    },
    Motion(Vec<[f32; 2]>),
    Color {
        value: u32,
        text: bool,
        relative: Option<[f32; 3]>,
    },
}
#[derive(Clone, Debug)]
pub struct Effect {
    pub target: u32,
    pub paragraphs: Option<Range<usize>>,
    pub phase: Phase,
    pub change: Change,
    pub delay: f64,
    pub duration: f64,
    pub reverse: bool,
    pub repeats: f32,
    pub accel: f32,
    pub decel: f32,
    pub reset: bool,
}
impl Effect {
    pub fn end(&self) -> f64 {
        self.delay + self.duration * self.repeats as f64 * if self.reverse { 2. } else { 1. }
    }
    /// Evaluate acceleration, reversal and repetitions without frame counting.
    pub fn progress(&self, elapsed: f64) -> f32 {
        if elapsed < self.delay {
            return 0.;
        }
        if self.duration <= 0. {
            return 1.;
        }
        let loops = if self.reverse { 2. } else { 1. };
        let raw = if elapsed >= self.end() {
            self.repeats
        } else {
            ((elapsed - self.delay) / self.duration / loops) as f32
        };
        let x = if elapsed >= self.end() && raw.fract() == 0. {
            1.
        } else {
            raw.fract()
        };
        let p = if self.reverse {
            1. - (2. * x - 1.).abs()
        } else {
            x
        };
        keyframes::eased(p, self.accel, self.decel)
    }
}
impl Animation {
    pub fn clicks(&self) -> usize {
        self.steps.len().saturating_sub(1)
    }
    pub fn duration(&self, step: usize) -> f64 {
        self.steps.get(step).map_or(0., |s| s.duration)
    }
    // Deleting objects must not leave empty click steps or resurrect a stale ID.
    pub(super) fn retain_targets(&mut self, objects: &[Shape], ids: &mut HashSet<u32>) {
        fn collect(shapes: &[Shape], ids: &mut HashSet<u32>) {
            for s in shapes.iter().filter(|s| !s.design.hidden) {
                if s.shape_id() != 0 {
                    ids.insert(s.shape_id());
                }
                if let Some(g) = &s.design.group {
                    collect(&g.objects, ids);
                }
            }
        }
        collect(objects, ids);
        let trim = |steps: &mut Vec<Step>| {
            let mut first = true;
            steps.retain_mut(|s| {
                s.effects.retain(|fx| ids.contains(&fx.target));
                s.duration = s.effects.iter().map(Effect::end).fold(0f64, f64::max);
                std::mem::take(&mut first) || !s.effects.is_empty()
            });
        };
        trim(&mut self.steps);
        self.triggers.retain(|id, track| {
            trim(track);
            ids.contains(id) && track.len() > 1
        });
    }
}
fn conditions<'a>(n: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    child(n, "stCondLst")
        .into_iter()
        .flat_map(|c| c.children())
        .filter(|n| tag(*n, "cond"))
}
pub(super) fn animation(page: Node, t: &Theme, unsupported: &mut Vec<String>) -> Animation {
    let mut result = Animation::default();
    let Some(timing) = child(page, "timing").or_else(|| {
        page.children()
            .filter(|c| tag(*c, "AlternateContent"))
            .find_map(|n| desc(n, "timing"))
    }) else {
        return result;
    };
    let mut prior = HashMap::new();
    for n in timing.descendants().filter(|c| {
        tag(*c, "cTn")
            && (attr(*c, "presetClass").is_some()
                || matches!(
                    attr(*c, "nodeType"),
                    Some("clickEffect" | "withEffect" | "afterEffect")
                ))
    }) {
        if matches!(attr(n, "presetClass"), Some("mediacall" | "verb")) {
            continue;
        }
        if !n.descendants().any(|v| tag(v, "cBhvr")) {
            continue;
        }
        sequence(&mut result, n, t, &mut prior, unsupported);
    }
    // Some producers omit preset metadata and put behaviours directly in a par.
    for n in timing.descendants().filter(|c| {
        matches!(
            c.tag_name().name(),
            "animEffect" | "animMotion" | "animScale" | "animRot" | "animClr" | "set"
        )
    }) {
        if n.ancestors().any(|v| {
            tag(v, "cTn")
                && (attr(v, "presetClass").is_some()
                    || matches!(
                        attr(v, "nodeType"),
                        Some("clickEffect" | "withEffect" | "afterEffect")
                    ))
        }) {
            continue;
        }
        sequence(&mut result, n, t, &mut prior, unsupported);
    }
    result
}
fn sequence(
    result: &mut Animation,
    n: Node,
    t: &Theme,
    prior: &mut HashMap<Option<u32>, usize>,
    unsupported: &mut Vec<String>,
) {
    let mut trigger = None;
    let mut key = None;
    let mut explicit = None;
    let mut delay = 0.;
    let mut local = 0.;
    for parent in n.ancestors().filter(|p| tag(*p, "cTn")) {
        if attr(parent, "nodeType") == Some("tmRoot") {
            break;
        }
        let begin = conditions(parent).any(|v| attr(v, "evt") == Some("onBegin"));
        let mut click = false;
        for c in conditions(parent) {
            if !begin
                && (attr(c, "delay") == Some("indefinite")
                    || matches!(attr(c, "evt"), Some("onClick" | "onNext")))
            {
                click = true;
                if let Some(id) = desc(c, "spTgt").and_then(|e| attr(e, "spid")?.parse().ok()) {
                    trigger = Some(id)
                }
            }
        }
        if click && key.is_none() {
            key = Some(parent.range().start);
        }
        if let Some(v) = conditions(parent).find_map(|c| seconds(c, "delay")) {
            if n == parent {
                local = v
            } else if !click && !begin {
                explicit = Some(v);
                delay += v;
            }
        }
    }
    let mode = attr(n, "nodeType");
    let Some(mut effect) = super::effects::decode(n, t, unsupported) else {
        return;
    };
    let track = if let Some(id) = trigger {
        result.triggers.entry(id).or_default()
    } else {
        &mut result.steps
    };
    if track.is_empty() {
        track.push(Step::default());
    }
    if let Some(k) = key {
        let fresh = prior.insert(trigger, k) != Some(k);
        if fresh || mode == Some("clickEffect") && trigger.is_some() {
            track.push(Step::default());
        }
    } else if mode == Some("clickEffect") {
        track.push(Step::default());
    }
    let step = track.last_mut().unwrap();
    if let Some(prev) = step.effects.last() {
        if mode == Some("afterEffect") && explicit.is_none_or(|v| v == 0.) {
            delay = prev.end()
        } else if mode == Some("withEffect") && explicit.is_none() {
            delay = prev.delay
        }
    }
    effect.delay += (local + delay).min(86400.);
    step.duration = step.duration.max(effect.end());
    step.effects.push(effect);
}
