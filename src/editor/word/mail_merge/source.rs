use super::*;

#[derive(Clone, PartialEq)]
pub(super) enum Origin {
    Tab(usize, u64, usize),
    File(PathBuf, Option<SystemTime>),
}
impl Origin {
    pub(super) fn tab(t: &Tab) -> Self {
        Self::Tab(t.id, t.serial, t.at)
    }

    pub(super) fn check(&self, tabs: &[Tab]) -> Result<()> {
        let valid = match self {
            Self::Tab(..) => tabs.iter().any(|t| Self::tab(t) == *self),
            Self::File(p, when) => {
                p.is_file()
                    && mtime(p) == *when
                    && !tabs
                        .iter()
                        .any(|t| t.path.as_deref().is_some_and(|other| same_file(p, other)))
            }
        };
        ensure!(valid, "数据源已关闭、切换或更改，请重新选择并核对列名");
        Ok(())
    }
}

pub(super) struct Data {
    pub(super) book: Arc<Book>,
    pub(super) name: String,
    pub(super) origin: Origin,
    pub(super) sheet: usize,
    pub(super) headings: Option<Arc<Headings>>,
}

pub(super) fn row(s: &str) -> Result<usize> {
    Ok(s.trim()
        .parse::<usize>()
        .ok()
        .filter(|r| (1..=ROWS).contains(r))
        .context("请填写有效行号，从 1 开始")?
        - 1)
}

impl Data {
    fn read(self, header: usize, restore: bool, p: &Progress) -> Result<Done> {
        ensure!(
            self.book.sheets.get(self.sheet).is_some_and(|s| !s.hidden),
            "请选择可见工作表"
        );
        let headings = Headings::read(&self.book, self.sheet, header, &p.stop);
        Ok(Done::Source(Box::new(self), headings, restore))
    }
}

impl MailMerge {
    pub(super) fn choose_file(&mut self, app: &mut App, i: usize) {
        let id = app.tabs[i].id;
        app.choose_files("xlsx,csv", move |app, ctx, paths| {
            let Some(index) = app.current.filter(|&index| app.tabs[index].id == id) else {
                return Ok(());
            };
            let Some(mut d) = app.tabs[index].view.word_merge.take() else {
                return Ok(());
            };
            if let Err(e) = d.open_path(&app.tabs, ctx, paths) {
                d.data = None;
                d.origin = None;
                d.error = Some(format!("{e:#}"));
            }
            app.tabs[index].view.word_merge = Some(d);
            Ok(())
        });
    }

    fn open_path(
        &mut self,
        tabs: &[Tab],
        ctx: &CanvasContext,
        mut paths: Vec<PathBuf>,
    ) -> Result<()> {
        ensure!(paths.len() == 1, "请选择一个数据源文件");
        let path = paths.remove(0);
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        ensure!(
            matches!(ext.as_str(), "xlsx" | "csv"),
            "请选择 XLSX 或 CSV 文件"
        );
        let origin = tabs
            .iter()
            .find(|t| t.path.as_deref().is_some_and(|p| same_file(p, &path)))
            .map(Origin::tab)
            .unwrap_or_else(|| Origin::File(path.clone(), mtime(&path)));
        self.read_source(tabs, ctx, origin, None, false)
    }

    pub(super) fn read_source(
        &mut self,
        tabs: &[Tab],
        ctx: &CanvasContext,
        origin: Origin,
        sheet: Option<usize>,
        restore: bool,
    ) -> Result<()> {
        let loaded = self.data.take().filter(|d| d.origin == origin);
        self.origin = None;
        origin.check(tabs)?;
        if !restore {
            self.header = "1".into();
        }
        let header = row(&self.header)?;
        if let Some(mut d) = loaded {
            d.sheet = sheet.unwrap_or(d.sheet);
            d.headings = None;
            return self.start(ctx, "正在读取表头", 0, move |p| {
                d.read(header, restore, p)
            });
        }
        match &origin {
            Origin::Tab(..) => {
                let t = tabs
                    .iter()
                    .find(|t| Origin::tab(t) == origin)
                    .context("请重新选择数据源")?;
                ensure!(
                    !t.uncommitted() && !t.view.grid.editing_cell(),
                    "请先完成数据源中的输入"
                );
                let Body::Sheet(book) = &t.body else {
                    anyhow::bail!("请选择已打开的表格")
                };
                let d = Data {
                    book: Arc::new(book.clone()),
                    name: t.name.clone(),
                    origin,
                    sheet: sheet.unwrap_or(t.view.index),
                    headings: None,
                };
                self.start(ctx, "正在读取表头", 0, move |p| {
                    d.read(header, restore, p)
                })
            }
            Origin::File(..) => self.start(ctx, "正在读取数据源", 0, move |p| {
                let Origin::File(path, before) = &origin else {
                    unreachable!()
                };
                let book = Book::open(path, &p.load)?;
                ensure!(!p.load.cancelled(), "已取消");
                ensure!(mtime(path) == *before, "文件已变化，请重新选择");
                let sheet = sheet.unwrap_or_else(|| {
                    if book.sheets.get(book.active).is_some_and(|sh| !sh.hidden) {
                        book.active
                    } else {
                        book.sheets
                            .iter()
                            .position(|sh| !sh.hidden)
                            .unwrap_or_default()
                    }
                });
                Data {
                    book: Arc::new(book),
                    name: filename(path),
                    origin,
                    sheet,
                    headings: None,
                }
                .read(header, restore, p)
            }),
        }
    }

    pub(super) fn reread(&mut self, ctx: &CanvasContext) -> Result<()> {
        let header = row(&self.header)?;
        let data = self.data.take().context("请选择数据源")?;
        self.origin = None;
        self.start(ctx, "正在读取表头", 0, move |p| {
            data.read(header, false, p)
        })
    }

    pub(super) fn headings(&self) -> Result<&Arc<Headings>> {
        self.data
            .as_ref()
            .and_then(|d| d.headings.as_ref())
            .filter(|h| row(&self.header).ok() == Some(h.row))
            .context("请先点击「读取表头」")
    }

    pub(super) fn install(
        &mut self,
        mut data: Data,
        headers: Result<Headings>,
        restore: bool,
    ) -> Result<()> {
        data.headings = None;
        let headers = match headers {
            Ok(h) => h,
            Err(e) => {
                self.data = Some(data);
                return Err(e);
            }
        };
        if !restore {
            self.first = (headers.row + 2).to_string();
            self.last = (headers.last + 1).to_string();
            self.insertion = None;
            self.filename = None;
            self.bindings.clear();
        }
        let valid = |col: &usize| headers.columns.iter().any(|(c, _)| c == col);
        self.insertion = self
            .insertion
            .filter(valid)
            .or_else(|| headers.columns.first().map(|c| c.0));
        self.filename = self.filename.filter(valid);
        self.bindings = self
            .template
            .as_ref()
            .context("请重新打开模板")?
            .fields()
            .iter()
            .map(|name| {
                let previous = self
                    .bindings
                    .iter()
                    .find(|(n, _)| n == name)
                    .and_then(|(_, c)| *c)
                    .filter(valid);
                (name.clone(), previous.or_else(|| headers.matching(name)))
            })
            .collect();
        self.sheet = data.sheet;
        self.origin = Some(data.origin.clone());
        data.headings = Some(Arc::new(headers));
        self.data = Some(data);
        Ok(())
    }
}
