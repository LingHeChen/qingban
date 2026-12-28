//! Drill down without changing the source sheet, its filters or its selection.
//! Keep the extracted workbook off the tab strip until explicitly accepted.
use super::*;
use qingban::office::formula::FormulaReport;

struct Preview {
    values: Book,
    count: usize,
    first: usize,
    formula: FormulaReport,
}

pub(in crate::editor::grid) struct Dialog {
    sheet: usize,
    at: Coord,
    version: Option<(u64, usize)>,
    progress: Arc<Progress>,
    task: Option<JoinHandle<Result<Preview>>>,
    ready: Option<Result<Preview>>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}

pub(in crate::editor::grid) fn eligible(at: Coord, sh: &Sheet) -> bool {
    sh.pivot_link().is_some_and(|link| {
        at.0 > 0
            && at.0 <= link.last.0
            && at.1 > 0
            && at.1 <= link.last.1
            && sh.ready(at.0)
            && !sh.input(at).is_empty()
    })
}

pub(in crate::editor::grid) fn open(v: &mut View, book: &Book, at: Coord) {
    if !eligible(at, &book.sheets[v.index])
        || v.grid.preparing()
        || v.grid.editing_cell()
        || v.grid.filter.busy()
    {
        v.message("请先结束编辑，再选择透视汇总中的数值");
        return;
    }
    v.find.pause();
    v.grid.reset();
    v.grid.details = Some(Box::new(Dialog {
        sheet: v.index,
        at,
        version: None,
        progress: Default::default(),
        task: None,
        ready: None,
    }));
}

impl Dialog {
    #[cfg(test)]
    pub(in crate::editor::grid) fn finished(&self) -> bool {
        self.ready.is_some()
    }

    fn tick(&mut self, ctx: &CanvasContext, book: &Book, spec: Pivot) {
        if self.ready.is_some() {
            return;
        }
        if self.task.is_none() {
            let progress = self.progress.clone();
            let book = book.clone();
            let sheet = self.sheet;
            let at = self.at;
            match std::thread::Builder::new()
                .name("pivot-detail".into())
                .spawn(move || {
                    let rows = book.pivot_detail_rows(sheet, at, &progress)?;
                    let offset = usize::from(spec.header);
                    let first = rows[offset];
                    let count = rows.len() - offset;
                    let (values, formula) = book.pivot_detail_book(spec, &rows, &progress)?;
                    Ok(Preview {
                        values,
                        count,
                        first,
                        formula,
                    })
                }) {
                Ok(task) => self.task = Some(task),
                Err(e) => {
                    self.ready = Some(Err(e.into()));
                    return;
                }
            }
        }
        if let Some(task) = self.task.take_if(|h| h.is_finished()) {
            self.ready = Some(
                task.join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("未能完成明细提取"))),
            );
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn preview(&self, u: &mut Pane) {
        let p = match &self.ready {
            None => {
                let scanned = self.progress.rows.load(Relaxed);
                let text = if scanned == 0 {
                    "正在核对数据和汇总结果…".to_owned()
                } else {
                    format!("正在核对并准备明细，已处理 {scanned} 行…")
                };
                u.label(Caption::new(text).size(13.).color(SUB));
                return;
            }
            Some(Err(e)) => {
                u.label(Caption::new(format!("{e:#}")).size(13.5).color(RED));
                return;
            }
            Some(Ok(p)) => p,
        };
        let sheet = &p.values.sheets[p.values.active];
        let last = sheet.view_extent().1.min(4);
        u.label(
            Caption::new(format!("共 {} 条明细  ·  首列为来源工作表行号", p.count))
                .font(heavy(13.))
                .color(GREEN),
        );
        u.add_space(4.);
        let n = p.count.min(5) + 1;
        let width = u.available_width();
        let cw = width / (last + 1) as f32;
        let height = 28.;
        let start = u
            .allocate_exact_size(vec2(width, height * n as f32), Interaction::hover())
            .0
            .min;
        let brush = u.painter().clone();
        for row in 0..n {
            let origin = start + vec2(0., row as f32 * height);
            if row % 2 == 0 {
                brush.rect_filled(
                    Rect::from_min_size(origin, vec2(width, height)),
                    3,
                    if row == 0 { MINT } else { PALE },
                );
            }
            for col in 0..=last {
                let rect =
                    Rect::from_min_size(origin + vec2(col as f32 * cw, 0.), vec2(cw, height));
                let value = sheet.literal_text((row, col));
                let line = truncate(&value, 50).replace(['\t', '\r', '\n'], " ");
                label(
                    &brush.with_clip_rect(rect.shrink(3.)),
                    rect.left_center() + vec2(7., 0.),
                    Align2::LEFT_CENTER,
                    &line,
                    if row == 0 { heavy(12.5) } else { font(12.5) },
                    if row == 0 { GREEN } else { TEXT },
                );
            }
        }
        if p.formula.needs_review() {
            u.label(
                Caption::new(format!(
                    "明细中有 {} 处公式缓存、{} 处计算异常，打开后请核对。",
                    p.formula.cached, p.formula.unavailable
                ))
                .size(12.5)
                .color(RED),
            );
        }
        u.label(
            Caption::new("仅提取源范围的可见行列，保留分组内的非数字记录。明细为独立数值快照。")
                .size(12.5)
                .color(SUB),
        );
    }
}

pub(in crate::editor::grid) fn poll(ctx: &CanvasContext, tab: &mut Tab) -> Option<Book> {
    let mut d = tab.view.grid.details.take()?;
    let Body::Sheet(b) = &tab.body else {
        return None;
    };
    let version = (tab.serial, tab.at);
    if d.sheet != tab.view.index || *d.version.get_or_insert(version) != version {
        tab.view.message("工作簿已变化，请重新查看明细");
        return None;
    }
    let link = b.sheets[d.sheet].pivot_link()?;
    let spec = link.spec;
    let origin = b.sheets.get(spec.sheet)?;
    let (mut close, mut jump, mut open) = (false, false, false);
    d.tick(ctx, b, spec);
    let r = Modal::new(Id::new(("pivot-detail", tab.id, d.sheet)))
        .backdrop_color(Ink::from_black_alpha(48))
        .frame(Frame::new().fill(WHITE).corner_radius(12).inner_margin(20))
        .show(ctx, |u| {
            u.set_width(588.);
            u.spacing_mut().item_spacing = vec2(9., 7.);
            u.horizontal(|u| {
                u.label(Caption::new("汇总明细").font(heavy(18.)));
                u.label(
                    Caption::new(format!(
                        "{}   ·   来自 {}",
                        address(d.at),
                        truncate(&origin.name, 21)
                    ))
                    .size(13.)
                    .color(SUB),
                );
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    close = tool(u, Icon::Close, "关闭");
                });
            });
            d.preview(u);
            u.horizontal(|u| {
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    if matches!(d.ready, Some(Ok(_))) {
                        open = action(u, None, "打开明细工作簿", true);
                        jump = action(u, None, "定位首条记录", false);
                    }
                    close |= action(u, None, "取消", false);
                });
            });
        });
    if close || r.should_close() {
        ctx.request_repaint();
    } else if (jump || open)
        && let Some(Ok(p)) = d.ready.take()
    {
        ctx.request_repaint();
        if open {
            return Some(p.values);
        }
        let v = &mut tab.view;
        v.sheet_places.insert(v.index, v.grid.physical(v.grid.at));
        v.goto(spec.sheet);
        v.find.stale = true;
        v.grid = Default::default();
        v.grid.select((p.first, spec.value));
    } else {
        tab.view.grid.details = Some(d);
    }
    None
}
