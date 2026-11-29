//! Unsent composer drafts — desktop `utils/composerDrafts.ts` + `draftPreview.ts`.
//!
//! Text only, one per conversation (DM, group or channel id), on this device only: the table is
//! inside the encrypted database, never synced, never in a backup, never in a notification.
//! Empty / whitespace-only text REMOVES the draft; so does sending. Caps (desktop's numbers):
//! 20 000 characters per draft, 50 drafts, 200 000 characters in all, 60-day TTL, oldest evicted.
use cl_store::drafts as db;

use crate::engine::Engine;

pub const MAX_DRAFT_CHARS: usize = 20_000;
pub const MAX_DRAFTS: usize = 50;
pub const MAX_TOTAL_CHARS: usize = 200_000;
pub const DRAFT_TTL_MS: i64 = 60 * 24 * 60 * 60 * 1000;

/// A draft with nothing but whitespace is no draft.
pub fn is_blank(t: &str) -> bool {
    t.trim().is_empty()
}

/// Truncate to the per-draft cap (in `char`s, as desktop's `slice` counts UTF-16 units closely
/// enough for a cap that exists only to bound storage).
pub fn clamp(t: &str) -> String {
    t.chars().take(MAX_DRAFT_CHARS).collect()
}

/// Desktop `enforceCaps`: drop what is past the TTL, then keep the newest drafts while the
/// count and total-size caps hold. `entries` = (id, text length, at). Returns the ids to delete.
pub fn evictions(entries: &[(String, usize, i64)], now: i64) -> Vec<String> {
    let mut live: Vec<&(String, usize, i64)> = entries.iter().filter(|e| now - e.2 <= DRAFT_TTL_MS).collect();
    live.sort_by(|a, b| b.2.cmp(&a.2));
    let mut keep = 0usize;
    let mut total = 0usize;
    let mut kept: Vec<&str> = Vec::new();
    for e in live {
        if keep >= MAX_DRAFTS { break; }
        if total + e.1 > MAX_TOTAL_CHARS { continue; }
        keep += 1;
        total += e.1;
        kept.push(&e.0);
    }
    entries.iter().filter(|e| !kept.contains(&e.0.as_str())).map(|e| e.0.clone()).collect()
}

/// Desktop `draftPreviewText`: whitespace (newlines included) collapsed to single spaces.
pub fn preview_text(draft: &str) -> String {
    draft.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A conversation-list row's draft (None = show the normal last-message preview). The open
/// conversation never shows its own draft (desktop `listDraftFor`).
pub fn list_preview(draft: &str, is_open: bool) -> Option<String> {
    if is_open { return None; }
    let p = preview_text(draft);
    (!p.is_empty()).then_some(p)
}

impl Engine {
    /// The saved draft for a conversation, if any (and not past its TTL).
    pub fn draft_get(&self, conversation_id: &str) -> Option<String> {
        let now = cl_net::api::now_ms();
        self.with_read(|s| db::get(s.conn(), conversation_id)).ok().flatten()
            .filter(|(_, at)| now - at <= DRAFT_TTL_MS).map(|(t, _)| t)
    }

    /// Save (or, when blank, remove) a conversation's draft, then apply the caps.
    pub fn draft_set(&self, conversation_id: &str, text: &str) {
        let now = cl_net::api::now_ms();
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            if is_blank(text) { return db::remove(c, conversation_id); }
            db::put(c, conversation_id, &clamp(text), now)?;
            let entries: Vec<(String, usize, i64)> = db::all(c)?.into_iter().map(|(id, t, at)| (id, t.chars().count(), at)).collect();
            db::delete_ids(c, &evictions(&entries, now))
        });
    }

    /// Every live draft as (conversation id, one-line preview), newest first.
    pub fn draft_previews(&self) -> Vec<(String, String)> {
        let now = cl_net::api::now_ms();
        self.with_read(|s| db::all(s.conn())).unwrap_or_default().into_iter()
            .filter(|(_, _, at)| now - at <= DRAFT_TTL_MS)
            .filter_map(|(id, t, _)| list_preview(&t, false).map(|p| (id, p)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn blank_is_no_draft() {
        assert!(is_blank("  \n\t "));
        assert!(!is_blank(" a "));
    }

    #[test]
    fn clamps_to_20k() {
        assert_eq!(clamp(&"x".repeat(25_000)).chars().count(), MAX_DRAFT_CHARS);
        assert_eq!(clamp("hi"), "hi");
    }

    #[test]
    fn ttl_evicts_old() {
        let now = 100 * DAY;
        let e = vec![("old".to_string(), 5, now - 61 * DAY), ("new".to_string(), 5, now - DAY)];
        assert_eq!(evictions(&e, now), vec!["old".to_string()]);
    }

    #[test]
    fn count_cap_keeps_newest_50() {
        let now = 100 * DAY;
        let e: Vec<_> = (0..55).map(|i| (format!("c{i}"), 1usize, now - i as i64 * 1000)).collect();
        let ev = evictions(&e, now);
        assert_eq!(ev.len(), 5);
        assert!(ev.contains(&"c54".to_string()) && !ev.contains(&"c0".to_string()));
    }

    #[test]
    fn size_cap_skips_what_does_not_fit() {
        let now = 100 * DAY;
        let e = vec![("a".to_string(), 150_000, now), ("b".to_string(), 100_000, now - 1), ("c".to_string(), 40_000, now - 2)];
        // a fits; b would pass 200k so is skipped; c still fits.
        assert_eq!(evictions(&e, now), vec!["b".to_string()]);
    }

    #[test]
    fn preview_collapses_whitespace() {
        assert_eq!(preview_text("  hello\n\n  world\t!  "), "hello world !");
        assert_eq!(preview_text(" \n "), "");
    }

    #[test]
    fn open_chat_shows_no_draft() {
        assert_eq!(list_preview("hi there", true), None);
        assert_eq!(list_preview("hi\nthere", false), Some("hi there".into()));
        assert_eq!(list_preview("   ", false), None);
    }
}
