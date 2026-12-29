#[path = "engine/compile_luau.rs"]
mod compile_luau;

use std::{env, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    } else if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let gestures = "src/app/gestures.m";
        let associations = "src/app/associations.m";
        println!("cargo:rerun-if-changed={gestures}");
        println!("cargo:rerun-if-changed={associations}");
        cc::Build::new()
            .file(gestures)
            .file(associations)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("qingban_gestures");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
    }
    for source in [
        "ui/runtime/reactivity.luau",
        "ui/runtime/snapshot.luau",
        "ui/runtime/router.luau",
        "ui/native-ui.luau",
        "ui/ui.luau",
        "ui/workspace.luau",
    ] {
        compile_luau::compile(source);
    }
    println!("cargo:rerun-if-env-changed=QB_FFMPEG_DIR");
    if env::var_os("CARGO_FEATURE_MEDIA_FFMPEG").is_some()
        && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
    {
        // Cargo propagates the engine's native link libraries but not its
        // linker arguments. Tests use the installation, bundles only use the
        // relative runpath after scripts/bundle.sh has removed the former.
        let lib = PathBuf::from(env::var_os("QB_FFMPEG_DIR").expect("请先设置 QB_FFMPEG_DIR"))
            .join("lib")
            .canonicalize()
            .expect("找不到 FFmpeg 动态库目录");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
}

fn windows_resources() {
    use std::process::Command;
    for path in ["qingban.rc", "Qingban.ico", "qingban.manifest"] {
        println!("cargo:rerun-if-changed=assets/windows/{path}");
    }
    println!("cargo:rerun-if-env-changed=QB_RC");
    let mut dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = "assets/windows/qingban.rc";
    let target = env::var("TARGET").unwrap();
    let defines = [
        format!("QB_VERSION=\"{}\"", env!("CARGO_PKG_VERSION")),
        format!("QB_MAJOR={}", env!("CARGO_PKG_VERSION_MAJOR")),
        format!("QB_MINOR={}", env!("CARGO_PKG_VERSION_MINOR")),
        format!("QB_PATCH={}", env!("CARGO_PKG_VERSION_PATCH")),
    ];
    let mut tool;
    if target.ends_with("-msvc")
        || env::var("QB_RC").as_deref() == Ok("zig")
        || env::var_os("CARGO_ZIGBUILD").is_some()
    {
        dir.push("Qingban.res");
        if target.ends_with("-msvc") {
            tool = cc::windows_registry::find(&target, "rc.exe")
                .unwrap_or_else(|| Command::new("rc.exe"));
        } else {
            tool = Command::new("zig");
            tool.arg("rc");
        }
        for d in defines {
            tool.arg("/d").arg(d);
        }
        tool.arg("/fo").arg(&dir).arg(rc);
    } else {
        dir.push("Qingban.o");
        tool = Command::new(env::var_os("QB_RC").unwrap_or_else(|| "windres".into()));
        for d in defines {
            tool.arg("-D").arg(d);
        }
        tool.args(["--codepage=65001", "-O", "coff", "-i", rc, "-o"])
            .arg(&dir);
    }
    assert!(
        tool.status()
            .expect("需要 rc.exe、windres 或 Zig 资源编译器")
            .success(),
        "无法编译 Windows 图标和版本信息"
    );
    println!("cargo:rustc-link-arg-bin=qingban-gpui={}", dir.display());
}
