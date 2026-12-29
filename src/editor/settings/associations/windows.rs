//! Windows owns the default-app chooser. Register capabilities in the
//! installer and let Settings handle confirmation, never edit UserChoice.
use super::{Action, COUNT, EXTENSIONS, Status};
use std::{path::PathBuf, ptr};
use windows_sys::Win32::{
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
    },
    UI::{
        Shell::{
            ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE, ASSOCSTR, ASSOCSTR_EXECUTABLE,
            ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
            SHELLEXECUTEINFOW, ShellExecuteExW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

const INSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\QingbanDesktop";
const CAPABILITIES: &str = r"Software\QingbanDesktop\Capabilities";
const SETTINGS: &str = "ms-settings:defaultapps";
// registeredAppUser is the URI-escaped value name under HKCU\Software\RegisteredApplications.
const APP_SETTINGS: &str = "ms-settings:defaultapps?registeredAppUser=%E8%BD%BB%E5%8A%9E";

struct Com(bool);
impl Com {
    fn initialize() -> Self {
        // SAFETY: the scope is local to the querying worker. S_FALSE also
        // increments COM's initialization count and requires CoUninitialize.
        Self(unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            ) >= 0
        })
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: paired with a successful initialization on this thread.
            unsafe { CoUninitialize() }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn read_reg(key: &str, value: &str) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let mut capacity = (buf.len() * 2) as u32;
    // SAFETY: NUL-terminated names and a writable buffer sized in bytes.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut capacity,
        )
    };
    (result == 0).then(|| decode(&buf)).flatten()
}

fn decode(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0)?;
    (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
}

fn query(ext: &[u16], kind: ASSOCSTR, buf: &mut [u16]) -> Option<String> {
    let mut size = buf.len() as u32;
    // SAFETY: the extension is NUL-terminated, size is in UTF-16 units.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE,
            kind,
            ext.as_ptr(),
            ptr::null(),
            buf.as_mut_ptr(),
            &mut size,
        )
    };
    (hr == 0).then(|| decode(buf)).flatten()
}

fn open_settings(uri: &str) -> bool {
    let file = wide(uri);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: file.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: use only our two fixed Settings URIs. NOASYNC is required
    // because the settings worker has no window message loop.
    unsafe { ShellExecuteExW(&mut info) != 0 }
}

fn run(open: bool) -> Result<Status, String> {
    let _com = Com::initialize();
    let installed = read_reg(INSTALL, "InstallLocation")
        .map(|dir| PathBuf::from(dir).join("Qingban.exe"))
        .filter(|exe| exe.is_file());
    let registered = installed.is_some()
        && read_reg(r"Software\RegisteredApplications", "轻办").as_deref() == Some(CAPABILITIES);
    if open && !(registered && open_settings(APP_SETTINGS) || open_settings(SETTINGS)) {
        return Err("请在 Windows 设置的「应用 → 默认应用」中选择轻办".into());
    }
    let hint = if registered {
        "请在 Windows「默认应用」中选择轻办，返回后刷新"
    } else if installed.is_some() {
        "按扩展名选择轻办。覆盖安装最新版后可按应用名查找"
    } else {
        "免安装版可右键文件，选择「打开方式」，选中 Qingban.exe 并设为始终使用"
    };
    let target = installed.or_else(|| {
        std::env::current_exe().ok().filter(|exe| {
            exe.file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("Qingban.exe"))
        })
    });
    let mut status = Status::new(Action::SystemSettings, hint);
    let mut buffer = vec![0u16; 32768];
    for (i, ext) in EXTENSIONS.iter().enumerate() {
        let ext = wide(&format!(".{ext}"));
        let handler = query(&ext, ASSOCSTR_EXECUTABLE, &mut buffer).map(PathBuf::from);
        status.is_default[i] = target
            .as_ref()
            .zip(handler.as_ref())
            .is_some_and(|(a, b)| same_file::is_same_file(a, b).unwrap_or(false));
        status.current[i] = if status.is_default[i] {
            Some("轻办".into())
        } else {
            query(&ext, ASSOCSTR_FRIENDLYAPPNAME, &mut buffer)
                .or_else(|| Some(handler?.file_stem()?.to_string_lossy().into_owned()))
        };
    }
    Ok(status)
}

pub(super) fn inspect() -> Result<Status, String> {
    run(false)
}

pub(super) fn apply(_: [bool; COUNT]) -> Result<Status, String> {
    run(true)
}
