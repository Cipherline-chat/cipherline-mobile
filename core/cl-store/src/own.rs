//! Device-local halves of the own-device sync data (migration 11). Plain rows in, plain rows
//! out: every merge rule lives in `cl-sync::own_sync`, so these functions never decide anything.
//!
//! Personal DM/group pins are not here — they are the existing `pins` table (`repo`); the two
//! functions at the top only add what own-device sync needs beyond `apply_pin_op`: an
//! unconditional write of an already-merged result, and tombstone pruning.
use rusqlite::{params, Connection, OptionalExtension};

use crate::Result;

// ── pins: merged-result writes and pruning ─────────────────────────────────────────────────

/// Write one pin ledger row as it is (the caller has already merged).
pub fn pin_put(c: &Connection, container_id: &str, message_id: &str, pinned: bool, at: i64) -> Result<()> {
    c.execute(
        "INSERT INTO pins (container_id, message_id, pinned, at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(container_id, message_id) DO UPDATE SET pinned = excluded.pinned, at = excluded.at",
        params![container_id, message_id, pinned, at],
    )?;
    Ok(())
}

pub fn pin_row(c: &Connection, container_id: &str, message_id: &str) -> Result<Option<(bool, i64)>> {
    Ok(c.query_row("SELECT pinned, at FROM pins WHERE container_id = ?1 AND message_id = ?2", [container_id, message_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// Forget unpin / unsave markers older than `before_ms` (desktop `pruneLedger`: the ledger is
/// write-mostly and would grow a tombstone per message ever unpinned). Returns rows removed.
pub fn prune_pin_tombstones(c: &Connection, before_ms: i64) -> Result<usize> {
    let a = c.execute("DELETE FROM pins WHERE pinned = 0 AND at < ?1", [before_ms])?;
    let b = c.execute("DELETE FROM channel_saves WHERE saved = 0 AND at < ?1", [before_ms])?;
    Ok(a + b)
}

// ── channel "Save for me" ──────────────────────────────────────────────────────────────────

pub fn channel_save_put(c: &Connection, channel_id: &str, message_id: &str, saved: bool, at: i64) -> Result<()> {
    c.execute(
        "INSERT INTO channel_saves (channel_id, message_id, saved, at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(channel_id, message_id) DO UPDATE SET saved = excluded.saved, at = excluded.at",
        params![channel_id, message_id, saved, at],
    )?;
    Ok(())
}

pub fn channel_save_row(c: &Connection, channel_id: &str, message_id: &str) -> Result<Option<(bool, i64)>> {
    Ok(c.query_row("SELECT saved, at FROM channel_saves WHERE channel_id = ?1 AND message_id = ?2", [channel_id, message_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// Every row (container, message, saved, at), for the snapshot.
pub fn channel_saves_all(c: &Connection) -> Result<Vec<(String, String, bool, i64)>> {
    let mut st = c.prepare("SELECT channel_id, message_id, saved, at FROM channel_saves")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Saved message ids of one channel, newest save first.
pub fn channel_saved_ids(c: &Connection, channel_id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare("SELECT message_id FROM channel_saves WHERE channel_id = ?1 AND saved = 1 ORDER BY at DESC")?;
    let rows = st.query_map([channel_id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ── notes ──────────────────────────────────────────────────────────────────────────────────

pub fn notes_all(c: &Connection) -> Result<Vec<(String, Option<String>, i64)>> {
    let mut st = c.prepare("SELECT user_id, text, at FROM own_notes")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// `text = None` records a deletion (tombstone) at `at`.
pub fn note_put(c: &Connection, user_id: &str, text: Option<&str>, at: i64) -> Result<()> {
    c.execute(
        "INSERT INTO own_notes (user_id, text, at) VALUES (?1, ?2, ?3)
         ON CONFLICT(user_id) DO UPDATE SET text = excluded.text, at = excluded.at",
        params![user_id, text, at],
    )?;
    Ok(())
}

pub fn note_delete(c: &Connection, user_id: &str) -> Result<()> {
    c.execute("DELETE FROM own_notes WHERE user_id = ?1", [user_id])?;
    Ok(())
}

// ── saved GIF files and the GIF ledger ─────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct GifRow {
    pub id: String,
    pub source: String,
    pub file_name: String,
    pub mime: String,
    pub added_at: i64,
    pub label: Option<String>,
    pub content_hash: Option<String>,
    /// Base64 AES-256-GCM key of this GIF's sealed file.
    pub key_b64: String,
}

pub fn gifs_all(c: &Connection) -> Result<Vec<GifRow>> {
    let mut st = c.prepare("SELECT id, source, file_name, mime, added_at, label, content_hash, key_b64 FROM own_gifs")?;
    let rows = st.query_map([], |r| {
        Ok(GifRow { id: r.get(0)?, source: r.get(1)?, file_name: r.get(2)?, mime: r.get(3)?, added_at: r.get(4)?, label: r.get(5)?, content_hash: r.get(6)?, key_b64: r.get(7)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn gif(c: &Connection, id: &str) -> Result<Option<GifRow>> {
    Ok(gifs_all(c)?.into_iter().find(|g| g.id == id))
}

pub fn gif_put(c: &Connection, g: &GifRow) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO own_gifs (id, source, file_name, mime, added_at, label, content_hash, key_b64) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![g.id, g.source, g.file_name, g.mime, g.added_at, g.label, g.content_hash, g.key_b64],
    )?;
    Ok(())
}

pub fn gif_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM own_gifs WHERE id = ?1", [id])?;
    Ok(())
}

pub fn gif_ledger_all(c: &Connection) -> Result<Vec<(String, i64)>> {
    let mut st = c.prepare("SELECT id, at FROM own_gif_ledger")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn gif_ledger_put(c: &Connection, id: &str, at: i64) -> Result<()> {
    c.execute("INSERT INTO own_gif_ledger (id, at) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET at = excluded.at", params![id, at])?;
    Ok(())
}

pub fn gif_ledger_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM own_gif_ledger WHERE id = ?1", [id])?;
    Ok(())
}

// ── My Emojis ──────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct EmojiRow {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
    pub order: f64,
    pub at: i64,
    pub added_at: i64,
    pub key_b64: String,
}

pub fn emojis_all(c: &Connection) -> Result<Vec<EmojiRow>> {
    let mut st = c.prepare("SELECT id, name, mime, animated, size, ord, at, added_at, key_b64 FROM own_emojis ORDER BY ord, id")?;
    let rows = st.query_map([], |r| {
        Ok(EmojiRow { id: r.get(0)?, name: r.get(1)?, mime: r.get(2)?, animated: r.get(3)?, size: r.get(4)?, order: r.get(5)?, at: r.get(6)?, added_at: r.get(7)?, key_b64: r.get(8)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn emoji_put(c: &Connection, e: &EmojiRow) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO own_emojis (id, name, mime, animated, size, ord, at, added_at, key_b64) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![e.id, e.name, e.mime, e.animated, e.size, e.order, e.at, e.added_at, e.key_b64],
    )?;
    Ok(())
}

pub fn emoji_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM own_emojis WHERE id = ?1", [id])?;
    Ok(())
}

pub fn emoji_tombstones_all(c: &Connection) -> Result<Vec<(String, i64)>> {
    let mut st = c.prepare("SELECT id, at FROM own_emoji_tombstones")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn emoji_tombstone_put(c: &Connection, id: &str, at: i64) -> Result<()> {
    c.execute("INSERT INTO own_emoji_tombstones (id, at) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET at = excluded.at", params![id, at])?;
    Ok(())
}

pub fn emoji_tombstone_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM own_emoji_tombstones WHERE id = ?1", [id])?;
    Ok(())
}

// ── My stickers (migration 19): the same shape as My Emojis, its own tables ──────────────────

pub fn stickers_all(c: &Connection) -> Result<Vec<EmojiRow>> {
    let mut st = c.prepare("SELECT id, name, mime, animated, size, ord, at, added_at, key_b64 FROM own_stickers ORDER BY ord, id")?;
    let rows = st.query_map([], |r| {
        Ok(EmojiRow { id: r.get(0)?, name: r.get(1)?, mime: r.get(2)?, animated: r.get(3)?, size: r.get(4)?, order: r.get(5)?, at: r.get(6)?, added_at: r.get(7)?, key_b64: r.get(8)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn sticker_put(c: &Connection, e: &EmojiRow) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO own_stickers (id, name, mime, animated, size, ord, at, added_at, key_b64) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![e.id, e.name, e.mime, e.animated, e.size, e.order, e.at, e.added_at, e.key_b64],
    )?;
    Ok(())
}

pub fn sticker_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM own_stickers WHERE id = ?1", [id])?;
    Ok(())
}

pub fn sticker_tombstones_all(c: &Connection) -> Result<Vec<(String, i64)>> {
    let mut st = c.prepare("SELECT id, at FROM own_sticker_tombstones")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn sticker_tombstone_put(c: &Connection, id: &str, at: i64) -> Result<()> {
    c.execute("INSERT INTO own_sticker_tombstones (id, at) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET at = excluded.at", params![id, at])?;
    Ok(())
}

pub fn sticker_tombstone_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM own_sticker_tombstones WHERE id = ?1", [id])?;
    Ok(())
}

// ── received personal emojis (migration 12): a bounded cache, LRU by `used_at` ─────────────

#[derive(Debug, Clone, PartialEq)]
pub struct RecvEmojiRow {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
    pub used_at: i64,
    pub key_b64: String,
}

fn recv_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RecvEmojiRow> {
    Ok(RecvEmojiRow { id: r.get(0)?, name: r.get(1)?, mime: r.get(2)?, animated: r.get(3)?, size: r.get(4)?, used_at: r.get(5)?, key_b64: r.get(6)? })
}

pub fn recv_emoji(c: &Connection, id: &str) -> Result<Option<RecvEmojiRow>> {
    Ok(c.query_row("SELECT id, name, mime, animated, size, used_at, key_b64 FROM recv_emojis WHERE id = ?1", [id], recv_row).optional()?)
}

pub fn recv_emoji_put(c: &Connection, e: &RecvEmojiRow) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO recv_emojis (id, name, mime, animated, size, used_at, key_b64) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![e.id, e.name, e.mime, e.animated, e.size, e.used_at, e.key_b64],
    )?;
    Ok(())
}

pub fn recv_emoji_touch(c: &Connection, id: &str, at: i64) -> Result<()> {
    c.execute("UPDATE recv_emojis SET used_at = max(used_at, ?2) WHERE id = ?1", params![id, at])?;
    Ok(())
}

/// Least recently used first.
pub fn recv_emojis_lru(c: &Connection) -> Result<Vec<RecvEmojiRow>> {
    let mut st = c.prepare("SELECT id, name, mime, animated, size, used_at, key_b64 FROM recv_emojis ORDER BY used_at, id")?;
    let rows = st.query_map([], recv_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn recv_emoji_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM recv_emojis WHERE id = ?1", [id])?;
    Ok(())
}
