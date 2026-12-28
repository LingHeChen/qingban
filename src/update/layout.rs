//! Only paths from the installed GPUI layout may be reconstructed or moved.
//! The uninstaller, unrelated portable files, and the macOS update source folder
//! are never installation destinations. Changes to this set require a full install.
pub(super) const WIN_FILES: &[&str] = &[
    "FFmpeg/COPYING.LGPLv2.1",
    "FFmpeg/FFmpeg-source.tar.xz",
    "FFmpeg/FFmpeg-source.tar.xz.sha256",
    "FFmpeg/LICENSE.md",
    "FFmpeg/build_ffmpeg_windows.sh",
    "LICENSE.txt",
    "Notices/GPUI-APACHE.txt",
    "Notices/Luau-MIT.txt",
    "Notices/NotoSansSC-OFL.txt",
    "Notices/PDFium.txt",
    "Notices/Rust.txt",
    "Notices/mlua-MIT.txt",
    "Qingban.exe",
    "QingbanMedia.dll",
    "README.txt",
    "avcodec-63.dll",
    "avformat-63.dll",
    "avutil-61.dll",
    "pdfium.dll",
    "swresample-7.dll",
    "swscale-10.dll",
];

pub(super) const SOURCE: &[&str] = &[
    "许可与源码/COPYING.LGPLv2.1",
    "许可与源码/FFmpeg-source.tar.xz",
    "许可与源码/FFmpeg-source.tar.xz.sha256",
    "许可与源码/LICENSE",
    "许可与源码/LICENSE.md",
    "许可与源码/README.txt",
    "许可与源码/build_ffmpeg_minimal.sh",
];

pub(super) const MAC_FILES: &[(&str, u32, Option<&str>)] = &[
    ("Contents/CodeResources", 0o100644, None),
    (
        "Contents/Frameworks/libavcodec.63.24.100.dylib",
        0o100755,
        None,
    ),
    (
        "Contents/Frameworks/libavcodec.63.dylib",
        0o120755,
        Some("libavcodec.63.24.100.dylib"),
    ),
    (
        "Contents/Frameworks/libavcodec.dylib",
        0o120755,
        Some("libavcodec.63.24.100.dylib"),
    ),
    (
        "Contents/Frameworks/libavformat.63.16.100.dylib",
        0o100755,
        None,
    ),
    (
        "Contents/Frameworks/libavformat.63.dylib",
        0o120755,
        Some("libavformat.63.16.100.dylib"),
    ),
    (
        "Contents/Frameworks/libavformat.dylib",
        0o120755,
        Some("libavformat.63.16.100.dylib"),
    ),
    (
        "Contents/Frameworks/libavutil.61.19.100.dylib",
        0o100755,
        None,
    ),
    (
        "Contents/Frameworks/libavutil.61.dylib",
        0o120755,
        Some("libavutil.61.19.100.dylib"),
    ),
    (
        "Contents/Frameworks/libavutil.dylib",
        0o120755,
        Some("libavutil.61.19.100.dylib"),
    ),
    (
        "Contents/Frameworks/libswresample.7.6.100.dylib",
        0o100755,
        None,
    ),
    (
        "Contents/Frameworks/libswresample.7.dylib",
        0o120755,
        Some("libswresample.7.6.100.dylib"),
    ),
    (
        "Contents/Frameworks/libswresample.dylib",
        0o120755,
        Some("libswresample.7.6.100.dylib"),
    ),
    (
        "Contents/Frameworks/libswscale.10.5.100.dylib",
        0o100755,
        None,
    ),
    (
        "Contents/Frameworks/libswscale.10.dylib",
        0o120755,
        Some("libswscale.10.5.100.dylib"),
    ),
    (
        "Contents/Frameworks/libswscale.dylib",
        0o120755,
        Some("libswscale.10.5.100.dylib"),
    ),
    ("Contents/Info.plist", 0o100644, None),
    ("Contents/MacOS/Qingban", 0o100755, None),
    ("Contents/Resources/FFmpeg/COPYING.LGPLv2.1", 0o100644, None),
    (
        "Contents/Resources/FFmpeg/FFmpeg-source.tar.xz.sha256",
        0o100644,
        None,
    ),
    ("Contents/Resources/FFmpeg/LICENSE.md", 0o100644, None),
    ("Contents/Resources/FFmpeg/README.txt", 0o100644, None),
    (
        "Contents/Resources/FFmpeg/build_ffmpeg_minimal.sh",
        0o100755,
        None,
    ),
    ("Contents/Resources/Notices/GPUI-APACHE.txt", 0o100644, None),
    ("Contents/Resources/Notices/Luau-MIT.txt", 0o100644, None),
    (
        "Contents/Resources/Notices/Qingban-LICENSE.txt",
        0o100644,
        None,
    ),
    ("Contents/Resources/Notices/Rust.txt", 0o100644, None),
    ("Contents/Resources/Notices/blade-MIT.txt", 0o100644, None),
    (
        "Contents/Resources/Notices/convert-case-MIT.txt",
        0o100644,
        None,
    ),
    (
        "Contents/Resources/Notices/malloc_buf-MIT.txt",
        0o100644,
        None,
    ),
    ("Contents/Resources/Notices/mlua-MIT.txt", 0o100644, None),
    ("Contents/Resources/Notices/objc2-MIT.txt", 0o100644, None),
    ("Contents/Resources/Notices/taffy-MIT.txt", 0o100644, None),
    ("Contents/Resources/Qingban.icns", 0o100644, None),
    ("Contents/_CodeSignature/CodeResources", 0o100644, None),
];
