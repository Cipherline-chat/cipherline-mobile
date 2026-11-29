//! Discord claims on the phone (docs/specs/discord-claims-mobile.md; desktop `utils/importedAuthor.ts`, `utils/discordClaims.ts`,
//! `hooks/useDiscordLink.ts`, `components/server/discordImport/*`, `ProfileDiscordSection.tsx`).
//!
//! A server that moved from Discord to Cipherline can carry the old history in as ordinary channel messages. The IMPORTER's
//! device encrypts them; the server only MARKS them. Everything that decides who a Discord account belongs to happens on the
//! server (OAuth + a keyed hash): this client never sees, sends or stores a Discord id, a hash or a token. It
//!   * asks for a one-time sign-in URL and hands it to the system browser (after checking it is OUR start page),
//!   * polls whether the link landed,
//!   * lists / claims / unclaims / reviews / deletes / reports through the API,
//!   * and, when reading a channel, shows an imported row under its original author ONLY when the server marked the row AND the
//!     decrypted `imported_from` block matches the mark (the anti-impersonation rules; there is no visible "imported" label,
//!     the mark is the control).
//!
//! The first half of this file is pure (no I/O) so it is tested on its own, with vectors taken from desktop's
//! `packages/shared/import-history.ts`.
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use cl_net::reqwest::Method;
use cl_store::repo::{self, ImportMarkRow};
use serde::Serialize;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

// ── the content block ─────────────────────────────────────────────────────────────────

pub const IMPORTED_NAME_MAX_GRAPHEMES: usize = 80;
const IMPORTED_AVATAR_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
const KNOWN_KEYS: [&str; 9] = ["v", "source", "author_ref", "kind", "name", "username", "avatar", "original_ts", "edited"];
const AVATAR_KEYS: [&str; 4] = ["attachment_id", "file_key_b64", "file_nonce_b64", "mime"];

/// The original author's picture: an ordinary E2EE attachment in the channel.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImportedAvatar {
    pub attachment_id: String,
    pub file_key_b64: String,
    pub file_nonce_b64: String,
    pub mime: String,
}

/// `ClientContent.imported_from`, parsed strictly (desktop `parseImportedFrom`: reject, never coerce).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImportedFrom {
    pub author_ref: String,
    /// `user` | `webhook` | `app`
    pub kind: String,
    pub name: String,
    pub username: Option<String>,
    pub avatar: Option<ImportedAvatar>,
    /// ISO 8601, normalised.
    pub original_ts: String,
    pub edited: bool,
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

fn is_b64(s: &str) -> bool {
    let body = s.trim_end_matches('=');
    !body.is_empty() && s.len() - body.len() <= 2 && body.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
}

/// Characters that are never shown in a name: controls, format, line / paragraph separators (desktop `HIDDEN`).
fn is_hidden(c: char) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]$").expect("static pattern")).is_match(c.encode_utf8(&mut [0; 4]))
}

fn is_mark(c: char) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^\p{M}$").expect("static pattern")).is_match(c.encode_utf8(&mut [0; 4]))
}

/// A display name from another app, made safe to show: no hidden characters, collapsed spaces, clipped (desktop `cleanImportedName`).
pub fn clean_imported_name(raw: &str) -> String {
    let nfc: String = raw.nfc().collect();
    let spaced: String = nfc.chars().map(|c| if matches!(c, '\t' | '\n' | '\r' | '\u{b}' | '\u{c}') { ' ' } else { c }).filter(|c| *c == ' ' || !is_hidden(*c)).collect();
    let collapsed = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.graphemes(true).take(IMPORTED_NAME_MAX_GRAPHEMES).collect()
}

/// Strictly parse an `imported_from` block: any unknown key, wrong type or out-of-range value makes the WHOLE block invalid, and an
/// invalid block means "render as the real sender".
pub fn parse_imported_from(raw: &Value) -> Option<ImportedFrom> {
    let o = raw.as_object()?;
    if o.keys().any(|k| !KNOWN_KEYS.contains(&k.as_str())) { return None; }
    if o.get("v")?.as_u64() != Some(1) { return None; }
    if o.get("source")?.as_str()? != "discord" { return None; }
    let author_ref = o.get("author_ref")?.as_str().filter(|s| is_uuid(s))?.to_lowercase();
    let kind = o.get("kind")?.as_str().filter(|k| matches!(*k, "user" | "webhook" | "app"))?.to_owned();
    let name = clean_imported_name(o.get("name")?.as_str()?);
    if name.is_empty() { return None; }
    let ts = o.get("original_ts")?.as_str().filter(|s| s.len() <= 40)?;
    let ms = cl_crypto::time::parse_iso_ms(ts)?;
    let mut out = ImportedFrom { author_ref, kind, name, username: None, avatar: None, original_ts: cl_crypto::time::to_iso(ms), edited: false };
    if let Some(u) = o.get("username") {
        let u = u.as_str().filter(|u| (1..=40).contains(&u.len()) && u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.'))?;
        out.username = Some(u.to_owned());
    }
    if let Some(e) = o.get("edited") {
        if e.as_bool() != Some(true) { return None; }
        out.edited = true;
    }
    if let Some(a) = o.get("avatar") {
        let a = a.as_object()?;
        if a.keys().any(|k| !AVATAR_KEYS.contains(&k.as_str())) { return None; }
        let id = a.get("attachment_id")?.as_str().filter(|s| is_uuid(s))?.to_lowercase();
        let key = a.get("file_key_b64")?.as_str().filter(|s| s.len() <= 64 && is_b64(s))?.to_owned();
        let nonce = a.get("file_nonce_b64")?.as_str().filter(|s| s.len() <= 64 && is_b64(s))?.to_owned();
        let mime = a.get("mime")?.as_str().filter(|m| IMPORTED_AVATAR_MIMES.contains(m))?.to_owned();
        out.avatar = Some(ImportedAvatar { attachment_id: id, file_key_b64: key, file_nonce_b64: nonce, mime });
    }
    Some(out)
}

/// What the SERVER says about a channel row (`import_id` + `import_author_id`; `import_claimed_user_id` joined live).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImportMark {
    pub import_id: String,
    pub import_author_id: String,
    pub claimed_user_id: Option<String>,
}

impl From<ImportMarkRow> for ImportMark {
    fn from(r: ImportMarkRow) -> Self { Self { import_id: r.import_id, import_author_id: r.author_id, claimed_user_id: r.claimed_user_id } }
}
impl From<&ImportMark> for ImportMarkRow {
    fn from(m: &ImportMark) -> Self { Self { import_id: m.import_id.clone(), author_id: m.import_author_id.clone(), claimed_user_id: m.claimed_user_id.clone() } }
}

/// Read the server's mark off a raw API row, strictly (UUIDs or nothing).
pub fn import_mark_of(row: &Value) -> Option<ImportMark> {
    let id = row.get("import_id")?.as_str().filter(|s| is_uuid(s))?;
    let author = row.get("import_author_id")?.as_str().filter(|s| is_uuid(s))?;
    let claimed = row.get("import_claimed_user_id").and_then(Value::as_str).filter(|s| is_uuid(s)).map(str::to_lowercase);
    Some(ImportMark { import_id: id.to_lowercase(), import_author_id: author.to_lowercase(), claimed_user_id: claimed })
}

/// Rules 1-3: the alternate author applies ONLY when the server marked the row AND the decrypted block is valid AND its `author_ref`
/// equals the mark. Every other case renders as the real sender.
pub fn verified_imported_from(content: &Value, mark: Option<&ImportMark>) -> Option<ImportedFrom> {
    let mark = mark?;
    if !matches!(content.get("type").and_then(Value::as_str), Some("text" | "attachment")) { return None; }
    let block = parse_imported_from(content.get("imported_from")?)?;
    (block.author_ref == mark.import_author_id.to_lowercase()).then_some(block)
}

/// Ingest gate (desktop `gateImportedFrom`): keep `imported_from` only when verified against the row's mark, replaced by its parsed,
/// cleaned form; otherwise DROP it, so nothing downstream can read an unverified block. True when the content changed.
pub fn gate_imported_from(content: &mut Value, mark: Option<&ImportMark>) -> bool {
    if content.get("imported_from").is_none() { return false; }
    let ok = verified_imported_from(content, mark);
    let Some(o) = content.as_object_mut() else { return false };
    o.remove("imported_from");
    if let Some(b) = ok {
        let mut v = json!({ "v": 1, "source": "discord", "author_ref": b.author_ref, "kind": b.kind, "name": b.name, "original_ts": b.original_ts });
        if let Some(u) = &b.username { v["username"] = u.clone().into(); }
        if b.edited { v["edited"] = true.into(); }
        if let Some(a) = &b.avatar { v["avatar"] = json!({ "attachment_id": a.attachment_id, "file_key_b64": a.file_key_b64, "file_nonce_b64": a.file_nonce_b64, "mime": a.mime }); }
        o.insert("imported_from".into(), v);
    }
    true
}

// ── name collisions (rule 6) ────────────────────────────────────────────────────────

/// Latin look-alikes from Cyrillic and Greek, digit/letter swaps and a few Latin variants (desktop `CONFUSABLES`). Only ever used to
/// ADD a disambiguator, so a false positive costs a muted "@handle", never more.
fn confusable(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a", 'в' => "b", 'е' => "e", 'ё' => "e", 'к' => "k", 'м' => "m", 'н' => "h", 'о' => "o", 'р' => "p", 'с' => "c",
        'т' => "t", 'у' => "y", 'х' => "x", 'і' => "i", 'ј' => "j", 'ѕ' => "s", 'ԁ' => "d", 'ӏ' => "l", 'ԛ' => "q", 'ԝ' => "w",
        'α' => "a", 'β' => "b", 'ε' => "e", 'η' => "n", 'ι' => "i", 'κ' => "k", 'ν' => "v", 'ο' => "o", 'ρ' => "p", 'τ' => "t",
        'υ' => "u", 'χ' => "x", 'ϲ' => "c",
        '0' => "o", '1' => "l", '3' => "e", '4' => "a", '5' => "s", '7' => "t", '8' => "b", '|' => "l", '!' => "i", '$' => "s", '@' => "a",
        'ı' => "i", 'ł' => "l", 'ø' => "o", 'ß' => "ss", 'æ' => "ae", 'œ' => "oe", 'đ' => "d", 'ħ' => "h",
        _ => return None,
    })
}

/// Fold a name for the collision check: compatibility-normalise, strip marks and hidden characters, lower-case, map look-alikes, drop
/// everything that is not a letter or digit ("A l e x", "a.l.e.x" and "ALEX" all fold to "alex").
pub fn fold_name_for_collision(name: &str) -> String {
    let base: String = name.nfkd().filter(|c| !is_mark(*c) && !is_hidden(*c)).collect::<String>().to_lowercase();
    let mut out = String::new();
    for ch in base.chars() {
        match confusable(ch) { Some(m) => out.push_str(m), None => out.push(ch) }
    }
    out.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Does an unclaimed imported author's name collide with a CURRENT member's display name or username (as this device knows them now)?
pub fn imported_name_collides<'a>(imported: &str, member_names: impl IntoIterator<Item = &'a str>) -> bool {
    let f = fold_name_for_collision(imported);
    !f.is_empty() && member_names.into_iter().any(|n| !n.is_empty() && fold_name_for_collision(n) == f)
}

/// Initial of the fallback avatar (desktop `importedInitials`).
pub fn imported_initial(name: &str) -> String {
    name.trim().chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

/// A stable hue (0-359) for the fallback avatar, from the opaque author ref, never the name (desktop `importedHue`).
pub fn imported_hue(author_ref: &str) -> u32 {
    let mut h: u32 = 0;
    for u in author_ref.encode_utf16() { h = h.wrapping_mul(31).wrapping_add(u as u32); }
    h % 360
}

/// How an imported row's author is shown (desktop `ImportedAuthorView`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImportedView {
    pub author_ref: String,
    /// `user` | `webhook` | `app`
    pub kind: String,
    /// The Cipherline user the author was claimed by, or None (unclaimed).
    pub claimed_user_id: Option<String>,
    pub name: String,
    /// "@handle" on a name collision only (unclaimed), else None.
    pub suffix: Option<String>,
    pub username: Option<String>,
    pub avatar: Option<ImportedAvatar>,
    pub original_ts: String,
    pub edited: bool,
}

/// The view of a stored row, or None when it is not (verifiably) imported.
pub fn imported_view(content_json: &str, mark: Option<&ImportMark>, member_names: &[String]) -> Option<ImportedView> {
    let content: Value = serde_json::from_str(content_json).ok()?;
    let block = verified_imported_from(&content, mark)?;
    let claimed = mark.and_then(|m| m.claimed_user_id.clone());
    let (suffix, username, avatar) = if claimed.is_some() {
        (None, None, None)
    } else if imported_name_collides(&block.name, member_names.iter().map(String::as_str)) {
        (block.username.as_ref().map(|u| format!("@{u}")), block.username.clone(), block.avatar.clone())
    } else {
        (None, block.username.clone(), block.avatar.clone())
    };
    Some(ImportedView { author_ref: block.author_ref, kind: block.kind, claimed_user_id: claimed, name: block.name, suffix, username, avatar, original_ts: block.original_ts, edited: block.edited })
}

// ── the sign-in URL ──────────────────────────────────────────────────────────────────

fn host_of(url: &str) -> Option<(String, String, String)> {
    let u = url::Url::parse(url).ok()?;
    Some((u.scheme().to_owned(), u.host_str()?.to_lowercase(), u.path().to_owned()))
}

/// The server hands back a one-time URL to open in the system browser. Only OUR sign-in start page is ever opened: https, the same host
/// as the API this client talks to, the exact path, no credentials or fragment, and nothing but a well-formed `state`. Anything else is
/// refused, so this can never become a way to open an arbitrary link (desktop `isOurDiscordStartUrl`). A dev build (API base over
/// plain http) also accepts http on the API host or a loopback host, so the dev stack can be exercised.
pub fn is_our_discord_start_url(url: &str, api_base: &str) -> bool {
    if url.len() > 512 { return false; }
    let (Ok(u), Some((api_scheme, api_host, _))) = (url::Url::parse(url), host_of(api_base)) else { return false };
    if !u.username().is_empty() || u.password().is_some() || u.fragment().is_some() { return false; }
    let host = u.host_str().unwrap_or_default().to_lowercase();
    let dev = api_scheme == "http";
    let loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "10.0.2.2");
    let scheme_ok = u.scheme() == "https" || (dev && u.scheme() == "http");
    if !scheme_ok || !(host == api_host || (dev && loopback)) { return false; }
    if u.path() != "/v1/discord/oauth/start" { return false; }
    let keys: Vec<_> = u.query_pairs().collect();
    keys.len() == 1 && keys[0].0 == "state" && keys[0].1.len() == 43 && keys[0].1.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

// ── labels and notices ───────────────────────────────────────────────────────────────

pub const CLAIMS_UNAVAILABLE_MESSAGE: &str = "Claiming imported messages isn't available on this Cipherline server yet. Try again later.";

/// A failure the UI can show. NEVER the server's raw text (a framework 404 reads "Cannot GET /v1/discord/link"): every outcome maps to
/// this feature's own wording. 404 (route absent) and 503 are the one quiet "not available yet" line; a typed server `code` gets its
/// own sentence; everything else is the caller's fallback. Offline / timeout keep the retryable "offline" line.
pub fn claim_error_message(e: &cl_net::NetError, fallback: &str) -> String {
    match e {
        cl_net::NetError::Api { status: 404, message, .. } if is_route_absent(message) => CLAIMS_UNAVAILABLE_MESSAGE.into(),
        cl_net::NetError::Api { status: 503, .. } => CLAIMS_UNAVAILABLE_MESSAGE.into(),
        cl_net::NetError::Api { status: 429, .. } => "Too many tries. Wait a few seconds and try again.".into(),
        cl_net::NetError::Api { code: Some(c), .. } if c == "DISCORD_NOT_LINKED" => "Link your Discord account first.".into(),
        cl_net::NetError::Api { code: Some(c), .. } if c == "NOT_YOUR_DISCORD_ACCOUNT" => "These messages do not belong to your linked Discord account.".into(),
        cl_net::NetError::Offline(_) | cl_net::NetError::Timeout => "You're offline. Check your connection and try again.".into(),
        _ => fallback.to_owned(),
    }
}

/// A 404 from a server that has no `/v1/discord/*` routes at all: the framework's own "Cannot GET /v1/..." (or no message). A feature 404
/// ("no claim on these messages") carries its own sentence and is an ordinary refusal, not "the server lacks the feature".
fn is_route_absent(message: &str) -> bool {
    let m = message.trim();
    m.is_empty() || m.starts_with("Cannot ") || m.eq_ignore_ascii_case("not found")
}

/// How long a server that lacks the feature is not asked again (the next app start, or the card opened after this, asks once more).
const UNAVAILABLE_TTL: std::time::Duration = std::time::Duration::from_secs(10 * 60);

fn unavailable_memory() -> &'static Mutex<std::collections::HashMap<String, std::time::Instant>> {
    static M: OnceLock<Mutex<std::collections::HashMap<String, std::time::Instant>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// "5 messages" / "1 message".
pub fn message_count_label(n: u32) -> String {
    let mut digits = n.to_string();
    let mut grouped = String::new();
    while digits.len() > 3 { let tail = digits.split_off(digits.len() - 3); grouped = format!(",{tail}{grouped}"); }
    format!("{digits}{grouped} message{}", if n == 1 { "" } else { "s" })
}

/// One person-who-imported, as desktop writes it: "@admin", plus the four-digit number when it has one; "a former member" when gone.
pub fn importer_label(importer: Option<(&str, Option<u32>)>) -> String {
    match importer {
        None => "a former member".into(),
        Some((name, d)) => format!("@{name}{}", d.map(|d| format!("#{d:04}")).unwrap_or_default()),
    }
}

/// One imported author you can claim (or hold), as `GET /discord/claims` and `.../claimable` serve it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaimableAuthor {
    pub author_id: String,
    pub server_id: String,
    pub server_name: Option<String>,
    pub claimed: bool,
    /// `manual` | `auto`
    pub claim_source: Option<String>,
    pub claimed_at: Option<String>,
    pub message_count: u32,
    /// "imported by @admin" (newest import), "a former member" when gone.
    pub importer: String,
    /// When the newest import ran (ISO), for "on <date>".
    pub imported_at: Option<String>,
    /// You are a current member (claim needs it; unclaim does not).
    pub member: bool,
}

pub fn parse_authors(v: &Value) -> Vec<ClaimableAuthor> {
    let Some(list) = v.get("authors").and_then(Value::as_array) else { return vec![] };
    let s = |a: &Value, k: &str| a.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned);
    list.iter().filter_map(|a| {
        let first = a.get("imports").and_then(Value::as_array).and_then(|i| i.first());
        let importer = first.and_then(|i| i.get("importer")).filter(|i| i.is_object()).and_then(|i| {
            Some((i.get("username")?.as_str()?.to_owned(), i.get("discriminator").and_then(Value::as_u64).map(|d| d as u32)))
        });
        Some(ClaimableAuthor {
            author_id: s(a, "author_id")?,
            server_id: s(a, "server_id")?,
            server_name: s(a, "server_name"),
            claimed: a.get("claimed").and_then(Value::as_bool) == Some(true),
            claim_source: s(a, "claim_source").filter(|c| c == "manual" || c == "auto"),
            claimed_at: s(a, "claimed_at"),
            message_count: a.get("message_count").and_then(|n| n.as_u64().or_else(|| n.as_str().and_then(|x| x.parse().ok()))).unwrap_or(0).min(u32::MAX as u64) as u32,
            importer: importer_label(importer.as_ref().map(|(n, d)| (n.as_str(), *d))),
            imported_at: first.and_then(|i| i.get("imported_at")).and_then(Value::as_str).map(str::to_owned),
            member: a.get("member").and_then(Value::as_bool) == Some(true),
        })
    }).collect()
}

/// The notices to show now: an AUTO claim not yet acknowledged ("now show as you"), or something claimable in a server you belong to that
/// you have not been told about ("you can claim"). Empty-count authors are skipped.
pub fn pending_claim_notices(authors: &[ClaimableAuthor], seen: &HashSet<String>) -> Vec<(String, ClaimableAuthor)> {
    authors.iter().filter(|a| !seen.contains(&a.author_id) && a.message_count > 0).filter_map(|a| {
        if a.claimed && a.claim_source.as_deref() == Some("auto") { Some(("auto".to_owned(), a.clone())) }
        else if !a.claimed && a.member { Some(("claimable".to_owned(), a.clone())) } else { None }
    }).collect()
}

const SEEN_KEY: &str = "discord_claims_seen";

fn parse_seen(raw: Option<&str>) -> HashSet<String> {
    let Some(v) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return HashSet::new() };
    let all: Vec<String> = v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    all.into_iter().rev().take(500).collect()
}

// ── the link status ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordStatus {
    pub available: bool,
    pub linked: bool,
    pub auto_claim: bool,
    pub verified_at: Option<String>,
    /// Your link was MOVED to another account (nothing about it, ever). Only when not linked and not yet acknowledged.
    pub moved_away_at: Option<String>,
}

pub fn parse_status(v: &Value) -> DiscordStatus {
    let linked = v.get("linked").and_then(Value::as_bool) == Some(true);
    DiscordStatus {
        available: v.get("available").and_then(Value::as_bool) == Some(true),
        linked,
        auto_claim: v.get("auto_claim").and_then(Value::as_bool) != Some(false),
        verified_at: v.get("verified_at").and_then(Value::as_str).map(str::to_owned),
        moved_away_at: v.get("moved_away_at").and_then(Value::as_str).filter(|t| !linked && cl_crypto::time::parse_iso_ms(t).is_some()).map(str::to_owned),
    }
}

/// One review row: where the author's messages are, in channels you can see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewChannel {
    pub channel_id: String,
    pub count: u32,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    pub message_ids: Vec<String>,
}

// ── the engine half ──────────────────────────────────────────────────────────────────

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn need_ids(a: &str, b: &str) -> Result<()> {
    if valid_id(a) && valid_id(b) { Ok(()) } else { Err(SyncError::State("Unknown messages".into())) }
}

fn avatar_cache() -> &'static Mutex<std::collections::HashMap<String, Option<Vec<u8>>>> {
    static C: OnceLock<Mutex<std::collections::HashMap<String, Option<Vec<u8>>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

impl Engine {
    fn discord_known_unavailable(&self) -> bool {
        let base = &self.api.config().base_url;
        let mut m = unavailable_memory().lock().unwrap_or_else(|p| p.into_inner());
        match m.get(base) { Some(t) if t.elapsed() < UNAVAILABLE_TTL => true, Some(_) => { m.remove(base); false } None => false }
    }

    fn discord_remember_unavailable(&self) {
        unavailable_memory().lock().unwrap_or_else(|p| p.into_inner()).insert(self.api.config().base_url.clone(), std::time::Instant::now());
    }

    /// Every Discord call. A server known to lack the feature is not asked at all (no retry storm from the notice host, the claim
    /// slots or a polling card); a 404 (route absent) teaches us that.
    async fn discord_call(&self, method: Method, path: &str, body: Option<Value>, fallback: &str) -> Result<Value> {
        if self.discord_known_unavailable() { return Err(SyncError::State(CLAIMS_UNAVAILABLE_MESSAGE.into())); }
        self.api.request::<Value>(method, path, body.as_ref(), true).await.map_err(|e| {
            let msg = claim_error_message(&e, fallback);
            // Only a 404 teaches us (a 503 can be a rollout, and the feature's own 503 already says "not yet"): never remember a blip.
            if matches!(&e, cl_net::NetError::Api { status: 404, message, .. } if is_route_absent(message)) { self.discord_remember_unavailable(); }
            SyncError::State(msg)
        })
    }

    /// `GET /discord/link`. A server without the feature (the routes absent, or its SQL) resolves to `available: false`: never an error.
    pub async fn discord_status(&self) -> Result<DiscordStatus> {
        match self.discord_call(Method::GET, "/discord/link", None, "Could not check your Discord link.").await {
            Ok(v) => Ok(parse_status(&v)),
            Err(SyncError::State(m)) if m == CLAIMS_UNAVAILABLE_MESSAGE => Ok(parse_status(&json!({ "available": false }))),
            Err(e) => Err(e),
        }
    }

    /// `POST /discord/link`: the one-time URL for the system browser (checked to be OUR start page).
    pub async fn discord_start_link(&self) -> Result<String> {
        let v = self.discord_call(Method::POST, "/discord/link", Some(json!({})), "Discord sign-in is unavailable right now. Try again in a minute.").await?;
        let url = v.get("url").and_then(Value::as_str).unwrap_or_default();
        if !is_our_discord_start_url(url, &self.api.config().base_url) {
            return Err(SyncError::State("Discord sign-in is unavailable right now. Try again in a minute.".into()));
        }
        Ok(url.to_owned())
    }

    /// `DELETE /discord/link`: every claim goes back to the Discord name. How many claims were released.
    pub async fn discord_unlink(&self) -> Result<u32> {
        let v = self.discord_call(Method::DELETE, "/discord/link", None, "Could not unlink Discord. Try again.").await?;
        Ok(v.get("unclaimed").and_then(Value::as_u64).unwrap_or(0) as u32)
    }

    pub async fn discord_set_auto_claim(&self, on: bool) -> Result<bool> {
        let v = self.discord_call(Method::PUT, "/discord/auto-claim", Some(json!({ "on": on })), "Could not save. Try again.").await?;
        Ok(v.get("auto_claim").and_then(Value::as_bool) == Some(true))
    }

    /// "OK" on "Your Discord link was moved": the server forgets it for every device of yours.
    pub async fn discord_ack_moved(&self) -> Result<()> {
        self.discord_call(Method::DELETE, "/discord/link/moved-notice", None, "Could not dismiss that notice. Try again.").await.map(|_| ())
    }

    /// `GET /discord/claims`: every claim you hold (any server) plus what you could claim in servers you belong to.
    pub async fn discord_claims(&self) -> Result<(bool, Vec<ClaimableAuthor>)> {
        let v = self.discord_call(Method::GET, "/discord/claims", None, "Could not load your imported messages.").await?;
        Ok((v.get("linked").and_then(Value::as_bool) == Some(true), parse_authors(&v)))
    }

    /// `GET /servers/:sid/imports/claimable`: your own matching author in THIS server (0 or 1).
    pub async fn discord_claimable(&self, server_id: &str) -> Result<(bool, Vec<ClaimableAuthor>)> {
        need_ids(server_id, "x")?;
        let v = self.discord_call(Method::GET, &format!("/servers/{server_id}/imports/claimable"), None, "Could not check right now. Try again.").await?;
        Ok((v.get("linked").and_then(Value::as_bool) == Some(true), parse_authors(&v)))
    }

    pub async fn discord_claim(&self, server_id: &str, author_id: &str) -> Result<()> {
        need_ids(server_id, author_id)?;
        self.discord_call(Method::POST, &format!("/servers/{server_id}/imports/authors/{author_id}/claim"), Some(json!({})), "Could not claim these messages. Try again.").await.map(|_| ())
    }

    pub async fn discord_unclaim(&self, server_id: &str, author_id: &str) -> Result<()> {
        need_ids(server_id, author_id)?;
        self.discord_call(Method::DELETE, &format!("/servers/{server_id}/imports/authors/{author_id}/claim"), None, "That did not work. Try again.").await.map(|_| ())
    }

    pub async fn discord_review(&self, server_id: &str, author_id: &str) -> Result<Vec<ReviewChannel>> {
        need_ids(server_id, author_id)?;
        let v = self.discord_call(Method::GET, &format!("/servers/{server_id}/imports/authors/{author_id}/messages"), None, "Could not load the list. Try again.").await?;
        Ok(v.get("channels").and_then(Value::as_array).map(|l| l.iter().filter_map(|c| Some(ReviewChannel {
            channel_id: c.get("channel_id")?.as_str()?.to_owned(),
            count: c.get("count").and_then(Value::as_u64).unwrap_or(0) as u32,
            first_at: c.get("first_at").and_then(Value::as_str).map(str::to_owned),
            last_at: c.get("last_at").and_then(Value::as_str).map(str::to_owned),
            message_ids: c.get("message_ids").and_then(Value::as_array).map(|m| m.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
        })).collect()).unwrap_or_default())
    }

    /// "Delete my messages": the claimant deletes every imported row of this author in the server, for everyone. How many.
    pub async fn discord_delete_mine(&self, server_id: &str, author_id: &str) -> Result<u32> {
        need_ids(server_id, author_id)?;
        let v = self.discord_call(Method::DELETE, &format!("/servers/{server_id}/imports/authors/{author_id}/messages"), None, "That did not work. Try again.").await?;
        Ok(v.get("deleted").and_then(Value::as_u64).unwrap_or(0) as u32)
    }

    /// "These are not my messages": unclaims and files a report on the importer. Whether anyone could be reported.
    pub async fn discord_report(&self, server_id: &str, author_id: &str, description: Option<&str>) -> Result<bool> {
        need_ids(server_id, author_id)?;
        let body = match description.map(str::trim).filter(|d| !d.is_empty()) { Some(d) => json!({ "description": d.chars().take(1000).collect::<String>() }), None => json!({}) };
        let v = self.discord_call(Method::POST, &format!("/servers/{server_id}/imports/authors/{author_id}/report"), Some(body), "That did not work. Try again.").await?;
        Ok(v.get("reported").and_then(Value::as_bool) == Some(true))
    }

    /// The notices to show now (`GET /discord/claims` minus what this device already acknowledged). Not linked / unavailable = none.
    pub async fn discord_pending_notices(&self) -> Vec<(String, ClaimableAuthor)> {
        let Ok((true, authors)) = self.discord_claims().await else { return vec![] };
        let seen = parse_seen(self.with_read(|s| repo::meta_get(s.conn(), SEEN_KEY)).ok().flatten().as_deref());
        pending_claim_notices(&authors, &seen)
    }

    /// The person answered a notice (OK / Cancel / Claim / Report): it is not shown again on this device.
    pub fn discord_ack_notice(&self, author_id: &str) {
        if !valid_id(author_id) { return; }
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let raw = repo::meta_get(s.conn(), SEEN_KEY)?;
            let mut list: Vec<String> = raw.as_deref().and_then(|r| serde_json::from_str::<Vec<String>>(r).ok()).unwrap_or_default();
            if !list.iter().any(|a| a == author_id) { list.push(author_id.to_owned()); }
            let keep = list.len().saturating_sub(500);
            repo::meta_set(s.conn(), SEEN_KEY, &serde_json::to_string(&list[keep..]).unwrap_or_else(|_| "[]".into()))
        });
    }

    /// An imported author's picture: an ordinary E2EE attachment of the channel (the key travels inside the message). Downloaded and
    /// decrypted here, kept in memory for the life of the app. None when the file is gone (unsaved imported files are swept after 14 days),
    /// too big, or not decryptable: the UI draws the initial instead.
    pub async fn imported_avatar(&self, attachment_id: &str, key_b64: &str, nonce_b64: &str) -> Option<Vec<u8>> {
        if !crate::avatars::valid_id(attachment_id) || key_b64.len() > 64 || nonce_b64.len() > 64 { return None; }
        if let Some(hit) = avatar_cache().lock().unwrap().get(attachment_id) { return hit.clone(); }
        let got = async {
            let url = self.api.attachment_download_url(attachment_id).await.ok()?;
            let ct = self.get_capped_image_blob(attachment_id, &url, crate::avatars::MAX_IMAGE_CIPHERTEXT).await?;
            crate::avatars::decrypt(&format!("{key_b64}.{nonce_b64}"), &ct).await
        }.await;
        let mut c = avatar_cache().lock().unwrap();
        if c.len() >= 256 { c.clear(); }
        c.insert(attachment_id.to_owned(), got.clone());
        got
    }

    /// Everything that depends on the claim state of an imported author changed: re-read the rows of these conversations.
    fn imported_rows_changed(&self, convs: Vec<String>) {
        if !convs.is_empty() { self.emit(EngineEvent::MessagesChanged(convs)); }
    }

    /// Gateway events of this feature. `import:author_claim` / `channel:import_removed` change cached rows; `discord:*` are relayed to
    /// the UI (re-read the status / notices).
    pub(crate) fn on_discord_event(&self, name: &str, data: &Value) -> bool {
        let s = |k: &str| data.get(k).and_then(Value::as_str).filter(|x| !x.is_empty());
        match name {
            "import:author_claim" => {
                if let Some(aid) = s("author_id").filter(|a| is_uuid(a)) {
                    let claimed = s("claimed_user_id").filter(|u| is_uuid(u)).map(str::to_lowercase);
                    if let Ok(convs) = self.with_store(|st| repo::set_author_claim(st.conn(), &aid.to_lowercase(), claimed.as_deref())) { self.imported_rows_changed(convs); }
                }
                true
            }
            "channel:import_removed" => {
                let (iid, aid, cid) = (s("import_id").filter(|i| is_uuid(i)), s("import_author_id").filter(|i| is_uuid(i)), s("channel_id"));
                if iid.is_some() || aid.is_some() {
                    if let Ok(convs) = self.with_store(|st| repo::delete_imported_rows(st.conn(), iid.map(str::to_lowercase).as_deref(), aid.map(str::to_lowercase).as_deref(), cid)) { self.imported_rows_changed(convs); }
                }
                true
            }
            "discord:claims_changed" | "discord:link_changed" => {
                self.emit(EngineEvent::Live { name: name.to_owned(), data_json: data.to_string() });
                true
            }
            _ => false,
        }
    }

    /// The names a new imported name must not pass for: this device's known people plus this channel's nicknames.
    pub fn import_collision_names(&self, conversation_id: &str) -> Vec<String> {
        let mut names: Vec<String> = self.channel_nicknames(conversation_id).into_values().collect();
        names.extend(self.with_read(|s| repo::all_user_names(s.conn())).unwrap_or_default());
        names
    }
}

#[cfg(test)]
#[path = "discord_claims_tests.rs"]
mod tests;

impl Engine {
    /// The name an imported row's author is shown under in a one-line surface (search hit, pinned list, reply quote): the original
    /// Discord name (unclaimed) or the claimant's name (claimed). None = the row is not (verifiably) imported: use its real sender.
    pub fn imported_author_name(&self, m: &repo::Message) -> Option<String> {
        if !m.content_json.contains("imported_from") { return None; }
        let nicks = self.channel_nicknames(&m.conversation_id);
        self.with_read(|s| self.imported_author_name_on(s.conn(), m, &nicks))
    }

    /// [`Self::imported_author_name`] on a connection the caller already holds, with the channel's nicknames.
    pub fn imported_author_name_on(&self, c: &cl_store::rusqlite::Connection, m: &repo::Message, nicks: &std::collections::HashMap<String, String>) -> Option<String> {
        if !m.content_json.contains("imported_from") { return None; }
        let mark: ImportMark = repo::import_marks_for(c, &[m.id.as_str()]).ok()?.remove(&m.id)?.into();
        let names: Vec<String> = if mark.claimed_user_id.is_some() { vec![] } else {
            let mut n: Vec<String> = nicks.values().cloned().collect();
            n.extend(repo::all_user_names(c).unwrap_or_default());
            n
        };
        let v = imported_view(&m.content_json, Some(&mark), &names)?;
        match &v.claimed_user_id {
            Some(u) => Some(nicks.get(u).cloned().or_else(|| repo::user_name(c, u).ok().flatten()).unwrap_or_else(|| "Unknown User".into())),
            None => Some(v.name),
        }
    }
}
