//! Repositories. Every function takes `&Connection` so it runs inside or outside a
//! transaction alike.
use rusqlite::{params, Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::Result;

/// `Connection::query_row` re-parses and re-plans its SQL on every call. The hot point reads (meta, user names, unread counts, one row by id...)
/// run hundreds of times per conversation-list refresh, so they go through the connection's prepared-statement cache instead.
pub(crate) trait QueryRowCached {
    fn query_row_cached<T, P: rusqlite::Params, F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T>;
}
impl QueryRowCached for Connection {
    fn query_row_cached<T, P: rusqlite::Params, F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T> {
        self.prepare_cached(sql)?.query_row(params, f)
    }
}

// ── meta (account, session, identity) ───────────────────────────────────────────────────

pub fn meta_get(c: &Connection, key: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
}

pub fn meta_set(c: &Connection, key: &str, value: &str) -> Result<()> {
    c.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// Compare-and-set, atomic ACROSS PROCESSES (ios-nse: the app and its Notification Service Extension open the same file): writes
/// `value` only if the row still holds `expected` (`None` = the row must be absent). One statement, so SQLite's own write lock makes it
/// atomic against a writer in another process. Returns whether this call won.
pub fn meta_cas(c: &Connection, key: &str, expected: Option<&str>, value: &str) -> Result<bool> {
    let n = match expected {
        Some(old) => c.execute("UPDATE meta SET value = ?3 WHERE key = ?1 AND value = ?2", params![key, old, value])?,
        None => c.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING", params![key, value])?,
    };
    Ok(n == 1)
}

/// Every (key, value) whose key starts with `prefix` (late-notif: the queue of reads not yet reported to the server).
pub fn meta_with_prefix(c: &Connection, prefix: &str) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare("SELECT key, value FROM meta WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key")?;
    let rows = st.query_map([prefix], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn meta_delete(c: &Connection, key: &str) -> Result<()> {
    c.execute("DELETE FROM meta WHERE key = ?1", [key])?;
    Ok(())
}

// ── prekeys ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct StoredPrekey {
    pub id: u32,
    pub private: Zeroizing<[u8; 32]>,
    pub pub_b64: String,
    pub sig_b64: Option<String>,
}

fn priv32(v: Vec<u8>) -> rusqlite::Result<Zeroizing<[u8; 32]>> {
    let v = Zeroizing::new(v);
    let arr: [u8; 32] = v.as_slice().try_into().map_err(|_| rusqlite::Error::InvalidColumnType(1, "priv".into(), rusqlite::types::Type::Blob))?;
    Ok(Zeroizing::new(arr))
}

pub fn put_prekey(c: &Connection, kind: &str, k: &StoredPrekey, now_ms: i64) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO prekeys (kind, id, priv, pub_b64, sig_b64, created_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![kind, k.id, &k.private[..], k.pub_b64, k.sig_b64, now_ms],
    )?;
    Ok(())
}

pub fn prekey(c: &Connection, kind: &str, id: u32) -> Result<Option<StoredPrekey>> {
    Ok(c.query_row_cached(
        "SELECT id, priv, pub_b64, sig_b64 FROM prekeys WHERE kind = ?1 AND id = ?2",
        params![kind, id],
        |r| Ok(StoredPrekey { id: r.get(0)?, private: priv32(r.get(1)?)?, pub_b64: r.get(2)?, sig_b64: r.get(3)? }),
    )
    .optional()?)
}

/// Signed prekeys, newest first — decrypt tries them in this order (an envelope wrapped to a
/// just-rotated-out SPK must still open).
pub fn signed_prekeys(c: &Connection) -> Result<Vec<StoredPrekey>> {
    let mut st = c.prepare("SELECT id, priv, pub_b64, sig_b64 FROM prekeys WHERE kind = 'spk' ORDER BY id DESC")?;
    let rows = st.query_map([], |r| Ok(StoredPrekey { id: r.get(0)?, private: priv32(r.get(1)?)?, pub_b64: r.get(2)?, sig_b64: r.get(3)? }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Ids of every one-time prekey private held (ascending).
pub fn otp_ids(c: &Connection) -> Result<Vec<u32>> {
    let mut st = c.prepare("SELECT id FROM prekeys WHERE kind = 'otp' ORDER BY id")?;
    let rows = st.query_map([], |r| r.get::<_, u32>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// When each held one-time prekey was created (ms; 0 = unknown), by id.
pub fn otp_created_ms(c: &Connection) -> Result<std::collections::HashMap<u32, i64>> {
    let mut st = c.prepare("SELECT id, created_ms FROM prekeys WHERE kind = 'otp'")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn delete_prekey(c: &Connection, kind: &str, id: u32) -> Result<()> {
    // Ids are never reused: deleting the highest one raises the floor `max_prekey_id` honours, so a pool that was consumed
    // down to nothing still numbers on from where it was (an id a sender or the server remembers must not name a new key).
    let floor_key = format!("prekey_floor:{kind}");
    let floor: u32 = meta_get(c, &floor_key)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    if id > floor { meta_set(c, &floor_key, &id.to_string())?; }
    c.execute("DELETE FROM prekeys WHERE kind = ?1 AND id = ?2", params![kind, id])?;
    Ok(())
}

/// Highest id ever issued for `kind`: the table's max, or a `meta` floor (`prekey_floor:<kind>`)
/// when ids were issued by a previous app (the React Native import) whose highest keys are
/// already consumed — rotation must keep numbering PAST them, never reuse an id the server saw.
pub fn max_prekey_id(c: &Connection, kind: &str) -> Result<u32> {
    let in_table: u32 = c.query_row_cached("SELECT COALESCE(MAX(id), 0) FROM prekeys WHERE kind = ?1", [kind], |r| r.get(0))?;
    let floor: u32 = meta_get(c, &format!("prekey_floor:{kind}"))?.and_then(|v| v.parse().ok()).unwrap_or(0);
    Ok(in_table.max(floor))
}

pub fn prekey_count(c: &Connection, kind: &str) -> Result<u32> {
    Ok(c.query_row_cached("SELECT count(*) FROM prekeys WHERE kind = ?1", [kind], |r| r.get(0))?)
}

// ── conversations ───────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub kind: String,
    pub title: Option<String>,
    pub other_user_id: Option<String>,
    pub created_at: String,
    pub last_order_at: Option<String>,
    /// Closed by the user at this time (hidden until a newer message), local only.
    pub hidden_at: Option<String>,
}

pub fn upsert_conversation(c: &Connection, v: &Conversation) -> Result<()> {
    c.execute(
        "INSERT INTO conversations (id, type, title, other_user_id, created_at, last_order_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET type = excluded.type, title = excluded.title,
             other_user_id = excluded.other_user_id",
        params![v.id, v.kind, v.title, v.other_user_id, v.created_at, v.last_order_at],
    )?;
    Ok(())
}

/// Make sure a conversation row exists for a message that arrived before the list was synced.
pub fn ensure_conversation(c: &Connection, id: &str, created_at: &str) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO conversations (id, type, created_at) VALUES (?1, 'unknown', ?2)",
        params![id, created_at],
    )?;
    Ok(())
}

pub fn conversation(c: &Connection, id: &str) -> Result<Option<Conversation>> {
    // A primary-key lookup (it used to read the whole table and `find`: every message into the open chat re-read every conversation row).
    let mut st = c.prepare_cached("SELECT id, type, title, other_user_id, created_at, last_order_at, hidden_at FROM conversations WHERE id = ?1")?;
    let mut rows = st.query_map([id], conversation_from_row)?;
    let found = rows.next().transpose()?;
    Ok(found)
}

fn conversation_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation { id: r.get(0)?, kind: r.get(1)?, title: r.get(2)?, other_user_id: r.get(3)?, created_at: r.get(4)?, last_order_at: r.get(5)?, hidden_at: r.get(6)? })
}

pub fn set_conversation_title(c: &Connection, id: &str, title: &str) -> Result<()> {
    c.execute("UPDATE conversations SET title = ?2 WHERE id = ?1", [id, title])?;
    Ok(())
}

pub fn conversations(c: &Connection) -> Result<Vec<Conversation>> {
    let mut st = c.prepare_cached(
        "SELECT id, type, title, other_user_id, created_at, last_order_at, hidden_at FROM conversations
         ORDER BY COALESCE(last_order_at, created_at) DESC",
    )?;
    let rows = st.query_map([], conversation_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Close chat: hide until a newer message arrives (`None` reopens it).
pub fn set_hidden(c: &Connection, id: &str, at: Option<&str>) -> Result<()> {
    c.execute("UPDATE conversations SET hidden_at = ?2 WHERE id = ?1", rusqlite::params![id, at])?;
    Ok(())
}

/// Every local trace of a conversation's messages (reactions, media rows, queued sends).
pub fn clear_history(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM reactions WHERE message_id IN (SELECT id FROM messages WHERE conversation_id = ?1)", [id])?;
    c.execute("DELETE FROM media WHERE conversation_id = ?1", [id])?;
    c.execute("DELETE FROM reaction_alerts WHERE conversation_id = ?1", [id])?;
    c.execute("DELETE FROM outbox WHERE conversation_id = ?1", [id])?;
    c.execute("DELETE FROM messages WHERE conversation_id = ?1", [id])?;
    Ok(())
}

/// The conversation and its history (after leaving a group).
pub fn delete_conversation(c: &Connection, id: &str) -> Result<()> {
    clear_history(c, id)?;
    c.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
    Ok(())
}

/// What is unread here: messages from others newer than the read marker (deleted rows and placeholders excluded) PLUS the DM
/// reaction alerts newer than it (each counts as one new message: [`add_reaction_alert`]).
pub fn unread_count(c: &Connection, conversation_id: &str, me: &str) -> Result<u32> {
    Ok(unread_message_count(c, conversation_id, me)? + reaction_alert_count(c, conversation_id, me)?)
}

/// Only the message rows of [`unread_count`] (a notification's lines are built from these; the reaction alerts add their own).
pub fn unread_message_count(c: &Connection, conversation_id: &str, me: &str) -> Result<u32> {
    Ok(c.query_row_cached(
        "SELECT COUNT(*) FROM messages m JOIN conversations v ON v.id = m.conversation_id
         WHERE m.conversation_id = ?1 AND m.deleted = 0 AND m.placeholder = 0
           AND m.kind <> 'call_key' -- a call bar is not an unread message (desktop's unread loop skips it; the ring is the alert)
           AND COALESCE(m.author_user_id, '') <> ?2 AND m.order_at > COALESCE(v.read_at, '')",
        rusqlite::params![conversation_id, me],
        |r| r.get(0),
    )?)
}

// ── DM reaction alerts ──────────────────────────────────────────────────────────────────

/// One reaction that made a 1:1 DM unread / rang (owner 2026-11-21).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionAlert {
    pub conversation_id: String,
    pub reactor_user_id: String,
    pub target_id: String,
    pub emoji: String,
    pub order_at: String,
}

/// Record an alerting reaction. `false` = this (reactor, message, emoji) already alerted once (never twice, even after a remove and
/// a re-add): nothing changes. A new one bumps the conversation's list order exactly like a new message does.
pub fn add_reaction_alert(c: &Connection, a: &ReactionAlert) -> Result<bool> {
    let n = c.execute(
        "INSERT OR IGNORE INTO reaction_alerts (conversation_id, reactor_user_id, target_id, emoji, order_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![a.conversation_id, a.reactor_user_id, a.target_id, a.emoji, a.order_at],
    )?;
    if n == 0 { return Ok(false); }
    c.execute(
        "UPDATE conversations SET last_order_at = ?2 WHERE id = ?1 AND (last_order_at IS NULL OR last_order_at < ?2)",
        params![a.conversation_id, a.order_at],
    )?;
    Ok(true)
}

/// Alerts from others newer than the read marker, oldest first.
pub fn unread_reaction_alerts(c: &Connection, conversation_id: &str, me: &str) -> Result<Vec<ReactionAlert>> {
    let mut st = c.prepare(
        "SELECT a.conversation_id, a.reactor_user_id, a.target_id, a.emoji, a.order_at FROM reaction_alerts a JOIN conversations v ON v.id = a.conversation_id
         WHERE a.conversation_id = ?1 AND a.reactor_user_id <> ?2 AND a.order_at > COALESCE(v.read_at, '') ORDER BY a.order_at, a.target_id, a.emoji",
    )?;
    let rows = st.query_map(params![conversation_id, me], |r| Ok(ReactionAlert { conversation_id: r.get(0)?, reactor_user_id: r.get(1)?, target_id: r.get(2)?, emoji: r.get(3)?, order_at: r.get(4)? }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn reaction_alert_count(c: &Connection, conversation_id: &str, me: &str) -> Result<u32> {
    Ok(c.query_row_cached(
        "SELECT COUNT(*) FROM reaction_alerts a JOIN conversations v ON v.id = a.conversation_id
         WHERE a.conversation_id = ?1 AND a.reactor_user_id <> ?2 AND a.order_at > COALESCE(v.read_at, '')",
        params![conversation_id, me], |r| r.get(0),
    )?)
}

/// The newest alert's time in a conversation (the read marker must be able to reach it).
pub fn newest_alert_at(c: &Connection, conversation_id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT MAX(order_at) FROM reaction_alerts WHERE conversation_id = ?1", [conversation_id], |r| r.get::<_, Option<String>>(0))?)
}

/// Has this person already put this reaction on this message (a duplicate add)?
pub fn reaction_exists(c: &Connection, message_id: &str, user_id: &str, emoji: &str) -> Result<bool> {
    Ok(c.query_row_cached("SELECT EXISTS (SELECT 1 FROM reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3)", params![message_id, user_id, emoji], |r| r.get(0))?)
}

/// A conversation's stored type and read marker (empty = never read / unknown), for the reaction rule.
pub fn conversation_type_and_read_at(c: &Connection, id: &str) -> Result<Option<(String, String)>> {
    Ok(c.query_row_cached("SELECT type, COALESCE(read_at, '') FROM conversations WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// perf-2: the conversations `take_notifications` has to build anything for, in ONE statement and in the list's own order. It used to ask,
/// per conversation, three things in turn (`unread_count`, the `notified_at:<id>` cursor, `newest_message`) after EVERY message the app saw.
/// A conversation qualifies when it has an unread message from someone else (same rule as [`unread_count`]) AND its notified cursor is
/// empty / missing, or its newest visible message is past the cursor (the perf-1 skip). Order and hidden rows are `conversations()`'s.
pub fn notify_candidates(c: &Connection, me: &str) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT v.id FROM conversations v
         WHERE (EXISTS (SELECT 1 FROM messages m WHERE m.conversation_id = v.id AND m.deleted = 0 AND m.placeholder = 0 AND m.kind <> 'call_key'
                         AND COALESCE(m.author_user_id, '') <> ?1 AND m.order_at > COALESCE(v.read_at, ''))
                OR EXISTS (SELECT 1 FROM reaction_alerts a WHERE a.conversation_id = v.id AND a.reactor_user_id <> ?1 AND a.order_at > COALESCE(v.read_at, '')))
           AND (COALESCE((SELECT value FROM meta WHERE key = 'notified_at:' || v.id), '') = ''
                OR (SELECT order_at FROM messages WHERE conversation_id = v.id AND deleted = 0 AND placeholder = 0 ORDER BY order_at DESC LIMIT 1) IS NULL
                OR (SELECT order_at FROM messages WHERE conversation_id = v.id AND deleted = 0 AND placeholder = 0 ORDER BY order_at DESC LIMIT 1)
                   > (SELECT value FROM meta WHERE key = 'notified_at:' || v.id)
                OR (SELECT MAX(order_at) FROM reaction_alerts WHERE conversation_id = v.id) > (SELECT value FROM meta WHERE key = 'notified_at:' || v.id))
         ORDER BY COALESCE(v.last_order_at, v.created_at) DESC",
    )?;
    let rows = st.query_map([me], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// perf-2: of the newest `window` visible messages of a conversation, the others' (non-placeholder, with an author, not `me`) as
/// (order_at, author), newest first: what `take_channel_notifications` needs to know whether anything past its cursor can exist,
/// without loading the rows' bodies.
pub fn newest_others_in_window(c: &Connection, conversation_id: &str, me: &str, window: u32) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare(
        "SELECT order_at, author_user_id FROM (
            SELECT order_at, id, author_user_id, placeholder FROM messages WHERE conversation_id = ?1 AND deleted = 0
            ORDER BY order_at DESC, id DESC LIMIT ?3)
         WHERE placeholder = 0 AND author_user_id IS NOT NULL AND author_user_id <> ?2 ORDER BY order_at DESC, id DESC",
    )?;
    let rows = st.query_map(params![conversation_id, me, window], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The text of every unread text message from others (same rules as `unread_count`), for
/// counting @mentions.
pub fn unread_texts(c: &Connection, conversation_id: &str, me: &str) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT m.body_text FROM messages m JOIN conversations v ON v.id = m.conversation_id
         WHERE m.conversation_id = ?1 AND m.deleted = 0 AND m.placeholder = 0 AND m.kind = 'text' AND m.body_text IS NOT NULL
           AND COALESCE(m.author_user_id, '') <> ?2 AND m.order_at > COALESCE(v.read_at, '')",
    )?;
    let rows = st.query_map(rusqlite::params![conversation_id, me], |r| r.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// How many unread text messages ping `me` (`<@u:me:…>`, @everyone, @here) — one indexed scan, no
/// message text crosses into Rust (the conversation list asks this for every chat on every refresh).
pub fn unread_mention_count(c: &Connection, conversation_id: &str, me: &str) -> Result<u32> {
    Ok(c.query_row_cached(
        "SELECT COUNT(*) FROM messages m JOIN conversations v ON v.id = m.conversation_id
         WHERE m.conversation_id = ?1 AND m.deleted = 0 AND m.placeholder = 0 AND m.kind = 'text' AND m.body_text IS NOT NULL
           AND COALESCE(m.author_user_id, '') <> ?2 AND m.order_at > COALESCE(v.read_at, '')
           AND (instr(m.body_text, '@everyone') > 0 OR instr(m.body_text, '@here') > 0 OR instr(m.body_text, '<@u:' || ?2 || ':') > 0)",
        rusqlite::params![conversation_id, me],
        |r| r.get(0),
    )?)
}

// ── the Messages list, ALL chats at once (speed lane) ───────────────────────────────────────────────
// Each statement below is the per-chat statement it replaces (`last_message`, `unread_message_count`, `reaction_alert_count`,
// `unread_mention_count`, `unread_texts`) with the conversation id taken from `conversations` instead of a bound parameter: same
// predicates, same index range per chat, so the answer for a chat is the one the per-chat call gives (parity-tested in cl-ffi).

/// What the list shows per chat besides the last message: unread rows, unread reaction alerts, and (no custom keywords) pinging unread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListCounts {
    pub unread_messages: u32,
    pub reaction_alerts: u32,
    pub mentions: u32,
}

impl ListCounts {
    /// `repo::unread_count`.
    pub fn unread(&self) -> u32 { self.unread_messages + self.reaction_alerts }
}

/// [`last_message`] of every conversation that has one: conversation id -> newest visible message.
pub fn last_messages_all(c: &Connection) -> Result<std::collections::HashMap<String, Message>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT {} FROM conversations v CROSS JOIN messages m ON m.id =
             (SELECT id FROM messages WHERE conversation_id = v.id AND deleted = 0 ORDER BY order_at DESC, id DESC LIMIT 1)",
        MESSAGE_COLS.split(", ").map(|x| format!("m.{x}")).collect::<Vec<_>>().join(", ")
    ))?;
    let rows = st.query_map([], message_row)?;
    let mut out = std::collections::HashMap::new();
    for m in rows { let m = m?; out.insert(m.conversation_id.clone(), m); }
    Ok(out)
}

/// [`unread_message_count`] + [`reaction_alert_count`] (+ [`unread_mention_count`] unless `with_mentions` is false) of every conversation.
pub fn list_counts_all(c: &Connection, me: &str, with_mentions: bool) -> Result<std::collections::HashMap<String, ListCounts>> {
    let mut st = c.prepare_cached(
        "SELECT v.id,
            (SELECT COUNT(*) FROM messages m
              WHERE m.conversation_id = v.id AND m.deleted = 0 AND m.placeholder = 0
                AND m.kind <> 'call_key'
                AND COALESCE(m.author_user_id, '') <> ?1 AND m.order_at > COALESCE(v.read_at, '')),
            (SELECT COUNT(*) FROM reaction_alerts a
              WHERE a.conversation_id = v.id AND a.reactor_user_id <> ?1 AND a.order_at > COALESCE(v.read_at, '')),
            CASE WHEN ?2 THEN (SELECT COUNT(*) FROM messages m
              WHERE m.conversation_id = v.id AND m.deleted = 0 AND m.placeholder = 0 AND m.kind = 'text' AND m.body_text IS NOT NULL
                AND COALESCE(m.author_user_id, '') <> ?1 AND m.order_at > COALESCE(v.read_at, '')
                AND (instr(m.body_text, '@everyone') > 0 OR instr(m.body_text, '@here') > 0 OR instr(m.body_text, '<@u:' || ?1 || ':') > 0))
            ELSE 0 END
         FROM conversations v",
    )?;
    let rows = st.query_map(params![me, with_mentions], |r| Ok((r.get::<_, String>(0)?, ListCounts { unread_messages: r.get(1)?, reaction_alerts: r.get(2)?, mentions: r.get(3)? })))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// [`unread_texts`] of every conversation (custom keywords are set, so the text has to be looked at): (conversation id, text).
pub fn unread_texts_all(c: &Connection, me: &str) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare_cached(
        "SELECT v.id, m.body_text FROM conversations v CROSS JOIN messages m ON m.conversation_id = v.id
         WHERE m.deleted = 0 AND m.placeholder = 0 AND m.kind = 'text' AND m.body_text IS NOT NULL
           AND COALESCE(m.author_user_id, '') <> ?1 AND m.order_at > COALESCE(v.read_at, '')",
    )?;
    let rows = st.query_map([me], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every `meta` row whose key starts with `prefix` (a range scan on the primary key, not a LIKE): key -> value.
pub fn meta_map_with_prefix(c: &Connection, prefix: &str) -> Result<std::collections::HashMap<String, String>> {
    // The end of the range is the prefix with its last byte bumped (every prefix used here ends in an ASCII char below 0x7f).
    let mut end = prefix.to_owned();
    let last = end.pop().map(|ch| char::from_u32(ch as u32 + 1).unwrap_or(ch));
    if let Some(l) = last { end.push(l); }
    let mut st = c.prepare_cached("SELECT key, value FROM meta WHERE key >= ?1 AND key < ?2")?;
    let rows = st.query_map([prefix, end.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// [`user_name`] for each of these ids (ids with no row, or no name, are absent).
pub fn user_names_for(c: &Connection, ids: &[&str]) -> Result<std::collections::HashMap<String, String>> {
    let mut out = std::collections::HashMap::new();
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut st = c.prepare(&format!("SELECT id, COALESCE(display_name, username) FROM users WHERE id IN ({marks})"))?;
        let rows = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        for r in rows { let (id, n) = r?; if let Some(n) = n { out.insert(id, n); } }
    }
    Ok(out)
}

/// Moves the read marker forward to `at` (never back); returns whether it moved.
pub fn advance_read(c: &Connection, conversation_id: &str, at: &str) -> Result<bool> {
    Ok(c.execute("UPDATE conversations SET read_at = ?2 WHERE id = ?1 AND COALESCE(read_at, '') < ?2", [conversation_id, at])? > 0)
}

/// The newest message's id and order_at in a conversation.
pub fn newest_message(c: &Connection, conversation_id: &str) -> Result<Option<(String, String)>> {
    Ok(c.query_row_cached(
        "SELECT id, order_at FROM messages WHERE conversation_id = ?1 AND deleted = 0 AND placeholder = 0 ORDER BY order_at DESC LIMIT 1",
        [conversation_id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?)
}

/// Moves the read marker to the newest message; returns whether it moved.
pub fn mark_read(c: &Connection, conversation_id: &str) -> Result<bool> {
    // The newest of the messages and the DM reaction alerts: reading the chat reads both.
    const NEWEST: &str = "(SELECT MAX(t) FROM (SELECT MAX(order_at) AS t FROM messages WHERE conversation_id = ?1 UNION ALL SELECT MAX(order_at) FROM reaction_alerts WHERE conversation_id = ?1))";
    Ok(c.execute(
        &format!("UPDATE conversations SET read_at = {NEWEST} WHERE id = ?1 AND COALESCE(read_at, '') < COALESCE({NEWEST}, '')"),
        [conversation_id],
    )? > 0)
}

// ── messages ────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub author_user_id: Option<String>,
    pub author_device_id: Option<String>,
    pub kind: String,
    pub content_json: String,
    pub body_text: Option<String>,
    pub sent_at: String,
    pub order_at: String,
    /// `pending` | `sent` | `failed` | `received`.
    pub status: String,
    pub edited_at: Option<String>,
    pub deleted: bool,
    /// A stand-in for a message that could not be shown (undecryptable, unverified sender).
    pub placeholder: bool,
    /// Save for me: local only, exempt from the retention sweep. Never leaves the device
    /// except in the user's own encrypted backups.
    pub saved: bool,
    pub reply_to_id: Option<String>,
}

const MESSAGE_COLS: &str =
    "id, conversation_id, author_user_id, author_device_id, kind, content_json, body_text, sent_at, order_at, status, edited_at, deleted, placeholder, saved, reply_to_id";

fn message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: r.get(0)?,
        conversation_id: r.get(1)?,
        author_user_id: r.get(2)?,
        author_device_id: r.get(3)?,
        kind: r.get(4)?,
        content_json: r.get(5)?,
        body_text: r.get(6)?,
        sent_at: r.get(7)?,
        order_at: r.get(8)?,
        status: r.get(9)?,
        edited_at: r.get(10)?,
        deleted: r.get(11)?,
        placeholder: r.get(12)?,
        saved: r.get(13)?,
        reply_to_id: r.get(14)?,
    })
}

/// What `heal_placeholder_near` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heal {
    /// This placeholder row was the same message and was removed.
    Healed(String),
    /// No eligible placeholder within the window.
    NoCandidate,
    /// A real, readable message already occupies the window (the imported row may be a duplicate of it, and any placeholder
    /// near it may belong to a different message): nothing was touched.
    Occupied,
}

/// Meta key: how many placeholders history imports have replaced (persisted audit record; diagnostics surface it).
pub const HEALED_COUNT_KEY: &str = "placeholders_healed";

const HEAL_REAL_SQL: &str = "SELECT order_at FROM messages WHERE conversation_id = ?1 AND order_at >= ?2 AND order_at < ?3 AND placeholder = 0 AND id != ?4";
const HEAL_PLACEHOLDER_SQL: &str = "SELECT id, order_at FROM messages WHERE conversation_id = ?1 AND order_at >= ?2 AND order_at < ?3 AND placeholder = 1 AND id LIKE 'ph:%' AND json_extract(content_json, '$.reason') IN ('undecryptable', 'malformed')";

/// SQLite's query plans for the two statements `heal_placeholder_near` runs (a test asserts both are index range scans,
/// not conversation scans).
pub fn heal_query_plans(c: &Connection) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let plan = |sql: &str, n: usize| -> Result<String> {
        let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let all: [&dyn rusqlite::ToSql; 4] = [&"c", &"2026-01", &"2026-02", &"x"];
        let rows: Vec<String> = st.query_map(&all[..n], |r| r.get::<_, String>(3))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows.join(" | "))
    };
    out.push(plan(HEAL_REAL_SQL, 4)?);
    out.push(plan(HEAL_PLACEHOLDER_SQL, 3)?);
    Ok(out)
}

/// A real message just arrived by another route (history transfer / backup restore) for a conversation that holds a
/// "couldn't decrypt" row from the live relay: the placeholder nearest in server time (within `window_ms`) is the same
/// message, so it is removed. Conservative by construction:
///  * only placeholders whose reason is `undecryptable` / `malformed` (never `unverified` = sender claim rejected, or `invalid`:
///    tamper / impersonation evidence);
///  * nothing is healed when another real message (not `imported_id`) already sits in the window: then the imported row may be
///    a duplicate of that readable message and the nearby placeholder a DIFFERENT message that still never arrived;
///  * at most one placeholder per call; every heal is counted in `meta[placeholders_healed]`.
/// Index-assisted: both lookups are range scans on `(conversation_id, order_at)` (the second on the partial index
/// `messages_placeholders`), so the cost does not grow with the length of the conversation.
pub fn heal_placeholder_near(c: &Connection, conversation_id: &str, at_ms: i64, window_ms: i64, imported_id: &str) -> Result<Heal> {
    // order_at is ISO-8601 UTC, so it sorts lexicographically. The bounds are second-granular prefixes widened by a second on
    // each side (a stored stamp may lack millis); the exact window is applied on the parsed time below.
    let lo = (at_ms - window_ms).div_euclid(1000) - 1;
    let hi = (at_ms + window_ms).div_euclid(1000) + 2;
    let (lo, hi) = (iso_prefix(lo), iso_prefix(hi));
    let near = |at: &str| cl_crypto_time_ms(at).is_some_and(|t| (t - at_ms).abs() <= window_ms);
    let mut real = c.prepare_cached(HEAL_REAL_SQL)?;
    let occupied = real.query_map(params![conversation_id, lo, hi, imported_id], |r| r.get::<_, String>(0))?
        .filter_map(|r| r.ok()).any(|at| near(&at));
    if occupied { return Ok(Heal::Occupied); }
    let mut st = c.prepare_cached(HEAL_PLACEHOLDER_SQL)?;
    let rows: Vec<(String, String)> = st.query_map(params![conversation_id, lo, hi], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let best = rows.into_iter()
        .filter_map(|(id, at)| cl_crypto_time_ms(&at).map(|t| ((t - at_ms).abs(), id)))
        .filter(|(d, _)| *d <= window_ms)
        .min_by_key(|(d, _)| *d);
    let Some((_, id)) = best else { return Ok(Heal::NoCandidate) };
    c.execute("DELETE FROM messages WHERE id = ?1", [&id])?;
    let n: u64 = meta_get(c, HEALED_COUNT_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    meta_set(c, HEALED_COUNT_KEY, &(n + 1).to_string())?;
    Ok(Heal::Healed(id))
}

/// `YYYY-MM-DDTHH:MM:SS` for epoch seconds (sorts against stored ISO stamps; no millis, no zone).
fn iso_prefix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil from days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3_600, rem / 60 % 60, rem % 60)
}

fn cl_crypto_time_ms(iso: &str) -> Option<i64> {
    chrono_like(iso)
}

/// `YYYY-MM-DDTHH:MM:SS(.mmm)Z` to epoch ms (the only format this store writes).
fn chrono_like(iso: &str) -> Option<i64> {
    let b = iso.as_bytes();
    if b.len() < 19 { return None; }
    let n = |a: usize, z: usize| iso.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let ms = if b.len() > 20 && b[19] == b'.' { iso.get(20..23).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) } else { 0 };
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + se * 1000 + ms)
}

/// Insert a message. An existing REAL row with the same id wins (a re-pull is a no-op); an
/// existing placeholder is replaced by the real message. Returns true when a row was written.
pub fn insert_message(c: &Connection, m: &Message) -> Result<bool> {
    if let Some((existing_placeholder, existing_conversation)) = c
        .query_row("SELECT placeholder, conversation_id FROM messages WHERE id = ?1", [&m.id], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, String>(1)?)))
        .optional()?
    {
        // A real row wins; a placeholder is replaced only by a row of its OWN conversation (an id a sender picked must not
        // erase another conversation's evidence placeholder); and one placeholder never replaces another row.
        if !existing_placeholder || m.placeholder || existing_conversation != m.conversation_id {
            return Ok(false);
        }
        c.execute("DELETE FROM messages WHERE id = ?1", [&m.id])?;
    }
    c.execute(
        &format!("INSERT INTO messages ({MESSAGE_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)"),
        params![
            m.id, m.conversation_id, m.author_user_id, m.author_device_id, m.kind, m.content_json, m.body_text,
            m.sent_at, m.order_at, m.status, m.edited_at, m.deleted, m.placeholder, m.saved, m.reply_to_id
        ],
    )?;
    c.execute(
        "UPDATE conversations SET last_order_at = ?2 WHERE id = ?1 AND (last_order_at IS NULL OR last_order_at < ?2)",
        params![m.conversation_id, m.order_at],
    )?;
    Ok(true)
}

pub fn message(c: &Connection, id: &str) -> Result<Option<Message>> {
    Ok(c.query_row_cached(&format!("SELECT {MESSAGE_COLS} FROM messages WHERE id = ?1"), [id], message_row).optional()?)
}

/// The message a `reply_to_id` points at, within ONE conversation (a reply never quotes another
/// chat). The reference is whatever the replier's client held for the original: our local row id
/// (a `client_msg_id` or envelope id), a channel row's SERVER id (desktop replies to a channel
/// message by its server id), or the `client_msg_id` inside the content (desktop's own fallback,
/// for a row stored under a different envelope id). Deleted rows are returned (callers show
/// "deleted"); an exact id match wins over the looser ones.
pub fn resolve_reply_target(c: &Connection, conversation_id: &str, reference: &str) -> Result<Option<Message>> {
    if reference.is_empty() { return Ok(None); }
    let cols = MESSAGE_COLS;
    // Two point lookups (primary key, then the server_id index), id first as before. The single `id = ?2 OR server_id = ?2` form made
    // SQLite walk the whole conversation through messages_by_conversation (EXPLAIN QUERY PLAN, tests/explain_plans.rs): O(messages) per call.
    for col in ["id", "server_id"] {
        if let Some(m) = c.query_row_cached(
            &format!("SELECT {cols} FROM messages WHERE {col} = ?2 AND conversation_id = ?1 LIMIT 1"),
            [conversation_id, reference], message_row,
        ).optional()? {
            return Ok(Some(m));
        }
    }
    // Looser: the client_msg_id carried inside the content. Only valid JSON is probed (an
    // unguarded json_extract on a malformed row would fail the whole query).
    Ok(c.query_row_cached(
        &format!("SELECT {cols} FROM messages WHERE conversation_id = ?1 AND json_valid(content_json) AND json_extract(content_json, '$.client_msg_id') = ?2 LIMIT 1"),
        [conversation_id, reference], message_row,
    ).optional()?)
}

/// The newest `limit` messages of a conversation, oldest first. Deleted messages are left out:
/// desktop removes them from the feed (no tombstone).
/// The newest live `pro_gift` message that carries `gift_id`: `(message id, conversation id)`. The gift list uses it to take
/// a tap on an unopened gift to the card in the chat (where it is accepted).
pub fn gift_message(c: &Connection, gift_id: &str) -> Result<Option<(String, String)>> {
    Ok(c.query_row_cached(
        "SELECT id, conversation_id FROM messages WHERE kind = 'pro_gift' AND deleted = 0 AND placeholder = 0 AND json_extract(content_json, '$.gift_id') = ?1 ORDER BY order_at DESC LIMIT 1",
        [gift_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

pub fn messages(c: &Connection, conversation_id: &str, limit: u32) -> Result<Vec<Message>> {
    messages_before(c, conversation_id, None, limit)
}

/// Tag a stored channel row with the server's message id.
pub fn set_server_id(c: &Connection, id: &str, server_id: &str) -> Result<()> {
    c.execute("UPDATE messages SET server_id = ?2 WHERE id = ?1", [id, server_id])?;
    Ok(())
}

/// Franking evidence kept beside a received message (JSON); an edit replaces it.
pub fn set_franking(c: &Connection, message_id: &str, json: Option<&str>) -> Result<()> {
    match json {
        Some(j) => { c.execute("INSERT OR REPLACE INTO message_franking (message_id, json) VALUES (?1, ?2)", [message_id, j])?; }
        None => { c.execute("DELETE FROM message_franking WHERE message_id = ?1", [message_id])?; }
    }
    Ok(())
}

pub fn franking(c: &Connection, message_id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT json FROM message_franking WHERE message_id = ?1", [message_id], |r| r.get::<_, String>(0)).optional()?)
}

pub fn server_id_of(c: &Connection, id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT server_id FROM messages WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0)).optional()?.flatten())
}

/// A channel action's target: the content's client_msg_id, or the server row id.
pub fn resolve_target(c: &Connection, conversation_id: &str, target: &str) -> Result<Option<String>> {
    // The same three shapes a reply's reference can take (docs/handoff/reply-quote.md): local row id, server row id, or the
    // `client_msg_id` inside the content (a row stored under a different id). Exact id / server id win.
    Ok(resolve_reply_target(c, conversation_id, target)?.map(|m| m.id))
}

/// Drop a channel row by its server id (a tombstone in history).
pub fn remove_by_server_id(c: &Connection, conversation_id: &str, server_id: &str) -> Result<bool> {
    let id: Option<String> = c.query_row_cached("SELECT id FROM messages WHERE conversation_id = ?1 AND server_id = ?2", [conversation_id, server_id], |r| r.get(0)).optional()?;
    if let Some(id) = id {
        c.execute("DELETE FROM reactions WHERE message_id = ?1", [&id])?;
        c.execute("DELETE FROM messages WHERE id = ?1", [&id])?;
        return Ok(true);
    }
    Ok(false)
}

/// Drop the "couldn't decrypt" placeholder stored for a channel row's SERVER id, and only a placeholder (key-parity: an
/// edit / delete / reaction that could not be decrypted was stored as a placeholder under its own id; once it decrypts it is
/// applied and, like every action envelope, must not stay in the thread). A real row is never touched.
pub fn remove_placeholder_by_server_id(c: &Connection, conversation_id: &str, server_id: &str) -> Result<bool> {
    let n = c.execute("DELETE FROM messages WHERE conversation_id = ?1 AND server_id = ?2 AND placeholder = 1", [conversation_id, server_id])?;
    Ok(n > 0)
}

/// An edit whose target is a "couldn't decrypt" placeholder of the same author: the edit carries the message's complete new
/// text, so it BECOMES the message (desktop `editedContent`: a placeholder target yields a plain text row).
pub fn upgrade_placeholder_with_edit(c: &Connection, conversation_id: &str, target_id: &str, author_user_id: &str, new_content_json: &str, body: &str, at: &str) -> Result<bool> {
    let n = c.execute(
        "UPDATE messages SET kind = 'text', content_json = ?4, body_text = ?5, edited_at = ?6, placeholder = 0
         WHERE id = ?1 AND conversation_id = ?2 AND author_user_id = ?3 AND deleted = 0 AND placeholder = 1",
        params![target_id, conversation_id, author_user_id, new_content_json, body, at],
    )?;
    Ok(n > 0)
}

/// Every placeholder of a conversation that has a server id: (local id, server id, order_at).
pub fn placeholder_refs(c: &Connection, conversation_id: &str) -> Result<Vec<(String, String, String)>> {
    let mut st = c.prepare("SELECT id, server_id, order_at FROM messages WHERE conversation_id = ?1 AND placeholder = 1 AND server_id IS NOT NULL")?;
    let rows = st.query_map([conversation_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

/// The newest visible message of a conversation (for the list's preview line).
pub fn last_message(c: &Connection, conversation_id: &str) -> Result<Option<Message>> {
    // One row straight off the (conversation_id, order_at, id) index, newest first: no sub-select, no second sort, and a cached statement
    // (the conversation list runs this once per chat on every refresh; it used to re-parse a two-level query each time).
    let mut st = c.prepare_cached(&format!(
        "SELECT {MESSAGE_COLS} FROM messages WHERE conversation_id = ?1 AND deleted = 0 ORDER BY order_at DESC, id DESC LIMIT 1"
    ))?;
    let mut rows = st.query_map(params![conversation_id], message_row)?;
    let m = rows.next().transpose()?;
    Ok(m)
}

/// One page of history: the `limit` messages before `before_order_at` (or the newest), oldest first.
pub fn messages_before(c: &Connection, conversation_id: &str, before_order_at: Option<&str>, limit: u32) -> Result<Vec<Message>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT * FROM (SELECT {MESSAGE_COLS} FROM messages WHERE conversation_id = ?1 AND deleted = 0
             AND (?3 IS NULL OR order_at < ?3)
         ORDER BY order_at DESC, id DESC LIMIT ?2) ORDER BY order_at ASC, id ASC"
    ))?;
    let rows = st.query_map(params![conversation_id, limit, before_order_at], message_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Newest-first scan of a conversation's real (non-placeholder, non-deleted) rows whose `body_text` satisfies `matches`, stopping after
/// `limit` hits. Streams the cursor: a row is only turned into a [`Message`] when it matches, so searching a 50k-message chat no longer
/// materialises every row (with its `content_json`) before filtering, and a query with 200 recent hits reads a few pages, not the table.
/// Same rows, same order as `messages_before(.., None, u32::MAX)` reversed and filtered.
pub fn search_newest_first(c: &Connection, conversation_id: &str, limit: usize, matches: &dyn Fn(&str) -> bool) -> Result<Vec<Message>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT {MESSAGE_COLS} FROM messages WHERE conversation_id = ?1 AND deleted = 0 ORDER BY order_at DESC, id DESC"
    ))?;
    let mut rows = st.query(params![conversation_id])?;
    let mut out = Vec::new();
    while out.len() < limit {
        let Some(r) = rows.next()? else { break };
        if r.get::<_, bool>(12)? { continue; }
        let hit = r.get_ref(6)?.as_str_or_null().map_err(|e| rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e)))?.is_some_and(|t| matches(t));
        if hit { out.push(message_row(r)?); }
    }
    Ok(out)
}

/// perf-2: [`messages_before`] plus each row's `unsaved_at` (only rows that have one) from the SAME statement. The page read used to follow
/// with `unsaved_at_for(ids)`, a second pass of one primary-key lookup per row over the same table (on SQLCipher every page touched is decrypted).
pub fn messages_before_with_unsaved(c: &Connection, conversation_id: &str, before_order_at: Option<&str>, limit: u32) -> Result<(Vec<Message>, std::collections::HashMap<String, i64>)> {
    let mut st = c.prepare_cached(&format!(
        "SELECT * FROM (SELECT {MESSAGE_COLS}, unsaved_at FROM messages WHERE conversation_id = ?1 AND deleted = 0
             AND (?3 IS NULL OR order_at < ?3)
         ORDER BY order_at DESC, id DESC LIMIT ?2) ORDER BY order_at ASC, id ASC"
    ))?;
    let mut unsaved = std::collections::HashMap::new();
    let rows = st.query_map(params![conversation_id, limit, before_order_at], |r| {
        let m = message_row(r)?;
        if let Some(at) = r.get::<_, Option<i64>>(15)? { unsaved.insert(m.id.clone(), at); }
        Ok(m)
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((rows, unsaved))
}

/// Save / unsave. Taking a save off records when (`unsaved_at`), which starts the 24 h grace.
pub fn set_saved(c: &Connection, id: &str, saved: bool, now_ms: i64) -> Result<()> {
    if saved {
        c.execute("UPDATE messages SET saved = 1, unsaved_at = NULL WHERE id = ?1", params![id])?;
    } else {
        c.execute("UPDATE messages SET saved = 0, unsaved_at = ?2 WHERE id = ?1", params![id, now_ms])?;
    }
    Ok(())
}

pub fn unsaved_at(c: &Connection, id: &str) -> Result<Option<i64>> {
    Ok(c.query_row_cached("SELECT unsaved_at FROM messages WHERE id = ?1", [id], |r| r.get::<_, Option<i64>>(0)).optional()?.flatten())
}

/// One row the retention sweep considers.
pub struct SweepRow {
    pub id: String,
    pub conversation_id: String,
    pub kind: String,
    pub content_json: String,
    pub sent_at: String,
    pub order_at: String,
    pub saved: bool,
    pub unsaved_at: Option<i64>,
    pub server_id: Option<String>,
}

/// Rows old enough that some retention window could have passed: settled (not pending or
/// failed), not deleted, received before `older_than` (ISO). Saved rows are included so their
/// state can be reported, but the sweep never removes one.
pub fn sweep_candidates(c: &Connection, conversation_id: Option<&str>, older_than: &str) -> Result<Vec<SweepRow>> {
    let mut st = c.prepare(
        // `saved` also counts a channel "Save for me" (own-device sync): another device's save of
        // a row this device holds keeps it, exactly like a save made here.
        "SELECT id, conversation_id, kind, content_json, sent_at, order_at,
                (saved OR EXISTS (SELECT 1 FROM channel_saves cs WHERE cs.saved = 1 AND cs.channel_id = messages.conversation_id
                                  AND (cs.message_id = messages.id OR cs.message_id = messages.server_id))),
                unsaved_at, server_id FROM messages
         WHERE deleted = 0 AND status NOT IN ('pending', 'failed') AND order_at < ?1
           AND (?2 IS NULL OR conversation_id = ?2)",
    )?;
    let rows = st.query_map(params![older_than, conversation_id], |r| {
        Ok(SweepRow {
            id: r.get(0)?, conversation_id: r.get(1)?, kind: r.get(2)?, content_json: r.get(3)?, sent_at: r.get(4)?,
            order_at: r.get(5)?, saved: r.get(6)?, unsaved_at: r.get(7)?, server_id: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Remember a channel row the sweep removed (its client id and its server id).
pub fn mark_purged(c: &Connection, conversation_id: &str, id: &str) -> Result<()> {
    c.execute("INSERT OR IGNORE INTO purged (conversation_id, id) VALUES (?1, ?2)", [conversation_id, id])?;
    Ok(())
}

/// Lift a retention tombstone (the message is wanted again: it was pinned / saved on the server after this device purged it).
pub fn unmark_purged(c: &Connection, conversation_id: &str, id: &str) -> Result<()> {
    c.execute("DELETE FROM purged WHERE conversation_id = ?1 AND id = ?2", [conversation_id, id])?;
    Ok(())
}

pub fn is_purged(c: &Connection, conversation_id: &str, id: &str) -> Result<bool> {
    Ok(c.query_row_cached("SELECT 1 FROM purged WHERE conversation_id = ?1 AND id = ?2", [conversation_id, id], |_| Ok(())).optional()?.is_some())
}

/// Per conversation: (messages, bytes of content + text) for Settings → Storage.
pub fn message_stats(c: &Connection) -> Result<Vec<(String, u32, u64)>> {
    let mut st = c.prepare(
        "SELECT conversation_id, COUNT(*), COALESCE(SUM(length(content_json) + length(COALESCE(body_text, ''))), 0)
         FROM messages WHERE placeholder = 0 AND deleted = 0 GROUP BY conversation_id")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?, r.get::<_, i64>(2)? as u64)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One attachment row for the storage cards: what the device holds is decided by `state` and the
/// file on disk, NEVER by `byte_size` alone (that number comes from the sender's message).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaStat {
    pub conversation_id: String,
    pub attachment_id: String,
    pub state: String,
    /// The size the sender DECLARED (or, for an own upload, this device measured).
    pub declared: i64,
}

/// Attachment rows, optionally of one conversation; `live_only` skips rows whose message is deleted.
pub fn media_rows(c: &Connection, conversation_id: Option<&str>, live_only: bool) -> Result<Vec<MediaStat>> {
    let mut st = c.prepare(
        "SELECT m.conversation_id, m.attachment_id, m.state, m.byte_size FROM media m
         LEFT JOIN messages x ON x.id = m.message_id
         WHERE (?1 IS NULL OR m.conversation_id = ?1) AND (?2 = 0 OR COALESCE(x.deleted, 0) = 0)")?;
    let rows = st.query_map(params![conversation_id, live_only as i64], |r| Ok(MediaStat {
        conversation_id: r.get(0)?, attachment_id: r.get(1)?, state: r.get(2)?, declared: r.get(3)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether any row of this conversation is still stored.
pub fn has_messages(c: &Connection, conversation_id: &str) -> Result<bool> {
    Ok(c.query_row_cached("SELECT 1 FROM messages WHERE conversation_id = ?1 LIMIT 1", [conversation_id], |_| Ok(())).optional()?.is_some())
}

/// Remove an expired row with its reactions and attachment record.
pub fn purge_message(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM reactions WHERE message_id = ?1", [id])?;
    c.execute("DELETE FROM media WHERE message_id = ?1", [id])?;
    c.execute("DELETE FROM messages WHERE id = ?1", [id])?;
    Ok(())
}

/// The conversation's type (`dm` / `group`), or None for a server channel (not in this table).
pub fn conversation_type(c: &Connection, id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT type FROM conversations WHERE id = ?1", [id], |r| r.get(0)).optional()?)
}

/// Remove a message row outright (Discard on a failed send).
pub fn remove_message(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM messages WHERE id = ?1", [id])?;
    c.execute("DELETE FROM reactions WHERE message_id = ?1", [id])?;
    Ok(())
}

// ── users (display names) ───────────────────────────────────────────────────────────────

pub fn upsert_user(c: &Connection, id: &str, username: Option<&str>, display_name: Option<&str>) -> Result<()> {
    c.execute(
        "INSERT INTO users (id, username, display_name) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET username = COALESCE(excluded.username, users.username),
             display_name = COALESCE(excluded.display_name, users.display_name)",
        params![id, username, display_name],
    )?;
    Ok(())
}

/// The user's avatar attachment id (`None` clears it: they removed their picture).
pub fn set_user_avatar(c: &Connection, id: &str, avatar_id: Option<&str>) -> Result<()> {
    c.execute(
        "INSERT INTO users (id, avatar_id) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET avatar_id = excluded.avatar_id",
        params![id, avatar_id],
    )?;
    Ok(())
}

pub fn user_avatar(c: &Connection, id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT avatar_id FROM users WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

/// The best name to show for a user: display name, then username.
pub fn user_name(c: &Connection, id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached("SELECT COALESCE(display_name, username) FROM users WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

/// Every name this device knows for a person (display name and username): what an imported author's name must not pass for
/// (desktop `importCollisionNames`).
pub fn all_user_names(c: &Connection) -> Result<Vec<String>> {
    let mut st = c.prepare("SELECT display_name, username FROM users")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (d, u) = r?;
        out.extend(d.into_iter().chain(u).filter(|n| !n.is_empty()));
    }
    Ok(out)
}

// ── import marks (Discord import; migration 18) ─────────────────────────────────────────

/// The SERVER's mark of one channel row: which import posted it, the imported author it is attributed to, and the
/// Cipherline user who claimed that author.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImportMarkRow {
    pub import_id: String,
    pub author_id: String,
    pub claimed_user_id: Option<String>,
}

/// Record (or refresh) the mark of a channel row, by its SERVER id.
pub fn set_import_mark(c: &Connection, server_id: &str, conversation_id: &str, m: &ImportMarkRow) -> Result<()> {
    c.execute(
        "INSERT INTO message_import (server_id, conversation_id, import_id, author_id, claimed_user_id) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(server_id) DO UPDATE SET import_id = excluded.import_id, author_id = excluded.author_id, claimed_user_id = excluded.claimed_user_id",
        params![server_id, conversation_id, m.import_id, m.author_id, m.claimed_user_id],
    )?;
    Ok(())
}

/// A page read re-serves the row's CURRENT claim: keep an already-stored mark in step (no mark is created here).
pub fn refresh_import_claim(c: &Connection, server_id: &str, claimed: Option<&str>) -> Result<()> {
    c.execute("UPDATE message_import SET claimed_user_id = ?2 WHERE server_id = ?1 AND claimed_user_id IS NOT ?2", params![server_id, claimed])?;
    Ok(())
}

/// The marks of these LOCAL message ids (a row without one is not imported).
pub fn import_marks_for(c: &Connection, ids: &[&str]) -> Result<std::collections::HashMap<String, ImportMarkRow>> {
    let mut out = std::collections::HashMap::new();
    if ids.is_empty() { return Ok(out); }
    let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!("SELECT m.id, i.import_id, i.author_id, i.claimed_user_id FROM messages m JOIN message_import i ON i.server_id = m.server_id WHERE m.id IN ({marks})");
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(ids.iter()), |r| Ok((r.get::<_, String>(0)?, ImportMarkRow { import_id: r.get(1)?, author_id: r.get(2)?, claimed_user_id: r.get(3)? })))?;
    for r in rows { let (id, m) = r?; out.insert(id, m); }
    Ok(out)
}

/// An imported author was claimed (`Some(user)`) or released (`None`): every cached row of that author follows. The
/// conversations whose rows changed.
pub fn set_author_claim(c: &Connection, author_id: &str, claimed: Option<&str>) -> Result<Vec<String>> {
    let mut st = c.prepare("SELECT DISTINCT conversation_id FROM message_import WHERE author_id = ?1")?;
    let convs: Vec<String> = st.query_map([author_id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
    c.execute("UPDATE message_import SET claimed_user_id = ?2 WHERE author_id = ?1", params![author_id, claimed])?;
    Ok(convs)
}

/// Drop every cached row of an import (`import_id`) or of one imported author (`author_id`), in `conversation_id` when given.
/// The conversations touched. (The import's own removal: cancel-and-delete, a takedown; or the claimant deleting their rows.)
pub fn delete_imported_rows(c: &Connection, import_id: Option<&str>, author_id: Option<&str>, conversation_id: Option<&str>) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT m.id, m.conversation_id FROM message_import i JOIN messages m ON m.server_id = i.server_id
          WHERE (?1 IS NOT NULL AND i.import_id = ?1) OR (?2 IS NOT NULL AND i.author_id = ?2)")?;
    let found: Vec<(String, String)> = st.query_map(params![import_id, author_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    let mut convs = Vec::new();
    for (id, conv) in found {
        if conversation_id.is_some_and(|only| only != conv) { continue; }
        c.execute("DELETE FROM reactions WHERE message_id = ?1", [&id])?;
        c.execute("DELETE FROM messages WHERE id = ?1", [&id])?;
        if !convs.contains(&conv) { convs.push(conv); }
    }
    Ok(convs)
}

pub fn set_message_status(c: &Connection, id: &str, status: &str, order_at: Option<&str>) -> Result<()> {
    match order_at {
        Some(o) => c.execute("UPDATE messages SET status = ?2, order_at = ?3 WHERE id = ?1", params![id, status, o])?,
        None => c.execute("UPDATE messages SET status = ?2 WHERE id = ?1", params![id, status])?,
    };
    Ok(())
}

/// Apply an edit. Only the original author, in the same conversation, may edit; returns
/// whether it applied.
pub fn apply_edit(c: &Connection, conversation_id: &str, target_id: &str, author_user_id: &str, new_content_json: &str, body: &str, at: &str) -> Result<bool> {
    let n = c.execute(
        "UPDATE messages SET content_json = ?4, body_text = ?5, edited_at = ?6
         WHERE id = ?1 AND conversation_id = ?2 AND author_user_id = ?3 AND deleted = 0 AND placeholder = 0",
        params![target_id, conversation_id, author_user_id, new_content_json, body, at],
    )?;
    Ok(n > 0)
}

/// [`apply_edit`] for an embeds-only edit (a late link preview, link-embeds `isEmbedsOnlyEdit`): the new content, and the
/// message's "(edited)" mark left exactly as it was.
pub fn apply_edit_unmarked(c: &Connection, conversation_id: &str, target_id: &str, author_user_id: &str, new_content_json: &str, body: &str) -> Result<bool> {
    let n = c.execute(
        "UPDATE messages SET content_json = ?4, body_text = ?5
         WHERE id = ?1 AND conversation_id = ?2 AND author_user_id = ?3 AND deleted = 0 AND placeholder = 0",
        params![target_id, conversation_id, author_user_id, new_content_json, body],
    )?;
    Ok(n > 0)
}

/// Apply a delete (tombstone). Same authorship rule as edits.
pub fn apply_delete(c: &Connection, conversation_id: &str, target_id: &str, author_user_id: &str) -> Result<bool> {
    let n = c.execute(
        "UPDATE messages SET deleted = 1, body_text = NULL, content_json = '{}'
         WHERE id = ?1 AND conversation_id = ?2 AND author_user_id = ?3",
        params![target_id, conversation_id, author_user_id],
    )?;
    // Only the author's delete takes the reactions with it (I-06): a member who merely knows the id changes nothing.
    if n > 0 {
        c.execute("DELETE FROM reactions WHERE message_id = ?1", [target_id])?;
    }
    Ok(n > 0)
}

pub fn set_reaction(c: &Connection, message_id: &str, user_id: &str, emoji: &str, add: bool) -> Result<()> {
    if add {
        c.execute("INSERT OR IGNORE INTO reactions (message_id, user_id, emoji) VALUES (?1, ?2, ?3)", params![message_id, user_id, emoji])?;
    } else {
        c.execute("DELETE FROM reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3", params![message_id, user_id, emoji])?;
    }
    Ok(())
}

pub fn reactions(c: &Connection, message_id: &str) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare("SELECT user_id, emoji FROM reactions WHERE message_id = ?1 ORDER BY emoji, user_id")?;
    let rows = st.query_map([message_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ── batched per-message side data (perf-1) ──────────────────────────────────────────────
//
// A conversation page used to ask four small questions PER MESSAGE (reactions, pinned?, unsaved-at, media), and `is_pinned` has no
// index on `message_id` (the `pins` key is (container_id, message_id)), so each ask scanned the whole pins table. A 120-message page
// was ~500 statements; these answer the same questions for a whole page in one statement per 400 ids. Results are identical to the
// single-message functions (asserted in the tests below).

/// Ids per statement: far below SQLite's bound-parameter limit (32 766).
const BATCH_IDS: usize = 400;

fn placeholders(n: usize) -> String {
    let mut s = String::with_capacity(n * 2);
    for i in 0..n { if i > 0 { s.push(','); } s.push('?'); }
    s
}

/// `reactions()` for many messages: `(user_id, emoji)` per message, in the same order (`emoji`, `user_id`).
pub fn reactions_for(c: &Connection, ids: &[&str]) -> Result<std::collections::HashMap<String, Vec<(String, String)>>> {
    let mut out: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    for chunk in ids.chunks(BATCH_IDS) {
        let mut st = c.prepare_cached(&format!("SELECT message_id, user_id, emoji FROM reactions WHERE message_id IN ({}) ORDER BY message_id, emoji, user_id", placeholders(chunk.len())))?;
        let rows = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows { let (m, u, e) = row?; out.entry(m).or_default().push((u, e)); }
    }
    Ok(out)
}

/// The ids among `ids` that are pinned (`is_pinned()` for many messages).
pub fn pinned_among(c: &Connection, ids: &[&str]) -> Result<std::collections::HashSet<String>> {
    let mut out = std::collections::HashSet::new();
    for chunk in ids.chunks(BATCH_IDS) {
        let mut st = c.prepare_cached(&format!("SELECT DISTINCT message_id FROM pins WHERE pinned = 1 AND message_id IN ({})", placeholders(chunk.len())))?;
        for row in st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| r.get::<_, String>(0))? { out.insert(row?); }
    }
    Ok(out)
}

/// `unsaved_at()` for many messages (only those that have one).
pub fn unsaved_at_for(c: &Connection, ids: &[&str]) -> Result<std::collections::HashMap<String, i64>> {
    let mut out = std::collections::HashMap::new();
    for chunk in ids.chunks(BATCH_IDS) {
        let mut st = c.prepare_cached(&format!("SELECT id, unsaved_at FROM messages WHERE unsaved_at IS NOT NULL AND id IN ({})", placeholders(chunk.len())))?;
        for row in st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? { let (id, at) = row?; out.insert(id, at); }
    }
    Ok(out)
}

/// `media_for_message()` for many messages (the first row per message, as the single lookup returns).
pub fn media_for_messages(c: &Connection, ids: &[&str]) -> Result<std::collections::HashMap<String, Media>> {
    let mut out = std::collections::HashMap::new();
    for chunk in ids.chunks(BATCH_IDS) {
        let mut st = c.prepare_cached(&format!("SELECT {MEDIA_COLS} FROM media WHERE message_id IN ({}) ORDER BY message_id, attachment_id", placeholders(chunk.len())))?;
        for row in st.query_map(rusqlite::params_from_iter(chunk.iter()), media_row)? { let m = row?; out.entry(m.message_id.clone()).or_insert(m); }
    }
    Ok(out)
}

// ── outbox ──────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: String,
    pub conversation_id: String,
    pub content_json: String,
    pub sent_at: String,
    pub attempts: u32,
}

pub fn outbox_put(c: &Connection, item: &OutboxItem, now_ms: i64) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO outbox (id, conversation_id, content_json, sent_at, attempts, next_attempt_ms) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
        params![item.id, item.conversation_id, item.content_json, item.sent_at, now_ms],
    )?;
    Ok(())
}

/// One outbox item by id (share-into: the Share Extension transmits exactly its own items).
pub fn outbox_item(c: &Connection, id: &str) -> Result<Option<OutboxItem>> {
    Ok(c.query_row(
        "SELECT id, conversation_id, content_json, sent_at, attempts FROM outbox WHERE id = ?1",
        [id],
        |r| Ok(OutboxItem { id: r.get(0)?, conversation_id: r.get(1)?, content_json: r.get(2)?, sent_at: r.get(3)?, attempts: r.get(4)? }),
    ).optional()?)
}

pub fn outbox_due(c: &Connection, now_ms: i64) -> Result<Vec<OutboxItem>> {
    let mut st = c.prepare(
        "SELECT id, conversation_id, content_json, sent_at, attempts FROM outbox
         WHERE next_attempt_ms <= ?1
           -- A message backing off (429, key not here yet) holds back the LATER ones of its own
           -- conversation, so a retry cannot be overtaken (ut-daily: 141 landed after 144).
           -- Edits/deletes/reactions carry no ordering and never hold anything back.
           AND NOT EXISTS (SELECT 1 FROM outbox o2
                WHERE o2.conversation_id = outbox.conversation_id AND o2.sent_at < outbox.sent_at
                  AND o2.next_attempt_ms > ?1
                  AND o2.content_json NOT LIKE '%\"type\":\"reaction\"%'
                  AND o2.content_json NOT LIKE '%\"type\":\"edit\"%'
                  AND o2.content_json NOT LIKE '%\"type\":\"delete\"%')
         ORDER BY sent_at",
    )?;
    let rows = st.query_map([now_ms], |r| {
        Ok(OutboxItem { id: r.get(0)?, conversation_id: r.get(1)?, content_json: r.get(2)?, sent_at: r.get(3)?, attempts: r.get(4)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Earliest time anything in the outbox is due, if it holds anything.
pub fn outbox_next_due(c: &Connection) -> Result<Option<i64>> {
    Ok(c.query_row_cached("SELECT MIN(next_attempt_ms) FROM outbox", [], |r| r.get(0))?)
}

/// Own messages still `pending` that have NO outbox row: a send interrupted between the two writes (older builds wrote them in two steps)
/// or an outbox row lost with the row it belonged to. Nothing would ever send them: [`outbox_requeue_orphans`] puts them back.
pub fn outbox_requeue_orphans(c: &Connection, user_id: &str, now_ms: i64) -> Result<usize> {
    Ok(c.execute(
        "INSERT OR IGNORE INTO outbox (id, conversation_id, content_json, sent_at, attempts, next_attempt_ms)
         SELECT m.id, m.conversation_id, m.content_json, m.sent_at, 0, ?2 FROM messages m
          WHERE m.status = 'pending' AND m.deleted = 0 AND m.author_user_id = ?1
            AND NOT EXISTS (SELECT 1 FROM outbox o WHERE o.id = m.id)",
        params![user_id, now_ms],
    )?)
}

/// Record a failed attempt: retry after 2^attempts s, capped at 5 minutes.
pub fn outbox_failed(c: &Connection, id: &str, now_ms: i64) -> Result<()> {
    c.execute(
        "UPDATE outbox SET attempts = attempts + 1,
             next_attempt_ms = ?2 + MIN(300000, 1000 * (1 << MIN(attempts + 1, 9)))
         WHERE id = ?1",
        params![id, now_ms],
    )?;
    Ok(())
}

pub fn outbox_remove(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
    Ok(())
}

/// Make everything due now (network came back, app came to the foreground).
pub fn outbox_retry_now(c: &Connection, now_ms: i64) -> Result<()> {
    c.execute("UPDATE outbox SET next_attempt_ms = ?1", [now_ms])?;
    Ok(())
}

// ── replay ledger and identity pins ─────────────────────────────────────────────────────

pub fn eph_seen(c: &Connection, eph_b64: &str) -> Result<bool> {
    Ok(c.query_row_cached("SELECT 1 FROM eph_seen WHERE eph_b64 = ?1", [eph_b64], |_| Ok(())).optional()?.is_some())
}

pub fn eph_mark(c: &Connection, eph_b64: &str, now_ms: i64) -> Result<()> {
    c.execute("INSERT OR IGNORE INTO eph_seen (eph_b64, seen_ms) VALUES (?1, ?2)", params![eph_b64, now_ms])?;
    Ok(())
}

pub fn pin(c: &Connection, user_id: &str, device_id: &str) -> Result<Option<String>> {
    Ok(c.query_row_cached(
        "SELECT identity_b64 FROM identity_pins WHERE user_id = ?1 AND device_id = ?2",
        params![user_id, device_id],
        |r| r.get(0),
    )
    .optional()?)
}

/// Pin `identity_b64` for the device EVEN IF another key is pinned: only for an explicit, out-of-band verified match (desktop
/// `markVerified` re-pins the verified key). Every other caller uses `set_pin` (first sight only).
pub fn set_pin_verified(c: &Connection, user_id: &str, device_id: &str, identity_b64: &str, now_ms: i64) -> Result<()> {
    c.execute(
        "INSERT INTO identity_pins (user_id, device_id, identity_b64, first_seen_ms) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id, device_id) DO UPDATE SET identity_b64 = excluded.identity_b64",
        params![user_id, device_id, identity_b64, now_ms],
    )?;
    Ok(())
}

pub fn set_pin(c: &Connection, user_id: &str, device_id: &str, identity_b64: &str, now_ms: i64) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO identity_pins (user_id, device_id, identity_b64, first_seen_ms) VALUES (?1, ?2, ?3, ?4)",
        params![user_id, device_id, identity_b64, now_ms],
    )?;
    Ok(())
}

// ── media (attachments) ─────────────────────────────────────────────────────────────────

/// `remote` (not downloaded) · `cached` (ciphertext on disk) · `failed` · `gone` (404) ·
/// `uploading` (own send, local file only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    pub attachment_id: String,
    pub message_id: String,
    pub conversation_id: String,
    pub mime: String,
    pub byte_size: i64,
    pub state: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub error: Option<String>,
}

fn media_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Media> {
    Ok(Media {
        attachment_id: r.get(0)?, message_id: r.get(1)?, conversation_id: r.get(2)?, mime: r.get(3)?,
        byte_size: r.get(4)?, state: r.get(5)?, width: r.get(6)?, height: r.get(7)?, error: r.get(8)?,
    })
}

const MEDIA_COLS: &str = "attachment_id, message_id, conversation_id, mime, byte_size, state, width, height, error";

/// Insert if new; an existing row keeps its state (a re-pull must not reset a download).
pub fn ensure_media(c: &Connection, m: &Media) -> Result<()> {
    c.execute(
        &format!("INSERT OR IGNORE INTO media ({MEDIA_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
        params![m.attachment_id, m.message_id, m.conversation_id, m.mime, m.byte_size, m.state, m.width, m.height, m.error],
    )?;
    Ok(())
}

pub fn media_for_message(c: &Connection, message_id: &str) -> Result<Option<Media>> {
    Ok(c.query_row_cached(&format!("SELECT {MEDIA_COLS} FROM media WHERE message_id = ?1"), [message_id], media_row).optional()?)
}

pub fn media(c: &Connection, attachment_id: &str) -> Result<Option<Media>> {
    Ok(c.query_row_cached(&format!("SELECT {MEDIA_COLS} FROM media WHERE attachment_id = ?1"), [attachment_id], media_row).optional()?)
}

pub fn set_media_state(c: &Connection, attachment_id: &str, state: &str, error: Option<&str>) -> Result<()> {
    c.execute("UPDATE media SET state = ?2, error = ?3 WHERE attachment_id = ?1", params![attachment_id, state, error])?;
    Ok(())
}

pub fn set_media_dims(c: &Connection, attachment_id: &str, width: i64, height: i64) -> Result<()> {
    c.execute("UPDATE media SET width = ?2, height = ?3 WHERE attachment_id = ?1", params![attachment_id, width, height])?;
    Ok(())
}

/// Re-key a local upload row once the server has assigned the real attachment id.
pub fn rekey_media(c: &Connection, old_id: &str, new_id: &str) -> Result<()> {
    c.execute("UPDATE media SET attachment_id = ?2 WHERE attachment_id = ?1", params![old_id, new_id])?;
    Ok(())
}

pub fn set_message_content(c: &Connection, id: &str, content_json: &str) -> Result<()> {
    c.execute("UPDATE messages SET content_json = ?2 WHERE id = ?1", params![id, content_json])?;
    Ok(())
}

pub fn set_outbox_content(c: &Connection, id: &str, content_json: &str) -> Result<()> {
    c.execute("UPDATE outbox SET content_json = ?2 WHERE id = ?1", params![id, content_json])?;
    Ok(())
}

// ── personal pins (desktop pinSync.ts) ─────────────────────────────────────────────────────

/// Apply one pin op, last write wins: ignored when the ledger already has this message at or
/// after `at` (so a replayed envelope is a no-op). Returns true when the pinned state changed.
pub fn apply_pin_op(c: &Connection, container_id: &str, message_id: &str, pinned: bool, at: i64) -> Result<bool> {
    let prev: Option<(bool, i64)> = c
        .query_row("SELECT pinned, at FROM pins WHERE container_id = ?1 AND message_id = ?2", [container_id, message_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if prev.is_some_and(|(_, last)| at <= last) {
        return Ok(false);
    }
    c.execute(
        "INSERT INTO pins (container_id, message_id, pinned, at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(container_id, message_id) DO UPDATE SET pinned = excluded.pinned, at = excluded.at",
        params![container_id, message_id, pinned, at],
    )?;
    Ok(prev.map(|(p, _)| p) != Some(pinned) && (pinned || prev.is_some()))
}

pub fn is_pinned(c: &Connection, message_id: &str) -> Result<bool> {
    Ok(c.query_row_cached("SELECT 1 FROM pins WHERE message_id = ?1 AND pinned = 1", [message_id], |_| Ok(())).optional()?.is_some())
}

/// Pinned message ids of a conversation, newest pin first.
/// Set a pin from an AUTHORITATIVE source (the server's pin list for a channel): it always lands, even when this device's
/// ledger already holds a later timestamp for the message (a phone clock that ran ahead once would otherwise freeze that pin
/// against every later server change). Personal DM/group pins keep the last-writer-wins guard of [`apply_pin_op`].
pub fn set_pin_authoritative(c: &Connection, container_id: &str, message_id: &str, pinned: bool, now: i64) -> Result<bool> {
    let last: Option<i64> = c.query_row_cached("SELECT at FROM pins WHERE container_id = ?1 AND message_id = ?2", [container_id, message_id], |r| r.get(0)).optional()?;
    let at = last.map_or(now, |l| now.max(l + 1));
    apply_pin_op(c, container_id, message_id, pinned, at)
}

pub fn pinned_ids(c: &Connection, container_id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare("SELECT message_id FROM pins WHERE container_id = ?1 AND pinned = 1 ORDER BY at DESC")?;
    let rows = st.query_map([container_id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every pin and ledger entry (for the own-device snapshot).
pub fn all_pins(c: &Connection) -> Result<Vec<(String, String, bool, i64)>> {
    let mut st = c.prepare("SELECT container_id, message_id, pinned, at FROM pins")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ── history transfer (export) ───────────────────────────────────────────────────────────

/// Every message worth handing to another of the account's devices — real (not a
/// placeholder), not deleted, and settled (`sent` / `received`; a `pending` or `failed` own
/// message never reached anyone) — grouped by conversation and in timeline order, with the
/// server's id for it where there is one (channel rows). Streams: `f` returns `Ok(false)` to stop.
pub fn for_each_exportable(c: &Connection, f: &mut dyn FnMut(Message, Option<String>) -> Result<bool>) -> Result<()> {
    let mut st = c.prepare(&format!(
        "SELECT {MESSAGE_COLS}, server_id FROM messages
         WHERE placeholder = 0 AND deleted = 0 AND status IN ('sent', 'received')
         ORDER BY conversation_id, order_at, id"
    ))?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let m = message_row(r)?;
        let server_id: Option<String> = r.get(15)?;
        if !f(m, server_id)? {
            break;
        }
    }
    Ok(())
}

/// Ids of messages marked Save-for-me.
pub fn saved_ids(c: &Connection) -> Result<Vec<String>> {
    let mut st = c.prepare("SELECT id FROM messages WHERE saved = 1")?;
    let rows = st.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether this device holds DM / group history a transfer or a backup would bring: a real (not placeholder) message in a
/// conversation (server channel rows are not conversations: they are fetched from the server on open and never count), dated before
/// `before_iso` when given (rows newer than that arrived after this sign-in: live traffic, not history).
pub fn has_conversation_history(c: &Connection, before_iso: Option<&str>) -> Result<bool> {
    let sql = "SELECT 1 FROM messages m JOIN conversations v ON v.id = m.conversation_id \
               WHERE m.placeholder = 0 AND (?1 IS NULL OR julianday(m.order_at) < julianday(?1)) LIMIT 1";
    Ok(c.query_row_cached(sql, [before_iso], |_| Ok(())).optional()?.is_some())
}

/// Whether any real message is stored.
pub fn has_any_message(c: &Connection) -> Result<bool> {
    Ok(c.query_row_cached("SELECT 1 FROM messages WHERE placeholder = 0 LIMIT 1", [], |_| Ok(())).optional()?.is_some())
}

/// Whether a user id is known locally (a display-name row exists).
pub fn user_known(c: &Connection, id: &str) -> Result<bool> {
    Ok(c.query_row_cached("SELECT 1 FROM users WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
}

#[cfg(test)]
mod meta_cas_tests {
    use super::*;

    #[test]
    fn compare_and_set_wins_once() {
        let st = crate::Store::open_in_memory(&[1; 32]).unwrap();
        let c = st.conn();
        assert!(meta_cas(c, "k", None, "a").unwrap(), "absent -> set");
        assert!(!meta_cas(c, "k", None, "b").unwrap(), "no longer absent");
        assert!(!meta_cas(c, "k", Some("x"), "b").unwrap(), "wrong expected value");
        assert!(meta_cas(c, "k", Some("a"), "b").unwrap());
        assert_eq!(meta_get(c, "k").unwrap().as_deref(), Some("b"));
        assert!(!meta_cas(c, "k", Some("a"), "c").unwrap(), "a stale reader loses");
    }
}
