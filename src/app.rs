use crate::{editor, field::TextInput, shell::Shell, surface::Surface};
use gpui::{Context, Entity, FocusHandle, Task, Window, prelude::*};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(feature = "dev-ui")]
mod development;
mod frame;
#[cfg(target_os = "macos")]
mod gestures;
pub(crate) mod input;
#[cfg(target_os = "macos")]
pub(crate) mod menu;
pub(crate) mod placement;
#[cfg(windows)]
mod precision;
mod presenter;
mod render;

pub struct View {
    #[cfg(target_os = "macos")]
    _gestures: Option<gestures::Monitor>,
    presenter: presenter::Session,
    editor: editor::App,
    layout: crate::controls::CanvasContext,
    shell: Shell,
    #[cfg(feature = "dev-ui")]
    next_ui: Option<mlua::Result<crate::shell::WorkspaceEdit>>,
    parts: std::collections::HashMap<String, Entity<render::Chrome>>,
    dark: bool,
    surface: Rc<RefCell<Surface>>,
    input: input::Input,
    caption_drag: Option<crate::controls::Rect>,
    search: Entity<TextInput>,
    focus: FocusHandle,
    paths: Vec<PathBuf>,
    started: Instant,
    alarm: Option<(Instant, Task<()>)>,
    close_requested: bool,
    checking_files: bool,
    trace: bool,
    last_title: String,
}

impl View {
    pub fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        incoming: async_channel::Receiver<PathBuf>,
    ) -> Self {
        #[cfg(windows)]
        precision::attach(w);
        #[cfg(windows)]
        placement::watch(w, placement::Frame::Workspace);
        cx.observe_window_appearance(w, |_, _, cx| cx.notify())
            .detach();
        cx.observe_window_activation(w, |view, w, cx| {
            if w.is_window_active() {
                view.editor.refresh_files();
                view.editor.refresh_associations(&view.layout);
                cx.notify();
            }
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(w);
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |view, cx| {
                if view.editor.can_close()
                    && view.input.events.is_empty()
                    && view.input.actions.is_empty()
                {
                    return true;
                }
                view.close_requested = true;
                cx.notify();
                false
            })
            .unwrap_or(true)
        });
        let (tx, rx) = async_channel::unbounded();
        let layout =
            crate::controls::CanvasContext::native(w.text_system().clone(), move |delay| {
                if let Some(at) = Instant::now().checked_add(delay) {
                    let _ = tx.try_send(at);
                }
            });
        // Wake the UI for workbook workers, MCP requests, blinking carets and
        // media callbacks. Coalesce requests instead of polling an idle window.
        cx.spawn(async move |view, cx| {
            while let Ok(mut at) = rx.recv().await {
                while let Ok(next) = rx.try_recv() {
                    at = at.min(next);
                }
                if view.update(cx, |view, cx| view.schedule(at, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |view, cx| {
            while let Ok(path) = incoming.recv().await {
                if view
                    .update(cx, |v, cx| {
                        v.paths.push(path);
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let parent = cx.weak_entity();
        let search = cx.new(|cx| TextInput::new(parent, "search".into(), String::new(), cx));
        let editor = editor::App::new(&layout);
        let shell = Shell::new().expect("内置 Luau 界面无法加载");
        #[cfg(feature = "dev-ui")]
        development::watch(cx);
        Self {
            #[cfg(target_os = "macos")]
            _gestures: gestures::Monitor::attach(w, cx),
            presenter: Default::default(),
            editor,
            layout,
            shell,
            #[cfg(feature = "dev-ui")]
            next_ui: None,
            parts: Default::default(),
            dark: false,
            search,
            focus,
            paths: vec![],
            input: Default::default(),
            caption_drag: None,
            surface: Default::default(),
            alarm: None,
            started: Instant::now(),
            close_requested: false,
            checking_files: false,
            last_title: String::new(),
            trace: std::env::var_os("QINGBAN_GPUI_TRACE").is_some(),
        }
    }
    fn schedule(&mut self, at: Instant, cx: &mut Context<Self>) {
        if self.alarm.as_ref().is_some_and(|(prev, _)| *prev <= at) {
            return;
        }
        let delay = at.saturating_duration_since(Instant::now());
        if delay <= Duration::from_millis(1) {
            self.alarm.take();
            cx.notify();
            return;
        }
        let timer = cx.background_executor().timer(delay);
        let task = cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |v, cx| {
                v.alarm.take();
                cx.notify();
            });
        });
        self.alarm = Some((at, task));
    }
    pub(crate) fn dispatch(&mut self, id: &str, value: &str, cx: &mut Context<Self>) {
        if self.editor.immersive()
            || (self.editor.blocked() && !(self.editor.has_dialog() && id.starts_with("dialog.")))
        {
            return;
        }
        match self.shell.click(id, value) {
            Ok((cmd, arg)) => {
                if self.trace {
                    eprintln!("[luau] {id} -> {cmd}");
                }
                self.input.command(cmd, arg);
            }
            Err(e) => self.editor.error(format!("界面操作失败 · {e}")),
        }
        cx.notify();
    }
}
