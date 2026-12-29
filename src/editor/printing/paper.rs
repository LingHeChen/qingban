use super::*;
use qingban::printing::POINTS_PER_MM;

impl Preview {
    fn image(&mut self, ctx: &CanvasContext, width: f32) -> Result<PictureHandle> {
        // Quantize the texture resolution to avoid decoding the same PDF
        // repeatedly during a window resize. Keep at most one page on the GPU.
        let px = (width * ctx.pixels_per_point()).ceil() as usize;
        let pixels = px.clamp(640, 4096).div_ceil(128) * 128;
        if let Some((w, tex)) = &self.raster
            && *w == pixels
        {
            return Ok(tex.clone());
        }
        let (size, rgba) = self.pdf_page().context("页面尚未生成")?.render(pixels)?;
        let tex = PictureHandle::from_rgba(size, rgba);
        let id = tex.clone();
        self.raster = Some((pixels, tex));
        Ok(id)
    }
    pub(super) fn canvas(&mut self, ui: &mut Pane, r: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, WORK);
        let bottom = Rect::from_min_max(pos2(r.left(), r.bottom() - 46.), r.max);
        let mut space = Rect::from_min_max(r.min, bottom.right_top());
        let [w, h] = self
            .pdf_page()
            .map_or_else(|| self.settings.size(), native::Page::size);
        let size = vec2(w, h);
        let info = self
            .plan
            .as_ref()
            .map_or(String::new(), |p| p.describe(self.page));
        let hint = self.plan.as_ref().and_then(|p| p.hint(self.page));
        let dimensions = format!("{:.0} × {:.0} mm", w / POINTS_PER_MM, h / POINTS_PER_MM);
        let description = if info.is_empty() {
            dimensions
        } else {
            format!("{info}   ·   {dimensions}")
        };
        if self.error.is_none() {
            let max = ((space.width() / 12.) as usize).saturating_sub(3);
            label(
                &p,
                space.center_top() + vec2(0., 19.),
                Align2::CENTER_CENTER,
                truncate(&description, max),
                font(12.),
                SUB,
            );
            space.min.y += 26.;
            if let Some(hint) = hint {
                label(
                    &p,
                    space.center_bottom() - vec2(0., 17.),
                    Align2::CENTER_CENTER,
                    hint,
                    font(12.),
                    SUB,
                );
                space.max.y -= 24.;
            }
        }
        let bounds = (space.size() - Delta::splat(32.)).max(Delta::splat(1.));
        let fit = (bounds.x / size.x).min(bounds.y / size.y).min(3.);
        if let Some((zoom, restore_fit)) = ui.gesture_view(
            space,
            self.zoom.unwrap_or(fit),
            self.zoom.is_none(),
            0.12,
            4.,
        ) {
            self.zoom = (!restore_fit).then_some(zoom);
            ui.ctx().request_repaint();
        }
        let scale = self.zoom.unwrap_or(fit);
        self.navigation(ui, bottom, scale);
        if self.pdf_page().is_some() && self.error.is_none() {
            match self.image(ui.ctx(), size.x * scale) {
                Ok(tex) => {
                    let mut area = sub(ui, space, "print-paper");
                    let sz = size * scale;
                    let content = (sz + Delta::splat(30.)).max(space.size());
                    Scroller::both()
                        .id_salt(("preview-scroll", self.page))
                        .zoom_anchor(scale, (content - sz) * 0.5)
                        .auto_shrink([false, false])
                        .show(&mut area, |u| {
                            let (full, _) = u.allocate_exact_size(content, Interaction::hover());
                            let paper = Rect::from_center_size(full.center(), sz);
                            let p = u.painter();
                            p.rect_filled(
                                paper.translate(vec2(0., 2.)).expand(1.),
                                1,
                                Ink::from_black_alpha(9),
                            );
                            p.rect_filled(paper.expand(1.), 1, pair(0xdce0e2, 0x363e41));
                            p.rect_filled(paper, 0, PAPER);
                            p.image(&tex, paper);
                        });
                    let step = ui.page_turn("print-preview", space, content.x <= space.width());
                    if step != 0 {
                        self.go(self.page.saturating_add_signed(step as isize));
                        ui.ctx().request_repaint();
                    }
                    return;
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if let Some(e) = &self.error {
            let g = p.layout(e.clone(), font(14.), TEXT, (space.width() - 62.).min(440.));
            let center = space.center();
            label(
                &p,
                center - vec2(0., g.size().y * 0.5 + 22.),
                Align2::CENTER_CENTER,
                "暂时无法预览",
                heavy(17.),
                INK,
            );
            p.paragraph(center - vec2(g.size().x * 0.5, g.size().y * 0.5 - 10.), g);
        } else if let Some((read, goal)) =
            self.plan.as_ref().and_then(|p| p.seek_progress(self.page))
        {
            let c = space.center();
            label(
                &p,
                c - vec2(0., 22.),
                Align2::CENTER_CENTER,
                format!("正在定位第 {goal} 行"),
                font(14.),
                TEXT,
            );
            let bar = Rect::from_center_size(c, vec2(220., 4.));
            p.rect_filled(bar, 2, LINE);
            p.rect_filled(
                Rect::from_min_size(
                    bar.min,
                    vec2(bar.width() * read as f32 / goal as f32, bar.height()),
                ),
                2,
                GREEN,
            );
            label(
                &p,
                c + vec2(0., 22.),
                Align2::CENTER_CENTER,
                format!("已索引 {read} 行"),
                font(12.),
                SUB,
            );
        } else {
            label(
                &p,
                space.center(),
                Align2::CENTER_CENTER,
                if self.plan.is_some() {
                    "正在生成页面…"
                } else {
                    "正在分页…"
                },
                font(14.),
                SUB,
            );
        }
    }

    fn navigation(&mut self, ui: &mut Pane, r: Rect, scale: f32) {
        let total = self.total();
        let busy = self.outputting();
        ui.painter().rect_filled(r, 0, WHITE);
        line(ui.painter(), r.left_top(), r.right_top(), LINE);
        let mut u = strip(ui, r.shrink2(vec2(14., 0.)), "preview-nav");
        if button(
            &mut u,
            Icon::Left,
            "上一页   ←",
            false,
            self.page > 0 && !busy,
        ) {
            self.go(self.page - 1)
        }
        let width = if total > 9999 { 75. } else { 50. };
        let entry = u.add_enabled(
            !busy && total > 0,
            TextField::singleline(&mut self.page_entry)
                .id_salt("page-number")
                .char_limit(12)
                .desired_width(width)
                .min_size(vec2(width, 27.))
                .margin(Margin::symmetric(3, 3))
                .vertical_align(Align::Center)
                .horizontal_align(Align::Center)
                .font(font(13.)),
        );
        if entry.lost_focus() {
            let number = self
                .page_entry
                .trim()
                .parse::<usize>()
                .unwrap_or(self.page + 1);
            self.go(number.saturating_sub(1));
        }
        u.label(
            Caption::new(if total == 0 {
                "/  –".to_owned()
            } else {
                format!("/  {total}")
            })
            .size(13.)
            .color(TEXT),
        );
        if button(
            &mut u,
            Icon::Right,
            "下一页   →",
            false,
            self.page + 1 < total && !busy,
        ) {
            self.go(self.page + 1)
        }
        let mut z = strip(
            ui,
            Rect::from_min_max(r.right_top() - vec2(192., 0.), r.max - vec2(13., 0.)),
            "print-zoom",
        );
        if button(&mut z, Icon::Minus, "缩小预览", false, scale > 0.12) {
            self.zoom = Some((scale / 1.2).max(0.12))
        }
        let (at, res) = z.allocate_exact_size(vec2(54., 29.), Interaction::click());
        if res.hovered() {
            z.painter().rect_filled(at, 4, HOVER);
        }
        if res.on_hover_text("原始大小").clicked() {
            self.zoom = Some(1.)
        }
        label(
            z.painter(),
            at.center(),
            Align2::CENTER_CENTER,
            format!("{:.0}%", scale * 100.),
            font(13.),
            TEXT,
        );
        if button(&mut z, Icon::Plus, "放大预览", false, scale < 4.) {
            self.zoom = Some((scale * 1.2).clamp(0.12, 4.))
        }
        sep(&mut z);
        if button(
            &mut z,
            Icon::Fit,
            "适合窗口   ⌘0",
            self.zoom.is_none(),
            true,
        ) {
            self.zoom = None
        }
    }
}
