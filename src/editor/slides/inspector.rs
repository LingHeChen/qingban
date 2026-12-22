//! Slide settings, editable builds and private notes. The panel is an editor
//! tool only: none of its widgets are part of the audience or print scene.
use super::super::form::{choose, field, note, rule, segments};
use super::*;
use animation::{Clock, Sample};
use qingban::office::slides::{BuildKind, BuildStart, Change, Direction, TransitionKind as K};
use std::sync::Arc;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Page {
    #[default]
    Transition,
    Animation,
    Layers,
    Notes,
}
enum Preview {
    Page(transition::Outgoing),
    Step(Clock),
}
pub(in crate::editor) struct Inspector {
    open: bool,
    section: Page,
    preview: Option<Preview>,
    kind: BuildKind,
    timing: Timing,
    build: Option<usize>,
}
impl Default for Inspector {
    fn default() -> Self {
        Self {
            open: false,
            section: Page::default(),
            preview: None,
            kind: BuildKind::Fade,
            timing: Timing {
                duration: 0.5,
                delay: 0.,
                start: BuildStart::Click,
            },
            build: None,
        }
    }
}
impl Inspector {
    pub(in crate::editor) fn layout(&self) -> (bool, u8, bool) {
        (self.open, self.section as u8, self.preview.is_some())
    }
    pub(in crate::editor) fn reset_preview(&mut self) {
        self.preview = None;
        self.build = None;
    }
    pub(super) fn open(&mut self) {
        self.open = true;
    }
    pub(in crate::editor) fn visible(&self) -> bool {
        self.open
    }
    pub(in crate::editor) fn toggle(&mut self) {
        self.open = !self.open;
        self.reset_preview();
    }
}
fn time(ui: &Pane) -> f64 {
    ui.input(|i| i.time.unwrap_or_default())
}
fn full_sample(slide: &Slide) -> Sample {
    let clock = Clock {
        step: slide.scene.animation.clicks(),
        start: 0.,
    };
    Sample::at(
        &slide.scene.animation,
        clock,
        &HashMap::new(),
        f64::INFINITY,
    )
}
fn start(v: &mut View, preview: Preview) {
    v.editing = false;
    v.focus = None;
    v.media.leave_page();
    v.inspector.preview = Some(preview);
}
pub(super) fn preview(ui: &mut Pane, d: &Deck, v: &mut View, area: Rect) -> bool {
    let Some(preview) = v.inspector.preview.take() else {
        return false;
    };
    let now = time(ui);
    let slide = &d.slides[v.index];
    let (elapsed, total) = match &preview {
        Preview::Page(old) => (now - old.start, slide.scene.transition.duration),
        Preview::Step(clock) => (
            clock.elapsed(now),
            slide.scene.animation.duration(clock.step),
        ),
    };
    let resp = ui.interact(
        area,
        ui.id().with("end-slide-preview"),
        Interaction::click(),
    );
    if elapsed > total + 0.75 || resp.clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
        return false;
    }
    let size = vec2(d.width, d.height);
    let s = ((area.width() - 48.) / d.width)
        .min((area.height() - 64.) / d.height)
        .max(0.01);
    let page = Rect::from_center_size(area.center(), size * s);
    let mut u = sub(ui, area, "preview-slide");
    match &preview {
        Preview::Page(old) => {
            let first = Sample::at(
                &slide.scene.animation,
                Clock::new(now),
                &HashMap::new(),
                now,
            );
            transition::draw(&mut u, d, v, page, old, &first, now)
        }
        Preview::Step(clock) => {
            let sample = Sample::at(&slide.scene.animation, *clock, &HashMap::new(), now);
            paint::slide(&mut u, page, d.width, slide, v, false, Some(&sample));
        }
    }
    let width = page.width() * (elapsed / total.max(0.01)).clamp(0., 1.) as f32;
    u.painter().rect_filled(
        Rect::from_min_size(page.left_bottom(), vec2(width, 2.)),
        0,
        GREEN,
    );
    v.inspector.preview = Some(preview);
    ui.ctx()
        .request_repaint_after(Duration::from_millis(if elapsed < total {
            16
        } else {
            100
        }));
    true
}

fn transition(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    use K::*;
    let page = &d.slides[v.index];
    let original = &page.scene.transition;
    let mut t = original.clone();
    let mut hidden = page.scene.hidden;
    let mut kind = t.kind;
    title(ui, "进入此页");
    field(ui, "效果", |u| {
        choose(
            u,
            &mut kind,
            &[
                (Cut, "无切换"),
                (Fade, "淡化"),
                (Morph, "平滑切换"),
                (Push, "推进"),
                (Wipe, "擦除"),
                (Cover, "覆盖"),
                (Pull, "揭开"),
                (Split, "拆分"),
                (Blinds, "百叶窗"),
                (Strips, "斜纹"),
                (Bars, "随机线条"),
                (Comb, "梳理"),
                (Dissolve, "溶解"),
                (Wheel, "轮辐"),
                (Airplane, "纸飞机"),
                (Newsflash, "旋转切入"),
                (Checker, "棋盘"),
                (Zoom, "缩放"),
                (Diamond, "菱形"),
                (Circle, "圆形"),
                (Plus, "十字"),
                (Box, "方框"),
            ],
        )
    });
    if kind != t.kind {
        t.set_kind(kind);
    }
    if let Some(fallback) = &t.substitute {
        note(
            ui,
            format!("原效果 {} 在放映时采用兼容效果。", short(fallback, 14)),
        );
    }
    if kind != Cut || t.black {
        field(ui, "时长", |u| seconds(u, &mut t.duration, 0.05, 60.));
    }
    if matches!(kind, Push | Wipe | Cover | Pull | Strips) {
        let mut dirs = vec![];
        if kind != Strips {
            dirs.extend([
                (Direction::Left, "向左"),
                (Direction::Right, "向右"),
                (Direction::Up, "向上"),
                (Direction::Down, "向下"),
            ]);
        }
        if matches!(kind, Cover | Pull | Strips) {
            dirs.extend([
                (Direction::UpLeft, "向左上"),
                (Direction::UpRight, "向右上"),
                (Direction::DownLeft, "向左下"),
                (Direction::DownRight, "向右下"),
            ]);
        }
        field(ui, "方向", |u| choose(u, &mut t.direction, &dirs));
    }
    if matches!(kind, Blinds | Bars | Checker | Comb | Split) {
        field(ui, "排列", |u| {
            segments(u, &mut t.vertical, &[(false, "水平"), (true, "垂直")])
        });
    }
    if matches!(kind, Box | Zoom | Plus | Split) {
        field(ui, "方向", |u| {
            segments(u, &mut t.inward, &[(false, "向外"), (true, "向内")])
        });
    }
    if kind == Wheel {
        field(ui, "轮辐", |u| {
            choose(
                u,
                &mut t.spokes,
                &[
                    (1, "单轮辐"),
                    (2, "双轮辐"),
                    (3, "三个"),
                    (4, "四个"),
                    (8, "八个"),
                ],
            )
        });
    }
    if kind == Fade {
        ui.checkbox(&mut t.black, "通过黑色淡化");
    }
    rule(ui);
    title(ui, "换页方式");
    ui.checkbox(&mut t.on_click, "单击鼠标换页");
    let mut auto = t.after.is_some();
    if ui.checkbox(&mut auto, "计时自动换页").changed() {
        t.after = auto.then_some(5.)
    }
    if let Some(after) = &mut t.after {
        field(ui, "等待", |u| seconds(u, after, 0., 86400.))
    }
    ui.checkbox(&mut hidden, "顺序放映时隐藏此页");
    let changed = original != &t;
    if changed || hidden != page.scene.hidden {
        let continuous = t.kind == original.kind
            && (t.duration != original.duration
                || t.after.is_some() && original.after.is_some() && t.after != original.after);
        let slide = &mut d.slides[v.index];
        slide.set_hidden(hidden);
        *slide.transition_mut() = t;
        v.inspector.reset_preview();
        if continuous {
            v.typing(8000000 + v.index as u64)
        } else {
            v.edit()
        }
    }
    ui.add_space(6.);
    if action(ui, Some(Icon::PlaySolid), "预览切换", false) {
        let old = if let Some(prev) = show::neighbor(d, v.index, false) {
            transition::Outgoing::new(
                prev,
                &d.slides[prev],
                &d.slides[v.index],
                full_sample(&d.slides[prev]),
                time(ui),
            )
        } else {
            transition::Outgoing::opening(time(ui))
        };
        start(v, Preview::Page(old))
    }
    if v.reduce_motion || v.manual_slides {
        note(
            ui,
            match (v.reduce_motion, v.manual_slides) {
                (true, true) => "已启用减少动态效果和手动翻页。",
                (true, false) => "已启用减少动态效果。",
                _ => "已启用手动翻页。",
            },
        );
    }
}
fn seconds(ui: &mut Pane, value: &mut f64, lo: f64, hi: f64) {
    if ui
        .add_sized(
            [106., 29.],
            DragValue::new(value)
                .suffix(" 秒")
                .speed(0.025)
                .max_decimals(3)
                .range(lo..=hi),
        )
        .changed()
    {
        *value = (*value * 1000.).round() / 1000.;
    }
}
fn title(ui: &mut Pane, s: impl Into<String>) {
    ui.label(Caption::new(s.into()).font(heavy(13.5)).color(TEXT));
}
fn short(s: &str, n: usize) -> String {
    let value = s.trim().lines().next().unwrap_or("");
    if let Some((at, _)) = value.char_indices().nth(n) {
        format!("{}…", &value[..at])
    } else {
        value.into()
    }
}
fn name(o: &Object) -> String {
    if !o.text.trim().is_empty() {
        short(&o.text, 16)
    } else {
        short(o.object_name(), 16)
    }
}
fn row(ui: &mut Pane, label_text: &str, sub: &str, selected: bool) -> Hit {
    let (r, hit) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Interaction::click());
    let fg = if selected { GREEN } else { TEXT };
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(
        r,
        5,
        if selected {
            MINT
        } else if hit.hovered() {
            HOVER
        } else {
            WHITE
        },
    );
    let left = r.left_center() + vec2(8., 0.);
    label(
        &p,
        left,
        Align2::LEFT_CENTER,
        label_text,
        font(12.5),
        if selected { GREEN } else { SUB },
    );
    label(
        &p,
        left + vec2(57., 0.),
        Align2::LEFT_CENTER,
        sub,
        font(13.),
        fg,
    );
    hit.on_hover_cursor(Cursor::PointingHand)
}

#[derive(Clone, Copy)]
struct Timing {
    start: BuildStart,
    duration: f64,
    delay: f64,
}
impl Timing {
    fn fields(&mut self, ui: &mut Pane, kind: BuildKind, first: bool, can_auto: bool) {
        use BuildStart::*;
        if first && !can_auto {
            self.start = Click;
            note(ui, "在原稿动画后单击开始")
        } else {
            field(ui, "开始", |u| {
                let mut modes = vec![(Click, "单击时")];
                if first {
                    if self.start == After {
                        self.start = With;
                    }
                    modes.push((With, "进入此页时"));
                } else {
                    modes.extend([(With, "与上一动画同时"), (After, "上一动画之后")]);
                }
                choose(u, &mut self.start, &modes);
            });
        }
        if !kind.instant() {
            field(ui, "时长", |u| seconds(u, &mut self.duration, 0.05, 60.));
        }
        field(ui, "延迟", |u| seconds(u, &mut self.delay, 0., 60.));
    }
    fn values(self, kind: BuildKind) -> (u32, BuildStart, u32) {
        let ms = if kind.instant() {
            0
        } else {
            (self.duration * 1000.).round() as u32
        };
        (ms, self.start, (self.delay * 1000.).round() as u32)
    }
}
fn preview_step(v: &mut View, ui: &Pane, i: usize) {
    start(
        v,
        Preview::Step(Clock {
            step: i,
            start: time(ui),
        }),
    );
}
fn animation(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    let slide = &mut d.slides[v.index];
    let kinds = [
        (BuildKind::Appear, "出现"),
        (BuildKind::Fade, "淡入"),
        (BuildKind::Wipe, "向右擦除"),
        (BuildKind::Fly, "自下飞入"),
        (BuildKind::Zoom, "放大进入"),
        (BuildKind::Spin, "旋转一圈"),
        (BuildKind::FadeOut, "淡出"),
        (BuildKind::Disappear, "消失"),
    ];
    let current = v.selection.filter(|j| {
        !v.objects.multiple()
            && slide
                .shapes
                .get(*j)
                .is_some_and(|s| objects::selectable(s) && s.media.is_none())
    });
    let auto = slide.can_start_automatically();
    if let Some(j) = current.filter(|_| slide.can_append_build()) {
        title(
            ui,
            format!("添加效果  ·  {}", short(&name(&slide.shapes[j]), 13)),
        );
        field(ui, "动画", |u| choose(u, &mut v.inspector.kind, &kinds));
        let kind = v.inspector.kind;
        v.inspector
            .timing
            .fields(ui, kind, slide.builds().is_empty(), auto);
        if action(ui, Some(Icon::Plus), "添加动画", true) {
            let (ms, begin, delay) = v.inspector.timing.values(kind);
            match slide.add_timed_build(j, kind, ms, begin, delay) {
                Ok(()) => {
                    v.edit();
                    v.inspector.build = Some(slide.builds().len() - 1);
                    preview_step(v, ui, slide.scene.animation.clicks());
                }
                Err(e) => v.message(e.to_string()),
            }
        }
    } else if slide.can_append_build() {
        note(ui, "选中一个文本框、图片或组合，设置进入、强调或退出动画。")
    } else {
        note(ui, "此页使用特殊时间轴，可预览原有动画。")
    }
    rule(ui);
    let a = &slide.scene.animation;
    title(ui, format!("播放顺序  ·  {} 次单击", a.clicks()));
    if a.steps.iter().all(|s| s.effects.is_empty()) {
        note(ui, "此页没有动画。")
    }
    let imported = slide.imported_clicks();
    let own_auto = slide
        .builds()
        .first()
        .is_some_and(|b| b.start != BuildStart::Click);
    let original = a.steps.iter().take(if own_auto { 0 } else { imported + 1 });
    let target = |id| {
        slide
            .shapes
            .iter()
            .enumerate()
            .find(|(_, s)| s.shape_id() == id)
    };
    let mut has_imported = false;
    let select = |v: &mut View, id| {
        if let Some((j, o)) = target(id)
            && objects::selectable(o)
        {
            objects::select(v, Some(j));
        }
    };
    for (i, step) in original.enumerate() {
        let Some(effect) = step.effects.first() else {
            continue;
        };
        has_imported = true;
        let kind = match effect.change {
            Change::Appear => "出现",
            Change::Fade if effect.phase == qingban::office::slides::Phase::Exit => "淡出",
            Change::Fade => "淡入",
            Change::Wipe(_) => "擦除",
            Change::Fly(_) => "飞入",
            Change::Split(..) => "拆分",
            Change::Zoom(_) => "缩放",
            Change::Keyframes(_) => "组合关键帧",
            Change::Transform { .. } => "变换",
            Change::Motion(_) => "路径",
            Change::Color { .. } => "变色",
        };
        let tag = if i == 0 {
            "自动".to_owned()
        } else {
            format!("{i}  {kind}")
        };
        let summary = if step.effects.len() > 1 {
            format!("{} 个效果  ·  {:.1} 秒", step.effects.len(), step.duration)
        } else {
            target(effect.target)
                .map_or_else(|| format!("对象 {}", effect.target), |(_, s)| name(s))
        };
        if row(ui, &tag, &short(&summary, 12), false)
            .on_hover_text("预览原稿中的这一步")
            .clicked()
        {
            v.inspector.build = None;
            select(v, effect.target);
            preview_step(v, ui, i);
        }
    }
    if has_imported {
        note(ui, "原稿动画可预览，新增效果可修改和排序。")
    }
    let (mut remove, mut shift, mut update) = (None, None, None);
    let mut i = imported;
    for (index, b) in slide.builds().iter().copied().enumerate() {
        if b.start == BuildStart::Click {
            i += 1
        }
        let tag = match b.start {
            BuildStart::Click => format!("单击 {i}"),
            _ if index == 0 => "自动".into(),
            BuildStart::With => "同时".into(),
            BuildStart::After => "接续".into(),
        };
        let kind_label = kinds.iter().find(|e| e.0 == b.kind).map_or("", |e| e.1);
        let caption =
            target(b.target).map_or_else(|| format!("对象 {}", b.target), |(_, s)| name(s));
        let label = format!("{kind_label}  ·  {}", short(&caption, 7));
        let selected = v.inspector.build == Some(index);
        if row(ui, &tag, &label, selected)
            .on_hover_text("单击预览此组并修改效果")
            .clicked()
        {
            v.inspector.build = Some(index);
            select(v, b.target);
            preview_step(v, ui, i);
        }
        if selected {
            ui.push_id(("edit-build", index), |u| {
                let mut kind = b.kind;
                let mut timing = Timing {
                    duration: if b.millis == 0 {
                        0.5
                    } else {
                        b.millis as f64 / 1000.
                    },
                    delay: b.delay as f64 / 1000.,
                    start: b.start,
                };
                field(u, "效果", |u| choose(u, &mut kind, &kinds));
                timing.fields(u, kind, index == 0, auto);
                let (ms, begin, delay) = timing.values(kind);
                if (kind, ms, begin, delay) != (b.kind, b.millis, b.start, b.delay) {
                    update = Some((
                        index,
                        kind,
                        ms,
                        begin,
                        delay,
                        kind == b.kind && begin == b.start,
                    ));
                }
                u.horizontal(|u| {
                    if button(u, Icon::Up, "提前一步", false, index > 0) {
                        shift = Some((index, index.saturating_sub(1)))
                    }
                    if button(
                        u,
                        Icon::Down,
                        "延后一步",
                        false,
                        index + 1 < slide.builds().len(),
                    ) {
                        shift = Some((index, index + 1))
                    }
                    if tool(u, Icon::Trash, "移除此动画") {
                        remove = Some(index)
                    }
                    if u.button("预览").clicked() {
                        preview_step(v, u, i)
                    }
                });
            });
        }
    }
    if !a.triggers.is_empty() {
        note(
            ui,
            format!("另有 {} 个对象触发器，放映时单击触发。", a.triggers.len()),
        )
    }
    let mut typing = None;
    let result = if let Some(index) = remove {
        v.inspector.build = None;
        slide.remove_build(index)
    } else if let Some((a, b)) = shift {
        v.inspector.build = Some(b);
        slide.move_build(a, b)
    } else if let Some((n, k, t, begin, delay, continuous)) = update {
        if continuous {
            typing = Some(31000000 + n as u64);
        }
        slide.retime_build(n, k, t, begin, delay)
    } else {
        return;
    };
    v.inspector.preview = None;
    match result {
        Ok(()) => {
            if let Some(key) = typing {
                v.typing(key)
            } else {
                v.edit()
            }
        }
        Err(e) => v.message(e.to_string()),
    }
}
pub(super) fn insert_shape(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    use qingban::office::slides::BasicShape::*;
    edit::dropdown_width(ui, "形状", 154., |u| {
        u.set_min_width(140.);
        for (kind, label, aspect) in [
            (Rectangle, "矩形", 1.6),
            (Rounded, "圆角矩形", 1.6),
            (Ellipse, "圆形", 1.),
            (Triangle, "三角形", 1.15),
            (Diamond, "菱形", 1.),
            (Hexagon, "六边形", 1.15),
            (Arrow, "向右箭头", 2.),
        ] {
            if menus::item(u, label, "", true) {
                let page = &mut d.slides[v.index];
                let h = d.height.min(d.width) * 0.22;
                let w = h * aspect;
                let xy = [0.5 * (d.width - w), 0.5 * (d.height - h), w, h];
                let mut obj = Object::solid(kind, xy, 0x087a68);
                Arc::make_mut(&mut obj.design).name =
                    format!("{} {}", label, page.shapes.len() + 1);
                obj.style.color = 0xffffff;
                page.shapes.push(obj);
                objects::select(v, Some(page.shapes.len() - 1));
                v.inspector.section = Page::Layers;
                v.inspector.open();
                v.inspector.reset_preview();
                v.edit();
            }
        }
    })
}

fn properties(ui: &mut Pane, o: &mut Object, v: &mut View, j: usize) {
    if o.media.is_none() {
        field(ui, "名称", |u| {
            let mut name = o.design.name.clone();
            let w = (u.available_width() - 16.).max(60.);
            let f = TextField::singleline(&mut name)
                .id(u.id().with(("rename", o.shape_id(), j, v.revision)))
                .desired_width(w)
                .min_size(vec2(w, 28.))
                .hint_text("对象名称")
                .font(font(13.))
                .show(u);
            menus::text(&f, &name);
            if name != o.design.name {
                Arc::make_mut(&mut o.design).name = name;
                v.typing(7200000 + j as u64);
            }
            f.response
                .on_hover_text("相邻页使用相同的 !!名称 可指定平滑切换的配对对象");
        });
    }
    if o.can_fill() {
        field(ui, "填充", |u| {
            let label = if o.design.paint.as_ref().is_some_and(|p| p.pattern.is_some()) {
                "图案".to_string()
            } else if o.design.paint.as_ref().is_some_and(|p| p.stops.len() > 1) {
                "渐变".to_string()
            } else {
                o.fill.map_or_else(|| "无".into(), |v| format!("#{v:06X}"))
            };
            let r = u
                .menu_with_width(
                    Caption::new(format!("       {label}  ")).size(12.),
                    152.,
                    |u| {
                        if let Some(c) = edit::palette(u, o.fill) {
                            o.set_fill(Some(c));
                            v.edit();
                        }
                    },
                )
                .response
                .rect;
            frame(
                u.painter(),
                Rect::from_center_size(r.left_center() + vec2(14., 0.), Delta::splat(15.)),
                3,
                o.fill.map_or(WHITE, rgb),
                LINE,
            );
            if u.button("无填充").clicked() && o.fill.is_some() {
                o.set_fill(None);
                v.edit();
            }
        });
    }
}
pub(super) fn dimensions(ui: &mut Pane, o: &mut Object, v: &mut View, j: usize, page: Delta) {
    let mut value = [o.x, o.y, o.w, o.h];
    let mut changed = None;
    let span = [page.x, page.y, page.x, page.y];
    ui.push_id(("frame", o.shape_id(), j, v.revision), |u| {
        for (row, caption) in ["位置", "尺寸"].into_iter().enumerate() {
            field(u, caption, |u| {
                let w = ((u.available_width() - 6.) / 2.).clamp(65., 94.);
                for k in row * 2..row * 2 + 2 {
                    let limit = span[k] * 3.;
                    let min = if row == 0 { -limit } else { 0.1 };
                    let which = ["X  ", "Y  ", "宽  ", "高  "][k];
                    let hit = u.add_sized(
                        [w, 28.],
                        DragValue::new(&mut value[k])
                            .prefix(which)
                            .range(min..=limit)
                            .speed(0.25)
                            .max_decimals(2),
                    );
                    if hit.changed() {
                        changed = Some(k)
                    }
                    hit.on_hover_text("单位为磅。单击输入数值，或左右拖动微调。");
                }
            });
        }
        u.horizontal(|u| {
            u.checkbox(&mut v.objects.preserve_aspect, "锁定宽高比");
            u.label(Caption::new("单位为磅").size(12.).color(SUB));
        });
    });
    if let Some(k) = changed {
        let [x, y, w, h] = value;
        let size = if k >= 2 && v.objects.preserve_aspect {
            proportional(vec2(o.w, o.h), if k == 2 { w / o.w } else { h / o.h }, page)
        } else {
            vec2(w, h)
        };
        if [x, y, size.x, size.y] != [o.x, o.y, o.w, o.h] {
            (o.x, o.y, o.w, o.h) = (x, y, size.x, size.y);
            v.typing(7300000 + 4 * j as u64 + k as u64);
        }
    }
}
fn proportional(original: Delta, ratio: f32, page: Delta) -> Delta {
    let lower = (0.1 / original.x).max(0.1 / original.y).min(1.);
    let upper = (page.x * 3. / original.x)
        .min(page.y * 3. / original.y)
        .max(1.);
    original * ratio.clamp(lower, upper)
}
fn layers(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    ui.horizontal(|u| {
        title(u, "对象顺序");
        insert_shape(u, d, v);
    });
    let page = &mut d.slides[v.index];
    note(ui, "上方对象在前，按住 Shift 可多选。");
    if v.selection.is_some() {
        let mut move_action = None;
        ui.horizontal(|u| {
            for (icon, tip, key) in [
                (Icon::Up, "上移一层", objects::Action::Raise),
                (Icon::Down, "下移一层", objects::Action::Lower),
                (Icon::Duplicate, "复制所选对象", objects::Action::Duplicate),
                (Icon::Trash, "删除所选对象", objects::Action::Delete),
            ] {
                if tool(u, icon, tip) {
                    move_action = Some(key)
                }
            }
        });
        if let Some(action) = move_action {
            objects::apply(d, v, action);
            return;
        }
    }
    if let Some(j) = v.selection
        && !v.objects.multiple()
        && let Some(o) = page.shapes.get_mut(j).filter(|o| objects::selectable(o))
    {
        properties(ui, o, v, j);
        let mut angle = o.design.rotation;
        field(ui, "旋转", |u| {
            u.add_sized(
                [92., 28.],
                DragValue::new(&mut angle)
                    .range(-360.0..=360.0)
                    .max_decimals(1)
                    .suffix("°"),
            );
            if tool(u, Icon::Rotate, "顺时针旋转 90°") {
                angle = (angle + 90.).rem_euclid(360.);
            }
            if u.button("复位").clicked() {
                angle = 0.;
            }
        });
        if angle != o.design.rotation {
            Arc::make_mut(&mut o.design).rotation = angle;
            v.typing(7100000 + j as u64)
        }
        dimensions(ui, o, v, j, vec2(d.width, d.height));
    }
    if let Some(o) = v
        .selection
        .and_then(|j| page.shapes.get(j))
        .filter(|o| o.design.name.starts_with("!!"))
    {
        if page
            .shapes
            .iter()
            .filter(|s| !s.design.hidden && s.design.name == o.design.name)
            .count()
            > 1
        {
            note(ui, "本页有重名对象。请使用唯一的 !!名称 进行平滑切换。")
        } else {
            note(ui, "平滑切换会优先匹配相邻页的同名对象。")
        }
    }
    rule(ui);
    for (j, o) in page
        .shapes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, o)| !o.design.hidden)
    {
        let tag = if o.design.locked {
            "只读"
        } else if o.media.is_some() {
            "媒体"
        } else if o.image.is_some() {
            "图片"
        } else if o.design.group.is_some() {
            "组合"
        } else if !o.text.is_empty() {
            "文字"
        } else {
            "图形"
        };
        let hit = row(ui, tag, &short(&name(o), 12), objects::selected(v, j));
        if hit.on_hover_text(o.object_name()).clicked() && objects::selectable(o) {
            if ui.input(|i| i.modifiers.shift || i.modifiers.command) {
                objects::toggle(v, j)
            } else {
                objects::select(v, Some(j));
            }
        }
    }
    if page.shapes.is_empty() {
        note(ui, "此页没有独立对象。");
    }
    if !page.scene.underlay.is_empty() {
        note(
            ui,
            format!(
                "另有 {} 个母版和版式对象，编辑时受到保护。",
                page.scene.underlay.len()
            ),
        )
    }
    if !page.scene.unsupported.is_empty() {
        note(
            ui,
            format!(
                "部分内容已简化显示，包括{}。",
                page.scene.unsupported.join("、")
            ),
        )
    }
}
fn notes(ui: &mut Pane, d: &mut Deck, v: &mut View) {
    let page = &mut d.slides[v.index];
    title(ui, "演讲者备注");
    note(ui, "放映时按 P 打开演讲者视图。备注只显示在讲者窗口。");
    let width = ui.available_width();
    if page.scene.notes_read_only {
        note(ui, "此页的备注结构较复杂，仅支持查看。");
        ui.add(crate::controls::Label::new(page.notes()).wrap());
    } else {
        let mut text = page.notes().to_owned();
        let field = TextField::multiline(&mut text)
            .id(ui.id().with(("notes", v.index, v.revision)))
            .font(font(14.))
            .hint_text("写下这一页的讲解要点…")
            .desired_rows(8)
            .desired_width(width - 20.)
            .min_size(vec2(width, 168.))
            .margin(Margin::symmetric(10, 9))
            .show(ui);
        menus::text(&field, &text);
        if text != page.notes() {
            *page.notes_mut().unwrap() = text;
            v.typing(23000000 + v.index as u64)
        }
    }
    ui.add_space(4.);
    if action(ui, Some(Icon::PlaySolid), "演讲者视图", false) {
        v.start_presentation(ui.ctx(), true);
        if let Some(show) = &mut v.presentation {
            show.speaker = true
        }
    }
}
pub(super) fn show(ui: &mut Pane, d: &mut Deck, v: &mut View, area: &mut Rect) {
    let width = area.width().min(280.);
    let pane = Rect::from_min_size(
        area.right_top() - vec2(width, 0.),
        vec2(width, area.height()),
    );
    area.max.x = pane.left();
    ui.painter().rect_filled(pane, 0, WHITE);
    line(ui.painter(), pane.left_top(), pane.left_bottom(), LINE);
    let mut r = pane.shrink2(vec2(13., 11.));
    let head = Rect::from_min_size(r.min, vec2(r.width(), 31.));
    label(
        ui.painter(),
        head.left_center(),
        Align2::LEFT_CENTER,
        format!("第 {} 页", v.index + 1),
        heavy(15.),
        TEXT,
    );
    let mut close = strip(
        ui,
        Rect::from_min_size(head.right_top() - vec2(31., 0.), vec2(31., 31.)),
        "close-pane",
    );
    if tool(&mut close, Icon::Close, "关闭侧栏") {
        v.inspector.toggle();
        return;
    }
    r.min.y += 39.;
    let mut header = sub(
        ui,
        Rect::from_min_size(r.min, vec2(r.width(), 32.)),
        "inspector-tabs",
    );
    let mut section = v.inspector.section;
    segments(
        &mut header,
        &mut section,
        &[
            (Page::Transition, "切换"),
            (Page::Animation, "动画"),
            (Page::Layers, "对象"),
            (Page::Notes, "备注"),
        ],
    );
    if section != v.inspector.section {
        v.inspector.section = section;
        v.inspector.reset_preview();
    }
    r.min.y += 46.;
    let mut panel = sub(ui, r, ("inspector", v.index, section));
    Scroller::vertical()
        .id_salt(("inspector-content", v.index, section))
        .show(&mut panel, |u| {
            u.set_width(width - 33.);
            u.spacing_mut().item_spacing.y = 7.;
            u.spacing_mut().interact_size.y = 29.;
            match section {
                Page::Transition => transition(u, d, v),
                Page::Animation => animation(u, d, v),
                Page::Layers => layers(u, d, v),
                Page::Notes => notes(u, d, v),
            }
            u.add_space(10.);
        });
}
