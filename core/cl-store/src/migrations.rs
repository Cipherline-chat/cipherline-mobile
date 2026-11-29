//! Forward-only schema migrations, tracked in `PRAGMA user_version`. Never edit a shipped
//! step: add a new one.
use rusqlite::Connection;

use crate::{Result, StoreError};

const STEPS: &[&str] = &[
    // 1 — account, keys, conversations, messages, outbox, ledgers.
    "
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) WITHOUT ROWID;

    -- Signed prekeys and one-time prekeys. Private halves live only here (inside SQLCipher).
    CREATE TABLE prekeys (
        kind       TEXT    NOT NULL CHECK (kind IN ('spk', 'otp')),
        id         INTEGER NOT NULL,
        priv       BLOB    NOT NULL,
        pub_b64    TEXT    NOT NULL,
        sig_b64    TEXT,
        created_ms INTEGER NOT NULL,
        PRIMARY KEY (kind, id)
    ) WITHOUT ROWID;

    CREATE TABLE conversations (
        id            TEXT PRIMARY KEY,
        type          TEXT NOT NULL,
        title         TEXT,
        other_user_id TEXT,
        created_at    TEXT NOT NULL,
        last_order_at TEXT
    ) WITHOUT ROWID;

    -- One row per timeline item. `id` is the content's client_msg_id (shared by every device
    -- that received the same envelope), so a re-pull or history import dedupes on it.
    CREATE TABLE messages (
        id               TEXT PRIMARY KEY,
        conversation_id  TEXT NOT NULL,
        author_user_id   TEXT,
        author_device_id TEXT,
        kind             TEXT NOT NULL,
        content_json     TEXT NOT NULL,
        body_text        TEXT,
        sent_at          TEXT NOT NULL,
        order_at         TEXT NOT NULL,
        status           TEXT NOT NULL,
        edited_at        TEXT,
        deleted          INTEGER NOT NULL DEFAULT 0,
        placeholder      INTEGER NOT NULL DEFAULT 0
    ) WITHOUT ROWID;
    CREATE INDEX messages_by_conversation ON messages (conversation_id, order_at);

    CREATE TABLE reactions (
        message_id TEXT NOT NULL,
        user_id    TEXT NOT NULL,
        emoji      TEXT NOT NULL,
        PRIMARY KEY (message_id, user_id, emoji)
    ) WITHOUT ROWID;

    -- Content waiting to be sent (or re-sent). Survives restarts.
    CREATE TABLE outbox (
        id              TEXT PRIMARY KEY,
        conversation_id TEXT NOT NULL,
        content_json    TEXT NOT NULL,
        sent_at         TEXT NOT NULL,
        attempts        INTEGER NOT NULL DEFAULT 0,
        next_attempt_ms INTEGER NOT NULL
    ) WITHOUT ROWID;

    -- Envelope replay ledger: canonical ephemeral keys already settled on this device.
    CREATE TABLE eph_seen (
        eph_b64 TEXT PRIMARY KEY,
        seen_ms INTEGER NOT NULL
    ) WITHOUT ROWID;

    -- TOFU identity pins: (user, device) -> identity key first seen.
    CREATE TABLE identity_pins (
        user_id       TEXT NOT NULL,
        device_id     TEXT NOT NULL,
        identity_b64  TEXT NOT NULL,
        first_seen_ms INTEGER NOT NULL,
        PRIMARY KEY (user_id, device_id)
    ) WITHOUT ROWID;
    ",
    // 2 — chat thread: local Save-for-me, reply links, display names.
    "
    ALTER TABLE messages ADD COLUMN saved INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE messages ADD COLUMN reply_to_id TEXT;
    CREATE TABLE users (
        id           TEXT PRIMARY KEY,
        username     TEXT,
        display_name TEXT
    ) WITHOUT ROWID;
    ",
    // 3 — attachments: one row per attachment this device knows about.
    "
    CREATE TABLE media (
        attachment_id   TEXT PRIMARY KEY,
        message_id      TEXT NOT NULL,
        conversation_id TEXT NOT NULL,
        mime            TEXT NOT NULL,
        byte_size       INTEGER NOT NULL,
        state           TEXT NOT NULL,
        width           INTEGER,
        height          INTEGER,
        error           TEXT
    ) WITHOUT ROWID;
    CREATE INDEX media_by_message ON media (message_id);
    ",
    // 4 — attachment messages received before step 3 had no media row: backfill from content.
    "
    INSERT OR IGNORE INTO media (attachment_id, message_id, conversation_id, mime, byte_size, state)
    SELECT json_extract(content_json, '$.attachment_id'), id, conversation_id,
           COALESCE(json_extract(content_json, '$.mime'), 'application/octet-stream'),
           COALESCE(json_extract(content_json, '$.byte_size'), 0), 'remote'
    FROM messages
    WHERE kind = 'attachment' AND json_type(content_json, '$.attachment_id') = 'text'
      AND json_extract(content_json, '$.attachment_id') <> '';
    ",
    // 5 — unread: the newest order_at the user has seen per conversation (local only, never
    // sent anywhere). Everything already on the device counts as read.
    "
    ALTER TABLE conversations ADD COLUMN read_at TEXT;
    UPDATE conversations SET read_at = last_order_at;
    ",
    // 6 — Close chat (desktop CloseChatDialog): hidden until a newer message exists. Local only.
    "
    ALTER TABLE conversations ADD COLUMN hidden_at TEXT;
    ",
    // 7 — server channel rows: the server's message id (edits / deletes / reactions may target it).
    "
    ALTER TABLE messages ADD COLUMN server_id TEXT;
    CREATE INDEX messages_by_server_id ON messages (server_id);
    ",
    // 8 — profile pictures: the user's encrypted avatar attachment id (`users.avatar_url` on the
    // API). The decrypted image is cached in media_dir/avatars, never in the database.
    "
    ALTER TABLE users ADD COLUMN avatar_id TEXT;
    ",
    // 9 — retention (desktop useRetentionPolicy / retentionSweeper): when Save was taken off a
    // message (the 24 h grace), and the channel rows the sweep removed, so a later history fetch
    // cannot put them back (desktop retentionTombstones). Local only.
    "
    ALTER TABLE messages ADD COLUMN unsaved_at INTEGER;
    CREATE TABLE purged (
        conversation_id TEXT NOT NULL,
        id              TEXT NOT NULL,
        PRIMARY KEY (conversation_id, id)
    ) WITHOUT ROWID;
    ",
    // 10 — personal pins (desktop pinSync.ts): the pinned set AND its last-write-wins ledger in one
    // table; `pinned = 0` rows are the ledger's memory of an unpin. Synced to this account's own
    // devices only, never to the other members.
    "
    CREATE TABLE pins (
        container_id TEXT NOT NULL,
        message_id   TEXT NOT NULL,
        pinned       INTEGER NOT NULL,
        at           INTEGER NOT NULL,
        PRIMARY KEY (container_id, message_id)
    ) WITHOUT ROWID;
    ",
    // 11 — own-device sync (desktop ownSlotSync.ts and the four slots built on it). Every table
    // here is the device-local half of an encrypted snapshot that only this account's own
    // devices can open; none of it is ever sent in the clear.
    //  channel_saves   channel "Save for me" — the `pins` ledger shape, for channels
    //  own_notes       private notes on people (`text` NULL = tombstone)
    //  own_gifs        saved GIFs that are FILES (KLIPY references stay in the `gif.saved` setting,
    //                  never bytes); `key_b64` unseals <media_dir>/own/gifs/<id>.enc
    //  own_gif_ledger  last-write-wins stamps for every saved GIF id, references included
    //  own_emojis      My Emojis; `key_b64` unseals <media_dir>/own/emojis/<id>.enc
    //  own_emoji_tombstones  removed emoji ids with their removal time
    "
    CREATE TABLE channel_saves (
        channel_id TEXT NOT NULL,
        message_id TEXT NOT NULL,
        saved      INTEGER NOT NULL,
        at         INTEGER NOT NULL,
        PRIMARY KEY (channel_id, message_id)
    ) WITHOUT ROWID;
    CREATE TABLE own_notes (
        user_id TEXT PRIMARY KEY NOT NULL,
        text    TEXT,
        at      INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE own_gifs (
        id           TEXT PRIMARY KEY NOT NULL,
        source       TEXT NOT NULL,
        file_name    TEXT NOT NULL,
        mime         TEXT NOT NULL,
        added_at     INTEGER NOT NULL,
        label        TEXT,
        content_hash TEXT,
        key_b64      TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE own_gif_ledger (
        id TEXT PRIMARY KEY NOT NULL,
        at INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE own_emojis (
        id       TEXT PRIMARY KEY NOT NULL,
        name     TEXT NOT NULL,
        mime     TEXT NOT NULL,
        animated INTEGER NOT NULL,
        size     INTEGER NOT NULL,
        ord      REAL NOT NULL,
        at       INTEGER NOT NULL,
        added_at INTEGER NOT NULL,
        key_b64  TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE own_emoji_tombstones (
        id TEXT PRIMARY KEY NOT NULL,
        at INTEGER NOT NULL
    ) WITHOUT ROWID;
    ",
    // 12 — personal emojis OTHER people sent (desktop personalEmoji/store.ts's received cache).
    // A message's `personal_emojis` images, verified (hash = id, magic bytes, size) and filed
    // here so its `<:name:p_…>` tokens render; `key_b64` unseals <media_dir>/own/recv_emojis/<id>.enc.
    // A bounded LRU cache (`used_at`), never synced and never part of My Emojis.
    "
    CREATE TABLE recv_emojis (
        id       TEXT PRIMARY KEY NOT NULL,
        name     TEXT NOT NULL,
        mime     TEXT NOT NULL,
        animated INTEGER NOT NULL,
        size     INTEGER NOT NULL,
        used_at  INTEGER NOT NULL,
        key_b64  TEXT NOT NULL
    ) WITHOUT ROWID;
    ",
    // 13 — unsent composer drafts (desktop utils/composerDrafts.ts): text only, one per
    // conversation / channel, never synced and never in a backup. `at` = last edit (ms).
    "
    CREATE TABLE drafts (
        conversation_id TEXT PRIMARY KEY NOT NULL,
        text            TEXT NOT NULL,
        at              INTEGER NOT NULL
    ) WITHOUT ROWID;
    ",
    // 14 — message franking evidence (desktop `StoredFranking`): what a RECEIVED message needs to
    // be reported verifiably. Lives with the (encrypted) store, never in a content_json, and goes
    // when its message goes.
    "
    CREATE TABLE message_franking (
        message_id TEXT PRIMARY KEY NOT NULL,
        json       TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TRIGGER message_franking_gc AFTER DELETE ON messages BEGIN
        DELETE FROM message_franking WHERE message_id = OLD.id;
    END;
    ",
    // 15 — partial index over the "couldn't decrypt" rows, so healing one on a history import is a range lookup on
    // (conversation, time) that does not grow with the conversation's length (decrypt-gaps D1).
    "
    CREATE INDEX messages_placeholders ON messages (conversation_id, order_at) WHERE placeholder = 1;
    ",
    // 16 — rows stored by an older build from a PEER-authored `system` message (a forged app-chrome line: system rows
    // only ever have no author). Replaced by the 'invalid' placeholder, like desktop's replace-on-load. Idempotent.
    "
    UPDATE messages SET kind = 'placeholder', placeholder = 1, body_text = NULL, content_json = '{\"type\":\"placeholder\",\"reason\":\"invalid\"}'
     WHERE kind = 'system' AND author_user_id IS NOT NULL AND author_user_id <> '' AND author_user_id <> '__system__';
    ",
    // 17 — DM reaction alerts (owner 2026-11-21: in a 1:1 DM, the OTHER person adding a reaction makes the chat unread and rings).
    // A reaction is never a message row, so the alert is its own small ledger: one row per (conversation, reactor, message, emoji),
    // ever (the primary key IS the dedupe: a re-add, a replay or add / remove / add never alerts twice), stamped with the server's
    // arrival time so it compares with the read marker exactly like a message's `order_at`.
    "
    CREATE TABLE reaction_alerts (
        conversation_id TEXT NOT NULL,
        reactor_user_id TEXT NOT NULL,
        target_id       TEXT NOT NULL,
        emoji           TEXT NOT NULL,
        order_at        TEXT NOT NULL,
        PRIMARY KEY (conversation_id, reactor_user_id, target_id, emoji)
    ) WITHOUT ROWID;
    CREATE INDEX reaction_alerts_by_conversation ON reaction_alerts (conversation_id, order_at);
    ",
    // 18 — the server's IMPORT MARK of a channel row (Discord import; desktop `import_mark`): which import posted it, which imported
    // author it is attributed to, and the Cipherline user who claimed that author (null = unclaimed). Keyed by the SERVER row id (a
    // later page read refreshes the claim without needing the ledger to re-open the row). It lives beside the message, never in its
    // content_json (content is the sender's; the mark is the server's), and goes when its message goes.
    "
    CREATE TABLE message_import (
        server_id       TEXT PRIMARY KEY NOT NULL,
        conversation_id TEXT NOT NULL,
        import_id       TEXT NOT NULL,
        author_id       TEXT NOT NULL,
        claimed_user_id TEXT
    ) WITHOUT ROWID;
    CREATE INDEX message_import_by_author ON message_import (author_id);
    CREATE INDEX message_import_by_import ON message_import (import_id);
    CREATE TRIGGER message_import_gc AFTER DELETE ON messages
    WHEN OLD.server_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM messages WHERE server_id = OLD.server_id) BEGIN
        DELETE FROM message_import WHERE server_id = OLD.server_id;
    END;
    ",    // 19 — My stickers (desktop `personalStickers()`): the same shape as My Emojis (`own_emojis`), its own tables so the two libraries never mix.
    // Own-device synced over the `personal_stickers` slot (magic CLSTK1). The IMAGES are sealed files under <media_dir>/own/stickers/<id>.enc
    // (`key_b64` unseals one); stickers OTHER people sent go to the existing `recv_emojis` cache (desktop shares one blob store).
    "
    CREATE TABLE own_stickers (
        id       TEXT PRIMARY KEY NOT NULL,
        name     TEXT NOT NULL,
        mime     TEXT NOT NULL,
        animated INTEGER NOT NULL,
        size     INTEGER NOT NULL,
        ord      REAL NOT NULL,
        at       INTEGER NOT NULL,
        added_at INTEGER NOT NULL,
        key_b64  TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE own_sticker_tombstones (
        id TEXT PRIMARY KEY NOT NULL,
        at INTEGER NOT NULL
    ) WITHOUT ROWID;
    ",    // 20 — own_author::unattributed_conversations / attribute look for author-less rows from the account's own devices on every device
    // listing; with no index that was a scan of every message (0.7 s per call on 200k rows, under the store write lock). Such rows are rare
    // (history imports without a user id), so the partial index is tiny and costs a normal insert nothing. The WHERE text must stay
    // identical to the queries' for SQLite to use it (asserted by tests/explain_plans.rs).
    "
    CREATE INDEX messages_unattributed ON messages (conversation_id)
        WHERE (author_user_id IS NULL OR author_user_id = '') AND placeholder = 0 AND author_device_id IS NOT NULL;
    ",
];

pub const SCHEMA_VERSION: i64 = STEPS.len() as i64;

pub fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(StoreError::TooNew { found: current, known: SCHEMA_VERSION });
    }
    for (i, step) in STEPS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(step)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_4_backfills_media_for_old_attachment_messages() {
        let mut conn = Connection::open_in_memory().unwrap();
        for s in &STEPS[..3] {
            conn.execute_batch(s).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 3").unwrap();
        let ins = "INSERT INTO messages (id, conversation_id, kind, content_json, sent_at, order_at, status) VALUES (?1, 'c1', ?2, ?3, 't', 't', 'sent')";
        conn.execute(ins, ["m1", "attachment", r#"{"attachment_id":"a1","mime":"image/png","byte_size":42}"#]).unwrap();
        conn.execute(ins, ["m2", "attachment", r#"{"attachment_id":""}"#]).unwrap();
        conn.execute(ins, ["m3", "text", r#"{"text":"hi","attachment_id":"nope"}"#]).unwrap();
        migrate(&mut conn).unwrap();
        let rows: Vec<(String, String, String, i64, String)> = conn
            .prepare("SELECT attachment_id, message_id, mime, byte_size, state FROM media").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap()
            .collect::<std::result::Result<_, _>>().unwrap();
        assert_eq!(rows, vec![("a1".into(), "m1".into(), "image/png".into(), 42, "remote".into())]);
    }

    #[test]
    fn step_11_adds_the_own_sync_tables_and_keeps_existing_pins() {
        let mut conn = Connection::open_in_memory().unwrap();
        for s in &STEPS[..10] {
            conn.execute_batch(s).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 10").unwrap();
        conn.execute("INSERT INTO pins (container_id, message_id, pinned, at) VALUES ('c','m',1,5)", []).unwrap();
        migrate(&mut conn).unwrap();
        for t in ["channel_saves", "own_notes", "own_gifs", "own_gif_ledger", "own_emojis", "own_emoji_tombstones"] {
            conn.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap();
        }
        assert_eq!(crate::own::pin_row(&conn, "c", "m").unwrap(), Some((true, 5)));
        assert_eq!(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn unread_counts_others_after_the_marker_and_mark_read_clears() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute("INSERT INTO conversations (id, type, created_at, last_order_at) VALUES ('c1', 'dm', 't0', 't3')", []).unwrap();
        let ins = "INSERT INTO messages (id, conversation_id, author_user_id, kind, content_json, sent_at, order_at, status, deleted, placeholder) VALUES (?1, 'c1', ?2, 'text', '{}', ?3, ?3, 'sent', ?4, ?5)";
        let add = |id: &str, who: &str, at: &str, del: i64, ph: i64| { conn.execute(ins, rusqlite::params![id, who, at, del, ph]).unwrap(); };
        add("m1", "them", "t1", 0, 0);
        add("m2", "me", "t2", 0, 0);   // mine: never unread
        add("m3", "them", "t3", 1, 0); // deleted
        add("m4", "them", "t4", 0, 1); // placeholder
        add("m5", "them", "t5", 0, 0);
        assert_eq!(crate::repo::unread_count(&conn, "c1", "me").unwrap(), 2); // marker NULL: m1, m5
        assert!(crate::repo::mark_read(&conn, "c1").unwrap());
        assert_eq!(crate::repo::unread_count(&conn, "c1", "me").unwrap(), 0);
        assert!(!crate::repo::mark_read(&conn, "c1").unwrap()); // already at the newest: no change
        add("m6", "them", "t6", 0, 0);
        assert_eq!(crate::repo::unread_count(&conn, "c1", "me").unwrap(), 1);
    }

    #[test]
    fn unread_texts_follow_the_unread_rules() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute("INSERT INTO conversations (id, type, created_at) VALUES ('c1', 'group', 't0')", []).unwrap();
        let ins = "INSERT INTO messages (id, conversation_id, author_user_id, kind, content_json, body_text, sent_at, order_at, status, deleted, placeholder) VALUES (?1, 'c1', ?2, ?3, '{}', ?4, ?5, ?5, 'sent', ?6, 0)";
        let add = |id: &str, who: &str, kind: &str, body: Option<&str>, at: &str, del: i64| { conn.execute(ins, rusqlite::params![id, who, kind, body, at, del]).unwrap(); };
        add("m1", "them", "text", Some("hi <@u:me:Pat>"), "t1", 0);
        add("m2", "me", "text", Some("mine"), "t2", 0);
        add("m3", "them", "attachment", Some("pic"), "t3", 0);
        add("m4", "them", "text", Some("gone"), "t4", 1);
        add("m5", "them", "text", Some("plain"), "t5", 0);
        assert_eq!(crate::repo::unread_texts(&conn, "c1", "me").unwrap(), vec!["hi <@u:me:Pat>".to_string(), "plain".to_string()]);
        crate::repo::mark_read(&conn, "c1").unwrap();
        assert!(crate::repo::unread_texts(&conn, "c1", "me").unwrap().is_empty());
    }

    #[test]
    fn step_16_turns_a_peer_authored_system_row_into_a_placeholder_and_keeps_real_ones() {
        let mut conn = Connection::open_in_memory().unwrap();
        for st in &STEPS[..15] { conn.execute_batch(st).unwrap(); }
        conn.execute_batch("PRAGMA user_version = 15").unwrap();
        let ins = "INSERT INTO messages (id, conversation_id, author_user_id, kind, content_json, sent_at, order_at, status) VALUES (?1, 'c', ?2, ?3, '{}', 't', 't', 'received')";
        conn.execute(ins, rusqlite::params!["forged", "peer", "system"]).unwrap();
        conn.execute(ins, rusqlite::params!["server-row", Option::<String>::None, "system"]).unwrap();
        conn.execute(ins, rusqlite::params!["text", "peer", "text"]).unwrap();
        migrate(&mut conn).unwrap();
        let kind = |id: &str| conn.query_row("SELECT kind FROM messages WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!((kind("forged").as_str(), kind("server-row").as_str(), kind("text").as_str()), ("placeholder", "system", "text"));
    }

    #[test]
    fn step_18_import_marks_follow_their_message() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute("INSERT INTO messages (id, conversation_id, kind, content_json, sent_at, order_at, status, server_id) VALUES ('m', 'c', 'text', '{}', 't', 't', 'received', 'srv-1')", []).unwrap();
        conn.execute("INSERT INTO message_import (server_id, conversation_id, import_id, author_id) VALUES ('srv-1', 'c', 'i', 'a')", []).unwrap();
        conn.execute("DELETE FROM messages WHERE id = 'm'", []).unwrap();
        assert_eq!(conn.query_row("SELECT count(*) FROM message_import", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "the mark goes with its message");
    }

    #[test]
    fn step_19_adds_my_stickers_beside_my_emojis() {
        let mut conn = Connection::open_in_memory().unwrap();
        for st in &STEPS[..18] { conn.execute_batch(st).unwrap(); }
        conn.execute_batch("PRAGMA user_version = 18").unwrap();
        conn.execute("INSERT INTO own_emojis (id, name, mime, animated, size, ord, at, added_at, key_b64) VALUES ('p_a', 'wave', 'image/png', 0, 1, 0, 1, 1, 'k')", []).unwrap();
        migrate(&mut conn).unwrap();
        assert_eq!(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION, "migrate() runs every later step too");
        // The emoji library is untouched and the sticker library starts empty and separate.
        assert_eq!(conn.query_row("SELECT count(*) FROM own_emojis", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(conn.query_row("SELECT count(*) FROM own_stickers", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        crate::own::sticker_tombstone_put(&conn, "p_b", 5).unwrap();
        assert_eq!(crate::own::sticker_tombstones_all(&conn).unwrap(), vec![("p_b".to_string(), 5)]);
    }

    #[test]
    fn step_20_indexes_only_the_rare_authorless_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        let ins = |id: &str, author: Option<&str>| conn.execute("INSERT INTO messages (id, conversation_id, author_user_id, author_device_id, kind, content_json, sent_at, order_at, status) VALUES (?1, 'c', ?2, 'd', 'text', '{}', 't', 't', 'received')", rusqlite::params![id, author]).unwrap();
        ins("a", Some("u")); ins("b", None); ins("c", Some(""));
        // Only b and c are author-less: the partial index holds exactly those.
        assert_eq!(conn.query_row("SELECT count(*) FROM messages INDEXED BY messages_unattributed WHERE (author_user_id IS NULL OR author_user_id = '') AND placeholder = 0 AND author_device_id IS NOT NULL", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    }
}
