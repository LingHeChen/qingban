//! A chart can only be appended to a tab returned by list_chart_targets.
//! Build the complete change on a copy before showing the confirmation.
//! Accepting it is one ordinary editor operation (including undo and save).
use super::*;
use qingban::office::slides::{Shape, Slide};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use transport::Request;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::editor::agent) struct Insert {
    pub chart_id: String,
    pub target_id: String,
    sheet: Option<SheetRef>,
    anchor: Option<String>,
    slide: Option<usize>,
    rect: Option<[f32; 4]>,
}
impl Insert {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.chart_id
                .split_once('/')
                .is_some_and(|(app, id)| app.len() == 16
                    && id.len() == 32
                    && app.bytes().chain(id.bytes()).all(|b| b.is_ascii_hexdigit())),
            "请使用 create_chart 返回的 chart_id"
        );
        ensure!(
            self.target_id.len() <= 100 && self.target_id.contains('/'),
            "请使用 list_chart_targets 返回的 target_id"
        );
        if let Some(a) = &self.anchor {
            ensure!(
                a.len() <= 12 && sheet::parse_address(a).is_some(),
                "anchor 应为一个单元格地址，例如 E2"
            );
        }
        if let Some([x, y, w, h]) = self.rect {
            ensure!(
                x >= 0. && y >= 0. && w >= 0.05 && h >= 0.05 && x + w <= 1. && y + h <= 1.,
                "rect 是页面比例 [左,上,宽,高]，宽高至少 0.05，不能超出页面"
            );
        }
        Ok(())
    }
}

fn target_id(t: &Tab, instance: &str) -> String {
    // A page number is meaningful only for the revision the client saw.
    format!("{instance}/{}-{}", t.id, t.states[t.at].revision)
}

pub(in crate::editor::agent) fn targets(
    tabs: &[Tab],
    instance: &str,
    selected: Option<usize>,
) -> Value {
    let mut items = Vec::new();
    for t in tabs {
        let mut item = match &t.body {
            Body::Sheet(b) if b.kind() == Kind::Sheet => json!({
                "type":"xlsx", "workbook_id":format!("{instance}/{}",t.id),
                "active_sheet":b.sheets.get(t.view.index).map(|s| &s.name),
                "sheet_count":b.sheets.len()
            }),
            Body::Slides(d) => json!({
                "type":"pptx", "active_slide":t.view.index+1, "slide_count":d.slides.len()
            }),
            _ => continue,
        };
        item["target_id"] = json!(target_id(t, instance));
        item["name"] = json!(t.name);
        item["path"] = json!(t.path.as_deref().map(|p| p.to_string_lossy()));
        item["active"] = json!(Some(t.id) == selected);
        item["modified"] = json!(t.dirty());
        items.push(item);
    }
    json!({"targets":items})
}

enum Plan {
    Excel {
        data: Box<Sheet>,
        existing: Option<Box<Sheet>>,
        sheet: usize,
        drawing: usize,
        anchor: sheet::Coord,
    },
    PowerPoint {
        slide: usize,
        object: Box<Shape>,
    },
}

struct Preview {
    scene: Slide,
    size: [f32; 2],
    destination: String,
}
pub(in crate::editor::agent) struct Pending {
    pub request: Request,
    tab: usize,
    name: String,
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    revision: u64,
    description: String,
    stop: Arc<AtomicBool>,
    job: Receiver<Result<Prepared>>,
    prepared: Option<Prepared>,
}
struct Prepared {
    preview: Preview,
    plan: Plan,
    receipt: Value,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

fn ready(t: &Tab) -> bool {
    !t.view.changed
        && !t.view.grid.preparing()
        && !t.view.grid.editing_cell()
        && !t.view.editing
        && t.view.presentation.is_none()
        && !t.view.graphic.editing_value()
}

fn result_name(book: &Book) -> String {
    let used = book
        .sheets
        .iter()
        .map(|s| s.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut name = "图表数据".to_owned();
    let mut i = 1;
    while used.contains(name.as_str()) {
        i += 1;
        name = format!("图表数据 {i}");
    }
    name
}

struct ExcelTarget {
    name: String,
    index: usize,
    existing: Option<Box<Sheet>>,
}

struct SlideTarget {
    page: Slide,
    number: usize,
    total: usize,
    size: [f32; 2],
}

fn excel_target(book: &Book, spec: &Insert) -> Result<ExcelTarget> {
    ensure!(
        spec.slide.is_none() && spec.rect.is_none(),
        "XLSX 只能指定 sheet 和 anchor"
    );
    book.check_add_sheet()?;
    let name = result_name(book);
    let i = match &spec.sheet {
        None => book.sheets.len(),
        Some(SheetRef::Name(name)) => book
            .sheets
            .iter()
            .position(|s| s.name == *name)
            .context("没有该工作表")?,
        Some(SheetRef::Number(n)) => {
            ensure!(
                (1..=book.sheets.len()).contains(n),
                "工作表序号从 1 开始，不能超过已打开工作簿的页数"
            );
            n - 1
        }
    };
    let existing = book.sheets.get(i).cloned().map(Box::new);
    if let Some(sh) = &existing {
        ensure!(!sh.hidden && !sh.chart_sheet(), "请选择可见的普通工作表");
    }
    Ok(ExcelTarget {
        name,
        index: i,
        existing,
    })
}

fn excel(
    target: ExcelTarget,
    spec: &Insert,
    data: &Data,
    receipt: &mut Value,
    stop: &AtomicBool,
) -> Result<(Plan, Preview)> {
    let ExcelTarget {
        name,
        index: i,
        mut existing,
    } = target;
    let (mut table, chart) = data.build(&name)?;
    let at = spec
        .anchor
        .as_deref()
        .and_then(sheet::parse_address)
        .unwrap_or_else(|| {
            if existing.is_some() {
                (1, 4)
            } else {
                (0, data.headers.len() + 1)
            }
        });
    ensure!(
        existing.is_some() || at.1 >= data.headers.len() || at.0 > data.rows(),
        "图表会遮挡新建的数据区域，请换一个位置或省略 anchor"
    );
    let sh = existing.as_deref_mut().unwrap_or(&mut table);
    // Protection follows sheetData in the XML. Finish the index on the
    // worker, and only when the user actually targeted an existing sheet.
    sh.finish_index(stop)?;
    ensure!(!stop.load(Relaxed), "插入已取消");
    ensure!(!sh.readonly(), "此工作表为只读");
    let drawing = sh.insert_graphic(at, Graphic::chart(chart))?;
    let obj = &sh.drawings()[drawing].object;
    let area = format!("A1:{}", address((data.rows(), data.headers.len() - 1)));
    let anchor = address(at);
    receipt["sheet"] = json!(sh.name);
    receipt["anchor"] = json!(anchor);
    receipt["data_sheet"] = json!(name);
    receipt["data_range"] = json!(area);
    receipt["linked"] = json!(true);
    let preview = Preview {
        scene: obj.scene().clone(),
        size: obj.size(),
        destination: format!(
            "图表位置  {} · {anchor}    新建数据表  {name} · {area}",
            clean(&sh.name, 60)
        ),
    };
    Ok((
        Plan::Excel {
            data: Box::new(table),
            existing,
            sheet: i,
            drawing,
            anchor: at,
        },
        preview,
    ))
}

fn slide_target(deck: &qingban::office::slides::Deck, spec: &Insert) -> Result<SlideTarget> {
    ensure!(
        spec.sheet.is_none() && spec.anchor.is_none(),
        "PPTX 只能指定 slide 和 rect"
    );
    let n = spec
        .slide
        .context("请指定目标演示文稿中的 slide 页码（从 1 开始）")?;
    ensure!(
        (1..=deck.slides.len()).contains(&n),
        "页码应在 1 至 {} 之间",
        deck.slides.len()
    );
    Ok(SlideTarget {
        page: deck.slides[n - 1].clone(),
        number: n,
        total: deck.slides.len(),
        size: [deck.width, deck.height],
    })
}
fn powerpoint(
    target: SlideTarget,
    spec: &Insert,
    data: &Data,
    receipt: &mut Value,
) -> Result<(Plan, Preview)> {
    let SlideTarget {
        mut page,
        number: n,
        total,
        size: [w, h],
    } = target;
    // Preserve every slide object. Try the body, side columns and title-slide
    // margins in that order. An explicit position always wins.
    let overlaps = |[x, y, a, b]: [f32; 4]| {
        page.shapes.iter().any(|s| {
            s.x < (x + a + 0.01) * w
                && s.x + s.w > (x - 0.01) * w
                && s.y < (y + b + 0.01) * h
                && s.y + s.h > (y - 0.01) * h
        })
    };
    let rect = spec.rect.unwrap_or_else(|| {
        let frames = [
            [0.1, 0.14, 0.8, 0.72],
            [0.1, 0.245, 0.8, 0.67],
            [0.53, 0.24, 0.42, 0.56],
            [0.05, 0.24, 0.42, 0.56],
            [0.18, 0.52, 0.64, 0.42],
            [0.18, 0.06, 0.64, 0.42],
            [0.23, 0.675, 0.54, 0.29],
            [0.23, 0.035, 0.54, 0.27],
        ];
        frames
            .into_iter()
            .find(|&r| !overlaps(r))
            .unwrap_or(frames[1])
    });
    let placement = if overlaps(rect) {
        "与原有内容重叠，请检查位置"
    } else {
        "嵌入可编辑的图表数据"
    };
    let [x, y, a, b] = rect;
    let (_, mut chart) = data.build("图表数据")?;
    chart.local_data();
    let obj = Shape::from_graphic([x * w, y * h, a * w, b * h], Graphic::chart(chart))?;
    page.shapes.push(obj.clone());
    receipt["slide"] = json!(n);
    receipt["rect"] = json!(rect);
    receipt["linked"] = json!(false);
    receipt["embedded_data"] = json!(true);
    let preview = Preview {
        scene: page,
        size: [w, h],
        destination: format!("第 {n} / {total} 页    {placement}"),
    };
    Ok((
        Plan::PowerPoint {
            slide: n - 1,
            object: Box::new(obj),
        },
        preview,
    ))
}

impl Pending {
    pub fn new(request: Request, tabs: &[Tab], instance: &str, wake: Wake) -> Result<Self> {
        let Call::InsertChart(spec) = &request.call else {
            bail!("无效的插入请求")
        };
        spec.validate()?;
        let t = tabs
            .iter()
            .find(|t| target_id(t, instance) == spec.target_id)
            .context("目标文件已关闭或有修改，请重新调用 list_chart_targets")?;
        ensure!(ready(t), "目标正在编辑、载入或放映，请完成后再试");
        let data = match request.transferred.clone() {
            Some(d) => d,
            None => request
                .session
                .charts
                .lock()
                .unwrap()
                .chart(&spec.chart_id)?,
        };
        let mut receipt = json!({"inserted":true, "editable":true,"saved":false,
            "target_id":spec.target_id,"name":t.name,"title":data.title,
            "hint":"已插入轻办中打开的文件，可撤销。请由用户保存。再次写入前重新列出目标。"});
        let description = format!(
            "{}  ·  {}  ·  {} 行  ·  来自 {}",
            clean(&data.title, 60),
            kind(&data.kind)?.label(),
            data.rows(),
            clean(&data.source, 100)
        );
        ensure!(!request.expired(), "请求已过期");
        // Never clone the whole workbook or presentation. Capture just the
        // selected destination and recheck its revision before committing.
        let spec = spec.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let work: Box<dyn FnOnce() -> Result<(Plan, Preview, Value)> + Send> = match &t.body {
            Body::Sheet(b) if b.kind() == Kind::Sheet => {
                let target = excel_target(b, &spec)?;
                Box::new(move || {
                    let (plan, preview) = excel(target, &spec, &data, &mut receipt, &stop)?;
                    Ok((plan, preview, receipt))
                })
            }
            Body::Slides(d) => {
                let target = slide_target(d, &spec)?;
                Box::new(move || {
                    let (plan, preview) = powerpoint(target, &spec, &data, &mut receipt)?;
                    Ok((plan, preview, receipt))
                })
            }
            _ => bail!("只支持已在轻办打开的 XLSX 和 PPTX"),
        };
        let (tx, job) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("mcp-chart".into())
            .spawn(move || {
                let _ = tx.send(work().map(|(plan, preview, receipt)| Prepared {
                    plan,
                    preview,
                    receipt,
                }));
                wake.request_repaint();
            })?;
        Ok(Self {
            request,
            tab: t.id,
            name: t.name.clone(),
            path: t.path.clone(),
            modified: t.modified,
            revision: t.states[t.at].revision,
            description,
            stop: cancel,
            job,
            prepared: None,
        })
    }
    pub fn poll(&mut self) -> Result<bool> {
        if self.prepared.is_none() {
            match self.job.try_recv() {
                Ok(result) => self.prepared = Some(result?),
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => bail!("图表准备中断"),
            }
        }
        Ok(true)
    }
    fn index(&self, tabs: &[Tab]) -> Option<usize> {
        let Call::InsertChart(spec) = &self.request.call else {
            return None;
        };
        if self.request.expired()
            || (self.request.transferred.is_none()
                && self
                    .request
                    .session
                    .charts
                    .lock()
                    .unwrap()
                    .chart(&spec.chart_id)
                    .is_err())
        {
            return None;
        }
        tabs.iter().position(|t| {
            t.id == self.tab
                && t.path == self.path
                && t.name == self.name
                && t.modified == self.modified
                && t.states[t.at].revision == self.revision
                && ready(t)
        })
    }
    pub fn expired(&self, tabs: &[Tab]) -> bool {
        self.index(tabs).is_none()
    }

    pub fn draw(&self, ui: &mut Pane) -> (bool, bool) {
        use dialog::note;
        let Some(Prepared { preview, .. }) = &self.prepared else {
            return (true, false);
        };
        Scroller::vertical()
            .max_height((ui.ctx().content_rect().height() - 166.).max(170.))
            .id_salt(("chart-approval", self.tab, self.request.arrived))
            .show(ui, |u| {
                note(u, format!("{} 请求插入到", clean(&self.request.client, 80)));
                u.label(Caption::new(clean(&self.name, 160)).font(heavy(15.)));
                if let Some(path) = &self.path {
                    note(u, clean(&path.to_string_lossy(), 512));
                }
                note(u, &preview.destination);
                u.add_space(8.);
                let [w, h] = preview.size;
                let width = u.available_width().min(240. * w / h);
                let (r, _) =
                    u.allocate_exact_size(vec2(width, width * h / w), Interaction::hover());
                slides::paint_drawing(u, r, w, &preview.scene, &mut View::new(Kind::Slides));
                u.add_space(6.);
                note(u, &self.description);
                note(u, "仅本次插入，可撤销。请检查位置，确认后手动保存。");
            });
        ui.add_space(10.);
        let mut deny = false;
        let mut allow = false;
        ui.horizontal(|u| {
            let left = PROMPT_TTL
                .saturating_sub(self.request.arrived.elapsed())
                .as_secs()
                + 1;
            note(
                u,
                format!("{} 秒后自动拒绝", left.min(PROMPT_TTL.as_secs())),
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                allow = action(u, None, "允许插入", true);
                deny = action(u, None, "拒绝", false);
            });
        });
        (deny, allow)
    }
    pub fn approve(&mut self, tabs: &mut [Tab]) -> Result<usize> {
        let i = self
            .index(tabs)
            .context("请求已过期、授权已变化或目标文件已修改")?;
        let t = &mut tabs[i];
        let v = &mut t.view;
        // Reserve the reply while the request is still live. There are no
        // fallible steps after this point and the UI thread cannot interleave
        // another command until the new snapshot has been recorded.
        let Prepared { plan, receipt, .. } = self.prepared.take().context("图表尚未准备好")?;
        match (plan, &mut t.body) {
            (
                Plan::Excel {
                    data,
                    existing,
                    sheet,
                    drawing,
                    anchor,
                },
                Body::Sheet(b),
            ) => {
                ensure!(self.request.finish(Ok(receipt)), "客户端已断开");
                if let Some(s) = existing {
                    b.sheets[sheet] = *s;
                }
                b.sheets.push(*data);
                v.grid.pause();
                v.grid = Default::default();
                v.goto(sheet);
                v.grid.select(anchor);
                v.graphic
                    .open(graphic::Target::Sheet(sheet, drawing), v.revision);
            }
            (Plan::PowerPoint { slide, object }, Body::Slides(d)) => {
                let shapes = &mut d.slides[slide].shapes;
                ensure!(self.request.finish(Ok(receipt)), "客户端已断开");
                let j = shapes.len();
                shapes.push(*object);
                v.goto(slide);
                slides::open_graphic(v, j);
            }
            _ => bail!("目标文件类型已改变"),
        }
        v.find.pause();
        v.edit();
        t.record();
        Ok(i)
    }
}
