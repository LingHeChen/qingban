//! The desktop owns the books and all permissions. The --mcp entry point
//! only translates JSON-RPC to a local, per-connection request stream.
use super::*;
use anyhow::{Context as _, bail};
use grid::Area;
use qingban::{
    analysis::source::ColumnCache,
    office::sheet::{Book, address},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

mod access;
mod analysis;
mod charts;
mod dialog;
mod protocol;
mod transport;
pub(crate) use protocol::stdio;

const PROMPT_TTL: Duration = Duration::from_secs(50);
const MAX_RESULT: usize = 384 * 1024;
type Answer = std::result::Result<Value, String>;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Scope {
    #[default]
    Selection,
    Workbook,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum SheetRef {
    Name(String),
    Number(usize),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "tool",
    content = "args",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Call {
    ListWorkbooks {},
    ListChartTargets {},
    CreateChart(charts::Create),
    InsertChart(charts::Insert),
    RequestAccess {
        workbook_id: Option<String>,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        selections: Vec<String>,
        reason: Option<String>,
    },
    ReadSelection {
        grant_id: String,
        #[serde(alias = "color")]
        selection: Option<String>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    InspectWorkbook {
        grant_id: String,
        source: Option<String>,
        sheet: Option<SheetRef>,
        header: Option<usize>,
        preview: Option<usize>,
    },
    RunAnalysis {
        grant_id: String,
        #[serde(default)]
        selections: Vec<String>,
        script: String,
        preview: Option<usize>,
    },
    ReleaseAccess {
        grant_id: String,
    },
}
impl Call {
    fn target(&self) -> Option<&str> {
        match self {
            Self::RequestAccess { workbook_id, .. } => workbook_id.as_deref(),
            Self::ReadSelection { grant_id, .. }
            | Self::InspectWorkbook { grant_id, .. }
            | Self::RunAnalysis { grant_id, .. }
            | Self::ReleaseAccess { grant_id } => Some(grant_id),
            Self::CreateChart(c) => Some(&c.grant_id),
            Self::InsertChart(c) => Some(&c.target_id),
            Self::ListWorkbooks {} | Self::ListChartTargets {} => None,
        }
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.target()
                .is_none_or(|s| !s.is_empty() && s.len() <= 100),
            "无效的工作簿或授权标识"
        );
        if let Self::RequestAccess { selections, .. } | Self::RunAnalysis { selections, .. } = self
        {
            ensure!(
                selections.len() <= 12 && selections.iter().all(|s| (1..=64).contains(&s.len())),
                "请使用选区编号或颜色"
            );
        }
        match self {
            Self::CreateChart(c) => c.validate()?,
            Self::InsertChart(c) => c.validate()?,
            Self::RequestAccess {
                selections,
                reason,
                scope,
                ..
            } => {
                ensure!(
                    reason.as_ref().is_none_or(|s| s.chars().count() <= 240),
                    "用途说明请控制在 240 字以内"
                );
                ensure!(
                    selections.is_empty() || *scope == Scope::Selection,
                    "指定选区时请使用 selection 授权"
                );
            }
            Self::ReadSelection {
                limit, selection, ..
            } => {
                ensure!(
                    limit.is_none_or(|n| (1..=100).contains(&n)),
                    "读取行数应为 1 至 100"
                );
                ensure!(
                    selection.as_ref().is_none_or(|s| s.len() <= 64),
                    "请选择授权的编号或颜色"
                );
            }
            Self::RunAnalysis {
                script, preview, ..
            } => {
                ensure!(
                    !script.trim().is_empty() && script.len() <= 64 * 1024,
                    "脚本应为 1 至 65536 字节"
                );
                ensure!(preview.unwrap_or(10) <= 100, "预览行数应为 0 至 100");
            }
            Self::InspectWorkbook {
                preview, header, ..
            } => {
                ensure!(preview.unwrap_or(0) <= 100, "预览行数应为 0 至 100");
                ensure!(
                    header.is_none_or(|h| (1..=1_048_576).contains(&h)),
                    "表头行号从 1 开始"
                );
            }
            _ => (),
        }
        Ok(())
    }
}

fn token() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
}

fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}')).take(max).collect()
}
fn paths() -> PathBuf {
    home::settings().with_file_name("mcp")
}

#[derive(Default)]
pub(super) struct Agent {
    server: Option<transport::Server>,
    pending: Option<access::Pending>,
    insertion: Option<charts::Pending>,
    grants: Vec<access::Grant>,
    clients: Vec<access::Client>,
    next_client: usize,
    confirming: Option<usize>,
    notice: Option<String>,
    last_request: Option<Instant>,
    busy: Arc<AtomicBool>,
    columns: ColumnCache,
}

fn selection_json(a: Area, active: Area, map: Option<&[usize]>) -> Value {
    let color = a.swatch();
    let mut out = json!({
        "id":format!("s{}",a.number()), "number":a.number(), "active":a==active,
        "address":a.address(map), "rows":a.hi.0+1-a.lo.0,"columns":a.hi.1+1-a.lo.1,
        "color_name":color.name, "color":color.english, "color_hex":format!("#{:06X}",color.rgb),
        "first_column":qingban::office::sheet::column(a.lo.1),
        "last_column":qingban::office::sheet::column(a.hi.1),
        "projected":map.is_some()
    });
    if let Some(rows) = map {
        let selected = &rows[a.lo.0..=a.hi.0];
        out["source_rows"] = json!(selected.iter().take(64).map(|r| r + 1).collect::<Vec<_>>());
        out["source_rows_truncated"] = json!(selected.len() > 64);
    }
    out
}
/// Resolve names only against the offered (or already authorized) rectangles.
fn choose_areas(areas: &[Area], selectors: &[String]) -> Result<Vec<Area>> {
    if selectors.is_empty() {
        return Ok(areas.to_vec());
    }
    let mut chosen = Vec::with_capacity(selectors.len());
    for name in selectors {
        let a = *areas
            .iter()
            .find(|&&a| matches_area(a, name))
            .context("请求的颜色或选区不存在或未获授权，请重新调用 list_workbooks")?;
        ensure!(!chosen.contains(&a), "请勿重复指定选区");
        chosen.push(a);
    }
    Ok(chosen)
}

fn matches_area(a: Area, selector: &str) -> bool {
    let s = selector.trim();
    let c = a.swatch();
    s.eq_ignore_ascii_case(&format!("s{}", a.number()))
        || s.eq_ignore_ascii_case(c.english)
        || s == c.name
        || s.strip_suffix('色').unwrap_or(s) == c.name.trim_end_matches('色')
        || s.eq_ignore_ascii_case(&format!("#{:06X}", c.rgb))
}

#[cfg(test)]
pub(super) mod testing {
    use super::*;
    use transport::{Bridge, Server};
    #[derive(Default)]
    pub(in crate::editor) struct Peer(Bridge);
    impl Peer {
        pub fn call(&self, dir: &Path, tool: &str, args: Value, stop: &AtomicBool) -> Answer {
            let call = serde_json::from_value(json!({"tool":tool,"args":args}))
                .map_err(|e| e.to_string())?;
            self.0.call(dir, "Test Agent", call, stop)
        }
    }
    impl Agent {
        pub(in crate::editor) fn test_start(&mut self, ctx: &CanvasContext, dir: &Path) {
            self.server = Some(Server::start(ctx, dir).unwrap());
        }
        pub(in crate::editor) fn expire(&mut self) {
            self.pending.as_mut().unwrap().request.arrived = Instant::now() - PROMPT_TTL;
        }
    }
}
