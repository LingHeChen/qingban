//! PPTX playback on macOS and Windows. The stock engine's decoder is used both for the
//! real-time clock and paused seeking. Only the worker touches the decoder
//! or the private package extraction. The UI reads the latest completed frame.
use crate::office::slides::{Deck, Media};
use anyhow::{Context, Result, bail, ensure};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};
mod decoder;
use decoder::{Decoder, Packet};

pub fn available() -> bool {
    true
}

pub struct Frame {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
    pub pts: f64,
}

#[derive(Clone, Default)]
pub struct Status {
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    pub ended: bool,
    pub completed_loops: u64,
    pub loading: bool,
    pub seeking: bool,
    pub error: Option<String>,
}

struct Shared {
    status: Status,
    frame: Option<Frame>,
    play: bool,
    seek: Option<f64>,
    volume: f32,
    looping: bool,
}
pub struct Player {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    worker: Thread,
    status: Status,
}

impl Player {
    pub fn open(deck: Deck, media: Media) -> Result<Self> {
        let looping = media.playback.looping;
        Self::start(move || deck.media_file(&media), looping)
    }
    pub fn open_file(file: tempfile::NamedTempFile) -> Result<Self> {
        Self::start(move || Ok(file), false)
    }
    fn start(
        extract: impl FnOnce() -> Result<tempfile::NamedTempFile> + Send + 'static,
        looping: bool,
    ) -> Result<Self> {
        let status = Status {
            loading: true,
            ..Default::default()
        };
        let shared = Arc::new(Mutex::new(Shared {
            status: status.clone(),
            frame: None,
            play: true,
            seek: None,
            volume: 1.,
            looping,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let state = shared.clone();
        let cancel = stop.clone();
        let worker = thread::Builder::new()
            .name("pptx-media".into())
            .spawn(move || {
                if let Err(e) = extract().and_then(|file| run(file, &state, &cancel))
                    && !cancel.load(Relaxed)
                    && let Ok(mut s) = state.lock()
                {
                    s.status = Status {
                        error: Some(format!("媒体无法播放，{e}")),
                        ..Default::default()
                    };
                    s.frame = None;
                }
            })?
            .thread()
            .clone();
        Ok(Self {
            shared,
            stop,
            worker,
            status,
        })
    }
    fn send(&self, f: impl FnOnce(&mut Shared)) {
        if let Ok(mut s) = self.shared.lock()
            && s.status.error.is_none()
        {
            f(&mut s);
            self.worker.unpark();
        }
    }
    pub fn set_playing(&self, play: bool) {
        self.send(|s| {
            if play && s.status.ended && s.seek.is_none() {
                s.seek = Some(0.);
                s.status.seeking = true;
            }
            s.play = play;
        });
    }
    pub fn set_looping(&self, looping: bool) {
        self.send(|s| s.looping = looping);
    }
    pub fn set_volume(&self, level: f32) {
        if level.is_finite() {
            self.send(|s| s.volume = level.clamp(0., 1.));
        }
    }
    pub fn seek(&self, seconds: f64) {
        if seconds.is_finite() {
            self.send(|s| {
                s.seek = Some(seconds.max(0.));
                s.frame = None;
                s.status.seeking = true;
                s.status.ended = false;
            });
        }
    }
    pub fn poll(&mut self) -> Option<Frame> {
        let mut s = self.shared.lock().ok()?;
        self.status = s.status.clone();
        s.frame.take()
    }
    pub fn status(&self) -> &Status {
        &self.status
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        self.worker.unpark();
    }
}

#[derive(Default)]
struct Clock {
    base: f64,
    since: Option<Instant>,
    floor: f64,
    tail: f64,
    produced: bool,
}
impl Clock {
    fn position(&self) -> f64 {
        self.base + self.since.map_or(0., |t| t.elapsed().as_secs_f64())
    }
    fn reset(&mut self, at: f64, play: bool) {
        *self = Self {
            base: at,
            floor: at,
            tail: at,
            since: play.then(Instant::now),
            produced: false,
        };
    }
    fn playing(&mut self, play: bool, decoder: &mut Decoder) {
        if play != self.since.is_some() {
            self.base = self.position();
            self.since = play.then(Instant::now);
            decoder.pause(!play);
        }
    }
}

fn run(
    file: tempfile::NamedTempFile,
    shared: &Mutex<Shared>,
    stop: &Arc<AtomicBool>,
) -> Result<()> {
    if stop.load(Relaxed) {
        return Ok(());
    }
    let mut decoder = Decoder::open(&file, stop.clone())?;
    let duration = decoder.duration;
    let clamp_time = |t: f64| if duration > 0. { t.min(duration) } else { t };
    let mut clock = Clock::default();
    let mut volume = 1.;
    let video = decoder.video_end() >= 0.;
    let mut shown = 0.0..0.0;
    while !stop.load(Relaxed) {
        let (play, mut seek, level, pausing) = {
            let mut s = shared.lock().unwrap();
            let pausing = !s.play && !s.status.ended && (s.status.loading || clock.since.is_some());
            (s.play, s.seek.take(), s.volume, pausing)
        };
        if level != volume {
            volume = level;
            decoder.volume(volume);
        }
        clock.playing(play, &mut decoder);
        // Audio or a delayed first frame can leave video one frame behind.
        // Freeze the picture covering the exact same instant as a seek.
        if video && pausing && seek.is_none() && !shown.contains(&clock.position()) {
            seek = Some(clock.position());
        }
        let mut preview = None;
        if let Some(seconds) = seek {
            let at = clamp_time(seconds);
            // A still must not play audible samples or consume audio packets
            // needed on resume. Rewind the same decoder to the playhead.
            if !play {
                preview = decoder.still(at)?;
            }
            shown = preview
                .as_ref()
                .map_or(0.0..0.0, |f| f.pts..decoder.video_end());
            decoder.seek(at)?;
            clock.reset(at, play);
        }
        let position = clock.position();
        {
            let mut s = shared.lock().unwrap();
            // A newer drag target supersedes an in-flight decode.
            if s.seek.is_some() {
                continue;
            }
            if seek.is_some() {
                s.status.ended = false;
                s.frame = preview;
            }
            if s.play != play {
                continue;
            }
            // Publish readiness and the acknowledged command atomically. A
            // paused UI can stop polling immediately after this observation.
            s.status.duration = duration;
            s.status.loading = false;
            s.status.seeking = false;
            s.status.position = clamp_time(position);
            s.status.playing = play;
        }
        if !play {
            // unpark retains its token if a command races with this park.
            thread::park();
            continue;
        }
        match decoder.next(position, clock.floor, &mut clock.tail, volume)? {
            Packet::Wait(delay) => {
                if !delay.is_zero() {
                    thread::park_timeout(delay)
                }
            }
            Packet::Video(frame) => {
                clock.produced = true;
                shown = frame.pts..decoder.video_end();
                let mut s = shared.lock().unwrap();
                if s.seek.is_none() {
                    s.frame = Some(frame);
                }
            }
            Packet::Audio => clock.produced = true,
            Packet::End => {
                let mut s = shared.lock().unwrap();
                if s.seek.is_some() || !s.play {
                    continue;
                }
                if s.looping && clock.produced {
                    s.status.completed_loops = s.status.completed_loops.saturating_add(1);
                    s.seek = Some(0.);
                    s.status.seeking = true;
                } else {
                    s.play = false;
                    s.status.playing = false;
                    s.status.ended = true;
                }
            }
        }
    }
    Ok(())
}
