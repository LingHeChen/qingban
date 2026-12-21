use std::{env, path::PathBuf};

fn main() {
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
