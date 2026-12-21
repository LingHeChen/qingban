//! Sample the same absolute clock for drawing and hit testing. No state is
//! stored on shapes and a dropped frame cannot advance the click sequence.
use super::*;
use qingban::office::slides::{Animation, Change, Direction, Effect, Phase, Step, blend};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Clock {
    pub step: usize,
    pub start: f64,
}
impl Clock {
    pub fn new(now: f64) -> Self {
        Self {
            step: 0,
            start: now,
        }
    }
    pub fn elapsed(self, now: f64) -> f64 {
        (now - self.start).max(0.)
    }
    pub fn advance(&mut self, steps: &[Step], now: f64) -> bool {
        let Some(step) = steps.get(self.step) else {
            return false;
        };
        // A click during a build completes this group. Never consume the next
        // click or navigate away before the result can be seen.
        if self.elapsed(now) + 0.001 < step.duration {
            self.start = now - step.duration - 0.001;
            true
        } else if self.step + 1 < steps.len() {
            self.step += 1;
            self.start = now;
            true
        } else {
            false
        }
    }
    pub fn back(&mut self, steps: &[Step], now: f64) -> bool {
        if self.step == 0 {
            return false;
        }
        self.step -= 1;
        self.start = now - steps[self.step].duration - 0.001;
        true
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Reveal {
    Wipe(Direction, f32),
    Split(bool, bool, f32),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct State {
    pub alpha: f32,
    pub scale: Delta,
    pub shift: Delta,
    pub rotation: f32,
    pub enter: Option<(Direction, f32)>,
    pub reveal: Option<Reveal>,
    pub color: Option<(u32, bool, Option<[f32; 3]>, f32)>,
    visibility_set: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            alpha: 1.,
            scale: Delta::splat(1.),
            shift: Delta::ZERO,
            rotation: 0.,
            enter: None,
            reveal: None,
            color: None,
            visibility_set: false,
        }
    }
}
pub(super) fn wipe(r: Rect, dir: Direction, t: f32) -> Rect {
    let mut area = r;
    match dir {
        Direction::Left => area.min.x = r.right() - t * r.width(),
        Direction::Right => area.max.x = r.left() + t * r.width(),
        Direction::Up => area.min.y = r.bottom() - t * r.height(),
        _ => area.max.y = r.top() + t * r.height(),
    }
    area
}
pub(super) fn split(r: Rect, vertical: bool, inward: bool, t: f32) -> Vec<Rect> {
    let extent = if vertical {
        vec2(r.width(), 0.)
    } else {
        vec2(0., r.height())
    };
    if inward {
        let a = extent * ((1. - t) * 0.5);
        let gap = r.size() * 0.5 - extent * 0.5;
        vec![
            Rect::from_min_max(r.min, r.center() + gap - a),
            Rect::from_min_max(r.center() - gap + a, r.max),
        ]
    } else {
        vec![r.expand2(extent * ((t - 1.) * 0.5))]
    }
}
fn position(path: &[[f32; 2]], t: f32) -> Delta {
    let length = |pair: &[[f32; 2]]| (pair[0][0] - pair[1][0]).hypot(pair[0][1] - pair[1][1]);
    let mut left = path.windows(2).map(length).sum::<f32>() * t;
    for pair in path.windows(2) {
        let len = length(pair);
        if len >= left {
            let u = left / len.max(1e-8);
            return vec2(
                pair[0][0] * (1. - u) + pair[1][0] * u,
                pair[0][1] * (1. - u) + pair[1][1] * u,
            );
        }
        left -= len;
    }
    path.last().map_or(Delta::ZERO, |p| vec2(p[0], p[1]))
}
impl State {
    pub fn bounds(&self, base: Rect, page: Rect) -> Rect {
        let mut r = Rect::from_center_size(
            base.center() + self.shift * page.size(),
            base.size() * self.scale,
        );
        if let Some((dir, amount)) = self.enter {
            let [x, y] = dir.vector();
            let axis = |v: f32, a: f32, b: f32| {
                if v < 0. {
                    a
                } else if v > 0. {
                    b
                } else {
                    0.
                }
            };
            r = r.translate(
                vec2(
                    axis(x, page.left() - r.right(), page.right() - r.left()),
                    axis(y, page.top() - r.bottom(), page.bottom() - r.top()),
                ) * amount,
            );
        }
        r
    }
    pub fn mask(self, r: Rect) -> Option<Vec<Rect>> {
        match self.reveal? {
            Reveal::Wipe(d, t) => Some(vec![wipe(r, d, t)]),
            Reveal::Split(v, i, t) => Some(split(r, v, i, t)),
        }
    }
    pub fn unclipped(self, r: Rect, p: Location) -> bool {
        self.alpha > 0.001
            && self
                .mask(r)
                .is_none_or(|areas| areas.iter().any(|a| a.contains(p)))
    }
    pub fn tint(self, c: u32, text: bool) -> u32 {
        if let Some((color, ty, by, t)) = self.color
            && ty == text
        {
            let dest = by.map_or(color, |d| {
                let channel = |shift: u32, i: usize| {
                    (((c >> shift) & 255) as f32 + d[i] * 255.)
                        .round()
                        .clamp(0., 255.) as u32
                };
                (channel(16, 0) << 16) | (channel(8, 1) << 8) | channel(0, 2)
            });
            return blend(c, dest, t);
        }
        c
    }
    fn apply(&mut self, e: &Effect, elapsed: Option<f64>) {
        let entering = e.phase == Phase::Enter;
        let exiting = e.phase == Phase::Exit;
        if (entering || exiting) && !self.visibility_set {
            self.visibility_set = true;
            if entering {
                self.alpha = 0.;
            }
        }
        let Some(elapsed) = elapsed.filter(|&v| v >= e.delay) else {
            return;
        };
        if elapsed >= e.end() && e.reset {
            return;
        }
        let progress = e.progress(elapsed);
        let p = if exiting { 1. - progress } else { progress };
        if entering || exiting {
            self.reveal = None;
            self.enter = None;
            self.alpha = if p <= 0. { 0. } else { 1. };
            if p <= 0. || p >= 1. {
                return;
            }
        }
        let amount = if entering || exiting { 1. - p } else { p };
        let resize = |v: [f32; 2]| {
            (Delta::splat(1.) + (vec2(v[0], v[1]) - Delta::splat(1.)) * amount)
                .max(Delta::splat(0.001))
        };
        match &e.change {
            Change::Appear => {}
            Change::Fade => self.alpha *= p,
            Change::Fly(d) => self.enter = Some((*d, amount)),
            Change::Wipe(d) => self.reveal = Some(Reveal::Wipe(*d, p)),
            Change::Split(v, i) => self.reveal = Some(Reveal::Split(*v, *i, p)),
            Change::Zoom(s) => self.scale = self.scale * resize(*s),
            Change::Keyframes(tracks) => {
                let sample = tracks.sample(progress);
                self.scale =
                    self.scale * vec2(sample.scale[0], sample.scale[1]).max(Delta::splat(0.001));
                self.rotation += sample.rotation;
                self.shift += vec2(sample.shift[0], sample.shift[1]);
                self.alpha *= sample.opacity;
            }
            Change::Transform {
                scale,
                rotation,
                fade,
            } => {
                self.scale = self.scale * resize(*scale);
                self.rotation += amount * rotation;
                if *fade {
                    self.alpha *= p;
                }
            }
            Change::Motion(path) => self.shift += position(path, p),
            Change::Color {
                value,
                text,
                relative,
            } => self.color = Some((*value, *text, *relative, p)),
        }
    }
}
#[derive(Clone, Default)]
pub(super) struct Sample {
    objects: HashMap<u32, State>,
    paragraphs: HashMap<(u32, usize), State>,
    pub active: bool,
    pub next: Option<f64>,
}
impl Sample {
    pub fn at(anim: &Animation, clock: Clock, extra: &HashMap<u32, Clock>, now: f64) -> Self {
        let mut sample = Self::default();
        sample.apply(&anim.steps, clock, now);
        let mut tracks = anim.triggers.iter().collect::<Vec<_>>();
        tracks.sort_unstable_by(|(a, _), (b, _)| {
            // Unplayed triggers establish the initial visibility. A later
            // click on a different trigger must be able to override it.
            let start = |id: &u32| extra.get(id).map_or(f64::NEG_INFINITY, |clock| clock.start);
            start(a).total_cmp(&start(b)).then_with(|| a.cmp(b))
        });
        for (id, track) in tracks {
            sample.apply(
                track,
                extra.get(id).copied().unwrap_or_else(|| Clock::new(now)),
                now,
            );
        }
        sample
    }
    fn apply(&mut self, steps: &[Step], clock: Clock, now: f64) {
        for (index, step) in steps.iter().enumerate() {
            let elapsed = match index.cmp(&clock.step) {
                std::cmp::Ordering::Less => Some(f64::INFINITY),
                std::cmp::Ordering::Equal => Some(clock.elapsed(now)),
                std::cmp::Ordering::Greater => None,
            };
            for e in &step.effects {
                if let Some(t) = elapsed {
                    if t < e.delay {
                        let delta = e.delay - t;
                        self.next = Some(self.next.map_or(delta, |x| x.min(delta)));
                    } else if t < e.end() {
                        self.active = true;
                    }
                }
                if let Some(range) = e.paragraphs.clone() {
                    for p in range.take(2048) {
                        self.paragraphs
                            .entry((e.target, p))
                            .or_default()
                            .apply(e, elapsed);
                    }
                } else {
                    self.objects.entry(e.target).or_default().apply(e, elapsed);
                }
            }
        }
    }
    pub fn object(&self, id: u32) -> State {
        self.objects.get(&id).copied().unwrap_or_default()
    }
    pub fn has_paragraph_build(&self, id: u32) -> bool {
        self.paragraphs.keys().any(|(shape, _)| *shape == id)
    }
    pub fn paragraph(&self, id: u32, p: usize) -> State {
        self.paragraphs.get(&(id, p)).copied().unwrap_or_default()
    }
}
