//! Timed mute of a server channel, a category or a whole server — desktop `utils/channelMute.ts`
//! (shipped 2026-11-20, worklog `2026-11-20-channel-mute`), same record, same rules.
//!
//! Record (desktop's `cipherline_mutes_<uid>`, which the worklog calls "mobile parity"):
//!
//! ```json
//! {"v":1,"mutes":{"<channel|category|server uuid>":{"until":<epoch ms>|null}}}
//! ```
//!
//! `until: null` = "until I turn it back on"; a number is the wall-clock instant the mute lapses.
//! One flat id map serves every scope. Expiry is judged against the clock at READ time (nothing
//! depends on a timer having fired, so a mute that lapsed while the app was not running is already
//! gone at the next wake). A channel is muted when its own id, its category, its parent category or
//! its server is live ([`scope_ids`]).
//!
//! Mentions while muted (desktop `decideChannelMessage({ muted })`, Discord's rule): only a DIRECT
//! @mention of the viewer (`<@u:<id>:…>` token) still counts and rings; @everyone / @here, role
//! pings and keyword hits do not. Plain unread is not counted and is taken out of the category /
//! server / app totals; mentions are never touched.
//!
//! Phone storage: the same JSON string under the account's `notif.mutes` setting (the encrypted
//! database is the phone's `secureLocalStore`); backup carries it as `cipherline_mutes_{uid}`.
//! DMs and groups are not covered (desktop keeps their permanent per-chat mute only).
use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Map, Value};

use crate::engine::{Engine, EngineEvent};
use crate::mute_state::{self, MuteState};
use crate::Result;

/// Backup `kv` key (`{uid}` stands for the account, like the other keys in `backup/settings_map.rs`).
pub const MUTES_KEY: &str = "cipherline_mutes_{uid}";
/// The setting that holds the record verbatim.
pub const SETTING: &str = "notif.mutes";
const MIGRATED: &str = "notif.mutes_migrated";
const MIGRATED_CHATS: &str = "notif.mutes_chats_migrated";

/// id → `until` (epoch ms, `None` = until turned off).
pub type MuteMap = BTreeMap<String, Option<i64>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteDuration {
    Min15,
    Hour1,
    Hour8,
    Hour24,
    Forever,
    /// Test builds only (`short-mute` feature): never reachable in a release core.
    #[cfg(feature = "short-mute")]
    Sec20,
}

/// Desktop `MUTE_DURATIONS`: (id, the label desktop shows, ms).
pub const DURATIONS: [(&str, &str, Option<i64>); 5] = [
    ("15m", "For 15 minutes", Some(15 * 60_000)),
    ("1h", "For 1 hour", Some(60 * 60_000)),
    ("8h", "For 8 hours", Some(8 * 60 * 60_000)),
    ("24h", "For 24 hours", Some(24 * 60 * 60_000)),
    ("forever", "Until I turn it back on", None),
];

impl MuteDuration {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "15m" => Some(Self::Min15),
            "1h" => Some(Self::Hour1),
            "8h" => Some(Self::Hour8),
            "24h" => Some(Self::Hour24),
            "forever" => Some(Self::Forever),
            #[cfg(feature = "short-mute")]
            "20s" => Some(Self::Sec20),
            _ => None,
        }
    }
    pub fn ms(self) -> Option<i64> {
        match self {
            Self::Min15 => Some(15 * 60_000),
            Self::Hour1 => Some(60 * 60_000),
            Self::Hour8 => Some(8 * 60 * 60_000),
            Self::Hour24 => Some(24 * 60 * 60_000),
            Self::Forever => None,
            #[cfg(feature = "short-mute")]
            Self::Sec20 => Some(20_000),
        }
    }
}

// ── pure rules ─────────────────────────────────────────────────────────────────────────

/// Desktop `isRecordLive`: no end, or an end still ahead of `now`.
pub fn is_live(until: Option<i64>, now: i64) -> bool {
    until.map_or(true, |u| u > now)
}

pub fn is_muted(map: &MuteMap, id: &str, now: i64) -> bool {
    map.get(id).is_some_and(|u| is_live(*u, now))
}

/// Desktop `isMutedInScope`.
pub fn is_muted_in_scope(map: &MuteMap, ids: &[String], now: i64) -> bool {
    ids.iter().any(|id| is_muted(map, id, now))
}

/// Desktop `muteFor`.
pub fn mute_for(map: &MuteMap, id: &str, d: MuteDuration, now: i64) -> MuteMap {
    let mut m = map.clone();
    m.insert(id.to_owned(), d.ms().map(|ms| now + ms));
    m
}

/// Desktop `unmute`.
pub fn unmute(map: &MuteMap, id: &str) -> MuteMap {
    let mut m = map.clone();
    m.remove(id);
    m
}

/// Desktop `pruneExpired`.
pub fn prune_expired(map: &MuteMap, now: i64) -> MuteMap {
    map.iter().filter(|(_, u)| is_live(**u, now)).map(|(k, u)| (k.clone(), *u)).collect()
}

/// The longest the expiry watcher sleeps in one go (a wall clock that jumps is noticed within this).
pub const WATCH_MAX_SLEEP_MS: u64 = 30_000;
/// The shortest (a lapse that is about to happen is waited for, never spun on).
pub const WATCH_MIN_SLEEP_MS: u64 = 250;

/// How long the expiry watcher sleeps before looking again: until the soonest lapse (plus a small margin so the lapse is behind it), but
/// never longer than [`WATCH_MAX_SLEEP_MS`] and never shorter than [`WATCH_MIN_SLEEP_MS`]. Pure, for the tests.
pub fn watcher_sleep_ms(next: Option<i64>, now: i64) -> u64 {
    match next {
        None => WATCH_MIN_SLEEP_MS,
        Some(at) => ((at.saturating_sub(now)).saturating_add(25)).clamp(WATCH_MIN_SLEEP_MS as i64, WATCH_MAX_SLEEP_MS as i64) as u64,
    }
}

/// Desktop `nextExpiry`: the soonest future lapse.
pub fn next_expiry(map: &MuteMap, now: i64) -> Option<i64> {
    map.values().flatten().copied().filter(|u| *u > now).min()
}

/// Desktop `parseMuteMap`: anything malformed or already lapsed is dropped, never coerced. Empty on garbage.
pub fn parse(raw: Option<&str>, now: i64) -> MuteMap {
    let Some(raw) = raw else { return MuteMap::new() };
    let Ok(v) = serde_json::from_str::<Value>(raw) else { return MuteMap::new() };
    let Some(mutes) = v.get("mutes").and_then(Value::as_object) else { return MuteMap::new() };
    let mut out = MuteMap::new();
    for (id, rec) in mutes {
        match rec.get("until") {
            Some(Value::Null) => { out.insert(id.clone(), None); }
            Some(Value::Number(n)) => {
                if let Some(u) = n.as_f64().filter(|f| f.is_finite() && *f >= i64::MIN as f64 && *f <= i64::MAX as f64) {
                    let u = u as i64;
                    if u > now { out.insert(id.clone(), Some(u)); }
                }
            }
            _ => {}
        }
    }
    out
}

/// Desktop `serializeMuteMap`: `JSON.stringify({ v: 1, mutes })`.
pub fn serialize(map: &MuteMap) -> String {
    let mut mutes = Map::new();
    for (id, u) in map {
        mutes.insert(id.clone(), json!({ "until": u }));
    }
    json!({ "v": 1, "mutes": Value::Object(mutes) }).to_string()
}

/// Both devices' mutes, lapsed ones dropped: where an id is in both the LATER end wins (`None` = never ends is the latest).
/// The record has no tombstones (byte-compatible with desktop), so an unmute on one device is not carried by a merge.
pub fn merge(local: &MuteMap, remote: &MuteMap, now: i64) -> MuteMap {
    let mut out = prune_expired(local, now);
    for (id, ru) in prune_expired(remote, now) {
        match out.get(&id) {
            None => { out.insert(id, ru); }
            Some(lu) => {
                let later = match (lu, ru) { (None, _) | (_, None) => None, (Some(a), Some(b)) => Some((*a).max(b)) };
                out.insert(id, later);
            }
        }
    }
    out
}

/// The layout facts the scope chain needs (desktop `ScopeData`).
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub category_of_channel: HashMap<String, String>,
    pub parent_of_category: HashMap<String, String>,
}

impl Scope {
    pub fn of(layout: &crate::servers::ServerLayout) -> Self {
        Scope {
            category_of_channel: layout.channels.iter().filter_map(|c| c.category_id.clone().map(|k| (c.channel_id.clone(), k))).collect(),
            parent_of_category: layout.categories.iter().filter_map(|c| c.parent_category_id.clone().map(|p| (c.category_id.clone(), p))).collect(),
        }
    }
}

/// Desktop `channelScopeIds`: [channel, category, parent category, server].
pub fn scope_ids(channel_id: &str, server_id: &str, s: &Scope) -> Vec<String> {
    let mut ids = vec![channel_id.to_owned()];
    if let Some(cat) = s.category_of_channel.get(channel_id) {
        ids.push(cat.clone());
        if let Some(p) = s.parent_of_category.get(cat) { ids.push(p.clone()); }
    }
    ids.push(server_id.to_owned());
    ids
}

/// Mentions while muted: only a token that names the viewer counts (desktop `text.includes('<@u:<id>:')`).
pub fn direct_mention(text: &str, me: &str) -> bool {
    !me.is_empty() && text.contains(&format!("<@u:{me}:"))
}

// ── engine ─────────────────────────────────────────────────────────────────────────────

/// What the UI needs to draw one server's mute state, from one read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MuteView {
    pub now_ms: i64,
    /// Live records of this server's own ids (the server, its categories, its channels).
    pub own: Vec<(String, Option<i64>)>,
    /// Channels muted by themselves, their category chain or the server.
    pub muted_channels: Vec<String>,
    /// Categories muted by themselves, their parent or the server.
    pub muted_categories: Vec<String>,
    pub server_muted: bool,
}

impl Engine {
    fn now(&self) -> i64 { cl_net::api::now_ms() }

    /// The whole synced record: live entries AND tombstones (docs/specs/mute-sync.md). Reading writes nothing.
    pub fn mute_record(&self) -> MuteState {
        self.migrate_permanent_mutes();
        mute_state::parse(self.setting(SETTING).as_deref(), self.now(), false).unwrap_or_default()
    }

    /// Every live mute (lapsed ones are not returned; nothing is written by reading).
    pub fn mutes(&self) -> MuteMap {
        self.mute_record().live(self.now())
    }

    /// Persist the record (pruned: lapsed -> tombstones). `local_edit`: a user action / restore, which is published to the
    /// account's other devices; adopting another device's record is not (no echo).
    pub(crate) fn write_mute_record(&self, state: &MuteState, local_edit: bool) -> Result<()> {
        let pruned = mute_state::prune(state, self.now());
        let v = if pruned.is_empty() { None } else { Some(mute_state::serialize(&pruned)) };
        self.set_setting(SETTING, v.as_deref())?;
        self.emit(EngineEvent::ServersChanged);
        // A DM / group is muted by the same record: the chat list dims its row and re-counts its badge.
        self.emit(EngineEvent::ConversationsChanged);
        self.arm_mute_timer();
        if local_edit { self.own_sync_changed(crate::own_sync::OwnSlot::Mutes); }
        Ok(())
    }

    /// Mute `id` (a channel, category or server uuid). Lapsed records are dropped on the way (desktop writes only on a user action).
    pub fn mute_set(&self, id: &str, d: MuteDuration) -> Result<Option<i64>> {
        let now = self.now();
        let next = mute_state::mute_for(&self.mute_record(), id, d, now);
        let until = next.mutes.get(id).and_then(|m| m.until);
        self.write_mute_record(&next, true)?;
        Ok(until)
    }

    /// An unmute is a tombstone: it reaches the account's other devices.
    pub fn unmute(&self, id: &str) -> Result<()> {
        let cur = self.mute_record();
        if !cur.mutes.contains_key(id) { return Ok(()); }
        self.write_mute_record(&mute_state::unmute(&cur, id, self.now()), true)
    }

    /// The live record of `id` itself: `None` = not muted, `Some(None)` = until turned off, `Some(Some(ms))`.
    pub fn mute_state(&self, id: &str) -> Option<Option<i64>> {
        self.mutes().get(id).copied()
    }

    /// Is this channel muted (itself, its category chain, its server)?
    pub fn channel_muted(&self, server_id: &str, channel_id: &str) -> bool {
        let m = self.mutes();
        if m.is_empty() { return false; }
        let scope = self.server_layout(server_id).map(|l| Scope::of(&l)).unwrap_or_default();
        is_muted_in_scope(&m, &scope_ids(channel_id, server_id, &scope), self.now())
    }

    pub fn server_muted(&self, server_id: &str) -> bool {
        is_muted(&self.mutes(), server_id, self.now())
    }

    pub fn mute_view(&self, server_id: &str) -> MuteView {
        let now = self.now();
        let m = self.mutes();
        let mut v = MuteView { now_ms: now, ..Default::default() };
        let Some(layout) = self.server_layout(server_id) else {
            v.server_muted = is_muted(&m, server_id, now);
            if let Some(u) = m.get(server_id) { v.own.push((server_id.to_owned(), *u)); }
            return v;
        };
        let scope = Scope::of(&layout);
        v.server_muted = is_muted(&m, server_id, now);
        let ids = std::iter::once(server_id.to_owned()).chain(layout.categories.iter().map(|c| c.category_id.clone())).chain(layout.channels.iter().map(|c| c.channel_id.clone()));
        for id in ids {
            if let Some(u) = m.get(&id).filter(|u| is_live(**u, now)) { v.own.push((id, *u)); }
        }
        for c in &layout.channels {
            if is_muted_in_scope(&m, &scope_ids(&c.channel_id, server_id, &scope), now) { v.muted_channels.push(c.channel_id.clone()); }
        }
        for c in &layout.categories {
            let mut ids = vec![c.category_id.clone()];
            if let Some(p) = &c.parent_category_id { ids.push(p.clone()); }
            ids.push(server_id.to_owned());
            if is_muted_in_scope(&m, &ids, now) { v.muted_categories.push(c.category_id.clone()); }
        }
        v
    }

    /// A direct @mention (the only ping that survives a mute) or, when not muted, any ping incl. roles / @everyone / keywords.
    pub(crate) fn channel_pings_me_in(&self, muted: bool, server_id: &str, text: &str, everyone_flag: bool) -> bool {
        if muted { direct_mention(text, &self.user_id().unwrap_or_default()) } else { self.channel_text_pings_me(server_id, text, everyone_flag) }
    }

    /// One-time: the phone's old permanent per-channel mute (`notif.channel.<id>` = none) becomes "until I turn it back on"
    /// in the new record, the way desktop treats that duration, and the old level is cleared (the channel follows its server again).
    /// Safe to call on every read: after the first pass it is a single setting read.
    pub(crate) fn migrate_permanent_mutes(&self) {
        // (1) channels (timed-mute lane), (2) DMs / groups (mute-sync): each flag is set once, after its pass.
        self.migrate_legacy_level("notif.channel.", MIGRATED);
        self.migrate_legacy_level("notif.chat.", MIGRATED_CHATS);
    }

    fn migrate_legacy_level(&self, prefix: &str, flag: &str) {
        if self.setting(flag).as_deref() == Some("1") { return; }
        let like = format!("setting:{prefix}%");
        let rows: Vec<String> = self.with_read(|s| -> cl_store::Result<Vec<String>> {
            let mut st = s.conn().prepare("SELECT key FROM meta WHERE key LIKE ?1 AND value = 'none'")?;
            let r = st.query_map([like.as_str()], |r| r.get::<_, String>(0))?.filter_map(|x| x.ok()).collect();
            Ok(r)
        }).unwrap_or_default();
        let ids: Vec<String> = rows.iter().filter_map(|k| k.strip_prefix(&format!("setting:{prefix}")).map(str::to_owned)).collect();
        if !ids.is_empty() {
            let now = self.now();
            let cur = mute_state::parse(self.setting(SETTING).as_deref(), now, false).unwrap_or_default();
            // Ids with a record already (an entry, or a tombstone from another device) keep it; the legacy level is cleared either way.
            let (next, changed) = mute_state::migrate_legacy(&cur, &ids, now);
            if changed { let _ = self.set_setting(SETTING, Some(&mute_state::serialize(&mute_state::prune(&next, now)))); }
            for id in &ids { let _ = self.set_setting(&format!("{prefix}{id}"), None); }
            if changed { self.own_sync_changed(crate::own_sync::OwnSlot::Mutes); }
        }
        let _ = self.set_setting(flag, Some("1"));
    }

    /// The backup's side: the record as desktop writes it (`None` = never set on this device).
    pub fn mutes_backup_blob(&self) -> Option<String> {
        self.migrate_permanent_mutes();
        self.setting(SETTING).map(|_| mute_state::serialize(&self.mute_record()))
    }

    /// A restore / another device's record: merged into ours (see [`merge`]).
    pub fn merge_mutes_blob(&self, raw: &str) -> Result<()> {
        let now = self.now();
        let remote = mute_state::parse(Some(raw), now, false).unwrap_or_default();
        if remote.is_empty() { return Ok(()); }
        // Per-entry last writer wins (docs/specs/mute-sync.md); a v1 blob's entries are legacy stamp 0, so the old
        // "later end wins" rule still holds between two unstamped records. A restore is a local edit: it is published.
        let merged = mute_state::merge(&self.mute_record(), &remote, now);
        self.write_mute_record(&merged, true)
    }

    /// Durations the UI offers beyond desktop's five: only a `short-mute` test core has any.
    pub fn debug_mute_durations() -> Vec<String> {
        #[cfg(feature = "short-mute")]
        { vec!["20s".to_owned()] }
        #[cfg(not(feature = "short-mute"))]
        { Vec::new() }
    }

    /// One watcher thread per process that tells the UI when a timed mute lapses (a `ServersChanged`, so lists and badges are
    /// re-read). Expiry itself is judged at read time and never depends on this firing. It sleeps until the soonest lapse (see
    /// [`watcher_sleep_ms`]: at most [`WATCH_MAX_SLEEP_MS`], so a wall clock that jumps is still picked up) and ends when nothing timed is
    /// left (the next `mute_set` or `mute_view` starts it again). bg-battery: it used to tick every 500 ms for the whole length of a
    /// mute (an 8-hour or 1-week mute = 57,600+ wake-ups, in the background too).
    pub fn arm_mute_timer(&self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static RUNNING: AtomicBool = AtomicBool::new(false);
        if next_expiry(&parse(self.setting(SETTING).as_deref(), self.now()), self.now()).is_none() { return; }
        if RUNNING.swap(true, Ordering::SeqCst) { return; }
        let me = std::sync::Arc::downgrade(&self.arc());
        let started = self.now();
        let spawned = std::thread::Builder::new().name("mute-expiry".into()).spawn(move || {
            let mut last = started;
            loop {
                let wait = match me.upgrade() {
                    Some(e) => { let now = e.now(); watcher_sleep_ms(next_expiry(&parse(e.setting(SETTING).as_deref(), i64::MIN), now), now) }
                    None => break,
                };
                std::thread::sleep(std::time::Duration::from_millis(wait));
                let Some(e) = me.upgrade() else { break };
                // 0xdead10cc: the mute list is a database setting; a suspended process does not read it (the loop just waits).
                if e.db_refused() { continue; }
                let now = e.now();
                let all = parse(e.setting(SETTING).as_deref(), i64::MIN);
                if all.values().flatten().any(|u| *u <= now && *u > last) { e.emit(EngineEvent::ServersChanged); }
                last = now;
                if next_expiry(&all, now).is_none() { break; }
            }
            RUNNING.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() { RUNNING.store(false, Ordering::SeqCst); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const CH: &str = "11111111-1111-4111-8111-111111111111";

    fn rec(u: Option<i64>) -> MuteMap { let mut m = MuteMap::new(); m.insert(CH.into(), u); m }

    // Every duration (desktop `MUTE_DURATIONS`).
    #[test]
    fn every_duration_sets_the_end_desktop_does() {
        for (id, ms) in [("15m", Some(900_000)), ("1h", Some(3_600_000)), ("8h", Some(28_800_000)), ("24h", Some(86_400_000)), ("forever", None)] {
            let d = MuteDuration::parse(id).unwrap();
            let m = mute_for(&MuteMap::new(), CH, d, NOW);
            assert_eq!(m.get(CH).copied(), Some(ms.map(|x| NOW + x)), "{id}");
            assert!(is_muted(&m, CH, NOW));
        }
        assert!(MuteDuration::parse("2h").is_none());
        assert_eq!(DURATIONS.len(), 5);
    }

    // bg-battery: the watcher sleeps to the lapse instead of ticking twice a second for the whole mute.
    #[test]
    fn watcher_sleeps_until_the_lapse_not_twice_a_second() {
        assert_eq!(watcher_sleep_ms(Some(NOW + 8 * 3_600_000), NOW), WATCH_MAX_SLEEP_MS, "a long mute: capped, a handful of wake-ups per minute at most");
        assert_eq!(watcher_sleep_ms(Some(NOW + 4_000), NOW), 4_025, "a near lapse is waited for exactly");
        assert_eq!(watcher_sleep_ms(Some(NOW + 10), NOW), WATCH_MIN_SLEEP_MS, "never spins");
        assert_eq!(watcher_sleep_ms(Some(NOW - 5), NOW), WATCH_MIN_SLEEP_MS);
        assert_eq!(watcher_sleep_ms(None, NOW), WATCH_MIN_SLEEP_MS);
        assert!(watcher_sleep_ms(Some(i64::MAX), i64::MIN) <= WATCH_MAX_SLEEP_MS, "no overflow");
        // wake-ups over an 8 h mute: before 57,600, after at most 960
        assert!(8 * 3_600_000 / WATCH_MAX_SLEEP_MS <= 960);
    }

    // Expiry edges: the instant itself is already lapsed (`until > now`).
    #[test]
    fn expiry_edges() {
        let m = rec(Some(NOW + 1000));
        assert!(is_muted(&m, CH, NOW));
        assert!(is_muted(&m, CH, NOW + 999));
        assert!(!is_muted(&m, CH, NOW + 1000), "at the end instant it has lapsed");
        assert!(!is_muted(&m, CH, NOW + 1001));
        assert!(is_muted(&rec(None), CH, i64::MAX - 1), "until turned off never lapses");
        assert_eq!(prune_expired(&m, NOW + 1000), MuteMap::new());
        assert_eq!(prune_expired(&m, NOW), m);
        assert_eq!(next_expiry(&m, NOW), Some(NOW + 1000));
        assert_eq!(next_expiry(&m, NOW + 1000), None);
        assert_eq!(next_expiry(&rec(None), NOW), None);
    }

    // Clock going backwards: the mute is judged on the stored instant only, so it never lapses early and never outlives it.
    #[test]
    fn clock_going_backwards_never_lapses_early() {
        let m = mute_for(&MuteMap::new(), CH, MuteDuration::Hour1, NOW);
        assert!(is_muted(&m, CH, NOW - 30 * 60_000), "clock set back half an hour: still muted");
        assert!(is_muted(&m, CH, NOW + 59 * 60_000));
        assert!(!is_muted(&m, CH, NOW + 60 * 60_000), "ends at the stored instant, not later");
        // a lapsed record read with a clock that went back is a fresh read: parse drops it at read time only for the `now` given
        let raw = serialize(&rec(Some(NOW + 1000)));
        assert!(parse(Some(&raw), NOW + 2000).is_empty());
        assert_eq!(parse(Some(&raw), NOW - 5000).len(), 1, "same blob, earlier clock: live again (nothing was written by the read)");
    }

    // The format desktop writes: `JSON.stringify({ v: 1, mutes })` (apps/desktop/src/utils/channelMute.ts `serializeMuteMap`).
    #[test]
    fn desktop_written_blob_parses_and_round_trips_byte_for_byte() {
        let desktop = format!(r#"{{"v":1,"mutes":{{"{CH}":{{"until":{}}},"22222222-2222-4222-8222-222222222222":{{"until":null}}}}}}"#, NOW + 60_000);
        let m = parse(Some(&desktop), NOW);
        assert_eq!(m.len(), 2);
        assert_eq!(m.get(CH), Some(&Some(NOW + 60_000)));
        assert_eq!(m.get("22222222-2222-4222-8222-222222222222"), Some(&None));
        assert_eq!(serialize(&m), desktop, "ids in sorted order here; desktop's are insertion order, equal as JSON");
        // desktop `channelMute.test.ts`-style garbage and lapsed entries are dropped, never coerced
        for bad in ["", "not json", "null", "[]", r#"{"v":1}"#, r#"{"v":1,"mutes":[]}"#, r#"{"v":1,"mutes":{"a":{"until":"soon"}}}"#, r#"{"v":1,"mutes":{"a":{}}}"#, r#"{"v":1,"mutes":{"a":null}}"#] {
            assert!(parse(Some(bad), NOW).is_empty(), "{bad}");
        }
        assert!(parse(Some(&format!(r#"{{"v":1,"mutes":{{"a":{{"until":{}}}}}}}"#, NOW - 1)), NOW).is_empty(), "lapsed on read");
        assert!(parse(None, NOW).is_empty());
        // a future `v` is read the same way desktop reads it (it ignores `v`)
        assert_eq!(parse(Some(&format!(r#"{{"v":2,"mutes":{{"a":{{"until":null}}}}}}"#)), NOW).len(), 1);
    }

    // Scope cascade: channel, category, parent category, server (desktop `channelScopeIds`).
    #[test]
    fn category_and_server_mutes_cascade() {
        let mut s = Scope::default();
        s.category_of_channel.insert("ch".into(), "sub".into());
        s.parent_of_category.insert("sub".into(), "cat".into());
        assert_eq!(scope_ids("ch", "srv", &s), vec!["ch", "sub", "cat", "srv"]);
        for muted_id in ["ch", "sub", "cat", "srv"] {
            let mut m = MuteMap::new();
            m.insert(muted_id.into(), None);
            assert!(is_muted_in_scope(&m, &scope_ids("ch", "srv", &s), NOW), "{muted_id}");
        }
        let mut other = MuteMap::new();
        other.insert("elsewhere".into(), None);
        assert!(!is_muted_in_scope(&other, &scope_ids("ch", "srv", &s), NOW));
        // a channel with no category is covered by its own mute and the server's only
        assert_eq!(scope_ids("top", "srv", &s), vec!["top", "srv"]);
        // a lapsed category mute no longer covers its channels
        let mut m = MuteMap::new();
        m.insert("cat".into(), Some(NOW - 1));
        assert!(!is_muted_in_scope(&m, &scope_ids("ch", "srv", &s), NOW));
    }

    // Merge both directions: later end wins, forever beats a timed end, lapsed is dropped, the result is the same either way round.
    #[test]
    fn merge_is_symmetric_and_keeps_the_later_end() {
        let mut a = MuteMap::new();
        a.insert("x".into(), Some(NOW + 1000));
        a.insert("only_a".into(), Some(NOW + 5000));
        a.insert("lapsed_a".into(), Some(NOW - 1));
        let mut b = MuteMap::new();
        b.insert("x".into(), Some(NOW + 9000));
        b.insert("only_b".into(), None);
        b.insert("y".into(), Some(NOW + 100));
        let mut c = a.clone();
        c.insert("y".into(), None);
        let ab = merge(&a, &b, NOW);
        let ba = merge(&b, &a, NOW);
        assert_eq!(ab, ba);
        assert_eq!(ab.get("x"), Some(&Some(NOW + 9000)));
        assert_eq!(ab.get("only_a"), Some(&Some(NOW + 5000)));
        assert_eq!(ab.get("only_b"), Some(&None));
        assert!(!ab.contains_key("lapsed_a"));
        assert_eq!(merge(&c, &b, NOW).get("y"), Some(&None), "never-ending beats a timed end");
        assert_eq!(merge(&ab, &ab, NOW), ab, "idempotent");
        assert_eq!(merge(&MuteMap::new(), &MuteMap::new(), NOW), MuteMap::new());
    }

    #[test]
    fn muted_mentions_are_direct_only() {
        let me = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        assert!(direct_mention(&format!("hi <@u:{me}:Dawson>"), me));
        assert!(!direct_mention("@everyone look", me));
        assert!(!direct_mention("@here", me));
        assert!(!direct_mention(&format!("<@u:{me}"), me), "needs the colon after the id");
        assert!(!direct_mention("<@u:bbbbbbbb:Bob>", me));
        assert!(!direct_mention("anything", ""));
    }
}
