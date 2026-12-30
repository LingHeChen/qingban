//! Luau controls the chrome. Reuse the project's reactive component/transaction
//! runtime and keep the host extensible for native document surfaces.
use crate::editor::workspace::Model;
use mlua::{Function, Lua, LuaSerdeExt, StdLib, Table, chunk::ChunkMode};
use serde::Deserialize;
use std::{
    collections::HashMap,
    rc::{Rc, Weak},
};

#[derive(Default, Debug, Deserialize)]
#[serde(default)]
pub struct Style {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub max_height: Option<f32>,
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
    pub wrap: bool,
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

// Pin the table to prevent pointer reuse. The weak reference keeps descendants
// discoverable when an unchanged parent short-circuits a whole traversal.
type Cache = HashMap<usize, (Table, Weak<Node>)>;
fn read_node(lua: &Lua, t: Table, cache: &mut Cache, depth: usize) -> mlua::Result<Rc<Node>> {
    if depth > 64 {
        return Err(mlua::Error::runtime("界面组件嵌套过深"));
    }
    let key = t.to_pointer() as usize;
    if let Some((_, node)) = cache.get(&key)
        && let Some(node) = node.upgrade()
    {
        return Ok(node);
    }
    let children = t
        .clone()
        .sequence_values::<Table>()
        .map(|item| read_node(lua, item?, cache, depth + 1))
        .collect::<mlua::Result<_>>()?;
    let string = |field| -> mlua::Result<String> {
        Ok(t.raw_get::<Option<String>>(field)?.unwrap_or_default())
    };
    let n = Rc::new(Node {
        component: t
            .raw_get::<Option<Table>>("__component_keys")?
            .map(|keys| keys.raw_get(1))
            .transpose()?,
        kind: string("kind")?,
        id: string("id")?,
        text: string("text")?,
        icon: string("icon")?,
        menu: string("menu")?,
        key: t.raw_get::<Option<usize>>("key")?.unwrap_or_default(),
        tip: string("tip")?,
        style: match t.raw_get::<Option<Table>>("style")? {
            Some(s) => lua.from_value(mlua::Value::Table(s))?,
            None => Style::default(),
        },
        children,
    });
    cache.insert(key, (t, Rc::downgrade(&n)));
    Ok(n)
}

macro_rules! embedded {
    ($file:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/ui/", $file, ".luauc")).as_slice()
    };
}

/// Install an explicit, immutable module map. Neither open documents nor the
/// process working directory participate in resolving a Luau import.
fn workspace_env(lua: &Lua) -> mlua::Result<Table> {
    let env = lua.create_table()?;
    let globals = lua.globals();
    for key in [
        "assert",
        "error",
        "ipairs",
        "pairs",
        "next",
        "select",
        "tostring",
        "tonumber",
        "type",
        "typeof",
        "pcall",
        "rawequal",
        "setmetatable",
        "math",
        "string",
        "table",
        "utf8",
    ] {
        env.raw_set(key, globals.get::<mlua::Value>(key)?)?;
    }
    let modules = lua.create_table()?;
    let loaded = modules.clone();
    env.raw_set(
        "require",
        lua.create_function(move |_, path: String| {
            let value = loaded.raw_get::<mlua::Value>(path.as_str())?;
            if value.is_nil() {
                return Err(mlua::Error::runtime(format!("未注册的界面模块 {path}")));
            }
            Ok(value)
        })?,
    )?;
    // Luau pre-resolves imports from the thread globals, even for a chunk
    // with a custom environment. Give both paths the same whitelist before
    // sandbox() freezes it. In particular, never resolve a filesystem require.
    lua.set_globals(env.clone())?;
    lua.sandbox(true)?;
    let validate = lua.create_function(|lua, root: Table| {
        read_node(lua, root, &mut Cache::new(), 0).map(|_| ())
    })?;
    // Dependencies precede their users. The module table belongs to this VM,
    // so failed hot reloads cannot change the active component graph.
    for (name, bytes) in [
        ("./runtime/reactivity", embedded!("runtime/reactivity")),
        ("./runtime/snapshot", embedded!("runtime/snapshot")),
        ("./runtime/router", embedded!("runtime/router")),
        ("./native-ui", embedded!("native-ui")),
        ("./ui", embedded!("ui")),
    ] {
        let module = lua
            .load(bytes)
            .set_mode(ChunkMode::Binary)
            .set_environment(env.clone())
            .set_name(format!("@ui/{}.luau", &name[2..]))
            .call::<mlua::Value>(&validate)?;
        modules.raw_set(name, module)?;
    }
    modules.set_readonly(true);
    // Use the sandbox's read-through environment for the workspace entry
    // point. FASTCALL assumes the full builtin set, so disable it here for
    // both embedded and edited source. The framework retains its own env.
    let entry = lua.globals();
    entry.set_readonly(true);
    entry.set_safeenv(false);
    Ok(entry)
}

// Only our compiler can construct this value. Never deserialize bytecode
// from the workspace file, a workbook or an MCP request.
pub(crate) struct WorkspaceEdit(Vec<u8>);

#[cfg(any(feature = "dev-ui", test))]
impl WorkspaceEdit {
    pub(crate) const MAX_BYTES: usize = 1024 * 1024;

    pub(crate) fn compile(text: &str) -> mlua::Result<Self> {
        if text.len() > Self::MAX_BYTES {
            return Err(mlua::Error::runtime("工作区脚本超过 1 MiB"));
        }
        mlua::chunk::Compiler::new()
            .set_optimization_level(1)
            .set_debug_level(1)
            .compile(text.trim_start_matches('\u{feff}'))
            .map(Self)
    }
}

pub struct Shell {
    lua: Lua,
    app: Table,
    previous: Option<Model>,
    cache: Cache,
    root: Rc<Node>,
    ticks: Rc<std::cell::Cell<u32>>,
}

impl Shell {
    pub fn new() -> mlua::Result<Self> {
        Self::load(None)
    }
    fn load(edit: Option<&WorkspaceEdit>) -> mlua::Result<Self> {
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::MATH | StdLib::STRING | StdLib::UTF8,
            mlua::LuaOptions::default(),
        )?;
        lua.set_memory_limit(64 * 1024 * 1024)?;
        let ticks = Rc::new(std::cell::Cell::new(0_u32));
        let budget = ticks.clone();
        lua.set_interrupt(move |_| {
            // An interrupt is a VM safepoint (call or loop backedge).
            let n = budget.get();
            if n >= 500_000 {
                return Err(mlua::Error::runtime("界面脚本运行超限"));
            }
            budget.set(n + 1);
            Ok(mlua::VmState::Continue)
        });
        let env = workspace_env(&lua)?;
        let shortcut = lua.create_function(|_, text: String| {
            Ok(crate::editor::workspace::shortcut_label(&text))
        })?;
        let bytes = edit.map_or(embedded!("workspace"), |edit| edit.0.as_slice());
        let app = lua
            .load(bytes)
            .set_mode(ChunkMode::Binary)
            .set_name("@ui/workspace.luau")
            .set_environment(env)
            .call::<Table>(shortcut)?;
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
    #[cfg(test)]
    pub(crate) fn reload(&mut self, source: &str, model: &Model) -> mlua::Result<()> {
        self.reload_compiled(&WorkspaceEdit::compile(source)?, model)
    }
    #[cfg(any(feature = "dev-ui", test))]
    pub(crate) fn reload_compiled(
        &mut self,
        edit: &WorkspaceEdit,
        model: &Model,
    ) -> mlua::Result<()> {
        // Validate in a new state. Never call into the document model or
        // replace the active handlers until its first frame succeeds.
        let mut next = Self::load(Some(edit))?;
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
                let root = read_node(&self.lua, snapshot, &mut self.cache, 0)?;
                if !self.func("advance")?.call::<bool>(())? {
                    self.func("finish")?.call::<()>(())?;
                    self.root = root;
                    return Ok(out);
                }
            }
            Err(mlua::Error::runtime("界面生命周期未稳定"))
        })();
        // Drop obsolete or rejected tables only after committing the root.
        self.cache.retain(|_, (_, node)| node.strong_count() != 0);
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
                    || p.caption_width != model.caption_width
                    || p.mac != model.mac
                    || p.tabs != model.tabs
                    || p.ext != model.ext
                    || p.mcp != model.mcp
                    || p.update_badge != model.update_badge
                    || p.version != model.version
                    || p.immersive != model.immersive
            });
            let tools = self.previous.as_ref().is_none_or(|p| {
                let compatibility =
                    |m: &Model| m.status.as_ref().is_some_and(|s| s.compatibility.is_some());
                compatibility(p) != compatibility(&model)
                    || (p.undo, p.redo, p.finding, p.ext, p.immersive)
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
                        || p.recoverable != model.recoverable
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
    pub fn pan_tabs(&mut self, step: i32) -> mlua::Result<()> {
        self.stage(|s| s.func("pan_tabs")?.call::<()>(step))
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

#[test]
fn luau_graph_and_navigation_preserve_committed_state() -> mlua::Result<()> {
    let shell = Shell::new()?;
    shell
        .lua
        .load(include_str!("../ui/runtime.spec.luau"))
        .set_name("@ui/runtime.spec.luau")
        .set_mode(ChunkMode::Text)
        .set_environment(shell.lua.globals())
        .exec()
}
