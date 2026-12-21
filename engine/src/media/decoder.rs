//! Single-owner bindings to Qingban's FFmpeg bridge. No native
//! pointers cross the thread boundary and no audio is queued by still().
use super::*;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::NonNull,
};

#[repr(C)]
#[derive(Default)]
struct Buffer {
    kind: c_int,
    width: c_int,
    height: c_int,
    bytes: c_int,
    pts: f64,
    data: *const u8,
}

#[cfg_attr(windows, link(name = "QingbanMedia", kind = "raw-dylib"))]
unsafe extern "C" {
    fn qb_media_open(
        path: *const c_char,
        interrupt: extern "C" fn(*mut c_void) -> c_int,
        opaque: *mut c_void,
        error: *mut c_int,
        duration: *mut f64,
    ) -> *mut c_void;
    fn qb_media_close(p: *mut c_void);
    fn qb_media_next(p: *mut c_void, frame: *mut Buffer) -> c_int;
    fn qb_media_still(p: *mut c_void, at: f64, out: *mut Buffer) -> c_int;
    fn qb_media_video_end(p: *const c_void) -> f64;
    fn qb_media_audio(p: *mut c_void, data: *const u8, bytes: c_int, volume: f32) -> c_int;
    fn qb_media_pause(p: *mut c_void, pause: c_int);
    fn qb_media_seek(p: *mut c_void, seconds: f64) -> c_int;
    fn qb_media_volume(p: *mut c_void, volume: f32);
    fn qb_media_error(code: c_int, buffer: *mut c_char, len: usize);
}

struct Interrupt {
    stop: Arc<AtomicBool>,
    deadline: Mutex<Instant>,
}
extern "C" fn interrupt(opaque: *mut c_void) -> c_int {
    // Allocated at a stable address before open, freed only after close.
    let state = unsafe { &*opaque.cast::<Interrupt>() };
    i32::from(
        state.stop.load(Relaxed) || state.deadline.lock().map_or(true, |d| Instant::now() >= *d),
    )
}

fn checked(code: c_int) -> Result<c_int> {
    if code >= 0 {
        return Ok(code);
    }
    let mut message = [0i8; 256];
    let message = unsafe {
        qb_media_error(code, message.as_mut_ptr(), message.len());
        CStr::from_ptr(message.as_ptr()).to_string_lossy()
    };
    bail!(
        "{}",
        match &*message {
            "Decoder not found" => "暂不支持此媒体编码，请改用 H.264 视频或 MP3 音频",
            "Invalid data found when processing input" => "文件已损坏或格式无法识别",
            "Stream not found" => "找不到可播放的音频或视频轨道",
            "Immediate exit requested" => "读取超时",
            other => other,
        }
    )
}

impl Buffer {
    fn video(&self) -> Result<Frame> {
        ensure!(self.kind == 1 && !self.data.is_null(), "视频数据无效");
        let w = usize::try_from(self.width)?;
        let h = usize::try_from(self.height)?;
        ensure!(
            (1..=4096).contains(&w) && (1..=4096).contains(&h) && w * h * 4 == self.bytes as usize,
            "视频尺寸超出限制"
        );
        // The bridge returns tightly packed RGBA in its own buffer. Copy
        // before any other decoder call can invalidate this frame.
        let rgba = unsafe { std::slice::from_raw_parts(self.data, w * h * 4) }.to_vec();
        Ok(Frame {
            size: [w, h],
            rgba,
            pts: self.pts,
        })
    }
}

pub(super) struct Decoder {
    handle: NonNull<c_void>,
    interrupt: Box<Interrupt>,
    pending: Option<Buffer>,
    pub duration: f64,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { qb_media_close(self.handle.as_ptr()) }
    }
}

pub(super) enum Packet {
    Video(Frame),
    Audio,
    Wait(Duration),
    End,
}

impl Decoder {
    pub fn open(file: &tempfile::NamedTempFile, stop: Arc<AtomicBool>) -> Result<Self> {
        #[cfg(windows)]
        let path = CString::new(file.path().to_str().context("临时文件路径无效")?)?;
        #[cfg(not(windows))]
        let path = CString::new(file.path().as_os_str().as_encoded_bytes())?;
        let interrupt_state = Box::new(Interrupt {
            stop,
            deadline: Mutex::new(Instant::now() + Duration::from_secs(15)),
        });
        let mut duration = 0.;
        let mut error = 0;
        let handle = unsafe {
            qb_media_open(
                path.as_ptr(),
                interrupt,
                std::ptr::from_ref(&*interrupt_state).cast_mut().cast(),
                &mut error,
                &mut duration,
            )
        };
        checked(error)?;
        let handle = NonNull::new(handle).context("无法打开媒体")?;
        let duration = if duration.is_finite() {
            duration.max(0.)
        } else {
            0.
        };
        Ok(Self {
            handle,
            interrupt: interrupt_state,
            duration,
            pending: None,
        })
    }
    fn arm(&self) {
        *self.interrupt.deadline.lock().unwrap() = Instant::now() + Duration::from_secs(5);
    }
    pub fn pause(&mut self, pause: bool) {
        unsafe { qb_media_pause(self.handle.as_ptr(), i32::from(pause)) };
    }
    pub fn volume(&mut self, level: f32) {
        unsafe { qb_media_volume(self.handle.as_ptr(), level) };
    }
    pub fn video_end(&self) -> f64 {
        unsafe { qb_media_video_end(self.handle.as_ptr()) }
    }
    pub fn seek(&mut self, at: f64) -> Result<()> {
        self.pending = None;
        self.arm();
        checked(unsafe { qb_media_seek(self.handle.as_ptr(), at) })?;
        Ok(())
    }
    pub fn still(&mut self, at: f64) -> Result<Option<Frame>> {
        self.pending = None;
        let mut buf = Buffer::default();
        self.arm();
        if checked(unsafe { qb_media_still(self.handle.as_ptr(), at, &mut buf) })? == 0 {
            return Ok(None);
        }
        Ok(Some(buf.video()?))
    }
    /// Keep exactly one decoded packet while waiting for its presentation
    /// timestamp. A seek clears it before buffers can be reused.
    pub fn next(
        &mut self,
        position: f64,
        floor: f64,
        tail: &mut f64,
        volume: f32,
    ) -> Result<Packet> {
        if self.pending.is_none() {
            let mut buf = Buffer::default();
            self.arm();
            let code = checked(unsafe { qb_media_next(self.handle.as_ptr(), &mut buf) })?;
            if code == 0 {
                return Ok(if position >= *tail {
                    Packet::End
                } else {
                    Packet::Wait(Duration::from_millis(5))
                });
            }
            ensure!(
                buf.pts.is_finite()
                    && !buf.data.is_null()
                    && (0..=64 * 1024 * 1024).contains(&buf.bytes),
                "媒体数据无效"
            );
            let end = if buf.kind == 1 {
                self.video_end()
            } else {
                buf.pts + 0.025
            };
            if end + 1e-6 < floor {
                return Ok(Packet::Wait(Duration::ZERO));
            }
            self.pending = Some(buf);
        }
        let buf = self.pending.as_ref().unwrap();
        // Audio must enter its queue a little early. The video buffer, on
        // the other hand, is presented immediately when the UI polls it.
        let due = if buf.kind == 1 {
            buf.pts
        } else {
            buf.pts - 0.025
        };
        if due > position {
            return Ok(Packet::Wait(Duration::from_secs_f64(
                (due - position).min(0.016),
            )));
        }
        let packet = if buf.kind == 1 {
            *tail = tail.max(self.video_end());
            Packet::Video(buf.video()?)
        } else {
            ensure!(buf.kind == 2, "未知的媒体轨道");
            if checked(unsafe {
                qb_media_audio(self.handle.as_ptr(), buf.data, buf.bytes, volume)
            })? == 0
            {
                return Ok(Packet::Wait(Duration::from_millis(4)));
            }
            *tail = tail.max(buf.pts + buf.bytes as f64 / (48000. * 4.) + 0.1);
            Packet::Audio
        };
        self.pending = None;
        Ok(packet)
    }
}
