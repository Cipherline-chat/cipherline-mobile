//! Settings → Storage → "Conversation storage" (desktop `StorageSettings` section D / E and
//! `PurgeControls`): what each chat takes on this device, a "clear history older than…" per chat,
//! and orphaned chats (history that outlived its conversation). Local only: nothing here tells
//! the server or anyone else (desktop: "Other devices and recipients keep their copies").
use cl_store::repo;

use crate::engine::{Engine, EngineEvent};

/// Desktop `PURGE_OPTIONS` (ms; 0 = everything).
pub const PURGE_WINDOWS: [(i64, &str); 5] = [
    (365 * 24 * 3_600_000, "1 year"),
    (182 * 24 * 3_600_000, "6 months"),
    (30 * 24 * 3_600_000, "1 month"),
    (7 * 24 * 3_600_000, "1 week"),
    (0, "Everything"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct ConvStorage {
    /// Conversation id, or a channel id.
    pub id: String,
    pub title: String,
    /// `dm` | `group` | `channel` | `unknown` (history with no conversation any more).
    pub kind: String,
    pub bytes: u64,
    pub messages: u32,
    pub attachments: u32,
    /// Desktop's "deleted" badge: a chat the account no longer has but whose history is here.
    pub orphaned: bool,
}

impl Engine {
    /// Bytes this attachment really takes on the device. A peer-declared `byte_size` is never
    /// believed (a forged one once showed "93 GB used"): a downloaded copy counts as the length of
    /// the file on disk, an own upload still on its way as the size this device measured, and
    /// anything not stored here (not downloaded, failed, gone) as nothing.
    pub(crate) fn stored_media_bytes(&self, r: &repo::MediaStat) -> u64 {
        match r.state.as_str() {
            "cached" => self.media_path(&r.attachment_id).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0),
            "uploading" => r.declared.max(0) as u64,
            _ => 0,
        }
    }

    /// Every chat with local history, largest first, plus the totals (bytes, messages).
    pub fn conversation_storage(&self) -> (Vec<ConvStorage>, u64, u32) {
        let rows = self.with_read(|s| repo::message_stats(s.conn())).unwrap_or_default();
        let mut media: std::collections::HashMap<String, (u32, u64)> = std::collections::HashMap::new();
        for r in self.with_read(|s| repo::media_rows(s.conn(), None, false)).unwrap_or_default() {
            let e = media.entry(r.conversation_id.clone()).or_default();
            e.0 += 1;
            e.1 += self.stored_media_bytes(&r);
        }

        let convs: std::collections::HashMap<String, repo::Conversation> =
            self.with_read(|s| repo::conversations(s.conn())).unwrap_or_default().into_iter().map(|c| (c.id.clone(), c)).collect();
        // Channel names, for "#general · Server".
        let mut channels: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for sv in self.servers().unwrap_or_default() {
            if let Some(l) = self.server_layout(&sv.server_id) {
                for c in l.channels { channels.insert(c.channel_id.clone(), format!("#{} · {}", c.name, sv.name)); }
            }
        }
        let mut out = Vec::new();
        let (mut total_bytes, mut total_msgs) = (0u64, 0u32);
        for (id, messages, text_bytes) in rows {
            let (attachments, media_bytes) = media.get(&id).copied().unwrap_or((0, 0));
            let bytes = text_bytes + media_bytes;
            total_bytes += bytes;
            total_msgs += messages;
            let (title, kind, orphaned) = if let Some(c) = convs.get(&id) {
                let t = c.title.clone().filter(|t| !t.is_empty())
                    .or_else(|| c.other_user_id.as_deref().and_then(|u| self.user_name(u)))
                    .unwrap_or_else(|| "Unknown Chat".into());
                (t, if c.kind == "group" { "group" } else { "dm" }.to_owned(), false)
            } else if let Some(t) = channels.get(&id) {
                (t.clone(), "channel".to_owned(), false)
            } else {
                ("Unknown Chat".to_owned(), "unknown".to_owned(), true)
            };
            out.push(ConvStorage { id, title, kind, bytes, messages, attachments, orphaned });
        }
        out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.id.cmp(&b.id)));
        (out, total_bytes, total_msgs)
    }

    /// How many messages `clear_history(id, older_than_ms)` would remove (the confirm's count).
    pub fn purge_preview(&self, conversation_id: &str, older_than_ms: i64) -> u32 {
        self.purge_candidates(conversation_id, older_than_ms).len() as u32
    }

    fn purge_candidates(&self, conversation_id: &str, older_than_ms: i64) -> Vec<repo::SweepRow> {
        let now = cl_net::api::now_ms();
        // Anything strictly older than the window; `0` = everything up to now (and a little beyond:
        // a row stamped slightly in the future by a skewed clock is still this chat's history).
        let horizon = cl_crypto::time::to_iso(if older_than_ms == 0 { now + 366 * 24 * 3_600_000 } else { now - older_than_ms });
        let channel = self.chat_type(conversation_id) == "server";
        self.with_read(|s| repo::sweep_candidates(s.conn(), Some(conversation_id), &horizon)).unwrap_or_default().into_iter()
            // A channel is a durable server row: pinned and saved messages stay (the retention
            // sweep's own exemption). A DM purge is exactly what was asked for.
            .filter(|r| !(channel && (r.saved || self.with_read(|s| repo::is_pinned(s.conn(), &r.id)).unwrap_or(false))))
            .collect()
    }

    /// Settings → Storage → a chat's "Clear history older than…" (0 = Everything). Local only;
    /// unsent messages are never touched. Returns how many messages went.
    pub fn clear_history_older_than(&self, conversation_id: &str, older_than_ms: i64) -> u32 {
        let removed = self.purge_one(conversation_id, older_than_ms);
        if removed > 0 { self.with_store(|s| s.reclaim_space()); }
        removed
    }

    /// Settings → Storage → a server's "Purge older than…": every text channel of it, this device only.
    /// Pinned and saved messages stay (the per-channel rule) and purged ones are tombstoned so the next
    /// channel fetch does not hand them back. How many it would remove:
    pub fn server_purge_preview(&self, server_id: &str, older_than_ms: i64) -> u32 {
        self.server_channel_ids(server_id).iter().map(|c| self.purge_preview(c, older_than_ms)).sum()
    }

    pub fn server_purge(&self, server_id: &str, older_than_ms: i64) -> u32 {
        let removed: u32 = self.server_channel_ids(server_id).iter().map(|c| self.purge_one(c, older_than_ms)).sum();
        if removed > 0 { self.with_store(|s| s.reclaim_space()); }
        removed
    }

    fn purge_one(&self, conversation_id: &str, older_than_ms: i64) -> u32 {
        let rows = self.purge_candidates(conversation_id, older_than_ms);
        let channel = self.chat_type(conversation_id) == "server";
        let mut removed = 0;
        for r in rows {
            if r.kind == "attachment" { self.drop_media_files(&r.id, &r.content_json); }
            let ok = self.with_store(|s| -> cl_store::Result<()> {
                let c = s.conn();
                if channel {
                    // The server keeps a channel's history: tombstone it or the next fetch re-adds it.
                    repo::mark_purged(c, &r.conversation_id, &r.id)?;
                    if let Some(sid) = &r.server_id { repo::mark_purged(c, &r.conversation_id, sid)?; }
                }
                repo::purge_message(c, &r.id)
            });
            if ok.is_ok() { removed += 1; }
        }
        if removed > 0 {
            self.emit(EngineEvent::MessagesChanged(vec![conversation_id.to_owned()]));
            self.emit(EngineEvent::ConversationsChanged);
        }
        removed
    }

    /// "Clear All Local Messages": every chat, DMs and channels, local only.
    pub fn clear_all_local_history(&self) -> u32 {
        let ids: Vec<String> = self.conversation_storage().0.into_iter().map(|c| c.id).collect();
        let n = ids.iter().map(|id| self.purge_one(id, 0)).sum();
        if n > 0 { self.with_store(|s| s.reclaim_space()); }
        n
    }

    /// Whether anything of this chat is left (an orphan whose history is gone drops off the list).
    pub fn chat_has_history(&self, conversation_id: &str) -> bool {
        self.with_read(|s| repo::has_messages(s.conn(), conversation_id)).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;
    use cl_net::ApiConfig;

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [4; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap();
        e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "me").unwrap());
        e
    }

    fn msg(e: &Engine, conv: &str, id: &str, text: &str, age_days: i64, status: &str) {
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - age_days * 24 * 3_600_000);
        e.with_store(|s| s.conn().execute(
            "INSERT INTO messages (id, conversation_id, author_user_id, kind, content_json, body_text, sent_at, order_at, status, deleted, placeholder)
             VALUES (?1, ?2, 'u', 'text', ?3, ?4, ?5, ?5, ?6, 0, 0)",
            cl_store::rusqlite::params![id, conv, format!("{{\"text\":\"{text}\"}}"), text, at, status]).unwrap());
    }

    #[test]
    fn storage_is_ranked_and_unknown_chats_are_orphans() {
        let e = engine();
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Pat".into()), other_user_id: None, created_at: "2026-01-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap());
        msg(&e, "dm1", "a", "hello", 1, "received");
        msg(&e, "ghost", "b", &"x".repeat(500), 1, "received");
        msg(&e, "ghost", "c", "y", 1, "received");
        let (rows, bytes, msgs) = e.conversation_storage();
        assert_eq!(msgs, 3);
        assert!(bytes > 500);
        assert_eq!(rows[0].id, "ghost", "largest first");
        assert!(rows[0].orphaned && rows[0].kind == "unknown" && rows[0].title == "Unknown Chat");
        assert_eq!(rows[1].title, "Pat");
        assert!(!rows[1].orphaned && rows[1].kind == "dm");
    }

    #[test]
    fn a_forged_declared_size_never_inflates_the_storage_numbers() {
        let dir = std::env::temp_dir().join(format!("cl-stats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [4; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: Some(dir.clone()),
        }).unwrap();
        e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "me").unwrap());
        msg(&e, "dm1", "m-remote", "a", 1, "received");
        msg(&e, "dm1", "m-cached", "b", 1, "received");
        let forged = 99_999_999_999i64;
        for (id, att, state) in [("m-remote", "att-remote", "remote"), ("m-cached", "att-cached", "cached")] {
            e.with_store(|s| repo::ensure_media(s.conn(), &repo::Media { attachment_id: att.into(), message_id: id.into(), conversation_id: "dm1".into(), mime: "image/png".into(), byte_size: forged, state: state.into(), width: None, height: None, error: None }).unwrap());
        }
        std::fs::write(dir.join("att-cached.enc"), vec![0u8; 1234]).unwrap();
        let (rows, ..) = e.conversation_storage();
        let dm = rows.iter().find(|r| r.id == "dm1").unwrap();
        assert_eq!(dm.attachments, 2, "both attachments still count as attachments");
        assert!(dm.bytes < 1_000_000, "the forged 93 GB is not believed: {}", dm.bytes);
        assert!(dm.bytes >= 1234, "the file on disk is counted");
        let cs = e.chat_storage("dm1");
        assert_eq!(cs.attachment_bytes, 1234, "chat info reads the same truth");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn media_engine() -> (std::sync::Arc<Engine>, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("cl-purge-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [4; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: Some(dir.clone()),
        }).unwrap();
        e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "me").unwrap());
        (e, dir)
    }

    #[test]
    fn a_purge_removes_that_chats_history_and_files_and_nothing_else() {
        let (e, dir) = media_engine();
        for id in ["dm1", "dm2"] {
            e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: id.into(), kind: "dm".into(), title: Some(id.into()), other_user_id: None, created_at: "2026-01-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap());
        }
        msg(&e, "dm1", "a1", "old", 40, "received");
        msg(&e, "dm1", "a2", "queued", 400, "pending");
        msg(&e, "dm2", "b1", "other chat", 40, "received");
        e.with_store(|s| {
            repo::ensure_media(s.conn(), &repo::Media { attachment_id: "att-a1".into(), message_id: "a1".into(), conversation_id: "dm1".into(), mime: "image/png".into(), byte_size: 10, state: "cached".into(), width: None, height: None, error: None }).unwrap();
            repo::ensure_media(s.conn(), &repo::Media { attachment_id: "att-b1".into(), message_id: "b1".into(), conversation_id: "dm2".into(), mime: "image/png".into(), byte_size: 10, state: "cached".into(), width: None, height: None, error: None }).unwrap();
            cl_store::drafts::put(s.conn(), "dm1", "half-typed", 1).unwrap();
        });
        e.with_store(|s| s.conn().execute("UPDATE messages SET kind = 'attachment' WHERE id IN ('a1', 'b1')", []).unwrap());
        std::fs::write(dir.join("att-a1.enc"), b"ciphertext").unwrap();
        std::fs::write(dir.join("att-b1.enc"), b"ciphertext").unwrap();
        assert_eq!(e.clear_history_older_than("dm1", 0), 1, "the old message goes, the unsent one stays");
        assert!(!dir.join("att-a1.enc").exists(), "its attachment file is deleted from disk");
        assert!(dir.join("att-b1.enc").exists(), "another chat's file is untouched");
        assert!(e.with_store(|s| repo::media(s.conn(), "att-a1")).unwrap().is_none(), "its media row is gone");
        assert_eq!(e.chat_has_history("dm2"), true, "another chat keeps its history");
        assert!(e.conversation_exists("dm1"), "the chat itself stays and keeps receiving");
        assert!(e.with_store(|s| cl_store::drafts::get(s.conn(), "dm1")).unwrap().is_some(), "a draft is not history");
        msg(&e, "dm1", "a3", "new after purge", 0, "received");
        assert_eq!(e.with_store(|s| repo::messages_before(s.conn(), "dm1", None, 10)).unwrap().len(), 2, "new messages still arrive");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Real-shaped DM rows (`type` + `client_msg_id`, as the pipeline stores them).
    fn real_msg(e: &Engine, conv: &str, id: &str, text: &str, age_days: i64) {
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - age_days * 24 * 3_600_000);
        e.with_store(|s| s.conn().execute(
            "INSERT INTO messages (id, conversation_id, author_user_id, kind, content_json, body_text, sent_at, order_at, status, deleted, placeholder)
             VALUES (?1, ?2, 'u', 'text', ?3, ?4, ?5, ?5, 'received', 0, 0)",
            cl_store::rusqlite::params![id, conv, format!("{{\"type\":\"text\",\"client_msg_id\":\"{id}\",\"text\":\"{text}\"}}"), text, at]).unwrap());
    }

    /// The rule (desktop: Clear/Purge are LOCAL deletes of rows; an explicit Restore or a history transfer is the user asking
    /// for the data, so it brings back what was deleted from a DM; only a SERVER CHANNEL purge keeps a tombstone, because the
    /// server would hand the same rows straight back on the next fetch).
    #[test]
    fn backup_then_clear_then_restore_brings_the_messages_back() {
        let (e, dir) = media_engine();
        for id in ["dm1", "dm2", "dm3"] {
            e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: id.into(), kind: "dm".into(), title: Some(id.into()), other_user_id: None, created_at: "2026-01-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap());
        }
        real_msg(&e, "dm1", "m1", "one", 3); real_msg(&e, "dm1", "m2", "two", 40); real_msg(&e, "dm2", "m3", "three", 3); real_msg(&e, "dm3", "m4", "four", 3);
        let now = cl_net::api::now_ms();
        let ex = e.with_store(|s| crate::history_vault::export_vault(s.conn(), "me", "d1", None, now)).unwrap();
        assert_eq!(ex.message_count, 4, "the export holds every message of all three chats");
        let plan = crate::backup::plan::plan_from_vault(&ex.plaintext, "me", None).unwrap();
        let ids: Vec<&str> = plan.specs.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.iter().filter(|i| i.starts_with("dm:")).count() >= 3, "a record per chat and month: {ids:?}");
        // Clear All Local Messages, then restore the same vault (what Restore from a backup feeds the importer).
        assert_eq!(e.clear_all_local_history(), 4);
        assert!(!e.chat_has_history("dm1"));
        let stats = { let mut st = e.store.lock().unwrap(); crate::history_vault::import_vault(&mut st, &ex.plaintext, "me", "d1", now).unwrap() };
        assert_eq!(stats.messages, 4, "all four come back after Clear");
        assert!(e.chat_has_history("dm1") && e.chat_has_history("dm2") && e.chat_has_history("dm3"));
        // A PURGE (older than a month) is a delete too: an explicit restore brings those back as well.
        assert_eq!(e.clear_history_older_than("dm1", 30 * 24 * 3_600_000), 1);
        let stats = { let mut st = e.store.lock().unwrap(); crate::history_vault::import_vault(&mut st, &ex.plaintext, "me", "d1", now).unwrap() };
        assert_eq!(stats.messages, 1, "the purged one returns, the rest are duplicates");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The iOS finding: a backup of the seeded demo shape (`{"type":"text","text":…}`, no `client_msg_id`) restored 0 messages.
    #[test]
    fn demo_shaped_rows_survive_backup_clear_restore() {
        let (e, dir) = media_engine();
        e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "demo-me").unwrap());
        let now = cl_net::api::now_ms();
        e.dev_seed_demo("demo-conv", now).unwrap();
        let ex = e.with_store(|s| crate::history_vault::export_vault(s.conn(), "demo-me", "demo-device", None, now)).unwrap();
        assert!(ex.message_count > 0, "the export holds the seeded messages");
        let before = e.with_store(|s| repo::messages_before(s.conn(), "demo-conv", None, 100)).unwrap().len();
        e.clear_all_local_history();
        let stats = { let mut st = e.store.lock().unwrap(); crate::history_vault::import_vault(&mut st, &ex.plaintext, "demo-me", "demo-device", now).unwrap() };
        eprintln!("exported {} restored {} skipped {} dup {}", ex.message_count, stats.messages, stats.skipped, stats.duplicates);
        assert!(stats.messages > 0 && stats.messages as usize <= before, "restore brings the messages back (skipped {})", stats.skipped);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_purged_channel_message_stays_gone_from_the_server_fetch_but_an_explicit_restore_brings_it_back() {
        let (e, dir) = media_engine();
        let ch = |id: &str| crate::servers::Channel { channel_id: id.into(), server_id: "S".into(), kind: "text".into(), name: id.into(), ..Default::default() };
        e.cache_put_pub("server_layout_v1:S", &crate::servers::ServerLayout { categories: vec![], channels: vec![ch("c1")], ..Default::default() }).unwrap();
        real_msg(&e, "c1", "old", "old channel message", 40);
        e.with_store(|s| s.conn().execute("UPDATE messages SET server_id = 'srv-old' WHERE id = 'old'", []).unwrap());
        let now = cl_net::api::now_ms();
        let ex = e.with_store(|s| crate::history_vault::export_vault(s.conn(), "me", "d1", None, now)).unwrap();
        assert_eq!(e.server_purge("S", 30 * 24 * 3_600_000), 1);
        assert!(e.with_store(|s| repo::is_purged(s.conn(), "c1", "srv-old")).unwrap(), "the tombstone stops the SERVER fetch re-adding it");
        let stats = { let mut st = e.store.lock().unwrap(); crate::history_vault::import_vault(&mut st, &ex.plaintext, "me", "d1", now).unwrap() };
        assert_eq!(stats.messages, 1, "an explicit restore brings it back");
        assert!(!e.with_store(|s| repo::is_purged(s.conn(), "c1", "srv-old")).unwrap(), "and lifts the tombstone so the next fetch keeps it");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_server_purge_keeps_pinned_and_saved_and_covers_every_channel() {
        let (e, dir) = media_engine();
        let ch = |id: &str| crate::servers::Channel { channel_id: id.into(), server_id: "S".into(), kind: "text".into(), name: id.into(), ..Default::default() };
        e.cache_put_pub("server_layout_v1:S", &crate::servers::ServerLayout { categories: vec![], channels: vec![ch("c1"), ch("c2")], ..Default::default() }).unwrap();
        msg(&e, "c1", "p", "pinned old", 40, "received");
        msg(&e, "c1", "q", "plain old", 40, "received");
        msg(&e, "c2", "r", "other channel old", 40, "received");
        msg(&e, "c2", "y", "young", 1, "received");
        e.with_store(|s| { repo::apply_pin_op(s.conn(), "c1", "p", true, 5).unwrap(); });
        assert_eq!(e.server_purge_preview("S", 30 * 24 * 3_600_000), 2, "preview counts what would go (pinned kept)");
        assert_eq!(e.server_purge("S", 30 * 24 * 3_600_000), 2);
        assert!(e.with_store(|s| repo::message(s.conn(), "p")).unwrap().is_some(), "pinned stays");
        assert!(e.with_store(|s| repo::message(s.conn(), "y")).unwrap().is_some(), "younger than the window stays");
        assert!(e.with_store(|s| repo::message(s.conn(), "q")).unwrap().is_none() && e.with_store(|s| repo::message(s.conn(), "r")).unwrap().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn clear_older_than_keeps_young_and_unsent() {
        let e = engine();
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Pat".into()), other_user_id: None, created_at: "2026-01-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap());
        msg(&e, "dm1", "old", "old", 40, "received");
        msg(&e, "dm1", "week", "week", 10, "received");
        msg(&e, "dm1", "new", "new", 1, "received");
        msg(&e, "dm1", "queued", "queued", 400, "pending");
        assert_eq!(e.purge_preview("dm1", 30 * 24 * 3_600_000), 1, "only the 40-day-old row is older than a month");
        assert_eq!(e.purge_preview("dm1", 7 * 24 * 3_600_000), 2);
        assert_eq!(e.clear_history_older_than("dm1", 30 * 24 * 3_600_000), 1);
        assert_eq!(e.conversation_storage().2, 3);
        assert_eq!(e.clear_history_older_than("dm1", 0), 2, "Everything, but never an unsent message");
        let left = e.with_store(|s| repo::messages_before(s.conn(), "dm1", None, 10)).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "queued");
    }

    #[test]
    fn clear_all_leaves_nothing_but_unsent() {
        let e = engine();
        msg(&e, "g1", "a", "a", 5, "received");
        msg(&e, "g2", "b", "b", 5, "received");
        assert_eq!(e.clear_all_local_history(), 2);
        assert_eq!(e.conversation_storage().2, 0);
        assert!(!e.chat_has_history("g1"));
    }
}
