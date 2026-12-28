//! Read-only presenter projection. Never clone the deck, the undo stack or any
//! player. A separate cache keeps thumbnails out of the audience image atlas.
use super::*;
use animation::{Clock, Sample};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PreviewTarget {
    Page(usize),
    Build(usize),
    End,
}
impl SpeakerPage<'_> {
    pub(crate) fn preview_rect(&self, slot: Rect) -> Rect {
        let d = self.deck;
        let scale = (slot.width() / d.width).min(slot.height() / d.height);
        Rect::from_center_size(slot.center(), vec2(d.width, d.height) * scale)
    }
    pub fn preview(&self, next_build: bool) -> PreviewTarget {
        if next_build && self.step < self.clicks {
            PreviewTarget::Build(self.step + 1)
        } else {
            self.next.map_or(PreviewTarget::End, PreviewTarget::Page)
        }
    }
    pub fn countdown(&self, raw: f64) -> Option<u64> {
        if !self.automatic || self.step < self.clicks || self.transitioning {
            return None;
        }
        let t = &self.deck.slides.get(self.show.physical(self.index)?)?.scene;
        let elapsed = self.show.clock.elapsed(self.show.time(raw));
        let wait = t.transition.after? + t.animation.duration(self.step) - elapsed;
        Some(wait.ceil().max(0.) as u64)
    }
}

pub(crate) struct SpeakerPage<'a> {
    pub index: usize,
    pub total: usize,
    pub next: Option<usize>,
    pub step: usize,
    pub clicks: usize,
    pub black: bool,
    pub notes: &'a str,
    pub began: f64,
    pub automatic: bool,
    pub transitioning: bool,
    deck: &'a Deck,
    show: &'a Presentation,
}

pub(crate) struct SlidePreviews {
    view: View,
    ctx: CanvasContext,
}
impl SlidePreviews {
    pub(crate) fn new(ctx: CanvasContext) -> Self {
        Self {
            ctx,
            view: View::new(Kind::Slides),
        }
    }
    pub(crate) fn render(
        &mut self,
        s: &SpeakerPage,
        size: Delta,
        scale: f32,
        slots: [Rect; 2],
        preview: PreviewTarget,
    ) -> Vec<Draw> {
        let raw = FrameInput {
            screen_rect: Some(Rect::from_min_size(Location::ZERO, size)),
            scale,
            ..Default::default()
        };
        let d = s.deck;
        self.ctx
            .run(raw, |ctx| {
                let mut ui = Pane::root(ctx);
                for (target, r) in [PreviewTarget::Build(s.step), preview]
                    .into_iter()
                    .zip(slots)
                {
                    let slot = match target {
                        PreviewTarget::End => continue,
                        PreviewTarget::Build(_) => s.index,
                        PreviewTarget::Page(n) if n < s.total => n,
                        _ => continue,
                    };
                    let Some(index) = s.show.physical(slot).filter(|i| *i < d.slides.len()) else {
                        continue;
                    };
                    let page = s.preview_rect(r);
                    let slide = &d.slides[index];
                    // Show the result of the selected step and the full next page.
                    // No movie decoder is started for either preview.
                    let sample = match target {
                        PreviewTarget::Build(step) => Some(Sample::at(
                            &slide.scene.animation,
                            Clock { step, start: 0. },
                            &s.show.triggers,
                            f64::INFINITY,
                        )),
                        _ => None,
                    };
                    paint::slide(
                        &mut ui,
                        page,
                        d.width,
                        slide,
                        &mut self.view,
                        false,
                        sample.as_ref(),
                    );
                    if matches!(target,PreviewTarget::Build(step) if step==s.step) {
                        s.show.pen.paint(ui.painter(), index, page);
                    }
                }
            })
            .shapes
    }
}
impl App {
    /// Only the left preview is interactive. The key rejects a late drag from
    /// a previous page/build without invalidating either cached thumbnail.
    pub(crate) fn speaker_point(
        &mut self,
        key: (usize, usize, u64),
        pos: Location,
        area: Rect,
        raw: f64,
    ) -> bool {
        if self.speaker_key() != Some(key) || !area.is_positive() || !area.contains(pos) {
            return false;
        }
        let Some(show) = self
            .current
            .and_then(|i| self.tabs[i].view.presentation.as_mut())
        else {
            return false;
        };
        if show.black
            || show.in_overview()
            || show.outgoing.is_some()
            || show.private_target.is_some()
        {
            return false;
        }
        show.laser = Some(show::Laser {
            point: (pos - area.min) / area.size(),
            moved: raw,
            opacity: 1.,
        });
        true
    }
    pub(crate) fn speaker_marker(&self) -> Option<(Delta, f32)> {
        let show = self.tabs.get(self.current?)?.view.presentation.as_ref()?;
        let marker = show.laser?;
        show.speaker.then_some((marker.point, marker.opacity))
    }
    pub(crate) fn clear_speaker_pointer(&mut self) {
        if let Some(i) = self.current
            && let Some(show) = &mut self.tabs[i].view.presentation
        {
            show.laser = None;
        }
    }
    pub(crate) fn speaker_jump(&mut self, index: usize) {
        if self.speaker_page().is_some_and(|s| index < s.total)
            && let Some(i) = self.current
            && let Some(p) = &mut self.tabs[i].view.presentation
        {
            p.private_target = Some(index)
        }
    }
    pub(crate) fn speaker_key(&self) -> Option<(usize, usize, u64)> {
        let t = self.tabs.get(self.current?)?;
        let p = t.view.presentation.as_ref()?;
        p.speaker
            .then_some((t.id, p.position(t.view.index), p.revision))
    }
    pub(crate) fn dismiss_speaker(&mut self) {
        if let Some(i) = self.current
            && let Some(p) = &mut self.tabs[i].view.presentation
        {
            p.speaker = false;
            p.laser = None;
        }
    }
    pub(crate) fn speaker_page(&self) -> Option<SpeakerPage<'_>> {
        let tab = self.tabs.get(self.current?)?;
        let show = tab.view.presentation.as_ref().filter(|p| p.speaker)?;
        let Body::Slides(deck) = &tab.body else {
            return None;
        };
        let index = tab.view.index;
        let slide = deck.slides.get(index)?;
        Some(SpeakerPage {
            index: show.position(index),
            total: show.count(deck),
            next: show.neighbor(deck, index, true),
            step: show.clock.step,
            clicks: slide.scene.animation.clicks(),
            black: show.black,
            notes: slide.notes(),
            began: show.began,
            automatic: !tab.view.manual_slides
                && !show.in_overview()
                && !show.pen.active
                && slide.scene.transition.after.is_some(),
            transitioning: show.outgoing.is_some(),
            deck,
            show,
        })
    }
}
