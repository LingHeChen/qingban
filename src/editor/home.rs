use super::*;
use serde::{Deserialize, Serialize};
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Library {
    pub(super) recent: Vec<PathBuf>,
    pub(super) stars: Vec<PathBuf>,
    #[serde(default)]
    pub(super) page_swipes: PageSwipes,
    #[serde(default)]
    pub(super) recovery_off: bool,
    #[serde(default, deserialize_with = "settings::read_preferences")]
    pub(super) preferences: settings::Preferences,
}
pub(super) struct Home {
    pub(super) files: Library,
    pub(super) section: usize,
    pub(super) filter: String,
    pub focus: bool,
    pub(super) keys: HashMap<PathBuf, usize>,
    next_key: usize,
    pub(super) sizes: HashMap<PathBuf, Option<u64>>,
    pub(super) generation: u64,
}
#[cfg(windows)]
pub(super) fn default_settings() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("QingbanGPUI")
        .join("library.json")
}
#[cfg(target_os = "macos")]
pub(super) fn default_settings() -> PathBuf {
    let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    path.join("Library/Application Support/QingbanGPUI/library.json")
}
pub(super) fn settings() -> PathBuf {
    std::env::var_os("QINGBAN_GPUI_PROFILE")
        .filter(|p| !p.is_empty())
        .map(|dir| PathBuf::from(dir).join("library.json"))
        .unwrap_or_else(default_settings)
}
pub(super) fn isolated() -> bool {
    cfg!(test)
}

pub(super) fn size(n: u64) -> String {
    if n >= 1048576 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}
pub fn file_icon(p: &Brush, center: Location, h: f32, k: Kind) {
    let (fg, _) = accent(k);
    let at = |x: f32, y: f32| center + vec2(x - 12., y - 15.) * (h / 30.);
    let poly = |pts: &[(f32, f32)], c| {
        p.add(Primitive::convex_polygon(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            c,
            Stroke::NONE,
        ));
    };
    poly(&[(1., 0.), (15., 0.), (23., 8.), (23., 29.), (1., 29.)], fg);
    poly(
        &[(15., 0.), (23., 8.), (15., 8.)],
        Ink::from_white_alpha(145),
    );
    let rect = |x: f32, y: f32, w: f32, hh: f32| {
        p.rect_filled(Rect::from_min_max(at(x, y), at(x + w, y + hh)), 0, WHITE);
    };
    match k {
        Kind::Word => {
            for y in [11., 15.5, 20.] {
                rect(5.5, y, if y == 20. { 8. } else { 13. }, 1.8)
            }
        }
        Kind::Sheet => {
            for y in [11., 15.5, 20.] {
                rect(5., y, 5.5, 3.);
                rect(12., y, 6.5, 3.)
            }
        }
        Kind::Slides => {
            p.circle_filled(at(11., 17.), h * 0.2, WHITE);
            rect(11., 9., 8., 8.);
            p.line_segment([at(11., 17.), at(11., 9.)], Stroke::new(h * 0.052, fg));
            p.line_segment([at(11., 17.), at(19., 17.)], Stroke::new(h * 0.052, fg));
        }
        Kind::Pdf | Kind::Markdown | Kind::Csv => {
            label(
                p,
                at(12., 17.5),
                Align2::CENTER_CENTER,
                k.ext().to_uppercase(),
                heavy(h * 0.295),
                WHITE,
            );
        }
    }
}
impl Home {
    pub fn load() -> Self {
        let files: Library = (!isolated())
            .then(|| std::fs::read(settings()).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut home = Self {
            section: if files.recent.is_empty() { 2 } else { 0 },
            files,
            filter: String::new(),
            focus: false,
            keys: HashMap::new(),
            next_key: 0,
            sizes: HashMap::new(),
            generation: 0,
        };
        home.index();
        home
    }
    // Stable identities keep a popup attached to its file even when finishing
    // a background workbook load moves a different item to the top.
    pub(super) fn index(&mut self) {
        let old = std::mem::take(&mut self.keys);
        for path in self.files.recent.iter().chain(&self.files.stars) {
            self.keys.entry(path.clone()).or_insert_with(|| {
                old.get(path).copied().unwrap_or_else(|| {
                    let key = self.next_key;
                    self.next_key += 1;
                    key
                })
            });
        }
        self.generation += 1;
        self.sizes.retain(|path, _| self.keys.contains_key(path));
    }
    pub(super) fn store(&mut self) {
        self.index();
        let _ = self.persist();
    }
    // Changing a preference must not invalidate in-flight recent-file lookups.
    pub(super) fn persist(&self) -> Result<()> {
        if isolated() {
            return Ok(());
        }
        let p = settings();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        atomic_save(&p, &serde_json::to_vec(&self.files)?)
    }
    pub fn record(&mut self, p: &Path) {
        self.sizes.remove(p);
        if self.files.preferences.private_recent {
            return;
        }
        self.files.recent.retain(|q| q != p);
        self.files.recent.insert(0, p.into());
        self.files.recent.truncate(60);
        self.filter.clear();
        self.section = 0;
        self.store();
    }
}
