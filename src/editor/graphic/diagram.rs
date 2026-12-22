use super::*;
fn update(m: &SmartArt, f: impl FnOnce(&mut SmartArt) -> Result<()>) -> Edits {
    let mut next = m.clone();
    f(&mut next)?;
    change(Graphic::SmartArt(next))
}
pub(super) fn select_picture(body: &mut Body, v: &mut View, paths: Vec<PathBuf>) {
    let Some(t) = v.graphic.target else { return };
    let current = shape(body, t);
    let Some(Graphic::SmartArt(model)) = current.as_ref().and_then(Shape::graphic) else {
        return;
    };
    let mut next = model.clone();
    let at = v.graphic.node;
    let result = (|| {
        ensure!(
            paths.len() <= next.nodes.iter().skip(at).filter(|n| n.level == 0).count(),
            "所选图片数超过剩余节点数"
        );
        for (node, path) in next
            .nodes
            .iter_mut()
            .skip(at)
            .filter(|n| n.level == 0)
            .zip(paths)
        {
            node.set_picture(Some(Picture::from_path(&path)?));
        }
        apply(body, v, t, Change::Replace(Graphic::SmartArt(next), None))
    })();
    if let Err(e) = result {
        v.message(e.to_string());
    }
}
pub(super) fn controls(u: &mut Pane, a: &SmartArt, s: &mut State) -> Edits {
    let mut layout = a.layout;
    field(u, "布局", |u| {
        choose(u, &mut layout, &SmartLayout::ALL.map(|k| (k, k.label())));
    });
    if layout != a.layout {
        return update(a, |a| {
            a.layout = layout;
            Ok(())
        });
    }
    let prev = s.panel;
    segments(u, &mut s.panel, &[(0, "节点"), (1, "大纲"), (2, "设计")]);
    if prev != s.panel {
        s.draft = None;
        s.invalid = None;
    }
    if s.panel == 2 {
        heading(u, "配色");
        if let Some(colors) = palette(u, a.palette[0]) {
            return update(a, |m| {
                m.set_palette(std::array::from_fn(|i| colors[i]));
                Ok(())
            });
        }
        let mut reverse = a.reverse;
        let mut size = a.font_size;
        field(u, "字号", |u| {
            size_control(u, &mut size, 3., 160., " pt");
        });
        u.checkbox(&mut reverse, "反向排列");
        if reverse != a.reverse || size != a.font_size {
            return update(a, |m| {
                m.font_size = size;
                m.reverse = reverse;
                Ok(())
            });
        }
        if a.has_drawing() {
            note(u, "只改文字会沿用原图。更改布局、层级或样式将重新排版。");
        }
        return Ok(None);
    }
    if s.panel == 1 {
        note(u, "每行一个节点，用两个空格或制表符缩进一级。");
        let draft = s.draft.get_or_insert_with(|| a.outline());
        if text(u, "outline", draft, "输入或粘贴大纲", 9, false) {
            let mut next = a.clone();
            next.replace_outline(draft)?;
            return typing(Graphic::SmartArt(next), 0x3f0000);
        }
        let mut reset = false;
        u.horizontal(|u| {
            if u.button("复制大纲").clicked() {
                u.ctx().copy_text(a.outline());
            }
            reset = u.button("重新载入").clicked();
        });
        if reset {
            s.invalid = None;
            s.draft = None;
        }
        return Ok(None);
    }
    let mut index = s.node.min(a.nodes.len() - 1);
    let title = |i: usize| {
        let n = &a.nodes[i];
        let value = if n.text.trim().is_empty() {
            "空白节点".into()
        } else {
            truncate(&n.text.replace('\n', " "), 18)
        };
        format!("{}{}  {value}", "  ".repeat(n.level.min(6)), i + 1)
    };
    Choice::from_id_salt("diagram-node")
        .width(u.available_width())
        .height(260.)
        .selected_text(title(index))
        .show_ui(u, |u| {
            for i in 0..a.nodes.len() {
                if u.selectable_value(&mut index, i, Caption::new(title(i)).size(13.))
                    .clicked()
                {
                    u.close();
                }
            }
        });
    s.node = index;
    let node = &a.nodes[index];
    let mut label = node.text.clone();
    if text(
        u,
        ("node-label", index),
        &mut label,
        "节点文字",
        3,
        std::mem::take(&mut s.focus),
    ) && label != node.text
    {
        let mut next = a.clone();
        next.nodes[index].text = label;
        return typing(Graphic::SmartArt(next), index as u64);
    }
    let mut op = None;
    u.horizontal(|u| {
        if u.button("加同级").clicked() {
            op = Some(0);
        }
        if u.button("加子级").clicked() {
            op = Some(1);
        }
        if button(
            u,
            Icon::Trash,
            "删除节点，保留下级",
            false,
            a.nodes.len() > 1,
        ) {
            op = Some(2);
        }
    });
    u.horizontal(|u| {
        if u.button("上移").clicked() {
            op = Some(3);
        }
        if u.button("下移").clicked() {
            op = Some(4);
        }
        if u.button("升级").clicked() {
            op = Some(5);
        }
        if u.button("降级").clicked() {
            op = Some(6);
        }
    });
    if let Some(op) = op {
        return update(a, |m| {
            match op {
                0 | 1 => {
                    s.node = m.add_after(index, op == 1)?;
                    s.focus = true;
                }
                2 => {
                    m.remove(index)?;
                    s.node = index.min(m.nodes.len() - 1);
                }
                3 | 4 => {
                    s.node = m.move_node(index, op == 3)?;
                }
                _ => m.indent(index, op == 6)?,
            }
            Ok(())
        });
    }
    if a.layout.tree() && node.level > 0 {
        let mut assistant = node.assistant;
        if u.checkbox(&mut assistant, "助理节点").changed() {
            return update(a, |m| {
                m.nodes[index].assistant = assistant;
                Ok(())
            });
        }
    }
    if a.layout.pictures() && node.level == 0 {
        let mut remove = false;
        u.horizontal(|u| {
            if action(
                u,
                Some(Icon::Image),
                if node.picture().is_some() {
                    "更换图片"
                } else {
                    "添加图片"
                },
                false,
            ) {
                s.pending_picture = true;
            }
            if node.picture().is_some() {
                remove = u.button("移除图片").clicked();
            }
        });
        if remove {
            return update(a, |m| {
                m.nodes[index].set_picture(None);
                Ok(())
            });
        }
        note(u, "可多选图片，从当前节点起按顺序填入各组。");
    }
    if let Some(pick) = color(u, Some(a.color(index)), "节点颜色") {
        return update(a, |m| {
            m.nodes[index].color = pick;
            Ok(())
        });
    }
    note(
        u,
        format!("第 {} 级 · 共 {} 个节点", node.level + 1, a.nodes.len()),
    );
    if !a.layout.tree() && a.nodes.iter().any(|v| v.level > 0) {
        note(u, "切换到组织结构或水平层次布局可查看上下级连线。");
    }
    Ok(None)
}
