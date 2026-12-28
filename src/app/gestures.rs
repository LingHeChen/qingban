//! AppKit magnification is not a scroll wheel event. Queue it on the main
//! event loop so a native callback never mutates the GPUI tree reentrantly.
use super::*;
use crate::controls::{Event, Location, MouseWheelUnit, pos2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::c_void, ptr::NonNull};

struct Gesture {
    pos: Location,
    magnification: f32,
    smart: bool,
}

type Sender = async_channel::Sender<Gesture>;
type ZoomHandler = unsafe extern "C" fn(*const c_void, f32, f32, f32, bool);
unsafe extern "C" {
    fn qb_scroll_source() -> i32;
    fn qb_watch_zoom(view: *mut c_void, sender: *const c_void, handler: ZoomHandler)
    -> *mut c_void;
    fn qb_unwatch_zoom(monitor: *mut c_void);
}

pub(super) fn pixel_source() -> MouseWheelUnit {
    // SAFETY: reads the current AppKit event synchronously on the main thread.
    match unsafe { qb_scroll_source() } {
        1 => MouseWheelUnit::Momentum,
        2 => MouseWheelUnit::PixelWheel,
        _ => MouseWheelUnit::Point,
    }
}

pub(super) struct Monitor {
    token: NonNull<c_void>,
    // Keep the callback address stable until the thread-local monitor is removed.
    _sender: Box<Sender>,
}

unsafe extern "C" fn zoom(context: *const c_void, x: f32, y: f32, delta: f32, smart: bool) {
    if !(x.is_finite() && y.is_finite() && delta.is_finite()) {
        return;
    }
    // SAFETY: AppKit calls this on the main thread only while Monitor lives.
    let sender = unsafe { &*context.cast::<Sender>() };
    let _ = sender.try_send(Gesture {
        pos: pos2(x, y),
        magnification: delta,
        smart,
    });
}

impl Monitor {
    pub(super) fn attach(window: &Window, cx: &mut Context<View>) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let (tx, rx) = async_channel::unbounded();
        let sender: Box<Sender> = Box::new(tx);
        // SAFETY: the AppKit window owns the weakly referenced NSView. The
        // sender is heap allocated and dropped after unwatching on this thread.
        let token = NonNull::new(unsafe {
            qb_watch_zoom(
                handle.ns_view.as_ptr(),
                std::ptr::from_ref(&*sender).cast(),
                zoom,
            )
        })?;
        cx.spawn(async move |view, cx| {
            while let Ok(g) = rx.recv().await {
                if view
                    .update(cx, |view, cx| {
                        if !view.editor.editing() || view.shell.has_popup() {
                            return;
                        }
                        view.input.pointer = g.pos;
                        view.input.events.push(Event::PointerMoved(g.pos));
                        view.input.events.push(Event::Magnify {
                            delta: g.magnification,
                            smart: g.smart,
                        });
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Some(Self {
            token,
            _sender: sender,
        })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: this uniquely owned token came from qb_watch_zoom.
        unsafe { qb_unwatch_zoom(self.token.as_ptr()) }
    }
}
