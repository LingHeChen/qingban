//! Shared by the two Cargo build scripts. Only repository sources enter this
//! path. Runtime input is always loaded as text in a fresh sandbox.
use std::{env, fs, path::PathBuf};

pub fn compile(source: &str) {
    println!("cargo:rerun-if-changed={source}");
    let code = fs::read_to_string(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    let bytes = mlua::chunk::Compiler::new()
        .set_optimization_level(2)
        .set_debug_level(1)
        .compile(code)
        .unwrap_or_else(|e| panic!("{source}: {e}"));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(format!("{source}c"));
    fs::create_dir_all(out.parent().unwrap()).unwrap();
    fs::write(out, bytes).unwrap();
}
