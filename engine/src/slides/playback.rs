//! Basic media timing only. Never rebuild unrelated animation trees.
use super::*;

pub(super) fn read(shape: Node) -> PlaybackSettings {
    let Some(id) = desc(shape, "cNvPr").and_then(|n| attr(n, "id")) else {
        return PlaybackSettings::default();
    };
    let Some(timing) = shape.document().descendants().find(|n| tag(*n, "timing")) else {
        return PlaybackSettings::default();
    };
    let Some(media) = timing.descendants().find(|n| {
        matches!(n.tag_name().name(), "audio" | "video")
            && child(*n, "cMediaNode")
                .and_then(|m| child(m, "tgtEl"))
                .is_some_and(|t| {
                    t.descendants()
                        .any(|t| tag(t, "spTgt") && attr(t, "spid") == Some(id))
                })
    }) else {
        return PlaybackSettings::default();
    };
    let Some(time) = desc(media, "cTn") else {
        return PlaybackSettings::default();
    };
    let mut start = MediaStart::Automatic;
    // Producers often put the start trigger on an enclosing parallel node.
    for node in time.ancestors().take_while(|n| !tag(*n, "timing")) {
        if let Some(list) = child(node, "stCondLst") {
            if list
                .descendants()
                .any(|n| tag(n, "cond") && attr(n, "evt") == Some("onClick"))
            {
                start = if list.descendants().any(|n| tag(n, "spTgt")) {
                    MediaStart::OnClick
                } else {
                    MediaStart::OnPageClick
                };
                break;
            }
            if list
                .descendants()
                .any(|n| tag(n, "cond") && attr(n, "delay").is_some_and(|v| v != "0"))
            {
                start = MediaStart::OnClick;
            }
        }
        if attr(node, "nodeType") == Some("clickEffect") {
            start = MediaStart::OnPageClick;
        }
    }
    PlaybackSettings {
        start,
        looping: time
            .ancestors()
            .take_while(|n| !tag(*n, "timing"))
            .any(|n| {
                attr(n, "repeatCount") == Some("indefinite")
                    || attr(n, "repeatDur") == Some("indefinite")
            }),
    }
}

fn behavior(media: &Media, shape_id: &str, time_id: u64) -> String {
    let kind = if media.kind == MediaKind::Audio {
        "audio"
    } else {
        "video"
    };
    let trigger = match media.playback.start {
        MediaStart::Automatic => "<p:cond delay=\"0\"/>".to_owned(),
        MediaStart::OnClick => format!(
            r#"<p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="{shape_id}"/></p:tgtEl></p:cond>"#
        ),
        MediaStart::OnPageClick => {
            r#"<p:cond evt="onClick" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond>"#.to_owned()
        }
    };
    let repeat = if media.playback.looping {
        r#" repeatCount="indefinite""#
    } else {
        ""
    };
    format!(
        r#"<p:{kind}><p:cMediaNode vol="100000" numSld="1" showWhenStopped="1"><p:cTn id="{time_id}" dur="indefinite" fill="hold" restart="always"{repeat}><p:stCondLst>{trigger}</p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{shape_id}"/></p:tgtEl></p:cMediaNode></p:{kind}>"#
    )
}

pub(super) fn write(src: &str, updates: &[(String, Media)]) -> Result<String> {
    if updates.is_empty() {
        return Ok(src.into());
    }
    let doc = Document::parse(src)?;
    let root = doc.root_element();
    let timing = child(root, "timing");
    let mut edits = vec![];
    let mut next = timing.map_or(0, |t| {
        t.descendants()
            .filter(|n| tag(*n, "cTn"))
            .filter_map(|n| attr(n, "id")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
    });
    let mut added = String::new();
    if let Some(timing) = timing {
        for (id, _) in updates {
            // Editing a media start rule deliberately replaces that object's media behavior,
            // but must not silently remove an unrelated animation or command for the same object.
            ensure!(
                !timing.descendants().any(|n| {
                    tag(n, "spTgt")
                        && attr(n, "spid") == Some(id.as_str())
                        && n.ancestors().any(|a| tag(a, "cBhvr"))
                }),
                "此媒体带有复杂动画/命令，请先在原演示软件简化后再修改播放设置"
            );
            for node in timing.descendants().filter(|n| {
                matches!(n.tag_name().name(), "audio" | "video")
                    && child(*n, "cMediaNode")
                        .and_then(|m| child(m, "tgtEl"))
                        .is_some_and(|t| {
                            t.descendants()
                                .any(|t| tag(t, "spTgt") && attr(t, "spid") == Some(id.as_str()))
                        })
            }) {
                // Remove a dedicated trigger wrapper as well, but keep tmRoot/mainSeq scaffolds.
                let mut branch = node;
                for ancestor in node.ancestors().skip(1) {
                    if !matches!(ancestor.tag_name().name(), "childTnLst" | "cTn" | "par")
                        || matches!(attr(ancestor, "nodeType"), Some("tmRoot" | "mainSeq"))
                        || ancestor
                            .descendants()
                            .any(|n| tag(n, "spTgt") && attr(n, "spid") != Some(id.as_str()))
                        || ancestor
                            .descendants()
                            .filter(|n| matches!(n.tag_name().name(), "audio" | "video"))
                            .count()
                            != 1
                    {
                        break;
                    }
                    if tag(ancestor, "par") {
                        branch = ancestor;
                    }
                }
                edits.push((branch.range(), String::new()));
            }
        }
    }
    for (id, media) in updates {
        next = next.checked_add(1).context("时间轴编号超出范围")?;
        added.push_str(&behavior(media, id, next));
    }
    if let Some(timing) = timing {
        let list = timing
            .descendants()
            .find(|n| {
                tag(*n, "childTnLst")
                    && n.parent()
                        .is_some_and(|p| attr(p, "nodeType") == Some("tmRoot"))
            })
            .or_else(|| child(timing, "tnLst"));
        if let Some(list) = list {
            let at = list.range().start + raw(list).rfind("</").context("时间轴列表异常")?;
            edits.push((at..at, added));
        } else {
            bail!("无法安全扩展此媒体时间轴");
        }
    } else {
        next = next.checked_add(1).context("时间轴编号超出范围")?;
        let xml = format!(
            r#"<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:tnLst><p:par><p:cTn id="{next}" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>{added}</p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
        );
        let at = child(root, "extLst").map_or_else(
            || root.range().start + raw(root).rfind("</").unwrap(),
            |n| n.range().start,
        );
        edits.push((at..at, xml));
    }
    // Duplicate/overlapping ranges can arise from malformed producer XML. Reject, never corrupt.
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    edits.dedup_by(|a, b| a.0 == b.0);
    let result = patch(src, edits)?;
    Document::parse(&result).context("生成媒体时间轴无效")?;
    Ok(result)
}
