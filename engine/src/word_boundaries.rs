//! Word selection for the editor and the PDF text layer. Offsets at this
//! boundary are UTF-8 bytes; native tokenizers use UTF-16 code units.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Select a whole word under the hit glyph, without splitting its Unicode
/// scalar. Empty input and a cursor at the end are both valid.
pub fn word_range(text: &str, at: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let at = text.floor_char_boundary(at.min(text.len() - 1));
    // Dictionary scripts do not normally use spaces between words. Don't
    // build a full-document UTF-16 copy for a click in a long text field.
    if let Some(
        '\u{0e00}'..='\u{0eff}'
        | '\u{1780}'..='\u{17ff}'
        | '\u{3040}'..='\u{30ff}'
        | '\u{3400}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{323af}',
    ) = text[at..].chars().next()
        && let Some(range) = dictionary(text, at)
    {
        return range;
    }
    text.split_word_bound_indices()
        .find_map(|(i, s)| (at < i + s.len()).then_some(i..i + s.len()))
        .unwrap_or(text.len()..text.len())
}

fn dictionary(text: &str, at: usize) -> Option<Range<usize>> {
    let left = text.ceil_char_boundary(at.saturating_sub(1024));
    let right = text.floor_char_boundary((at + 1024).min(text.len()));
    let piece = &text[left..right];
    let encoded: Vec<_> = piece.encode_utf16().collect();
    let offset = piece[..at - left].encode_utf16().count() as i32;
    let (start, end) = native(&encoded, offset)?;
    if start < 0 || start > offset || end <= offset || end > encoded.len() as i32 {
        return None;
    }
    let mut utf16 = 0;
    let mut from = None;
    for (i, c) in piece.char_indices() {
        if utf16 == start {
            from = Some(i + left);
        }
        utf16 += c.len_utf16() as i32;
        if utf16 == end {
            return Some(from?..left + i + c.len_utf8());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn native(text: &[u16], at: i32) -> Option<(i32, i32)> {
    unsafe extern "C" {
        fn qb_word_range(text: *const u16, len: i32, at: i32, bounds: *mut i32) -> bool;
    }
    let mut bounds = [0, 0];
    // SAFETY: the CoreFoundation bridge reads the live slice, only writes
    // the two result indices, and does not keep either pointer.
    unsafe { qb_word_range(text.as_ptr(), text.len() as i32, at, bounds.as_mut_ptr()) }
        .then_some((bounds[0], bounds[1]))
}

#[cfg(test)]
#[test]
fn word_range_maps_native_utf16_back_to_utf8_without_splitting_glyphs() {
    let s = "🍃 绩效考核，Hello 12.50 元";
    assert_eq!(word_range("", 0), 0..0);
    assert_eq!(&s[word_range(s, 2)], "🍃");
    assert_eq!(&s[word_range(s, s.find("ll").unwrap())], "Hello");
    assert_eq!(&s[word_range(s, s.len())], "元");
    let start = s.find('考').unwrap();
    let picked = &s[word_range(s, start + 1)];
    assert!(picked.contains('考') && "绩效考核".contains(picked));
    #[cfg(target_os = "macos")]
    assert!(picked.contains("考核"), "{picked}");
    assert_eq!(&s[word_range(s, s.find('.').unwrap())], "12.50");
}

#[cfg(windows)]
fn native(text: &[u16], at: i32) -> Option<(i32, i32)> {
    use libloading::os::windows::Library;
    use std::{
        ffi::{c_char, c_void},
        sync::OnceLock,
    };
    use windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32;

    // Windows ships a combined ICU runtime on newer systems. Fall back to
    // Rust Unicode boundaries when the runtime or symbol isn't available.
    type Iter = *mut c_void;
    type Open = unsafe extern "C" fn(i32, *const c_char, *const u16, i32, *mut i32) -> Iter;
    type Position = unsafe extern "C" fn(Iter, i32) -> i32;
    type Close = unsafe extern "C" fn(Iter);
    struct Icu {
        _library: Library,
        open: Open,
        preceding: Position,
        following: Position,
        close: Close,
    }
    static ICU: OnceLock<Option<Icu>> = OnceLock::new();
    // SAFETY: restrict loading to the system DLL and retain it for the
    // lifetime of the functions. Signatures follow ICU's C ubrk.h.
    let icu = ICU
        .get_or_init(|| unsafe {
            let dll = Library::load_with_flags("icu.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            Some(Icu {
                open: *dll.get(b"ubrk_open\0").ok()?,
                preceding: *dll.get(b"ubrk_preceding\0").ok()?,
                following: *dll.get(b"ubrk_following\0").ok()?,
                close: *dll.get(b"ubrk_close\0").ok()?,
                _library: dll,
            })
        })
        .as_ref()?;
    // SAFETY: a new iterator borrows this bounded UTF-16 slice for this
    // call alone. Close it on success and on an ICU error.
    unsafe {
        const UBRK_WORD: i32 = 1;
        let mut status = 0;
        let iter = (icu.open)(
            UBRK_WORD,
            c"zh".as_ptr(),
            text.as_ptr(),
            text.len() as i32,
            &mut status,
        );
        if iter.is_null() {
            return None;
        }
        let result = (status <= 0).then(|| {
            let end = (icu.following)(iter, at);
            let start = if end > at {
                (icu.preceding)(iter, end)
            } else {
                -1
            };
            (start, end)
        });
        (icu.close)(iter);
        result
    }
}
