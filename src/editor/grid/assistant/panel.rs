use super::*;

impl Function {
    fn tip(&self, n: usize) -> &'static str {
        match (self.name, n) {
            ("VLOOKUP" | "XLOOKUP", 0) => "要查找的值，可以输入数值、文本或单元格地址",
            ("VLOOKUP", 1) => "选择数据区域，查找值必须在区域的第一列",
            ("VLOOKUP", 2) => "从查找区域最左列开始计数，第一列为 1",
            ("VLOOKUP", 3) => "0 精确匹配（推荐） · 1 或省略为近似匹配，首列需升序",
            ("XLOOKUP", 1) => "选择要搜索的单行或单列",
            ("XLOOKUP", 2) => "返回区域的单元格数量须与查找数组一致",
            ("XLOOKUP", 3) => "找不到匹配项时返回的内容，例如 \"未找到\"",
            ("XLOOKUP", 4) => "当前支持 0 或省略：精确匹配",
            ("XLOOKUP", 5) => "1 从前往后搜索，-1 从后往前搜索",
            ("IF", 0) => "逻辑判断，例如 A2>0",
            ("IF", 1) => "条件成立时的结果，文本需使用英文双引号",
            ("IF", 2) => "条件不成立时的结果，可省略",
            ("IFERROR", 0) => "要检查的数值或计算表达式",
            ("IFERROR", 1) => "表达式出错时返回的内容",
            ("ROUND", 1) => "小数位数，0 为整数，负数向十位、百位等取整",
            ("SUMIF", 2) | ("SUMIFS", 0) => "对符合条件的对应单元格求和",
            ("SUMIF" | "COUNTIF" | "COUNTIFS" | "SUMIFS", _) => {
                if n % 2 == usize::from(self.name == "SUMIFS") {
                    "用于判断条件的单元格区域"
                } else {
                    "判断条件，例如 \">0\"、\"已完成\" 或 A2"
                }
            }
            ("AND" | "OR", _) => "逻辑表达式，例如 B2>0",
            ("ROUND" | "ABS", _) => "输入数值或引用单元格",
            _ => "可输入数值、单元格或区域，用英文逗号分隔",
        }
    }
}
impl Assistant {
    pub(super) fn panel(
        &mut self,
        ui: &Pane,
        id: Id,
        ctx: &Context,
        r: Rect,
        inline: bool,
    ) -> Option<usize> {
        let count = ctx.functions.len();
        let index = self.selected % count.max(1);
        let (f, arg) = if count > 0 {
            (ctx.functions[index], None)
        } else {
            let (f, n) = ctx.call?;
            (f, Some(n))
        };
        let screen = ui.ctx().content_rect().shrink(6.);
        let rows = count.min(5);
        let height = rows as f32 * 26. + if count > 0 { 66. } else { 81. };
        let size = vec2(
            screen.width().min(if count > 0 { 354. } else { 432. }),
            height,
        );
        let above = r.top() - height - 6.;
        let below = r.bottom() + 6.;
        // An inline suggestion must never intercept the formula-bar controls.
        let top = if inline {
            ui.clip_rect().top()
        } else {
            screen.top()
        };
        let y = if (inline || count == 0 || below + height > screen.bottom()) && above >= top {
            above
        } else {
            below
        };
        let x = r
            .left()
            .clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
        let rect = Rect::from_min_size(pos2(x, y), size);
        let panel = Pane::layer(ui.ctx(), id.with("functions"), rect, Order::Foreground);
        if count > 0 {
            let bg = panel.interact(rect, id.with("suggest-background"), Interaction::click());
            if bg.is_pointer_button_down_on() {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        let p = panel.painter().with_clip_rect(rect);
        frame(&p, rect, 6, WHITE, LINE);
        let mut pt = rect.min + vec2(11., 17.);
        let first = (index + 1).saturating_sub(rows);
        for k in first..first + rows {
            let item = ctx.functions[k];
            let row = Rect::from_min_size(pt - vec2(8., 13.), vec2(size.x - 6., 26.));
            let hit = panel
                .interact(row, id.with(("suggest", k)), Interaction::click())
                .on_hover_cursor(Cursor::PointingHand);
            if hit.is_pointer_button_down_on() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            if hit.clicked() {
                return Some(k);
            }
            if k == index || hit.hovered() {
                p.rect_filled(row, 4, if k == index { rgb(0xe4f5ed) } else { PALE });
            }
            label(
                &p,
                pt,
                Align2::LEFT_CENTER,
                item.name,
                heavy(13.),
                if k == index { GREEN } else { INK },
            );
            label(
                &p,
                pt + vec2(99., 0.),
                Align2::LEFT_CENTER,
                item.description,
                font(13.),
                TEXT,
            );
            pt.y += 26.;
        }
        if count > 0 {
            line(&p, pt - vec2(0., 11.), pt + vec2(size.x - 22., -11.), LINE);
        }
        let args: Vec<_> = f.arguments.split(',').collect();
        let n = arg.unwrap_or(0);
        let current = if n >= args.len() - 1 && args.last() == Some(&"…") {
            if matches!(f.name, "SUMIFS" | "COUNTIFS") {
                args.len() - 3 + (n - (args.len() - 3)) % 2
            } else {
                args.len() - 1
            }
        } else {
            n
        };
        let mut x = pt.x;
        let mut part = |s: &str, active: bool| {
            let face = if active { heavy(13.) } else { font(13.) };
            label(
                &p,
                pos2(x, pt.y),
                Align2::LEFT_CENTER,
                s,
                face,
                if active { GREEN } else { INK },
            );
            x += p.layout(s.into(), face, INK, f32::INFINITY).size().x;
        };
        part(f.name, false);
        part("(", false);
        for (k, a) in args.iter().enumerate() {
            if k > 0 {
                part(", ", false);
            }
            part(a, arg.is_some() && current == k);
        }
        part(")", false);
        if let Some(n) = arg {
            pt.y += 23.;
            let tip = if current >= args.len() {
                "参数过多，请检查逗号或括号"
            } else {
                f.tip(n)
            };
            label(
                &p,
                pt,
                Align2::LEFT_CENTER,
                format!("第 {} 项 · {tip}", n + 1),
                font(12.),
                GREEN,
            );
        }
        label(
            &p,
            pt + vec2(0., 23.),
            Align2::LEFT_CENTER,
            format!("示例  ={}", f.example),
            font(12.),
            SUB,
        );
        None
    }
}
