use super::*;

const SKILL_MCP: &str = "https://fuyaten.online/skiva/api/mcp/01a29e89-2b8c-773b-9681-575e293c60cd";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Setup {
    Prompt,
    Codex,
    Json,
}

fn config(exe: &str, setup: Setup, profile: Option<&str>) -> String {
    let exe = exe.strip_prefix(r"\\?\").unwrap_or(exe);
    if setup == Setup::Codex {
        let command = serde_json::to_string(exe).unwrap();
        let mut value = format!(
            "[mcp_servers.qingban_gpui]\ncommand = {command}\nargs = [\"--mcp\"]\ntool_timeout_sec = 150\n"
        );
        if let Some(path) = profile {
            value.push_str(&format!(
                "env = {{ QINGBAN_GPUI_PROFILE = {} }}\n",
                serde_json::to_string(path).unwrap()
            ));
        }
        value
    } else {
        let mut server = json!({"command":exe,"args":["--mcp"]});
        if let Some(path) = profile {
            server["env"] = json!({"QINGBAN_GPUI_PROFILE":path});
        }
        if setup == Setup::Prompt {
            // Share the exact stdio configuration with the manual JSON option.
            // Only the agent contacts Skiva. No workbook or grant goes here.
            return format!(
                "请保留已有配置，在当前客户端按 Skills over MCP 模式添加或更新 \
                 qingban_skills（Streamable HTTP，免认证，{SKILL_MCP}）和 \
                 qingban_gpui（stdio，{server}），重载后通过 list_skills 和 read_skill \
                 按需读取 qingban-analysis，以 list_workbooks 返回的 connected 判断轻办是否已连接，\
                 只报告两端状态和必要的操作，\
                 不申请表格权限，不向 Skiva 发送本地数据。"
            );
        }
        serde_json::to_string_pretty(&json!({"mcpServers":{"qingban_gpui":server}})).unwrap()
    }
}

// A desktop launched with a custom profile must not silently connect its
// clients to the default profile. Only forward this explicit directory.
fn client_config(setup: Setup) -> Result<String> {
    let exe = std::env::current_exe()?;
    let dir = std::env::var_os("QINGBAN_GPUI_PROFILE")
        .filter(|s| !s.is_empty())
        .map(std::path::absolute)
        .transpose()?;
    let path = |p: &Path| p.to_str().map(String::from).context("路径无法表示为 UTF-8");
    let profile = dir.as_deref().map(path).transpose()?;
    Ok(config(&path(&exe)?, setup, profile.as_deref()))
}

pub(super) fn note(ui: &mut Pane, text: impl Into<String>) {
    ui.label(Caption::new(text).color(SUB).size(13.));
}
fn chip(ui: &mut Pane, area: Area, rows: Option<&[usize]>) {
    let (r, _) = ui.allocate_exact_size(vec2(11., 11.), Interaction::hover());
    ui.painter().rect_filled(r, 2, area.color());
    let c = area.swatch();
    ui.label(Caption::new(area.caption(rows)).color(INK).size(13.5))
        .on_hover_text(format!("{}   #{:06X}", c.english, c.rgb));
}
const TRUST_NOTE: &str = "此连接可免确认读取全部已打开和之后打开的表格，包括未保存、隐藏和筛选掉的内容。插入图表仍需逐次确认。断开连接或手动退出后失效。";
const AMBER: Ink = rgb(0x914515);
impl Agent {
    fn clients_panel(&mut self, ui: &mut Pane) {
        if self.clients.is_empty() {
            note(ui, "等待客户端连接。连接后可在这里查看或撤销授权。");
            return;
        }
        let mut change = None;
        for c in &self.clients {
            ui.push_id(("client", c.number), |u| {
                u.horizontal(|u| {
                    u.label(
                        Caption::new(format!("{}   ·   #{}", truncate(&c.label, 22), c.number))
                            .font(heavy(14.)),
                    )
                    .on_hover_text("客户端自报名称，编号由轻办分配");
                    u.with_layout(Layout::right_to_left(Align::Center), |u| {
                        if c.trusted() {
                            if action(u, None, "退出完全控制", false) {
                                change = Some((c.number, None));
                            }
                        } else if self.confirming == Some(c.number) {
                            if action(u, None, "确认开启", true) {
                                change = Some((c.number, Some(Arc::default())));
                            }
                            if action(u, None, "取消", false) {
                                self.confirming = None;
                            }
                        } else if action(u, None, "完全控制…", false) {
                            self.confirming = Some(c.number);
                        }
                    });
                });
                if c.trusted() || self.confirming == Some(c.number) {
                    u.label(Caption::new(TRUST_NOTE).size(13.).color(AMBER));
                }
            });
        }
        if let Some((number, flag)) = change {
            self.trust(number, flag);
        }
    }
    fn connections(&mut self, ui: &mut Pane) {
        self.clients_panel(ui);
        if self.grants.iter().any(|g| !g.full) {
            ui.separator();
            let mut remove = None;
            for (i, g) in self.grants.iter().enumerate() {
                if g.full {
                    continue;
                }
                ui.push_id(&g.id, |u| {
                    u.horizontal(|u| {
                        u.label(Caption::new(truncate(&g.target.name, 26)).font(heavy(14.)))
                            .on_hover_text(g.target.path.as_deref().map_or_else(
                                || g.target.name.clone(),
                                |p| p.display().to_string(),
                            ));
                        u.with_layout(Layout::right_to_left(Align::Center), |u| {
                            if action(u, None, "撤销", false) {
                                remove = Some(i);
                            }
                        });
                    });
                    note(
                        u,
                        format!(
                            "{}   ·   {}",
                            truncate(&g.client, 20),
                            if g.scope == Scope::Workbook {
                                "整个工作簿".to_owned()
                            } else {
                                g.target.sheet.clone()
                            }
                        ),
                    );
                    u.horizontal_wrapped(|u| {
                        for &a in &g.areas {
                            chip(u, a, g.target.map());
                        }
                    });
                });
            }
            if let Some(i) = remove {
                self.grants.remove(i);
            }
        }
    }
    fn copy_setup(&mut self, ui: &Pane, setup: Setup) {
        self.notice = Some(match client_config(setup) {
            Ok(text) => {
                ui.ctx().copy_text(text);
                match setup {
                    Setup::Prompt if !self.enabled() => {
                        "已复制提示词，请先启用本机 MCP，再粘贴给 Agent"
                    }
                    Setup::Prompt => "已复制安装提示词，请粘贴到可信的 Agent 对话中",
                    _ => "已复制，移动轻办后请重新复制配置",
                }
                .into()
            }
            Err(e) => format!("无法获取程序路径 · {e}"),
        });
    }
    fn settings(&mut self, ui: &mut Pane) {
        let mut enabled = self.enabled();
        ui.horizontal(|u| {
            let toggle = u.checkbox(&mut enabled, Caption::new("启用本机 MCP").font(heavy(15.)));
            if toggle.changed() {
                self.notice = self
                    .enable(u.ctx(), enabled)
                    .err()
                    .map(|e| format!("设置失败 · {e}"));
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                note(
                    u,
                    if self.full_control() {
                        "完全控制中".into()
                    } else if self.granted() {
                        format!("{} 项只读授权", self.grants.len())
                    } else {
                        "未授权任何内容".into()
                    },
                );
            });
        });
        ui.add_space(3.);
        note(
            ui,
            "本机客户端可见已打开表格和演示文稿的文件名、路径、工作表、选区和页码。读取表格需授权，公式缓存可能过期或为空。插入图表每次都需确认，不自动保存。",
        );
        ui.add_space(6.);
        ui.separator();
        if self.enabled() {
            // An open client or a newly granted request must not push the
            // on/off toggle and configuration buttons out of the window.
            Scroller::vertical()
                .id_salt("agent-connections")
                .max_height((ui.ctx().content_rect().height() - 388.).clamp(123., 265.))
                .show(ui, |ui| self.connections(ui));
            ui.separator();
        }
        ui.add_space(6.);
        ui.horizontal(|u| {
            u.label(Caption::new("连接外部客户端").font(heavy(14.)));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                u.menu_with_width(
                    Caption::new("预览提示词").size(13.).color(GREEN),
                    422.,
                    |u| match client_config(Setup::Prompt) {
                        Ok(prompt) => {
                            u.add(
                                Label::new(Caption::new(prompt).size(13.))
                                    .wrap()
                                    .selectable(true),
                            );
                            u.separator();
                            if action(u, None, "复制提示词", true) {
                                self.copy_setup(u, Setup::Prompt);
                                u.close();
                            }
                        }
                        Err(e) => note(u, format!("无法获取程序路径 · {e}")),
                    },
                );
            });
        });
        note(
            ui,
            "将提示词发给可信的 Agent，可同时配置 Skiva 技能和轻办 MCP。分析在本机运行，客户端可能将结果发给模型。",
        );
        ui.add_space(7.);
        ui.horizontal_wrapped(|u| {
            for (label, setup) in [
                ("复制安装提示词", Setup::Prompt),
                ("复制 Codex 配置", Setup::Codex),
                ("复制通用 JSON", Setup::Json),
            ] {
                if action(u, None, label, setup == Setup::Prompt) {
                    self.copy_setup(u, setup);
                }
            }
        });
        ui.add_space(6.);
        if let Some(s) = &self.notice {
            ui.label(Caption::new(truncate(s, 34)).color(SUB).size(13.))
                .on_hover_text(s);
        } else {
            note(
                ui,
                shortcut("按住 ⌘ 点击或拖动可添加选区，授权时可按颜色选择。").into_owned(),
            );
        }
    }
}
impl access::Pending {
    fn details(&mut self, ui: &mut Pane) {
        let Call::RequestAccess { reason, scope, .. } = &self.request.call else {
            unreachable!()
        };
        let requested = *scope;
        ui.horizontal_wrapped(|u| {
            u.label(Caption::new(truncate(&self.request.client, 38)).font(heavy(14.)));
            note(
                u,
                format!("本机连接 #{}  ·  名称由客户端提供", self.client_number),
            );
        });
        if let Some(text) = reason.as_deref().filter(|s| !s.trim().is_empty()) {
            ui.add_space(2.);
            let clean = clean(text, 240);
            ui.label(
                Caption::new(format!("对方说明「{}」", truncate(&clean, 140)))
                    .size(13.)
                    .color(TEXT),
            )
            .on_hover_text(clean);
        }
        ui.add_space(7.);
        ui.separator();
        ui.add_space(6.);
        ui.checkbox(
            &mut self.full,
            Caption::new("完全控制 · 本次连接免重复确认").font(heavy(13.5)),
        );
        ui.add_space(6.);
        if self.full {
            ui.label(Caption::new(TRUST_NOTE).size(13.5).color(AMBER));
        } else {
            if self.targets.len() > 1 {
                let mut i = self.index;
                Choice::from_id_salt("book")
                    .selected_text(truncate(&self.target().name, 40))
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for (n, t) in self.targets.iter().enumerate() {
                            ui.selectable_value(&mut i, n, truncate(&t.name, 40));
                        }
                    });
                if i != self.index {
                    let _ = self.choose(i);
                }
            } else {
                ui.label(Caption::new(truncate(&self.target().name, 40)).font(heavy(15.)))
                    .on_hover_text(&self.target().name);
            }
            let path = self.target().path.as_ref().map_or_else(
                || "未保存的本地副本".to_owned(),
                |p| p.display().to_string(),
            );
            ui.add(Label::new(Caption::new(&path).size(12.5).color(SUB)).truncate())
                .on_hover_text(&path);
            ui.add_space(9.);
            if requested == Scope::Workbook {
                ui.horizontal(|u| {
                    u.radio_value(&mut self.scope, Scope::Selection, "仅选区");
                    u.radio_value(&mut self.scope, Scope::Workbook, "整个工作簿");
                });
            }
            if self.scope == Scope::Selection {
                ui.label(
                    Caption::new(format!(
                        "仅所选区域    ·    {}",
                        truncate(&self.target().sheet, 26)
                    ))
                    .color(TEXT)
                    .size(13.5),
                );
                let map = self.targets[self.index].map();
                Scroller::vertical()
                    .max_height(106.)
                    .id_salt("grant-areas")
                    .show(ui, |ui| {
                        for &a in &self.allowed {
                            ui.push_id(a.slot, |u| {
                                u.horizontal(|u| {
                                    let mut checked = self.picked.contains(&a);
                                    if u.checkbox(&mut checked, "").changed() {
                                        self.picked.retain(|item| *item != a);
                                        if checked {
                                            self.picked.push(a);
                                        }
                                    }
                                    chip(u, a, map);
                                })
                            });
                        }
                    });
                if map.is_some() {
                    note(ui, "按当前视图读取，仅包含筛选后可见的行。");
                }
                note(ui, "改变选区或编辑表格时自动撤销。结果将返回给该客户端。");
            } else {
                ui.label(
                    Caption::new("允许读取此文件的所有工作表，包括隐藏和筛选掉的行。")
                        .color(RED)
                        .size(13.5),
                );
                note(
                    ui,
                    "允许读取未保存的数据。编辑表格、断开连接或关闭文件后自动撤销。",
                );
            }
        }
    }
    fn draw(&mut self, ui: &mut Pane) -> (bool, bool) {
        let mut deny = false;
        let mut allow = false;
        // Keep the user's decision visible even at minimum window height,
        // with long client names, reasons, or many highlighted areas.
        Scroller::vertical()
            .max_height((ui.ctx().content_rect().height() - 166.).max(170.))
            .id_salt(("access-details", self.client_number, self.request.arrived))
            .show(ui, |u| self.details(u));
        ui.add_space(10.);
        let ok = self.full || self.scope == Scope::Workbook || !self.picked.is_empty();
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
                u.add_enabled_ui(ok, |u| {
                    if action(
                        u,
                        None,
                        if self.full {
                            "开启完全控制"
                        } else if self.scope == Scope::Workbook {
                            "允许读取整本"
                        } else {
                            "允许读取选区"
                        },
                        true,
                    ) {
                        allow = true;
                    }
                });
                if action(u, None, "拒绝", false) {
                    deny = true;
                }
            });
        });
        (deny, allow)
    }
}
impl App {
    pub(in crate::editor) fn agent_dialog(&mut self, ctx: &CanvasContext, access: bool) {
        let mut close = false;
        let mut allow = false;
        let inserting = access && self.agent.insertion.is_some();
        let dialog = Modal::new(Id::new(("agent-dialog", access, inserting)))
            .backdrop_color(Ink::from_black_alpha(58))
            .frame(Frame::new().fill(WHITE).corner_radius(10).inner_margin(22))
            .show(ctx, |u| {
                u.set_width(if access && !inserting { 452. } else { 486. });
                u.horizontal(|u| {
                    u.label(
                        Caption::new(if inserting {
                            "允许插入图表？"
                        } else if access {
                            "允许客户端读取表格？"
                        } else {
                            "MCP 连接与权限"
                        })
                        .font(heavy(18.)),
                    );
                    u.with_layout(Layout::right_to_left(Align::Center), |u| {
                        close = tool(u, Icon::Close, "关闭");
                    });
                });
                u.add_space(10.);
                if access {
                    if let Some(p) = &self.agent.insertion {
                        let (deny, approve) = p.draw(u);
                        close |= deny;
                        allow = approve;
                    } else if let Some(p) = &mut self.agent.pending {
                        let (deny, approve) = p.draw(u);
                        close |= deny;
                        allow = approve;
                    } else {
                        close = true;
                    }
                } else {
                    self.agent.settings(u);
                }
            });
        if close || dialog.should_close() {
            self.agent.confirming = None;
            if access {
                self.agent.deny("用户拒绝了此次授权");
            }
            self.prompt = None;
        } else if allow {
            if let Some(mut p) = self.agent.insertion.take() {
                match p.approve(&mut self.tabs) {
                    Ok(i) => {
                        self.run(ctx, Command::Switch(i));
                        self.say("已插入图表，可撤销。请手动保存文件", false);
                    }
                    Err(e) => {
                        p.request.reject(&e.to_string());
                        self.say(e.to_string(), true);
                    }
                }
            } else if let Err(e) = self.agent.allow(&self.tabs) {
                self.agent.deny(&e.to_string());
            }
            self.prompt = None;
        }
    }
}

#[test]
fn copied_config_quotes_the_executable_and_launches_stdio_only() {
    let path = r"\\?\C:\Program Files\轻办\Qingban.exe";
    let json: Value = serde_json::from_str(&config(path, Setup::Json, None)).unwrap();
    let server = &json["mcpServers"]["qingban_gpui"];
    assert_eq!(server["command"], r"C:\Program Files\轻办\Qingban.exe");
    assert_eq!(server["args"], json!(["--mcp"]));
    assert!(server.get("env").is_none());
    assert!(config(path, Setup::Codex, None).contains(&server["command"].to_string()));
    assert!(config(path, Setup::Prompt, None).contains(&server.to_string()));
}

#[test]
fn copied_config_targets_the_same_isolated_profile() {
    let path = "/private/tmp/轻办 \"隔离\"";
    let json: Value = serde_json::from_str(&config("/a/b", Setup::Json, Some(path))).unwrap();
    let server = &json["mcpServers"]["qingban_gpui"];
    assert_eq!(server["env"], json!({"QINGBAN_GPUI_PROFILE":path}));
    assert_eq!(server["args"], json!(["--mcp"]));
    assert!(
        config("/a/b", Setup::Codex, Some(path))
            .contains(r#"env = { QINGBAN_GPUI_PROFILE = "/private/tmp/轻办 \"隔离\"" }"#)
    );
    assert!(config("/a/b", Setup::Prompt, Some(path)).contains(&server.to_string()));
}
