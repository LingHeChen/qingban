//! Worker-only default document handlers. Inspecting the list never registers
//! apps or changes defaults. Call apply only from an explicit user action.
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

pub(crate) const EXTENSIONS: [&str; 9] = [
    "docx", "doc", "xlsx", "xls", "csv", "pptx", "ppt", "pdf", "md",
];
const COUNT: usize = EXTENSIONS.len();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)] // Direct and system-managed handlers share one settings UI.
pub(crate) enum Action {
    Direct,
    SystemSettings,
    Unavailable,
}

#[derive(Clone, Debug)]
pub(crate) struct Status {
    pub(crate) current: [Option<String>; COUNT],
    pub(crate) is_default: [bool; COUNT],
    pub(crate) action: Action,
    pub(crate) message: String,
}

impl Status {
    fn new(action: Action, message: &str) -> Self {
        Self {
            current: std::array::from_fn(|_| None),
            is_default: [false; COUNT],
            action,
            message: message.to_owned(),
        }
    }
}

pub(crate) fn inspect() -> Result<Status, String> {
    platform::inspect()
}

pub(crate) fn apply(selected: [bool; COUNT]) -> Result<Status, String> {
    if !selected.contains(&true) {
        return Err("请先选择要设为默认的文件类型".into());
    }
    platform::apply(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_selection_never_invokes_os() {
        assert!(apply([false; COUNT]).is_err());
    }

    #[test]
    fn installer_claims_the_same_extensions_as_settings() {
        let nsis = include_str!("../../../scripts/release/windows.nsi");
        let formats: Vec<_> = nsis
            .lines()
            .filter_map(|s| s.trim().strip_prefix("!insertmacro ${OP} "))
            .filter_map(|s| s.split_whitespace().next())
            .collect();
        assert_eq!(formats, EXTENSIONS);
    }
}
