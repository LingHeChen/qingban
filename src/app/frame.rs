use super::*;
use crate::controls::{Cursor, Event, FrameInput, HostCommand};
use gpui::{ClipboardItem, CursorStyle};

impl View {
    pub(super) fn frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.panel_active() {
            self.input.reset_events();
            return;
        }
        let viewport = w.viewport_size();
        let rect = crate::controls::Rect::from_min_size(
            crate::controls::Location::ZERO,
            crate::controls::vec2(viewport.width.into(), viewport.height.into()),
        );
        if !rect.is_positive() {
            return;
        }
        let mut raw = FrameInput {
            screen_rect: Some(rect),
            modifiers: self.input.mods,
            time: Some(self.started.elapsed().as_secs_f64()),
            focused: w.is_window_active(),
            ..Default::default()
        };
        if !self.editor.blocked() && !self.editor.immersive() {
            raw.dropped_files = std::mem::take(&mut self.paths);
        }
        if self.trace {
            for e in &self.input.events {
                let message = match e {
                    Event::Text(_) => "commit",
                    Event::Paste(_) | Event::PasteWithOptions { .. } => "paste",
                    Event::Copy => "copy",
                    Event::Cut => "cut",
                    Event::Key { pressed: true, .. } => "key",
                    Event::PointerButton { pressed: true, .. } => "press",
                    Event::PointerButton { pressed: false, .. } => "release",
                    _ => continue,
                };
                eprintln!("[gpui] {message}");
            }
        }
        raw.scale = w.scale_factor();
        raw.fullscreen = w.is_fullscreen();
        raw.maximized = w.is_maximized();
        let trace_show = self.trace && !self.input.events.is_empty() && self.editor.presenting();
        let out = self.input.run_layout(
            &self.layout,
            &mut self.editor,
            raw,
            std::mem::take(&mut self.close_requested),
            self.trace,
        );
        if trace_show && let Some(state) = self.editor.presentation_trace() {
            eprintln!(
                "[gpui] show {:.3} active={} fullscreen={} {state}",
                self.started.elapsed().as_secs_f64(),
                w.is_window_active(),
                w.is_fullscreen()
            );
        }
        self.input.ime = out.ime;
        self.caption_drag = out.caption_drag;
        self.input.cursor = match out.cursor {
            Cursor::Text => Some(CursorStyle::IBeam),
            Cursor::PointingHand => Some(CursorStyle::PointingHand),
            Cursor::Crosshair | Cursor::Cell => Some(CursorStyle::Crosshair),
            Cursor::Grab => Some(CursorStyle::OpenHand),
            Cursor::Grabbing => Some(CursorStyle::ClosedHand),
            Cursor::ResizeHorizontal => Some(CursorStyle::ResizeLeftRight),
            Cursor::ResizeVertical => Some(CursorStyle::ResizeUpDown),
            Cursor::ResizeNeSw => Some(CursorStyle::ResizeUpRightDownLeft),

            Cursor::ResizeNwSe => Some(CursorStyle::ResizeUpLeftDownRight),

            _ => None,
        };
        let mut close = false;
        for cmd in out.commands {
            match cmd {
                HostCommand::CopyText(s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
                HostCommand::CopyPng(bytes) => {
                    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
                    cx.write_to_clipboard(ClipboardItem::from(image));
                }
                HostCommand::CopyLocal(text, marker) => {
                    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(text, marker))
                }
                HostCommand::OpenLink(url) => cx.open_url(&url),
                HostCommand::Close => close = true,
                HostCommand::CancelClose => close = false,
                #[cfg(feature = "mcp")]
                HostCommand::Focus => w.activate_window(),
                HostCommand::StartDrag => w.start_window_move(),
                HostCommand::Maximized(on) if on != w.is_maximized() => w.zoom_window(),
                HostCommand::Fullscreen(on) => {
                    // Leave the current draw pass before AppKit starts a Space transition.
                    let trace = self.trace;
                    w.defer(cx, move |w, _| {
                        if trace {
                            eprintln!(
                                "[gpui] fullscreen {} -> {on} {:?}",
                                w.is_fullscreen(),
                                w.viewport_size()
                            );
                        }
                        if on != w.is_fullscreen() {
                            if on {
                                w.activate_window();
                            }
                            w.toggle_fullscreen();
                        }
                    });
                }
                HostCommand::RequestPaste => self.input.paste(cx),
                HostCommand::RequestPasteValues => self.input.paste_with_options(cx, true),
                HostCommand::RequestCut => self.input.events.push(Event::Cut),
                _ => (),
            }
        }
        if close && self.editor.can_close() {
            w.defer(cx, |w, _| w.remove_window());
        }
        if !self.input.events.is_empty() {
            w.request_animation_frame();
        }
        let title = self.editor.title();
        if title != self.last_title {
            w.set_window_title(&title);
            self.last_title = title;
        }
        self.surface.borrow_mut().update(out.shapes, w);
        if !self.checking_files
            && let Some(files) = self.editor.files_to_check()
        {
            self.checking_files = true;
            let task = cx.background_executor().spawn(async move { files.read() });
            cx.spawn(async move |view, cx| {
                let (generation, sizes) = task.await;
                let _ = view.update(cx, |v, cx| {
                    v.checking_files = false;
                    v.editor.file_sizes(generation, sizes);
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(panel) = self.editor.take_panel() {
            cx.spawn(async move |view, cx| {
                // show() may re-enter the main run loop. This task holds no
                // borrow on the GPUI app, window or editor until it returns.
                let result = panel.show_async(cx).await;
                let _ = view.update(cx, |v, cx| {
                    v.input.reset_events();
                    v.input.events.push(Event::PointerGone);
                    v.editor.complete_panel(&v.layout, result);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

impl super::input::Input {
    pub(crate) fn run_layout(
        &mut self,
        layout: &crate::controls::CanvasContext,
        editor: &mut editor::App,
        mut raw: FrameInput,
        close: bool,
        trace: bool,
    ) -> crate::controls::DocumentFrame {
        raw.preedit = self.preedit();
        let mut out = crate::controls::DocumentFrame::default();
        let bounds = raw.screen_rect;
        let mut invalidate = false;
        let mut render = |raw: &mut FrameInput, batch: Vec<Event>, editor: &mut editor::App| {
            if trace && !batch.is_empty() {
                let summary: Vec<_> = batch
                    .iter()
                    .filter_map(|e| match e {
                        Event::PointerButton { pos, pressed, .. } => {
                            Some(format!("{}@{pos:?}", if *pressed { "down" } else { "up" }))
                        }
                        Event::PointerMoved(p) => Some(format!("move@{p:?}")),
                        _ => None,
                    })
                    .collect();
                if !summary.is_empty() {
                    eprintln!(
                        "[gpui] {:.3} {}",
                        raw.time.unwrap_or_default(),
                        summary.join(" ")
                    );
                }
            }
            let mut frame = raw.take();
            frame.events = batch;
            frame.screen_rect = bounds;
            if let Some(mods) = frame.events.iter().find_map(|e| match e {
                Event::PointerButton { modifiers, .. } | Event::Key { modifiers, .. } => {
                    Some(*modifiers)
                }
                _ => None,
            }) {
                frame.modifiers = mods;
            }
            let before = editor.layout_key();
            out.append(layout.run(frame, |ctx| editor.draw(ctx)));
            // A subsequent input batch already replaces the display list.
            // Only the last batch can leave earlier controls out of date.
            invalidate = before != editor.layout_key();
        };
        // Do not let a toolbar click save or close the pre-edit state. Opening
        // a dropped file must also never redirect pending text to the new tab.
        let files = std::mem::take(&mut raw.dropped_files);
        for (events, cmd, arg) in self.actions.drain(..) {
            if !events.is_empty() {
                for batch in super::input::batches(events) {
                    render(&mut raw, batch, editor);
                }
            }
            editor.action(layout, &cmd, &arg);
        }
        let finish = close || !files.is_empty();
        if !finish || !self.events.is_empty() {
            for batch in super::input::batches(std::mem::take(&mut self.events)) {
                render(&mut raw, batch, editor);
            }
        }
        if finish {
            raw.dropped_files = files;
            if close {
                raw.close_requested = true;
            }
            render(&mut raw, vec![], editor);
        }
        if invalidate && !editor.panel_active() {
            // Refresh geometry, hit targets and pixels together before GPUI
            // paints. Events, close requests and dropped files were consumed
            // exactly once. An unchanged frame needs no second pass.
            let mut frame = raw.take();
            frame.screen_rect = bounds;
            out.append(layout.run(frame, |ctx| editor.draw(ctx)));
        }
        out
    }
}
