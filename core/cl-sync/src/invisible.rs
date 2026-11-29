//! The ONE set of characters the core treats as invisible / reordering (audit L-21 / I-14: five different sets had drifted apart).
//!
//! Bidi overrides and isolates, zero-width and word-joiner characters, soft hyphen, the Arabic letter mark, the Hangul / Khmer /
//! Mongolian fillers, the invisible operators, interlinear annotation marks, the tag block, BOM and the C0 / C1 controls. Anything that
//! can hide an extension, reorder a line or draw nothing in a name belongs here, so every sanitiser (filenames, group titles,
//! notification text, mention labels) shares it and a character stripped in one place is stripped in all of them.
//!
//! Zero-width joiner / non-joiner (U+200C / U+200D) glue emoji sequences, so a LABEL keeps them ([`strip_labels`]); a filename or a
//! group title does not ([`strip_all`]): nothing legitimate needs them there.

/// Is `c` invisible / reordering / a control? `keep_joiners` leaves ZWNJ and ZWJ alone (emoji sequences in free text).
pub fn is_invisible(c: char, keep_joiners: bool) -> bool {
    let u = c as u32;
    if keep_joiners && (u == 0x200C || u == 0x200D) {
        return false;
    }
    c.is_control() // C0, DEL, C1 (and U+2028/2029 are handled below: they are not `Cc`)
        || u == 0x00AD
        || u == 0x034F
        || u == 0x061C
        || u == 0x115F
        || u == 0x1160
        || (0x17B4..=0x17B5).contains(&u)
        || (0x180B..=0x180E).contains(&u)
        || (0x200B..=0x200F).contains(&u)
        || (0x2028..=0x202E).contains(&u)
        || (0x2060..=0x206F).contains(&u)
        || u == 0x3164
        || u == 0xFEFF
        || u == 0xFFA0
        || (0xFFF9..=0xFFFB).contains(&u)
        || (0xE0000..=0xE007F).contains(&u)
}

/// `s` without any invisible character (joiners included).
pub fn strip_all(s: &str) -> String {
    s.chars().filter(|c| !is_invisible(*c, false)).collect()
}

/// `s` without invisible characters, keeping ZWJ / ZWNJ (a mention label may be an emoji sequence).
pub fn strip_labels(s: &str) -> String {
    s.chars().filter(|c| !is_invisible(*c, true)).collect()
}

/// Does `s` contain anything [`strip_all`] would remove?
pub fn has_invisible(s: &str) -> bool {
    s.chars().any(|c| is_invisible(c, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDDEN: &[char] = &['\u{0}', '\u{1f}', '\u{7f}', '\u{9f}', '\u{ad}', '\u{34f}', '\u{61c}', '\u{115f}', '\u{1160}', '\u{17b4}', '\u{180b}', '\u{180e}',
        '\u{200b}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202e}', '\u{2060}', '\u{2064}', '\u{2066}', '\u{2069}', '\u{206f}',
        '\u{3164}', '\u{feff}', '\u{ffa0}', '\u{fff9}', '\u{e0001}', '\u{e007f}'];

    #[test]
    fn every_listed_character_is_stripped_and_text_survives() {
        for c in HIDDEN {
            assert_eq!(strip_all(&format!("a{c}b")), "ab", "U+{:04X}", *c as u32);
            assert_eq!(strip_labels(&format!("a{c}b")), "ab", "U+{:04X} (labels)", *c as u32);
            assert!(has_invisible(&c.to_string()));
        }
        assert_eq!(strip_all("héllo wörld 日本語 👍"), "héllo wörld 日本語 👍");
        assert!(!has_invisible("plain text"));
    }

    #[test]
    fn joiners_are_kept_only_for_labels() {
        let family = "👨\u{200d}👩\u{200d}👧";
        assert_eq!(strip_labels(family), family);
        assert_eq!(strip_all(family), "👨👩👧");
    }

    /// The old narrow sets (text.rs, LinkGuard) missed these: U+3164, the tag block, U+2063 (invisible separator), U+180E.
    #[test]
    fn characters_the_narrow_sets_missed_are_covered() {
        for u in [0x3164u32, 0xE0041, 0x2063, 0x180E, 0x2062, 0x115F] {
            assert!(is_invisible(char::from_u32(u).unwrap(), true), "U+{u:04X}");
        }
    }
}
