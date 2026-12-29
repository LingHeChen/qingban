//! Keep the native books on this single thread. A session retains compact
//! summaries and one preview; browsing a different pair renders just that pair.
use super::*;
use qingban::compare::{
    Document,
    visual::{Book, Frame, Input, Summary},
};

pub(super) struct Job {
    stop: Arc<AtomicBool>,
    queue: mpsc::Sender<Request>,
    pub results: mpsc::Receiver<Event>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
pub(super) enum Request {
    Preview(usize),
    Text(Options),
    Pdf,
}
pub(super) enum Event {
    Progress(String),
    Text(Options, Result<Report>),
    Ready(Arc<[Summary]>, Arc<structure::Report>, bool),
    Preview(usize, Result<Preview>),
    Export(Result<Vec<u8>>),
    Error(String),
}

pub(super) struct Preview {
    pub raw: [Option<PictureHandle>; 2],
    pub marked: [Option<PictureHandle>; 2],
}
impl Preview {
    fn from_frame(frame: Frame) -> Self {
        let picture = |p: visual::Raster| PictureHandle::from_rgba(p.size, p.rgba);
        let marked = std::array::from_fn(|i| frame.marked(i).map(picture));
        let raw = frame.images.map(|image| image.map(picture));
        Preview { raw, marked }
    }
}

struct Worker {
    stop: Arc<AtomicBool>,
    wake: Wake,
    events: mpsc::SyncSender<Event>,
    queue: mpsc::Receiver<Request>,
    names: [String; 2],
}
impl Job {
    pub fn begin(tabs: [&Tab; 2], options: Options, ctx: &CanvasContext) -> Result<Self> {
        // Check both sides before copying a potentially large first book.
        for tab in tabs {
            if let Body::Pdf(doc) = &tab.body {
                ensure!(
                    !doc.edit_size_exceeded(),
                    "《{}》超过 256 MiB，无法比对",
                    tab.name
                );
            }
        }
        let [a, b] = tabs;
        let old = Input::capture(&a.body).context("无法读取原稿")?;
        let new = Input::capture(&b.body).context("无法读取修订稿")?;
        let (events, results) = mpsc::sync_channel(3);
        let (queue, requests) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            stop: stop.clone(),
            wake: ctx.waker(),
            events,
            queue: requests,
            names: tabs.map(|v| v.name.clone()),
        };
        std::thread::Builder::new()
            .name("document-compare".into())
            .spawn(move || {
                if let Err(e) = worker.run(old, new, options)
                    && !worker.stop.load(Relaxed)
                {
                    worker.send(Event::Error(format!("{e:#}")));
                }
            })?;
        Ok(Self {
            stop,
            queue,
            results,
        })
    }
    pub fn request(&self, r: Request) -> Result<()> {
        self.queue
            .send(r)
            .map_err(|_| anyhow::anyhow!("比对任务已结束，请重新比对"))
    }
}
impl Worker {
    fn send(&self, event: Event) {
        if !self.stop.load(Relaxed) && self.events.send(event).is_ok() {
            self.wake.request_repaint();
        }
    }
    fn progress(&self, msg: String) {
        if self.events.try_send(Event::Progress(msg)).is_ok() {
            self.wake.request_repaint();
        }
    }
    fn text(&self, docs: &Result<[Document; 2]>, opts: Options) -> Option<usize> {
        let result = match docs {
            Ok(docs) => Report::compare(docs.clone(), opts, &self.stop),
            Err(e) => Err(anyhow::anyhow!("{e:#}")),
        };
        let count = result.as_ref().ok().map(|r| r.edits.len());
        self.send(Event::Text(opts, result));
        count
    }
    fn run(&self, old: Input, new: Input, options: Options) -> Result<()> {
        let a = old.prepare(&self.stop).context("无法读取原稿")?;
        let b = new.prepare(&self.stop).context("无法读取修订稿")?;
        let docs = a
            .text
            .context("原稿")
            .and_then(|x| b.text.context("修订稿").map(|y| [x, y]));
        let mut count = self.text(&docs, options);
        let books = [
            a.book.context("原稿排版失败")?,
            b.book.context("修订稿排版失败")?,
        ];
        let printable = books.iter().all(Book::printable);
        let pairs = visual::align(&books, &self.stop, |n, total| {
            self.progress(format!("正在匹配页序   {n} / {total}"))
        })?;
        let mut pages = Vec::with_capacity(pairs.len());
        let mut first = None;
        for (i, &pair) in pairs.iter().enumerate() {
            let frame = Frame::render(&books, pair, &self.stop)
                .with_context(|| format!("{} 渲染失败", pair.label()))?;
            pages.push(frame.summary.clone());
            if first.is_none() && (frame.summary.changed() || pairs.len() == 1) {
                first = Some((i, Preview::from_frame(frame)));
            }
            if i == 0 || (i + 1) % 4 == 0 {
                self.progress(format!("正在核对页面   {} / {}", i + 1, pairs.len()));
            }
        }
        self.progress("正在核对全文结构…".into());
        let structure = Arc::new(structure::Report::compare(&books, &pages, &self.stop)?);
        let stats: Arc<[Summary]> = pages.into();
        self.send(Event::Ready(stats.clone(), structure.clone(), printable));
        let render =
            |i: usize| Frame::render(&books, pairs[i], &self.stop).map(Preview::from_frame);
        let (i, image) = match first {
            Some((i, picture)) => (i, Ok(picture)),
            None => (0, render(0)),
        };
        self.send(Event::Preview(i, image));
        let mut pending = None;
        while let Some(mut req) = pending.take().or_else(|| self.queue.recv().ok()) {
            if self.stop.load(Relaxed) {
                break;
            }
            // Rapid page navigation needs only the newest preview. Preserve
            // the ordering of option changes and explicit export requests.
            while matches!(req, Request::Preview(_)) {
                match self.queue.try_recv() {
                    Ok(next @ Request::Preview(_)) => req = next,
                    Ok(next) => {
                        pending = Some(next);
                        break;
                    }
                    Err(_) => break,
                }
            }
            match req {
                Request::Preview(i) if i < pairs.len() => self.send(Event::Preview(i, render(i))),
                Request::Preview(_) => (),
                Request::Text(opts) => count = self.text(&docs, opts),
                Request::Pdf => {
                    let names = self.names.each_ref().map(String::as_str);
                    let result = visual::export_pdf(
                        &books,
                        &stats,
                        &structure,
                        names,
                        count,
                        &self.stop,
                        |n, total| self.progress(format!("正在生成对照 PDF   {n} / {total}")),
                    );
                    self.send(Event::Export(result));
                }
            }
        }
        Ok(())
    }
}
