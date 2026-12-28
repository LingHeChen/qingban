//! Thumbnail operations keep native pages (including annotations and any
//! unsaved rotations) intact. One gesture produces one history entry.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Selection {
    ids: BTreeSet<usize>,
    anchor: Option<usize>,
    dragging: Option<usize>,
    cancelled: bool,
    pub(super) deleting: bool,
    skip_reveal: bool,
}

impl Selection {
    pub(super) fn multiple(&self) -> bool {
        self.ids.len() > 1
    }
    pub(super) fn count(&self) -> usize {
        self.ids.len().max(1)
    }
    fn selected(&self, i: usize, active: usize) -> bool {
        self.ids.contains(&i) || active == i
    }
    pub(super) fn list(&self, active: usize) -> BTreeSet<usize> {
        let mut ids = self.ids.clone();
        ids.insert(active);
        ids
    }
    pub(super) fn range(&self, active: usize) -> String {
        page_range(&self.list(active))
    }
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

fn choose(v: &mut View, active: usize, anchor: usize, ids: BTreeSet<usize>, reveal: bool) {
    v.goto(active);
    if ids.len() > 1 {
        v.pdf.pages.anchor = Some(anchor);
        v.pdf.pages.ids = ids;
    }
    v.pdf.pages.skip_reveal = !reveal;
}

fn pick(d: &Pdf, v: &mut View, index: usize, mods: Modifiers) {
    if !mods.shift && !mods.command {
        if index != v.index {
            links::visit(d, v, links::Destination::Page(index, None));
            v.pdf.pages.skip_reveal = true;
        } else {
            v.pdf.pages.reset();
        }
        return;
    }
    let mut ids = v.pdf.pages.list(v.index);
    if mods.shift {
        let anchor = v.pdf.pages.anchor.unwrap_or(v.index);
        if !mods.command {
            ids.clear();
        }
        ids.extend(anchor.min(index)..=anchor.max(index));
        choose(v, index, anchor, ids, false);
    } else {
        let active = if ids.len() > 1 && ids.remove(&index) {
            if v.index == index {
                *ids.last().unwrap()
            } else {
                v.index
            }
        } else {
            ids.insert(index);
            index
        };
        choose(v, active, active, ids, false);
    }
}

fn reorder(d: &mut Pdf, v: &mut View, ids: &BTreeSet<usize>, order: Vec<usize>) {
    if order.iter().copied().eq(0..d.pages.len()) {
        return;
    }
    let active = order.iter().position(|&i| i == v.index).unwrap();
    let selected = order
        .iter()
        .enumerate()
        .filter_map(|(i, old)| ids.contains(old).then_some(i))
        .collect();
    let mut source: Vec<_> = std::mem::take(&mut d.pages).into_iter().map(Some).collect();
    d.pages = order
        .into_iter()
        .map(|old| source[old].take().unwrap())
        .collect();
    choose(v, active, active, selected, true);
    v.edit();
}

fn remove(d: &mut Pdf, v: &mut View, ids: &BTreeSet<usize>) {
    if ids.len() >= d.pages.len() {
        v.message("至少保留一页 PDF");
        return;
    }
    let mut index = 0;
    d.pages.retain(|_| {
        let keep = !ids.contains(&index);
        index += 1;
        keep
    });
    v.goto((*ids.first().unwrap()).min(d.pages.len() - 1));
    v.edit();
}

fn page_range(ids: &BTreeSet<usize>) -> String {
    let mut pages = Vec::new();
    let mut iter = ids.iter().copied().peekable();
    while let Some(first) = iter.next() {
        let mut last = first;
        while iter.next_if_eq(&(last + 1)).is_some() {
            last += 1;
        }
        pages.push(if first == last {
            (first + 1).to_string()
        } else {
            format!("{}-{}", first + 1, last + 1)
        });
    }
    pages.join(", ")
}

pub(super) fn apply(d: &mut Pdf, v: &mut View, which: PageAction) -> Result<()> {
    use PageAction::*;
    ensure!(d.editable(), "此 PDF 限制编辑");
    ensure!(
        !matches!(which, Duplicate | Delete) || !d.has_form_hint(),
        "复制或删除页面可能使交互字段失效，已保留表单"
    );
    v.pdf.check_placement()?;
    let ids = v.pdf.pages.list(v.index);
    let n = d.pages.len();
    let last = *ids.last().context("请先选择页面")?;
    ensure!(last < n, "页面已变化，请重新选择");
    match which {
        Rotate | RotateBack => {
            v.pdf.editor.clear();
            v.pdf.selection = Default::default();
            for &i in &ids {
                for _ in 0..if matches!(which, Rotate) { 1 } else { 3 } {
                    d.pages[i].rotate();
                }
            }
            v.jump = true;
            v.edit();
        }
        MoveTo(slot) => {
            let slot = slot.min(n);
            let at = slot - ids.range(..slot).count();
            let mut order: Vec<_> = (0..n).filter(|i| !ids.contains(i)).collect();
            order.splice(at..at, ids.iter().copied());
            reorder(d, v, &ids, order);
        }
        Earlier | Later => {
            let mut order: Vec<_> = (0..n).collect();
            if matches!(which, Later) {
                for &i in ids.iter().rev() {
                    if i + 1 < n && !ids.contains(&order[i + 1]) {
                        order.swap(i, i + 1);
                    }
                }
            } else {
                for &i in &ids {
                    if i > 0 && !ids.contains(&order[i - 1]) {
                        order.swap(i, i - 1);
                    }
                }
            }
            reorder(d, v, &ids, order);
        }
        Duplicate => {
            ensure!(n + ids.len() <= 50_000, "复制后页数将超过 50000 页");
            ensure!(
                ids.iter().all(|&i| d.pages[i].copyable()),
                "所选页面限制复制"
            );
            let copies: Vec<_> = ids.iter().map(|&i| d.pages[i].clone()).collect();
            let start = last + 1;
            d.pages.splice(start..start, copies);
            choose(v, start, start, (start..start + ids.len()).collect(), true);
            v.edit();
        }
        Delete => {
            ensure!(ids.len() < n, "至少保留一页 PDF");
            if ids.len() > 1 {
                v.pdf.pages.deleting = true;
            } else {
                remove(d, v, &ids);
            }
        }
        Extract => {
            ensure!(
                ids.iter().all(|&i| d.pages[i].copyable()),
                "所选页面限制提取"
            );
            let range = page_range(&ids);
            let limit = qingban::printing::MAX_OUTPUT_PAGES;
            ensure!(
                ids.len() <= limit && range.len() <= 4096,
                "所选范围过长，每次最多提取 {limit} 页，请分段提取"
            );
            v.pdf.extract = Some(extract::Dialog::new(range));
        }
        _ => unreachable!(),
    }
    if v.changed {
        v.rendered.clear();
    }
    Ok(())
}

pub(super) fn confirm(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let mut confirm = false;
    let mut cancel = false;
    let ids = v.pdf.pages.list(v.index);
    let modal = Modal::new(Id::new("pdf-delete-pages"))
        .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
        .show(ctx, |u| {
            u.set_width(324.);
            u.label(Caption::new(format!("删除所选 {} 页？", ids.len())).font(heavy(16.)));
            u.add_space(7.);
            u.add(
                Label::new(
                    Caption::new(format!(
                        "将删除第 {} 页。可撤销，另存为新 PDF 后保留原件。",
                        truncate(&page_range(&ids), 72)
                    ))
                    .size(13.)
                    .color(SUB),
                )
                .wrap(),
            );
            u.add_space(10.);
            u.horizontal(|u| {
                confirm = action(u, None, "确认删除", false);
                cancel = action(u, None, "取消", false);
            });
        });
    if confirm || cancel || modal.should_close() {
        v.pdf.pages.deleting = false;
        if confirm && d.editable() && !v.pdf.has_pending() && !v.pdf.has_note_input() {
            remove(d, v, &ids);
            v.rendered.clear();
        }
        ctx.request_repaint();
    }
}

pub(super) fn can_step(d: &Pdf, v: &View, down: bool) -> bool {
    let n = d.pages.len();
    if v.pdf.pages.multiple() {
        let count = v.pdf.pages.count();
        if down {
            v.pdf
                .pages
                .ids
                .first()
                .is_some_and(|&i| i < n.saturating_sub(count))
        } else {
            v.pdf.pages.ids.last().is_some_and(|&i| i >= count)
        }
    } else if down {
        v.index + 1 < n
    } else {
        v.index > 0
    }
}

fn menu(ui: &mut Pane, d: &Pdf, v: &View) -> Option<PageAction> {
    use PageAction::*;
    let count = v.pdf.pages.count();
    let mut next = None;
    for (label, action, enabled) in [
        ("顺时针旋转所选页", Rotate, true),
        ("逆时针旋转所选页", RotateBack, true),
        ("上移所选页", Earlier, can_step(d, v, false)),
        ("下移所选页", Later, can_step(d, v, true)),
        ("复制所选页", Duplicate, d.pages.len() + count <= 50_000),
        ("提取所选页…", Extract, true),
        (
            "所选页转图片…",
            ExportImages,
            d.printable() && d.pages[v.index].copyable(),
        ),
        ("页面裁边…", Trim, d.pages[v.index].copyable()),
        ("水印…", Watermark, d.pages[v.index].copyable()),
        ("页眉页脚与页码…", PageNumber, d.pages[v.index].copyable()),
        ("删除所选页…", Delete, count < d.pages.len()),
    ] {
        if matches!(action, Earlier | Duplicate | Delete) {
            ui.separator();
        }
        if menus::item(ui, label, "", enabled) {
            next = Some(action);
        }
    }
    next
}

pub(super) fn toolbar(ui: &mut Pane, d: &mut Pdf, v: &mut View, cmd: &mut Command) {
    let mut next = None;
    let name = format!("已选 {} 页", v.pdf.pages.count());
    edit::dropdown_width(ui, &name, 190., |u| next = menu(u, d, v));
    if ui.clip_rect().width() > 740. {
        if action(ui, Some(Icon::Rotate), "旋转", false) {
            next = Some(PageAction::Rotate);
        }
        if action(ui, Some(Icon::Extract), "提取", false) {
            next = Some(PageAction::Extract);
        }
        if ui.available_width() >= 158.
            && d.printable()
            && d.pages[v.index].copyable()
            && action(ui, Some(Icon::Image), "转图片", false)
        {
            next = Some(PageAction::ExportImages);
        }
        if button(
            ui,
            Icon::Trash,
            "删除所选页",
            false,
            v.pdf.pages.count() < d.pages.len(),
        ) {
            next = Some(PageAction::Delete);
        }
    }
    if tool(ui, Icon::Close, "取消多选   Esc") {
        v.pdf.pages.reset();
    }
    if let Some(act) = next {
        page_action(ui.ctx(), d, v, cmd, act);
    }
}

pub(super) fn keys(ui: &Pane, d: &mut Pdf, v: &mut View, cmd: &mut Command) {
    if !ui.is_enabled()
        || Popup::is_any_open(ui.ctx())
        || ui.ctx().wants_keyboard_input()
        || v.find.focused(ui.ctx())
    {
        return;
    }
    let key = |m, k| ui.input_mut(|i| i.consume_key(m, k));
    if v.pdf.pages.dragging.is_some() {
        return;
    }
    if key(Modifiers::NONE, Key::Escape) {
        v.pdf.pages.reset();
    } else if key(Modifiers::COMMAND, Key::A) {
        v.pdf.pages.ids = (0..d.pages.len()).collect();
    } else if key(Modifiers::NONE, Key::Delete) || key(Modifiers::NONE, Key::Backspace) {
        page_action(ui.ctx(), d, v, cmd, PageAction::Delete);
    } else if key(Modifiers::COMMAND, Key::D) {
        page_action(ui.ctx(), d, v, cmd, PageAction::Duplicate);
    }
}

/// The source thumbnail may be virtualized away during edge scrolling.
/// Its stable id still owns the drag until release.
fn drag(ui: &Pane, hit: &Hit, d: &Pdf, v: &mut View, i: usize) -> Option<PageAction> {
    if !hit.dragged() && !hit.drag_stopped() {
        if v.pdf.pages.dragging == Some(i) {
            v.pdf.pages.dragging = None;
        }
        return None;
    }
    if hit.drag_started_by(PointerButton::Primary)
        || hit.drag_stopped() && v.pdf.pages.dragging.is_none()
    {
        v.pdf.pages.cancelled = false;
        v.pdf.pages.dragging = Some(i);
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        v.pdf.pages.cancelled = true;
    }
    if v.pdf.pages.dragging != Some(i) {
        return None;
    }
    if hit.drag_stopped() {
        v.pdf.pages.dragging = None;
    }
    if v.pdf.pages.cancelled {
        return None;
    }
    let pos = hit.interact_pointer_pos()?;
    let rail = ui.clip_rect();
    if rail.height() <= 2. || !rail.expand(8.).contains(pos) {
        return None;
    }
    let step = hit.rect.height() + ui.spacing().item_spacing.y;
    let origin = hit.rect.top() - step * i as f32;
    let slot = (((pos.y - origin) / step).round() as usize).min(d.pages.len());
    if hit.drag_stopped() {
        return rail.contains(pos).then_some(PageAction::MoveTo(slot));
    }
    let y = (origin + slot as f32 * step).clamp(rail.top() + 1., rail.bottom() - 1.);
    ui.painter().line_segment(
        [pos2(rail.left(), y), pos2(rail.right(), y)],
        Stroke::new(2., GREEN),
    );
    ui.ctx().set_cursor_icon(Cursor::Grabbing);
    if pos.y < rail.top() + 16. || pos.y > rail.bottom() - 16. {
        ui.scroll_to_rect(Rect::from_center_size(pos, vec2(1., 36.)), None);
        ui.ctx().request_repaint();
    }
    None
}

pub(super) fn rail(ui: &mut Pane, d: &mut Pdf, v: &mut View, r: &mut Rect, cmd: &mut Command) {
    let w = if r.width() > 960. { 174. } else { 144. };
    let a = Rect::from_min_size(r.min, vec2(w, r.height()));
    r.min.x += w;
    let mut area = a;
    area.max.y -= 44.;
    ui.painter().rect_filled(a, 0, WHITE);
    line(ui.painter(), a.right_top(), a.right_bottom(), LINE);
    if navigation::rail(ui, d, v, &mut area) {
        v.pdf.pages.reset();
        return;
    }
    let mut thumbs = sub(ui, area.shrink2(vec2(9., 0.)), "pages");
    let height = w * 1.04;
    let quick = v.pdf.flow.quick()
        || v.pdf.pages.dragging.is_some()
        || ui.input(|i| {
            i.scroll.y.abs() > height * 0.5
                && i.pointer.interact_pos().is_some_and(|p| area.contains(p))
        });
    let mut scroll = Scroller::vertical().id_salt("thumbs");
    let skip = std::mem::take(&mut v.pdf.pages.skip_reveal);
    if (v.jump || v.pdf.flow.sync_sidebar) && !skip {
        scroll = scroll.vertical_scroll_offset(
            ((height + thumbs.spacing().item_spacing.y) * v.index as f32 - area.height() * 0.33)
                .max(0.),
        )
    }
    let mut action = None;
    let id = thumbs.id().with("pdf-thumb");
    let writable =
        d.editable() && v.pdf.signature.is_none() && !v.pdf.has_note_input() && !v.pdf.adding;
    let multi = writable && !v.pdf.editor.active && !v.pdf.notes;
    if !multi {
        v.pdf.pages.dragging = None;
    }
    let mut click = None;
    scroll.show_rows(&mut thumbs, height, d.pages.len(), |u, range| {
        let origin = u.min_rect().min;
        let step = height + u.spacing().item_spacing.y;
        let visible = range.clone();
        for i in range {
            let (bounds, _) = u.allocate_exact_size(vec2(w - 18., height), Interaction::hover());
            let resp = u.interact(bounds, id.with(i), Interaction::click_and_drag());
            let [pw, ph] = d.pages[i].size();
            let scale = ((height - 44.) / ph).min((w - 52.) / pw);
            let page = Rect::from_center_size(bounds.center() - vec2(0., 6.), vec2(pw, ph) * scale);
            let sel = v.pdf.pages.selected(i, v.index);
            if sel && v.pdf.pages.multiple() {
                u.painter().rect_filled(bounds.shrink(1.), 5, MINT);
            }
            if quick && !v.rendered.contains_key(&(i, 210)) {
                u.painter().rect_filled(page, 1, HOVER);
                label(
                    u.painter(),
                    page.center(),
                    Align2::CENTER_CENTER,
                    i + 1,
                    heavy(18.),
                    SUB,
                );
                u.ctx().request_repaint_after(Duration::from_millis(48));
            } else {
                render(u, d, v, i, page, true);
            }
            u.painter().rect_stroke(
                page.expand(2.),
                3,
                Stroke::new(
                    if sel { 1.8_f32 } else { 1.0_f32 },
                    if sel {
                        GREEN
                    } else if resp.hovered() {
                        SUB
                    } else {
                        LINE
                    },
                ),
                StrokeKind::Outside,
            );
            label(
                u.painter(),
                bounds.center_bottom() - vec2(0., 8.),
                Align2::CENTER_CENTER,
                i + 1,
                font(12.),
                if sel { GREEN } else { SUB },
            );
            if sel && v.pdf.pages.multiple() {
                menus::show(&resp, |m| {
                    if let Some(choice) = menu(m, d, v) {
                        action = Some((i, choice));
                    }
                });
            } else if let Some(choice) = page_menu(&resp, d, i, None) {
                action = Some((i, choice));
            }
            if resp.on_hover_cursor(Cursor::PointingHand).clicked() {
                click = Some((
                    i,
                    if multi {
                        u.input(|input| input.modifiers)
                    } else {
                        Modifiers::NONE
                    },
                ));
            }
            if multi && resp.hovered() && !resp.dragged() {
                resp.on_hover_text(shortcut("拖动调整页序 · ⌘点选多页 · Shift 连选"));
            }
            if multi && let Some(move_to) = drag(u, &resp, d, v, i) {
                action = Some((i, move_to));
            }
        }
        if multi
            && let Some(i) = v.pdf.pages.dragging
            && !visible.contains(&i)
        {
            let bounds =
                Rect::from_min_size(origin + vec2(0., step * i as f32), vec2(w - 18., height));
            let resp = u.interact(bounds, id.with(i), Interaction::click_and_drag());
            if let Some(move_to) = drag(u, &resp, d, v, i) {
                action = Some((i, move_to));
            }
        }
    });
    if let Some((i, choice)) = action
        && content::flush(d, v)
    {
        if !v.pdf.pages.selected(i, v.index) {
            v.goto(i);
        }
        page_action(ui.ctx(), d, v, cmd, choice);
    } else if let Some((i, mods)) = click
        && content::flush(d, v)
    {
        pick(d, v, i, mods);
    }
    line(ui.painter(), area.left_bottom(), area.right_bottom(), LINE);
    let mut row = strip(
        ui,
        Rect::from_min_max(area.left_bottom() + vec2((w - 96.) / 2., 0.), a.max),
        "reorder",
    );
    let count = v.pdf.pages.count();
    for (icon, tip, enabled, act) in [
        (
            Icon::Up,
            "上移一页",
            can_step(d, v, false),
            PageAction::Earlier,
        ),
        (
            Icon::Down,
            "下移一页",
            can_step(d, v, true),
            PageAction::Later,
        ),
        (
            Icon::Duplicate,
            if count > 1 {
                "复制所选页"
            } else {
                "复制本页"
            },
            d.pages.len() + count <= 50_000 && d.pages[v.index].copyable(),
            PageAction::Duplicate,
        ),
    ] {
        if button(&mut row, icon, tip, false, writable && enabled) {
            page_action(ui.ctx(), d, v, cmd, act);
        }
    }
}
