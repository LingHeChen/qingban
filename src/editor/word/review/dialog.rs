use super::*;

enum Decision {
    Stay,
    Close,
    Go(TextSpan),
    Edit(ReviewChange),
    Resolve(Option<usize>, bool),
}

fn web(s: &str) -> Option<Url> {
    let (scheme, body) = s.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || body.starts_with('/')
        || body.split(['/', '?', '#']).next()?.contains('@')
        || s.len() > 4096
        || s.chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let parsed = Url::parse(s).ok()?;
    (parsed.has_host() && parsed.username().is_empty() && parsed.password().is_none())
        .then_some(parsed)
}

impl ReviewPanel {
    pub(super) fn pick(&mut self, index: Option<usize>) {
        self.current = index;
        self.text.clear();
        self.label.clear();
        self.error = None;
        self.deleting = false;
        self.batch = None;
        if let Some(i) = index {
            self.text = match self.mode {
                Mode::Link => self.source.links[i].target.clone(),
                Mode::Comment => self.source.comments[i].text.clone(),
                Mode::Bookmark => self.source.bookmarks[i].name.clone(),
                Mode::Revision => self.source.revisions[i].text.clone(),
            };
        }
        self.focus = true;
    }

    fn selected(&self) -> Option<TextSpan> {
        let Some(i) = self.current else {
            return Some(self.selection);
        };
        match self.mode {
            Mode::Revision => Some(self.source.revisions[i].span),
            Mode::Link => Some(self.source.links[i].span),
            Mode::Comment => self.source.comments[i].span,
            Mode::Bookmark => Some(TextSpan::new(
                self.source.bookmarks[i].at,
                self.source.bookmarks[i].at,
            )),
        }
    }
    fn editable(&self) -> bool {
        match self.mode {
            Mode::Link => self.current.is_none_or(|i| self.source.links[i].editable),
            Mode::Comment => {
                !self.source.comments_read_only
                    && self
                        .current
                        .is_none_or(|i| self.source.comments[i].editable)
            }
            Mode::Bookmark => self.current.is_none(),
            Mode::Revision => false,
        }
    }
    fn top(&mut self, u: &mut Pane, d: &Word, choice: &mut Decision) {
        let (name, n) = match self.mode {
            Mode::Link => ("超链接", self.source.links.len()),
            Mode::Comment => ("批注", self.source.comments.len()),
            Mode::Bookmark => ("书签", self.source.bookmarks.len()),
            Mode::Revision => ("修订记录", self.source.revisions.len()),
        };
        u.horizontal(|u| {
            u.label(Caption::new(name).font(heavy(17.)));
            if n != 0 {
                u.add_space(6.);
                if button(u, Icon::Left, "上一项", false, true) {
                    self.pick(Some((self.current.unwrap_or(0) + n - 1) % n));
                }
                u.label(
                    Caption::new(
                        self.current
                            .map_or_else(|| format!("共 {n} 项"), |i| format!("{} / {n}", i + 1)),
                    )
                    .size(12.)
                    .color(SUB),
                );
                if button(u, Icon::Right, "下一项", false, true) {
                    self.pick(Some(self.current.map_or(0, |i| (i + 1) % n)));
                }
                if self.current.is_none() && u.button("查看已有").clicked() {
                    self.pick(Some(0));
                } else if self.mode != Mode::Revision
                    && self.current.is_some()
                    && u.button("新建").clicked()
                {
                    self.pick(None);
                }
            }
        });
        u.add_space(8.);
        if let Some(span) = self.selected() {
            u.horizontal(|u| {
                let caption = if span.start == span.end {
                    format!("第 {} 段  ·  当前位置", span.start.0 + 1)
                } else {
                    let sample = span
                        .range(span.start.0, d.lines[span.start.0].text.chars().count())
                        .map(|r| {
                            d.lines[span.start.0]
                                .text
                                .chars()
                                .skip(r.start)
                                .take(r.len().min(19))
                                .collect::<String>()
                        })
                        .unwrap_or_default();
                    format!(
                        "第 {} 段  ·  {}",
                        span.start.0 + 1,
                        truncate(&sample.replace(['\n', '\t'], " "), 15)
                    )
                };
                u.label(Caption::new(caption).size(12.5).color(SUB));
                if self.current.is_some() && u.button("定位原文").clicked() {
                    *choice = Decision::Go(span);
                }
            });
        }
        u.separator();
    }
    fn field(&mut self, u: &mut Pane, hint: &str, limit: usize) {
        let id = u.id().with(("word-review-field", self.mode, self.current));
        if self.focus {
            edit::focus(u, id, 0, self.text.chars().count());
            self.focus = false;
        }
        let field = if self.mode == Mode::Comment {
            TextField::multiline(&mut self.text).desired_rows(4)
        } else {
            TextField::singleline(&mut self.text)
        };
        let out = field
            .id(id)
            .char_limit(limit)
            .desired_width(334.)
            .hint_text(hint)
            .show(u);
        if out.response.changed() {
            self.deleting = false;
            self.error = None;
        }
        menus::text(&out, &self.text);
    }
    fn link(&mut self, u: &mut Pane, choice: &mut Decision) {
        if self.current.is_none() && self.selection.start == self.selection.end {
            u.label("显示文字");
            let out = TextField::singleline(&mut self.label)
                .desired_width(334.)
                .char_limit(2048)
                .hint_text("留空时显示链接地址")
                .show(u);
            menus::text(&out, &self.label);
        }
        u.horizontal(|u| {
            u.label("链接地址");
            if !self.source.bookmarks.is_empty() && self.editable() {
                u.menu_with_width("本文件书签", 210., |u| {
                    Scroller::vertical().max_height(196.).show(u, |u| {
                        for b in &self.source.bookmarks {
                            if u.selectable_label(false, truncate(&b.name, 18)).clicked() {
                                self.text = format!("#{}", b.name);
                                self.error = None;
                                u.close();
                            }
                        }
                    });
                });
            }
        });
        if self.editable() {
            self.field(u, "https:// 或 #书签名", 4096);
        } else {
            u.label(Caption::new(truncate(&self.text, 36)).size(13.));
        }
        if let Some(url) = web(self.text.trim()) {
            u.label(
                Caption::new(format!("目标网站  {}", url.origin().ascii_serialization()))
                    .size(12.)
                    .color(SUB),
            )
            .on_hover_text(url.as_str());
            if u.button("在浏览器中打开").clicked() {
                u.ctx().send(HostCommand::OpenLink(url.to_string()));
                *choice = Decision::Close;
            }
        } else if let Some(name) = self.text.strip_prefix('#')
            && let Some(b) = self.source.bookmarks.iter().find(|b| b.name == name)
            && u.button("跳到书签").clicked()
        {
            *choice = Decision::Go(TextSpan::new(b.at, b.at));
        }
    }
    fn comment(&mut self, u: &mut Pane) {
        if let Some(i) = self.current {
            let author = &self.source.comments[i].author;
            u.label(
                Caption::new(format!("作者  {}", truncate(author, 30)))
                    .size(13.)
                    .color(SUB),
            );
        } else if self.editable() {
            u.horizontal(|u| {
                u.label("作者");
                let out = TextField::singleline(&mut self.author)
                    .desired_width(190.)
                    .char_limit(64)
                    .show(u);
                menus::text(&out, &self.author);
            });
        }
        if self.editable() {
            self.field(u, "输入批注内容", 4096);
        } else {
            Scroller::vertical().max_height(132.).show(u, |u| {
                u.label(&self.text);
            });
        }
    }
    fn edit(&self, delete: bool) -> Result<ReviewChange> {
        let span = self.selection;
        Ok(match self.mode {
            Mode::Link => {
                let raw = self.text.trim();
                if !delete && !raw.starts_with('#') && web(raw).is_none() {
                    anyhow::bail!("请填写完整的网页地址或选择书签");
                }
                if let Some(i) = self.current {
                    ReviewChange::Link {
                        index: i,
                        target: (!delete).then(|| raw.to_owned()),
                    }
                } else {
                    let label = if self.label.trim().is_empty() {
                        raw.to_owned()
                    } else {
                        self.label.clone()
                    };
                    ReviewChange::AddLink {
                        span,
                        target: raw.to_owned(),
                        label,
                    }
                }
            }
            Mode::Comment => {
                if let Some(i) = self.current {
                    ReviewChange::Comment {
                        id: self.source.comments[i].id,
                        text: (!delete).then(|| self.text.clone()),
                    }
                } else {
                    ReviewChange::AddComment {
                        span,
                        author: self.author.clone(),
                        text: self.text.clone(),
                    }
                }
            }
            Mode::Revision => anyhow::bail!("请选择修订记录"),
            Mode::Bookmark => ReviewChange::Bookmark {
                span,
                name: self.text.trim().into(),
            },
        })
    }
    fn draw(&mut self, u: &mut Pane, d: &Word) -> Decision {
        u.set_width(350.);
        let mut choice = Decision::Stay;
        self.top(u, d, &mut choice);
        match self.mode {
            Mode::Revision => return self.revision(u, choice),
            Mode::Link => self.link(u, &mut choice),
            Mode::Comment => self.comment(u),
            Mode::Bookmark if self.editable() => {
                u.label("书签名称");
                self.field(u, "以文字开头，最多 40 字", 40);
            }
            Mode::Bookmark => {
                u.label(&self.text);
            }
        }
        if !self.editable() && self.mode != Mode::Bookmark {
            u.label(
                Caption::new("此项包含复杂内容或回复，当前仅可查看。")
                    .size(12.)
                    .color(SUB),
            );
        }
        if let Some(e) = &self.error {
            u.label(Caption::new(e).size(12.5).color(pair(0xb83b38, 0xff938c)));
        }
        u.add_space(10.);
        u.horizontal(|u| {
            let (save, remove) = match self.mode {
                Mode::Link => ("保存链接", "移除链接"),
                Mode::Comment => ("保存批注", "删除批注"),
                Mode::Bookmark => ("添加书签", ""),
                Mode::Revision => unreachable!(),
            };
            let mut request = None;
            if self.editable() {
                if action(u, None, save, true) {
                    request = Some(false);
                }
                if self.current.is_some()
                    && !remove.is_empty()
                    && action(
                        u,
                        None,
                        if self.deleting {
                            "确认删除"
                        } else {
                            remove
                        },
                        false,
                    )
                {
                    if self.deleting {
                        request = Some(true);
                    } else {
                        self.deleting = true;
                    }
                }
            }
            if action(u, None, "取消", false) {
                choice = Decision::Close;
            }
            if let Some(delete) = request {
                match self.edit(delete) {
                    Ok(change) => choice = Decision::Edit(change),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        });
        choice
    }
    pub(in crate::editor::word) fn dialog(ctx: &CanvasContext, d: &mut Word, v: &mut View) {
        let Some(mut panel) = v.word_review.take() else {
            return;
        };
        let mut decision = Decision::Stay;
        let outcome = Modal::new(Id::new("word-review"))
            .frame(Frame::new().corner_radius(10).inner_margin(19).fill(WHITE))
            .show(ctx, |u| {
                decision = panel.draw(u, d);
            });
        if outcome.should_close() {
            decision = Decision::Close;
        }
        let mut restore = true;
        match decision {
            Decision::Stay => {
                v.word_review = Some(panel);
                return;
            }
            Decision::Close => (),
            Decision::Go(span) => {
                v.goto(span.start.0);
                let end = if span.start.0 == span.end.0 {
                    span.end.1
                } else {
                    d.lines[span.start.0].text.chars().count()
                };
                v.word_reveal = Some(span.start.1..end);
                v.focus = Some(end);
                restore = false;
            }
            Decision::Resolve(index, accept) => {
                let i = index.unwrap_or(0);
                let item = &panel.source.revisions[i];
                let result = if index.is_some() {
                    d.resolve_revision(item, accept)
                } else {
                    d.resolve_all_revisions(&panel.source, accept)
                };
                if let Err(e) = result {
                    panel.batch = None;
                    panel.error = Some(e.to_string());
                    v.word_review = Some(panel);
                    ctx.request_repaint();
                    return;
                }
                v.goto(item.span.start.0);
                v.focus = Some(item.span.start.1);
                v.paper = None;
                v.revision += 1;
                v.edit();
                restore = false;
                if index.is_none() {
                    let verb = if accept { "接受" } else { "拒绝" };
                    v.message(format!(
                        "已{verb}全部 {} 项正文修订",
                        panel.source.revisions.len()
                    ));
                } else if let Ok(next) = d.review()
                    && !next.revisions.is_empty()
                {
                    let at = i.min(next.revisions.len() - 1);
                    panel.selection = next.revisions[at].span;
                    panel.source = next;
                    panel.pick(Some(at));
                    v.word_review = Some(panel);
                } else {
                    v.message(if accept {
                        "已接受修订"
                    } else {
                        "已拒绝修订"
                    });
                }
            }
            Decision::Edit(edit) => {
                let caret = match &edit {
                    ReviewChange::AddLink { span, label, .. } if span.start == span.end => {
                        Some((span.start.0, span.start.1 + label.chars().count()))
                    }
                    _ => None,
                };
                if let Err(e) = d.change_review(edit) {
                    panel.error = Some(e.to_string());
                    v.word_review = Some(panel);
                    ctx.request_repaint();
                    return;
                }
                if let Some((i, at)) = caret {
                    v.goto(i);
                    v.focus = Some(at);
                    restore = false;
                }
                v.paper = None;
                v.revision += 1;
                v.edit();
            }
        }
        ctx.memory_mut(|m| m.stop_text_input());
        if restore {
            selection::restore_focus(v);
        }
        ctx.request_repaint();
    }
}

impl ReviewPanel {
    fn revision(&mut self, u: &mut Pane, mut choice: Decision) -> Decision {
        if let Some(i) = self.current {
            let entry = &self.source.revisions[i];
            let (name, color) = match entry.kind {
                RevisionKind::Insert => ("插入", GREEN),
                RevisionKind::Delete => ("删除", pair(0xc54442, 0xff928e)),
                RevisionKind::Format => ("格式修改", pair(0x8563c8, 0xc5a6ff)),
                RevisionKind::Move => ("移动", pair(0x8563c8, 0xc5a6ff)),
            };
            u.horizontal(|u| {
                u.label(Caption::new(name).font(heavy(14.)).color(color));
                u.label(Caption::new(truncate(&entry.author, 15)).size(13.));
                u.label(Caption::new(truncate(&entry.date, 10)).size(12.).color(SUB));
            });
            if !entry.text.is_empty() {
                Scroller::vertical().max_height(116.).show(u, |u| {
                    u.label(&entry.text);
                });
            }
            if !entry.editable {
                u.label(
                    Caption::new("这项修订包含复杂内容，仅可查看。")
                        .size(12.)
                        .color(SUB),
                );
            }
        } else {
            u.label("没有待处理的正文文字修订。");
        }
        if self.source.other_revisions > 0 {
            u.label(
                Caption::new(format!(
                    "另有 {} 项结构或嵌套修订，原内容已保留。",
                    self.source.other_revisions
                ))
                .size(12.)
                .color(SUB),
            );
        }
        if let Some(e) = &self.error {
            u.label(Caption::new(e).size(12.).color(pair(0xb83b38, 0xff938c)));
        }
        let n = self.source.revisions.len();
        if n > 1 && self.source.can_resolve_all() {
            u.add_space(6.);
            if let Some(accept) = self.batch {
                let verb = if accept { "接受" } else { "拒绝" };
                u.label(format!("确定{verb}全部 {n} 项正文修订？"));
                u.horizontal(|u| {
                    if action(u, None, "确认处理", true) {
                        choice = Decision::Resolve(None, accept);
                    }
                    if action(u, None, "取消", false) {
                        self.batch = None;
                    }
                });
                return choice;
            }
            u.horizontal(|u| {
                if u.button("全部接受").clicked() {
                    self.batch = Some(true);
                }
                if u.button("全部拒绝").clicked() {
                    self.batch = Some(false);
                }
            });
        }
        u.add_space(10.);
        u.horizontal(|u| {
            if let Some(i) = self.current
                && self.source.revisions[i].editable
            {
                if action(u, None, "接受修订", true) {
                    choice = Decision::Resolve(Some(i), true);
                }
                if action(u, None, "拒绝修订", false) {
                    choice = Decision::Resolve(Some(i), false);
                }
            }
            if action(u, None, "关闭", false) {
                choice = Decision::Close;
            }
        });
        choice
    }
}
