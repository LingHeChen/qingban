//! Window sizes are in GPUI logical pixels. On Windows a display's bounds
//! include the taskbar, and GPUI expands the requested client rect for borders.
use gpui::{App, Bounds, DisplayId, Pixels, Size, WindowBounds};
#[cfg(any(windows, test))]
use gpui::{px, size};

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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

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
