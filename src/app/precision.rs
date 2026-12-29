//! Keep the modifier encoded in WM_MOUSEWHEEL for drivers that convert a
//! precision touchpad pinch to Ctrl+wheel without a physical Ctrl key. GPUI
//! samples the keyboard separately. Forward every message normally, including
//! settings, home and other native surfaces. No global hook or window pointer
//! is retained by the editor.
use crate::controls::MouseWheelUnit;
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::SystemServices::MK_CONTROL,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetMessageTime, WHEEL_DELTA, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_NCDESTROY,
            WM_NCLBUTTONDOWN, WM_NCMBUTTONDBLCLK,
        },
    },
};
#[derive(Clone, Copy)]
struct Message {
    delta: i16,
    zoom: bool,
    sent: u32,
}
thread_local! {
    static WHEEL: Cell<Option<Message>> = const { Cell::new(None) };
    static NON_CLIENT_BUTTON: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn non_client_button() -> bool {
    NON_CLIENT_BUTTON.get()
}

pub(super) fn lines() -> MouseWheelUnit {
    WHEEL
        .get()
        .map_or(MouseWheelUnit::Line, |msg| MouseWheelUnit::Windows {
            sent: msg.sent,
            fine: i32::from(msg.delta) % WHEEL_DELTA as i32 != 0,
        })
}

pub(super) fn magnification() -> Option<f32> {
    let delta = WHEEL.get().filter(|msg| msg.zoom)?.delta;
    // One detent is 10%, with inverse steps and fractional wheel deltas.
    Some(
        (1.1_f32.ln() * f32::from(delta) / WHEEL_DELTA as f32)
            .clamp(-0.65, 0.65)
            .exp_m1(),
    )
}
pub(super) fn attach(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    // SAFETY: invoked on the thread that created this HWND. No refdata
    // allocation; a failed registration leaves standard GPUI input intact.
    unsafe {
        SetWindowSubclass(h.hwnd.get() as HWND, Some(forward), 1, 0);
    }
}
unsafe extern "system" fn forward(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the OS supplied the current live window and subclass ID.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(forward), id);
        }
    }
    let wheel = if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        Some(Message {
            delta: (wp >> 16) as i16,
            zoom: msg == WM_MOUSEWHEEL && wp & MK_CONTROL as usize != 0,
            // SAFETY: on the HWND thread, before dispatch to GPUI. Use message
            // time so a slow frame does not split one two-finger gesture.
            sent: unsafe { GetMessageTime() } as u32,
        })
    } else {
        None
    };
    // The GPUI input callback runs synchronously inside the window procedure.
    // A nested message must not inherit the current event's Ctrl flag.
    let previous = WHEEL.replace(wheel);
    // GPUI also emits pointer events for the native caption and resize
    // border. Windows can consume the release during a move/resize loop.
    let previous_nc =
        NON_CLIENT_BUTTON.replace((WM_NCLBUTTONDOWN..=WM_NCMBUTTONDBLCLK).contains(&msg));
    // SAFETY: forwarding the same message on its original dispatch thread.
    let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
    NON_CLIENT_BUTTON.set(previous_nc);
    WHEEL.set(previous);
    result
}
