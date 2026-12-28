use super::*;
use std::sync::Arc;

impl App {
    pub(super) fn paste_image(&mut self, ctx: &CanvasContext) {
        let Some(index) = self.current else { return };
        let Some(Event::PasteImage(bytes)) = ctx.input_mut(|input| {
            let i = input
                .events
                .iter()
                .position(|e| matches!(e, Event::PasteImage(_)))?;
            Some(input.events.remove(i))
        }) else {
            return;
        };
        if self.blocked() || self.immersive() || Popup::is_any_open(ctx) {
            return;
        }
        let t = &mut self.tabs[index];
        let picture =
            || Picture::from_clipboard(Arc::unwrap_or_clone(bytes)).context("无法读取剪贴板图片");
        let result = match &mut t.body {
            Body::Word(doc) => {
                picture().and_then(|pic| word::paste_picture(ctx, doc, &mut t.view, pic))
            }
            Body::Slides(deck) => {
                picture().and_then(|pic| slides::paste_picture(ctx, deck, &mut t.view, pic))
            }
            _ => {
                self.say("图片可粘贴到文字文档或演示文稿中", false);
                return;
            }
        };
        match result {
            Ok(()) => t.record(),
            Err(e) => self.say(format!("{e:#}"), true),
        }
        ctx.request_repaint();
    }
}
