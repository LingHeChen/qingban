//! Playback interface on platforms and builds without the FFmpeg backend.
use crate::office::slides::{Deck, Media};
use anyhow::{Result, bail};

pub struct Frame {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}
#[derive(Clone, Default)]
pub struct Status {
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    pub ended: bool,
    pub completed_loops: u64,
    pub loading: bool,
    pub error: Option<String>,
}
pub fn available() -> bool {
    false
}
pub struct Player {
    status: Status,
}
impl Player {
    pub fn open(_: Deck, _: Media) -> Result<Self> {
        bail!(
            "此构建未启用媒体播放器；macOS 请使用 media-ffmpeg 功能构建，Windows 播放后端尚未接入"
        )
    }
    pub fn open_file(_: tempfile::NamedTempFile) -> Result<Self> {
        bail!("此构建未启用媒体播放器")
    }
    pub fn set_playing(&self, _: bool) {}
    pub fn seek(&self, _: f64) {}
    pub fn set_looping(&self, _: bool) {}
    pub fn set_volume(&self, _: f32) {}
    pub fn poll(&mut self) -> Option<Frame> {
        None
    }
    pub fn status(&self) -> &Status {
        &self.status
    }
}
