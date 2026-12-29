//! Vector artwork for the native shell. GPUI caches the masks by name and scale.
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct Icons;
impl AssetSource for Icons {
    fn load(&self, name: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let path = match name {
            "caption-min" => "M4.5 12.5H19.5",
            "caption-max" => "M4.5 4.5H19.5V19.5H4.5Z",
            "caption-restore" => "M4 8H16V20H4Z M8 8V4H20V16H16",
            "caption-close" => "M5 5L19 19 M19 5L5 19",
            "home" => "M3 10 12 3 21 10V20H15V13H9V20H3Z",
            "settings" => {
                "M9.6 2H14.4L15.1 4.6 17 5.7 19.6 5 22 9.1 20.1 11V13L22 14.9 19.6 19 17 18.3 15.1 19.4 14.4 22H9.6L8.9 19.4 7 18.3 4.4 19 2 14.9 3.9 13V11L2 9.1 4.4 5 7 5.7 8.9 4.6Z M15.5 12A3.5 3.5 0 1 1 8.5 12A3.5 3.5 0 1 1 15.5 12Z"
            }
            "folder" => {
                "M2 8V5Q2 4 4 4H9L11 7H20Q22 7 22 9V10 M2 8H21L19.5 18Q19.3 20 17 20H5Q3 20 3 18Z"
            }
            "refresh" => "M20 9A8 8 0 0 0 6 6L3 9M3 4V9H8 M4 15A8 8 0 0 0 18 18L21 15M21 20V15H16",
            "check" => "M5 12L10 17 19 7",
            "plus" => "M5 12H19 M12 5V19",
            "minus" => "M5 12H19",
            "fit" => "M9 4H4V9 M15 4H20V9 M9 20H4V15 M15 20H20V15 M8 8H16V16H8Z",
            "close" => "M6 6 18 18 M18 6 6 18",
            "left" => "M15 5 8 12 15 19",
            "right" => "M9 5 16 12 9 19",
            "keyboard" => {
                "M4 5H20Q22 5 22 7V17Q22 19 20 19H4Q2 19 2 17V7Q2 5 4 5Z M6 9H6.2 M10 9H10.2 M14 9H14.2 M18 9H18.2 M6 12H6.2 M10 12H10.2 M14 12H14.2 M18 12H18.2 M8 15.5H16"
            }
            "plug" => {
                "M8 4 11 7 M20 8 17 11 M13 5 19 11 M11 7 7 11C2 16 9 23 14 18L18 14 M5 19 2 22 M8 9 15 16 M15 4 17 2 M20 8 22 6"
            }
            "clock" => "M21 12A9 9 0 1 0 3 12A9 9 0 1 0 21 12 M12 6.5V12L16 14",
            "drop" => "M3 15V18Q3 21 6 21H18Q21 21 21 18V15 M12 3V15 M7 10 12 15 17 10",
            "book" => "M12 6C9 4 6 4 2 5V19Q7 17 12 20Q17 17 22 19V5Q17 3 12 6V20",
            "search" => "M17 10.5A7 7 0 1 0 3 10.5A7 7 0 1 0 17 10.5 M15.5 15.5 21 21",
            "star" | "star-on" => {
                "M12 2 15 8.5 22 9.5 17 14.5 18 22 12 18.5 6 22 7 14.5 2 9.5 9 8.5Z"
            }
            "image" => {
                "M5 3H19Q21 3 21 5V19Q21 21 19 21H5Q3 21 3 19V5Q3 3 5 3Z M3 18 9 12 13 16 16 13 21 18 M16 8A1.5 1.5 0 1 1 13 8A1.5 1.5 0 1 1 16 8"
            }
            "print" => {
                "M6 9V3H18V9 M6 17H3V10Q3 8 5 8H19Q21 8 21 10V17H18 M6 14H18V21H6Z M17 11H18"
            }
            "undo" => "M8 5 3 10 8 15 M3 10H14C21 10 22 17 18 20",
            "redo" => "M16 5 21 10 16 15 M21 10H10C3 10 2 17 6 20",
            "save" => {
                "M4 3H16L21 8V20Q21 21 20 21H4Q3 21 3 20V4Q3 3 4 3Z M8 3V9H15V3 M7 21V14H17V21"
            }
            "save-as" => {
                "M10 21H4Q3 21 3 20V4Q3 3 4 3H16L20 7V10 M8 3V9H15V3 M12 22 13 18 19 12 22 15 16 21Z"
            }
            "export" => "M10 4H5Q3 4 3 6V19Q3 21 5 21H17Q19 21 19 19V14 M11 13 21 3 M14 3H21V10",
            "tabs" => "M2 5H22V20H2Z M2 10H22 M10 5V10",
            "copy" => "M8 8H21V21H8Z M16 5V3H3V16H5",
            "dot" => "M17 12A5 5 0 1 0 7 12A5 5 0 1 0 17 12Z",
            "logo-1" | "logo-2" | "logo-3" => {
                let shape = match name {
                    "logo-1" => "M2 6L12 1V24L2 29Z",
                    "logo-2" => "M14 5H29L22 16H14Z",
                    _ => "M14 18H23L30 29H14Z",
                };
                return Ok(Some(Cow::Owned(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32"><path d="{shape}"/></svg>"#).into_bytes())));
            }
            "file-docx" | "file-xlsx" | "file-pptx" | "file-pdf" | "file-md" | "file-csv" => {
                let detail = match name {
                    "file-docx" => "M7 10H17 M7 13.5H17 M7 17H13",
                    "file-xlsx" => "M7 10H17V18H7Z M7 14H17 M12 10V18",
                    "file-pptx" => "M11 9A5 5 0 1 0 16 14H11Z M14 8V11H17",
                    "file-pdf" => "M6 17C12 17 15 7 12 8S14 18 18 16S5 13 6 17",
                    "file-md" => "M6.8 17V11L10 14 13 11V17 M16.5 11V17 M14.8 15 16.5 17 18.2 15",
                    _ => "M7 10H9 M12 10H17 M7 14H9 M12 14H17 M7 18H9 M12 18H17",
                };
                // Use a mask to cut the marks out of the tinted document.
                return Ok(Some(Cow::Owned(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><mask id="a"><rect width="24" height="24" fill="white"/><path stroke="black" stroke-width="1.45" stroke-linejoin="round" stroke-linecap="round" fill="none" d="{detail}"/></mask><path mask="url(#a)" d="M5 1H14L20 7V21Q20 23 18 23H5Q3 23 3 21V3Q3 1 5 1Z"/><path fill="white" opacity=".6" d="M14 1V6Q14 7 15 7H20Z"/></svg>"#).into_bytes())));
            }
            _ => return Ok(None),
        };
        let fill = if matches!(name, "dot" | "star-on") {
            "black"
        } else {
            "none"
        };
        let width = 1.75;
        Ok(Some(Cow::Owned(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path fill="{fill}" stroke="black" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round" d="{path}"/></svg>"#).into_bytes())))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
