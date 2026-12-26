//! A Quartz font subset may omit punctuation from ToUnicode. Treat a
//! missing mapping as an opaque barrier, never as a printable byte. When a
//! neighbouring fragment changes, emit separate TJ programs in the original
//! order, retaining the unknown glyphs and every numeric positioning operand.
use super::*;

pub(super) fn split(parts: &[Object], font: &Font) -> Option<Vec<Operation>> {
    if font.stride() != 1 || parts.len() > 65536 {
        return None;
    }
    let mut groups = Vec::new();
    let mut current = Vec::new();
    let mut previous = None;
    let mut budget = 65536usize;
    let mut mapped = [None; 256];
    for part in parts {
        let Ok(bytes) = part.as_str() else {
            number(part)?;
            current.push(part.clone());
            continue;
        };
        budget = budget.checked_sub(bytes.len())?;
        let mut start = 0;
        for (i, &byte) in bytes.iter().enumerate() {
            let entry = &mut mapped[byte as usize];
            if entry.is_none() {
                *entry = Some(font.single_byte_mapped(byte)?);
            }
            if previous.is_some() && *entry != previous {
                if i > start {
                    current.push(hex(bytes[start..i].to_vec()));
                }
                if groups.len() >= 1023 {
                    return None;
                }
                groups.push(Operation::new(
                    "TJ",
                    vec![Object::Array(std::mem::take(&mut current))],
                ));
                start = i;
            }
            previous = *entry;
        }
        current.push(hex(bytes[start..].to_vec()));
    }
    if groups.is_empty() {
        return None;
    }
    groups.push(Operation::new("TJ", vec![Object::Array(current)]));
    Some(groups)
}

/// Widths are stored independently of ToUnicode, so an unreadable glyph
/// need not invalidate the cursor for the remainder of the text object.
pub(super) fn advance(parts: &[Object], font: &Font, s: &State) -> Option<f64> {
    if s.size <= 0. || s.scale <= 0. {
        return None;
    }
    let mut units = 0.;
    for part in parts {
        if let Ok(bytes) = part.as_str() {
            if !bytes.len().is_multiple_of(font.stride()) {
                return None;
            }
            units += font.measure(bytes, 1000. * s.spacing / s.size, 1000. * s.word / s.size)?;
        } else {
            units -= number(part)?;
        }
    }
    units.is_finite().then_some(units)
}
