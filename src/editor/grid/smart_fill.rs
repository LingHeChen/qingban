//! Fill-handle gestures are planned in display coordinates. Only cell reads,
//! writes and formula translations use physical addresses.
use super::*;
mod series;
use series::Series;

const LIMIT: usize = 100_000;
const SAMPLES: usize = 32;

pub(super) enum Request {
    Down,
    Drag(Area),
}

pub(super) fn extend(lo: Coord, hi: Coord, to: Coord, pos: Location, rect: Rect) -> Option<Area> {
    let dx = (rect.left() - pos.x).max(pos.x - rect.right()).max(0.);
    let dy = (rect.top() - pos.y).max(pos.y - rect.bottom()).max(0.);
    let mut range = Area { lo, hi, slot: 0 };
    if (to.0 < lo.0 || to.0 > hi.0) && (dy >= dx || (lo.1..=hi.1).contains(&to.1)) {
        range.lo.0 = lo.0.min(to.0);
        range.hi.0 = hi.0.max(to.0);
    } else if to.1 < lo.1 || to.1 > hi.1 {
        range.lo.1 = lo.1.min(to.1);
        range.hi.1 = hi.1.max(to.1);
    } else {
        return None;
    }
    Some(range)
}

pub(super) fn scroll(u: &Pane, pos: Location, view: Rect, inset: Delta) {
    let edge = |x: f32, min: f32, max: f32, head: f32| {
        if x < min + 10. {
            min - head - 24.
        } else if x > max - 10. {
            max + 24.
        } else {
            x
        }
    };
    let p = pos2(
        edge(pos.x, view.left(), view.right(), inset.x),
        edge(pos.y, view.top(), view.bottom(), inset.y),
    );
    if p != pos {
        u.scroll_to_rect(Rect::from_center_size(p, Delta::splat(2.)), None);
        u.ctx().request_repaint();
    }
}

// A rectangle is a set of independent rows or columns. Negative offsets
// continue a sequence backwards; mixed patterns repeat from the nearest end.
struct Lane {
    horizontal: bool,
    fixed: usize,
    start: usize,
    len: usize,
    series: Option<Series>,
}
impl Lane {
    fn at(&self, n: usize) -> Coord {
        if self.horizontal {
            (self.fixed, n)
        } else {
            (n, self.fixed)
        }
    }
    fn new(v: &View, sh: &Sheet, horizontal: bool, fixed: usize, toggle: bool) -> Self {
        let (lo, hi) = v.grid.region();
        let (start, end) = if horizontal {
            (lo.1, hi.1)
        } else {
            (lo.0, hi.0)
        };
        let mut lane = Self {
            horizontal,
            fixed,
            start,
            len: end - start + 1,
            series: None,
        };
        if lane.len <= SAMPLES {
            let cells: Vec<_> = (start..=end).map(|n| v.grid.physical(lane.at(n))).collect();
            lane.series = Series::infer(sh, &cells);
            if toggle {
                lane.series = if lane.series.is_none()
                    && lane.len == 1
                    && !sh.is_literal(cells[0])
                    && !sh.is_formula(cells[0])
                {
                    sh.input(cells[0])
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.abs() < 1e10)
                        .map(|n| Series::Number(n, 1.))
                } else {
                    None
                };
            }
        }
        lane
    }
    fn value(&self, v: &View, sh: &Sheet, n: usize) -> Result<(Coord, Coord, String)> {
        let offset = n as i64 - self.start as i64;
        let src = v
            .grid
            .physical(self.at(self.start + offset.rem_euclid(self.len as i64) as usize));
        let dest = v.grid.physical(self.at(n));
        let value = if let Some(series) = &self.series {
            let mut text = series.value(offset).context("填充值超出范围，已取消")?;
            if !sh.is_csv() && text.starts_with(['=', '\'']) {
                text.insert(0, '\'');
            }
            text
        } else if sh.is_formula(src) {
            qingban::office::formula::translate(&sh.input(src), src, dest)
                .context("公式引用超出范围，填充已取消")?
        } else if !sh.is_csv() && sh.is_literal(src) {
            format!("'{}", sh.literal_text(src))
        } else {
            sh.input(src).into_owned()
        };
        Ok((src, dest, value))
    }
}

pub(super) fn preview(u: &Pane, v: &View, sh: &Sheet, range: Area, pos: Location) {
    let (lo, hi) = v.grid.region();
    let horizontal = (lo.0, hi.0) == (range.lo.0, range.hi.0);
    let fixed = if horizontal { hi.0 } else { hi.1 };
    let end = if range.lo != lo { range.lo } else { range.hi };
    let n = if horizontal { end.1 } else { end.0 };
    let lane = Lane::new(v, sh, horizontal, fixed, u.input(|i| i.modifiers.alt));
    let text = match lane.value(v, sh, n) {
        Ok((src, _, value)) => {
            let shown = if sh.date_format(src)
                && let Ok(num) = value.parse()
            {
                sh.format(src, num, &value)
            } else {
                value
            };
            format!(
                "{}  {}",
                address(v.grid.physical(lane.at(n))),
                shown
                    .trim_start_matches('\'')
                    .chars()
                    .take(15)
                    .collect::<String>()
            )
        }
        Err(_) => "超出范围".into(),
    };
    let clip = u.clip_rect();
    let x = (pos.x + 12.).min(clip.right() - 190.).max(clip.left());
    let y = (pos.y - 34.).min(clip.bottom() - 26.).max(clip.top());
    let r = Rect::from_min_size(pos2(x, y), vec2(188., 25.));
    frame(u.painter(), r, 4, WHITE, GREEN);
    label(
        &u.painter().with_clip_rect(r),
        r.center(),
        Align2::CENTER_CENTER,
        &text,
        heavy(12.),
        GREEN,
    );
}

fn adjacent(v: &View, sh: &Sheet, lo: Coord, hi: Coord) -> Result<Area> {
    let last = v.grid.last(sh.view_extent().0);
    let first = hi.0 + 1;
    ensure!(first <= last, "下方没有相邻数据");
    let occupied = |r, c| !sh.input(v.grid.physical((r, c))).is_empty();
    let side = [lo.1.checked_sub(1), (hi.1 + 1 < COLS).then_some(hi.1 + 1)]
        .into_iter()
        .flatten()
        .find(|&c| occupied(first, c))
        .context("相邻列下方没有连续数据")?;
    let mut area = Area { lo, hi, slot: 0 };
    for r in first..=last {
        if !occupied(r, side) || (lo.1..=hi.1).any(|c| occupied(r, c)) {
            break;
        }
        area.hi.0 = r;
        ensure!(
            region_size(lo, area.hi) <= LIMIT,
            "填充区域超过 10 万格，请分批操作"
        );
    }
    ensure!(area.hi != hi, "下方已有内容，未覆盖");
    Ok(area)
}

fn plan(v: &View, sh: &Sheet, range: Area, toggle: bool) -> Result<Vec<(Coord, Coord, String)>> {
    let (lo, hi) = v.grid.region();
    ensure!(
        region_size(range.lo, range.hi) <= LIMIT,
        "填充区域超过 10 万格，请分批操作"
    );
    let header = filter::current_header(v, sh);
    let mut populated = false;
    for r in range.lo.0..=range.hi.0 {
        for c in range.lo.1..=range.hi.1 {
            let at = v.grid.physical((r, c));
            ensure!(
                at.0 < ROWS && at.1 < COLS && !sh.locked(at) && sh.merged_bounds(at) == (at, at),
                "区域包含合并或受保护的单元格，填充已取消"
            );
            if (lo.0..=hi.0).contains(&r) && (lo.1..=hi.1).contains(&c) {
                populated |= !sh.input(at).is_empty();
            } else {
                ensure!(header != Some(at.0), "填充不能覆盖表头");
            }
        }
    }
    ensure!(populated, "请先输入要填充的内容");
    let horizontal = (lo.0, hi.0) == (range.lo.0, range.hi.0);
    let (fixed, source, full) = if horizontal {
        (lo.0..=hi.0, lo.1..=hi.1, range.lo.1..=range.hi.1)
    } else {
        (lo.1..=hi.1, lo.0..=hi.0, range.lo.0..=range.hi.0)
    };
    // The cell count alone doesn't bound memory for repeated long text.
    let mut bytes = 0usize;
    let mut changes = Vec::new();
    for index in fixed {
        let lane = Lane::new(v, sh, horizontal, index, toggle);
        for n in full.clone().filter(|n| !source.contains(n)) {
            let change = lane.value(v, sh, n)?;
            bytes = bytes.saturating_add(change.2.len());
            ensure!(bytes <= 32 * 1024 * 1024, "填充文本超过 32 MiB，请分批操作");
            changes.push(change);
        }
    }
    Ok(changes)
}

pub(super) fn apply(v: &mut View, sh: &mut Sheet, request: Request, toggle: bool) {
    let (lo, hi) = v.grid.region();
    let rows = v.grid.rows();
    prepare::change(v, sh, move |v, sh| {
        if v.grid.region() != (lo, hi) || v.grid.multiple() || v.grid.rows() != rows {
            v.message("选区已变化，填充已取消");
            return;
        }
        let range = match request {
            Request::Drag(range) => range,
            Request::Down => match adjacent(v, sh, lo, hi) {
                Ok(range) => range,
                Err(e) => return v.message(e.to_string()),
            },
        };
        let changes = match plan(v, sh, range, toggle) {
            Ok(changes) => changes,
            Err(e) => return v.message(e.to_string()),
        };
        let mut count = 0;
        for (src, dest, value) in changes {
            let changed = sh.set(dest, value);
            if sh.copy_date_format(src, dest) || changed {
                count += 1;
            }
        }
        if count > 0 {
            v.edit();
            v.grid.old_ext = None;
            v.message(format!("已填充 {count} 格"));
        }
        v.grid.at = range.lo;
        v.grid.anchor = range.hi;
    });
}
