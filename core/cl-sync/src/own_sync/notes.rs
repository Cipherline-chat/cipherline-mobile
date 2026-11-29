//! `profile_notes` (magic `CLNOT1`) — private notes on people ("met at the LAN party"); only YOU
//! ever see them (desktop `utils/profileNotes.ts` + `services/profileNotesSync.ts`).
//!
//! Payload: `{"v":1,"writtenAt":ms,"state":{ "<user_id>": {"text":"…"|null,"at":ms} }}` where
//! `text: null` is a tombstone. Merge is per-person last-writer-wins by timestamp; on a tie a live
//! note beats a tombstone, then the larger text — never arrival order — so any two devices
//! converge however snapshots interleave (commutative, associative, idempotent).
//!
//! Native store: `own_notes`. A note is never sent anywhere in the clear and never appears in a
//! profile response.
use std::collections::BTreeMap;

use cl_store::own;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::saves::timestamp;
use super::slot::is_safe_sync_id;
use super::{Applied, Built, OwnSlot, SlotKind};
use crate::engine::Engine;
use crate::{Result, SyncError};

pub const SLOT: &str = "profile_notes";
pub const MAGIC: &str = "CLNOT1";
/// Longest note, in UTF-16 code units (JavaScript's `string.length`, which is what desktop caps).
pub const NOTE_MAX: usize = 256;
const MAX_ENTRIES: usize = 5000;

/// `text: None` is a tombstone (the note was deleted at `at`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRec {
    pub text: Option<String>,
    pub at: i64,
}

pub type NotesState = BTreeMap<String, NoteRec>;

/// JavaScript's `String.prototype.trim` set: WhiteSpace + LineTerminator.
fn is_js_space(c: char) -> bool {
    matches!(c, '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// The control characters desktop refuses inside a note (newlines and tabs are fine).
fn is_refused_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}')
}

/// Trim and validate one note's text (desktop `cleanNoteText`); `None` = cannot be saved.
pub fn clean_note_text(raw: &str) -> Option<String> {
    let t = raw.replace("\r\n", "\n");
    let t = t.trim_matches(is_js_space);
    (t.encode_utf16().count() <= NOTE_MAX && !t.chars().any(is_refused_control)).then(|| t.to_owned())
}

/// Coerce a decoded value into a well-formed state (desktop `sanitizeNotes`). A record that is
/// invalid is dropped, never repaired.
pub fn sanitize(raw: &Value) -> NotesState {
    let mut out = NotesState::new();
    let Some(o) = raw.as_object() else { return out };
    for (id, v) in o {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        let Some(rec) = v.as_object().filter(|_| is_safe_sync_id(id)) else { continue };
        let Some(at) = rec.get("at").and_then(timestamp) else { continue };
        match rec.get("text") {
            Some(Value::Null) => {
                out.insert(id.clone(), NoteRec { text: None, at });
            }
            Some(Value::String(t)) => {
                // An empty or oversized live note is not a record.
                if let Some(text) = clean_note_text(t).filter(|t| !t.is_empty()) {
                    out.insert(id.clone(), NoteRec { text: Some(text), at });
                }
            }
            _ => {}
        }
    }
    out
}

fn winner<'a>(a: &'a NoteRec, b: &'a NoteRec) -> &'a NoteRec {
    if a.at != b.at {
        return if a.at > b.at { a } else { b };
    }
    match (&a.text, &b.text) {
        (None, Some(_)) => b,
        (Some(_), None) | (None, None) => a,
        // JavaScript compares strings by UTF-16 code unit.
        (Some(x), Some(y)) => if x.encode_utf16().cmp(y.encode_utf16()) != std::cmp::Ordering::Less { a } else { b },
    }
}

pub fn merge_notes(a: &NotesState, b: &NotesState) -> NotesState {
    let mut out = a.clone();
    for (id, rec) in b {
        let w = match out.get(id) {
            Some(cur) => winner(cur, rec).clone(),
            None => rec.clone(),
        };
        out.insert(id.clone(), w);
    }
    out
}

/// The note to show for `user_id`, or "" (no note / deleted).
pub fn note_of(s: &NotesState, user_id: &str) -> String {
    s.get(user_id).and_then(|r| r.text.clone()).unwrap_or_default()
}

/// Set (or, with empty `text`, delete) a note. The new stamp is strictly after any existing record
/// for this person, so a local edit beats what this device already holds even if its clock is
/// behind. `Ok(None)` = nothing changed; `Err` = the text or id is invalid.
pub fn with_note(s: &NotesState, user_id: &str, text: &str, now: i64) -> std::result::Result<Option<NoteRec>, ()> {
    if !is_safe_sync_id(user_id) {
        return Err(());
    }
    let clean = clean_note_text(text).ok_or(())?;
    let prev = s.get(user_id);
    if prev.and_then(|p| p.text.as_deref()).unwrap_or("") == clean {
        return Ok(None);
    }
    if clean.is_empty() && prev.is_none() {
        return Ok(None);
    }
    let at = now.max(prev.map_or(0, |p| p.at) + 1);
    Ok(Some(NoteRec { text: (!clean.is_empty()).then_some(clean), at }))
}

pub fn parse_payload(json: &str) -> Result<NotesState> {
    let v: Value = serde_json::from_str(json).map_err(|_| SyncError::State("notes snapshot is not valid JSON".into()))?;
    // Desktop reads `o?.state` without a version check; anything else sanitizes to empty.
    Ok(sanitize(v.get("state").unwrap_or(&Value::Null)))
}

pub fn build_payload(state: &NotesState, now: i64) -> String {
    json!({ "v": 1, "writtenAt": now, "state": state }).to_string()
}

fn load(e: &Engine) -> Result<NotesState> {
    Ok(e.with_read(|s| own::notes_all(s.conn()))?.into_iter().map(|(id, text, at)| (id, NoteRec { text, at })).collect())
}

pub struct Notes;

impl SlotKind for Notes {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = NotesState;
    type Remote = NotesState;

    fn local(e: &Engine) -> Result<NotesState> {
        load(e)
    }
    fn is_empty(s: &NotesState) -> bool {
        s.is_empty()
    }
    fn merge(a: &NotesState, b: &NotesState) -> NotesState {
        merge_notes(a, b)
    }
    fn same(a: &NotesState, b: &NotesState) -> bool {
        a == b
    }
    fn decode(json: &str) -> Result<NotesState> {
        parse_payload(json)
    }

    fn apply(e: &Engine, remote: NotesState) -> Result<Applied<NotesState>> {
        let changed = {
            let mut store = e.store.lock().unwrap();
            store.tx(|c| {
                let local: NotesState = own::notes_all(c)?.into_iter().map(|(id, text, at)| (id, NoteRec { text, at })).collect();
                let merged = merge_notes(&local, &remote);
                if merged == local {
                    return Ok(false);
                }
                for (id, rec) in &merged {
                    if local.get(id) != Some(rec) {
                        own::note_put(c, id, rec.text.as_deref(), rec.at)?;
                    }
                }
                Ok(true)
            })?
        };
        Ok(Applied { changed, view_state: remote })
    }

    fn build(e: &Engine, now: i64) -> Result<Option<Built<NotesState>>> {
        let state = load(e)?;
        Ok(Some(Built { payload_json: build_payload(&state, now), state }))
    }
}

impl Engine {
    /// The private note on `user_id` ("" when none).
    pub fn note(&self, user_id: &str) -> String {
        load(self).map(|s| note_of(&s, user_id)).unwrap_or_default()
    }

    /// Save a private note on someone (an empty `text` deletes it). `false` when the text is
    /// invalid (more than 256 characters, or a control character).
    pub fn set_note(&self, user_id: &str, text: &str) -> Result<bool> {
        let now = cl_net::api::now_ms();
        let changed = self.with_store(|s| -> cl_store::Result<Option<bool>> {
            let cur: NotesState = own::notes_all(s.conn())?.into_iter().map(|(id, text, at)| (id, NoteRec { text, at })).collect();
            match with_note(&cur, user_id, text, now) {
                Err(()) => Ok(None),
                Ok(None) => Ok(Some(false)),
                Ok(Some(rec)) => {
                    own::note_put(s.conn(), user_id, rec.text.as_deref(), rec.at)?;
                    Ok(Some(true))
                }
            }
        })?;
        match changed {
            None => Ok(false),
            Some(did) => {
                if did {
                    self.own_sync_changed(OwnSlot::Notes);
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(text: Option<&str>, at: i64) -> NoteRec {
        NoteRec { text: text.map(Into::into), at }
    }
    fn st(items: &[(&str, Option<&str>, i64)]) -> NotesState {
        items.iter().map(|(id, t, at)| ((*id).to_string(), rec(*t, *at))).collect()
    }

    #[test]
    fn text_rules_match_desktop() {
        assert_eq!(clean_note_text("  hi\r\nthere \n").as_deref(), Some("hi\nthere"));
        assert_eq!(clean_note_text("   ").as_deref(), Some(""));
        assert_eq!(clean_note_text("\u{feff}\u{a0}x\u{2003}").as_deref(), Some("x"), "JS trim set");
        assert!(clean_note_text("a\u{0}b").is_none() && clean_note_text("a\u{7f}").is_none() && clean_note_text("a\u{b}b").is_none());
        assert!(clean_note_text("a\tb\nc").is_some(), "tabs and newlines are kept");
        // The cap counts UTF-16 units: 128 astral characters are 256 units, 129 are 258.
        assert!(clean_note_text(&"😀".repeat(128)).is_some());
        assert!(clean_note_text(&"😀".repeat(129)).is_none());
        assert!(clean_note_text(&"x".repeat(256)).is_some() && clean_note_text(&"x".repeat(257)).is_none());
    }

    #[test]
    fn last_writer_wins_with_deterministic_ties() {
        let a = st(&[("u", Some("old"), 1)]);
        let b = st(&[("u", Some("new"), 2)]);
        assert_eq!(merge_notes(&a, &b), merge_notes(&b, &a));
        assert_eq!(note_of(&merge_notes(&a, &b), "u"), "new");
        // Tie: live beats tombstone; two live notes → the larger text.
        let live = st(&[("u", Some("x"), 5)]);
        let tomb = st(&[("u", None, 5)]);
        assert_eq!(merge_notes(&live, &tomb), live);
        assert_eq!(merge_notes(&tomb, &live), live);
        let (p, q) = (st(&[("u", Some("apple"), 5)]), st(&[("u", Some("banana"), 5)]));
        assert_eq!(merge_notes(&p, &q), merge_notes(&q, &p));
        assert_eq!(note_of(&merge_notes(&p, &q), "u"), "banana");
    }

    #[test]
    fn a_delete_survives_a_sync_and_a_stale_device_cannot_resurrect() {
        let deleted = st(&[("u", None, 10)]);
        let stale = st(&[("u", Some("old note"), 3)]);
        assert_eq!(note_of(&merge_notes(&stale, &deleted), "u"), "");
        assert_eq!(note_of(&merge_notes(&deleted, &stale), "u"), "");
    }

    #[test]
    fn merge_is_associative_and_idempotent() {
        let (a, b, c) = (st(&[("u", Some("a"), 1), ("v", Some("v"), 9)]), st(&[("u", Some("b"), 2)]), st(&[("u", None, 2), ("w", Some("w"), 1)]));
        assert_eq!(merge_notes(&merge_notes(&a, &b), &c), merge_notes(&a, &merge_notes(&b, &c)));
        assert_eq!(merge_notes(&a, &a), a);
    }

    #[test]
    fn a_local_edit_beats_what_the_ledger_holds_even_on_a_slow_clock() {
        let s = st(&[("u", Some("ahead"), 1_000)]);
        let r = with_note(&s, "u", "mine", 10).unwrap().unwrap();
        assert_eq!(r, rec(Some("mine"), 1_001));
        assert!(with_note(&s, "u", "ahead", 10).unwrap().is_none(), "no change, no write");
        assert!(with_note(&NotesState::new(), "u", "", 10).unwrap().is_none(), "deleting nothing is a no-op");
        assert_eq!(with_note(&s, "u", "", 10).unwrap().unwrap(), rec(None, 1_001));
        assert!(with_note(&s, "u", &"x".repeat(300), 10).is_err());
        assert!(with_note(&s, "../x", "hi", 10).is_err());
    }

    #[test]
    fn hostile_payloads_are_dropped_record_by_record() {
        let raw = json!({
            "good": { "text": "hello", "at": 5 },
            "gone": { "text": null, "at": 6 },
            "../bad": { "text": "x", "at": 1 },
            "neg": { "text": "x", "at": -1 },
            "nan": { "text": "x", "at": "1" },
            "empty": { "text": "   ", "at": 1 },
            "long": { "text": "y".repeat(257), "at": 1 },
            "ctrl": { "text": "a\u{1}b", "at": 1 },
            "num": { "text": 7, "at": 1 },
            "notobj": 5,
            "missing": { "at": 1 }
        });
        let s = sanitize(&raw);
        assert_eq!(s.keys().cloned().collect::<Vec<_>>(), vec!["gone".to_string(), "good".to_string()]);
        assert_eq!(s["gone"], rec(None, 6));
        assert!(sanitize(&json!([1])).is_empty() && sanitize(&json!("x")).is_empty());
        // Entry cap.
        let many: serde_json::Map<String, Value> = (0..MAX_ENTRIES + 10).map(|i| (format!("u{i}"), json!({ "text": "t", "at": 1 }))).collect();
        assert_eq!(sanitize(&Value::Object(many)).len(), MAX_ENTRIES);
    }

    #[test]
    fn payload_matches_desktops_shape() {
        let desktop = r#"{"v":1,"writtenAt":1790000000000,"state":{"u-1":{"text":"met at the LAN party","at":1789999999999},"u-2":{"text":null,"at":1789999999000}}}"#;
        let s = parse_payload(desktop).unwrap();
        assert_eq!(note_of(&s, "u-1"), "met at the LAN party");
        assert_eq!(s["u-2"], rec(None, 1789999999000));
        assert_eq!(serde_json::from_str::<Value>(&build_payload(&s, 1790000000000)).unwrap(), serde_json::from_str::<Value>(desktop).unwrap());
        assert!(parse_payload("nope").is_err());
        assert!(parse_payload("{}").unwrap().is_empty());
    }
}
