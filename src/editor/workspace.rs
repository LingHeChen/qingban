//! Narrow boundary between the application and its Luau view. Document bodies,
//! grants, native paths, large sheets and mutable history stay in Rust.
use super::*;
use serde::Serialize;

pub const TAB_HEIGHT: f32 = 43.;
pub const TOOLBAR_LEFT: f32 = 202.;
pub const TOOLBAR_RIGHT: f32 = 88.;

pub(crate) fn shortcut_label(s: &str) -> String {
    theme::shortcut(s).into_owned()
}

pub(crate) struct FilesToCheck {
    generation: u64,
    paths: Vec<PathBuf>,
}
impl FilesToCheck {
    // Recent documents can live on offline volumes. Never stat these paths
    // while laying out the home screen, moving the mouse or typing a filter.
    pub fn read(self) -> (u64, HashMap<PathBuf, Option<u64>>) {
        (
            self.generation,
            self.paths
                .into_iter()
                .map(|path| {
                    let size = path
                        .metadata()
                        .ok()
                        .filter(|m| m.is_file())
                        .map(|m| m.len());
                    (path, size)
                })
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabInfo {
    pub id: usize,
    pub name: String,
    pub ext: &'static str,
    pub dirty: bool,
    pub selected: bool,
    pub path: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileInfo {
    pub id: usize,
    pub name: String,
    pub ext: &'static str,
    pub kind: &'static str,
    pub size: String,
    pub star: bool,
    pub available: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Dialog {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_as: Option<&'static str>,
    pub kind: &'static str,
    pub name: String,
    pub version: &'static str,
    pub media: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<updates::Details>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SelectionLabel {
    pub caption: String,
    pub color: String,
    pub english: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Metric {
    pub key: &'static str,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<String>,
    pub state: &'static str,
    pub info: String,
    pub zoom: u32,
    pub fit: bool,
    pub areas: Vec<SelectionLabel>,
    pub metrics: Vec<Metric>,
}

impl Status {
    fn new(tab: &Tab) -> Self {
        let v = &tab.view;
        let mut areas = Vec::new();
        if matches!(tab.body.kind(), Kind::Csv | Kind::Sheet) && v.grid.multiple() {
            let rows = v.grid.rows();
            for a in v.grid.areas() {
                let swatch = a.swatch();
                areas.push(SelectionLabel {
                    caption: a.caption(rows.as_deref().map(Vec::as_slice)),
                    color: format!("#{:06X}", swatch.rgb),
                    english: swatch.english,
                });
            }
        }
        Self {
            compatibility: tab.compatible().then(|| {
                let kind = tab.body.kind();
                let mut tip = format!(
                    "另存为 {}，原文件保持不变。",
                    kind.ext().to_ascii_uppercase()
                );
                if !tab.import_warning.is_empty() {
                    tip.push('\n');
                    tip.push_str(&tab.import_warning);
                }
                tip
            }),
            state: if tab.dirty() {
                "未保存"
            } else if tab.compatible() {
                "原件未修改"
            } else if tab.path.is_some() {
                "已保存"
            } else {
                "本地副本"
            },
            info: v.status.clone(),
            zoom: (v.zoom * 100.).round() as u32,
            fit: v.fit,
            metrics: if areas.is_empty() {
                v.grid.metrics.clone()
            } else {
                Vec::new()
            },
            areas,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Model {
    pub mac: bool,
    pub width: u32,
    pub height: u32,
    pub tabs: Vec<TabInfo>,
    pub ext: &'static str,
    pub undo: bool,
    pub redo: bool,
    pub finding: bool,
    pub mcp: &'static str,
    pub version: &'static str,
    pub update_badge: String,
    pub section: usize,
    pub filter: String,
    pub files: Vec<FileInfo>,
    pub modal: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<Dialog>,
    pub immersive: bool,
}

impl App {
    pub(crate) fn files_to_check(&self) -> Option<FilesToCheck> {
        if self.current.is_some() || self.home.section == 2 {
            return None;
        }
        let paths: Vec<_> = self
            .home
            .paths()
            .iter()
            .filter(|p| !self.home.sizes.contains_key(*p))
            .cloned()
            .collect();
        (!paths.is_empty()).then_some(FilesToCheck {
            generation: self.home.generation,
            paths,
        })
    }
    pub(crate) fn refresh_files(&mut self) {
        self.home.generation += 1;
        self.home.sizes.clear();
    }
    pub(crate) fn file_sizes(&mut self, generation: u64, sizes: HashMap<PathBuf, Option<u64>>) {
        if self.home.generation == generation {
            self.home.sizes.extend(sizes);
        }
    }
    pub fn has_dialog(&self) -> bool {
        matches!(
            self.prompt,
            Some(Prompt::New | Prompt::Help | Prompt::Updates | Prompt::Close(..))
        )
    }
    fn dialog(&self) -> Option<Dialog> {
        let (kind, name) = match self.prompt? {
            Prompt::New => ("new", String::new()),
            Prompt::Help => ("help", String::new()),
            Prompt::Updates => ("updates", String::new()),
            Prompt::Close(i, _) => ("close", self.tabs[i].name.clone()),
            #[cfg(feature = "mcp")]
            Prompt::Agent | Prompt::Access => return None,
        };
        Some(Dialog {
            save_as: match self.prompt? {
                Prompt::Close(i, _) if self.tabs[i].compatible() => {
                    Some(self.tabs[i].body.kind().ext())
                }
                _ => None,
            },
            kind,
            name,
            version: crate::update::CURRENT,
            update: (self.prompt == Some(Prompt::Updates)).then(|| self.update_details()),
            media: qingban::media::available(),
        })
    }
    fn answer(&mut self, ctx: &CanvasContext, cmd: &str, arg: &str) {
        if self.prompt == Some(Prompt::Updates) {
            self.update_action(ctx, cmd);
            return;
        }
        if self.prompt == Some(Prompt::Help) && cmd == "updates" {
            self.open_updates(ctx);
            return;
        }
        let next = match (self.prompt, cmd) {
            (Some(Prompt::New | Prompt::Help | Prompt::Close(..)), "dialog_cancel") => {
                Command::None
            }
            (Some(Prompt::New), "dialog_new") => {
                let Some(k) = Kind::ALL.into_iter().find(|k| k.ext() == arg) else {
                    return;
                };
                Command::New(k)
            }
            (Some(Prompt::New), "dialog_images") => Command::Images,
            (Some(Prompt::Close(i, all)), "dialog_save" | "dialog_discard") => {
                self.prompt = None;
                if cmd == "dialog_save" {
                    match self.save(i, false, Some(all)) {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(e) => {
                            self.say(format!("{e:#}"), true);
                            return;
                        }
                    }
                }
                self.remove(i);
                if all {
                    self.close_all(ctx)
                }
                return;
            }
            _ => return,
        };
        self.prompt = None;
        self.run(ctx, next);
    }
    pub fn blocked(&self) -> bool {
        self.panel_active
            || self.panel.is_some()
            || self.prompt.is_some()
            || self.io.saving()
            || self
                .current
                .is_some_and(|i| self.tabs[i].view.grid.preparing())
    }
    pub fn presenting(&self) -> bool {
        self.current
            .is_some_and(|i| self.tabs[i].view.presentation.is_some())
    }
    pub fn presentation_trace(&self) -> Option<String> {
        let view = &self.tabs.get(self.current?)?.view;
        let show = view.presentation.as_ref()?;
        Some(format!(
            "slide={} black={} {} {}",
            view.index + 1,
            show.black,
            view.media.trace(),
            show.trace()
        ))
    }
    pub fn immersive(&self) -> bool {
        self.preview.is_some() || self.presenting() || self.comparing()
    }
    pub fn can_close(&self) -> bool {
        self.closing || (!self.blocked() && !self.immersive() && !self.tabs.iter().any(Tab::dirty))
    }
    pub fn editing(&self) -> bool {
        self.current.is_some() || self.blocked() || self.immersive()
    }
    // Values used by the toolbar and thumbnail rail, which are laid out
    // before the document. No document clone, allocations or cell reads.
    pub(crate) fn layout_key(&self) -> impl Eq + use<> {
        self.current.map(|i| {
            let t = &self.tabs[i];
            let v = &t.view;
            (
                (t.id, t.serial, t.at),
                (
                    v.index,
                    v.selection,
                    v.editing,
                    v.sidebar,
                    v.inspector.layout(),
                    v.graphic.target,
                    v.presentation.as_ref().map(|p| (p.black, p.revision)),
                    v.media.key,
                ),
                (v.find.open, v.md.mode, v.word_range.clone()),
                v.grid.layout_key(),
            )
        })
    }
    pub fn take_search_focus(&mut self) -> bool {
        std::mem::take(&mut self.home.focus)
    }
    pub fn error(&mut self, msg: String) {
        self.say(msg, true);
    }
    pub fn title(&self) -> String {
        if let Some(i) = self.current {
            let t = &self.tabs[i];
            format!(
                "{}{}{}  —  轻办",
                t.name,
                if t.compatible() {
                    " [兼容模式]"
                } else {
                    ""
                },
                if t.dirty() { " •" } else { "" }
            )
        } else {
            "轻办".to_owned()
        }
    }
    pub fn model(&self, width: u32, height: u32) -> Model {
        let current = self.current.map(|i| &self.tabs[i]);
        #[cfg(feature = "mcp")]
        let mcp = if self.agent.full_control() {
            "trusted"
        } else if self.agent.granted() {
            "granted"
        } else if self.agent.enabled() {
            "on"
        } else {
            "off"
        };
        #[cfg(not(feature = "mcp"))]
        let mcp = "hidden";
        Model {
            mac: cfg!(target_os = "macos"),
            width,
            height,
            tabs: self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, t)| TabInfo {
                    id: t.id,
                    name: t.name.clone(),
                    ext: t.body.kind().ext(),
                    dirty: t.dirty(),
                    selected: self.current == Some(i),
                    path: t.path.is_some(),
                })
                .collect(),
            undo: current.is_some_and(|t| t.at > 0 || t.view.pdf.can_undo_pending(false)),
            redo: current
                .is_some_and(|t| t.at + 1 < t.states.len() || t.view.pdf.can_undo_pending(true)),
            finding: current.is_some_and(|t| t.view.find.open),
            ext: current.map_or("", |t| t.body.kind().ext()),
            mcp,
            version: crate::update::CURRENT,
            update_badge: self.updates.badge(),
            section: self.home.section,
            filter: self.home.filter.clone(),
            files: if current.is_none() {
                self.home.rows()
            } else {
                vec![]
            },
            modal: self.blocked(),
            status: current.filter(|_| !self.immersive()).map(Status::new),
            dialog: self.dialog(),
            immersive: self.immersive(),
        }
    }
    pub fn action(&mut self, ctx: &CanvasContext, cmd: &str, arg: &str) {
        if self.has_dialog() {
            self.answer(ctx, cmd, arg);
            ctx.request_repaint();
            return;
        }
        if self.blocked() || self.immersive() {
            return;
        }
        let key = arg.parse::<usize>().ok();
        let tab = key.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let kind = Kind::ALL.into_iter().find(|k| k.ext() == arg);
        let file = key
            .and_then(|i| {
                self.home
                    .paths()
                    .iter()
                    .find(|p| self.home.keys.get(*p) == Some(&i))
            })
            .cloned();
        let action = match cmd {
            "home" => Command::Home,
            "open" => Command::Open,
            "menu" => Command::NewMenu,
            "help" => Command::Help,
            "updates" => {
                self.open_updates(ctx);
                Command::None
            }
            "images" => Command::Images,
            "new" => kind.map(Command::New).unwrap_or_default(),
            "example" => kind.map(Command::Example).unwrap_or_default(),
            "switch" => tab.map(Command::Switch).unwrap_or_default(),
            "close" => tab.map(Command::Close).unwrap_or_default(),
            "quit" => Command::CloseAll,
            "save" | "save_as" if arg.is_empty() => Command::Save(cmd == "save_as"),
            "save" | "save_as" => tab
                .map(|i| Command::SaveTab(i, cmd == "save_as"))
                .unwrap_or_default(),
            "undo" | "redo" => Command::Undo(cmd == "redo"),
            "copy_metric" => {
                if let Some(i) = self.current {
                    let grid = &self.tabs[i].view.grid;
                    if !grid.multiple()
                        && let Some(metric) = grid
                            .metrics
                            .iter()
                            .find(|m| m.key == arg && !m.value.is_empty())
                    {
                        ctx.copy_text(metric.value.clone());
                    }
                }
                Command::None
            }
            "zoom" => {
                let Some(i) = self.current else { return };
                let t = &mut self.tabs[i];
                match arg {
                    "in" => t.view.scale(1.),
                    "out" => t.view.scale(-1.),
                    "reset" => {
                        t.view.fit = false;
                        t.view.zoom = 1.;
                    }
                    "fit" if matches!(t.body.kind(), Kind::Word | Kind::Slides | Kind::Pdf) => {
                        t.view.fit = true;
                    }
                    _ => return,
                }
                Command::None
            }
            "print" => Command::Print,
            "export" => Command::Export,
            #[cfg(feature = "mcp")]
            "mcp" => Command::Agent,
            "find" => {
                if let Some(i) = self.current {
                    let v = &mut self.tabs[i].view;
                    v.find.pause();
                    v.find.open = !v.find.open;
                    v.find.focus = v.find.open;
                    v.find.stale = true;
                } else {
                    self.home.focus = true;
                }
                Command::None
            }
            "file" => file.map(Command::Path).unwrap_or_default(),
            "copy_file" | "copy_tab" => {
                let path = if cmd == "copy_file" {
                    file.as_ref()
                } else {
                    tab.and_then(|i| self.tabs[i].path.as_ref())
                };
                if let Some(p) = path {
                    ctx.copy_text(p.to_string_lossy().into_owned());
                }
                Command::None
            }
            "star" | "forget" => {
                if let Some(p) = file {
                    let lib = &mut self.home.files;
                    if cmd == "star" {
                        if lib.stars.contains(&p) {
                            lib.stars.retain(|q| *q != p);
                        } else {
                            lib.stars.insert(0, p);
                        }
                    } else if self.home.section == 0 {
                        lib.recent.retain(|q| *q != p);
                    } else if self.home.section == 1 {
                        lib.stars.retain(|q| *q != p);
                    }
                    self.home.store();
                }
                Command::None
            }
            "clear" if self.home.section == 0 => {
                self.home.files.recent.clear();
                self.home.store();
                Command::None
            }
            "section" if key.is_some_and(|k| k < 3) => {
                self.home.section = key.unwrap();
                self.home.filter.clear();
                Command::None
            }
            "search" => {
                self.home.filter = arg.to_owned();
                Command::None
            }
            _ => return,
        };
        self.run(ctx, action);
        ctx.request_repaint();
    }
}

impl home::Home {
    fn paths(&self) -> &[PathBuf] {
        match self.section {
            0 => &self.files.recent,
            1 => &self.files.stars,
            _ => &[],
        }
    }
    fn rows(&self) -> Vec<FileInfo> {
        let query = self.filter.trim().to_lowercase();
        if self.section == 2 {
            return Kind::ALL
                .iter()
                .enumerate()
                .filter_map(|(id, k)| {
                    let (name, data) = k.example();
                    name.to_lowercase().contains(&query).then(|| FileInfo {
                        id,
                        name: name.into(),
                        ext: k.ext(),
                        kind: k.label(),
                        size: home::size(data.len() as u64),
                        star: false,
                        available: true,
                    })
                })
                .collect();
        }
        self.paths()
            .iter()
            .filter_map(|path| {
                let id = *self.keys.get(path)?;
                let old = legacy::target(path);
                let k = Kind::from_path(path).or(old)?;
                let name = filename(path);
                if !name.to_lowercase().contains(&query) {
                    return None;
                }
                let bytes = self.sizes.get(path);
                Some(FileInfo {
                    id,
                    name,
                    ext: k.ext(),
                    kind: if old.is_some() {
                        "兼容模式"
                    } else {
                        k.label()
                    },
                    size: match bytes {
                        None => "…".into(),
                        Some(None) => "文件已移走".into(),
                        Some(Some(n)) => home::size(*n),
                    },
                    star: self.files.stars.contains(path),
                    available: !matches!(bytes, Some(None)),
                })
            })
            .collect()
    }
}
