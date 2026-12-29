//! Native outline operations. No PDF objects are touched until the worker
//! has rebuilt and verified an independent copy of the current source.
use super::*;
use qingban::pdf_edit::{Bookmark, BookmarkChange, BookmarkRevision};
use std::thread::JoinHandle;

pub(super) enum Edit {
    Add(usize),
    Child(Bookmark, usize),
    Quote(usize, String, [f32; 2]),
    Rename(Bookmark),
    Retarget(Bookmark, usize),
    Delete(Bookmark),
}

pub(super) struct Dialog {
    edit: Edit,
    title: String,
    focus: bool,
    error: Option<String>,
    running: Option<JoinHandle<Result<BookmarkRevision>>>,
}

impl Edit {
    fn text(&self) -> (&'static str, &'static str) {
        match self {
            Self::Add(_) => ("添加书签", "添加"),
            Self::Child(..) => ("添加下级书签", "添加"),
            Self::Quote(..) => ("选中文字添加书签", "添加"),
            Self::Rename(_) => ("重命名书签", "确定"),
            Self::Retarget(..) => ("修改书签目标", "设为当前页"),
            Self::Delete(_) => ("删除书签", "删除"),
        }
    }
}

impl Dialog {
    fn change(&self) -> BookmarkChange {
        match &self.edit {
            Edit::Add(page) | Edit::Child(_, page) | Edit::Quote(page, _, _) => {
                BookmarkChange::Add {
                    page: *page,
                    title: self.title.clone(),
                    parent: match &self.edit {
                        Edit::Child(parent, _) => Some(parent.clone()),
                        _ => None,
                    },
                    point: match &self.edit {
                        Edit::Quote(_, _, point) => Some(*point),
                        _ => None,
                    },
                }
            }
            Edit::Rename(b) => BookmarkChange::Rename {
                bookmark: b.clone(),
                title: self.title.clone(),
            },
            Edit::Retarget(b, page) => BookmarkChange::Retarget {
                bookmark: b.clone(),
                page: *page,
            },
            Edit::Delete(b) => BookmarkChange::Remove(b.clone()),
        }
    }
    fn submit(&mut self, d: &Pdf) -> Result<()> {
        let source = d.bookmark_input(self.change())?;
        self.running = Some(
            std::thread::Builder::new()
                .name("pdf-bookmark-edit".into())
                .spawn(move || source.prepare())?,
        );
        self.error = None;
        Ok(())
    }
}

pub(super) fn context(
    resp: &Hit,
    mark: &Bookmark,
    has_children: bool,
    index: usize,
) -> Option<Edit> {
    let mut edit = None;
    menus::show(resp, |u| {
        if menus::item(u, "添加下级书签", "", mark.level < 64) {
            edit = Some(Edit::Child(mark.clone(), index));
        }
        if menus::item(u, "重命名书签", "", true) {
            edit = Some(Edit::Rename(mark.clone()));
        }
        if menus::item(
            u,
            "将目标设为当前页",
            "",
            mark.page.is_some() && (mark.page != Some(index) || mark.point.is_some()),
        ) {
            edit = Some(Edit::Retarget(mark.clone(), index));
        }
        u.separator();
        if menus::item(
            u,
            "删除书签",
            if has_children { "含下级书签" } else { "" },
            !has_children,
        ) {
            edit = Some(Edit::Delete(mark.clone()));
        }
    });
    edit
}

pub(super) fn start(ctx: &CanvasContext, d: &mut Pdf, v: &mut View, edit: Edit) {
    if !content::flush(d, v) {
        return;
    }
    if let Err(e) = check_editable(d).and_then(|_| v.pdf.check_placement()) {
        v.message(e.to_string());
        return;
    }
    let title = match &edit {
        Edit::Add(page) | Edit::Child(_, page) => format!("第 {} 页", page + 1),
        Edit::Quote(_, title, _) => title.clone(),
        Edit::Rename(mark) | Edit::Retarget(mark, _) | Edit::Delete(mark) => mark.title.clone(),
    };
    v.pdf.bookmark = Some(Dialog {
        edit,
        title,
        focus: true,
        error: None,
        running: None,
    });
    ctx.request_repaint();
}

pub(super) fn show(ctx: &CanvasContext, d: &mut Pdf, v: &mut View) {
    let Some(form) = v.pdf.bookmark.as_mut() else {
        return;
    };
    if form.running.as_ref().is_some_and(JoinHandle::is_finished) {
        let result = form
            .running
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("更新书签时任务中断，已保留原件")))
            .and_then(|revision| revision.apply(d));
        match result {
            Ok(()) => {
                if let Edit::Add(page) | Edit::Child(_, page) | Edit::Quote(page, ..) = &form.edit {
                    v.pdf.navigation.reveal(form.title.trim().to_owned(), *page);
                    v.sidebar = true;
                }
                v.pdf.bookmark = None;
                v.edit();
                v.message("书签已更新，可撤销或保存到 PDF");
                ctx.request_repaint();
                return;
            }
            Err(e) => form.error = Some(format!("{e:#}")),
        }
    }
    let mut close = false;
    let mut submit = false;
    let modal = Modal::new(Id::new("edit-bookmark"))
        .frame(Frame::new().inner_margin(20).corner_radius(10).fill(WHITE));
    let dialog = modal.show(ctx, |u| {
        u.set_width(336.);
        let (heading, confirm) = form.edit.text();
        u.label(Caption::new(heading).font(heavy(16.)));
        u.add_space(7.);
        if form.running.is_some() {
            u.label(Caption::new("正在更新并校验书签…").color(SUB).size(13.));
            ctx.request_repaint_after(Duration::from_millis(40));
            if action(u, None, "取消", false) {
                close = true;
            }
            return;
        }
        let mut ok = true;
        match &form.edit {
            Edit::Add(_) | Edit::Child(..) | Edit::Quote(..) | Edit::Rename(_) => {
                let id = u.id().with("bookmark-title");
                if std::mem::take(&mut form.focus) {
                    edit::focus(u, id, 0, form.title.chars().count());
                }
                let field = TextField::singleline(&mut form.title)
                    .id(id)
                    .char_limit(256)
                    .font(font(14.))
                    .hint_text("书签名称")
                    .margin(Margin::symmetric(8, 4))
                    .min_size(vec2(336., 33.))
                    .desired_width(320.)
                    .show(u);
                menus::text(&field, &form.title);
                ok = !form.title.trim().is_empty();
                submit = ok && u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            }
            Edit::Retarget(_, page) => {
                u.label(
                    Caption::new(format!(
                        "将「{}」指向第 {} 页？",
                        truncate(&form.title, 35),
                        page + 1
                    ))
                    .size(14.),
                );
            }
            Edit::Delete(_) => {
                u.label(
                    Caption::new(format!(
                        "删除「{}」？对应的 PDF 页面将保留。",
                        truncate(&form.title, 35)
                    ))
                    .size(14.),
                );
            }
        }
        if let Some(error) = &form.error {
            u.add(Label::new(Caption::new(error).color(RED).size(12.5)).wrap());
        }
        u.add_space(7.);
        u.horizontal(|u| {
            u.add_enabled_ui(ok, |u| {
                if action(u, None, confirm, true) {
                    submit = true;
                }
            });
            if action(u, None, "取消", false) {
                close = true;
            }
        });
    });
    if close || (dialog.should_close() && form.running.is_none()) {
        v.pdf.bookmark = None;
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    } else if submit {
        ctx.memory_mut(|m| m.stop_text_input());
        if let Err(e) = form.submit(d) {
            form.error = Some(format!("{e:#}"));
        }
        ctx.request_repaint();
    }
}
