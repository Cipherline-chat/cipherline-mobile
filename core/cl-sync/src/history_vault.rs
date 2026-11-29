//! The history payload ("vault") a device sends another device of the same account, in the
//! shape desktop's `exportLocalHistory` / `importLocalHistory` use, so a transfer works in
//! either direction:
//!
//! ```jsonc
//! { "version": 4, "userId": "<account>", "deviceId": "<sender>",
//!   "topics":  [ { "conversation_id", "type", "title", "other_user_id", "created_at" } ],
//!   "history": { "<conversation_id>": [ ROW ] },            // DMs and groups
//!   "channelHistory": { "<channel_id>": [ ROW ] },          // server channels
//!   "retentionSaves": { "savedMessageIds": [], "savedAttachmentIds": [] },
//!   "pinnedMessages": { "<conversation_id>": ["<message id>"] },
//!   "localChannelPins": { "<channel_id>": ["<message id>"] },
//!   "transferMeta": { "range_days", "include_attachments", "included_message_count", … } }
//! ROW = { "id", "content": <ClientContent>, "sender_user_id", "sender_device_id",
//!         "timestamp": <ISO>, "reactions"?: { emoji: [who] }, "edited"?: true }
//! ```
//!
//! Everything else a desktop vault carries (settings, GIFs, My Emojis, sounds, attachment
//! ciphertext, mute/hide lists) is ignored on import and never written on export.
//!
//! **Import is a merge, never a replace.** Desktop's importer replaces the account's whole
//! DM history; this one only adds: an existing real message wins (`insert_message`), reactions
//! and pins union in, and re-importing the same payload changes nothing. The payload is
//! parsed as a stream inside ONE transaction, so a payload that turns out to be bad half way
//! through leaves the database exactly as it was, and a 100 MB history is never held as a
//! parsed tree.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};

use cl_crypto::time::{parse_iso_ms, to_iso};
use cl_store::repo::{self, Message};
use cl_store::rusqlite::{self, Connection};
use cl_store::{Store, StoreError};
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::content::{classify, Effect};
use crate::engine::Engine;

pub const VAULT_VERSION: u32 = 4;
/// The API accepts a 100 MiB upload; stay under it with the 28 bytes of IV and tag.
pub const MAX_TRANSFER_BYTES: usize = 100_000_000;
/// What a received transfer may expand to once decrypted.
pub const MAX_PLAINTEXT_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_ROWS: usize = 2_000_000;
const MAX_TOPICS: usize = 100_000;
const MAX_ID_LEN: usize = 128;
const MAX_TEXT_CHARS: usize = 200_000;
const MAX_REACTION_EMOJI: usize = 64;
const MAX_REACTORS: usize = 500;
const MAX_PINS: usize = 100_000;

/// Why a payload was refused. Nothing was written. Wording follows desktop's
/// `historyPayloadFormat.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Unreadable,
    Unrecognised,
    MobileFormat,
    MissingAccount,
    WrongAccount,
    TooLarge,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Refusal::Unreadable => "This history file is damaged or isn’t a Cipherline history file. Nothing on this device was changed.",
            Refusal::Unrecognised => "This isn’t a history format this version of Cipherline can import. Nothing on this device was changed.",
            Refusal::MobileFormat => "This history was made by an older Cipherline mobile app, which this app can’t import. Nothing on this device was changed.",
            Refusal::MissingAccount => "This backup is missing account information — refusing to restore.",
            Refusal::WrongAccount => "This backup belongs to a different account — refusing to restore.",
            Refusal::TooLarge => "This history is larger than this device accepts. Nothing on this device was changed.",
        }
    }
}

#[derive(Debug)]
pub enum ImportError {
    Refused(Refusal),
    Store(StoreError),
}

impl From<StoreError> for ImportError {
    fn from(e: StoreError) -> Self {
        ImportError::Store(e)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportStats {
    /// Messages newly stored.
    pub messages: u32,
    /// Rows the device already had.
    pub duplicates: u32,
    /// Rows that were not a showable message, or failed a field check.
    pub skipped: u32,
    /// Conversations that gained a message.
    pub conversations: Vec<String>,
    /// The vault's `kv` carried a server rail layout (desktop `cipherline_server_rail_*`) and it
    /// replaced this device's (desktop's restore rule).
    pub rail_layout: bool,
    /// The vault's `kv` carried the "My styles" library (`cipherline_card_styles_{uid}`), which replaced this device's.
    pub card_styles: bool,
    /// The vault's `kv` carried app themes (library and/or the applied-theme mirror).
    pub themes: bool,
    /// "Couldn't decrypt" rows from the live relay replaced by the real message this import brought.
    pub healed: u32,
    /// Rows whose nearby placeholder was left alone because a real message already sat in the same 3 s window.
    pub heal_declined: u32,
}

// ── classification ────────────────────────────────────────────────────────────────────

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    #[default]
    Absent,
    Object,
    Array,
    Null,
    Other,
}

struct KindSeed;
struct KindVisitor;

impl<'de> DeserializeSeed<'de> for KindSeed {
    type Value = Kind;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Kind, D::Error> {
        d.deserialize_any(KindVisitor)
    }
}

impl<'de> Visitor<'de> for KindVisitor {
    type Value = Kind;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Kind, A::Error> {
        while m.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Kind::Object)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<Kind, A::Error> {
        while s.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Kind::Array)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Kind, E> {
        Ok(Kind::Null)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Kind, E> {
        Ok(Kind::Other)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Kind, E> {
        Ok(Kind::Other)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Kind, E> {
        Ok(Kind::Other)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Kind, E> {
        Ok(Kind::Other)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Kind, E> {
        Ok(Kind::Other)
    }
}

#[derive(Default)]
struct PreScan {
    user_id: Option<Value>,
    v: Option<Value>,
    version: Option<Value>,
    tables: Kind,
    topics: Kind,
    history: Kind,
    channel_history: Kind,
}

struct PreScanVisitor<'a>(&'a mut PreScan);

impl<'de> Visitor<'de> for PreScanVisitor<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<(), A::Error> {
        while let Some(key) = m.next_key::<String>()? {
            match key.as_str() {
                "userId" => self.0.user_id = Some(m.next_value::<Value>()?),
                "v" => self.0.v = Some(m.next_value::<Value>()?),
                "version" => self.0.version = Some(m.next_value::<Value>()?),
                "tables" => self.0.tables = m.next_value_seed(KindSeed)?,
                "topics" => self.0.topics = m.next_value_seed(KindSeed)?,
                "history" => self.0.history = m.next_value_seed(KindSeed)?,
                "channelHistory" => self.0.channel_history = m.next_value_seed(KindSeed)?,
                _ => {
                    m.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

/// Desktop's `classifyHistoryPayload`, for the one shape this core accepts (the wrapped
/// desktop vault). A first streaming pass that allocates nothing for the bulk of the payload.
/// Anything refused here has not touched the database.
fn classify_vault(bytes: &[u8], me: &str) -> Result<(), Refusal> {
    let mut scan = PreScan::default();
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let parsed = de::Deserializer::deserialize_map(&mut de, PreScanVisitor(&mut scan)).and_then(|_| de.end());
    if let Err(e) = parsed {
        return Err(if e.is_data() { Refusal::Unrecognised } else { Refusal::Unreadable });
    }
    if scan.v.as_ref().is_some_and(Value::is_number) && scan.tables == Kind::Object {
        return Err(Refusal::MobileFormat);
    }
    let bound = match &scan.user_id {
        None => false,
        Some(Value::String(s)) if !s.is_empty() => {
            if s != me {
                return Err(Refusal::WrongAccount);
            }
            true
        }
        Some(_) => return Err(Refusal::MissingAccount),
    };
    if scan.history == Kind::Absent && scan.topics == Kind::Absent {
        return Err(Refusal::Unrecognised); // not a wrapped vault (the account-less bare dump is not accepted)
    }
    if !bound {
        return Err(Refusal::MissingAccount);
    }
    if scan.topics != Kind::Array || scan.history != Kind::Object {
        return Err(Refusal::Unrecognised);
    }
    if !matches!(scan.channel_history, Kind::Absent | Kind::Null | Kind::Object) {
        return Err(Refusal::Unrecognised);
    }
    match &scan.version {
        None | Some(Value::Null) => {}
        Some(v) if v.as_u64().is_some_and(|n| n > 0) => {}
        Some(_) => return Err(Refusal::Unrecognised),
    }
    Ok(())
}

// ── import ────────────────────────────────────────────────────────────────────────────

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_ID_LEN
}

fn str_of<'a>(o: &'a serde_json::Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

/// A content desktop stores to stand in for a message it could not open: nothing to import.
fn is_stand_in(content: &Value) -> bool {
    let kind = |k: &str| content.get(k).and_then(Value::as_str);
    kind("type") == Some("placeholder") || (kind("type") == Some("system") && matches!(kind("kind"), Some("encrypted" | "undecryptable")))
}

struct Import<'c> {
    c: &'c Connection,
    me: &'c str,
    my_device: &'c str,
    now_ms: i64,
    topics: Vec<Value>,
    saves: Option<Value>,
    pinned: Option<Value>,
    channel_pins: Option<Value>,
    /// Only the rail records of the vault's `kv` (everything else in it is skipped unparsed).
    rail_kv: serde_json::Map<String, Value>,
    stats: ImportStats,
    rows_seen: usize,
    touched: BTreeSet<String>,
    /// device id → user id, learned from the rows' own sender fields (desktop DM reactions
    /// are keyed by the reacting DEVICE).
    device_users: HashMap<String, String>,
    authors: HashSet<String>,
    reactions: Vec<(String, String, String)>,
    db_error: Option<StoreError>,
    too_large: bool,
}

impl Import<'_> {
    fn row(&mut self, conv: &str, channel: bool, row: &Value) -> Result<(), String> {
        self.rows_seen += 1;
        if self.rows_seen > MAX_ROWS {
            self.too_large = true;
            return Err("too many rows".into());
        }
        match self.row_inner(conv, channel, row) {
            Ok(true) => Ok(()),
            Ok(false) => {
                self.stats.skipped += 1;
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                self.db_error = Some(e);
                Err(msg)
            }
        }
    }

    /// A placeholder from the live relay within 3 s of this message's server time is this message: drop it.
    fn healed_placeholder(&mut self, conv: &str, at_ms: i64, imported_id: &str) -> cl_store::Result<repo::Heal> {
        repo::heal_placeholder_near(self.c, conv, at_ms, 3_000, imported_id)
    }

    /// `Ok(false)` = skipped (not a message we can show). Every field is typed and bounded.
    fn row_inner(&mut self, conv: &str, channel: bool, row: &Value) -> cl_store::Result<bool> {
        let Some(o) = row.as_object() else { return Ok(false) };
        let Some(row_id) = str_of(o, "id").filter(|s| valid_id(s)) else { return Ok(false) };
        let Some(content) = o.get("content").filter(|c| c.is_object()) else { return Ok(false) };
        // A vault (backup file, history transfer) is untrusted input: local-only `_`-prefixed fields never come from it (security-1 F-01).
        let mut content = content.clone();
        crate::media::strip_private_keys(&mut content);
        let content = &content;
        if is_stand_in(content) {
            return Ok(false);
        }
        // App chrome is only ever written by this client or the server (no sender); a vault row that carries a message sender
        // AND `type: system` is a forgery desktop also drops on load (`storedSystemRowProblem`).
        if content.get("type").and_then(Value::as_str) == Some("system") && str_of(o, "sender_user_id").is_some_and(|u| !u.is_empty() && u != "__system__") {
            return Ok(false);
        }
        let Some(ms) = str_of(o, "timestamp").and_then(parse_iso_ms) else { return Ok(false) };
        // A far-future stamp would pin a row to the bottom of its chat forever (desktop clamps too).
        let iso = to_iso(ms.min(self.now_ms));
        let Effect::Row { kind, client_msg_id, body_text } = classify(content) else { return Ok(false) };
        if body_text.as_deref().is_some_and(|t| t.chars().count() > MAX_TEXT_CHARS) {
            return Ok(false);
        }
        let id = if channel { client_msg_id.unwrap_or_else(|| row_id.to_owned()) } else { row_id.to_owned() };
        let author = str_of(o, "sender_user_id").filter(|s| valid_id(s)).map(str::to_owned);
        let author_device = str_of(o, "sender_device_id").filter(|s| valid_id(s)).map(str::to_owned);
        if let Some(u) = &author {
            self.authors.insert(u.clone());
            if let Some(d) = &author_device {
                self.device_users.insert(d.clone(), u.clone());
            }
        }
        // An explicit restore / history transfer is the user asking for this data back (desktop's importer never
        // consults the purge ledger either: that ledger is device-local and only stops the SERVER's channel fetch
        // handing a purged row back as "new"). So a purged id is NOT skipped here, and its tombstone is lifted so
        // the restored row is not dropped again by the next channel fetch.
        if channel {
            self.c.execute("DELETE FROM purged WHERE conversation_id = ?1 AND id = ?2", rusqlite::params![conv, id])?;
            self.c.execute("DELETE FROM purged WHERE conversation_id = ?1 AND id = ?2", rusqlite::params![conv, row_id])?;
        }
        if !channel {
            repo::ensure_conversation(self.c, conv, &iso)?;
        }
        let inserted = repo::insert_message(
            self.c,
            &Message {
                id: id.clone(),
                conversation_id: conv.to_owned(),
                author_user_id: author.clone(),
                author_device_id: author_device,
                kind: kind.clone(),
                content_json: content.to_string(),
                body_text,
                sent_at: iso.clone(),
                order_at: iso.clone(),
                status: if author.as_deref() == Some(self.me) { "sent".into() } else { "received".into() },
                edited_at: (o.get("edited") == Some(&Value::Bool(true))).then(|| iso.clone()),
                deleted: false,
                placeholder: false,
                saved: false,
                reply_to_id: str_of(content.as_object().unwrap_or(o), "reply_to_id").filter(|s| valid_id(s)).map(str::to_owned),
            },
        )?;
        if inserted && !channel {
            match self.healed_placeholder(conv, ms.min(self.now_ms), &id)? {
                repo::Heal::Healed(_) => self.stats.healed += 1,
                repo::Heal::Occupied => self.stats.heal_declined += 1,
                repo::Heal::NoCandidate => {}
            }
        }
        if inserted {
            self.stats.messages += 1;
            self.touched.insert(conv.to_owned());
            if kind == "attachment" {
                Engine::note_received_attachment(self.c, &id, conv, content)?;
            }
            if channel {
                repo::set_server_id(self.c, &id, row_id)?;
            }
        } else {
            self.stats.duplicates += 1;
        }
        if let Some(r) = o.get("reactions").and_then(Value::as_object) {
            for (emoji, whos) in r.iter().take(MAX_REACTION_EMOJI) {
                if !valid_id(emoji) || emoji.chars().count() > 64 {
                    continue;
                }
                for who in whos.as_array().into_iter().flatten().filter_map(Value::as_str).take(MAX_REACTORS) {
                    self.reactions.push((id.clone(), emoji.clone(), who.to_owned()));
                }
            }
        }
        Ok(true)
    }

    /// After the stream: conversations, pins, saved flags and reactions (all of which may be
    /// listed before the messages they refer to).
    fn finish(&mut self) -> cl_store::Result<()> {
        let now_iso = to_iso(self.now_ms);
        for t in self.topics.iter().take(MAX_TOPICS) {
            let Some(o) = t.as_object() else { continue };
            let Some(id) = str_of(o, "conversation_id").or(str_of(o, "id")).filter(|s| valid_id(s)) else { continue };
            let kind = str_of(o, "type").filter(|s| !s.is_empty() && s.chars().count() <= 32).unwrap_or("unknown");
            let title = str_of(o, "title").map(|s| s.chars().take(256).collect::<String>());
            let other = str_of(o, "other_user_id").filter(|s| valid_id(s));
            let created = str_of(o, "created_at").filter(|s| parse_iso_ms(s).is_some()).unwrap_or(&now_iso);
            self.c.execute(
                "INSERT OR IGNORE INTO conversations (id, type, title, other_user_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![id, kind, title, other, created],
            )?;
            // A row a message created before its topic was read has no type yet.
            self.c.execute(
                "UPDATE conversations SET type = ?2, title = COALESCE(title, ?3), other_user_id = COALESCE(other_user_id, ?4) WHERE id = ?1 AND type = 'unknown'",
                rusqlite::params![id, kind, title, other],
            )?;
        }
        // Pins join the last-write-wins ledger at the lowest rank, so any real pin or unpin
        // this device already knows about outranks the imported one.
        let mut pins = 0usize;
        for map in [&self.pinned, &self.channel_pins].into_iter().flatten().filter_map(Value::as_object) {
            for (container, ids) in map {
                if !valid_id(container) {
                    continue;
                }
                for id in ids.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| valid_id(s)) {
                    pins += 1;
                    if pins > MAX_PINS {
                        break;
                    }
                    repo::apply_pin_op(self.c, container, id, true, 1)?;
                }
            }
        }
        if let Some(ids) = self.saves.as_ref().and_then(|v| v.get("savedMessageIds")).and_then(Value::as_array) {
            for id in ids.iter().filter_map(Value::as_str).filter(|s| valid_id(s)).take(MAX_PINS) {
                repo::set_saved(self.c, id, true, self.now_ms)?;
            }
        }
        let reactions = std::mem::take(&mut self.reactions);
        for (msg, emoji, who) in reactions {
            let user = if self.device_users.contains_key(&who) {
                self.device_users[&who].clone()
            } else if who == self.my_device {
                self.me.to_owned()
            } else if who == self.me || self.authors.contains(&who) || repo::user_known(self.c, &who)? {
                who
            } else {
                continue; // a device nothing in this payload identifies: do not guess a person
            };
            repo::set_reaction(self.c, &msg, &user, &emoji, true)?;
        }
        // Desktop's `isOwnRow`: a row with no user id is ours when its device is one of ours. This
        // device, any device the payload itself ties to this account, and the devices this
        // account listed earlier all count; the rest stay unattributed (never guessed).
        let mut own: Vec<String> = vec![self.my_device.to_owned()];
        own.extend(self.device_users.iter().filter(|(_, u)| u.as_str() == self.me).map(|(d, _)| d.clone()));
        let own = crate::own_author::remember(self.c, &own);
        crate::own_author::attribute(self.c, self.me, &own);
        // Desktop's restore rule for the rail: the carried layout replaces this device's.
        // Collapsed categories / sub-categories (desktop includes them): the carried maps replace this device's.
        crate::collapse_kv::import(self.c, &self.rail_kv);
        // Message styles (desktop includes the library, its sync meta and the reader's mode): the carried ones replace this device's.
        self.stats.card_styles = crate::own_sync::card_styles::import_kv(self.c, &self.rail_kv, self.now_ms);
        // App themes (desktop includes the library, its stamps and the applied-theme mirror): carried keys replace this device's.
        let (lib, active) = crate::own_sync::themes::import_kv(self.c, &self.rail_kv, self.now_ms);
        self.stats.themes = lib || active;
        if let Some(layout) = crate::rail::from_kv(&self.rail_kv, self.me) {
            repo::meta_set(self.c, RAIL_META_KEY, &crate::rail::serialize(&layout))?;
            self.stats.rail_layout = true;
        }
        self.stats.conversations = self.touched.iter().cloned().collect();
        Ok(())
    }
}

type Ctx<'a, 'c> = &'a RefCell<Import<'c>>;

struct Root<'a, 'c>(Ctx<'a, 'c>);
struct Threads<'a, 'c> {
    ctx: Ctx<'a, 'c>,
    channel: bool,
}
struct Thread<'a, 'c> {
    ctx: Ctx<'a, 'c>,
    conv: String,
    channel: bool,
}
struct RowSeed<'a, 'c, 'k> {
    ctx: Ctx<'a, 'c>,
    conv: &'k str,
    channel: bool,
}

impl<'de> Visitor<'de> for Root<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a history vault object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<(), A::Error> {
        while let Some(key) = m.next_key::<String>()? {
            match key.as_str() {
                "history" => m.next_value_seed(Threads { ctx: self.0, channel: false })?,
                "channelHistory" => m.next_value_seed(Threads { ctx: self.0, channel: true })?,
                "topics" => self.0.borrow_mut().topics = m.next_value::<Vec<Value>>()?,
                "retentionSaves" => self.0.borrow_mut().saves = Some(m.next_value::<Value>()?),
                "pinnedMessages" => self.0.borrow_mut().pinned = Some(m.next_value::<Value>()?),
                "localChannelPins" => self.0.borrow_mut().channel_pins = Some(m.next_value::<Value>()?),
                "kv" => self.0.borrow_mut().rail_kv = m.next_value_seed(RailKvSeed)?,
                _ => {
                    m.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

/// The vault's `kv` map, keeping only the server-rail records (strings, bounded); every other
/// setting is skipped without being parsed into memory.
struct RailKvSeed;

impl<'de> DeserializeSeed<'de> for RailKvSeed {
    type Value = serde_json::Map<String, Value>;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for RailKvSeed {
    type Value = serde_json::Map<String, Value>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a settings map")
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(serde_json::Map::new())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
        let mut out = serde_json::Map::new();
        while let Some(key) = m.next_key::<String>()? {
            // The rail, and (subcategories lane) the collapsed categories / sub-categories.
            if crate::rail::is_rail_kv_key(&key) || crate::collapse_kv::is_kv_key(&key) || crate::own_sync::card_styles::is_kv_key(&key) || crate::own_sync::themes::is_kv_key(&key) {
                match m.next_value::<Value>()? {
                    Value::String(v) if v.len() <= MAX_RAIL_KV_BYTES => {
                        out.insert(key, Value::String(v));
                    }
                    _ => {}
                }
            } else {
                m.next_value::<IgnoredAny>()?;
            }
        }
        Ok(out)
    }
}

/// A rail record is a few KB even for hundreds of servers; anything far beyond is not one.
const MAX_RAIL_KV_BYTES: usize = 512 * 1024;
/// Where `Engine::rail_layout` keeps the saved layout (`setting:` + `server_life::RAIL_SETTING`).
const RAIL_META_KEY: &str = "setting:rail.layout";

impl<'de> DeserializeSeed<'de> for Threads<'_, '_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Threads<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an object of conversation threads")
    }
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<(), A::Error> {
        while let Some(conv) = m.next_key::<String>()? {
            if valid_id(&conv) {
                m.next_value_seed(Thread { ctx: self.ctx, conv, channel: self.channel })?;
            } else {
                m.next_value::<IgnoredAny>()?;
                self.ctx.borrow_mut().stats.skipped += 1;
            }
        }
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Thread<'_, '_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Thread<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an array of messages")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<(), A::Error> {
        while s.next_element_seed(RowSeed { ctx: self.ctx, conv: &self.conv, channel: self.channel })?.is_some() {}
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for RowSeed<'_, '_, '_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        let row = Value::deserialize(d)?;
        self.ctx.borrow_mut().row(self.conv, self.channel, &row).map_err(de::Error::custom)
    }
}

/// Validate and merge a decrypted payload into the store, all or nothing.
pub fn import_vault(store: &mut Store, bytes: &[u8], me: &str, my_device: &str, now_ms: i64) -> Result<ImportStats, ImportError> {
    if bytes.len() > MAX_PLAINTEXT_BYTES {
        return Err(ImportError::Refused(Refusal::TooLarge));
    }
    classify_vault(bytes, me).map_err(ImportError::Refused)?;
    let refusal: Cell<Option<Refusal>> = Cell::new(None);
    let out = store.tx(|c| {
        let ctx = RefCell::new(Import {
            c,
            me,
            my_device,
            now_ms,
            topics: vec![],
            saves: None,
            pinned: None,
            channel_pins: None,
            rail_kv: serde_json::Map::new(),
            stats: ImportStats::default(),
            rows_seen: 0,
            touched: BTreeSet::new(),
            device_users: HashMap::new(),
            authors: HashSet::new(),
            reactions: vec![],
            db_error: None,
            too_large: false,
        });
        let mut de = serde_json::Deserializer::from_slice(bytes);
        let parsed = de::Deserializer::deserialize_map(&mut de, Root(&ctx)).and_then(|_| de.end());
        let mut imp = ctx.into_inner();
        if let Some(e) = imp.db_error.take() {
            return Err(e);
        }
        if let Err(e) = parsed {
            refusal.set(Some(if imp.too_large { Refusal::TooLarge } else if e.is_data() { Refusal::Unrecognised } else { Refusal::Unreadable }));
            return Err(StoreError::Invalid("history payload refused".into()));
        }
        imp.finish()?;
        Ok(imp.stats)
    });
    match (out, refusal.get()) {
        (Ok(stats), _) => Ok(stats),
        (Err(_), Some(r)) => Err(ImportError::Refused(r)),
        (Err(e), None) => Err(ImportError::Store(e)),
    }
}

// ── export ────────────────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub enum ExportError {
    TooLarge,
    Store(StoreError),
}

impl From<StoreError> for ExportError {
    fn from(e: StoreError) -> Self {
        ExportError::Store(e)
    }
}

pub struct Exported {
    pub plaintext: Zeroizing<Vec<u8>>,
    pub message_count: u32,
}

/// One growing `{ "<conversation>": [row, …], … }` body.
#[derive(Default)]
struct ThreadWriter {
    buf: Vec<u8>,
    current: Option<String>,
}

impl ThreadWriter {
    fn push(&mut self, conv: &str, row: &Value) {
        if self.current.as_deref() != Some(conv) {
            if self.current.is_some() {
                self.buf.extend_from_slice(b"],");
            }
            let _ = serde_json::to_writer(&mut self.buf, conv);
            self.buf.extend_from_slice(b":[");
            self.current = Some(conv.to_owned());
        } else {
            self.buf.push(b',');
        }
        let _ = serde_json::to_writer(&mut self.buf, row);
    }
    fn finish(mut self) -> Vec<u8> {
        if self.current.is_some() {
            self.buf.push(b']');
        }
        self.buf
    }
}

/// This device's saved rail layout as desktop `kv` entries, `None` when it never saved one.
pub fn rail_kv(c: &Connection) -> cl_store::Result<Option<serde_json::Map<String, Value>>> {
    let Some(raw) = repo::meta_get(c, RAIL_META_KEY)? else { return Ok(None) };
    let layout = crate::rail::parse_str(&raw);
    Ok(Some(crate::rail::to_kv(&layout).into_iter().collect()))
}

/// Build the payload from this device's store. `range_days` keeps only the last N days
/// (a pinned message is kept regardless, as on desktop).
pub fn export_vault(c: &Connection, me: &str, my_device: &str, range_days: Option<u32>, now_ms: i64) -> Result<Exported, ExportError> {
    let cutoff = range_days.map(|d| to_iso(now_ms - i64::from(d) * 86_400_000));
    let convs = repo::conversations(c)?;
    let known: HashSet<&str> = convs.iter().map(|v| v.id.as_str()).collect();
    let mut pinned_by: HashMap<String, Vec<String>> = HashMap::new();
    for (container, msg, pinned, _) in repo::all_pins(c)? {
        if pinned {
            pinned_by.entry(container).or_default().push(msg);
        }
    }
    let pinned_ids: HashSet<&str> = pinned_by.values().flatten().map(String::as_str).collect();

    let (mut dm, mut chan) = (ThreadWriter::default(), ThreadWriter::default());
    let mut count = 0u32;
    let mut too_large = false;
    let mut sent_ids: HashSet<String> = HashSet::new();
    repo::for_each_exportable(c, &mut |m, server_id| {
        if cutoff.as_deref().is_some_and(|cut| m.order_at.as_str() < cut) && !pinned_ids.contains(m.id.as_str()) {
            return Ok(true);
        }
        let Ok(content) = serde_json::from_str::<Value>(&m.content_json) else { return Ok(true) };
        let channel = !known.contains(m.conversation_id.as_str());
        let mut row = json!({
            "id": if channel { server_id.clone().unwrap_or_else(|| m.id.clone()) } else { m.id.clone() },
            "content": content,
            "sender_device_id": m.author_device_id.clone().unwrap_or_default(),
            "sender_user_id": m.author_user_id,
            "timestamp": m.order_at,
        });
        if channel {
            row["conversation_id"] = m.conversation_id.clone().into();
        }
        if m.edited_at.is_some() {
            row["edited"] = true.into();
        }
        let mut by_emoji: serde_json::Map<String, Value> = serde_json::Map::new();
        for (user, emoji) in repo::reactions(c, &m.id)? {
            by_emoji.entry(emoji).or_insert_with(|| json!([])).as_array_mut().expect("array").push(user.into());
        }
        if !by_emoji.is_empty() {
            row["reactions"] = Value::Object(by_emoji);
        }
        if channel { chan.push(&m.conversation_id, &row) } else { dm.push(&m.conversation_id, &row) }
        sent_ids.insert(m.id);
        count += 1;
        if dm.buf.len() + chan.buf.len() > MAX_TRANSFER_BYTES - 64 * 1024 {
            too_large = true;
            return Ok(false);
        }
        Ok(true)
    })?;
    if too_large {
        return Err(ExportError::TooLarge);
    }

    let topics: Vec<Value> = convs
        .iter()
        .map(|v| json!({ "conversation_id": v.id, "type": v.kind, "title": v.title, "other_user_id": v.other_user_id, "created_at": v.created_at }))
        .collect();
    let saves: Vec<String> = repo::saved_ids(c)?.into_iter().filter(|id| sent_ids.contains(id)).collect();
    let (mut dm_pins, mut chan_pins) = (serde_json::Map::new(), serde_json::Map::new());
    for (container, ids) in &pinned_by {
        let target = if known.contains(container.as_str()) { &mut dm_pins } else { &mut chan_pins };
        target.insert(container.clone(), ids.clone().into());
    }
    let mut head = json!({
        "version": VAULT_VERSION,
        "userId": me,
        "deviceId": my_device,
        "topics": topics,
        "transferMeta": {
            "range_days": range_days,
            "include_attachments": false,
            "included_message_count": count,
            "included_attachment_count": 0,
            "included_byte_size": 0,
            "exported_at": to_iso(now_ms),
        },
    });
    if !saves.is_empty() {
        head["retentionSaves"] = json!({ "savedMessageIds": saves, "savedAttachmentIds": [] });
    }
    if !dm_pins.is_empty() {
        head["pinnedMessages"] = Value::Object(dm_pins);
    }
    if !chan_pins.is_empty() {
        head["localChannelPins"] = Value::Object(chan_pins);
    }
    // The server rail (order + folders), in desktop's `kv` form, when this device has one saved:
    // desktop's importer applies it (and a backup carries it the same way).
    let mut kv = rail_kv(c)?.unwrap_or_default();
    // Collapsed categories / sub-categories, like desktop's transfer (subcategories lane).
    kv.extend(crate::collapse_kv::export(c));
    // Message styles: the "My styles" library, its sync meta and the reader's mode (desktop's transfer carries them).
    kv.extend(crate::own_sync::card_styles::export_kv(c));
    kv.extend(crate::own_sync::themes::export_kv(c));
    if !kv.is_empty() {
        head["kv"] = Value::Object(kv);
    }
    // `history` is always present (an empty object is a valid wrapped vault); the object is
    // assembled by hand so the thread bodies are written once, not re-parsed.
    let mut out = serde_json::to_vec(&head).map_err(|e| StoreError::Invalid(e.to_string()))?;
    out.pop(); // the closing brace
    out.extend_from_slice(b",\"history\":{");
    out.extend(dm.finish());
    out.push(b'}');
    let chan_body = chan.finish();
    if !chan_body.is_empty() {
        out.extend_from_slice(b",\"channelHistory\":{");
        out.extend(chan_body);
        out.push(b'}');
    }
    out.push(b'}');
    if out.len() > MAX_TRANSFER_BYTES - 64 * 1024 {
        return Err(ExportError::TooLarge);
    }
    Ok(Exported { plaintext: Zeroizing::new(out), message_count: count })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_store::repo::Conversation;

    const ME: &str = "u-me";
    const NOW: i64 = 1_800_000_000_000;

    fn store() -> Store {
        Store::open_in_memory(&[5; 32]).unwrap()
    }

    fn msg(id: &str, conv: &str, author: &str, text: &str, at: &str) -> Message {
        Message {
            id: id.into(),
            conversation_id: conv.into(),
            author_user_id: Some(author.into()),
            author_device_id: Some(format!("dev-{author}")),
            kind: "text".into(),
            content_json: json!({ "type": "text", "text": text, "client_msg_id": id }).to_string(),
            body_text: Some(text.into()),
            sent_at: at.into(),
            order_at: at.into(),
            status: if author == ME { "sent".into() } else { "received".into() },
            edited_at: None,
            deleted: false,
            placeholder: false,
            saved: false,
            reply_to_id: None,
        }
    }

    fn import(s: &mut Store, v: &Value) -> Result<ImportStats, ImportError> {
        import_vault(s, v.to_string().as_bytes(), ME, "my-dev", NOW)
    }

    fn refused(r: Result<ImportStats, ImportError>) -> Refusal {
        match r {
            Err(ImportError::Refused(x)) => x,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn row_count(s: &Store) -> i64 {
        s.conn().query_row("SELECT count(*) FROM messages", [], |r| r.get(0)).unwrap()
    }

    /// A payload in exactly the shape desktop's `buildLocalVault` writes (DM + channel, a
    /// reaction by DEVICE id in the DM, by user id in the channel, an edit, a pin, a save).
    fn desktop_vault() -> Value {
        json!({
            "version": 4, "userId": ME, "deviceId": "desktop-1",
            "topics": [{ "conversation_id": "c1", "type": "dm", "title": null, "other_user_id": "u-bob", "created_at": "2026-11-01T00:00:00.000Z" }],
            "history": { "c1": [
                { "id": "m1", "content": { "type": "text", "text": "hi", "client_msg_id": "m1" }, "sender_device_id": "dev-bob", "sender_user_id": "u-bob",
                  "timestamp": "2026-11-02T10:00:00.000Z", "reactions": { "👍": ["desktop-1", "dev-bob"] } },
                { "id": "m2", "content": { "type": "text", "text": "hello (edited)", "client_msg_id": "m2", "reply_to_id": "m1" }, "sender_device_id": "desktop-1", "sender_user_id": ME,
                  "timestamp": "2026-11-02T10:01:00.000Z", "edited": true },
                { "id": "m3", "content": { "type": "attachment", "client_msg_id": "m3", "attachment_id": "att-1", "mime": "image/png", "byte_size": 12, "file_key_b64": "k", "file_nonce_b64": "n", "filename": "a.png" },
                  "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": "2026-11-02T10:02:00.000Z" }
            ] },
            "channelHistory": { "ch1": [
                { "id": "srv-1", "content": { "type": "text", "text": "in channel", "client_msg_id": "cm-1" }, "sender_device_id": "dev-bob", "sender_user_id": "u-bob",
                  "timestamp": "2026-11-02T11:00:00.000Z", "conversation_id": "ch1", "reactions": { "🎉": ["u-bob"] } }
            ] },
            "retentionSaves": { "savedMessageIds": ["m1"], "savedAttachmentIds": [] },
            "pinnedMessages": { "c1": ["m2"] },
            "voiceSettings": { "inputGain": 3 }, "kv": { "x": "y" }, "appPrefs": {}, "attachmentBlobs": { "att-1": "AAAA" },
            "transferMeta": { "range_days": 30, "include_attachments": true, "included_message_count": 4, "included_attachment_count": 1, "included_byte_size": 3, "exported_at": "2026-11-12T00:00:00.000Z" }
        })
    }

    #[test]
    fn imports_a_desktop_payload_and_keeps_saved_reactions_edits_replies_attachments_pins() {
        let mut s = store();
        let st = import(&mut s, &desktop_vault()).unwrap();
        assert_eq!((st.messages, st.duplicates, st.skipped), (4, 0, 0));
        assert_eq!(st.conversations, vec!["c1".to_string(), "ch1".to_string()]);
        let c = s.conn();
        let m1 = repo::message(c, "m1").unwrap().unwrap();
        assert!(m1.saved && m1.status == "received" && m1.author_user_id.as_deref() == Some("u-bob"));
        assert_eq!(m1.sent_at, "2026-11-02T10:00:00.000Z");
        // DM reactions are keyed by DEVICE: both resolve through the rows' own sender fields
        // (dev-bob sent m1, desktop-1 sent m2 as this account).
        assert_eq!(repo::reactions(c, "m1").unwrap(), vec![("u-bob".to_string(), "👍".to_string()), (ME.to_string(), "👍".to_string())]);
        let m2 = repo::message(c, "m2").unwrap().unwrap();
        assert!(m2.edited_at.is_some() && m2.status == "sent" && m2.reply_to_id.as_deref() == Some("m1"));
        let m3 = repo::message(c, "m3").unwrap().unwrap();
        assert_eq!(m3.kind, "attachment");
        let md = repo::media(c, "att-1").unwrap().unwrap();
        assert_eq!((md.mime.as_str(), md.byte_size, md.state.as_str()), ("image/png", 12, "remote"));
        // Channel row: the client_msg_id is the id, the row's id is the server id.
        let ch = repo::message(c, "cm-1").unwrap().unwrap();
        assert_eq!(ch.conversation_id, "ch1");
        assert_eq!(repo::server_id_of(c, "cm-1").unwrap().as_deref(), Some("srv-1"));
        assert_eq!(repo::reactions(c, "cm-1").unwrap(), vec![("u-bob".to_string(), "🎉".to_string())]);
        assert_eq!(repo::pinned_ids(c, "c1").unwrap(), vec!["m2".to_string()]);
        // The topic created the conversation with desktop's metadata.
        let conv = repo::conversations(c).unwrap().into_iter().find(|v| v.id == "c1").unwrap();
        assert_eq!((conv.kind.as_str(), conv.other_user_id.as_deref()), ("dm", Some("u-bob")));
    }

    #[test]
    fn reimport_is_idempotent() {
        let mut s = store();
        import(&mut s, &desktop_vault()).unwrap();
        let before = row_count(&s);
        let again = import(&mut s, &desktop_vault()).unwrap();
        assert_eq!((again.messages, again.duplicates), (0, 4));
        assert_eq!(row_count(&s), before);
        assert_eq!(repo::reactions(s.conn(), "m1").unwrap().len(), 2);
        assert_eq!(repo::pinned_ids(s.conn(), "c1").unwrap().len(), 1);
    }

    #[test]
    fn an_existing_message_wins_and_a_local_unpin_outranks_an_imported_pin() {
        let mut s = store();
        s.tx(|c| {
            repo::ensure_conversation(c, "c1", "t")?;
            repo::insert_message(c, &msg("m1", "c1", "u-bob", "LOCAL TEXT", "2026-11-02T10:00:00.000Z"))?;
            repo::apply_pin_op(c, "c1", "m2", false, 5_000)?;
            Ok(())
        }).unwrap();
        import(&mut s, &desktop_vault()).unwrap();
        assert_eq!(repo::message(s.conn(), "m1").unwrap().unwrap().body_text.as_deref(), Some("LOCAL TEXT"));
        assert!(repo::pinned_ids(s.conn(), "c1").unwrap().is_empty());
    }

    #[test]
    fn account_binding_wrong_missing_and_malformed_owner_are_refused_without_a_write() {
        let mut s = store();
        let mut v = desktop_vault();
        v["userId"] = "someone-else".into();
        assert_eq!(refused(import(&mut s, &v)), Refusal::WrongAccount);
        for bad in [json!(42), json!(""), json!(null), json!(["u-me"])] {
            let mut v = desktop_vault();
            v["userId"] = bad;
            assert_eq!(refused(import(&mut s, &v)), Refusal::MissingAccount);
        }
        let mut v = desktop_vault();
        v.as_object_mut().unwrap().remove("userId");
        assert_eq!(refused(import(&mut s, &v)), Refusal::MissingAccount);
        assert_eq!(row_count(&s), 0);
        // Positive control: the same payload with the right owner imports.
        assert!(import(&mut s, &desktop_vault()).is_ok());
    }

    #[test]
    fn userid_after_the_history_is_still_checked_before_any_write() {
        // Key order is the sender's choice: put the wrong owner LAST.
        let mut s = store();
        let text = r#"{"history":{"c1":[{"id":"m1","content":{"type":"text","text":"x"},"timestamp":"2026-11-02T10:00:00.000Z"}]},"topics":[],"userId":"other"}"#;
        assert_eq!(refused(import_vault(&mut s, text.as_bytes(), ME, "d", NOW)), Refusal::WrongAccount);
        assert_eq!(row_count(&s), 0);
    }

    #[test]
    fn malformed_payloads_are_refused_and_change_nothing() {
        let mut s = store();
        let cases: Vec<(&str, Vec<u8>, Refusal)> = vec![
            ("not json", b"{\"history\": {".to_vec(), Refusal::Unreadable),
            ("trailing junk", b"{\"userId\":\"u-me\",\"topics\":[],\"history\":{}} x".to_vec(), Refusal::Unreadable),
            ("array", b"[[{\"id\":\"m\"}]]".to_vec(), Refusal::Unrecognised),
            ("string", b"\"just text\"".to_vec(), Refusal::Unrecognised),
            ("null", b"null".to_vec(), Refusal::Unrecognised),
            ("empty object", b"{}".to_vec(), Refusal::Unrecognised),
            ("bare dump", br#"{"c1":[{"id":"m"}]}"#.to_vec(), Refusal::Unrecognised),
            ("history without topics", json!({"userId": ME, "history": {}}).to_string().into_bytes(), Refusal::Unrecognised),
            ("topics without history", json!({"userId": ME, "topics": []}).to_string().into_bytes(), Refusal::Unrecognised),
            ("history is an array", json!({"userId": ME, "topics": [], "history": []}).to_string().into_bytes(), Refusal::Unrecognised),
            ("topics is an object", json!({"userId": ME, "topics": {}, "history": {}}).to_string().into_bytes(), Refusal::Unrecognised),
            ("a thread that is not an array", json!({"userId": ME, "topics": [], "history": {"c1": "nope"}}).to_string().into_bytes(), Refusal::Unrecognised),
            ("channelHistory of numbers", json!({"userId": ME, "topics": [], "history": {}, "channelHistory": {"c": 5}}).to_string().into_bytes(), Refusal::Unrecognised),
            ("channelHistory is an array", json!({"userId": ME, "topics": [], "history": {}, "channelHistory": []}).to_string().into_bytes(), Refusal::Unrecognised),
            ("version zero", json!({"userId": ME, "topics": [], "history": {}, "version": 0}).to_string().into_bytes(), Refusal::Unrecognised),
            ("version a string", json!({"userId": ME, "topics": [], "history": {}, "version": "4"}).to_string().into_bytes(), Refusal::Unrecognised),
            ("the old mobile vault", json!({"v": 5, "userId": ME, "tables": {"messages": []}, "history": {}, "channelHistory": {}, "kv": {}}).to_string().into_bytes(), Refusal::MobileFormat),
        ];
        for (name, bytes, want) in cases {
            assert_eq!(refused(import_vault(&mut s, &bytes, ME, "d", NOW)), want, "{name}");
        }
        assert_eq!(row_count(&s), 0);
        assert!(repo::conversations(s.conn()).unwrap().is_empty());
    }

    #[test]
    fn a_payload_that_breaks_half_way_rolls_everything_back() {
        let mut s = store();
        // Valid rows first, then a thread that is not an array: the parse fails after writes began.
        let text = r#"{"userId":"u-me","topics":[],"history":{"c1":[{"id":"m1","content":{"type":"text","text":"x"},"timestamp":"2026-11-02T10:00:00.000Z"}],"c2":"boom"}}"#;
        assert_eq!(refused(import_vault(&mut s, text.as_bytes(), ME, "d", NOW)), Refusal::Unrecognised);
        assert_eq!(row_count(&s), 0);
        assert!(repo::conversations(s.conn()).unwrap().is_empty());
        // Truncated mid-row.
        let cut = &desktop_vault().to_string().into_bytes()[..400];
        assert!(import_vault(&mut s, cut, ME, "d", NOW).is_err());
        assert_eq!(row_count(&s), 0);
    }

    #[test]
    fn bad_rows_are_skipped_not_imported_and_do_not_stop_the_good_ones() {
        let mut s = store();
        let big = "x".repeat(MAX_TEXT_CHARS + 1);
        let v = json!({
            "userId": ME, "topics": [], "history": { "c1": [
                "not an object",
                { "id": "", "content": { "type": "text", "text": "a" }, "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "a".repeat(129), "content": { "type": "text", "text": "a" }, "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "no-content", "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "text-is-a-number", "content": { "type": "text", "text": 5 }, "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "bad-ts", "content": { "type": "text", "text": "a" }, "timestamp": "yesterday" },
                { "id": "huge", "content": { "type": "text", "text": big }, "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "an-edit", "content": { "type": "edit", "target_id": "x", "text": "y" }, "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "stand-in", "content": { "type": "system", "kind": "encrypted" }, "timestamp": "2026-11-02T10:00:00.000Z" },
                { "id": "good", "content": { "type": "text", "text": "ok" }, "timestamp": "2026-11-02T10:00:00.000Z", "sender_user_id": 7 },
            ], "": [ { "id": "z" } ] }
        });
        let st = import(&mut s, &v).unwrap();
        assert_eq!(st.messages, 1);
        assert_eq!(st.skipped, 10);
        assert_eq!(row_count(&s), 1);
        // A non-string sender is dropped, not coerced.
        assert_eq!(repo::message(s.conn(), "good").unwrap().unwrap().author_user_id, None);
    }

    #[test]
    fn an_own_row_without_a_user_id_is_filed_under_the_account_by_its_device() {
        // Desktop rows can carry only `sender_device_id` (isOwnRow falls back to the device set).
        let mut s = store();
        let v = json!({ "userId": ME, "topics": [], "history": { "c1": [
            { "id": "mine-1", "content": { "type": "text", "text": "from my desktop" }, "timestamp": "2026-11-02T10:00:00.000Z", "sender_user_id": ME, "sender_device_id": "dev-desktop" },
            { "id": "mine-2", "content": { "type": "text", "text": "no user id" }, "timestamp": "2026-11-02T10:01:00.000Z", "sender_device_id": "dev-desktop" },
            { "id": "mine-3", "content": { "type": "text", "text": "this phone" }, "timestamp": "2026-11-02T10:02:00.000Z", "sender_device_id": "my-dev" },
            { "id": "theirs", "content": { "type": "text", "text": "hello" }, "timestamp": "2026-11-02T10:03:00.000Z", "sender_user_id": "u-bob", "sender_device_id": "dev-bob" },
            { "id": "nobody", "content": { "type": "text", "text": "who" }, "timestamp": "2026-11-02T10:04:00.000Z", "sender_device_id": "dev-stranger" },
        ] } });
        import(&mut s, &v).unwrap();
        let get = |id: &str| repo::message(s.conn(), id).unwrap().unwrap();
        for id in ["mine-1", "mine-2", "mine-3"] {
            assert_eq!((get(id).author_user_id.as_deref(), get(id).status.as_str()), (Some(ME), "sent"), "{id}");
        }
        assert_eq!(get("theirs").author_user_id.as_deref(), Some("u-bob"));
        assert_eq!(get("nobody").author_user_id, None, "an unidentifiable device is not guessed");
    }

    #[test]
    fn a_reaction_by_a_device_nothing_identifies_is_dropped_not_guessed() {
        let mut s = store();
        let v = json!({ "userId": ME, "topics": [], "history": { "c1": [
            { "id": "m1", "content": { "type": "text", "text": "x" }, "sender_user_id": "u-bob", "sender_device_id": "dev-bob", "timestamp": "2026-11-02T10:00:00.000Z",
              "reactions": { "👍": ["mystery-device", "dev-bob"] } } ] } });
        import(&mut s, &v).unwrap();
        assert_eq!(repo::reactions(s.conn(), "m1").unwrap(), vec![("u-bob".to_string(), "👍".to_string())]);
    }

    #[test]
    fn a_future_timestamp_is_clamped() {
        let mut s = store();
        let v = json!({ "userId": ME, "topics": [], "history": { "c1": [
            { "id": "f", "content": { "type": "text", "text": "x" }, "timestamp": "2999-01-01T00:00:00.000Z" } ] } });
        import(&mut s, &v).unwrap();
        assert_eq!(repo::message(s.conn(), "f").unwrap().unwrap().order_at, to_iso(NOW));
    }

    #[test]
    fn export_then_import_round_trips_into_another_device() {
        let mut a = store();
        a.tx(|c| {
            repo::upsert_conversation(c, &Conversation { id: "c1".into(), kind: "dm".into(), title: None, other_user_id: Some("u-bob".into()), created_at: "2026-11-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None })?;
            repo::insert_message(c, &msg("m1", "c1", "u-bob", "hi", "2026-11-02T10:00:00.000Z"))?;
            let mut mine = msg("m2", "c1", ME, "edited", "2026-11-02T10:01:00.000Z");
            mine.edited_at = Some("2026-11-02T10:05:00.000Z".into());
            mine.reply_to_id = Some("m1".into());
            mine.content_json = json!({ "type": "text", "text": "edited", "client_msg_id": "m2", "reply_to_id": "m1" }).to_string();
            repo::insert_message(c, &mine)?;
            let mut pending = msg("m-pending", "c1", ME, "never sent", "2026-11-02T10:02:00.000Z");
            pending.status = "pending".into();
            repo::insert_message(c, &pending)?;
            let mut gone = msg("m-gone", "c1", ME, "deleted", "2026-11-02T10:03:00.000Z");
            gone.deleted = true;
            repo::insert_message(c, &gone)?;
            repo::insert_message(c, &msg("ch-1", "chan-9", "u-bob", "channel talk", "2026-11-02T11:00:00.000Z"))?;
            repo::set_server_id(c, "ch-1", "srv-77")?;
            repo::set_saved(c, "m1", true, 1)?;
            repo::set_reaction(c, "m1", ME, "👍", true)?;
            repo::apply_pin_op(c, "c1", "m2", true, 9)?;
            Ok(())
        }).unwrap();
        let out = export_vault(a.conn(), ME, "dev-a", None, NOW).unwrap();
        assert_eq!(out.message_count, 3);
        let v: Value = serde_json::from_slice(&out.plaintext).unwrap();
        assert_eq!(v["version"], 4);
        assert_eq!(v["userId"], ME);
        assert_eq!(v["history"]["c1"].as_array().unwrap().len(), 2);
        assert_eq!(v["channelHistory"]["chan-9"][0]["id"], "srv-77");
        assert_eq!(v["history"]["c1"][1]["edited"], true);
        assert_eq!(v["history"]["c1"][0]["reactions"]["👍"][0], ME);
        assert_eq!(v["retentionSaves"]["savedMessageIds"][0], "m1");
        assert_eq!(v["pinnedMessages"]["c1"][0], "m2");
        assert_eq!(v["transferMeta"]["included_message_count"], 3);
        assert!(!out.plaintext.windows(10).any(|w| w == b"m-pending\""), "unsent / deleted rows never leave");

        let mut b = store();
        let st = import_vault(&mut b, &out.plaintext, ME, "dev-b", NOW).unwrap();
        assert_eq!(st.messages, 3);
        let c = b.conn();
        let m2 = repo::message(c, "m2").unwrap().unwrap();
        assert!(m2.edited_at.is_some() && m2.reply_to_id.as_deref() == Some("m1") && m2.status == "sent");
        assert!(repo::message(c, "m1").unwrap().unwrap().saved);
        assert_eq!(repo::reactions(c, "m1").unwrap(), vec![(ME.to_string(), "👍".to_string())]);
        assert_eq!(repo::pinned_ids(c, "c1").unwrap(), vec!["m2".to_string()]);
        assert!(repo::message(c, "m-pending").unwrap().is_none() && repo::message(c, "m-gone").unwrap().is_none());
        assert_eq!(repo::message(c, "ch-1").unwrap().unwrap().conversation_id, "chan-9");
        // And a payload meant for another account is refused by the same importer.
        let mut other = store();
        assert_eq!(refused(import_vault(&mut other, &out.plaintext, "u-other", "d", NOW)), Refusal::WrongAccount);
    }

    #[test]
    fn export_range_keeps_recent_and_pinned_and_an_empty_store_exports_a_valid_empty_vault() {
        let mut a = store();
        a.tx(|c| {
            repo::ensure_conversation(c, "c1", "t")?;
            repo::insert_message(c, &msg("old", "c1", "u-bob", "old", "2026-01-01T00:00:00.000Z"))?;
            repo::insert_message(c, &msg("old-pinned", "c1", "u-bob", "old pinned", "2026-01-02T00:00:00.000Z"))?;
            repo::apply_pin_op(c, "c1", "old-pinned", true, 3)?;
            repo::insert_message(c, &msg("new", "c1", "u-bob", "new", &to_iso(NOW - 86_400_000)))?;
            Ok(())
        }).unwrap();
        let out = export_vault(a.conn(), ME, "d", Some(30), NOW).unwrap();
        let v: Value = serde_json::from_slice(&out.plaintext).unwrap();
        let ids: Vec<&str> = v["history"]["c1"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["old-pinned", "new"]);
        assert_eq!(v["transferMeta"]["range_days"], 30);

        let empty = store();
        let out = export_vault(empty.conn(), ME, "d", None, NOW).unwrap();
        let v: Value = serde_json::from_slice(&out.plaintext).unwrap();
        assert_eq!((v["history"].clone(), v["topics"].clone()), (json!({}), json!([])));
        let mut b = store();
        assert_eq!(import_vault(&mut b, &out.plaintext, ME, "d", NOW).unwrap().messages, 0);
    }

    /// Desktop's history transfer / backup carries the server rail in `kv`
    /// (`cipherline_server_rail_layout_{uid}` + the legacy flat order). It replaces this
    /// device's layout; a vault without it leaves the layout alone; the rest of `kv` is ignored.
    #[test]
    fn a_desktop_vault_kv_rail_layout_is_applied_and_exported_back() {
        let mut s = store();
        s.tx(|c| repo::meta_set(c, RAIL_META_KEY, r#"{"v":2,"items":["old"]}"#)).unwrap();
        let mut v = desktop_vault();
        v["kv"] = json!({
            "x": "y",
            "cipherline_home_pins_{uid}": "[]",
            "cipherline_server_rail_layout_{uid}": "{\"v\":2,\"items\":[\"s2\",{\"id\":\"fk1\",\"name\":\"Work\",\"color\":\"ok\",\"servers\":[\"s1\",\"s3\"]}]}",
            "cipherline_server_rail_order_{uid}": "[\"s2\",\"s1\",\"s3\"]",
        });
        let st = import(&mut s, &v).unwrap();
        assert!(st.rail_layout);
        let saved = crate::rail::parse_str(&repo::meta_get(s.conn(), RAIL_META_KEY).unwrap().unwrap());
        assert_eq!(crate::rail::flatten_server_ids(&saved), vec!["s2", "s1", "s3"]);
        assert!(matches!(&saved.items[1], crate::rail::RailItem::Folder(f) if f.name == "Work" && f.color.as_deref() == Some("ok")));
        // Export carries it back in desktop's kv form, and only the rail keys.
        let out = export_vault(s.conn(), ME, "d", None, NOW).unwrap();
        let ev: Value = serde_json::from_slice(&out.plaintext).unwrap();
        let kv = ev["kv"].as_object().unwrap();
        assert_eq!(kv.len(), 2);
        let back: Value = serde_json::from_str(kv["cipherline_server_rail_layout_{uid}"].as_str().unwrap()).unwrap();
        assert_eq!(back["items"][1]["servers"], json!(["s1", "s3"]));
        assert_eq!(kv["cipherline_server_rail_order_{uid}"], json!(r#"["s2","s1","s3"]"#));
        // Into a second device: same layout.
        let mut b = store();
        assert!(import_vault(&mut b, &out.plaintext, ME, "d2", NOW).unwrap().rail_layout);
        assert_eq!(crate::rail::parse_str(&repo::meta_get(b.conn(), RAIL_META_KEY).unwrap().unwrap()), saved);
        // A vault with no rail keys (desktop_vault's kv is {"x":"y"}) leaves a layout alone.
        let st = import(&mut b, &desktop_vault()).unwrap();
        assert!(!st.rail_layout);
        assert_eq!(crate::rail::parse_str(&repo::meta_get(b.conn(), RAIL_META_KEY).unwrap().unwrap()), saved);
        // A device that never saved a layout exports no kv at all (desktop keeps its own).
        let empty = export_vault(store().conn(), ME, "d", None, NOW).unwrap();
        assert!(serde_json::from_slice::<Value>(&empty.plaintext).unwrap().get("kv").is_none());
    }

    // ── placeholder healing through a real import (decrypt-gaps D1-D3) ──

    fn put_ph(s: &mut Store, id: &str, reason: &str, at: &str) {
        s.tx(|c| {
            repo::ensure_conversation(c, "c1", "2026-11-01T00:00:00.000Z")?;
            repo::insert_message(c, &Message {
                id: id.into(), conversation_id: "c1".into(), author_user_id: None, author_device_id: None, kind: "placeholder".into(),
                content_json: json!({ "type": "placeholder", "reason": reason }).to_string(), body_text: None, sent_at: at.into(), order_at: at.into(),
                status: "received".into(), edited_at: None, deleted: false, placeholder: true, saved: false, reply_to_id: None,
            }).map(|_| ())
        }).unwrap();
    }

    fn one_row_vault(id: &str, at: &str) -> Value {
        json!({ "version": 4, "userId": ME, "deviceId": "desktop-1",
            "topics": [{ "conversation_id": "c1", "type": "dm", "title": null, "other_user_id": "u-bob", "created_at": "2026-11-01T00:00:00.000Z" }],
            "history": { "c1": [{ "id": id, "content": { "type": "text", "text": "hi", "client_msg_id": id }, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": at }] } })
    }

    #[test]
    fn an_import_replaces_an_undecryptable_placeholder_and_counts_it_but_never_an_unverified_one() {
        let mut s = store();
        put_ph(&mut s, "ph:a", "undecryptable", "2026-11-02T10:00:00.800Z");
        put_ph(&mut s, "ph:b", "unverified", "2026-11-02T20:00:00.300Z");
        let st = import(&mut s, &one_row_vault("m1", "2026-11-02T10:00:00.000Z")).unwrap();
        assert_eq!((st.messages, st.healed, st.heal_declined), (1, 1, 0));
        assert!(repo::message(s.conn(), "ph:a").unwrap().is_none());
        assert_eq!(repo::meta_get(s.conn(), repo::HEALED_COUNT_KEY).unwrap().as_deref(), Some("1"), "persisted");
        let st = import(&mut s, &one_row_vault("m2", "2026-11-02T20:00:00.000Z")).unwrap();
        assert_eq!((st.messages, st.healed), (1, 0));
        assert!(repo::message(s.conn(), "ph:b").unwrap().is_some(), "an unverified placeholder is evidence, not a copy of the imported message");
    }

    #[test]
    fn an_import_that_duplicates_a_readable_neighbour_leaves_the_placeholder_and_says_so() {
        let mut s = store();
        s.tx(|c| { repo::ensure_conversation(c, "c1", "2026-11-01T00:00:00.000Z")?; repo::insert_message(c, &msg("live-1", "c1", "u-bob", "hi", "2026-11-02T10:00:00.000Z")).map(|_| ()) }).unwrap();
        put_ph(&mut s, "ph:other", "undecryptable", "2026-11-02T10:00:01.000Z");
        let st = import(&mut s, &one_row_vault("desktop-row-1", "2026-11-02T10:00:00.200Z")).unwrap();
        assert_eq!((st.healed, st.heal_declined), (0, 1));
        assert!(repo::message(s.conn(), "ph:other").unwrap().is_some());
    }

    #[test]
    fn a_vault_system_row_with_a_message_sender_is_not_imported_but_server_shaped_ones_are() {
        let mut s = store();
        let mut v = one_row_vault("m1", "2026-11-02T10:00:00.000Z");
        v["history"]["c1"] = json!([
            { "id": "forged", "content": { "type": "system", "kind": "member_event", "event": "member_ban", "subject_user_id": "v", "actor_user_id": "m" }, "sender_user_id": "u-bob", "sender_device_id": "dev-bob", "timestamp": "2026-11-02T10:00:00.000Z" },
            { "id": "legacy-line", "content": { "type": "system", "text": "bob joined the server." }, "sender_user_id": "", "sender_device_id": "", "timestamp": "2026-11-02T10:00:01.000Z" },
            { "id": "real", "content": { "type": "text", "text": "hi", "client_msg_id": "real" }, "sender_user_id": "u-bob", "sender_device_id": "dev-bob", "timestamp": "2026-11-02T10:00:02.000Z" }
        ]);
        let st = import(&mut s, &v).unwrap();
        assert_eq!(st.messages, 1, "only the real message imports (legacy member lines never did)");
        assert!(repo::message(s.conn(), "forged").unwrap().is_none());
        assert!(repo::message(s.conn(), "real").unwrap().is_some());
    }
}
