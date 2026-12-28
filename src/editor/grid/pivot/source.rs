use super::*;

pub(super) struct Pick {
    sheet: usize,
    area: String,
    follow: bool,
    error: Option<String>,
}
impl Pick {
    pub(super) fn new(dialog: &Dialog, sh: &Sheet) -> Self {
        let req = dialog.request;
        let (lo, mut hi) = req.range;
        let follow = hi.0 == ROWS - 1;
        if follow && sh.complete() {
            hi.0 = sh.view_extent().0.max(lo.0);
        }
        Self {
            sheet: req.sheet,
            area: format!("{}:{}", address(lo), address(hi)),
            follow,
            error: None,
        }
    }
    fn submit(&self, b: &Book, d: &mut Dialog) -> Result<()> {
        let sheet = b.sheets.get(self.sheet).context("请重新选择数据源")?;
        ensure!(
            !sheet.hidden && Some(self.sheet) != d.target,
            "请选择可见的来源工作表"
        );
        let (a, b) = self
            .area
            .split_once([':', '：'])
            .context("请输入一个连续区域，如 A1:F1200")?;
        let lo = parse_address(a.trim()).context("起始地址无效")?;
        let mut hi = parse_address(b.trim()).context("结束地址无效")?;
        ensure!(lo.0 <= hi.0 && lo.1 <= hi.1, "请从左上角填到右下角");
        let fixed_end = hi.0;
        if self.follow {
            hi.0 = ROWS - 1;
        }
        let columns: Vec<_> = (lo.1..=hi.1).filter(|&c| !sheet.column_hidden(c)).collect();
        let &first = columns.first().context("范围内没有可见列")?;
        let req = &mut d.request;
        req.sheet = self.sheet;
        req.range = (lo, hi);
        if !columns.contains(&req.group) {
            req.group = first;
        }
        if !columns.contains(&req.value) {
            req.value = *columns.last().unwrap();
        }
        req.split = req
            .split
            .filter(|&c| c != req.group && columns.contains(&c));
        d.columns = columns;
        d.fixed_end = fixed_end;
        d.invalidate();
        Ok(())
    }
}

impl Dialog {
    pub(super) fn edit_source(&mut self, u: &mut Pane, book: &Book) {
        let Some(mut source) = self.source.take() else {
            return;
        };
        u.set_width(460.);
        u.spacing_mut().item_spacing = vec2(10., 10.);
        u.label(Caption::new("更改汇总范围").font(heavy(18.)));
        u.horizontal(|u| {
            u.label("来源工作表");
            let current = truncate(&book.sheets[source.sheet].name, 20);
            if self.target.is_some() {
                Choice::from_id_salt("pivot-source")
                    .selected_text(current)
                    .width(307.)
                    .height(228.)
                    .show_ui(u, |u| {
                        for (i, sh) in book.sheets.iter().enumerate() {
                            if !sh.hidden && self.target != Some(i) {
                                u.selectable_value(&mut source.sheet, i, sh.name.clone());
                            }
                        }
                    });
            } else {
                u.label(Caption::new(current).color(INK));
            }
        });
        u.horizontal(|u| {
            u.label("单元格范围");
            let field = TextField::singleline(&mut source.area)
                .char_limit(40)
                .hint_text("例如 A1:F1200")
                .desired_width(307.)
                .show(u);
            menus::text(&field, &source.area);
        });
        u.checkbox(&mut source.follow, "自动延伸到末行，包含后续新增记录");
        u.label(
            Caption::new("只汇总可见行列。更改范围后，请在预览中核对字段。")
                .color(SUB)
                .size(12.5),
        );
        if let Some(error) = &source.error {
            u.label(Caption::new(error).color(RED).size(13.));
        }
        let mut submit = false;
        let mut cancel = false;
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            submit = action(u, None, "预览汇总", true);
            cancel = action(u, None, "返回", false);
        });
        if submit || cancel {
            u.memory_mut(|m| m.stop_text_input());
            u.ctx().request_repaint();
        }
        if submit {
            if let Err(e) = source.submit(book, self) {
                source.error = Some(e.to_string());
                self.source = Some(source);
            }
        } else if !cancel {
            self.source = Some(source);
        }
    }
}
