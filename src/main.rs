#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod controls;
mod editor;
mod field;
mod icons;
mod shell;
mod surface;
mod update;
use app::View;
use gpui::{App, AppContext as _, Application, WindowOptions, px, size};

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        #[cfg(feature = "mcp")]
        if let Err(e) = editor::stdio() {
            eprintln!("MCP 连接已结束 · {e}");
            std::process::exit(1);
        }
        #[cfg(not(feature = "mcp"))]
        {
            eprintln!("当前构建没有启用 MCP");
            std::process::exit(2);
        }
        #[cfg(feature = "mcp")]
        return;
    }
    let app = Application::new().with_assets(icons::Icons);
    let (tx, rx) = async_channel::unbounded();
    app.on_open_urls(move |urls| {
        for raw in urls {
            if let Some(path) = url::Url::parse(&raw)
                .ok()
                .and_then(|u| u.to_file_path().ok())
            {
                let _ = tx.try_send(path);
            }
        }
    });
    app.run(move |cx: &mut App| {
        field::bind_keys(cx);
        #[cfg(target_os = "macos")]
        app::menu::install(cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let (width, height) = std::env::var("QINGBAN_GPUI_SIZE")
            .ok()
            .and_then(|v| {
                let (width, height) = v.split_once('x')?;
                Some((
                    width.parse::<u16>().ok()?.clamp(830, 4096),
                    height.parse::<u16>().ok()?.clamp(555, 2160),
                ))
            })
            .unwrap_or((1180, 790));
        let (bounds, minimum) = app::placement::centered(
            cx,
            None,
            size(px(width as f32), px(height as f32)),
            size(px(830.), px(555.)),
            app::placement::Frame::Workspace,
        );
        let opts = WindowOptions {
            window_bounds: Some(bounds),
            #[cfg(any(target_os = "macos", windows))]
            titlebar: Some(gpui::TitlebarOptions {
                appears_transparent: true,
                #[cfg(target_os = "macos")]
                traffic_light_position: Some(gpui::point(px(13.), px(14.))),
                #[cfg(windows)]
                title: Some("轻办".into()),
                ..Default::default()
            }),
            window_min_size: Some(minimum),
            ..Default::default()
        };
        if let Err(e) = cx.open_window(opts, |w, cx| cx.new(|cx| View::new(w, cx, rx))) {
            eprintln!("轻办窗口启动失败 · {e}");
            cx.quit();
            return;
        }
        // GPUI draws the initial window synchronously in open_window. Only
        // acknowledge an update after the editor and Luau workspace started.
        if let Err(e) = update::acknowledge_launch() {
            eprintln!("轻办更新会话失败 · {e}");
            cx.quit();
            return;
        }
        cx.activate(true);
    });
}
