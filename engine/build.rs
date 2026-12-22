#[cfg(feature = "engine")]
mod compile_luau;

use std::{env, path::PathBuf};

fn main() {
    #[cfg(feature = "engine")]
    compile_luau::compile("src/analysis/api.luau");
    let os = env::var("CARGO_CFG_TARGET_OS").expect("target OS");
    if os == "windows" {
        return;
    }
    assert_eq!(os, "macos", "轻办引擎支持 macOS 和 Windows");
    let native = PathBuf::from("native");
    println!(
        "cargo:rerun-if-changed={}",
        native.join("macos.m").display()
    );
    cc::Build::new()
        .file(native.join("macos.m"))
        .file("src/slides/print.m")
        .flag("-fobjc-arc")
        .flag("-fmodules")
        .compile("qingban_macos");
    for framework in [
        "AppKit",
        "CoreText",
        "PDFKit",
        "CoreGraphics",
        "Foundation",
        "UniformTypeIdentifiers",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    if env::var_os("CARGO_FEATURE_MEDIA_FFMPEG").is_some() {
        println!("cargo:rerun-if-env-changed=QB_FFMPEG_DIR");
        let dir = PathBuf::from(env::var_os("QB_FFMPEG_DIR").expect("请设置 QB_FFMPEG_DIR"))
            .canonicalize()
            .expect("找不到 FFmpeg 安装目录");
        println!(
            "cargo:rerun-if-changed={}",
            native.join("media.c").display()
        );
        println!("cargo:rerun-if-changed={}", dir.join("include").display());
        println!("cargo:rerun-if-changed=src/media/preview.c");
        cc::Build::new()
            .include(&native)
            .file("src/media/preview.c")
            .include(dir.join("include"))
            .flag("-std=c11")
            .compile("qingban_media");
        println!(
            "cargo:rustc-link-search=native={}",
            dir.join("lib").display()
        );
        for lib in ["avformat", "avcodec", "avutil", "swscale", "swresample"] {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
        println!("cargo:rustc-link-lib=framework=AudioToolbox");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}/lib", dir.display());
    }
}
