//! Property-based hostile-input tests (audit input I-18 "no fuzz targets"). `cargo-fuzz` needs a nightly toolchain, which this box and CI
//! do not have, so the highest-value parsers from the fuzzing plan are driven by `proptest` instead: arbitrary and structure-aware bytes /
//! strings in, and the property is "never panics, never hangs, output stays inside its documented bound".
//!
//! Run longer with `PROPTEST_CASES=20000 cargo test -p cl-sync --lib fuzz_props`. A failing input is shrunk and saved by proptest in
//! `proptest-regressions/` next to this file; commit it.
use std::io::{Cursor, Write};

use proptest::prelude::*;
use serde_json::{json, Map, Value};

use crate::preview::{preview, FileKind, Preview, PREVIEW_CHARS};

fn cases() -> ProptestConfig {
    let n = std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(48);
    ProptestConfig { cases: n, max_shrink_iters: 200, failure_persistence: None, ..ProptestConfig::default() }
}

// ---- preview: xlsx / docx -------------------------------------------------------------------------------------------------------------

fn zip_of(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        for (n, c) in files {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(c).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

/// XML-ish text: real tags mixed with arbitrary characters, entities and non-ASCII.
fn xmlish() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            Just("<row>".to_owned()), Just("</row>".to_owned()), Just("<c r=\"A1\" t=\"s\">".to_owned()), Just("<c r=\"ZZZZ9\">".to_owned()),
            Just("</c>".to_owned()), Just("<v>".to_owned()), Just("</v>".to_owned()), Just("<t>".to_owned()), Just("</t>".to_owned()),
            Just("<si>".to_owned()), Just("</si>".to_owned()), Just("<p>".to_owned()), Just("</p>".to_owned()), Just("<sheet name=\"s\" r:id=\"rId1\"/>".to_owned()),
            Just("&amp;".to_owned()), Just("&#x20AC;".to_owned()), Just("&bogus;".to_owned()), Just("<![CDATA[x]]>".to_owned()), "[0-9]{1,9}", "\\PC{0,12}",
        ],
        0..200,
    )
    .prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn prop_preview_xlsx_never_panics_and_stays_bounded(shared in xmlish(), sheet in xmlish(), workbook in xmlish(), repeat in 1usize..40) {
        let book = if workbook.contains("<sheet") { workbook } else { format!("{workbook}<workbook xmlns:r=\"r\"><sheets><sheet name=\"S\" r:id=\"rId1\"/></sheets></workbook>") };
        let bytes = zip_of(&[
            ("xl/workbook.xml", book.into_bytes()),
            ("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec()),
            ("xl/sharedStrings.xml", shared.into_bytes()),
            ("xl/worksheets/sheet1.xml", sheet.repeat(repeat).into_bytes()),
        ]);
        if let Preview::Table(t) = preview(&FileKind::Excel, &bytes, 0, true) {
            prop_assert!(t.rows.len() <= crate::preview::MAX_TABLE_ROWS);
            prop_assert!(t.rows.iter().all(|r| r.len() <= crate::preview::MAX_TABLE_COLS && r.iter().all(|c| c.chars().count() <= PREVIEW_CHARS)));
            prop_assert!(t.sheet_names.len() <= 256);
        }
    }

    #[test]
    fn prop_preview_docx_never_panics_and_stays_bounded(doc in xmlish(), repeat in 1usize..60) {
        let bytes = zip_of(&[("word/document.xml", doc.repeat(repeat).into_bytes())]);
        if let Preview::Text { text, .. } = preview(&FileKind::Word, &bytes, 0, true) {
            prop_assert!(text.chars().count() <= PREVIEW_CHARS + crate::preview::PREVIEW_LINES);
        }
    }

    /// Arbitrary bytes, and arbitrary bytes behind a valid zip signature, as an Office file.
    #[test]
    fn prop_preview_office_garbage_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..2048), zip_head in any::<bool>()) {
        let mut b = if zip_head { b"PK\x03\x04".to_vec() } else { vec![] };
        b.extend(bytes);
        let _ = preview(&FileKind::Excel, &b, 3, true);
        let _ = preview(&FileKind::Word, &b, 0, true);
    }
}

// ---- MP4 box walker ---------------------------------------------------------------------------------------------------------------------

fn atom_bytes() -> impl Strategy<Value = Vec<u8>> {
    let ty = prop_oneof![
        Just(*b"moov"), Just(*b"udta"), Just(*b"meta"), Just(*b"keys"), Just(*b"ilst"), Just(*b"trak"), Just(*b"free"), Just(*b"loci"),
        Just([0xA9, b'x', b'y', b'z']), any::<[u8; 4]>(),
    ];
    let size = prop_oneof![Just(0u32), Just(1u32), Just(8u32), Just(16u32), Just(u32::MAX), Just(u32::MAX - 7), any::<u32>()];
    (size, ty, proptest::option::of(prop_oneof![Just(u64::MAX), Just(u64::MAX - 7), Just(15u64), any::<u64>()]), proptest::collection::vec(any::<u8>(), 0..40)).prop_map(|(s, t, big, body)| {
        let mut v = s.to_be_bytes().to_vec();
        v.extend_from_slice(&t);
        if s == 1 { v.extend_from_slice(&big.unwrap_or(0).to_be_bytes()); }
        v.extend(body);
        v
    })
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn prop_mp4_walker_terminates_on_hostile_boxes(atoms in proptest::collection::vec(atom_bytes(), 0..12), nest in 0usize..4) {
        let mut f: Vec<u8> = atoms.concat();
        for _ in 0..nest {
            let mut w = ((f.len() + 8) as u32).to_be_bytes().to_vec();
            w.extend_from_slice(b"moov");
            w.extend(f);
            f = w;
        }
        let mut mem = f.clone();
        let _ = crate::photo_prep::strip_mp4_location(&mut mem);
        prop_assert_eq!(mem.len(), f.len(), "stripping never changes the size");

        // The file path (big-size arithmetic) must also finish: run it on a thread with a deadline.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v.mp4");
        std::fs::write(&p, &f).unwrap();
        let path = p.to_str().unwrap().to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(crate::photo_prep::prepare_photo(&path, "video/mp4").is_ok()); });
        prop_assert!(rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok(), "prepare_photo(video/mp4) did not return");
        prop_assert_eq!(std::fs::metadata(&p).unwrap().len() as usize, f.len());
    }

    #[test]
    fn prop_image_strippers_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..1024), head in 0u8..4) {
        let mut b = match head { 0 => vec![0xFF, 0xD8], 1 => b"\x89PNG\r\n\x1a\n".to_vec(), 2 => b"RIFF\0\0\0\0WEBPVP8X".to_vec(), _ => vec![] };
        b.extend(bytes);
        let _ = crate::photo_prep::prepare_photo_bytes(&b);
    }
}

// ---- friend activity / profile tab readers (untrusted JSON from other users) ----------------------------------------------------------

const KEYS: &[&str] = &[
    "achievement_id", "achievements", "activity", "album", "app_id", "art", "artist", "art_ref", "avatar", "cover", "cover_id", "description", "duration_ms", "ends_at",
    "game", "game_count", "games", "icon", "id", "kind", "level", "media_id", "member_since", "minutes", "minutes_total", "month", "name", "now_playing", "persona_name",
    "recent", "source", "started_at", "steam", "steam_id", "title", "top_games", "total", "total_minutes", "track", "unlocked", "unlocked_on", "xp", "private", "stats_hidden",
];

fn leaf() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null), any::<bool>().prop_map(Value::Bool), any::<i64>().prop_map(|n| json!(n)), any::<f64>().prop_map(|f| json!(f)),
        "\\PC{0,24}".prop_map(Value::String),
        // The shapes the readers match on, with multi-byte characters at every offset.
        ("[0-9a-f]{0,30}", 0usize..8).prop_map(|(s, at)| { let mut c: Vec<char> = s.chars().collect(); c.insert(at.min(c.len()), '\u{20ac}'); Value::String(format!("spotify:i:ab67616d0000{}", c.into_iter().collect::<String>())) }),
        ("[0-9]{0,4}", "[-0-9\u{20ac}]{0,6}").prop_map(|(y, r)| Value::String(format!("{y}-{r}"))),
        Just(json!("2024-0\u{20ac}-1")), Just(json!("202\u{20ac}-01")), Just(json!("2024-01-\u{20ac}\u{20ac}")),
    ]
}

fn json_doc() -> impl Strategy<Value = Value> {
    leaf().prop_recursive(3, 40, 6, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..5).prop_map(Value::Array),
            proptest::collection::vec((proptest::sample::select(KEYS), inner), 0..8).prop_map(|kv| Value::Object(kv.into_iter().map(|(k, v)| (k.to_owned(), v)).collect::<Map<_, _>>())),
        ]
    })
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn prop_profile_and_activity_readers_never_panic(doc in json_doc(), s in "\\PC{0,80}") {
        use crate::{friend_activity as fa, profile_tabs as pt};
        let _ = pt::read_steam_card(&doc);
        let _ = pt::read_steam_activity(&doc);
        let _ = pt::read_spotify_items(Some(&doc));
        let _ = pt::read_most_played(&doc);
        let _ = pt::read_unlocked(&doc);
        for kind in ["listening", "watching"] { let _ = fa::read_listening(&doc, 0, kind); }
        let _ = (fa::is_listen_art_ref(&s), fa::is_uuid(&s), pt::is_art_ref(&s));
    }

    #[test]
    fn prop_every_string_predicate_survives_any_string(s in "\\PC{0,200}", prefix in prop_oneof![Just(""), Just("spotify:i:ab67616d0000"), Just("steam:570:"), Just("mb:rg:")]) {
        let t = format!("{prefix}{s}");
        let _ = (crate::friend_activity::is_listen_art_ref(&t), crate::profile_tabs::is_art_ref(&t));
    }
}

// ---- message formatting pipeline --------------------------------------------------------------------------------------------------------

fn md_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            "[<>@:*_~`\\[\\]()#!|>\\\\-]{1,4}", "\\n{1,3}", " {1,5}", "[a-z0-9]{1,8}", "\\PC{1,6}", Just("https://example.com/a?b=c".to_owned()), Just("<@u:abc:Name>".to_owned()),
            Just("<:wave:123>".to_owned()), Just("```".to_owned()), Just("[x](https://e.com)".to_owned()), Just("\u{202e}".to_owned()), Just("1. ".to_owned()), Just("- ".to_owned()),
        ],
        0..120,
    )
    .prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn prop_format_pipeline_never_panics(t in md_text(), any_text in "\\PC{0,400}") {
        for s in [&t, &any_text] {
            let _ = crate::format::markdown::parse_message(s);
            let _ = crate::format::markdown::parse_with_spans(s);
            let _ = crate::format::render::render(s, false);
            let _ = crate::format::plain::strip_formatting(s);
            let _ = crate::format::plain::to_plain_text(s);
            let _ = crate::format::plain::shared_links_of(s);
            let _ = crate::text::segments(s, Some("abc"));
            let _ = crate::text::mentions_to_display(s);
            let _ = crate::text::preview_plain(s);
            let _ = crate::emoji::convert_all(s, 0);
        }
    }

    /// Every sanitiser strips the same invisible set (audit I-14): a character one strips, all strip.
    #[test]
    fn prop_sanitisers_agree_on_invisible_characters(s in "\\PC{0,60}\u{200b}?[\u{202a}-\u{202e}\u{2060}-\u{2064}\u{3164}\u{e0020}-\u{e0030}]{0,3}\\PC{0,20}") {
        let all = crate::invisible::strip_all(&s);
        prop_assert!(!crate::invisible::has_invisible(&all));
        let name = crate::media::sanitize_filename(&s);
        prop_assert!(!crate::invisible::has_invisible(&name));
        prop_assert!(!crate::invisible::strip_labels(&crate::text::strip_bidi(&s)).chars().any(|c| crate::invisible::is_invisible(c, true)));
        prop_assert!(crate::profile_content::valid_title(&s).is_none_or(|t| !crate::invisible::has_invisible(&t)));
    }
}
