//! Settings own the presentation of preferences. Recovery, the updater and
//! MCP continue to own their data, credentials and consent flows.
use super::*;
use serde::{Deserialize, Serialize};

mod associations;
mod handlers;
mod page;
mod widgets;

const ZOOMS: [(u16, &str); 5] = [
    (75, "75%"),
    (100, "100%"),
    (125, "125%"),
    (150, "150%"),
    (200, "200%"),
];

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PdfScale {
    #[default]
    Page,
    Width,
    Actual,
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MarkdownView {
    #[default]
    Preview,
    Split,
    Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    appearance: Appearance,
    zoom: u16,
    pdf_scale: PdfScale,
    continuous_pdf: bool,
    markdown: MarkdownView,
    pdf_outline: bool,
    md_outline: bool,
    pdf_width: Option<u16>,
    md_width: Option<u16>,
    reduce_motion: bool,
    manual_slides: bool,
    pub(super) private_recent: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            zoom: 100,
            pdf_scale: PdfScale::Page,
            continuous_pdf: false,
            markdown: MarkdownView::Preview,
            pdf_outline: true,
            md_outline: true,
            pdf_width: None,
            md_width: None,
            reduce_motion: false,
            manual_slides: false,
            private_recent: false,
        }
    }
}

// A malformed or newer display choice must not lose the recent list, the
// user's stars or the explicit backup switch stored alongside this section.
pub(super) fn read_preferences<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Preferences, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    // An unfamiliar option must not silently turn history back on.
    let private_recent = value
        .get("private_recent")
        .and_then(|v| v.as_bool())
        .unwrap_or_default();
    let mut prefs: Preferences = serde_json::from_value(value).unwrap_or(Preferences {
        private_recent,
        ..Default::default()
    });
    if !ZOOMS.iter().any(|&(zoom, _)| prefs.zoom == zoom) {
        prefs.zoom = 100;
    }
    Ok(prefs)
}

impl Preferences {
    pub(super) fn apply(&self, tab: &mut Tab) {
        let v = &mut tab.view;
        match tab.body.kind() {
            Kind::Pdf => {
                v.sidebar = self.pdf_outline;
                v.rail.preferred = self.pdf_width.map(f32::from);
                v.fit = self.pdf_scale != PdfScale::Actual;
                v.pdf.width_mode = self.pdf_scale == PdfScale::Width;
                v.pdf.set_continuous(self.continuous_pdf);
            }
            Kind::Slides => {
                v.reduce_motion = self.reduce_motion;
                v.manual_slides = self.manual_slides;
            }
            kind => {
                v.zoom = self.zoom as f32 / 100.;
                if kind == Kind::Markdown {
                    v.sidebar = self.md_outline;
                    v.rail.preferred = self.md_width.map(f32::from);
                    v.md.mode = match self.markdown {
                        MarkdownView::Preview => markdown::Mode::Preview,
                        MarkdownView::Split => markdown::Mode::Split,
                        MarkdownView::Source => markdown::Mode::Source,
                    };
                }
            }
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    #[default]
    General,
    Reading,
    Files,
    Privacy,
    About,
}

#[derive(Default)]
pub(super) struct State {
    section: Section,
    system_dark: bool,
    confirm_clear: bool,
    previous: Option<Id>,
    files: handlers::FileHandlers,
}

impl App {
    pub(crate) fn system_appearance(&mut self, dark: bool) {
        self.settings.system_dark = dark;
        self.sync_appearance();
    }

    pub(super) fn sync_appearance(&self) {
        set_dark(match self.home.files.preferences.appearance {
            Appearance::System => self.settings.system_dark,
            Appearance::Dark => true,
            Appearance::Light => false,
        });
    }

    pub(super) fn save_sidebar_size(&mut self) {
        let Some(tab) = self.current.and_then(|i| self.tabs.get_mut(i)) else {
            return;
        };
        let Some(change) = tab.view.rail.take_change() else {
            return;
        };
        let prefs = &mut self.home.files.preferences;
        let slot = match tab.body.kind() {
            Kind::Pdf => &mut prefs.pdf_width,
            Kind::Markdown => &mut prefs.md_width,
            _ => return,
        };
        let width = change.map(|n| n.round() as u16);
        if *slot != width {
            *slot = width;
            if self.home.persist().is_err() {
                self.say("本次目录宽度已调整，但未能保存到本机", true);
            }
        }
    }

    pub(crate) fn refresh_associations(&mut self, ctx: &CanvasContext) {
        if self.prompt == Some(Prompt::Settings) && self.settings.section == Section::Files {
            self.settings.files.refresh(ctx);
        }
    }

    pub(super) fn open_settings(&mut self, ctx: &CanvasContext) {
        Popup::close_all(ctx);
        self.settings.previous = ctx.memory(|f| f.focused());
        self.settings.files.clear_selection();
        self.settings.confirm_clear = false;
        self.prompt = Some(Prompt::Settings);
        self.refresh_associations(ctx);
        ctx.request_repaint();
    }

    fn leave_settings(&mut self, ctx: &CanvasContext) {
        self.prompt = None;
        self.settings.confirm_clear = false;
        if let Some(id) = self.settings.previous.take() {
            ctx.memory_mut(|f| f.request_focus(id));
        }
        ctx.request_repaint();
    }
}
