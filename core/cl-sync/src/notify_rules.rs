//! Notification rules, ported from desktop so both phone apps decide the same way:
//! `utils/mentionKeywords.ts` (whole-word keywords), `hooks/useDndState.ts` `computeDnd`,
//! `utils/notificationDecision.ts` `resolveNotification`, `utils/unreadBadges.ts`
//! `trayBadgeCount`. Pure functions over plain data (no store, no clock), so they are
//! unit-tested against the desktop cases; the `Engine` wrappers at the bottom feed them the
//! settings.
use crate::engine::Engine;
use crate::Result;
use crate::server_ext::NotifMode;

// ── keywords ───────────────────────────────────────────────────────────────────────────

/// A JS `\w` character (ASCII letter, digit, underscore). Desktop's keyword regex is
/// `(?:^|\W)kw(?:\W|$)` over the lower-cased text, and `\W` in JS is ASCII-only: a letter
/// like `é` is a NON-word character there, so "caf" is a hit in "café". Mirrored on purpose.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Desktop `matchesKeyword`: the first keyword found in `text` as a whole word, ignoring case.
/// "deploy" matches "deploy!" but not "redeployment". Blank keywords are skipped.
pub fn matches_keyword(text: &str, keywords: &[String]) -> Option<String> {
    if keywords.is_empty() || text.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    for kw in keywords {
        let k = kw.trim().to_lowercase();
        if k.is_empty() {
            continue;
        }
        let mut from = 0;
        while let Some(i) = lower[from..].find(&k) {
            let start = from + i;
            let end = start + k.len();
            let before_ok = lower[..start].chars().next_back().is_none_or(|c| !is_word(c));
            let after_ok = lower[end..].chars().next().is_none_or(|c| !is_word(c));
            if before_ok && after_ok {
                return Some(kw.clone());
            }
            // Next candidate, one character on (stay on a char boundary).
            from = start + lower[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// The keyword list as the settings pane stores it: one per line, trimmed, no blanks.
pub fn parse_keywords(raw: &str) -> Vec<String> {
    raw.split('\n').map(|k| k.trim().chars().take(MAX_KEYWORD_LEN).collect::<String>()).filter(|k| !k.is_empty()).collect()
}

/// Desktop's keyword input `maxLength={60}`.
pub const MAX_KEYWORD_LEN: usize = 60;

// ── do not disturb ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct DndPrefs {
    pub manual: bool,
    pub schedule_enabled: bool,
    /// Minutes after midnight.
    pub start_minute: u32,
    pub end_minute: u32,
    /// 0 = Sunday.
    pub days: Vec<u32>,
    pub when_in_call: bool,
    pub when_screensharing: bool,
    /// Always on for the status choice "Do Not Disturb" (desktop default; the toggle is locked).
    pub when_status_dnd: bool,
    pub when_status_away: bool,
    pub let_mentions_through: bool,
}

impl Default for DndPrefs {
    /// Desktop `DEFAULT_PREFS`.
    fn default() -> Self {
        Self {
            manual: false, schedule_enabled: false, start_minute: 22 * 60, end_minute: 8 * 60, days: (0..7).collect(),
            when_in_call: false, when_screensharing: true, when_status_dnd: true, when_status_away: false,
            let_mentions_through: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DndInputs {
    /// The user's own status choice: online | away | dnd | offline.
    pub status: String,
    pub in_call: bool,
    pub screensharing: bool,
    pub minute_of_day: u32,
    /// 0 = Sunday.
    pub day_of_week: u32,
}

fn in_schedule(p: &DndPrefs, i: &DndInputs) -> bool {
    if !p.schedule_enabled || p.days.is_empty() || !p.days.contains(&i.day_of_week) {
        return false;
    }
    if p.start_minute <= p.end_minute {
        i.minute_of_day >= p.start_minute && i.minute_of_day < p.end_minute
    } else {
        // Overnight (23:00-07:00). Desktop tests TODAY's day against both halves.
        i.minute_of_day >= p.start_minute || i.minute_of_day < p.end_minute
    }
}

/// Desktop `computeDnd`: why Do Not Disturb is on right now, or `None`. Same order as desktop:
/// manual, status DND, status away, in a call, screen sharing, (game: never on a phone), schedule.
pub fn compute_dnd(p: &DndPrefs, i: &DndInputs) -> Option<&'static str> {
    if p.manual { return Some("manual"); }
    if p.when_status_dnd && i.status == "dnd" { return Some("status_dnd"); }
    if p.when_status_away && i.status == "away" { return Some("status_away"); }
    if p.when_in_call && i.in_call { return Some("in_call"); }
    if p.when_screensharing && i.screensharing { return Some("screensharing"); }
    if in_schedule(p, i) { return Some("schedule"); }
    None
}

// ── what an incoming message does ──────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct ResolveInput<'a> {
    pub text: &'a str,
    /// A direct ping (@you, @everyone, a role you hold). Keywords are matched here.
    pub direct_mention: bool,
    pub keywords: &'a [String],
    pub mode: NotifMode,
    /// The user is demonstrably looking at this conversation (app on screen AND it is open).
    pub seen: bool,
    pub suppress_when_active_conv: bool,
    pub dnd_active: bool,
    pub dnd_let_mentions_through: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub is_mention: bool,
    pub counts_mention: bool,
    pub counts_unread: bool,
    /// Banner + sound.
    pub alerts: bool,
}

/// Desktop `resolveNotification`. DND swallows the alert but never the count; a mention counts
/// even in a muted chat; @mentions-only still accumulates unread (quietly).
pub fn resolve_notification(i: &ResolveInput) -> Resolved {
    let is_mention = i.direct_mention || matches_keyword(i.text, i.keywords).is_some();
    let mode_allows = i.mode == NotifMode::All || is_mention;
    let dnd_swallows = i.dnd_active && !(is_mention && i.dnd_let_mentions_through);
    Resolved {
        is_mention,
        counts_mention: !i.seen && is_mention,
        counts_unread: !i.seen && i.mode != NotifMode::None,
        alerts: mode_allows && !dnd_swallows && !(i.suppress_when_active_conv && i.seen),
    }
}

// ── badge ──────────────────────────────────────────────────────────────────────────────

/// One conversation or channel's contribution inputs.
#[derive(Clone, Copy, Debug)]
pub struct BadgeSource {
    pub unread: u32,
    pub mentions: u32,
    pub mode: NotifMode,
}

#[derive(Clone, Copy, Debug)]
pub struct BadgePrefs {
    pub show: bool,
    pub only_mentions: bool,
    pub includes_muted: bool,
}

/// Desktop `trayBadgeCount`: only what is allowed to PING counts. @mentions-only contributes
/// its mentions; muted contributes mentions only with "include muted"; "mentions only" sums
/// mentions of everything. Mentions are never added to a loud source's unread (a subset of it).
pub fn badge_count(p: BadgePrefs, sources: &[BadgeSource]) -> u32 {
    if !p.show { return 0; }
    sources.iter().map(|s| source_badge(p, *s)).sum()
}

/// A single source's share of [`badge_count`] (the per-notification number).
pub fn source_badge(p: BadgePrefs, s: BadgeSource) -> u32 {
    if !p.show { return 0; }
    if p.only_mentions { return s.mentions; }
    match s.mode {
        NotifMode::All => s.unread,
        NotifMode::Mentions => s.mentions,
        NotifMode::None => if p.includes_muted { s.mentions } else { 0 },
    }
}

// ── engine wrappers ────────────────────────────────────────────────────────────────────

/// What the platform knows at notify time.
#[derive(Clone, Debug, Default)]
pub struct AlertContext {
    /// The app is on screen.
    pub foreground: bool,
    pub active_conversation: Option<String>,
    pub in_call: bool,
    pub screensharing: bool,
    pub minute_of_day: u32,
    pub day_of_week: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertDecision {
    /// Post a banner at all.
    pub show: bool,
    /// ...with a sound (Notification sounds on). With `in_app` it is the in-app sound.
    pub sound: bool,
    /// The app is on screen and this message is for a chat that is NOT the open one: no system
    /// notification (`show` stays false), but an in-app banner and the sound, like desktop (its sound plays
    /// while the window is focused; only the OS toast is held back). Never for the open chat.
    pub in_app: bool,
    /// Why it was held back (diagnostics/tests): master_off | app_open | active_conversation | dnd:<reason>.
    pub reason: String,
}

impl Engine {
    fn setting_bool(&self, key: &str, default: bool) -> bool {
        self.setting(key).map(|v| v == "true").unwrap_or(default)
    }

    pub fn notif_keywords(&self) -> Vec<String> {
        parse_keywords(&self.setting("notif.keywords").unwrap_or_default())
    }

    /// Whether `text` pings the viewer by a configured keyword (whole word).
    pub fn text_hits_keyword(&self, text: &str) -> bool {
        matches_keyword(text, &self.notif_keywords()).is_some()
    }

    pub fn dnd_prefs(&self) -> DndPrefs {
        let d = DndPrefs::default();
        let num = |k: &str, def: u32| self.setting(k).and_then(|v| v.parse::<f32>().ok()).map(|f| f as u32).unwrap_or(def);
        DndPrefs {
            manual: self.setting_bool("notif.dnd_manual", d.manual),
            schedule_enabled: self.setting_bool("notif.dnd_schedule_enabled", d.schedule_enabled),
            start_minute: num("notif.dnd_start", d.start_minute),
            end_minute: num("notif.dnd_end", d.end_minute),
            days: self.setting("notif.dnd_days").map(|s| s.chars().filter_map(|c| c.to_digit(10)).collect()).unwrap_or(d.days),
            when_in_call: self.setting_bool("notif.dnd_when_in_call", d.when_in_call),
            when_screensharing: self.setting_bool("notif.dnd_when_screensharing", d.when_screensharing),
            when_status_dnd: true,
            when_status_away: self.setting_bool("notif.dnd_when_status_away", d.when_status_away),
            let_mentions_through: self.setting_bool("notif.dnd_let_mentions_through", d.let_mentions_through),
        }
    }

    /// Why Do Not Disturb is on right now (the user's own status comes from the core).
    pub fn dnd_reason(&self, ctx: &AlertContext) -> Option<&'static str> {
        let status = self.own_status_cached().status;
        compute_dnd(&self.dnd_prefs(), &DndInputs {
            status, in_call: ctx.in_call, screensharing: ctx.screensharing,
            minute_of_day: ctx.minute_of_day, day_of_week: ctx.day_of_week,
        })
    }

    /// The gate every message banner passes (desktop `useNotificationDispatch.notify` +
    /// `resolveNotification`): master switch, app open, the open conversation, Do Not Disturb with
    /// its mention exception. The chat's own level was already applied when the notification was
    /// built (`take_notifications`), so it is not looked at again here.
    pub fn notif_alert(&self, conversation_id: &str, is_mention: bool, ctx: &AlertContext) -> AlertDecision {
        let hold = |why: &str| AlertDecision { show: false, sound: false, in_app: false, reason: why.into() };
        if !self.setting_bool("notif.enabled", true) { return hold("master_off"); }
        let app_open = ctx.foreground && self.setting_bool("notif.suppress_when_app_open", true);
        let seen = ctx.foreground && ctx.active_conversation.as_deref() == Some(conversation_id);
        let dnd = self.dnd_reason(ctx);
        let p = self.dnd_prefs();
        let r = resolve_notification(&ResolveInput {
            text: "", direct_mention: is_mention, keywords: &[], mode: NotifMode::All, seen,
            suppress_when_active_conv: self.setting_bool("notif.suppress_when_active_conv", true),
            dnd_active: dnd.is_some(), dnd_let_mentions_through: p.let_mentions_through,
        });
        if !r.alerts {
            return hold(&match (dnd, seen) { (Some(d), _) if !(is_mention && p.let_mentions_through) => format!("dnd:{d}"), _ => "active_conversation".into() });
        }
        let sound = self.setting_bool("notif.sounds_enabled", true);
        // App open: the same rules decided it is worth an alert, but it is shown inside the app.
        if app_open { return AlertDecision { show: false, sound, in_app: true, reason: "app_open".into() }; }
        AlertDecision { show: true, sound, in_app: false, reason: String::new() }
    }

    pub fn badge_prefs_pub(&self) -> BadgePrefs { self.badge_prefs() }

    /// People who accepted a friend request WE sent since the last call (desktop plays the
    /// `friend_request` sound for these too). A friend you accepted yourself is not announced:
    /// only someone who was in the outgoing list last time and is now a friend counts. The first
    /// call only records the state.
    pub fn take_friend_accepted_notices(&self) -> Vec<crate::friends::Person> {
        let Some(f) = self.friends() else { return vec![] };
        let key = "friend_outgoing_seen_v1";
        let raw = self.with_store(|s| cl_store::repo::meta_get(s.conn(), key)).ok().flatten();
        let prev: Option<Vec<String>> = raw.as_deref().and_then(|j| serde_json::from_str(j).ok());
        let now: Vec<String> = f.outgoing.iter().map(|p| p.user_id.clone()).collect();
        // ios-nse: compare-and-set across the app / Notification Service Extension processes (one announcement per acceptance).
        if !self.with_store(|s| cl_store::repo::meta_cas(s.conn(), key, raw.as_deref(), &serde_json::to_string(&now).unwrap_or_default())).unwrap_or(false) { return vec![] }
        let Some(prev) = prev else { return vec![] };
        f.accepted.into_iter().filter(|p| prev.contains(&p.user_id)).collect()
    }

    /// A channel's OWN level (desktop `cipherline_channel_notif_prefs`), `None` = follows its server.
    pub fn channel_notif_override(&self, channel_id: &str) -> Option<NotifMode> {
        self.setting(&format!("notif.channel.{channel_id}")).and_then(|v| NotifMode::parse(&v))
    }

    /// Set (or, with `None`, clear back to the server's level) a channel's own level.
    pub fn set_channel_notif_override(&self, channel_id: &str, mode: Option<NotifMode>) -> Result<()> {
        // "Mute" is the timed-mute record now (desktop `channelMute`): a permanent per-channel mute is "until I turn it back on".
        // The level itself keeps only All / @mentions / follow-the-server.
        if mode == Some(NotifMode::None) {
            self.migrate_permanent_mutes();
            self.set_setting(&format!("notif.channel.{channel_id}"), None)?;
            self.mute_set(channel_id, crate::timed_mute::MuteDuration::Forever)?;
            return Ok(());
        }
        self.set_setting(&format!("notif.channel.{channel_id}"), mode.map(NotifMode::as_str))?;
        self.emit(crate::engine::EngineEvent::ServersChanged);
        Ok(())
    }

    fn badge_prefs(&self) -> BadgePrefs {
        BadgePrefs {
            show: self.setting_bool("notif.show_badge_count", true),
            only_mentions: self.setting_bool("notif.badge_only_mentions", false),
            includes_muted: self.setting_bool("notif.badge_includes_muted", false),
        }
    }

    /// This conversation's number for its notification, by the badge rules.
    pub fn conversation_badge(&self, conversation_id: &str) -> u32 {
        source_badge(self.badge_prefs(), BadgeSource {
            unread: self.unread_count(conversation_id), mentions: self.mention_count(conversation_id), mode: self.chat_notif_mode(conversation_id),
        })
    }

    /// The whole app badge (desktop `trayBadgeCount`): DMs/groups plus every server channel.
    pub fn app_badge_count(&self) -> u32 {
        let p = self.badge_prefs();
        if !p.show { return 0; }
        let mut sources = Vec::new();
        let mutes = self.mutes();
        for c in self.with_read(|s| cl_store::repo::conversations(s.conn())).unwrap_or_default() {
            sources.push(BadgeSource { unread: self.unread_count(&c.id), mentions: self.mention_count(&c.id), mode: self.chat_notif_mode_in(&mutes, &c.id) });
        }
        for sv in self.servers().unwrap_or_default() {
            let Some(layout) = self.server_layout(&sv.server_id) else { continue };
            for c in layout.channels.iter().filter(|c| c.kind == "text") {
                sources.push(BadgeSource { unread: c.unread, mentions: c.mentions, mode: self.channel_notif_mode(&sv.server_id, &c.channel_id) });
            }
        }
        badge_count(p, &sources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kws(k: &[&str]) -> Vec<String> { k.iter().map(|s| s.to_string()).collect() }

    // desktop mentionKeywords cases
    #[test]
    fn keyword_is_whole_word_and_case_insensitive() {
        assert!(matches_keyword("please DEPLOY!", &kws(&["deploy"])).is_some());
        assert!(matches_keyword("redeployment done", &kws(&["deploy"])).is_none());
        assert!(matches_keyword("deploying now", &kws(&["deploy"])).is_none());
        assert!(matches_keyword("deploy", &kws(&["deploy"])).is_some());
        assert!(matches_keyword("a deploy", &kws(&["Deploy"])).is_some());
        assert!(matches_keyword("see (deploy)", &kws(&["deploy"])).is_some());
        assert!(matches_keyword("deploy_now", &kws(&["deploy"])).is_none(), "underscore is a word char");
        assert!(matches_keyword("deploy2", &kws(&["deploy"])).is_none());
    }

    #[test]
    fn keyword_edge_cases() {
        assert!(matches_keyword("", &kws(&["x"])).is_none());
        assert!(matches_keyword("hello", &[]).is_none());
        assert!(matches_keyword("hello", &kws(&["", "  "])).is_none(), "blank keywords are skipped");
        assert_eq!(matches_keyword("hi there", &kws(&["nope", "there"])).as_deref(), Some("there"));
        // a hit later in the text after a near-miss earlier
        assert!(matches_keyword("redeploy then deploy", &kws(&["deploy"])).is_some());
        // regex metacharacters are literal
        assert!(matches_keyword("what is c++ ?", &kws(&["c++"])).is_some());
        assert!(matches_keyword("a.b", &kws(&["a.b"])).is_some());
        assert!(matches_keyword("axb", &kws(&["a.b"])).is_none());
        // JS \W is ASCII only: a non-ASCII letter next to the keyword is a boundary
        assert!(matches_keyword("café", &kws(&["caf"])).is_some());
        // multibyte text must not panic
        assert!(matches_keyword("ééé deploy ééé", &kws(&["deploy"])).is_some());
        assert!(matches_keyword("日本語 ok", &kws(&["ok"])).is_some());
    }

    #[test]
    fn keyword_list_parsing() {
        assert_eq!(parse_keywords("a\n\n  b  \n"), kws(&["a", "b"]));
        assert_eq!(parse_keywords(&"x".repeat(80))[0].len(), MAX_KEYWORD_LEN);
    }

    fn at(status: &str, minute: u32, day: u32) -> DndInputs {
        DndInputs { status: status.into(), minute_of_day: minute, day_of_week: day, ..Default::default() }
    }

    #[test]
    fn dnd_defaults_and_order() {
        let p = DndPrefs::default();
        assert_eq!(compute_dnd(&p, &at("online", 600, 1)), None);
        // status DND is always on; away only when asked; in call only when asked (default off)
        assert_eq!(compute_dnd(&p, &at("dnd", 600, 1)), Some("status_dnd"));
        assert_eq!(compute_dnd(&p, &at("away", 600, 1)), None);
        let mut i = at("online", 600, 1);
        i.in_call = true;
        assert_eq!(compute_dnd(&p, &i), None, "in-call auto-DND defaults off");
        i.screensharing = true;
        assert_eq!(compute_dnd(&p, &i), Some("screensharing"), "screen sharing defaults on");
        let p2 = DndPrefs { when_in_call: true, when_status_away: true, ..p.clone() };
        assert_eq!(compute_dnd(&p2, &{ let mut x = at("online", 600, 1); x.in_call = true; x }), Some("in_call"));
        assert_eq!(compute_dnd(&p2, &at("away", 600, 1)), Some("status_away"));
        // manual wins and names itself
        assert_eq!(compute_dnd(&DndPrefs { manual: true, ..p }, &at("online", 600, 1)), Some("manual"));
    }

    #[test]
    fn dnd_schedule_same_day_and_overnight() {
        let day = DndPrefs { schedule_enabled: true, start_minute: 9 * 60, end_minute: 17 * 60, ..Default::default() };
        assert_eq!(compute_dnd(&day, &at("online", 9 * 60, 2)), Some("schedule"));
        assert_eq!(compute_dnd(&day, &at("online", 17 * 60 - 1, 2)), Some("schedule"));
        assert_eq!(compute_dnd(&day, &at("online", 17 * 60, 2)), None, "end is exclusive");
        assert_eq!(compute_dnd(&day, &at("online", 8 * 60 + 59, 2)), None);
        let night = DndPrefs { schedule_enabled: true, ..Default::default() }; // 22:00 -> 08:00
        assert_eq!(compute_dnd(&night, &at("online", 23 * 60, 3)), Some("schedule"));
        assert_eq!(compute_dnd(&night, &at("online", 3 * 60, 3)), Some("schedule"));
        assert_eq!(compute_dnd(&night, &at("online", 12 * 60, 3)), None);
        // desktop tests TODAY's day against both halves of an overnight window
        let weekdays = DndPrefs { schedule_enabled: true, days: vec![1, 2, 3, 4, 5], ..Default::default() };
        assert_eq!(compute_dnd(&weekdays, &at("online", 2 * 60, 6)), None, "Saturday 02:00: today is not a chosen day");
        assert_eq!(compute_dnd(&weekdays, &at("online", 2 * 60, 1)), Some("schedule"));
        assert_eq!(compute_dnd(&DndPrefs { schedule_enabled: true, days: vec![], ..Default::default() }, &at("online", 23 * 60, 1)), None);
        assert_eq!(compute_dnd(&DndPrefs { schedule_enabled: false, ..Default::default() }, &at("online", 23 * 60, 1)), None);
    }

    fn input<'a>(text: &'a str, direct: bool, kw: &'a [String], mode: NotifMode) -> ResolveInput<'a> {
        ResolveInput { text, direct_mention: direct, keywords: kw, mode, seen: false, suppress_when_active_conv: true, dnd_active: false, dnd_let_mentions_through: false }
    }

    // desktop notificationDecision cases
    #[test]
    fn resolve_all_mentions_none() {
        let k = kws(&[]);
        let r = resolve_notification(&input("hi", false, &k, NotifMode::All));
        assert!(r.alerts && r.counts_unread && !r.counts_mention && !r.is_mention);
        let r = resolve_notification(&input("hi", false, &k, NotifMode::Mentions));
        assert!(!r.alerts && r.counts_unread, "@mentions-only still accumulates unread, quietly");
        let r = resolve_notification(&input("hi", true, &k, NotifMode::Mentions));
        assert!(r.alerts && r.counts_mention);
        let r = resolve_notification(&input("hi", false, &k, NotifMode::None));
        assert!(!r.alerts && !r.counts_unread);
        let r = resolve_notification(&input("hi", true, &k, NotifMode::None));
        assert!(r.alerts && r.counts_mention && !r.counts_unread, "a ping gets through a mute");
    }

    #[test]
    fn keyword_counts_as_a_mention_everywhere() {
        let k = kws(&["deploy"]);
        let hit = resolve_notification(&input("time to deploy", false, &k, NotifMode::Mentions));
        assert!(hit.is_mention && hit.alerts && hit.counts_mention);
        let near = resolve_notification(&input("redeployment", false, &k, NotifMode::Mentions));
        assert!(!near.is_mention && !near.alerts, "near-miss is not a mention");
    }

    #[test]
    fn dnd_swallows_alert_not_count_and_mentions_may_pierce() {
        let k = kws(&["deploy"]);
        let mut i = input("hi", false, &k, NotifMode::All);
        i.dnd_active = true;
        let r = resolve_notification(&i);
        assert!(!r.alerts && r.counts_unread, "DND never hides the count");
        i.dnd_let_mentions_through = true;
        assert!(!resolve_notification(&i).alerts, "no mention, still swallowed");
        i.direct_mention = true;
        assert!(resolve_notification(&i).alerts);
        let mut kw = input("deploy now", false, &k, NotifMode::All);
        kw.dnd_active = true;
        assert!(!resolve_notification(&kw).alerts, "let-through is off: even a keyword is swallowed");
        kw.dnd_let_mentions_through = true;
        assert!(resolve_notification(&kw).alerts, "a keyword pierces DND like a ping");
    }

    #[test]
    fn open_conversation_is_seen() {
        let k = kws(&[]);
        let mut i = input("hi", true, &k, NotifMode::All);
        i.seen = true;
        let r = resolve_notification(&i);
        assert!(!r.alerts && !r.counts_unread && !r.counts_mention);
        i.suppress_when_active_conv = false;
        let r = resolve_notification(&i);
        assert!(r.alerts, "alerts if the user turned the suppression off");
        assert!(!r.counts_unread, "but nothing is unread while looking at it");
    }

    // desktop unreadBadges.trayBadgeCount cases
    fn src(unread: u32, mentions: u32, mode: NotifMode) -> BadgeSource { BadgeSource { unread, mentions, mode } }
    const SHOW: BadgePrefs = BadgePrefs { show: true, only_mentions: false, includes_muted: false };

    #[test]
    fn badge_counts_only_what_may_ping() {
        let s = [src(3, 1, NotifMode::All), src(5, 2, NotifMode::Mentions), src(7, 4, NotifMode::None)];
        assert_eq!(badge_count(SHOW, &s), 3 + 2, "loud unread + mentions-only mentions; muted nothing");
        assert_eq!(badge_count(BadgePrefs { includes_muted: true, ..SHOW }, &s), 3 + 2 + 4);
        assert_eq!(badge_count(BadgePrefs { only_mentions: true, ..SHOW }, &s), 1 + 2 + 4, "mentions only sums every mention");
        assert_eq!(badge_count(BadgePrefs { show: false, ..SHOW }, &s), 0);
        assert_eq!(badge_count(SHOW, &[]), 0);
    }

    // ── the engine gate, with real settings ──
    use crate::engine::EngineConfig;
    use cl_net::ApiConfig;
    use cl_store::repo;

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [3; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap();
        e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "me").unwrap());
        e
    }

    fn ctx(foreground: bool) -> AlertContext { AlertContext { foreground, minute_of_day: 12 * 60, day_of_week: 3, ..Default::default() } }

    #[test]
    fn gate_follows_master_app_open_and_dnd() {
        let e = engine();
        assert!(e.notif_alert("c", false, &ctx(false)).show, "defaults: background, nothing paused");
        assert!(e.notif_alert("c", false, &ctx(false)).sound);
        let open = e.notif_alert("c", false, &ctx(true));
        assert_eq!(open.reason, "app_open");
        assert!(!open.show && open.in_app && open.sound, "app open: no system banner, but an in-app banner + sound for another chat");
        let mut on_c = ctx(true);
        on_c.active_conversation = Some("c".into());
        let same = e.notif_alert("c", false, &on_c);
        assert!(!same.show && !same.in_app && !same.sound, "never for the chat that is open");
        e.set_setting("notif.dnd_manual", Some("true")).unwrap();
        assert!(!e.notif_alert("c", false, &ctx(true)).in_app, "Do Not Disturb silences the in-app banner too");
        e.set_setting("notif.dnd_manual", Some("false")).unwrap();
        assert!(!e.notif_alert("c", false, &ctx(false)).in_app, "in the background it is a system banner, not in-app");
        e.set_setting("notif.suppress_when_app_open", Some("false")).unwrap();
        assert!(e.notif_alert("c", false, &ctx(true)).show, "app open is allowed when the user says so");
        let mut seen = ctx(true);
        seen.active_conversation = Some("c".into());
        assert_eq!(e.notif_alert("c", false, &seen).reason, "active_conversation");
        assert!(e.notif_alert("other", false, &seen).show);
        e.set_setting("notif.sounds_enabled", Some("false")).unwrap();
        let d = e.notif_alert("c", false, &ctx(false));
        assert!(d.show && !d.sound, "sounds off still shows a banner");
        e.set_setting("notif.enabled", Some("false")).unwrap();
        assert_eq!(e.notif_alert("c", true, &ctx(false)).reason, "master_off");
    }

    #[test]
    fn manual_dnd_in_call_status_and_the_mention_exception() {
        let e = engine();
        e.set_setting("notif.dnd_manual", Some("true")).unwrap();
        assert_eq!(e.notif_alert("c", false, &ctx(false)).reason, "dnd:manual");
        assert_eq!(e.notif_alert("c", true, &ctx(false)).reason, "dnd:manual", "let-through is off by default");
        e.set_setting("notif.dnd_let_mentions_through", Some("true")).unwrap();
        assert!(e.notif_alert("c", true, &ctx(false)).show);
        assert!(!e.notif_alert("c", false, &ctx(false)).show);
        e.set_setting("notif.dnd_manual", None).unwrap();
        // in a call: off by default, on when chosen
        let mut c = ctx(false);
        c.in_call = true;
        assert!(e.notif_alert("c", false, &c).show);
        e.set_setting("notif.dnd_when_in_call", Some("true")).unwrap();
        assert_eq!(e.notif_alert("c", false, &c).reason, "dnd:in_call");
        assert_eq!(e.dnd_reason(&c), Some("in_call"));
        // schedule from the stored settings
        e.set_setting("notif.dnd_schedule_enabled", Some("true")).unwrap();
        e.set_setting("notif.dnd_start", Some("660.0")).unwrap();
        e.set_setting("notif.dnd_end", Some("780.0")).unwrap();
        e.set_setting("notif.dnd_days", Some("3")).unwrap();
        assert_eq!(e.dnd_reason(&ctx(false)), Some("schedule"), "12:00 on a Wednesday, 11:00-13:00");
        e.set_setting("notif.dnd_days", Some("1")).unwrap();
        assert_eq!(e.dnd_reason(&ctx(false)), None);
    }

    #[test]
    fn channel_override_beats_the_server_and_clears() {
        let e = engine();
        assert_eq!(e.channel_notif_override("c1"), None);
        // "Mute" is the timed-mute record now: the old level none becomes "until I turn it back on".
        e.set_channel_notif_override("c1", Some(NotifMode::None)).unwrap();
        assert_eq!(e.channel_notif_override("c1"), None, "no level is stored for it");
        assert_eq!(e.mute_state("c1"), Some(None));
        assert_eq!(e.channel_notif_mode("s1", "c1"), NotifMode::None, "the mute is what the rules read");
        e.set_channel_notif_override("c1", None).unwrap();
        assert_eq!(e.channel_notif_mode("s1", "c1"), NotifMode::None, "picking Server default is not an unmute");
        e.unmute("c1").unwrap();
        assert_eq!(e.channel_notif_mode("s1", "c1"), NotifMode::All, "back to the server default");
    }

    #[test]
    fn accepted_friend_notices_only_follow_our_own_requests() {
        use crate::friends::{Friends, Person};
        let e = engine();
        let person = |id: &str| Person { user_id: id.into(), username: id.into(), friend_table_id: id.into(), ..Default::default() };
        let set = |f: Friends| e.with_store(|s| repo::meta_set(s.conn(), "friends_cache_v1", &serde_json::to_string(&f).unwrap())).unwrap();
        assert!(e.take_friend_accepted_notices().is_empty(), "no friends list yet");
        set(Friends { outgoing: vec![person("a")], accepted: vec![person("z")], ..Default::default() });
        assert!(e.take_friend_accepted_notices().is_empty(), "the first look only records");
        // a accepts our request; z was already a friend; b is someone we accepted ourselves
        set(Friends { accepted: vec![person("z"), person("a"), person("b")], ..Default::default() });
        let n = e.take_friend_accepted_notices();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].user_id, "a");
        assert!(e.take_friend_accepted_notices().is_empty(), "announced once");
    }

    #[test]
    fn keyword_whole_word_feeds_unread_mentions() {
        let e = engine();
        e.set_setting("notif.keywords", Some("deploy\nlunch")).unwrap();
        assert_eq!(e.notif_keywords(), kws(&["deploy", "lunch"]));
        assert!(e.text_hits_keyword("Lunch?"));
        assert!(!e.text_hits_keyword("redeployment"));
    }
}
