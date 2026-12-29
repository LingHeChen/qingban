use super::*;

fn diagram_icon(p: &Brush, center: Location, color: Ink) {
    let stroke = Stroke::new(1.3, color);
    let upper = center - vec2(0., 5.);
    let lower = center + vec2(0., 5.);
    p.line_segment([upper + vec2(0., 2.), center], stroke);
    p.line_segment([center - vec2(5., 0.), center + vec2(5., 0.)], stroke);
    for offset in [-5., 5.] {
        let pt = lower + vec2(offset, 0.);
        p.line_segment([center + vec2(offset, 0.), pt - vec2(0., 2.)], stroke);
        p.rect_filled(Rect::from_center_size(pt, vec2(6., 4.5)), 1.25, color);
    }
    p.rect_filled(Rect::from_center_size(upper, vec2(7., 4.5)), 1.25, color);
}

// Keep the controls usable on a narrow split pane, independent of the
// document zoom. Copy always uses the original fence body, including EOL.
impl Surface<'_> {
    pub(super) fn fence(
        &mut self,
        ui: &mut Pane,
        r: Rect,
        b: &Block,
        v: &mut View,
        idx: usize,
    ) -> f32 {
        let BlockKind::Code(lang) = &b.kind else {
            unreachable!()
        };
        let mermaid = lang.eq_ignore_ascii_case("mermaid");
        let text = &b.content.text;
        let z = self.zoom;
        let pad = (if mermaid { 22. } else { 16. } * z).min(r.width() * 0.12);
        let width = (r.width() - 2. * pad).max(1.);
        let header = if mermaid { 40. } else { 35. };
        let source = self.show_source.contains(&idx);
        let drawing = mermaid.then(|| self.diagrams.scene(ui, text));
        let scene = drawing.as_ref().and_then(|s| s.as_ref().ok());
        let error = drawing.as_ref().and_then(|s| s.as_ref().err());
        let figure = scene
            .filter(|_| !source)
            .map(|s| diagram::Figure::new(s, width, z));
        let body = figure
            .is_none()
            .then(|| paragraph(ui, &b.content, b, width, z));
        let height = figure
            .as_ref()
            .map_or_else(
                || body.as_ref().map_or(0., |g| g.size().y),
                diagram::Figure::height,
            )
            .max(14. * z);
        let vertical = if figure.is_some() { 26. * z } else { pad };
        let total = header + height + 2. * vertical;
        let card = Rect::from_min_size(r.min, vec2(r.width(), total));
        let body_rect =
            Rect::from_min_size(r.min + vec2(pad, header + vertical), vec2(width, height));
        let p = ui.painter().with_clip_rect(card);
        let hit_search = v.find.matches(text);
        let surface = if figure.is_some() {
            WHITE
        } else {
            pair(0xf6f8fa, 0x171d22)
        };
        let bar = Rect::from_min_size(r.min, vec2(r.width(), header));
        let radius = if mermaid { 10 } else { 8 };
        if mermaid {
            p.rect_filled(card, radius, surface);
            p.with_clip_rect(bar)
                .rect_filled(card, radius, pair(0xf6f9fa, 0x252e32));
        }
        frame(
            &p,
            card,
            radius,
            if mermaid { CLEAR } else { surface },
            if hit_search {
                pair(0xd39a31, 0xe6b044)
            } else {
                LINE
            },
        );
        line(
            &p,
            bar.left_bottom() + vec2(1., 0.),
            bar.right_bottom() - vec2(1., 0.),
            LINE,
        );

        let language = if mermaid {
            "Mermaid"
        } else if lang.is_empty() {
            "代码"
        } else {
            lang.as_str()
        };
        let full = bar.width() >= 216.;
        let copy = Rect::from_center_size(
            bar.right_center() - vec2(if full { 37. } else { 18. }, 0.),
            vec2(if full { 57. } else { 30. }, 26.),
        );
        let resp = hit(ui, copy, "copy-code").on_hover_text(if mermaid {
            "复制图表代码"
        } else {
            "复制代码"
        });
        let fg = if resp.hovered() {
            p.rect_filled(copy, 5, MINT);
            GREEN
        } else {
            SUB
        };
        on_center(
            &p,
            Icon::Copy,
            copy.center() - vec2(if full { 16. } else { 0. }, 0.),
            14.,
            fg,
        );
        if full {
            label(
                &p,
                copy.center() + vec2(8., 0.),
                Align2::CENTER_CENTER,
                "复制",
                font(12.),
                fg,
            );
        }
        if resp.clicked() {
            ui.ctx().copy_text(text.clone());
            v.message(if mermaid {
                "已复制图表代码"
            } else {
                "代码已复制"
            });
        }
        let mut right = copy.left() - 5.;
        if scene.is_some() {
            let w = if full { 63. } else { 44. };
            let button =
                Rect::from_center_size(pos2(right - w * 0.5, bar.center().y), vec2(w, 26.));
            right = button.left() - 4.;
            let response = hit(ui, button, "mermaid-mode").on_hover_text(if source {
                "预览图表"
            } else {
                "查看图表代码"
            });
            let fg = if response.hovered() {
                p.rect_filled(button, 5, MINT);
                GREEN
            } else {
                SUB
            };
            if full {
                let center = button.center() - vec2(15., 0.);
                if source {
                    diagram_icon(&p, center, fg);
                } else {
                    for side in [-1., 1.] {
                        let tip = center + vec2(7. * side, 0.);
                        for dy in [-4., 4.] {
                            p.line_segment(
                                [tip, center + vec2(3. * side, dy)],
                                Stroke::new(1.4, fg),
                            );
                        }
                    }
                }
                let divider = copy.left_center() - vec2(2.5, 0.);
                line(&p, divider - vec2(0., 7.), divider + vec2(0., 7.), LINE);
            }
            label(
                &p,
                button.center() + vec2(if full { 9. } else { 0. }, 0.),
                Align2::CENTER_CENTER,
                if source { "图表" } else { "代码" },
                font(12.),
                fg,
            );
            if response.clicked() {
                if source {
                    self.show_source.remove(&idx);
                } else {
                    self.show_source.insert(idx);
                }
                ui.ctx().request_repaint();
            }
        }
        let title = Rect::from_min_max(bar.min, pos2(right, bar.bottom()));
        let caption = if let Some(why) = error {
            if bar.width() < 285. {
                "图表代码".into()
            } else {
                format!("Mermaid  ·  {why}")
            }
        } else {
            truncate(language, 48)
        };
        let title_painter = p.with_clip_rect(title);
        let show_icon = scene.is_some() && title.width() >= 100.;
        if show_icon {
            diagram_icon(&title_painter, bar.left_center() + vec2(22., 0.), GREEN);
            if title.width() >= 185.
                && let Some(kind) = scene.and_then(|s| diagram::kind(s))
            {
                let mid = bar.left_center() + vec2(106., 0.);
                title_painter.circle_filled(mid, 1.45, LIGHT);
                label(
                    &title_painter,
                    mid + vec2(10., 0.),
                    Align2::LEFT_CENTER,
                    kind,
                    font(12.),
                    SUB,
                );
            }
        }
        label(
            &title_painter,
            bar.left_center() + vec2(if show_icon { 38. } else { 14. }, 0.),
            Align2::LEFT_CENTER,
            caption,
            heavy(if show_icon { 13. } else { 12. }),
            if mermaid && error.is_none() {
                GREEN
            } else {
                SUB
            },
        );
        if let Some(why) = error {
            ui.interact(title, ui.id().with("mermaid-error"), Interaction::hover())
                .on_hover_text(*why);
        }
        let mut edit = None;
        if let Some(figure) = figure {
            figure.show(ui, body_rect, &v.find);
            if let Some(live) = self.live.as_mut() {
                live.object(idx, b, body_rect);
                return total;
            }
            let response = ui.interact(body_rect, ui.id().with("figure"), Interaction::click());
            if response.double_clicked() {
                edit = Some(b.content.source_byte(0).unwrap_or(b.start));
            }
            menus::show(&response, |u| {
                if menus::item(u, "复制图表代码", "", true) {
                    u.ctx().copy_text(text.clone());
                }
                if menus::item(u, "编辑此处", "", true) {
                    edit = Some(b.content.source_byte(0).unwrap_or(b.start));
                }
            });
        } else if let Some(g) = body {
            if hit_search {
                p.rect_filled(body_rect, 3, MATCH);
            }
            if let Some(live) = self.live.as_mut() {
                live.rich(idx, b, &b.content, &g, body_rect.min, body_rect);
                p.paragraph(body_rect.min, g);
            } else {
                paint_text(ui, body_rect.min, g, &b.content, 0, "复制代码", &mut edit);
            }
        }
        self.edit = edit.or(self.edit);
        total
    }
}

// Color common tokens directly in the selectable text. Do not construct an
// HTML representation or change the character offsets needed by copy/search.
pub(in crate::editor::markdown) fn highlight(
    job: &mut text::AttributedText,
    s: &str,
    lang: &str,
    size: f32,
) {
    let plain = pair(0x2b4555, 0xd9e6ee);
    let mut add = |span: &str, color| {
        job.append(
            span,
            TextFormat {
                font_id: Typeface::monospace(size),
                line_height: Some(1.55 * size),
                color,
                ..Default::default()
            },
        );
    };
    if s.len() > 24 * 1024 || lang.len() > 32 {
        return add(s, plain);
    }
    let comment = match lang.to_ascii_lowercase().as_str() {
        "js" | "javascript" | "jsx" | "ts" | "tsx" | "typescript" | "rs" | "rust" | "java"
        | "go" | "swift" | "c" | "cpp" | "kotlin" | "json" | "jsonc" => "//",
        "sh" | "bash" | "zsh" | "shell" | "py" | "python" | "yaml" | "yml" | "toml" | "ruby" => "#",
        "lua" | "luau" | "sql" => "--",
        "mermaid" => "%%",
        _ => return add(s, plain),
    };
    const STRING: Ink = pair(0x0b755d, 0x8bdbc1);
    const NUMBER: Ink = pair(0xa25415, 0xffbe8e);
    const KEYWORD: Ink = pair(0x7c49ae, 0xcda8ff);
    let mut rest = s;
    while let Some(ch) = rest.chars().next() {
        let (n, color) = if rest.starts_with(comment) {
            (rest.find('\n').unwrap_or(rest.len()), SUB)
        } else if matches!(ch, '"' | '\'' | '`') {
            let mut escape = false;
            let mut len = 1;
            for next in rest[1..].chars() {
                if next == '\n' {
                    break;
                }
                len += next.len_utf8();
                if next == ch && !escape {
                    break;
                }
                escape = next == '\\' && !escape;
            }
            (len, STRING)
        } else if ch.is_ascii_digit() {
            (
                rest.as_bytes()
                    .iter()
                    .take_while(|c| c.is_ascii_digit() || **c == b'.')
                    .count(),
                NUMBER,
            )
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let n = rest
                .as_bytes()
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                .count();
            let token = &rest[..n];
            let color = match token {
                "async" | "await" | "def" | "fn" | "pub" | "let" | "mut" | "func" | "function"
                | "local" | "struct" | "var" | "const" | "for" | "in" | "of" | "while" | "if"
                | "else" | "elif" | "return" | "match" | "end" | "do" | "break" | "continue"
                | "impl" | "class" | "new" | "from" | "import" | "as" | "use" | "true"
                | "false" | "null" | "True" | "False" | "None" | "nil" | "SELECT" | "FROM"
                | "WHERE" | "JOIN" | "GROUP" | "BY" | "AS" | "ON" | "ORDER" | "LIMIT" | "AND"
                | "OR" | "flowchart" | "graph" | "sequenceDiagram" | "participant" | "subgraph" => {
                    KEYWORD
                }
                _ if rest[n..].starts_with('(') => pair(0x2b5db3, 0x94bfff),
                _ => plain,
            };
            (n, color)
        } else {
            (ch.len_utf8(), plain)
        };
        add(&rest[..n], color);
        rest = &rest[n..];
    }
}
