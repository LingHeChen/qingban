//! Content streams may be shared by several pages (including an indirect
//! /Contents array). Only replace slots of this page, never a stream in place.
use anyhow::{Context, Result, ensure};
use lopdf::{
    Document, Object, ObjectId, Stream,
    content::{Content, Operation},
};
use std::ops::Range;

pub(in crate::pdf_edit) fn contents(doc: &Document, page: ObjectId) -> Result<Vec<ObjectId>> {
    let page = doc.get_dictionary(page)?;
    let Ok(object) = page.get(b"Contents") else {
        return Ok(Vec::new());
    };
    let (id, object) = doc.dereference(object)?;
    match object {
        Object::Stream(_) => Ok(vec![id.context("页面内容流缺少引用")?]),
        Object::Array(ids) => {
            ensure!(ids.len() <= 4096, "本页内容流过多，暂不支持修改正文");
            Ok(ids
                .iter()
                .map(Object::as_reference)
                .collect::<lopdf::Result<_>>()?)
        }
        Object::Null => Ok(Vec::new()),
        _ => anyhow::bail!("无法读取页面内容流"),
    }
}

pub(super) struct Patch {
    pub slot: usize,
    pub operation: usize,
    pub replacement: Vec<Operation>,
}

struct Edit<'a> {
    slot: usize,
    range: Range<usize>,
    replacements: &'a [Operation],
}

pub(super) fn rewrite_text(doc: &mut Document, page: ObjectId, patches: Vec<Patch>) -> Result<()> {
    let edits = patches
        .iter()
        .map(|patch| Edit {
            slot: patch.slot,
            range: patch.operation..patch.operation.saturating_add(1),
            replacements: &patch.replacement,
        })
        .collect();
    apply(doc, page, edits)
}

pub(in crate::pdf_edit) fn rewrite(
    doc: &mut Document,
    page: ObjectId,
    slot: usize,
    range: Range<usize>,
    replacements: &[Operation],
) -> Result<()> {
    apply(
        doc,
        page,
        vec![Edit {
            slot,
            range,
            replacements,
        }],
    )
}

// Validate every affected stream before attaching any of them. Two occurrences
// of the same stream ID may need different edits, so group by slot, not ID.
fn apply(doc: &mut Document, page: ObjectId, mut edits: Vec<Edit<'_>>) -> Result<()> {
    if edits.is_empty() {
        return Ok(());
    }
    edits.sort_unstable_by_key(|e| (e.slot, e.range.start));
    let mut ids = contents(doc, page)?;
    let mut pending = Vec::new();
    let mut budget = super::MAX_BYTES;
    for group in edits.chunk_by(|a, b| a.slot == b.slot) {
        let slot = group[0].slot;
        let id = *ids.get(slot).context("原对象所在的内容流已变化")?;
        let src = doc.get_object(id)?.as_stream()?;
        pending.push((slot, rebuild(src, group, &mut budget)?));
    }
    for (slot, replacement) in pending {
        ids[slot] = doc.add_object(replacement);
    }
    let value = if ids.len() == 1 {
        Object::Reference(ids[0])
    } else {
        Object::Array(ids.into_iter().map(Object::Reference).collect())
    };
    doc.get_dictionary_mut(page)?.set("Contents", value);
    Ok(())
}

// One pass locates all byte ranges. Assemble the result in order, without
// repeated Vec::splice calls or scanning from the beginning for each hit.
fn rebuild(src: &Stream, edits: &[Edit<'_>], budget: &mut usize) -> Result<Stream> {
    let raw = src.get_plain_content_with_limit(super::MAX_BYTES)?;
    let ops = Content::decode_strict(&raw)?.operations;
    let mut end = 0;
    for e in edits {
        ensure!(
            !e.range.is_empty() && e.range.start >= end && e.range.end <= ops.len(),
            "原对象位置已变化或修改范围重叠"
        );
        end = e.range.end;
    }
    let ranges = spans(&raw, &ops, edits).context("原对象与内容流无法可靠对应")?;
    let mut output = Vec::with_capacity(raw.len());
    let mut expected = Vec::with_capacity(ops.len());
    let (mut pos, mut op) = (0, 0);
    for (edit, bounds) in edits.iter().zip(ranges) {
        output.extend_from_slice(&raw[pos..bounds.start]);
        // Keep delimiter-free source tokens separated without accumulating
        // more whitespace on every edit of the same object.
        if output.last().is_none_or(|&b| !space(b)) {
            output.push(b' ');
        }
        output.extend(
            Content {
                operations: edit.replacements,
            }
            .encode()?,
        );
        if raw.get(bounds.end).is_none_or(|&b| !space(b)) {
            output.push(b' ');
        }
        ensure!(
            output.len() <= *budget,
            "替换后的页面内容过大，请缩小替换范围"
        );
        expected.extend(&ops[op..edit.range.start]);
        expected.extend(edit.replacements);
        (pos, op) = (bounds.end, edit.range.end);
    }
    output.extend_from_slice(&raw[pos..]);
    expected.extend(&ops[op..]);
    *budget = budget
        .checked_sub(output.len())
        .context("替换后的页面内容过大，请缩小替换范围")?;
    let result = Content::decode_strict(&output)?.operations;
    ensure!(
        expected.len() == result.len()
            && expected
                .into_iter()
                .zip(&result)
                .all(|(old, new)| old.operator == new.operator && old.operands == new.operands),
        "无法保持本页其他内容，已取消修改"
    );
    let mut dict = src.dict.clone();
    for k in [b"Filter".as_slice(), b"DecodeParms", b"DL"] {
        dict.remove(k);
    }
    let mut stream = Stream::new(dict, output);
    stream.compress()?;
    Ok(stream)
}

fn space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delim(b: u8) -> bool {
    space(b) || b"()<>[]{}/%".contains(&b)
}

// lopdf exposes the decoded operands but no byte offsets. Walk top-level
// PDF tokens without taking operator-looking bytes in strings or comments
// for real operators. Always cross-check against the strict parser.
fn spans(data: &[u8], ops: &[Operation], edits: &[Edit<'_>]) -> Option<Vec<Range<usize>>> {
    let mut result = Vec::with_capacity(edits.len());
    let mut begin = None;
    let (mut i, mut depth, mut op) = (0usize, 0usize, 0usize);
    let mut start = None;
    while let Some(&b) = data.get(i) {
        let pos = i;
        i += 1;
        if space(b) {
            continue;
        }
        if b == b'%' {
            while data.get(i).is_some_and(|c| !matches!(c, b'\n' | b'\r')) {
                i += 1
            }
            continue;
        }
        start.get_or_insert(pos);
        match b {
            b'(' => {
                let mut parens = 1;
                while parens != 0 {
                    match *data.get(i)? {
                        b'\\' => i += 1,
                        b'(' => parens += 1,
                        b')' => parens -= 1,
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'<' if data.get(i) == Some(&b'<') => {
                depth += 1;
                i += 1;
            }
            b'<' => i += data[i..].iter().position(|x| *x == b'>')? + 1,
            b'>' if data.get(i) == Some(&b'>') => {
                depth = depth.checked_sub(1)?;
                i += 1;
            }
            b'[' => depth += 1,
            b']' => depth = depth.checked_sub(1)?,
            _ => {
                while data.get(i).is_some_and(|c| !delim(*c)) {
                    i += 1
                }
                if depth != 0 || b == b'/' || !matches!(b,b'A'..=b'Z'|b'a'..=b'z'|b'\''|b'"') {
                    continue;
                }
                let word = &data[pos..i];
                if matches!(word, b"true" | b"false" | b"null") {
                    continue;
                }
                if word != ops.get(op)?.operator.as_bytes() || word == b"BI" {
                    return None;
                }
                let target = &edits.get(result.len())?.range;
                if op == target.start {
                    begin = start;
                }
                if op + 1 == target.end {
                    result.push(begin.take()?..i);
                    if result.len() == edits.len() {
                        return Some(result);
                    }
                }
                op += 1;
                start = None;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn batch_patches_unsorted_runs_and_keeps_unpatched_shared_slots() -> Result<()> {
        let mut doc = Document::new();
        let source = b"BT(a)Tj % (do not touch) Tj\n[(b) -30 (c)]TJ(d)Tj ET";
        let shared = doc.add_object(Stream::new(dictionary! {}, source.to_vec()));
        let list = doc.add_object(Object::Array(vec![
            shared.into(),
            shared.into(),
            shared.into(),
        ]));
        let p = doc.add_object(dictionary! {"Contents"=>list});
        let patch = |slot, operation, text| Patch {
            slot,
            operation,
            replacement: vec![Operation::new("Tj", vec![Object::string_literal(text)])],
        };
        let bad = vec![patch(0, 1, "X"), patch(1, 3, "Y"), patch(1, 3, "Z")];
        assert!(rewrite_text(&mut doc, p, bad).is_err());
        assert_eq!(contents(&doc, p)?, [shared; 3]);
        rewrite_text(
            &mut doc,
            p,
            vec![patch(2, 2, "Z"), patch(0, 3, "Y"), patch(0, 1, "X")],
        )?;
        let ids = contents(&doc, p)?;
        assert_eq!(ids[1], shared);
        let read = |id| doc.get_object(id)?.as_stream()?.get_plain_content();
        assert_eq!(read(ids[1])?, source);
        let first = String::from_utf8(read(ids[0])?)?;
        assert!(
            first.contains("(X) Tj")
                && first.contains("(Y) Tj")
                && first.contains("% (do not touch) Tj")
        );
        let last = String::from_utf8(read(ids[2])?)?;
        assert!(last.contains("(Z) Tj") && last.contains("(d)Tj"));
        Ok(())
    }
}
