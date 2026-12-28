use super::*;
use url::Url;

// Never delegate the original document string to the OS. Parse first and
// present the normalized ASCII origin for the second, explicit click.
pub(super) fn web(address: &str) -> Option<Url> {
    if address.len() > 4096
        || address.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c,'\\'|'<'|'>'|'"'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let (scheme, body) = address.split_once("://")?;
    let host = body.split(['/', '?', '#']).next()?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || host.is_empty()
        || host.contains(['@', '%'])
    {
        return None;
    }
    let url = Url::parse(address).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}
pub(super) fn confirm(ctx: &CanvasContext, url: &Url) -> bool {
    let mut done = false;
    let modal = Modal::new(Id::new("ppt-open-website"))
        .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE))
        .show(ctx, |ui| {
            ui.set_width(350.);
            ui.label(Caption::new("在浏览器中打开网页？").font(heavy(16.)));
            ui.add_space(10.);
            ui.label(Caption::new(url.origin().ascii_serialization()).font(heavy(14.)));
            Scroller::vertical().max_height(86.).show(ui, |u| {
                u.add(
                    crate::controls::Label::new(Caption::new(url.as_str()).size(12.5).color(SUB))
                        .wrap(),
                );
            });
            ui.add_space(12.);
            ui.horizontal(|u| {
                if action(u, None, "打开网页", true) {
                    ctx.send(HostCommand::OpenLink(url.to_string()));
                    done = true;
                }
                if action(u, None, "取消", false) {
                    done = true;
                }
            });
        });
    done || modal.should_close()
}

use super::super::form::{note, rule, segments};
use qingban::office::slides::Jump;

pub(super) struct Editor {
    object: usize,
    revision: u64,
    webpage: bool,
    address: String,
    target: Option<Jump>,
    existing: bool,
}
pub(super) fn open(v: &mut View, d: &Deck) {
    let Some(j) = v.selection.filter(|_| !v.objects.multiple()) else {
        return;
    };
    let Some(obj) = d.slides[v.index].shapes.get(j) else {
        return;
    };
    if !obj.can_edit_link() {
        v.message("媒体、原有文字链接或受保护动作不能被覆盖");
        return;
    }
    let existing = obj.design.jump.as_ref();
    let address = if let Some(Jump::Web(address)) = existing {
        Some(address.clone())
    } else {
        None
    };
    let target = match existing {
        Some(Jump::Web(_)) | None => d
            .link_to(v.index + 1)
            .or_else(|| v.index.checked_sub(1).and_then(|i| d.link_to(i))),
        Some(link) => d
            .link_index(link)
            .and_then(|i| d.link_to(i))
            .or_else(|| Some(link.clone())),
    };
    objects::select(v, Some(j));
    v.graphic.close();
    v.inspector.reset_preview();
    v.inspector.open();
    v.inspector.link = Some(Editor {
        object: j,
        revision: v.revision,
        webpage: address.is_some() || target.is_none(),
        address: address.unwrap_or_default(),
        target,
        existing: existing.is_some(),
    });
}
pub(super) fn page_label(page: &Slide, i: usize) -> String {
    let title = page
        .shapes
        .iter()
        .filter(|s| {
            !s.design.hidden
                && !s.text.trim().is_empty()
                && !matches!(
                    s.design.placeholder.as_deref(),
                    Some("dt" | "ftr" | "sldNum")
                )
        })
        .min_by_key(|s| !matches!(s.design.placeholder.as_deref(), Some("title" | "ctrTitle")))
        .and_then(|s| s.text.lines().next())
        .map(|s| truncate(s.trim(), 11))
        .unwrap_or_default();
    let hidden = if page.scene.hidden { " · 隐藏" } else { "" };
    format!("第 {} 页{hidden}  {title}", i + 1)
}
impl Editor {
    fn slides(&mut self, ui: &mut Pane, d: &Deck, v: &View) {
        let actions = [
            (Jump::First, "第一页"),
            (Jump::Previous, "上一页"),
            (Jump::Next, "下一页"),
            (Jump::Last, "最后一页"),
            (Jump::Back, "返回上次查看的页面"),
            (Jump::End, "结束放映"),
        ];
        let selected = self
            .target
            .as_ref()
            .and_then(|target| {
                d.link_index(target)
                    .map(|i| page_label(&d.slides[i], i))
                    .or_else(|| {
                        actions
                            .iter()
                            .find_map(|(link, name)| (link == target).then(|| name.to_string()))
                    })
            })
            .unwrap_or_else(|| "请选择目标页".into());
        Choice::from_id_salt("ppt-link-target")
            .width(ui.available_width())
            .height(295.)
            .selected_text(Caption::new(selected).size(13.))
            .show_ui(ui, |u| {
                u.set_min_width(199.);
                for (link, title) in actions {
                    u.selectable_value(&mut self.target, Some(link), title);
                }
                u.separator();
                Scroller::vertical().max_height(159.).show_rows(
                    u,
                    27.,
                    d.slides.len(),
                    |u, range| {
                        for i in range {
                            if i == v.index {
                                u.label(
                                    Caption::new(format!("第 {} 页 · 当前页", i + 1))
                                        .size(12.)
                                        .color(SUB),
                                );
                                continue;
                            }
                            if u.selectable_value(
                                &mut self.target,
                                d.link_to(i),
                                Caption::new(page_label(&d.slides[i], i)).size(13.),
                            )
                            .clicked()
                            {
                                u.close()
                            }
                        }
                    },
                );
            });
        note(
            ui,
            "指定页面会跟随排序。上一页、下一页按放映顺序跳过隐藏页。",
        );
    }
    pub(super) fn show(mut self, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if v.selection != Some(self.object)
            || v.objects.multiple()
            || v.revision != self.revision
            || ui.input(|i| i.key_pressed(Key::Escape))
        {
            v.inspector.toggle();
            return;
        }
        let mut panel = sub(ui, r, "slide-link");
        let mut apply = false;
        let mut remove = false;
        Scroller::vertical().show(&mut panel, |u| {
            u.set_width((r.width() - 8.).max(60.));
            let o = &d.slides[v.index].shapes[self.object];
            note(
                u,
                format!("放映时单击「{}」跳转", truncate(o.object_name(), 14)),
            );
            u.add_space(6.);
            segments(u, &mut self.webpage, &[(false, "幻灯片"), (true, "网页")]);
            u.add_space(8.);
            if self.webpage {
                footers::input(u, &mut self.address, "https://example.com");
                if let Some(url) = web(self.address.trim()) {
                    note(
                        u,
                        format!("目标网站  {}", url.origin().ascii_serialization()),
                    );
                } else {
                    note(u, "请输入完整的 HTTP 或 HTTPS 地址，放映时确认后打开。");
                }
            } else {
                self.slides(u, d, v);
            }
            rule(u);
            u.horizontal(|u| {
                apply = action(u, None, "应用链接", true);
                if self.existing {
                    remove = action(u, None, "移除链接", false);
                }
            });
        });
        if apply || remove {
            let target = if remove {
                None
            } else if self.webpage {
                web(self.address.trim()).map(|url| Jump::Web(url.to_string()))
            } else {
                self.target.clone()
            };
            if apply && target.is_none() {
                v.message("请填写有效地址或选择目标页");
            } else {
                match d.set_link(v.index, self.object, target) {
                    Ok(changed) => {
                        if changed {
                            v.edit()
                        }
                        v.message(if remove {
                            "已移除链接"
                        } else {
                            "已设置超链接 · 放映时单击可跳转"
                        });
                        v.inspector.toggle();
                        return;
                    }
                    Err(e) => v.message(e.to_string()),
                }
            }
        }
        v.inspector.link = Some(self);
    }
}
