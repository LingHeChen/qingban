use super::*;

fn age(record: &Record) -> String {
    match record.written.elapsed().unwrap_or_default().as_secs() {
        0..=59 => "刚刚".into(),
        n @ 60..=3599 => format!("{} 分钟前", n / 60),
        n @ 3600..=86399 => format!("{} 小时前", n / 3600),
        n => format!("{} 天前", n / 86400),
    }
}

fn short(text: &str, limit: usize) -> String {
    let mut out: String = text.chars().take(limit).collect();
    if text.len() > out.len() {
        out.push('…');
    }
    out.replace(['\r', '\n', '\t'], " ")
}

impl App {
    fn recovery_status(&mut self, u: &mut Pane) {
        let mut enabled = !self.home.files.recovery_off;
        if u.checkbox(
            &mut enabled,
            Caption::new("自动备份未保存的更改").font(heavy(14.)),
        )
        .changed()
        {
            self.home.files.recovery_off = !enabled;
            if let Err(e) = self.home.persist() {
                self.home.files.recovery_off = enabled;
                self.recovery.notice = Some(format!("无法保存备份设置。{e}"));
            }
        }
        u.label(Caption::new("仅保存在本机，未单独加密。暂停编辑 5 秒或连续编辑 45 秒后备份。保存文件或放弃更改后，自动清除对应副本。").size(12.5).color(SUB));
        if let Some(i) = self.current {
            let tab = &self.tabs[i];
            let id = tab.id;
            let live = self.recovery.live.get(&id);
            let rev = revision(tab);
            let writing = self
                .recovery
                .saving
                .as_ref()
                .is_some_and(|job| job.id == id);
            let pending = live.is_some_and(|l| l.manual);
            let current = !tab.uncommitted() && live.is_some_and(|l| l.backed == Some(rev));
            let committed = !tab.uncommitted() && tab.saved != Some(rev);
            let error = live.and_then(|l| l.error.as_deref());
            let message = if !committed {
                if tab.dirty() {
                    "请先确认当前输入"
                } else {
                    "当前文件没有未保存的更改"
                }
            } else if writing || pending {
                "正在备份当前文件…"
            } else if error.is_some() {
                "备份失败，建议另存副本"
            } else if current {
                "已备份当前版本"
            } else {
                "当前版本尚未备份"
            };
            u.add_space(6.);
            u.horizontal(|u| {
                u.label(
                    Caption::new(message)
                        .size(13.)
                        .color(if current { GREEN } else { TEXT }),
                );
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    if committed
                        && !current
                        && !writing
                        && !pending
                        && action(u, None, "立即备份", false)
                    {
                        self.recovery.live.entry(id).or_default().manual = true;
                        u.ctx().request_repaint();
                    }
                });
            });
            if let Some(error) = self.recovery.live.get(&id).and_then(|l| l.error.as_deref()) {
                u.label(Caption::new(short(error, 58)).size(12.5).color(RED))
                    .on_hover_text(error);
            }
        }
    }

    pub(in crate::editor) fn recovery_dialog(&mut self, ctx: &CanvasContext) {
        let mut close = false;
        let mut open = None;
        let mut remove = None;
        let dialog = Modal::new(Id::new("recovery-center"))
            .backdrop_color(Ink::from_black_alpha(58))
            .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(22))
            .show(ctx, |u| {
                u.set_width(496.);
                u.horizontal(|u| {
                    u.label(Caption::new("备份与恢复").font(heavy(18.)));
                    u.with_layout(Layout::right_to_left(Align::Center), |u| {
                        close = tool(u, Icon::Close, "关闭");
                    });
                });
                u.add_space(8.);
                if self.recovery.root.is_none() {
                    u.label(Caption::new("本地备份目录不可用，请另存文件").color(RED));
                    return;
                }
                self.recovery_status(u);
                u.add_space(9.);
                u.separator();
                u.add_space(6.);
                let manager = &mut self.recovery;
                let total = manager.count();
                if total == 0 {
                    u.label(Caption::new("没有待恢复的文件").color(SUB).size(13.));
                } else if manager.reading.is_some() {
                    u.label(Caption::new("正在校验并打开副本…").color(GREEN).size(13.));
                } else {
                    let count = if ctx.content_rect().height() < 630. {
                        2
                    } else {
                        4
                    };
                    let pages = total.div_ceil(count);
                    manager.page = manager.page.min(pages - 1);
                    u.horizontal(|u| {
                        u.label(Caption::new(format!("待恢复的文件  {total}")).font(heavy(14.)));
                        if pages > 1 {
                            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                                if manager.page + 1 < pages && action(u, None, "下一页", false) {
                                    manager.page += 1;
                                    manager.delete = None;
                                }
                                u.label(format!("{} / {pages}", manager.page + 1));
                                if manager.page > 0 && action(u, None, "上一页", false) {
                                    manager.page -= 1;
                                    manager.delete = None;
                                }
                            });
                        }
                    });
                    for entry in manager.found.iter().skip(manager.page * count).take(count) {
                        let rec = &entry.record;
                        let confirm = manager.delete.as_ref() == Some(&entry.dir);
                        let bytes = rec.payload.bytes + rec.base.as_ref().map_or(0, |b| b.bytes);
                        let path = rec
                            .original
                            .as_deref()
                            .map_or_else(|| rec.label.clone(), |p| p.display().to_string());
                        u.push_id(&entry.dir, |u| {
                            u.add_space(5.);
                            u.horizontal(|u| {
                                let name = if confirm {
                                    "永久删除这份备份？".into()
                                } else {
                                    short(&rec.label, 22)
                                };
                                u.label(Caption::new(name).size(13.5).color(if confirm {
                                    RED
                                } else {
                                    INK
                                }))
                                .on_hover_text(path);
                                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                                    if confirm {
                                        if action(u, None, "确认删除", false) {
                                            remove = Some(entry.clone());
                                        }
                                        if action(u, None, "取消", false) {
                                            manager.delete = None;
                                        }
                                    } else {
                                        if action(u, None, "打开副本", true) {
                                            open = Some(entry.clone());
                                        }
                                        if action(u, None, "删除", false) {
                                            manager.delete = Some(entry.dir.clone());
                                        }
                                    }
                                });
                            });
                            u.label(
                                Caption::new(format!("{}   ·   {}", age(rec), home::size(bytes)))
                                    .size(12.)
                                    .color(SUB),
                            );
                        });
                    }
                }
                if let Some(error) = &manager.notice {
                    u.add_space(6.);
                    u.label(Caption::new(short(error, 64)).color(RED).size(12.5))
                        .on_hover_text(error);
                }
            });
        if close || dialog.should_close() {
            self.prompt = None;
            self.recovery.reading = None;
            self.recovery.notice = None;
        } else if let Some(entry) = open {
            if let Err(e) = self.recovery.restore(entry) {
                self.recovery.notice = Some(format!("{e:#}"));
            }
        } else if let Some(entry) = remove
            && let Err(e) = self.recovery.discard(&entry)
        {
            self.recovery.notice = Some(format!("删除备份失败。{e:#}"));
        }
    }
}
