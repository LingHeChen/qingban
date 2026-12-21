use super::{
    theme::{Theme, flag, fraction},
    *,
};

fn direction(code: u32) -> Direction {
    use Direction::*;
    match code {
        1 => Up,
        2 => Right,
        3 => UpRight,
        4 => Down,
        6 => DownRight,
        8 => Left,
        9 => UpLeft,
        12 => DownLeft,
        _ => Down,
    }
}
fn path(s: &str) -> Option<Vec<[f32; 2]>> {
    let mut tokens = s
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .peekable();
    let pair = |x: &str, y: &str| {
        let point = [x.parse::<f32>().ok()?, y.parse::<f32>().ok()?];
        point
            .iter()
            .all(|v| v.is_finite() && v.abs() < 100.)
            .then_some(point)
    };
    let mut points: Vec<[f32; 2]> = vec![];
    let mut mode = "M";
    while let Some(t) = tokens.next() {
        if points.len() > 4096 {
            break;
        }
        if matches!(t, "E" | "e") {
            break;
        }
        if matches!(t, "Z" | "z") {
            points.push(*points.first()?);
            break;
        }
        if matches!(t, "M" | "L" | "C" | "m" | "l" | "c") {
            mode = t;
            continue;
        }
        let b = pair(t, tokens.next()?)?;
        if matches!(mode, "C" | "c") {
            let a = *points.last()?;
            let c = pair(tokens.next()?, tokens.next()?)?;
            let d = pair(tokens.next()?, tokens.next()?)?;
            for i in 1..=24 {
                let t = i as f32 / 24.;
                let u = 1. - t;
                let coord = |j: usize| {
                    a[j] * u * u * u
                        + 3. * b[j] * t * u * u
                        + 3. * c[j] * t * t * u
                        + d[j] * t * t * t
                };
                points.push([coord(0), coord(1)]);
            }
        } else {
            points.push(b)
        }
    }
    (points.len() >= 2).then_some(points)
}
fn effect_change(n: Node, t: &Theme, phase: Phase, unsupported: &mut Vec<String>) -> Change {
    if let Some(tracks) = Keyframes::decode(n, phase) {
        return Change::Keyframes(tracks);
    }
    let id = attr(n, "presetID").and_then(|s| s.parse::<usize>().ok());
    let sub = attr(n, "presetSubtype")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let filter = desc(n, "animEffect")
        .and_then(|e| attr(e, "filter"))
        .unwrap_or("");
    let dir = filter
        .split_once('(')
        .and_then(|(_, s)| s.strip_suffix(')'));
    if let Some(m) = desc(n, "animMotion") {
        if let Some(points) = attr(m, "path").and_then(path) {
            return Change::Motion(points);
        }
        if let Some(v) = child(m, "by") {
            return Change::Motion(vec![
                [0., 0.],
                [
                    fraction(v, "x").unwrap_or(0.),
                    fraction(v, "y").unwrap_or(0.),
                ],
            ]);
        }
    }
    if let Some(c) = desc(n, "animClr") {
        let text = desc(c, "attrName")
            .and_then(|a| a.text())
            .is_some_and(|s| s.contains("color") && !s.contains("fill"));
        if let Some(color) = child(c, "to").and_then(|to| t.color(to, None)) {
            return Change::Color {
                value: color.color,
                text,
                relative: None,
            };
        }
        if let Some(rgb) = child(c, "by").and_then(|by| child(by, "rgb")) {
            let relative = ["r", "g", "b"].map(|k| fraction(rgb, k).unwrap_or(0.));
            return Change::Color {
                value: 0,
                text,
                relative: Some(relative),
            };
        }
    }
    let scale = desc(n, "animScale")
        .and_then(|s| {
            (if phase == Phase::Enter {
                child(s, "from")
            } else {
                None
            })
            .or_else(|| child(s, "by"))
            .or_else(|| child(s, "to"))
            .or_else(|| child(s, "from"))
        })
        .map(|v| ["x", "y"].map(|k| fraction(v, k).unwrap_or(1.).clamp(0., 30.)));
    let mut rot = desc(n, "animRot")
        .and_then(|v| number(v, "by").or_else(|| number(v, "to")))
        .map(|v| v / 60000.);
    if rot.is_none() {
        rot = n
            .descendants()
            .find(|v| {
                tag(*v, "anim")
                    && desc(*v, "attrName").and_then(|n| n.text()) == Some("style.rotation")
            })
            .and_then(|a| {
                a.descendants()
                    .filter(|v| matches!(v.tag_name().name(), "strVal" | "fltVal"))
                    .filter_map(|n| number(n, "val"))
                    .find(|v| *v != 0.)
            });
    }
    if scale.is_some() || rot.is_some() {
        return Change::Transform {
            scale: scale.unwrap_or(if id == Some(49) { [0., 0.] } else { [1., 1.] }),
            rotation: rot.unwrap_or_default().clamp(-3600., 3600.),
            fade: filter == "fade",
        };
    }
    if filter == "fade" {
        return Change::Fade;
    }
    if filter.starts_with("wipe(") {
        return Change::Wipe(Direction::parse(dir.unwrap_or("right")));
    }
    if filter.starts_with("slide(") {
        return Change::Fly(Direction::parse(dir.unwrap_or("fromLeft")));
    }
    if filter.starts_with("barn(") {
        return Change::Split(filter.contains("Vertical"), filter.contains("in"));
    }
    if phase != Phase::Emphasis {
        match id {
            Some(1) => return Change::Appear,
            Some(2 | 12) => return Change::Fly(direction(sub)),
            Some(10) => return Change::Fade,
            Some(17) => return Change::Zoom(if sub == 10 { [0., 1.] } else { [1., 0.] }),
            Some(22) => return Change::Wipe(direction(sub)),
            Some(23) => return Change::Zoom([0., 0.]),
            _ => {}
        }
    }
    if tag(n, "set") {
        return Change::Appear;
    }
    if unsupported.len() < 32 && !unsupported.iter().any(|s| s == "部分动画已简化") {
        unsupported.push("部分动画已简化".into());
    }
    if phase == Phase::Emphasis {
        Change::Zoom([1.1, 1.1])
    } else {
        Change::Fade
    }
}

pub(super) fn decode(n: Node, t: &Theme, unsupported: &mut Vec<String>) -> Option<Effect> {
    let sp = n
        .descendants()
        .filter(|b| tag(*b, "cBhvr"))
        .find_map(|b| child(b, "tgtEl").and_then(|v| child(v, "spTgt")))?;
    let target = attr(sp, "spid")?.parse().ok()?;
    let paragraphs = desc(sp, "pRg").and_then(|range| {
        let start = attr(range, "st")?.parse::<usize>().ok()?;
        let end = attr(range, "end")
            .and_then(|s| s.parse().ok())
            .unwrap_or(start);
        Some(start..end.saturating_add(1))
    });
    let phase = match attr(n, "presetClass") {
        Some("entr") => Phase::Enter,
        Some("exit") => Phase::Exit,
        Some("path") => Phase::Motion,
        Some("emph") => Phase::Emphasis,
        _ if tag(n, "animMotion") => Phase::Motion,
        _ if tag(n, "animEffect") => {
            if attr(n, "transition") == Some("out") {
                Phase::Exit
            } else {
                Phase::Enter
            }
        }
        _ if tag(n, "set") => {
            if desc(n, "attrName").and_then(|a| a.text()) != Some("style.visibility") {
                return None;
            }
            if desc(n, "strVal").and_then(|a| attr(a, "val")) == Some("hidden") {
                Phase::Exit
            } else {
                Phase::Enter
            }
        }
        _ if matches!(n.tag_name().name(), "animRot" | "animScale" | "animClr") => Phase::Emphasis,
        _ => return None,
    };
    let change = effect_change(n, t, phase, unsupported);
    let nodes = || n.descendants().filter(|e| tag(*e, "cTn"));
    let duration = nodes()
        .filter_map(|e| number(e, "dur"))
        .fold(0f32, f32::max);
    let duration = if let Change::Keyframes(tracks) = &change {
        tracks.duration
    } else if matches!(change, Change::Appear) {
        0.
    } else if duration <= 1. {
        0.5
    } else {
        (duration as f64 / 1000.).min(120.)
    };
    let attr_fraction = |k| {
        if matches!(change, Change::Keyframes(_)) {
            // Child acceleration belongs to the channel that declared it.
            return fraction(n, k).unwrap_or(0.).clamp(0., 1.);
        }
        nodes()
            .find_map(|e| fraction(e, k))
            .unwrap_or(0.)
            .clamp(0., 1.)
    };
    let accel = attr_fraction("accel");
    let decel = attr_fraction("decel").min(1. - accel);
    let reverse = nodes().any(|n| flag(n, "autoRev") == Some(true));
    let repeats = nodes()
        .find_map(|e| number(e, "repeatCount"))
        .map_or(1., |v| (v / 1000.).clamp(0.01, 100.));
    let reset = attr(n, "fill") == Some("remove")
        || (phase == Phase::Emphasis && matches!(change, Change::Zoom(_)));
    let delay = if tag(n, "cTn") {
        0.
    } else {
        desc(n, "cTn")
            .and_then(|n| child(n, "stCondLst"))
            .and_then(|v| child(v, "cond"))
            .and_then(|v| number(v, "delay"))
            .unwrap_or(0.)
            .clamp(0., 86400000.) as f64
            / 1000.
    };
    Some(Effect {
        target,
        phase,
        paragraphs,
        change,
        delay,
        duration,
        reverse,
        repeats,
        accel,
        decel,
        reset,
    })
}
