use super::*;
use qingban::{
    media::Player,
    office::slides::{Deck, Media, MediaKind, MediaStart},
};

mod controls;

pub(super) fn poster(ui: &Pane, r: Rect, m: &Media, has_image: bool, running: bool) {
    let p = ui.painter().with_clip_rect(r);
    if !has_image {
        p.rect_filled(r, 3, rgb(0x202b32));
    }
    let side = r.width().min(r.height());
    if side < 15. || (has_image && running) {
        return;
    }
    let radius = (side * 0.14).clamp(7., 30.).min(side / 2.);
    let caption = !has_image && r.width() > 92. && r.height() >= radius * 2. + 41.;
    let center = r.center() - vec2(0., if caption { 12. } else { 0. });
    let glyph = if m.kind == MediaKind::Audio {
        Icon::Volume
    } else {
        Icon::PlaySolid
    };
    p.circle_filled(center, radius, rgb(0x0d1419).fade(0.75));
    p.circle_stroke(center, radius - 0.6, Stroke::new(1.2, WHITE.fade(0.82)));
    on_center(&p, glyph, center, radius * 1.06, WHITE);
    if caption {
        let size = (side * 0.08).clamp(11., 16.);
        let text = truncate(&m.description(), ((r.width() - 16.) / size) as usize);
        label(
            &p,
            center + vec2(0., radius + 17.),
            Align2::CENTER_CENTER,
            text,
            font(size),
            WHITE,
        );
    }
}

struct Session {
    player: Player,
    texture: Option<PictureHandle>,
    volume: f32,
    last_volume: f32,
    reported_error: bool,
    resume_after_blackout: bool,
    requested: Option<bool>,
    looping: bool,
    seek_position: Option<f64>,
    last_preview: Option<Instant>,
    resume_after_seek: bool,
    #[cfg(all(test, feature = "media-ffmpeg", target_os = "macos"))]
    frame_time: Option<f64>,
}
impl Session {
    // A decoder may still be loading, or one poll behind the user's click.
    fn playing(&self) -> bool {
        self.requested.unwrap_or(self.player.status().playing)
    }
    fn play(&mut self, value: bool) {
        self.requested = Some(value);
        self.player.set_playing(value);
    }
    fn toggle(&mut self) {
        if self.seek_position.is_some() {
            self.resume_after_seek = !self.resume_after_seek;
            return;
        }
        self.play(!self.playing());
    }
}
#[derive(Default)]
pub(super) struct State {
    pub key: Option<(usize, usize)>,
    /// An opt-in for mouse-only presenting in this tab. Never saved to PPTX.
    pub edge_controls: bool,
    sessions: HashMap<usize, Session>,
    reveal: controls::Reveal,
    #[cfg(test)]
    pub bar: Option<Rect>,
    pub request: Option<usize>,
    presentation_page: Option<usize>,
    triggered: std::collections::HashSet<usize>,
}
impl State {
    pub fn has_session(&self, index: usize) -> bool {
        self.sessions
            .get(&index)
            .is_some_and(|s| s.player.status().error.is_none())
    }
    pub fn preview_status(&self, index: usize) -> (&'static str, Ink) {
        let Some(s) = self.sessions.get(&index) else {
            return ("未开始", SUB);
        };
        let status = s.player.status();
        if status.error.is_some() {
            ("播放失败", RED)
        } else if status.loading {
            ("加载中…", SUB)
        } else if s.playing() {
            ("正在预览", GREEN)
        } else if status.ended {
            ("播放结束", SUB)
        } else {
            ("已暂停", SUB)
        }
    }
    pub fn stop(&mut self) {
        self.sessions.clear();
        self.reveal = Default::default();
        #[cfg(test)]
        {
            self.bar = None;
        }
        self.key = None;
        self.request = None;
        // Keep consumed triggers: clicking Stop must not auto-restart next frame.
    }
    pub fn leave_page(&mut self) {
        self.stop();
        self.presentation_page = None;
        self.triggered.clear();
    }
    pub fn blackout(&mut self, black: bool) {
        self.reveal = Default::default();
        #[cfg(test)]
        {
            self.bar = None;
        }
        for s in self.sessions.values_mut() {
            if black {
                let resume = std::mem::take(&mut s.resume_after_seek);
                s.resume_after_blackout = s.playing() || resume;
                if let Some(pos) = s.seek_position.take() {
                    s.player.seek(pos);
                    s.last_preview = None;
                }
                if s.resume_after_blackout {
                    s.play(false);
                }
            } else if std::mem::take(&mut s.resume_after_blackout) {
                s.play(true);
            }
        }
    }
    pub fn start(&mut self, d: &Deck, page: usize, object: usize) -> Result<()> {
        if self.key.is_some_and(|(p, _)| p != page) {
            self.leave_page();
        }
        let media = d
            .slides
            .get(page)
            .and_then(|s| s.shapes.get(object))
            .and_then(|s| s.media.clone())
            .context("媒体对象不存在")?;
        ensure!(
            self.sessions.contains_key(&object) || self.sessions.len() < 4,
            "同页最多同时播放 4 个媒体，请先停止其他媒体"
        );
        let player = Player::open(d.clone(), media.clone())?;
        self.sessions.insert(
            object,
            Session {
                player,
                texture: None,
                volume: 1.,
                last_volume: 1.,
                reported_error: false,
                resume_after_blackout: false,
                requested: Some(true),
                looping: media.playback.looping,
                seek_position: None,
                last_preview: None,
                resume_after_seek: false,
                #[cfg(all(test, feature = "media-ffmpeg", target_os = "macos"))]
                frame_time: None,
            },
        );
        self.key = Some((page, object));
        if self.presentation_page == Some(page) {
            self.triggered.insert(object);
        }
        Ok(())
    }
    pub fn activate(&mut self, d: &Deck, page: usize, object: usize) -> Result<()> {
        if self.key.is_some_and(|(p, _)| p == page)
            && let Some(session) = self.sessions.get_mut(&object)
            && session.player.status().error.is_none()
        {
            self.key = Some((page, object));
            session.toggle();
            Ok(())
        } else {
            self.start(d, page, object)
        }
    }
    /// Triggers are consumed once per page entry, including failed/unsupported playback.
    pub fn enter_page(&mut self, d: &Deck, page: usize) -> Vec<String> {
        if self.presentation_page == Some(page) {
            return vec![];
        }
        self.leave_page();
        self.presentation_page = Some(page);
        let mut errors = vec![];
        for (i, object) in d.slides[page].shapes.iter().enumerate() {
            if object
                .media
                .as_ref()
                .is_some_and(|m| m.playback.start == MediaStart::Automatic)
            {
                self.triggered.insert(i);
                if let Err(e) = self.start(d, page, i) {
                    errors.push(e.to_string());
                }
            }
        }
        errors
    }
    pub fn page_click(&mut self, d: &Deck, page: usize) -> (bool, Option<String>) {
        let next = d.slides[page]
            .shapes
            .iter()
            .enumerate()
            .find(|(i, o)| {
                !self.triggered.contains(i)
                    && o.media
                        .as_ref()
                        .is_some_and(|m| m.playback.start == MediaStart::OnPageClick)
            })
            .map(|(i, _)| i);
        if let Some(i) = next {
            self.triggered.insert(i);
            (true, self.start(d, page, i).err().map(|e| e.to_string()))
        } else {
            (false, None)
        }
    }
    pub fn poll(&mut self, ctx: &CanvasContext) {
        let mut active = false;
        for session in self.sessions.values_mut() {
            if let Some(frame) = session.player.poll() {
                #[cfg(all(test, feature = "media-ffmpeg", target_os = "macos"))]
                {
                    session.frame_time = Some(frame.pts);
                }
                session.texture = Some(PictureHandle::from_rgba(frame.size, frame.rgba));
            }
            let status = session.player.status();
            if status.error.is_some()
                || status.ended
                || (!status.loading && session.requested == Some(status.playing))
            {
                session.requested = None;
            }
            active |= status.loading || status.playing || session.requested.is_some();
            #[cfg(all(feature = "media-ffmpeg", target_os = "macos"))]
            {
                active |= status.seeking;
            }
        }
        if active {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
    pub fn error(&mut self) -> Option<String> {
        for session in self.sessions.values_mut() {
            if !session.reported_error
                && let Some(reason) = &session.player.status().error
            {
                session.reported_error = true;
                return Some(reason.clone());
            }
        }
        None
    }
    pub fn paint(&self, ui: &Pane, rect: Rect, key: (usize, usize)) -> bool {
        if self.key.is_none_or(|(page, _)| page != key.0) {
            return false;
        }
        if let Some(t) = self.sessions.get(&key.1).and_then(|s| s.texture.as_ref()) {
            let size = t.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            ui.painter().rect_filled(rect, 0, Ink::BLACK);
            ui.painter()
                .image(t, Rect::from_center_size(rect.center(), size * scale));
            true
        } else {
            false
        }
    }
    pub fn update_looping(&mut self, object: usize, looping: bool) {
        if let Some(session) = self.sessions.get_mut(&object) {
            session.looping = looping;
            session.player.set_looping(looping);
        }
    }
    #[cfg(all(test, feature = "media-ffmpeg", target_os = "macos"))]
    pub fn frame_time(&self) -> Option<f64> {
        self.sessions.get(&self.key?.1)?.frame_time
    }
    #[cfg(all(test, feature = "media-ffmpeg", target_os = "macos"))]
    pub fn test_snapshot(&self) -> Vec<(usize, qingban::media::Status, bool)> {
        self.sessions
            .iter()
            .map(|(&i, s)| (i, s.player.status().clone(), s.texture.is_some()))
            .collect()
    }
    #[cfg(all(test, feature = "media-ffmpeg", target_os = "macos"))]
    pub fn test_mute(&mut self) {
        for session in self.sessions.values_mut() {
            session.volume = 0.;
            session.player.set_volume(0.);
        }
    }
}
