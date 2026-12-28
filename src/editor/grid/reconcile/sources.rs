use super::*;

pub(super) fn heading(sh: &Sheet, header: usize, column: usize) -> Option<String> {
    if !sh.ready(header) || sh.is_formula((header, column)) {
        return None;
    }
    let value = sh.literal_text((header, column));
    let text = value.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl Fields {
    pub(super) fn new(sheet: &Sheet, index: usize, key: usize) -> Self {
        let header = filter::suggest_header(sheet);
        let max = sheet.view_extent().1;
        let key = if key <= max { key } else { 0 };
        let value = (0..=max.min(63))
            .filter(|&c| c != key)
            .find(|&c| {
                heading(sheet, header, c)
                    .is_some_and(|h| h.contains("金额") || h.eq_ignore_ascii_case("amount"))
            })
            .or_else(|| (max > 0).then_some(usize::from(key == 0)));
        Self {
            sheet: index,
            header: (header + 1).to_string(),
            key,
            value,
        }
    }
    pub(super) fn row(&self) -> Option<usize> {
        self.header
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|r| (1..=ROWS).contains(r))
            .map(|r| r - 1)
    }
    pub(super) fn side(&self, mode: Mode) -> Result<Side> {
        let header = self.row().context("请填写有效的表头行号")?;
        let value = if mode == Mode::Key {
            None
        } else {
            let c = self.value.context("请选择两侧的核对列")?;
            ensure!(c != self.key, "编号列和核对列不能相同");
            Some(c)
        };
        Ok(Side {
            sheet: self.sheet,
            header,
            key: self.key,
            value,
        })
    }
    fn titles(&self, book: &Book) -> [Option<String>; 2] {
        let title = |col| heading(&book.sheets[self.sheet], self.row()?, col);
        [title(self.key), self.value.and_then(title)]
    }
}

impl Target {
    fn prepare(
        mut self,
        sheet: usize,
        titles: [Option<String>; 2],
        progress: &Progress,
    ) -> Result<Output> {
        let sh = self
            .book
            .sheets
            .get(sheet)
            .context("找不到要核对的工作表")?;
        ensure!(!sh.hidden, "只能选择可见工作表");
        // A non-active sheet in a large workbook can still be entirely lazy.
        sh.prepare(0..64, &progress.stop)?;
        ensure!(!progress.stop.load(Relaxed), "已取消");
        let row = filter::suggest_header(sh);
        let find = |wanted: &str| {
            let mut hits = (0..=sh.view_extent().1.min(255)).filter(|&col| {
                heading(sh, row, col).is_some_and(|h| h.eq_ignore_ascii_case(wanted))
            });
            let first = hits.next()?;
            hits.next().is_none().then_some(first)
        };
        let key = titles[0].as_deref().and_then(find).unwrap_or_default();
        self.fields = Fields::new(sh, sheet, key);
        if let Some(value) = titles[1].as_deref().and_then(find).filter(|&c| c != key) {
            self.fields.value = Some(value);
        }
        Ok(Output::Source(Box::new(self)))
    }
}

impl Dialog {
    pub(super) fn select_tab(
        &mut self,
        ctx: &CanvasContext,
        tabs: &[Tab],
        i: usize,
        tab: usize,
        sheet: usize,
    ) -> Result<()> {
        let t = tabs.get(tab).context("请重新选择右表")?;
        ensure!(i != tab || self.left.sheet != sheet, "请选择不同的工作表");
        ensure!(
            !t.view.grid.editing_cell() && !t.uncommitted(),
            "请先完成右表中的输入"
        );
        let Body::Sheet(right) = &t.body else {
            anyhow::bail!("请选择表格")
        };
        let Body::Sheet(left) = &tabs[i].body else {
            anyhow::bail!("左表已关闭")
        };
        let target = Target {
            book: right.clone(),
            name: t.name.clone(),
            path: t.path.clone(),
            open: Some(Stamp::from(t)),
            fields: self.left.clone(),
        };
        self.select(ctx, left, target, sheet)
    }
    pub(super) fn select(
        &mut self,
        ctx: &CanvasContext,
        book: &Book,
        target: Target,
        sheet: usize,
    ) -> Result<()> {
        let titles = self.left.titles(book);
        self.start(ctx, "正在读取表头", move |progress, _| {
            target.prepare(sheet, titles, progress)
        })
    }
    pub(super) fn select_path(
        &mut self,
        ctx: &CanvasContext,
        tabs: &[Tab],
        i: usize,
        paths: Vec<PathBuf>,
    ) -> Result<()> {
        ensure!(paths.len() == 1, "一次请选择一份表格");
        let path = paths.into_iter().next().unwrap();
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        ensure!(
            matches!(ext.as_str(), "xlsx" | "csv"),
            "请选择 XLSX 或 CSV 文件"
        );
        if let Some((tab, t)) = tabs
            .iter()
            .enumerate()
            .find(|(_, t)| t.path.as_deref().is_some_and(|p| same_file(p, &path)))
        {
            // Prefer the current in-memory contents, including unsaved edits.
            let Body::Sheet(b) = &t.body else {
                anyhow::bail!("右表正在由另一个编辑器使用")
            };
            let sheet = if i != tab {
                t.view.index
            } else {
                b.sheets
                    .iter()
                    .enumerate()
                    .find(|(s, sh)| !sh.hidden && *s != self.left.sheet)
                    .map(|(s, _)| s)
                    .context("与左表相同，请选择另一份表格")?
            };
            return self.select_tab(ctx, tabs, i, tab, sheet);
        }
        let Body::Sheet(book) = &tabs[i].body else {
            anyhow::bail!("左表已关闭")
        };
        let titles = self.left.titles(book);
        let fields = self.left.clone();
        self.start(ctx, "正在读取右表", move |progress, load| {
            let original = mtime(&path);
            let book = Book::open(&path, load)?;
            ensure!(!load.cancelled(), "已取消");
            ensure!(mtime(&path) == original, "文件已变化，请重新选择");
            let sheet = book.active;
            Target {
                name: filename(&path),
                path: Some(path),
                open: None,
                book,
                fields,
            }
            .prepare(sheet, titles, progress)
        })
    }
}
