//! Lua controls the chrome. Reuse the project's reactive component/transaction
//! runtime and keep the host extensible for native document surfaces.
use crate::editor::workspace::Model;
use mlua::{Function, Lua, LuaSerdeExt, StdLib, Table};
use serde::Deserialize;
use std::{collections::HashMap, rc::Rc};

#[derive(Default, Debug, Deserialize)]
#[serde(default)]
pub struct Style {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub grow: bool,
    pub padding: f32,
    pub padding_x: Option<f32>,
    pub gap: f32,
    pub background: Option<String>,
    pub hover_background: Option<String>,
    pub border_radius: f32,
    pub border_width: f32,
    pub border_color: Option<String>,
    pub font_size: Option<f32>,
    pub font_weight: u32,
    pub color: Option<String>,
    pub align_items: String,
    pub justify_content: String,
    pub flex_direction: String,
    pub drag: bool,
    pub scroll: bool,
    pub scroll_id: String,
    pub shadow: bool,
    pub position: String,
    pub left: f32,
    pub top: f32,
    pub disabled: bool,
}

#[derive(Default, Debug)]
pub struct Node {
    pub component: Option<String>,
    pub kind: String,
    pub id: String,
    pub text: String,
    pub icon: String,
    pub menu: String,
    pub key: usize,
    pub tip: String,
    pub style: Style,
    pub children: Vec<Rc<Node>>,
}
impl Node {
    pub fn find(&self, id: &str) -> Option<&Self> {
        if self.id == id {
            Some(self)
        } else {
            self.children.iter().find_map(|n| n.find(id))
        }
    }
    #[cfg(test)]
    pub fn label(&self) -> String {
        let mut s = self.text.clone();
        for c in &self.children {
            s.push_str(&c.label());
        }
        s
    }
}

// Keeping the source table alive rules out pointer reuse while a snapshot is cached.
type Cache = HashMap<usize, (Table, Rc<Node>)>;
fn read_node(
    lua: &Lua,
    t: Table,
    prev: &Cache,
    next: &mut Cache,
    depth: usize,
) -> mlua::Result<Rc<Node>> {
    if depth > 64 {
        return Err(mlua::Error::runtime("界面组件嵌套过深"));
    }
    let key = t.to_pointer() as usize;
    let n = if let Some((_, node)) = prev.get(&key) {
        node.clone()
    } else {
        let children = t
            .clone()
            .sequence_values::<Table>()
            .map(|item| read_node(lua, item?, prev, next, depth + 1))
            .collect::<mlua::Result<_>>()?;
        let string = |field| -> mlua::Result<String> {
            Ok(t.get::<Option<String>>(field)?.unwrap_or_default())
        };
        Rc::new(Node {
            component: t
                .get::<Option<Table>>("__component_keys")?
                .map(|keys| keys.get(1))
                .transpose()?,
            kind: string("kind")?,
            id: string("id")?,
            text: string("text")?,
            icon: string("icon")?,
            menu: string("menu")?,
            key: t.get::<Option<usize>>("key")?.unwrap_or_default(),
            tip: string("tip")?,
            style: match t.get::<Option<Table>>("style")? {
                Some(s) => lua.from_value(mlua::Value::Table(s))?,
                None => Style::default(),
            },
            children,
        })
    };
    next.insert(key, (t, n.clone()));
    Ok(n)
}

pub struct Shell {
    lua: Lua,
    app: Table,
    previous: Option<Model>,
    cache: Cache,
    root: Rc<Node>,
    ticks: Rc<std::cell::Cell<u32>>,
}
const DEFAULT_UI: &str = include_str!("../ui/workspace.lua");
impl Shell {
    pub fn new() -> mlua::Result<Self> {
        Self::load(DEFAULT_UI)
    }
    fn load(source: &str) -> mlua::Result<Self> {
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::MATH | StdLib::STRING | StdLib::UTF8 | StdLib::PACKAGE,
            mlua::LuaOptions::default(),
        )?;
        // Load the reusable Lua components from the binary. This workspace has
        // its own GPUI renderer and needs no demo windows or file loaders.
        let package = lua.globals().get::<Table>("package")?;
        let preload = package.get::<Table>("preload")?;
        for (name, module) in [
            ("native-ui", include_str!("../ui/native-ui.lua")),
            ("ui", include_str!("../ui/ui.lua")),
            ("ui.reactivity", include_str!("../ui/ui/reactivity.lua")),
            ("ui.router", include_str!("../ui/ui/router.lua")),
            ("ui.snapshot", include_str!("../ui/ui/snapshot.lua")),
        ] {
            preload.set(name, lua.load(module).set_name(name).into_function()?)?;
        }
        lua.globals().set(
            "_validate_ui",
            lua.create_function(|lua, root: Table| {
                read_node(lua, root, &Cache::new(), &mut Cache::new(), 0).map(|_| ())
            })?,
        )?;
        // Only the preloaded framework modules are needed by the workspace.
        // Never resolve a module relative to an opened document or the CWD.
        let globals = lua.globals();
        globals.set(
            "shortcut_label",
            lua.create_function(|_, text: String| {
                Ok(crate::editor::workspace::shortcut_label(&text))
            })?,
        )?;
        let loaders = package.get::<Table>("searchers")?;
        for index in 2..=loaders.raw_len() {
            loaders.raw_set(index, mlua::Value::Nil)?;
        }
        for key in ["loadfile", "dofile", "load", "package"] {
            globals.set(key, mlua::Value::Nil)?;
        }
        lua.set_memory_limit(64 * 1024 * 1024)?;
        let ticks = Rc::new(std::cell::Cell::new(0_u32));
        let budget = ticks.clone();
        lua.set_hook(
            mlua::HookTriggers::new().every_nth_instruction(10_000),
            move |_, _| {
                budget.set(budget.get() + 1);
                if budget.get() > 1000 {
                    return Err(mlua::Error::runtime("界面脚本运行超限"));
                }
                Ok(mlua::VmState::Continue)
            },
        )?;
        let app = lua
            .load(source)
            .set_mode(mlua::chunk::ChunkMode::Text)
            .set_name("workspace.lua")
            .eval::<Table>()?;
        for name in [
            "begin", "present", "snapshot", "advance", "finish", "click", "context", "dismiss",
            "rollback", "dispose",
        ] {
            app.get::<Function>(name)?;
        }
        Ok(Self {
            lua,
            app,
            previous: None,
            cache: Cache::new(),
            root: Rc::default(),
            ticks,
        })
    }
    #[cfg(any(feature = "dev-ui", test))]
    pub(crate) fn reload(&mut self, source: &str, model: &Model) -> mlua::Result<()> {
        // Validate in a new state. Never call into the document model or
        // replace the active handlers until its first frame succeeds.
        let mut next = Self::load(source)?;
        let root = next.present(model.clone())?;
        if ![
            "documents",
            "commands",
            "library",
            "status",
            "context",
            "dialog",
        ]
        .into_iter()
        .all(|key| {
            root.children
                .iter()
                .any(|n| n.component.as_deref() == Some(key))
        }) {
            return Err(mlua::Error::runtime("缺少必要的工作区组件"));
        }
        *self = next;
        Ok(())
    }
    fn func(&self, name: &str) -> mlua::Result<Function> {
        self.app.get(name)
    }
    fn stage<T>(&mut self, update: impl FnOnce(&Self) -> mlua::Result<T>) -> mlua::Result<T> {
        self.ticks.set(0);
        self.func("begin")?.call::<()>(())?;
        let result = (|| {
            let out = update(self)?;
            for _ in 0..8 {
                let snapshot = self.func("snapshot")?.call::<Table>(())?;
                let mut next = Cache::new();
                let root = read_node(&self.lua, snapshot, &self.cache, &mut next, 0)?;
                if !self.func("advance")?.call::<bool>(())? {
                    self.func("finish")?.call::<()>(())?;
                    self.root = root;
                    self.cache = next;
                    return Ok(out);
                }
            }
            Err(mlua::Error::runtime("界面生命周期未稳定"))
        })();
        if result.is_err() {
            self.ticks.set(0);
            self.func("rollback")?.call::<()>(())?;
        }
        result
    }
    pub fn present(&mut self, model: Model) -> mlua::Result<Rc<Node>> {
        if self.previous.as_ref() != Some(&model) {
            let header = self.previous.as_ref().is_none_or(|p| {
                p.width != model.width
                    || p.tabs != model.tabs
                    || p.ext != model.ext
                    || p.mcp != model.mcp
                    || p.immersive != model.immersive
            });
            let tools = self.previous.as_ref().is_none_or(|p| {
                (p.undo, p.redo, p.finding, p.ext, p.immersive)
                    != (
                        model.undo,
                        model.redo,
                        model.finding,
                        model.ext,
                        model.immersive,
                    )
            });
            let status = self.previous.as_ref().is_none_or(|p| {
                p.status != model.status || p.width != model.width || p.ext != model.ext
            });
            let body = header
                || self.previous.as_ref().is_none_or(|p| {
                    p.height != model.height
                        || p.modal != model.modal
                        || p.dialog != model.dialog
                        || p.section != model.section
                        || p.files != model.files
                        || p.filter != model.filter
                });
            self.stage(|s| {
                s.func("present")?.call::<()>((
                    s.lua.to_value(&model)?,
                    header,
                    tools,
                    status,
                    body,
                ))
            })?;
            self.previous = Some(model);
        }
        Ok(self.root.clone())
    }
    pub fn click(&mut self, id: &str, value: &str) -> mlua::Result<(String, String)> {
        self.stage(|s| {
            let (cmd, arg): (Option<String>, Option<String>) =
                s.func("click")?.call((id, value))?;
            Ok((cmd.unwrap_or_default(), arg.unwrap_or_default()))
        })
    }
    pub fn context(&mut self, which: &str, key: usize, x: f32, y: f32) -> mlua::Result<()> {
        self.stage(|s| s.func("context")?.call((which, key, x, y)))
    }
    pub fn has_popup(&self) -> bool {
        self.root.children.iter().any(|n| n.id == "dismiss")
    }
    pub fn has_action(&self, id: &str) -> bool {
        self.root.find(id).is_some()
    }
    pub fn dismiss(&mut self) -> mlua::Result<()> {
        self.stage(|s| s.func("dismiss")?.call(()))
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        self.ticks.set(0);
        if let Ok(f) = self.func("dispose") {
            let _ = f.call::<()>(());
        }
    }
}
