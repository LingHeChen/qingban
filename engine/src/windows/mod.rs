//! Windows backend. File and print dialogs are native. PDFium is only
//! loaded for PDF operations, from the application directory.
mod dialogs;
mod font;
mod pdf;
mod pdfium;
mod writer;

pub use dialogs::{open_files, print_panel, save_file, startup_error};
pub use font::{bold_font, ui_font};
pub use pdf::{Note, Page, Pdf};
pub(crate) use writer::Writer;
