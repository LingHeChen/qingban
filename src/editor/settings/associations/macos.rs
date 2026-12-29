use super::{Action, COUNT, EXTENSIONS, Status};
use std::ffi::{CStr, c_char, c_int};

// Use only the document types in our Info.plist. An extension inferred at
// runtime could resolve to a much broader type, such as public.plain-text.
const TYPES: [&CStr; COUNT] = [
    c"org.openxmlformats.wordprocessingml.document",
    c"com.microsoft.word.doc",
    c"org.openxmlformats.spreadsheetml.sheet",
    c"com.microsoft.excel.xls",
    c"public.comma-separated-values-text",
    c"org.openxmlformats.presentationml.presentation",
    c"com.microsoft.powerpoint.ppt",
    c"com.adobe.pdf",
    c"net.daringfireball.markdown",
];

unsafe extern "C" {
    fn qb_installed_app(out: *mut c_char, length: usize) -> c_int;
    fn qb_default_handler(
        identifier: *const c_char,
        installed: *const c_char,
        out: *mut c_char,
        length: usize,
    ) -> c_int;
    fn qb_set_default_handler(identifier: *const c_char, installed: *const c_char) -> c_int;
}

fn installed() -> [u8; 4096] {
    let mut path = [0_u8; 4096];
    // SAFETY: the native function writes at most the supplied capacity.
    if unsafe { qb_installed_app(path.as_mut_ptr().cast(), path.len()) } == 0 {
        path[0] = 0;
    }
    path
}

fn read(path: &CStr) -> Status {
    let mut status = if path.is_empty() {
        Status::new(
            Action::Unavailable,
            "请先将正式版轻办安装到「应用程序」文件夹",
        )
    } else {
        Status::new(Action::Direct, "")
    };
    for (i, uti) in TYPES.iter().enumerate() {
        let mut name = [0_u8; 1024];
        // SAFETY: both C strings remain valid during the synchronous query,
        // and name is a writable buffer of precisely the given length.
        status.is_default[i] = unsafe {
            qb_default_handler(
                uti.as_ptr(),
                path.as_ptr(),
                name.as_mut_ptr().cast(),
                name.len(),
            ) != 0
        };
        status.current[i] = CStr::from_bytes_until_nul(&name)
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string_lossy().into_owned());
    }
    status
}

pub(super) fn inspect() -> Result<Status, String> {
    Ok(read(
        CStr::from_bytes_until_nul(&installed()).unwrap_or_default(),
    ))
}

pub(super) fn apply(selected: [bool; COUNT]) -> Result<Status, String> {
    let target = installed();
    let path = CStr::from_bytes_until_nul(&target).unwrap_or_default();
    apply_with(
        selected,
        || read(path),
        |i| {
            // SAFETY: both strings live through the call. The ObjC block only
            // captures its own URL and UTType, never a pointer into Rust.
            unsafe { qb_set_default_handler(TYPES[i].as_ptr(), path.as_ptr()) }
        },
    )
}

// Always report the associations macOS actually returned. The user may
// decline a consent sheet after accepting a subset of the requested types.
fn apply_with(
    selected: [bool; COUNT],
    mut query: impl FnMut() -> Status,
    mut set: impl FnMut(usize) -> i32,
) -> Result<Status, String> {
    let before = query();
    if before.action != Action::Direct {
        return Ok(before);
    }
    let mut outcome = "未能更改";
    for (i, &want) in selected.iter().enumerate() {
        if !want || before.is_default[i] {
            continue;
        }
        match set(i) {
            1 => {
                outcome = "已取消，以下类型未更改";
                break;
            }
            2 => {
                outcome = "等待确认超时，请刷新后检查";
                break;
            }
            _ => {}
        }
    }
    let mut after = query();
    let missing = EXTENSIONS
        .iter()
        .enumerate()
        .filter(|&(i, _)| selected[i] && !after.is_default[i])
        .map(|(_, ext)| ext.to_ascii_uppercase())
        .collect::<Vec<_>>();
    after.message = if missing.is_empty() {
        "所选文件类型已默认用轻办打开".into()
    } else {
        format!("{outcome} · {}", missing.join("、"))
    };
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_uses_only_declared_types() {
        let plist = include_str!("../../../../assets/Info.plist");
        for uti in TYPES {
            assert!(plist.contains(&format!("<string>{}</string>", uti.to_str().unwrap())));
        }
    }

    #[test]
    fn changing_handlers_respects_selection_and_stops_if_declined() {
        let mut picked = [false; COUNT];
        picked[0..4].fill(true);
        let mut before = Status::new(Action::Direct, "");
        before.is_default[0] = true;
        let mut after = before.clone();
        after.is_default[1] = true;
        let mut calls = Vec::new();
        let mut states = [before, after].into_iter();
        let result = apply_with(
            picked,
            || states.next().unwrap(),
            |i| {
                calls.push(i);
                i32::from(i == 2)
            },
        )
        .unwrap();
        assert_eq!(calls, [1, 2]);
        assert!(result.message.contains("已取消"));
        assert!(result.message.contains("XLSX、XLS"));
        assert!(result.is_default[0] && result.is_default[1]);
        assert!(!result.is_default[2]);
    }

    #[test]
    fn no_installed_copy_never_sets_a_temporary_handler() {
        let status = apply_with(
            [true; COUNT],
            || Status::new(Action::Unavailable, "未安装"),
            |_| panic!(),
        )
        .unwrap();
        assert_eq!(status.action, Action::Unavailable);
    }
}
