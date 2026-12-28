//! Run the original file-format suites against the headless crate, with
//! neither the old window dependency nor its application binary on the path.
extern crate qingban_engine as qingban;

#[cfg(feature = "media-ffmpeg")]
#[path = "compat/seek.rs"]
mod seek;

#[cfg(feature = "analysis")]
#[path = "compat/analysis.rs"]
mod analysis;
#[path = "compat/large_workbook.rs"]
mod large_workbook;
#[path = "compat/legacy.rs"]
mod legacy;
#[path = "compat/media_playback.rs"]
mod media_playback;
#[path = "compat/printing.rs"]
mod printing;
#[path = "compat/roundtrip.rs"]
mod roundtrip;
#[path = "compat/slides_media.rs"]
mod slides_media;
#[path = "compat/summary.rs"]
mod summary;
#[path = "compat/text_formats.rs"]
mod text_formats;
