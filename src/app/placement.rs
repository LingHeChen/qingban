//! Window sizes are in GPUI logical pixels. On Windows a display's bounds
//! include the taskbar, and GPUI expands the requested client rect for borders.
use gpui::{App, Bounds, DisplayId, Pixels, Size, WindowBounds};
#[cfg(any(windows, test))]
use gpui::{ResizeEdge, px, size};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::watch;

pub enum Frame {
    Workspace,
    Native,
}

pub fn centered(
    cx: &App,
    display_id: Option<DisplayId>,
    preferred: Size<Pixels>,
    minimum: Size<Pixels>,
    frame: Frame,
) -> (WindowBounds, Size<Pixels>) {
    #[cfg(windows)]
    if let Some(display) = display_id
        .and_then(|id| cx.find_display(id))
        .or_else(|| cx.primary_display())
    {
        let screen = display.bounds();
        let work = windows::work_size(display.id())
            .map(|(physical, usable)| logical_work_area(screen, physical, usable))
            .unwrap_or(screen);
        let client = fit(work, preferred, frame);
        return (WindowBounds::Windowed(client), minimum.min(&client.size));
    }
    #[cfg(not(windows))]
    let _ = frame;
    (
        WindowBounds::Windowed(Bounds::centered(display_id, preferred, cx)),
        minimum,
    )
}

#[cfg(any(windows, test))]
fn logical_work_area(
    screen: Bounds<Pixels>,
    physical: Size<i32>,
    usable: Size<i32>,
) -> Bounds<Pixels> {
    // GPUI passes rcNormalPosition to SetWindowPlacement, which uses workspace
    // coordinates. Windows adds the top/left taskbar offset itself. Preserve
    // the monitor's own origin, including negative secondary-monitor origins.
    let logical = |length: Pixels, total: i32, available: i32| {
        if available > 0 && available <= total {
            length * (available as f32 / total as f32)
        } else {
            length
        }
    };
    Bounds::new(
        screen.origin,
        size(
            logical(screen.size.width, physical.width, usable.width),
            logical(screen.size.height, physical.height, usable.height),
        ),
    )
}

#[cfg(any(windows, test))]
fn fit(work: Bounds<Pixels>, preferred: Size<Pixels>, frame: Frame) -> Bounds<Pixels> {
    // Reserve room for the resize frame, plus a system caption on the speaker
    // window. Do not force the normal minimum onto a smaller work area.
    let vertical = match frame {
        Frame::Workspace => 16.,
        Frame::Native => 28.,
    };
    let limit = |length: Pixels, inset: f32| (length - px(2. * inset)).floor().max(px(1.));
    let available = size(
        limit(work.size.width, 16.),
        limit(work.size.height, vertical),
    );
    Bounds::centered_at(work.center(), preferred.min(&available))
}

/// WM_NCHITTEST carries signed screen coordinates, including on monitors
/// above or to the left of the primary one. Keep all arithmetic in device px.
#[cfg(any(windows, test))]
fn resize_edge(
    position: isize,
    window: Bounds<i32>,
    frame: Size<i32>,
    padding: i32,
    dpi: u32,
) -> Option<ResizeEdge> {
    use ResizeEdge::*;
    let x = i32::from(position as i16) - window.origin.x;
    let y = i32::from((position >> 16) as i16) - window.origin.y;
    let Size { width, height } = window.size;
    if !(0..width).contains(&x) || !(0..height).contains(&y) {
        return None;
    }
    // Only the top is drawn right up to the outer frame by GPUI. Make
    // both visible horizontal edges equally easy to grab. Keep the extra
    // grip on either side narrow to avoid stealing scrollbar clicks.
    let grip = (2 * dpi).div_ceil(96) as i32;
    let side = frame.width + padding + grip;
    let top = frame.height + dpi.div_ceil(96) as i32;
    let bottom = frame.height + padding + top;
    let left = x < side;
    let right = x >= width - side;
    match (left, right, y < top, y >= height - bottom) {
        (true, _, true, _) => Some(TopLeft),
        (_, true, true, _) => Some(TopRight),
        (true, _, _, true) => Some(BottomLeft),
        (_, true, _, true) => Some(BottomRight),
        (true, ..) => Some(Left),
        (_, true, ..) => Some(Right),
        (_, _, true, _) => Some(Top),
        (_, _, _, true) => Some(Bottom),
        _ => None,
    }
}

// The startup height can already be less than the preferred minimum on a
// scaled laptop. Leave vertical travel on the *current* monitor, even when
// the window was created on a different one. These are outer, device pixels.
#[cfg(any(windows, test))]
fn track_height(requested: i32, work: i32, dpi: u32) -> i32 {
    let compact = (360 * dpi).div_ceil(96) as i32;
    requested.min(work).min((work * 3 / 4).max(compact))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    #[test]
    fn resize_grips_take_priority_over_window_controls_only_on_the_frame() {
        use ResizeEdge::*;
        // Pack signed coordinates as WM_NCHITTEST does, including on a
        // secondary display with both axes negative.
        for (left, top, dpi) in [
            (80, 20, 96),
            (-1500, -900, 120),
            (-1920, -1080, 144),
            (0, 0, 192),
        ] {
            let bounds = Bounds::new(point(left, top), size(1200, 800));
            let frame = dpi / 24;
            let hit = |x: i32, y: i32| {
                let lp = ((top + y) << 16) | ((left + x) & 0xffff);
                resize_edge(lp as isize, bounds, size(frame, frame), frame, dpi as u32)
            };
            for (x, y, expected) in [
                (0, 0, TopLeft),
                (600, 0, Top),
                (1199, 0, TopRight),
                (0, 400, Left),
                (1199, 400, Right),
                (0, 799, BottomLeft),
                (600, 799, Bottom),
                (1199, 799, BottomRight),
            ] {
                assert_eq!(hit(x, y), Some(expected), "at {dpi} dpi");
            }
            let visible_right = 1199 - 2 * frame;
            assert_eq!(hit(visible_right, frame), Some(TopRight));
            assert_eq!(hit(visible_right, 799 - 2 * frame), Some(BottomRight));
            assert_eq!(hit(600, frame), Some(Top));
            assert_eq!(hit(600, 799 - 3 * frame), Some(Bottom));
            assert_eq!(hit(600, 799 - 4 * frame), None);
            assert_eq!(hit(visible_right - 5 * frame, 5 * frame), None); // Close
            assert_eq!(hit(600, 5 * frame), None); // draggable title bar
            assert_eq!(hit(600, 400), None);
            assert_eq!(hit(-1, 10), None);
            assert_eq!(hit(1200, 799), None);
            assert_eq!(hit(600, 800), None);
        }
    }

    #[test]
    fn scaled_laptop_can_shrink_even_when_it_opened_at_the_old_minimum() {
        // 1366x768 at 125%, 50 px taskbar. The 542 dip startup height
        // would otherwise be locked at the smaller of 555 and 542.
        assert_eq!(track_height(688, 718, 120), 538);
        assert_eq!(track_height(846, 1020, 144), 765);
        assert_eq!(track_height(564, 1040, 96), 564);
        assert_eq!(track_height(860, 700, 144), 540);
        assert_eq!(track_height(860, 480, 144), 480);
    }

    #[test]
    fn laptop_at_150_percent_keeps_the_title_and_taskbar_clear() {
        let desktop = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.)));
        let work = logical_work_area(desktop, size(1920, 1080), size(1920, 1020));
        let client = fit(work, size(px(1180.), px(790.)), Frame::Workspace);
        assert_eq!(client.origin, point(px(50.), px(16.)));
        assert_eq!(client.size, size(px(1180.), px(648.)));
    }

    #[test]
    fn smaller_secondary_screen_and_side_taskbar_use_their_own_scale_and_origin() {
        let desktop = Bounds::new(point(px(-800.), px(-240.)), size(px(800.), px(450.)));
        let work = logical_work_area(desktop, size(1600, 900), size(1520, 900));
        let client = fit(work, size(px(4096.), px(2160.)), Frame::Native);
        assert_eq!(client.origin, point(px(-784.), px(-212.)));
        assert_eq!(client.size, size(px(728.), px(394.)));
        let main = fit(work, size(px(1180.), px(790.)), Frame::Workspace);
        assert_eq!(main.size, size(px(728.), px(418.)));
    }

    #[test]
    fn large_screen_keeps_requested_size_and_centers_in_work_area() {
        let desktop = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let work = logical_work_area(desktop, size(2400, 1350), size(2400, 1300));
        let client = fit(work, size(px(1180.), px(790.)), Frame::Workspace);
        assert_eq!(client.origin, point(px(370.), px(125.)));
        assert_eq!(client.size, size(px(1180.), px(790.)));
    }
}
