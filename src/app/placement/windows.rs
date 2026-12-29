use gpui::{DisplayId, Size, Window, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_STYLE, GetWindowLongW, GetWindowRect, IsIconic, IsZoomed, MINMAXINFO,
            SPI_SETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, WM_DISPLAYCHANGE,
            WM_DPICHANGED, WM_GETMINMAXINFO, WM_NCDESTROY, WM_SETTINGCHANGE, WS_THICKFRAME,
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

pub(crate) fn watch(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: attached on the owner thread. No Rust object is retained.
    unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(on_message), 2, 0) };
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: detach only this registration while the HWND is still valid.
        unsafe { RemoveWindowSubclass(hwnd, Some(on_message), id) };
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
                limits.ptMinTrackSize.y = limits.ptMinTrackSize.y.min(height);
            }
        } else if IsIconic(hwnd) == 0
            && IsZoomed(hwnd) == 0
            && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME != 0
        {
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
