use super::*;
use qingban::office::sheet::Merge;

pub(super) fn choices(u: &mut Pane, range: (Coord, Coord), sh: &Sheet) -> Option<Merge> {
    let (lo, hi) = range;
    let many = lo != hi;
    let can_split = many || !sh.complete() || sh.merged_bounds(lo).1 != lo;
    let mut choice = None;
    u.set_min_width(145.);
    for (name, action, enabled) in [
        ("合并后居中", Merge::Center, many),
        ("合并单元格", Merge::Cells, many),
        ("按行合并", Merge::EachRow, lo.1 < hi.1),
        ("取消合并", Merge::Remove, can_split),
    ] {
        if menus::item(u, name, "", enabled) {
            choice = Some(action);
        }
    }
    choice
}

pub(super) fn apply(v: &mut View, sh: &mut Sheet, how: Merge) {
    if v.grid.multiple() || v.grid.projected() || sh.is_csv() {
        return;
    }
    let (lo, hi) = v.grid.region();
    if sh.paged() && (!sh.complete() || hi.0 - lo.0 > 32) {
        if let Err(e) = prepare::merge(v, sh, lo, hi, how) {
            v.message(e.to_string());
        }
        return;
    }
    match sh.merge_cells(lo, hi, how) {
        Ok(true) => finish(v, lo, hi, how),
        Ok(false) => v.message("选区中没有已合并的单元格"),
        Err(e) => v.message(e.to_string()),
    }
}

pub(super) fn finish(v: &mut View, lo: Coord, hi: Coord, how: Merge) {
    if how == Merge::EachRow {
        v.grid.pick(lo, hi, false, false);
    } else {
        v.grid.select(lo);
    }
    v.grid.measured = Default::default();
    v.edit();
}
