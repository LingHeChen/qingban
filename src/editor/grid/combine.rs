//! Append selected tabs by name. A preview owns a detached workbook, so the
//! result the user opens is exactly what was checked, with no second scan.
use super::*;
use qingban::office::sheet::query::{
    Progress,
    combine::{Options, Report},
};
use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::JoinHandle,
};

mod dialog;

struct Job {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<(Book, Report)>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Dialog {
    version: Option<(u64, usize)>,
    sheets: Vec<(usize, bool)>,
    search: String,
    header: String,
    source: bool,
    hidden: bool,
    job: Option<Job>,
    result: Option<(Book, Report)>,
    error: Option<String>,
}

pub(super) fn menu(u: &mut Pane, v: &mut View, book: &Book) {
    if book.sheets.len() < 2 {
        return;
    }
    if u.button("合并工作表…")
        .on_hover_text("按列标题纵向合并，结果放入新工作簿")
        .clicked()
    {
        u.close();
        open(v, book);
    }
}

pub(super) fn open(v: &mut View, book: &Book) {
    if v.grid.editing_cell() || v.grid.preparing() || v.grid.filter.busy() || v.grid.projected() {
        v.message("请先完成编辑并恢复原表，再合并工作表");
        return;
    }
    let sheets: Vec<_> = book
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.hidden && !s.chart_sheet())
        .map(|(i, _)| (i, i == v.index))
        .collect();
    if sheets.len() < 2 {
        v.message("需要在同一工作簿中至少有两张可见的数据表");
        return;
    }
    v.find.pause();
    v.grid.reset();
    v.grid.combine = Some(Box::new(Dialog {
        sheets,
        header: "1".into(),
        source: true,
        ..Default::default()
    }));
}

impl Dialog {
    fn start(&mut self, book: &Book) -> Result<()> {
        self.error = None;
        let sheets = self
            .sheets
            .iter()
            .filter_map(|&(n, on)| on.then_some(n))
            .collect::<Vec<_>>();
        ensure!(sheets.len() >= 2, "请至少勾选两张工作表");
        let header = self
            .header
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=ROWS).contains(n))
            .context("请输入有效的表头行号")?
            - 1;
        let options = Options {
            sheets,
            header,
            include_hidden: self.hidden,
            source: self.source,
        };
        let progress = Arc::new(Progress::default());
        let task = progress.clone();
        let input = book.clone();
        let handle = std::thread::Builder::new()
            .name("combine-sheets".into())
            .spawn(move || input.combine(&options, &task))?;
        self.job = Some(Job {
            progress,
            handle: Some(handle),
        });
        Ok(())
    }
    fn poll(&mut self, ctx: &CanvasContext) {
        let Some(job) = &mut self.job else { return };
        let Some(task) = job.handle.take_if(|h| h.is_finished()) else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.job = None;
        match task
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("合并工作表失败，原表未改动")))
        {
            Ok(out) => self.result = Some(out),
            Err(err) => self.error = Some(format!("{err:#}")),
        }
        ctx.request_repaint();
    }
}

pub(super) fn poll(ctx: &CanvasContext, tab: &mut Tab) -> Option<NewWorkbook> {
    let mut d = tab.view.grid.combine.take()?;
    let Body::Sheet(b) = &tab.body else {
        return None;
    };
    let version = (tab.serial, tab.at);
    if *d.version.get_or_insert(version) != version {
        tab.view.message("原表已变化，请重新合并");
        ctx.request_repaint();
        return None;
    }
    d.poll(ctx);
    let mut cmd = dialog::Action::None;
    let r = Modal::new(Id::new(("combine-sheets", tab.id)))
        .backdrop_color(Ink::from_black_alpha(48))
        .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(20))
        .show(ctx, |u| cmd = d.draw(u, b));
    use dialog::Action;
    if !matches!(cmd, Action::None) || r.should_close() {
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }
    if r.should_close() || matches!(cmd, Action::Cancel) {
        return None;
    }
    match cmd {
        Action::Preview => {
            if let Err(e) = d.start(b) {
                d.error = Some(e.to_string());
            }
        }
        Action::Back => d.result = None,
        Action::Open => {
            let (book, _) = d.result.take()?;
            return Some(NewWorkbook {
                book,
                name: "合并结果.xlsx",
                notice: "已打开合并结果，原工作簿未改动",
            });
        }
        _ => {}
    }
    tab.view.grid.combine = Some(d);
    None
}

#[cfg(test)]
impl GridState {
    pub(in crate::editor) fn combined(&self) -> bool {
        self.combine.as_ref().is_some_and(|d| d.result.is_some())
    }
}
