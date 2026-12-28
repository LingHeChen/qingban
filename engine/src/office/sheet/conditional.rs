//! Native worksheet rules. Keep source markup for unchanged and unsupported
//! groups, and edit rectangular references without materializing their cells.
use super::*;
use validation::{area, overlaps, reference, subtract, valid};
mod statistics;
mod xml;
pub use statistics::{ConditionalOutput, ConditionalStats};
pub(super) use xml::{Differentials, Palette, style_palette};

type Area = (Coord, Coord);
const LIMIT: usize = 4096;
const COMPLEX: &str = "选区含有复杂条件格式，已保留原规则。请缩小选区";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Greater,
    Less,
    Equal,
    AtLeast,
    AtMost,
    Unequal,
    Between,
    Outside,
}

impl Comparison {
    pub fn label(self) -> &'static str {
        use Comparison::*;
        match self {
            Greater => "大于",
            Less => "小于",
            Equal => "等于",
            AtLeast => "大于等于",
            AtMost => "小于等于",
            Unequal => "不等于",
            Between => "介于",
            Outside => "不介于",
        }
    }
    fn matches(self, n: f64, a: f64, b: f64) -> bool {
        use Comparison::*;
        match self {
            Greater => n > a,
            Less => n < a,
            Equal => n == a,
            AtLeast => n >= a,
            AtMost => n <= a,
            Unequal => n != a,
            Between => (a..=b).contains(&n),
            Outside => !(a..=b).contains(&n),
        }
    }
    pub fn interval(self) -> bool {
        matches!(self, Self::Between | Self::Outside)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Condition {
    Value(Comparison, f64, f64),
    Duplicate,
    Unique,
    DataBar,
    ColorScale,
}
impl Condition {
    pub fn description(self) -> String {
        match self {
            Self::Value(c, a, b) if c.interval() => format!("{} {a} 和 {b}", c.label()),
            Self::Value(c, a, _) => format!("{} {a}", c.label()),
            Self::Duplicate => "重复值".into(),
            Self::Unique => "唯一值".into(),
            Self::DataBar => "数据条".into(),
            Self::ColorScale => "双色刻度".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Red,
    Green,
    Blue,
    Amber,
}
impl Accent {
    pub const ALL: [Self; 4] = [Self::Red, Self::Green, Self::Blue, Self::Amber];
    pub fn colors(self) -> (u32, u32, u32) {
        match self {
            Self::Red => (0xffc7ce, 0x9c0006, 0xe15a61),
            Self::Green => (0xc6efce, 0x006100, 0x15987a),
            Self::Blue => (0xd9eafa, 0x194e90, 0x4285db),
            Self::Amber => (0xffeb9c, 0x9c5700, 0xe6a02e),
        }
    }
}

#[derive(Clone, Copy)]
enum Paint {
    Existing(usize),
    New(Accent),
    Bar { color: u32, low: f32, high: f32 },
    Scale(u32, u32),
}
#[derive(Clone, Copy)]
struct Rule {
    priority: u32,
    condition: Condition,
    paint: Paint,
}
#[derive(Clone)]
struct Group {
    areas: Vec<Area>,
    rules: Vec<Rule>,
    original: Option<usize>,
    trimmed: bool,
    unsupported: bool,
}
impl Group {
    fn contains(&self, at: Coord) -> bool {
        self.areas.iter().any(|&a| overlaps(a, (at, at)))
    }
    fn editable(&self, sh: &Sheet) -> bool {
        !self.unsupported
            && self.rules.iter().all(|r| match r.paint {
                Paint::Existing(i) => sh.base.differentials.get(i).is_some_and(|v| v.simple),
                _ => true,
            })
    }
    fn aggregate(&self) -> bool {
        self.rules
            .iter()
            .any(|r| !matches!(r.condition, Condition::Value(..)))
    }
}

#[derive(Clone, Default)]
pub(super) struct Rules {
    groups: Vec<Group>,
    protected: Vec<Area>,
    blocked: bool,
    highest_id: u32,
}

impl Sheet {
    fn conditions(&self) -> &Rules {
        self.conditional
            .as_deref()
            .unwrap_or_else(|| &self.layout().conditional)
    }
    pub fn condition_label(&self, at: Coord) -> Option<String> {
        let rules = self.conditions();
        if rules.blocked || rules.protected.iter().any(|&r| overlaps(r, (at, at))) {
            return Some("复杂规则 · 只读".into());
        }
        let g = rules.groups.iter().find(|g| g.contains(at))?;
        if !g.editable(self) {
            return Some("复杂规则 · 只读".into());
        }
        g.rules.first().map(|r| r.condition.description())
    }
    pub fn has_conditional(&self) -> bool {
        !self.conditions().groups.is_empty()
    }
    pub(crate) fn conditional_partial(&self) -> bool {
        let rules = self.conditions();
        rules.blocked
            || !rules.protected.is_empty()
            || rules.groups.iter().any(|g| !g.editable(self))
    }
    pub fn conditional_aggregates(&self) -> bool {
        self.conditions().groups.iter().any(Group::aggregate)
    }
    pub fn set_conditional(
        &mut self,
        areas: &[Area],
        value: Option<(Condition, Accent)>,
    ) -> Result<bool> {
        ensure!(
            !self.is_csv() && !self.chart_sheet(),
            "仅 XLSX 工作表支持条件格式"
        );
        ensure!(!self.readonly(), "工作表只读，无法修改条件格式");
        ensure!(
            !areas.is_empty() && areas.len() <= 64 && areas.iter().copied().all(valid),
            "请选择有效单元格区域"
        );
        let mut rules = self.conditions().clone();
        let touched = |rect: Area| areas.iter().any(|&a| overlaps(rect, a));
        ensure!(
            !rules.blocked && !rules.protected.iter().copied().any(touched),
            "{COMPLEX}"
        );
        let mut changed = false;
        for group in &mut rules.groups {
            if !group.areas.iter().copied().any(touched) {
                continue;
            }
            ensure!(group.editable(self), "{COMPLEX}");
            if subtract(&mut group.areas, areas)? {
                changed = true;
                group.trimmed = true;
            }
        }
        rules.groups.retain(|g| !g.areas.is_empty());
        if let Some((condition, accent)) = value {
            if let Condition::Value(c, a, b) = condition {
                ensure!(a.is_finite() && b.is_finite(), "请输入有效数字");
                ensure!(!c.interval() || a <= b, "下限不能大于上限");
            }
            let mut distinct = Vec::new();
            for &rect in areas {
                let mut pending = vec![rect];
                subtract(&mut pending, &distinct)?;
                distinct.extend(pending);
            }
            rules.highest_id = rules
                .highest_id
                .checked_add(1)
                .filter(|id| *id <= i32::MAX as u32)
                .context("条件格式优先级已用尽")?;
            let paint = match condition {
                Condition::DataBar => Paint::Bar {
                    color: accent.colors().2,
                    low: 0.,
                    high: 1.,
                },
                Condition::ColorScale => Paint::Scale(0xf5f9fc, accent.colors().2),
                _ => Paint::New(accent),
            };
            rules.groups.push(Group {
                areas: distinct,
                rules: vec![Rule {
                    priority: rules.highest_id,
                    condition,
                    paint,
                }],
                original: None,
                trimmed: false,
                unsupported: false,
            });
            changed = true;
        }
        ensure!(
            rules.groups.iter().map(|g| g.areas.len()).sum::<usize>() <= LIMIT,
            "条件格式区域过多"
        );
        if changed {
            self.conditional = Some(Arc::new(rules));
        }
        Ok(changed)
    }
    pub(super) fn needs_dxf(&self) -> bool {
        self.conditional.as_ref().is_some_and(|rules| {
            rules
                .groups
                .iter()
                .any(|g| g.rules.iter().any(|r| matches!(r.paint, Paint::New(_))))
        })
    }
}

#[cfg(test)]
mod tests;
