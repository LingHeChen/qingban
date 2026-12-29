//! Search and open the same tools offered by the active document's menus.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Entry {
    title: &'static str,
    aliases: &'static str,
    path: &'static str,
    open: fn(&mut Tab, &CanvasContext) -> Command,
}

pub(super) const fn entry(
    title: &'static str,
    aliases: &'static str,
    path: &'static str,
    open: fn(&mut Tab, &CanvasContext) -> Command,
) -> Entry {
    Entry {
        title,
        aliases,
        path,
        open,
    }
}

#[derive(Default)]
pub(super) struct Palette {
    tab: usize,
    query: String,
    selected: usize,
    focus: bool,
    previous: Option<Id>,
    recent: Vec<(Kind, &'static str)>,
}

fn find(tab: &mut Tab, ctx: &CanvasContext, replace: bool) -> Command {
    tab.view.find.show_bar(ctx, replace);
    Command::None
}

const COMMON: &[Entry] = &[
    entry(
        "查找内容",
        "搜索文字 定位 find",
        "工具栏 › 查找",
        |t, ctx| find(t, ctx, false),
    ),
    entry(
        "查找替换",
        "替换全部 replace",
        "查找 › 替换",
        |t, ctx| find(t, ctx, true),
    ),
    entry(
        "设置",
        "偏好设置 外观 主题 深色 暗色 模式 文件关联 默认打开方式 备份 触控板 设置 settings dark mode",
        "轻办 › 设置",
        |_, _| Command::Settings,
    ),
    entry(
        "打印预览",
        "页边距 纸张 页面缩放 打印设置 print",
        "工具栏 › 打印",
        |_, _| Command::Print,
    ),
    entry(
        "另存为",
        "保存副本 保存文件 save as",
        "工具栏 › 另存为",
        |_, _| Command::Save(true),
    ),
    entry(
        "恢复 100% 缩放",
        "实际大小 原比例 放大 缩小 重置",
        "状态栏 › 缩放",
        |tab, _| {
            tab.view.fit = false;
            tab.view.zoom = 1.;
            Command::None
        },
    ),
    entry(
        "快捷键与触控板",
        "快捷操作 帮助 手势 双指 设置 关于",
        "首页 › 快捷键",
        |_, _| Command::Help,
    ),
    #[cfg(feature = "mcp")]
    entry(
        "MCP 连接与权限",
        "轻办 Agent 授权 AI 配置",
        "标签栏 › MCP",
        |_, _| Command::Agent,
    ),
];
const PDF: Entry = entry(
    "导出 PDF",
    "另存为PDF 转PDF 保存为PDF 输出",
    "工具栏 › 导出",
    |_, _| Command::Export,
);
const IMAGES: Entry = entry(
    "导出图片",
    "转图片 PNG JPG JPEG 分页 长图 拼接",
    "打印预览 › 导出图片",
    |_, _| Command::Print,
);
const COMPARE: Entry = entry(
    "文档比对",
    "比较文档 对比差异 结构变化 PDF Word",
    "工具栏 › 比对",
    |_, _| Command::Compare,
);

fn mode(t: &mut Tab, ctx: &CanvasContext, value: markdown::Mode) -> Command {
    t.view.md.set_mode(value, ctx);
    t.view.find.stale = true;
    Command::None
}
const MARKDOWN: &[Entry] = &[
    entry(
        "分栏预览",
        "左右对照 分屏 实时预览",
        "工具栏 › 分栏",
        |t, c| mode(t, c, markdown::Mode::Split),
    ),
    entry(
        "编辑源文",
        "源码 编辑模式",
        "工具栏 › 编辑",
        |t, c| mode(t, c, markdown::Mode::Source),
    ),
    entry(
        "预览文档",
        "阅读模式 预览模式",
        "工具栏 › 预览",
        |t, c| mode(t, c, markdown::Mode::Preview),
    ),
];

impl Palette {
    fn draw(&mut self, u: &mut Pane, kind: Kind, choice: &mut Option<Entry>, cancel: &mut bool) {
        let screen = u.ctx().content_rect();
        let width = (screen.width() - 72.).clamp(310., 504.);
        let height = (screen.height() - 205.).clamp(102., 272.);
        u.set_width(width);
        u.spacing_mut().item_spacing = vec2(8., 7.);
        u.horizontal(|u| {
            u.label(Caption::new("搜索功能").font(heavy(17.)).color(INK));
            u.label(Caption::new(kind.label()).size(13.).color(SUB));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                *cancel = tool(u, Icon::Close, "关闭   Esc");
            });
        });
        let prompt = match kind {
            Kind::Word => "例如  套打、页码、修订",
            Kind::Pdf => "例如  转长图、换图、拆分",
            Kind::Sheet | Kind::Csv => "例如  对账、透视表、填充空白",
            Kind::Slides => "例如  幻灯片浏览、备注、放映",
            Kind::Markdown => "例如  分栏、预览、导出 PDF",
        };
        let id = u.id().with("tools-query");
        if self.focus {
            edit::focus(u, id, 0, 0);
        }
        let keyboard = self.focus || u.memory(|m| m.has_focus(id));
        let mut step = 0;
        let mut run = false;
        if keyboard && !Popup::is_any_open(u.ctx()) {
            u.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    step = -1;
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    step = 1;
                }
                run = i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        let out = TextField::singleline(&mut self.query)
            .id(id)
            .hint_text(prompt)
            .desired_width(width)
            .show(u);
        menus::text(&out, &self.query);
        let reset = self.focus || out.response.changed();
        self.focus &= !out.response.has_focus();
        let list = self.results(kind);
        if reset {
            self.selected = 0;
        }
        self.selected = self
            .selected
            .saturating_add_signed(step)
            .min(list.len().saturating_sub(1));
        if run {
            *choice = list.get(self.selected).copied();
        }
        let mut scroll = Scroller::vertical()
            .id_salt("available-tools")
            .max_height(height)
            .auto_shrink([false, false]);
        if reset {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(u, |u| {
            u.spacing_mut().item_spacing.y = 0.;
            u.set_min_height(height);
            if list.is_empty() {
                u.add_space(16.);
                u.label(Caption::new("没有匹配的功能，请换个关键词试试").color(SUB));
            }
            for (n, item) in list.iter().enumerate() {
                let (rect, hit) =
                    u.allocate_exact_size(vec2(width - 10., 34.), Interaction::click());
                let selected = n == self.selected;
                if selected && step != 0 {
                    u.scroll_to_rect(rect, None);
                }
                if !u.clip_rect().intersects(rect) {
                    continue;
                }
                if hit.clicked() {
                    *choice = Some(*item);
                }
                if selected || hit.hovered() {
                    u.painter()
                        .rect_filled(rect, 5, if selected { MINT } else { PALE });
                }
                hit.on_hover_cursor(Cursor::PointingHand);
                label(
                    u.painter(),
                    rect.left_center() + vec2(10., 0.),
                    Align2::LEFT_CENTER,
                    item.title,
                    if selected { heavy(13.5) } else { font(13.5) },
                    if selected { GREEN } else { TEXT },
                );
                let mut path = rect;
                path.min.x += (width * 0.47).max(150.);
                label(
                    &u.painter().with_clip_rect(path),
                    rect.right_center() - vec2(10., 0.),
                    Align2::RIGHT_CENTER,
                    item.path,
                    font(12.),
                    SUB,
                );
            }
        });
        u.separator();
        u.horizontal(|u| {
            u.label(
                Caption::new(format!("{} 项", list.len()))
                    .size(12.)
                    .color(SUB),
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                u.label(
                    Caption::new("↑ ↓ 选择     Enter 打开     Esc 关闭")
                        .size(12.)
                        .color(SUB),
                );
            });
        });
    }

    fn results(&self, kind: Kind) -> Vec<Entry> {
        let tools = match kind {
            Kind::Sheet | Kind::Csv => grid::catalog::ITEMS,
            Kind::Pdf => pdf::catalog::ITEMS,
            Kind::Word => word::catalog::ITEMS,
            Kind::Slides => slides::catalog::ITEMS,
            Kind::Markdown => MARKDOWN,
        };
        let mut items = tools.to_vec();
        if kind == Kind::Sheet {
            items.extend_from_slice(grid::catalog::XLSX);
        }
        if matches!(kind, Kind::Word | Kind::Pdf) {
            items.push(COMPARE);
        }
        if kind != Kind::Pdf {
            items.push(PDF);
            items.push(IMAGES);
        }
        items.extend_from_slice(COMMON);
        let query = self.query.trim().to_ascii_lowercase();
        if query.is_empty() {
            items.sort_by_key(|e| {
                self.recent
                    .iter()
                    .position(|r| r == &(kind, e.title))
                    .unwrap_or(usize::MAX)
            });
            return items;
        }
        let needle = query.split_whitespace().collect::<String>();
        let mut ranked = items
            .into_iter()
            .filter_map(|e| {
                let title = e.title.to_ascii_lowercase().replace(' ', "");
                let rank = if title == needle {
                    0
                } else if title.starts_with(&needle) {
                    1
                } else if title.contains(&needle) {
                    2
                } else {
                    let all = format!("{} {} {}", title, e.aliases, e.path).to_ascii_lowercase();
                    if !query.split_whitespace().all(|term| all.contains(term)) {
                        return None;
                    }
                    3
                };
                Some((rank, e))
            })
            .collect::<Vec<_>>();
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, e)| e).collect()
    }
}

impl App {
    pub(super) fn open_palette(&mut self, ctx: &CanvasContext) {
        let Some(i) = self.current else { return };
        let tab = &self.tabs[i];
        if tab.view.grid.editing_cell() {
            self.say("请先确认或取消当前单元格输入", false);
            return;
        }
        Popup::close_all(ctx);
        self.palette = Palette {
            tab: tab.id,
            focus: true,
            previous: ctx.memory(|m| m.focused()),
            recent: std::mem::take(&mut self.palette.recent),
            ..Default::default()
        };
        self.prompt = Some(Prompt::Palette);
    }
    pub(super) fn palette_dialog(&mut self, ctx: &CanvasContext) {
        let Some(i) = self
            .current
            .filter(|&i| self.tabs[i].id == self.palette.tab)
        else {
            self.prompt = None;
            return;
        };
        let kind = self.tabs[i].body.kind();
        let mut choice = None;
        let mut cancel = false;
        let modal = Modal::new(Id::new("search-tools"))
            .backdrop_color(Ink::from_black_alpha(48))
            .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(17))
            .show(ctx, |u| {
                self.palette.draw(u, kind, &mut choice, &mut cancel)
            });
        if cancel
            || modal.should_close()
            || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::P))
        {
            self.prompt = None;
            ctx.memory_mut(|m| {
                m.stop_text_input();
                if let Some(id) = self.palette.previous.take() {
                    m.request_focus(id);
                }
            });
            ctx.request_repaint();
        } else if let Some(tool) = choice {
            self.prompt = None;
            ctx.memory_mut(|m| m.stop_text_input());
            self.palette.recent.retain(|r| *r != (kind, tool.title));
            self.palette.recent.insert(0, (kind, tool.title));
            self.palette.recent.truncate(12);
            let cmd = (tool.open)(&mut self.tabs[i], ctx);
            self.run(ctx, cmd);
            ctx.request_repaint();
        }
    }
}
