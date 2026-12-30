use super::Frame;
use gpui::{Bounds, DisplayId, ResizeEdge, Size, Window, point, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow,
    },
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            DefWindowProcW, GUITHREADINFO, GWL_STYLE, GetGUIThreadInfo, GetWindowLongW,
            GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTLEFT, HTRIGHT,
            HTTOP, HTTOPLEFT, HTTOPRIGHT, IsIconic, IsZoomed, MINMAXINFO, SM_CXPADDEDBORDER,
            SM_CXSIZEFRAME, SM_CYSIZEFRAME, SPI_SETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER,
            SetWindowPos, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_GETMINMAXINFO, WM_NCDESTROY,
            WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_SETTINGCHANGE, WS_THICKFRAME,
        },
    },
};

fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: GetMonitorInfoW writes only to our initialized MONITORINFO.
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info)
}

pub(super) fn work_size(id: DisplayId) -> Option<(Size<i32>, Size<i32>)> {
    // GPUI 0.2 assigns the EnumDisplayMonitors index as its Windows DisplayId.
    struct Lookup {
        remaining: u32,
        result: Option<MONITORINFO>,
    }
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        // SAFETY: the synchronous enumeration below owns this state.
        let lookup = unsafe { &mut *(data as *mut Lookup) };
        if lookup.remaining == 0 {
            lookup.result = monitor_info(monitor);
            return 0;
        }
        lookup.remaining -= 1;
        1
    }
    let mut lookup = Lookup {
        remaining: id.into(),
        result: None,
    };
    // SAFETY: visit cannot outlive lookup and stops on the requested monitor.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(visit),
            (&raw mut lookup) as LPARAM,
        )
    };
    let info = lookup.result?;
    let extent = |r: RECT| size(r.right - r.left, r.bottom - r.top);
    Some((extent(info.rcMonitor), extent(info.rcWork)))
}

pub(crate) fn watch(window: &Window, frame: Frame) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let custom_frame = usize::from(matches!(frame, Frame::Workspace));
    // SAFETY: attached on the owner thread. No Rust object is retained.
    unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(on_message), 2, custom_frame) };
}

fn resizable(hwnd: HWND) -> bool {
    // Fullscreen slides remove WS_THICKFRAME. Maximized windows keep their
    // whole top-right corner available for the close button.
    unsafe {
        GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME != 0
            && IsZoomed(hwnd) == 0
            && IsIconic(hwnd) == 0
    }
}

fn border_hit(hwnd: HWND, position: LPARAM) -> Option<LRESULT> {
    use ResizeEdge::*;
    let mut rect = RECT::default();
    // SAFETY: all queries use the subclass's live HWND and stack-owned RECT.
    let (dpi, frame, padding) = unsafe {
        if !resizable(hwnd) || GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd);
        let frame = size(
            GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi),
            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi),
        );
        (dpi, frame, GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi))
    };
    let bounds = Bounds::new(
        point(rect.left, rect.top),
        size(rect.right - rect.left, rect.bottom - rect.top),
    );
    let code = match super::resize_edge(position, bounds, frame, padding, dpi)? {
        Left => HTLEFT,
        Right => HTRIGHT,
        Top => HTTOP,
        Bottom => HTBOTTOM,
        TopLeft => HTTOPLEFT,
        TopRight => HTTOPRIGHT,
        BottomLeft => HTBOTTOMLEFT,
        BottomRight => HTBOTTOMRIGHT,
    };
    Some(code as LRESULT)
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    custom_frame: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: detach only this registration while the HWND is still valid.
        unsafe { RemoveWindowSubclass(hwnd, Some(on_message), id) };
    }
    if custom_frame != 0 {
        // GPUI 0.2 checks the previous hover target (including Close and
        // Drag) before it checks the native frame. Use this event's point.
        if msg == WM_NCHITTEST
            && let Some(hit) = border_hit(hwnd, lp)
        {
            return hit;
        }
        // GPUI also turns non-client presses into client mouse events. A
        // focusable tab can consume them before Windows starts its sizing
        // loop. Leave caption buttons, in particular Snap Layouts, to GPUI.
        if matches!(msg, WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK)
            && matches!(wp as u32, HTCAPTION | HTLEFT..=HTBOTTOMRIGHT)
        {
            // SAFETY: forward the original non-client message on its HWND thread.
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
    }
    // Let GPUI apply the system's new DPI and suggested rectangle first.
    let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
    if !matches!(msg, WM_GETMINMAXINFO | WM_DPICHANGED | WM_DISPLAYCHANGE)
        && !(msg == WM_SETTINGCHANGE && wp == SPI_SETWORKAREA as usize)
    {
        return result;
    }
    // SAFETY: the HWND is supplied by the subclass procedure. All coordinates
    // here are physical screen coordinates, unlike initial WINDOWPLACEMENT.
    unsafe {
        // During a cross-monitor drag, the suggested DPI rectangle has
        // already been applied by GPUI. Clamping it a second time to either
        // monitor would move the frame away from the pointer.
        if msg == WM_DPICHANGED {
            let mut thread = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(0, &mut thread) != 0 && thread.hwndMoveSize == hwnd {
                return result;
            }
        }
        let Some(info) = monitor_info(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) else {
            return result;
        };
        let work = info.rcWork;
        let (width, height) = (work.right - work.left, work.bottom - work.top);
        if width <= 0 || height <= 0 {
            return result;
        }
        if msg == WM_GETMINMAXINFO {
            // GPUI recalculates the minimum at the new DPI, which can be
            // larger than the monitor the user just moved the window to.
            if let Some(limits) = (lp as *mut MINMAXINFO).as_mut() {
                limits.ptMinTrackSize.x = limits.ptMinTrackSize.x.min(width);
                limits.ptMinTrackSize.y = if custom_frame != 0 {
                    super::track_height(limits.ptMinTrackSize.y, height, GetDpiForWindow(hwnd))
                } else {
                    limits.ptMinTrackSize.y.min(height)
                };
            }
        } else if resizable(hwnd) {
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r) != 0 {
                let w = (r.right - r.left).min(width);
                let h = (r.bottom - r.top).min(height);
                let x = r.left.clamp(work.left, work.right - w);
                let y = r.top.clamp(work.top, work.bottom - h);
                if w > 0 && h > 0 && (x, y, x + w, y + h) != (r.left, r.top, r.right, r.bottom) {
                    SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
                }
            }
        }
    }
    result
}
