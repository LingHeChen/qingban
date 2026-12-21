//! The slide owns the entire screen until the user asks for transport controls.
//! Rendering nothing while hidden is important: invisible hit targets would
//! consume clicks meant for the slide or a video.
use super::*;

const IDLE: f64 = 1.8;

#[derive(Default)]
pub(super) struct Reveal {
    until: Option<f64>,
    dragging: bool,
    hovered: bool,
}
impl Reveal {
    fn visible(&mut self, ui: &Pane, bar: Rect, edge: f32, edge_controls: bool) -> bool {
        let (now, position, moved, pressed, released, toggle) = ui.input(|i| {
            (
                i.time.unwrap_or_default(),
                i.pointer.interact_pos(),
                i.events.iter().any(|e| matches!(e, Event::PointerMoved(_))),
                i.pointer.primary_down(),
                i.pointer.any_released(),
                i.modifiers == Modifiers::NONE && i.key_pressed(Key::C),
            )
        });
        // In mouse mode only the bottom 22 px can summon the bar. In both
        // modes the whole path from the edge to a visible button is usable.
        let near = position.is_some_and(|pt| {
            pt.x >= bar.left() - 8.
                && pt.x <= bar.right() + 8.
                && pt.y >= bar.top() - 6.
                && pt.y <= edge
        });
        if !self.dragging && self.until.is_some_and(|until| now >= until) {
            *self = Self::default();
        }
        if self.dragging || (pressed && near && self.until.is_some()) {
            self.dragging = pressed;
            self.until = Some(now + IDLE);
        } else if toggle && ui.is_enabled() {
            self.hovered = near;
            self.until = if self.until.is_some() {
                None
            } else {
                Some(now + IDLE)
            };
        } else if moved || released {
            let edge_motion =
                edge_controls && moved && !pressed && position.is_some_and(|pt| pt.y >= edge - 22.);
            if near && (edge_motion || self.until.is_some()) {
                self.hovered = true;
                self.until = Some(now + IDLE);
            } else if !near && (self.hovered || released) {
                *self = Self::default();
            }
        } else if position.is_none() && ui.input(|i| i.events.contains(&Event::PointerGone)) {
            *self = Self::default();
        }
        if let Some(until) = self.until {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64((until - now).max(0.)));
        }
        self.until.is_some()
    }
}

fn clock(seconds: f64) -> String {
    let t = seconds.max(0.) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{:02}:{:02}", t / 60, t % 60)
    }
}
fn scrub_time(seconds: f64) -> String {
    let t = (seconds.max(0.) * 10.).floor();
    format!("{}.{:01}", clock(t / 10.), (t % 10.) as u8)
}

struct Bar {
    area: Rect,
    floating: bool,
    accent: Ink,
    foreground: Ink,
    track: Ink,
}
impl Bar {
    fn new(area: Rect, floating: bool) -> Self {
        let width = (area.width() - 20.).clamp(1., if floating { 668. } else { 840. });
        let y = area.bottom() - if floating { 42. } else { 26. };
        Self {
            area: Rect::from_center_size(pos2(area.center().x, y), vec2(width, 50.)),
            floating,
            accent: if floating { rgb(0x79ead1) } else { GREEN },
            foreground: if floating { WHITE } else { TEXT },
            track: if floating {
                Ink::from_white_alpha(68)
            } else {
                rgb(0xdce4e5)
            },
        }
    }
    fn center(&self, x: f32) -> Location {
        pos2(x, self.area.center().y)
    }
    fn tool(&self, ui: &mut Pane, x: f32, id: Icon, tip: &str, active: bool) -> bool {
        let c = self.center(x);
        let rect = Rect::from_center_size(c, Delta::splat(32.));
        // The glyph changes mid-click when a file finishes loading.
        let response = hit(ui, rect, ("transport", x.to_bits()));
        let hover = response.hovered();
        let primary = matches!(id, Icon::Pause | Icon::PlaySolid);
        let p = ui.painter();
        let color = if primary {
            let fill = if hover {
                self.accent.mix(self.foreground, 0.14)
            } else {
                self.accent
            };
            p.circle_filled(c, 16., fill);
            if self.floating { rgb(0x10332f) } else { WHITE }
        } else {
            if hover || active {
                p.rect_filled(
                    rect.shrink(1.),
                    7,
                    if active {
                        self.accent.fade(0.15)
                    } else {
                        self.foreground.fade(0.1)
                    },
                );
            }
            if active { self.accent } else { self.foreground }
        };
        on_center(p, id, c, 18., color);
        response.on_hover_text(tip).clicked()
    }
    fn slider<T: Number>(
        &self,
        ui: &mut Pane,
        id: &'static str,
        left: f32,
        width: f32,
        value: &mut T,
        max: T,
    ) -> Hit {
        let r = Rect::from_center_size(self.center(left + width / 2.), vec2(width, 32.));
        let mut sub = sub(ui, r, id);
        sub.add_sized(
            [width, 32.],
            Slider::new(value, T::from_number(0.)..=max).colors(self.track, self.accent),
        )
    }
    fn session(&self, ui: &mut Pane, session: &mut Session, start: f32) -> bool {
        let status = session.player.status().clone();
        let r = self.area;
        let wide = r.right() - start >= 482.;
        let mut left = start;
        let mut right = r.right() - 24.;
        let stop = self.tool(
            ui,
            right,
            Icon::Stop,
            if self.floating {
                "停止播放"
            } else {
                "结束预览"
            },
            false,
        );
        if let Some(error) = &status.error {
            let clip = Rect::from_min_max(pos2(left, r.top()), pos2(right - 20., r.bottom()));
            let p = ui.painter().with_clip_rect(clip);
            label(
                &p,
                self.center(left),
                Align2::LEFT_CENTER,
                error,
                font(13.),
                if self.floating { rgb(0xffb6b0) } else { RED },
            );
            return stop;
        }
        let (glyph, tip) = if session.playing() {
            (Icon::Pause, "暂停")
        } else {
            (Icon::PlaySolid, "播放")
        };
        if self.tool(ui, left + 16., glyph, tip, false) {
            session.toggle();
        }
        left += 39.;
        if wide {
            if self.tool(ui, left + 16., Icon::Rotate, "从头播放", false) {
                session.player.seek(0.);
                session.play(true);
            }
            left += 35.;
            right -= 34.;
            if self.tool(ui, right, Icon::Repeat, "本次循环播放", session.looping) {
                session.looping = !session.looping;
                session.player.set_looping(session.looping);
            }
        }
        right -= 20.;
        if wide {
            right -= 74.;
            let level = self.slider(ui, "volume", right, 74., &mut session.volume, 1.);
            if level.changed() {
                if session.volume > 0. {
                    session.last_volume = session.volume;
                }
                session.player.set_volume(session.volume);
            }
            level.on_hover_text(format!("音量 {:.0}%", session.volume * 100.));
        }
        right -= 16.;
        let muted = session.volume == 0.;
        if self.tool(
            ui,
            right,
            if muted { Icon::Muted } else { Icon::Volume },
            if muted { "恢复音量" } else { "静音" },
            false,
        ) {
            session.mute();
        }
        right -= 20.;
        let long = status.duration >= 3600. || status.position >= 3600.;
        let full = right - left >= 218.;
        let time_width = match (full, long) {
            (true, true) => 136.,
            (true, false) => 106.,
            (false, true) => 65.,
            (false, false) => 48.,
        };
        let mut position = session.seek_position.unwrap_or(status.position);
        let caption = if status.loading {
            "加载中…".to_owned()
        } else if status.duration > 0. {
            let available = right - left - time_width - 5.;
            if available >= 32. {
                let slider =
                    self.slider(ui, "seek", left, available, &mut position, status.duration);
                if slider.dragged() {
                    if session.seek_position.is_none() {
                        session.resume_after_seek = session.playing();
                        session.play(false);
                    }
                    session.seek_position = Some(position);
                    if slider.changed()
                        && session
                            .last_preview
                            .is_none_or(|last| last.elapsed() >= Duration::from_millis(80))
                    {
                        session.player.seek(position);
                        session.last_preview = Some(Instant::now());
                        ui.ctx().request_repaint();
                    }
                } else if slider.changed() || slider.drag_stopped() {
                    session.finish_seek(position);
                    ui.ctx().request_repaint();
                }
                if let Some(p) = slider.hover_pos().or_else(|| slider.interact_pointer_pos()) {
                    let left = slider.rect.left() + 6.;
                    let width = slider.rect.width() - 12.;
                    let x = p.x.clamp(left, left + width);
                    let fraction = (x - left) / width;
                    let time = scrub_time(status.duration * fraction as f64);
                    let bubble = Rect::from_center_size(
                        pos2(x, self.area.top() - 18.),
                        vec2(if long { 83. } else { 72. }, 25.),
                    );
                    let painter = ui.ctx().brush(Order::Tooltip);
                    painter.rect_filled(bubble, 7, rgb(0x151c22).fade(0.95));
                    label(
                        &painter,
                        bubble.center(),
                        Align2::CENTER_CENTER,
                        time,
                        font(12.),
                        WHITE,
                    );
                }
            }
            if session.seek_position.is_some() {
                scrub_time(position)
            } else if full && status.duration < 10. {
                format!("{position:.1}  /  {:.1} 秒", status.duration)
            } else if full {
                format!("{}  /  {}", clock(position), clock(status.duration))
            } else {
                clock(position)
            }
        } else {
            clock(position)
        };
        if right - left >= time_width {
            label(
                ui.painter(),
                self.center(right - time_width / 2.),
                Align2::CENTER_CENTER,
                caption,
                font(12.5),
                self.foreground,
            );
        }
        stop
    }
}
impl Session {
    pub(super) fn finish_seek(&mut self, position: f64) {
        self.player.seek(position);
        self.seek_position = None;
        self.last_preview = None;
        if std::mem::take(&mut self.resume_after_seek) {
            self.play(true);
        }
    }
    fn mute(&mut self) {
        self.volume = if self.volume > 0. {
            self.last_volume = self.volume;
            0.
        } else {
            self.last_volume
        };
        self.player.set_volume(self.volume);
    }
}
impl State {
    pub fn trace(&self) -> String {
        let Some(s) = self.key.and_then(|(_, i)| self.sessions.get(&i)) else {
            return "media=idle".into();
        };
        format!(
            "playing={} muted={} controls={} frame={} position={:.3}",
            s.playing(),
            s.volume == 0.,
            self.reveal.until.is_some(),
            s.texture.is_some(),
            s.player.status().position
        )
    }
    pub fn showing_error(&self) -> bool {
        self.reveal.until.is_some()
            && self
                .key
                .and_then(|(_, i)| self.sessions.get(&i))
                .is_some_and(|s| s.player.status().error.is_some())
    }

    pub fn controls(&mut self, ui: &mut Pane, area: Rect, floating: bool) -> bool {
        #[cfg(test)]
        {
            self.bar = None;
        }
        let Some((page, mut index)) = self.key else {
            return false;
        };
        // Even when paused there must be one follow-up poll after a command.
        // Releasing outside a resized/moved bar must finish the drag too.
        if ui.input(|i| {
            i.pointer.any_released()
                || [Key::J, Key::K, Key::L, Key::M]
                    .into_iter()
                    .any(|k| i.key_pressed(k))
        }) {
            ui.ctx().request_repaint();
        }
        let bar = Bar::new(area, floating);
        let r = bar.area;
        if floating {
            if ui.is_enabled()
                && ui.input(|i| i.modifiers == Modifiers::NONE)
                && let Some(s) = self.sessions.get_mut(&index)
            {
                if ui.input(|i| i.key_pressed(Key::M)) {
                    s.mute();
                }
                let delta = ui.input(|i| match (i.key_pressed(Key::J), i.key_pressed(Key::L)) {
                    (true, false) => -5.,
                    (false, true) => 5.,
                    _ => 0.,
                });
                let status = s.player.status();
                if delta != 0. && s.seek_position.is_none() && status.duration > 0. {
                    s.player
                        .seek((status.position + delta).clamp(0., status.duration));
                }
            }
            if !self
                .reveal
                .visible(ui, r, area.bottom(), self.edge_controls)
            {
                return false;
            }
            ui.painter().rect_filled(r, 15, rgb(0x151c22).fade(0.95));
        }
        #[cfg(test)]
        {
            self.bar = Some(r);
        }
        let mut u = sub(ui, r, "media-transport");
        u.interact(r, u.id().with("transport-background"), Interaction::click());
        let mut start = r.left() + 10.;
        if self.sessions.len() > 1 {
            let mut ids: Vec<_> = self.sessions.keys().copied().collect();
            ids.sort_unstable();
            let pos = ids.iter().position(|&i| i == index).unwrap_or_default();
            let switch = Rect::from_center_size(bar.center(start + 21.), vec2(42., 30.));
            let resp = hit(&mut u, switch, "media-target");
            if resp.hovered() {
                u.painter()
                    .rect_filled(switch, 6, bar.foreground.fade(0.12));
            }
            label(
                u.painter(),
                switch.center(),
                Align2::CENTER_CENTER,
                format!("{}/{}", pos + 1, ids.len()),
                heavy(13.),
                bar.foreground,
            );
            if resp.on_hover_text("切换控制对象").clicked() {
                index = ids[(pos + 1) % ids.len()];
                self.key = Some((page, index));
            }
            start += 50.;
        }
        if let Some(s) = self.sessions.get_mut(&index)
            && bar.session(&mut u, s, start)
        {
            self.sessions.remove(&index);
            self.key = self.sessions.keys().min().map(|&i| (page, i));
            if self.key.is_none() {
                self.reveal = Default::default();
            }
        }
        if !ui.input(|i| i.pointer.primary_down())
            && let Some(s) = self.sessions.get_mut(&index)
            && let Some(position) = s.seek_position
        {
            s.finish_seek(position);
            ui.ctx().request_repaint();
        }
        ui.input(|i| i.pointer.interact_pos())
            .is_some_and(|p| r.contains(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamps_keep_minutes_and_hours() {
        assert_eq!(clock(-1.), "00:00");
        assert_eq!(clock(74.5), "01:14");
        assert_eq!(clock(4330.), "1:12:10");
        assert_eq!(scrub_time(0.74), "00:00.7");
    }
}

#[test]
fn transport_stays_hidden_on_start_and_hides_when_idle_unless_dragging() {
    let mut state = Reveal::default();
    let context = CanvasContext::default();
    let area = Rect::from_min_size(Location::ZERO, vec2(840., 560.));
    let bar = Bar::new(area, true).area;
    let mut visible = |now, events| {
        let raw = FrameInput {
            time: Some(now),
            events,
            screen_rect: Some(area),
            ..Default::default()
        };
        let mut shown = false;
        context.run(raw, |ctx| {
            shown = state.visible(&Pane::root(ctx), bar, area.bottom(), true)
        });
        shown
    };
    let p = bar.center_bottom();
    let button = |pressed| Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    assert!(!visible(0., vec![]));
    assert!(!visible(0.1, vec![Event::PointerMoved(area.center())]));
    assert!(visible(0.2, vec![Event::PointerMoved(p)]));
    assert!(visible(1., vec![]));
    assert!(!visible(2.1, vec![]));
    assert!(visible(2.2, vec![Event::PointerMoved(p)]));
    assert!(visible(2.3, vec![button(true)]));
    assert!(visible(4.8, vec![Event::PointerMoved(area.center())]));
    assert!(visible(6.9, vec![button(false)]));
    assert!(!visible(7., vec![Event::PointerGone]));
}
