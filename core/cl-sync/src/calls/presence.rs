//! Pure call-presence rules ported from desktop, so Android and iOS share one source:
//! `utils/serverCallPresence.ts` (rail badge), `homeActiveCalls.ts` (Home "Happening now"),
//! `startCallsGate.ts`, `huddleCallLimit.ts`, `callMemberDisconnect.ts`, `callMove.ts`,
//! `callTransition.ts` (toasts) and `serverVoiceModeration.ts` (badge tooltips).
//!
//! Everything here only decides what the UI OFFERS — the server is the authority for every
//! action, and the presence data it is computed from is already VIEW_CHANNEL-filtered server-side.
use std::collections::{HashMap, HashSet};

/// Permission bits these rules read (`packages/shared/permissions.ts`).
pub mod bits {
    pub const ADMINISTRATOR: u64 = 1 << 0;
    pub const MANAGE_CHANNELS: u64 = 1 << 3;
    pub const MODERATE_CALL_MEDIA: u64 = 1 << 11;
    pub const MANAGE_CALL_MEMBERS: u64 = 1 << 12;
    pub const VIEW_CHANNEL: u64 = 1 << 16;
    pub const CONNECT: u64 = 1 << 24;
    pub const SPEAK: u64 = 1 << 25;
    pub const VIDEO: u64 = 1 << 26;
    pub const SCREEN_SHARE: u64 = 1 << 27;
    pub const START_CALLS: u64 = 1 << 31;
}

/// Shown on the disabled "start a call" affordances, and on a refused start.
pub const START_CALLS_DENIED_MESSAGE: &str = "You don't have permission to start calls here";
/// A call participant whose name is not known.
pub const UNKNOWN_CALL_PARTICIPANT: &str = "Someone";
pub const UNKNOWN_MOVER_LABEL: &str = "a moderator";

/// `my_permissions` (a decimal u64 string) → bits; `None` = not loaded / unparsable.
pub fn perm_bits(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<u64>().ok().filter(|b| *b != 0)
}

const ACCESS: u64 = bits::VIEW_CHANNEL | bits::CONNECT;

/// Can the user JOIN calls in this channel (VIEW_CHANNEL + CONNECT)? Not loaded = optimistic.
pub fn can_join_calls_in(perms: Option<u64>) -> bool {
    perms.is_none_or(|b| b & bits::ADMINISTRATOR != 0 || b & ACCESS == ACCESS)
}

/// May the user START a call here? `can_start_call` (server-resolved, Calls rows only) wins;
/// absent = an older API → the old rule (same as joining). Desktop `canStartCallsIn`.
pub fn can_start_calls_in(can_start_call: Option<bool>, perms: Option<u64>) -> bool {
    match can_start_call {
        Some(b) => b,
        None => can_join_calls_in(perms),
    }
}

/// Join-only: may connect but not start (the disabled "+" with the tooltip). Desktop `isJoinOnlyIn`.
pub fn is_join_only_in(can_start_call: Option<bool>, perms: Option<u64>) -> bool {
    perms.is_some() && can_join_calls_in(perms) && !can_start_calls_in(can_start_call, perms)
}

/// Desktop `isHuddleAtCallLimit`: `max_calls == None` = unlimited.
pub fn is_huddle_at_call_limit(active_calls: u32, max_calls: Option<u32>) -> bool {
    max_calls.is_some_and(|m| active_calls >= m)
}

pub fn call_limit_message(active_calls: u32, max_calls: Option<u32>) -> String {
    match max_calls {
        Some(m) => format!("This Calls channel has reached its call limit ({active_calls}/{m})"),
        None => "This Calls channel has reached its call limit".into(),
    }
}

/// The Calls row's second line (desktop `HuddleButton`): "2 calls · 5 in voice" / "1/3 calls · …".
pub fn huddle_status_line(active_calls: u32, people: u32, max_calls: Option<u32>, start_blocked: bool) -> String {
    if active_calls == 0 {
        return if start_blocked { "No call running · you can't start one here".into() } else { "Tap to start a call".into() };
    }
    let count = match max_calls {
        Some(m) => format!("{active_calls}/{m} calls"),
        None => format!("{active_calls} call{}", if active_calls == 1 { "" } else { "s" }),
    };
    format!("{count} · {people} in voice")
}

/// A call card's count line (desktop HuddleCallCard): "3 in call" / "3/5 in call" with the
/// channel's per-call member limit, plus " · you started this" for the starter.
pub fn call_count_line(people: u32, member_limit: Option<u32>, started_by_me: bool) -> String {
    let n = match member_limit.filter(|m| *m > 0) {
        Some(m) => format!("{people}/{m} in call"),
        None => format!("{people} in call"),
    };
    if started_by_me { format!("{n} · you started this") } else { n }
}

/// Is a call at the channel's member limit (the server refuses the join; desktop
/// "This Calls channel has reached its member limit of N")?
pub fn is_call_full(people: u32, member_limit: Option<u32>) -> bool {
    member_limit.is_some_and(|m| m > 0 && people >= m)
}

pub fn member_limit_message(member_limit: u32) -> String {
    format!("This Calls channel has reached its member limit of {member_limit}")
}

/// Desktop `endsWhenNotice` (endCallOnLeave.ts): the quiet line on a call card while the
/// channel's "End call when the starter leaves" is on. `None` when it is off.
pub fn ends_when_notice(setting_on: bool, starter_is_me: bool, starter_name: Option<&str>) -> Option<String> {
    if !setting_on {
        return None;
    }
    if starter_is_me {
        return Some("Ends for everyone when you leave".into());
    }
    let who = starter_name.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("the person who started it");
    Some(format!("This call ends when {who} leaves"))
}

/// Desktop `canRenameHuddleCall` (packages/shared/call-naming.ts `decideCallRename`): locked names
/// = nobody; MANAGE_CHANNELS = always; the starter when the channel lets starters rename.
pub fn can_rename_call(locked: bool, starter_can_rename: bool, is_starter: bool, can_manage_channels: bool) -> bool {
    if locked || (!is_starter && !can_manage_channels) {
        return false;
    }
    can_manage_channels || (is_starter && starter_can_rename)
}

/// SPEAK (or ADMINISTRATOR); not loaded = optimistic (desktop SidebarConference `canSpeak`).
/// Without it the member joins to listen: the token has no microphone grant.
pub fn can_speak_in(perms: Option<u64>) -> bool {
    perms.is_none_or(|b| b & (bits::SPEAK | bits::ADMINISTRATOR) != 0)
}

/// Desktop ControlBar copy for the disabled mic.
pub const SPEAK_DENIED_MESSAGE: &str = "You don't have permission to speak in this channel";

/// MANAGE_CALL_MEMBERS (move + disconnect) or ADMINISTRATOR.
pub fn has_manage_call_members(perms: u64) -> bool {
    perms & (bits::MANAGE_CALL_MEMBERS | bits::ADMINISTRATOR) != 0
}

/// MODERATE_CALL_MEDIA (server mute / deafen / disable video / share) or ADMINISTRATOR.
pub fn has_moderate_call_media(perms: u64) -> bool {
    perms & (bits::MODERATE_CALL_MEDIA | bits::ADMINISTRATOR) != 0
}

/// Desktop `canOfferDisconnect`: never on yourself (use Leave).
pub fn can_offer_disconnect(can_manage: bool, target: &str, me: Option<&str>, target_in_call: bool) -> bool {
    can_manage && target_in_call && me.is_some_and(|m| m != target)
}

/// May this account publish video / screen share here? Free tier is audio-only (the LiveKit token
/// enforces it; this is the UX mirror), and the channel must grant VIDEO / SCREEN_SHARE.
pub fn can_publish_video(paid: bool, perms: Option<u64>, screen: bool) -> bool {
    let bit = if screen { bits::SCREEN_SHARE } else { bits::VIDEO };
    paid && perms.is_none_or(|b| b & (bit | bits::ADMINISTRATOR) != 0)
}

/// Locked-video label (button tooltip / accessibility label). Desktop's ControlBar says "upgrade for $2.50/mo + tax";
/// that is a price plus a call to action, which the store policy forbids on phones (docs/store-compliance-2026-11-20.md),
/// and the phone never sells anything, so it states the fact only. Matches the status-only gate sheet's titles.
pub fn video_locked_copy(screen: bool) -> &'static str {
    if screen { "Screen sharing isn’t on your plan" } else { "Video calling isn’t on your plan" }
}

/// One server's live call activity for the rail badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCallPresence {
    pub server_id: String,
    /// Channels with someone in a call (voice + Calls alike, each once).
    pub channel_ids: Vec<String>,
    /// Distinct people across them, first seen first.
    pub user_ids: Vec<String>,
}

/// Desktop `deriveServerCallPresence`: group live call occupants by server. A channel the index
/// cannot attribute to a server yields NO badge (fail closed). `voice` = (channel, participants);
/// `huddles` = (huddle channel, participants of each running call).
pub fn derive_server_call_presence(
    voice: &[(String, Vec<String>)],
    huddles: &[(String, Vec<Vec<String>>)],
    channel_to_server: &HashMap<String, String>,
) -> Vec<ServerCallPresence> {
    let mut out: Vec<ServerCallPresence> = Vec::new();
    let mut add = |channel: &str, people: Vec<&String>| {
        if people.is_empty() {
            return;
        }
        let Some(sid) = channel_to_server.get(channel) else { return };
        let i = match out.iter().position(|p| &p.server_id == sid) {
            Some(i) => i,
            None => {
                out.push(ServerCallPresence { server_id: sid.clone(), channel_ids: vec![], user_ids: vec![] });
                out.len() - 1
            }
        };
        let e = &mut out[i];
        if !e.channel_ids.iter().any(|c| c == channel) {
            e.channel_ids.push(channel.to_owned());
        }
        for u in people {
            if !e.user_ids.contains(u) {
                e.user_ids.push(u.clone());
            }
        }
    };
    for (ch, people) in voice {
        add(ch, people.iter().collect());
    }
    for (hid, calls) in huddles {
        add(hid, calls.iter().flatten().collect());
    }
    out
}

/// A Home "Happening now" row's identity (desktop `HomeCallRow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeCallRow {
    Voice { channel_id: String },
    /// `channel_id` is the Calls channel; `call_id` the call in it.
    Huddle { call_id: String, channel_id: String },
}

/// Desktop `isLocalCallRow`: voice by CHANNEL id, a Calls call by CALL id — never across kinds
/// (matching a huddle on its channel would hide Join on every sibling call).
pub fn is_local_call_row(row: &HomeCallRow, voice_channel: Option<&str>, huddle_call: Option<&str>) -> bool {
    match row {
        HomeCallRow::Voice { channel_id } => voice_channel.is_some_and(|v| v == channel_id),
        HomeCallRow::Huddle { call_id, .. } => huddle_call.is_some_and(|c| c == call_id),
    }
}

/// De-duplicate, keep order.
pub fn dedup(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.iter().filter(|i| seen.insert((*i).clone())).cloned().collect()
}

pub fn was_moved_by_other(moved_by: &str, me: Option<&str>) -> bool {
    me.is_some_and(|m| !moved_by.is_empty() && moved_by != m)
}

pub fn moved_toast_message(call_name: &str, mover: &str) -> String {
    format!("You were moved to {} by {mover}.", if call_name.is_empty() { "another call" } else { call_name })
}

/// (title, message) — desktop `disconnectedToast`.
pub fn disconnected_toast(by: Option<&str>) -> (String, String) {
    let who = by.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(UNKNOWN_MOVER_LABEL);
    ("Disconnected from call".into(), format!("You were disconnected from the call by {who}."))
}

/// (title, message) — desktop `callEndedByCreatorToast`.
pub fn call_ended_by_creator_toast(by: Option<&str>) -> (String, String) {
    let who = by.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("The person who started it");
    ("Call ended".into(), format!("{who} ended the call."))
}

/// (title, message, confirm) — desktop `disconnectConfirmCopy`.
pub fn disconnect_confirm_copy(name: &str) -> (String, String, String) {
    let n = if name.trim().is_empty() { "this member" } else { name.trim() };
    (format!("Disconnect {n}?"), format!("Disconnect {n} from the call?"), "Disconnect".into())
}

/// Desktop `formatTimeLeft`: "under a minute left" / "23 min left" / "5 h left" / "".
pub fn format_time_left(until_ms: i64, now_ms: i64) -> String {
    let ms = until_ms - now_ms;
    if ms <= 0 {
        return String::new();
    }
    let min = (ms + 59_999) / 60_000;
    if min <= 1 {
        return "under a minute left".into();
    }
    if min < 60 {
        return format!("{min} min left");
    }
    format!("{} h left", (min + 59) / 60)
}

/// Desktop `describeVoiceModeration`: "Server muted · 23 h left".
pub fn describe_voice_moderation(deafen: bool, until_ms: Option<i64>, now_ms: i64) -> String {
    let label = if deafen { "Server deafened" } else { "Server muted" };
    let left = until_ms.map(|u| format_time_left(u, now_ms)).unwrap_or_default();
    if left.is_empty() { label.into() } else { format!("{label} · {left}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    // serverCallPresence.test.ts
    #[test]
    fn presence_groups_by_server_and_fails_closed() {
        let idx: HashMap<String, String> = [("v1", "s1"), ("v2", "s1"), ("h1", "s2")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let voice = vec![("v1".to_string(), ids(&["a", "b"])), ("v2".to_string(), ids(&["b", "c"])), ("ghost".to_string(), ids(&["z"])), ("v3".to_string(), vec![])];
        let huddles = vec![("h1".to_string(), vec![ids(&["d"]), ids(&["e", "d"])]), ("h-empty".to_string(), vec![vec![]])];
        let p = derive_server_call_presence(&voice, &huddles, &idx);
        assert_eq!(p.len(), 2, "unattributable channel → no badge; empty channel → no badge");
        let s1 = p.iter().find(|x| x.server_id == "s1").unwrap();
        assert_eq!(s1.channel_ids, ids(&["v1", "v2"]));
        assert_eq!(s1.user_ids, ids(&["a", "b", "c"]), "a person in two channels counts once");
        let s2 = p.iter().find(|x| x.server_id == "s2").unwrap();
        assert_eq!(s2.channel_ids, ids(&["h1"]), "a Calls channel is listed once however many calls run in it");
        assert_eq!(s2.user_ids, ids(&["d", "e"]));
    }

    #[test]
    fn a_huddle_with_call_rows_but_nobody_in_them_is_not_presence() {
        let idx: HashMap<String, String> = [("h1".to_string(), "s1".to_string())].into();
        assert!(derive_server_call_presence(&[], &[("h1".into(), vec![vec![], vec![]])], &idx).is_empty());
    }

    // homeActiveCalls.test.ts
    #[test]
    fn local_row_matches_voice_by_channel_and_huddle_by_call() {
        let voice = HomeCallRow::Voice { channel_id: "v1".into() };
        let call = HomeCallRow::Huddle { call_id: "c1".into(), channel_id: "h1".into() };
        let sibling = HomeCallRow::Huddle { call_id: "c2".into(), channel_id: "h1".into() };
        assert!(!is_local_call_row(&voice, None, None));
        assert!(is_local_call_row(&voice, Some("v1"), None));
        assert!(is_local_call_row(&call, None, Some("c1")));
        assert!(!is_local_call_row(&sibling, None, Some("c1")), "a sibling call in the same Calls channel stays joinable");
        assert!(!is_local_call_row(&call, Some("h1"), None), "never compares across kinds");
        assert!(!is_local_call_row(&voice, None, Some("v1")));
    }

    // startCallsGate.test.ts
    #[test]
    fn start_calls_gate_mirrors_desktop() {
        let access = bits::VIEW_CHANNEL | bits::CONNECT;
        assert!(can_start_calls_in(None, None), "not loaded → optimistic");
        assert!(can_start_calls_in(Some(true), Some(access)));
        assert!(!can_start_calls_in(Some(false), Some(access | bits::START_CALLS)), "the server's answer wins over the bits");
        assert!(can_start_calls_in(None, Some(access)), "older API without the field: joining rule");
        assert!(!can_start_calls_in(None, Some(bits::VIEW_CHANNEL)));
        assert!(is_join_only_in(Some(false), Some(access)));
        assert!(!is_join_only_in(Some(false), None), "unknown perms are never join-only");
        assert!(!is_join_only_in(Some(false), Some(bits::VIEW_CHANNEL)), "can't connect is a different state");
        assert!(!is_join_only_in(Some(true), Some(access)));
        assert_eq!(perm_bits(""), None);
        assert_eq!(perm_bits("0"), None);
        assert_eq!(perm_bits("2147483648"), Some(bits::START_CALLS));
    }

    // huddleCallLimit.test.ts
    #[test]
    fn call_limit() {
        assert!(!is_huddle_at_call_limit(5, None));
        assert!(!is_huddle_at_call_limit(1, Some(2)));
        assert!(is_huddle_at_call_limit(2, Some(2)));
        assert!(is_huddle_at_call_limit(3, Some(2)));
        assert!(is_huddle_at_call_limit(0, Some(0)));
        assert_eq!(huddle_status_line(1, 3, None, false), "1 call · 3 in voice");
        assert_eq!(huddle_status_line(2, 5, Some(3), false), "2/3 calls · 5 in voice");
        assert_eq!(huddle_status_line(0, 0, None, true), "No call running · you can't start one here");
    }

    #[test]
    fn moderation_and_disconnect_rules() {
        assert!(has_manage_call_members(bits::ADMINISTRATOR));
        assert!(has_manage_call_members(bits::MANAGE_CALL_MEMBERS));
        assert!(!has_manage_call_members(bits::MODERATE_CALL_MEDIA));
        assert!(has_moderate_call_media(bits::MODERATE_CALL_MEDIA));
        assert!(!can_offer_disconnect(true, "me", Some("me"), true), "not on yourself");
        assert!(!can_offer_disconnect(true, "x", None, true));
        assert!(!can_offer_disconnect(true, "x", Some("me"), false));
        assert!(can_offer_disconnect(true, "x", Some("me"), true));
        assert_eq!(disconnect_confirm_copy(" Ann "), ("Disconnect Ann?".into(), "Disconnect Ann from the call?".into(), "Disconnect".into()));
        assert_eq!(disconnect_confirm_copy(""), ("Disconnect this member?".into(), "Disconnect this member from the call?".into(), "Disconnect".into()));
    }

    #[test]
    fn toasts_match_desktop() {
        assert_eq!(moved_toast_message("", "Bo"), "You were moved to another call by Bo.");
        assert_eq!(moved_toast_message("Lounge", "a moderator"), "You were moved to Lounge by a moderator.");
        assert_eq!(disconnected_toast(Some("  ")).1, "You were disconnected from the call by a moderator.");
        assert_eq!(call_ended_by_creator_toast(None), ("Call ended".into(), "The person who started it ended the call.".into()));
        assert!(was_moved_by_other("u2", Some("u1")));
        assert!(!was_moved_by_other("u1", Some("u1")));
        assert!(!was_moved_by_other("", Some("u1")));
    }

    // serverVoiceModeration.test.ts
    #[test]
    fn time_left() {
        let now = 1_000_000;
        assert_eq!(format_time_left(now, now), "");
        assert_eq!(format_time_left(now + 30_000, now), "under a minute left");
        assert_eq!(format_time_left(now + 60_000, now), "under a minute left");
        assert_eq!(format_time_left(now + 61_000, now), "2 min left");
        assert_eq!(format_time_left(now + 59 * 60_000, now), "59 min left");
        assert_eq!(format_time_left(now + 60 * 60_000, now), "1 h left");
        assert_eq!(format_time_left(now + 23 * 3_600_000 + 1, now), "24 h left");
        assert_eq!(describe_voice_moderation(false, Some(now + 120_000), now), "Server muted · 2 min left");
        assert_eq!(describe_voice_moderation(true, None, now), "Server deafened");
    }

    #[test]
    fn free_tier_is_audio_only() {
        assert!(!can_publish_video(false, None, false));
        assert!(!can_publish_video(false, Some(bits::VIDEO), false));
        assert!(can_publish_video(true, Some(bits::VIDEO), false));
        assert!(!can_publish_video(true, Some(bits::VIDEO), true), "screen share needs its own bit");
        assert!(can_publish_video(true, None, true), "unknown perms: the token decides");
    }

    #[test]
    fn call_card_lines() {
        assert_eq!(call_count_line(3, None, false), "3 in call");
        assert_eq!(call_count_line(3, Some(5), false), "3/5 in call");
        assert_eq!(call_count_line(1, Some(0), true), "1 in call · you started this");
        assert!(is_call_full(5, Some(5)));
        assert!(!is_call_full(4, Some(5)));
        assert!(!is_call_full(9, None));
        assert_eq!(member_limit_message(5), "This Calls channel has reached its member limit of 5");
        assert_eq!(ends_when_notice(false, true, None), None);
        assert_eq!(ends_when_notice(true, true, None).as_deref(), Some("Ends for everyone when you leave"));
        assert_eq!(ends_when_notice(true, false, Some(" Ann ")).as_deref(), Some("This call ends when Ann leaves"));
        assert_eq!(ends_when_notice(true, false, Some("  ")).as_deref(), Some("This call ends when the person who started it leaves"));
    }

    #[test]
    fn rename_and_speak_rules() {
        assert!(can_rename_call(false, true, true, false));
        assert!(!can_rename_call(false, false, true, false));
        assert!(can_rename_call(false, false, false, true));
        assert!(!can_rename_call(true, true, true, true));
        assert!(!can_rename_call(false, true, false, false));
        assert!(can_speak_in(None));
        assert!(!can_speak_in(Some(bits::VIEW_CHANNEL | bits::CONNECT)));
        assert!(can_speak_in(Some(bits::VIEW_CHANNEL | bits::CONNECT | bits::SPEAK)));
        assert!(can_speak_in(Some(bits::ADMINISTRATOR)));
    }
}
