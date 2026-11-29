//! The full profile's tabs beyond Overview — desktop `ProfileFullView.tsx`:
//!   Achievements  GET /users/:id/achievements (unlocked ids + months)
//!   Integrations  GET /users/:id/steam (verified Steam card + stats, `useProfileRelations.ts`
//!                 `readSteamCard` / `utils/integrations/api.ts` `readSteamActivity`),
//!                 GET /users/:id/integrations (the Spotify showcase, `readSpotifyItems`),
//!                 GET /integrations/art?ref= (third-party pictures THROUGH our API, `fetchArt`)
//!   Overview      GET /users/:id/most-played (`useMostPlayed.ts`)
//! Mutual friends / servers live in `profile.rs`.
//!
//! Every read is untrusted wire: each field is type-checked and bounded here, an art ref must
//! name the game it belongs to, images are only ever `data:image/(png|jpeg|gif);base64,…`
//! (this device never talks to Steam's or Spotify's CDN), and every URL is BUILT here from a
//! validated id, never taken from the wire. The server enforces who may see what (the owner's
//! `links` visibility, the "Show Steam stats" switch, most-played = self + accepted friends).
use serde_json::Value;

use cl_crypto::encoding::from_b64;
use crate::engine::Engine;
use crate::Result;

// ── wire helpers (desktop `text` / `count` / `appId` / `month` / `day`) ─────────────────────

/// Unicode format characters (general category Cf) that `text()` strips besides controls.
fn is_format_char(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x180E
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF
        | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// Desktop `text(v, max)`: a string with control / format characters removed, trimmed, at most
/// `max` chars; None when nothing is left.
pub fn clean_text(v: Option<&Value>, max: usize) -> Option<String> {
    let s: String = v?.as_str()?.chars().filter(|c| !c.is_control() && !is_format_char(*c)).collect();
    let s: String = s.trim().chars().take(max).collect();
    let s = s.trim().to_owned();
    (!s.is_empty()).then_some(s)
}

/// Desktop `count(v, max)`: a whole number 0..=max (floats and negatives are not counts).
fn count(v: Option<&Value>, max: u64) -> Option<u64> {
    v?.as_u64().filter(|n| *n <= max)
}

fn app_id(v: Option<&Value>) -> Option<u32> {
    v?.as_u64().filter(|n| *n > 0 && *n <= u32::MAX as u64).map(|n| n as u32)
}

fn obj(v: Option<&Value>) -> Option<&serde_json::Map<String, Value>> {
    v?.as_object()
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 'YYYY-MM' with a 20xx year and a real month.
fn month(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    // ASCII first: the string is a peer's, and byte-offset slicing of a multi-byte one panics (I-03).
    if !s.is_ascii() { return None; }
    let ok = s.len() == 7 && s.starts_with("20") && digits(&s[0..4]) && &s[4..5] == "-" && digits(&s[5..7])
        && (1..=12).contains(&s[5..7].parse::<u32>().ok()?);
    ok.then(|| s.to_owned())
}

/// 'YYYY-MM-DD' with a 20xx year, a real month and a day 01..31.
fn day(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    if !s.is_ascii() || s.len() != 10 || &s[7..8] != "-" { return None; }
    month(Some(&Value::String(s[..7].to_owned())))?;
    let d: u32 = digits(&s[8..10]).then(|| s[8..10].parse().ok()).flatten()?;
    (1..=31).contains(&d).then(|| s.to_owned())
}

/// Desktop `ART_REF_RE`: `steam:<appid>:(capsule|header|portrait|icon:<40 hex>)`,
/// `spotify:(i|a|f):<40 hex>` or `spotify:m:<160 hex>`. Nothing else is ever fetched.
pub fn is_art_ref(r: &str) -> bool {
    if r.len() > 180 { return false; }
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if let Some(rest) = r.strip_prefix("steam:") {
        let Some((id, kind)) = rest.split_once(':') else { return false };
        if id.is_empty() || id.len() > 10 || !digits(id) || id.starts_with('0') { return false; }
        return matches!(kind, "capsule" | "header" | "portrait") || kind.strip_prefix("icon:").is_some_and(|h| hex(h, 40));
    }
    if let Some(rest) = r.strip_prefix("spotify:") {
        return match rest.split_once(':') {
            Some(("i" | "a" | "f", h)) => hex(h, 40),
            Some(("m", h)) => hex(h, 160),
            _ => false,
        };
    }
    false
}

/// The most picture bytes accepted from one data URI (a Steam avatar / capsule is far smaller).
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;

/// A `data:image/(png|jpeg|gif);base64,…` URI → its bytes; anything else (another scheme, SVG,
/// a URL) → None.
pub fn data_image(v: Option<&Value>) -> Option<Vec<u8>> {
    let s = v?.as_str()?;
    let body = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/gif;base64,"].iter().find_map(|p| s.strip_prefix(p))?;
    if body.is_empty() || body.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 + 4 { return None; }
    if !body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')) { return None; }
    from_b64(body).ok().filter(|b| !b.is_empty() && b.len() <= MAX_IMAGE_BYTES)
}

// ── Steam ───────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamArt {
    pub capsule: Option<String>,
    pub header: Option<String>,
    pub portrait: Option<String>,
    pub icon: Option<String>,
}

impl SteamArt {
    /// The refs to try for a wide picture, in desktop's order (capsule, then header, then icon).
    pub fn wide(&self) -> Vec<String> {
        [&self.capsule, &self.header, &self.icon].into_iter().flatten().cloned().collect()
    }
}

/// A ref must name THIS game: a capsule for app 570 cannot be another app's.
fn read_art(v: Option<&Value>, id: Option<u32>) -> Option<SteamArt> {
    let o = obj(v)?;
    let id = id?;
    let prefix = format!("steam:{id}:");
    let mine = |k: &str| o.get(k).and_then(Value::as_str).filter(|r| is_art_ref(r) && r.starts_with(&prefix)).map(str::to_owned);
    Some(SteamArt { capsule: mine("capsule"), header: mine("header"), portrait: mine("portrait"), icon: mine("icon") })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamGame {
    pub app_id: u32,
    pub name: String,
    /// The last two weeks (recent games only; 0 for top games).
    pub minutes_2w: u64,
    pub minutes_total: u64,
    pub art: SteamArt,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamAchievement {
    pub name: String,
    pub description: Option<String>,
    /// 'YYYY-MM-DD'
    pub unlocked_on: Option<String>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamGameAchievements {
    pub app_id: u32,
    pub game: String,
    pub unlocked: u64,
    pub total: u64,
    pub recent: Vec<SteamAchievement>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamNowPlaying {
    pub app_id: Option<u32>,
    pub name: String,
    pub art: Option<SteamArt>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamXp {
    pub into_level: u64,
    pub level_span: u64,
    pub to_next: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamActivity {
    pub private: bool,
    /// The profile is public, but its "Game details" are not: no games, hours or achievements.
    pub games_private: bool,
    pub level: Option<u64>,
    pub xp: Option<SteamXp>,
    pub badge_count: Option<u64>,
    /// 'YYYY-MM'
    pub member_since: Option<String>,
    pub game_count: Option<u64>,
    pub total_minutes: Option<u64>,
    pub top_games: Vec<SteamGame>,
    pub now_playing: Option<SteamNowPlaying>,
    pub recent: Vec<SteamGame>,
    pub achievements: Option<SteamGameAchievements>,
}

fn read_xp(v: Option<&Value>) -> Option<SteamXp> {
    let o = obj(v)?;
    let into = count(o.get("into_level"), 1_000_000)?;
    let span = count(o.get("level_span"), 1_000_000)?;
    let next = count(o.get("to_next"), 1_000_000)?;
    (span > 0 && into <= span).then_some(SteamXp { into_level: into, level_span: span, to_next: next })
}

fn read_achievements(v: Option<&Value>) -> Option<SteamGameAchievements> {
    let o = obj(v)?;
    let id = app_id(o.get("app_id"))?;
    let game = clean_text(o.get("game"), 100)?;
    let unlocked = count(o.get("unlocked"), 100_000)?;
    let total = count(o.get("total"), 100_000)?;
    if total == 0 || unlocked > total { return None; }
    let icon_prefix = format!("steam:{id}:icon:");
    let recent = o.get("recent").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|a| {
            let r = a.as_object()?;
            Some(SteamAchievement {
                name: clean_text(r.get("name"), 120)?,
                description: clean_text(r.get("description"), 200),
                unlocked_on: day(r.get("unlocked_on")),
                icon: r.get("icon").and_then(Value::as_str).filter(|i| is_art_ref(i) && i.starts_with(&icon_prefix)).map(str::to_owned),
            })
        })
        .take(3).collect();
    Some(SteamGameAchievements { app_id: id, game, unlocked, total, recent })
}

/// Desktop `readSteamActivity`: the `activity` block of GET /users/:id/steam.
pub fn read_steam_activity(raw: &Value) -> Option<SteamActivity> {
    let o = raw.as_object()?;
    let private = o.get("private").and_then(Value::as_bool) == Some(true);
    let games_private = !private && o.get("games_private").and_then(Value::as_bool) == Some(true);
    let hidden = private || games_private;
    let np = obj(o.get("now_playing"));
    let np_name = np.and_then(|n| clean_text(n.get("name"), 100));
    let np_id = np.and_then(|n| app_id(n.get("app_id")));
    let recent = if hidden { Vec::new() } else {
        o.get("recent").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|g| {
                let r = g.as_object()?;
                let id = app_id(r.get("app_id"))?;
                Some(SteamGame {
                    app_id: id,
                    name: clean_text(r.get("name"), 100)?,
                    minutes_2w: count(r.get("minutes_2w"), 20_160).unwrap_or(0),
                    minutes_total: count(r.get("minutes_total"), 1_000_000_000).unwrap_or(0),
                    art: read_art(r.get("art"), Some(id)).unwrap_or_default(),
                })
            })
            .take(5).collect()
    };
    let top_games = if hidden { Vec::new() } else {
        o.get("top_games").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|g| {
                let r = g.as_object()?;
                let id = app_id(r.get("app_id"))?;
                Some(SteamGame {
                    app_id: id,
                    name: clean_text(r.get("name"), 100)?,
                    minutes_2w: 0,
                    minutes_total: count(r.get("minutes_total"), 1_000_000_000)?,
                    art: read_art(r.get("art"), Some(id)).unwrap_or_default(),
                })
            })
            .take(3).collect()
    };
    Some(SteamActivity {
        private,
        games_private,
        level: count(o.get("level"), 10_000),
        xp: if private { None } else { read_xp(o.get("xp")) },
        badge_count: if private { None } else { count(o.get("badge_count"), 100_000) },
        member_since: month(o.get("member_since")),
        game_count: if hidden { None } else { count(o.get("game_count"), 1_000_000) },
        total_minutes: if hidden { None } else { count(o.get("total_minutes"), 1_000_000_000) },
        top_games,
        now_playing: match (private, np_name) {
            (false, Some(name)) => Some(SteamNowPlaying { app_id: np_id, name, art: read_art(np.and_then(|n| n.get("art")), np_id) }),
            _ => None,
        },
        recent,
        achievements: if hidden { None } else { read_achievements(o.get("achievements")) },
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteamCard {
    /// A SteamID64 (`7656119` + 10 digits).
    pub steam_id: String,
    pub persona_name: Option<String>,
    /// The Steam avatar, decoded from the data URI the API proxied (never fetched from Steam).
    pub avatar: Option<Vec<u8>>,
    pub activity: Option<SteamActivity>,
    /// Your own card only: you hide your Steam stats (others get no activity at all).
    pub stats_hidden: bool,
}

pub fn is_steam_id(s: &str) -> bool {
    s.len() == 17 && s.starts_with("7656119") && digits(s)
}

/// Desktop `readSteamCard`: a card with a SteamID64; anything else is "no card".
pub fn read_steam_card(raw: &Value) -> Option<SteamCard> {
    let o = raw.as_object()?;
    let steam_id = o.get("steam_id").and_then(Value::as_str).filter(|s| is_steam_id(s))?.to_owned();
    Some(SteamCard {
        steam_id,
        persona_name: o.get("persona_name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(64).collect()),
        avatar: data_image(o.get("avatar")),
        activity: o.get("activity").and_then(read_steam_activity),
        stats_hidden: o.get("stats_hidden").and_then(Value::as_bool) == Some(true),
    })
}

/// Desktop `visibleSteamActivity`: no stats on your OWN profile while you hide them.
pub fn visible_activity(card: &SteamCard, is_self: bool) -> Option<&SteamActivity> {
    if is_self && card.stats_hidden { None } else { card.activity.as_ref() }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// 'YYYY-MM' → "Mar 2012".
pub fn format_month(ym: &str) -> String {
    let m = ym.get(5..7).and_then(|m| m.parse::<usize>().ok()).and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or("");
    format!("{m} {}", ym.get(0..4).unwrap_or("")).trim().to_owned()
}

/// 'YYYY-MM-DD' → "Oct 21".
pub fn format_day(d: &str) -> String {
    let m = d.get(5..7).and_then(|m| m.parse::<usize>().ok()).and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or("");
    let n = d.get(8..10).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    format!("{m} {n}")
}

/// Whole years since a 'YYYY-MM' month (0 in the first year); `now` = (year, month 1..=12).
pub fn years_since(member_since: &str, now: (i32, i32)) -> Option<u32> {
    let y: i32 = member_since.get(0..4)?.parse().ok()?;
    let m: i32 = member_since.get(5..7)?.parse().ok()?;
    let months = (now.0 - y) * 12 + (now.1 - m);
    (months >= 0).then(|| (months / 12) as u32)
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); }
        out.push(c);
    }
    out
}

/// "1,840 h" for all-time totals (whole hours; under an hour reads in minutes).
pub fn format_hours(minutes: u64) -> String {
    if minutes < 60 { format!("{minutes} min") } else { format!("{} h", thousands(((minutes as f64) / 60.0).round() as u64)) }
}

/// "12.5 h", "45 min", "1,204 h".
pub fn format_steam_playtime(minutes: u64) -> String {
    if minutes < 60 { return format!("{minutes} min"); }
    let h = minutes as f64 / 60.0;
    if h < 10.0 {
        let t = (h * 10.0).round() / 10.0;
        if t.fract() == 0.0 { format!("{} h", t as u64) } else { format!("{t:.1} h") }
    } else {
        format!("{} h", thousands(h.round() as u64))
    }
}

/// Steam's level ring colour bands (by tens; the hundreds repeat the cycle).
pub const STEAM_LEVEL_BANDS: [&str; 10] = ["#9B9B9B", "#C02942", "#D95B43", "#FECC23", "#467A3C", "#4E8DDA", "#7652C9", "#C252C9", "#542437", "#997C52"];
pub fn steam_level_color(level: u64) -> &'static str {
    STEAM_LEVEL_BANDS[((level / 10) % 10) as usize]
}

/// Desktop `steamPrivacyText`: what Steam is hiding, as one line; None when nothing is.
pub fn steam_privacy_text(a: &SteamActivity, is_self: bool) -> Option<&'static str> {
    if a.private {
        return Some(if is_self {
            "Your Steam profile is private, so only your level can show. In Steam, open your profile, Edit Profile > Privacy Settings, and set My profile to Public and Game details to Public."
        } else { "Their Steam profile is private." });
    }
    if a.games_private {
        return Some(if is_self {
            "Your Steam game details are private, so games, hours and achievements cannot show. In Steam: Edit Profile > Privacy Settings > Game details: Public."
        } else { "Their Steam game details are private." });
    }
    if is_self && a.total_minutes == Some(0) && a.game_count.unwrap_or(0) > 0 {
        return Some("Steam hides your playtime. In Steam: Edit Profile > Privacy Settings, untick \"Always keep my total playtime private\".");
    }
    None
}

/// One headline number of the Steam panel ("140" "games").
#[derive(Clone, Debug, PartialEq)]
pub struct SteamStat {
    pub key: &'static str,
    pub value: String,
    pub label: &'static str,
}

/// Desktop `SteamShowcase` stats row: games, hours played, badges, years on Steam.
pub fn steam_stats(a: &SteamActivity, now: (i32, i32)) -> Vec<SteamStat> {
    let mut out = Vec::new();
    if let Some(n) = a.game_count { out.push(SteamStat { key: "games", value: thousands(n), label: if n == 1 { "game" } else { "games" } }); }
    if let Some(m) = a.total_minutes.filter(|m| *m > 0) {
        let h = format_hours(m);
        out.push(SteamStat { key: "hours", value: h.strip_suffix(" h").unwrap_or(&h).to_owned(), label: if m < 60 { "played" } else { "hours played" } });
    }
    if let Some(n) = a.badge_count { out.push(SteamStat { key: "badges", value: thousands(n), label: if n == 1 { "badge" } else { "badges" } }); }
    if let Some(y) = a.member_since.as_deref().and_then(|m| years_since(m, now)) {
        out.push(SteamStat { key: "years", value: if y < 1 { "<1".into() } else { y.to_string() }, label: if y == 1 { "year on Steam" } else { "years on Steam" } });
    }
    out
}

/// Desktop `SteamHighlight` (the overview's one-row Steam summary): (title, subtitle, live).
/// None when there is nothing to say.
pub fn steam_highlight(a: &SteamActivity, now: (i32, i32)) -> Option<(String, String, bool)> {
    let years = a.member_since.as_deref().and_then(|m| years_since(m, now));
    let facts = [
        a.game_count.map(|n| format!("{} {}", thousands(n), if n == 1 { "game" } else { "games" })),
        a.total_minutes.filter(|m| *m > 0).map(format_hours),
        years.filter(|y| *y >= 1).map(|y| format!("{y} {}", if y == 1 { "yr" } else { "yrs" })),
    ].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let privacy = if a.private { Some("Steam profile is private") } else if a.games_private { Some("Game details are private on Steam") } else { None };
    if let Some(np) = &a.now_playing { return Some((np.name.clone(), facts, true)); }
    if let Some(top) = a.top_games.first() { return Some((top.name.clone(), if facts.is_empty() { "Most played".into() } else { facts }, false)); }
    if a.level.is_none() && facts.is_empty() && privacy.is_none() { return None; }
    Some((a.level.map(|l| format!("Level {l}")).unwrap_or_else(|| "Steam".into()), privacy.map(str::to_owned).unwrap_or(facts), false))
}

/// Desktop's empty line under a Steam panel with nothing played (and nothing hidden).
pub fn steam_nothing_text(a: &SteamActivity, is_self: bool) -> Option<&'static str> {
    let nothing = !a.private && !a.games_private && a.recent.is_empty() && a.top_games.is_empty() && a.now_playing.is_none();
    nothing.then_some(if is_self { "Nothing played on Steam in the last two weeks." } else { "Nothing played on Steam lately." })
}

/// The public Steam page — built from a validated SteamID64, never from the wire.
pub fn steam_profile_url(steam_id: &str) -> String {
    if is_steam_id(steam_id) { format!("https://steamcommunity.com/profiles/{steam_id}") } else { "https://steamcommunity.com/".into() }
}

/// A game's store page, from a validated app id.
pub fn steam_app_url(app_id: u32) -> String {
    format!("https://store.steampowered.com/app/{app_id}/")
}

// ── Spotify ─────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpotifyItem {
    /// playlist | album
    pub kind: String,
    pub id: String,
    pub title: String,
    pub cover: Option<String>,
    /// `https://open.spotify.com/<kind>/<id>`, built here.
    pub url: String,
}

pub const SPOTIFY_SHOWCASE_MAX: usize = 3;

fn spotify_id(s: &str) -> bool {
    s.len() == 22 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Desktop `readSpotifyItems`: at most three well-formed playlists / albums.
pub fn read_spotify_items(raw: Option<&Value>) -> Vec<SpotifyItem> {
    raw.and_then(Value::as_array).into_iter().flatten()
        .filter_map(|v| {
            let o = v.as_object()?;
            let kind = o.get("kind").and_then(Value::as_str).filter(|k| matches!(*k, "playlist" | "album"))?.to_owned();
            let id = o.get("id").and_then(Value::as_str).filter(|i| spotify_id(i))?.to_owned();
            let title = clean_text(o.get("title"), 120)?;
            let cover = o.get("cover").and_then(Value::as_str).filter(|c| is_art_ref(c) && c.starts_with("spotify:")).map(str::to_owned);
            Some(SpotifyItem { url: format!("https://open.spotify.com/{kind}/{id}"), kind, id, title, cover })
        })
        .take(SPOTIFY_SHOWCASE_MAX).collect()
}

// ── Most played / achievements ──────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayedGame {
    pub game: String,
    pub minutes: f64,
}

/// `{games: [{game, minutes}]}`: the top three with a positive time (desktop `useMostPlayed`).
pub fn read_most_played(raw: &Value) -> Vec<PlayedGame> {
    raw.get("games").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|g| {
            let minutes = g.get("minutes").and_then(Value::as_f64).filter(|m| m.is_finite() && *m > 0.0)?;
            Some(PlayedGame { game: clean_text(g.get("game"), 100)?, minutes: minutes.min(10_080.0 * 52.0) })
        })
        .take(3).collect()
}

/// Desktop `formatPlayTime`: "45 min", "2.5 h", "12 h".
pub fn format_play_time(minutes: f64) -> String {
    if minutes < 60.0 { return format!("{} min", minutes.round().max(1.0) as u64); }
    let h = minutes / 60.0;
    if h < 10.0 {
        let s = format!("{h:.1}");
        format!("{} h", s.strip_suffix(".0").unwrap_or(&s))
    } else {
        format!("{} h", h.round() as u64)
    }
}

/// `{unlocked: [{id, month} | "id"]}` → (id, 'YYYY-MM'?) pairs, de-duplicated, ids bounded.
pub fn read_unlocked(raw: &Value) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for v in raw.get("unlocked").and_then(Value::as_array).into_iter().flatten().take(500) {
        let (id, m) = match v {
            Value::String(s) => (Some(s.as_str()), None),
            Value::Object(o) => (o.get("id").or_else(|| o.get("achievement_id")).and_then(Value::as_str), month(o.get("month"))),
            _ => (None, None),
        };
        let Some(id) = id.map(str::trim).filter(|i| !i.is_empty() && i.len() <= 64 && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')) else { continue };
        if !out.iter().any(|(x, _)| x == id) { out.push((id.to_owned(), m)); }
    }
    out
}

// ── Level (desktop `utils/levelProgress.ts`) ────────────────────────────────────────────────

use crate::achievements::levels::{level_for_points, points_for_level, points_from, EGG_POINT, MAX_LEVEL};

/// Desktop `resolveLevelPoints`: the server's points when they agree with the level, else an
/// estimate from the unlocked ids + egg count when THAT agrees, else None (draw the level only).
pub fn resolve_level_points(level: u64, server_points: Option<u64>, unlocked_ids: Option<&[String]>, egg_count: u64) -> Option<u64> {
    if let Some(p) = server_points.filter(|p| level_for_points(*p) == level) { return Some(p); }
    let est = points_from(unlocked_ids?.iter().map(String::as_str), egg_count);
    (level_for_points(est) == level).then_some(est)
}

#[derive(Clone, Debug, PartialEq)]
pub struct LevelProgress {
    pub level: u64,
    pub points: Option<u64>,
    pub max: bool,
    pub next_points: Option<u64>,
    pub remaining: Option<u64>,
    /// 0..=1, matching the "12 of 16" text.
    pub fraction: f64,
    pub line: String,
}

/// Desktop `levelProgress`.
pub fn level_progress(level: u64, points: Option<u64>) -> LevelProgress {
    let level = level.min(MAX_LEVEL);
    let max = level >= MAX_LEVEL;
    let next = (!max).then(|| points_for_level(level + 1));
    match (points, next) {
        (None, _) => LevelProgress { level, points: None, max, next_points: next, remaining: None, fraction: level as f64 / MAX_LEVEL as f64,
            line: if max { "Max level".into() } else { format!("Level {level} of {MAX_LEVEL}") } },
        (Some(p), None) => LevelProgress { level, points: Some(p), max, next_points: None, remaining: None, fraction: 1.0, line: format!("Max level · {p} points") },
        (Some(p), Some(n)) => {
            let shown = p.min(n - 1);
            LevelProgress { level, points: Some(shown), max, next_points: Some(n), remaining: Some(n - shown), fraction: (shown as f64 / n as f64).clamp(0.0, 1.0),
                line: format!("{shown} of {n} points to level {}", level + 1) }
        }
    }
}

/// Desktop LevelProgress' footnote.
pub fn level_points_how() -> String {
    use crate::achievements::catalog::Tier;
    format!("Points per unlock: bronze {} · silver {} · gold {} · easter egg {EGG_POINT}", Tier::Bronze.points(), Tier::Silver.points(), Tier::Gold.points())
}

fn valid_user_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Engine {
    async fn get_or_404(&self, path: &str) -> Result<Option<Value>> {
        match self.api.request::<Value>(cl_net::reqwest::Method::GET, path, None::<&()>, true).await {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.status() == Some(404) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The verified Steam card (GET /users/:id/steam). None = no linked account (404) or a
    /// malformed answer.
    pub async fn steam_card(&self, user_id: &str) -> Result<Option<SteamCard>> {
        if !valid_user_id(user_id) { return Ok(None); }
        Ok(self.get_or_404(&format!("/users/{user_id}/steam")).await?.as_ref().and_then(read_steam_card))
    }

    /// Someone's Spotify showcase (GET /users/:id/integrations; 404 = nothing to show).
    pub async fn user_integrations(&self, user_id: &str) -> Result<Vec<SpotifyItem>> {
        if !valid_user_id(user_id) { return Ok(Vec::new()); }
        Ok(self.get_or_404(&format!("/users/{user_id}/integrations")).await?.map(|v| read_spotify_items(v.get("spotify"))).unwrap_or_default())
    }

    /// A third-party picture by art ref, through our API (never Steam's / Spotify's CDN).
    /// None = no such picture (404) or not an image.
    pub async fn integration_art(&self, art_ref: &str) -> Result<Option<Vec<u8>>> {
        if !is_art_ref(art_ref) { return Ok(None); }
        // An art ref is [a-z0-9:] only: safe in a query string as it is.
        Ok(self.get_or_404(&format!("/integrations/art?ref={art_ref}")).await?.and_then(|v| data_image(v.get("data"))))
    }

    /// The rolling-week top three (GET /users/:id/most-played: self + accepted friends; else empty).
    pub async fn most_played(&self, user_id: &str) -> Result<Vec<PlayedGame>> {
        if !valid_user_id(user_id) { return Ok(Vec::new()); }
        Ok(self.get_or_404(&format!("/users/{user_id}/most-played")).await?.map(|v| read_most_played(&v)).unwrap_or_default())
    }

    /// Achievements someone has unlocked (GET /users/:id/achievements).
    pub async fn user_achievements(&self, user_id: &str) -> Result<Vec<(String, Option<String>)>> {
        if !valid_user_id(user_id) { return Ok(Vec::new()); }
        Ok(self.get_or_404(&format!("/users/{user_id}/achievements")).await?.map(|v| read_unlocked(&v)).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CAP: &str = "steam:570:capsule";

    #[test]
    fn art_refs_follow_the_desktop_grammar() {
        assert!(is_art_ref(CAP));
        assert!(is_art_ref("steam:570:header"));
        assert!(is_art_ref(&format!("steam:570:icon:{}", "a".repeat(40))));
        assert!(is_art_ref(&format!("spotify:i:{}", "0f".repeat(20))));
        assert!(is_art_ref(&format!("spotify:m:{}", "1".repeat(160))));
        for bad in ["steam:0570:capsule", "steam:570:logo", "steam::capsule", "steam:12345678901:capsule",
            &format!("steam:570:icon:{}", "A".repeat(40)), "spotify:x:00", &format!("spotify:m:{}", "1".repeat(40)),
            "https://cdn.steam/x.png", "", "steam:570:capsule?x=1"] {
            assert!(!is_art_ref(bad), "{bad}");
        }
    }

    #[test]
    fn only_png_jpeg_gif_data_uris_are_images() {
        assert_eq!(data_image(Some(&json!("data:image/png;base64,AAEC"))), Some(vec![0, 1, 2]));
        assert!(data_image(Some(&json!("data:image/svg+xml;base64,AAEC"))).is_none());
        assert!(data_image(Some(&json!("https://x/y.png"))).is_none());
        assert!(data_image(Some(&json!("data:image/png;base64,AA EC"))).is_none());
        assert!(data_image(Some(&json!("data:image/png;base64,"))).is_none());
        assert!(data_image(Some(&json!(5))).is_none());
    }

    #[test]
    fn text_strips_controls_and_format_characters() {
        assert_eq!(clean_text(Some(&json!("  Dota\u{200B} 2\u{0007}  ")), 100).as_deref(), Some("Dota 2"));
        assert_eq!(clean_text(Some(&json!("\u{202E}\u{FEFF}")), 100), None);
        assert_eq!(clean_text(Some(&json!("abcdef")), 3).as_deref(), Some("abc"));
        assert_eq!(clean_text(Some(&json!(3)), 3), None);
    }

    fn full_activity() -> Value {
        json!({
            "level": 42, "xp": {"into_level": 50, "level_span": 100, "to_next": 50}, "badge_count": 12,
            "member_since": "2012-03", "game_count": 140, "total_minutes": 110_400,
            "top_games": [
                {"app_id": 570, "name": "Dota 2", "minutes_total": 60_000, "art": {"capsule": CAP, "header": "steam:440:header"}},
                {"app_id": 440, "name": "TF2"},
            ],
            "now_playing": {"app_id": 570, "name": "Dota 2", "art": {"capsule": CAP}},
            "recent": [{"app_id": 570, "name": "Dota 2", "minutes_2w": 600, "minutes_total": 60_000}, {"app_id": -1, "name": "x"}],
            "achievements": {"app_id": 570, "game": "Dota 2", "unlocked": 3, "total": 10,
                "recent": [{"name": "First Blood", "unlocked_on": "2026-10-21", "icon": format!("steam:570:icon:{}", "b".repeat(40))},
                           {"name": "Wrong icon", "unlocked_on": "2026-13-01", "icon": format!("steam:440:icon:{}", "b".repeat(40))}]},
        })
    }

    #[test]
    fn steam_activity_is_validated_field_by_field() {
        let a = read_steam_activity(&full_activity()).unwrap();
        assert_eq!(a.level, Some(42));
        assert_eq!(a.xp, Some(SteamXp { into_level: 50, level_span: 100, to_next: 50 }));
        assert_eq!(a.member_since.as_deref(), Some("2012-03"));
        // A top game without a total is dropped; another game's art ref is not this game's.
        assert_eq!(a.top_games.len(), 1);
        assert_eq!(a.top_games[0].art.capsule.as_deref(), Some(CAP));
        assert_eq!(a.top_games[0].art.header, None);
        assert_eq!(a.recent.len(), 1);
        assert_eq!(a.recent[0].minutes_2w, 600);
        assert_eq!(a.now_playing.as_ref().map(|n| n.name.as_str()), Some("Dota 2"));
        let ach = a.achievements.unwrap();
        assert_eq!((ach.unlocked, ach.total), (3, 10));
        assert!(ach.recent[0].icon.is_some());
        assert_eq!(ach.recent[1].icon, None);
        assert_eq!(ach.recent[1].unlocked_on, None);
    }

    #[test]
    fn a_private_steam_profile_shows_only_its_level() {
        let mut v = full_activity();
        v["private"] = json!(true);
        let a = read_steam_activity(&v).unwrap();
        assert_eq!(a.level, Some(42));
        assert!(a.xp.is_none() && a.badge_count.is_none() && a.game_count.is_none() && a.total_minutes.is_none());
        assert!(a.top_games.is_empty() && a.recent.is_empty() && a.now_playing.is_none() && a.achievements.is_none());
        assert_eq!(steam_privacy_text(&a, false), Some("Their Steam profile is private."));
        let mut g = full_activity();
        g["games_private"] = json!(true);
        let a = read_steam_activity(&g).unwrap();
        assert!(a.games_private && a.xp.is_some() && a.game_count.is_none() && a.now_playing.is_some());
        assert!(steam_privacy_text(&a, true).unwrap().starts_with("Your Steam game details are private"));
    }

    #[test]
    fn steam_card_needs_a_steam_id64() {
        let c = read_steam_card(&json!({"steam_id": "76561197960287930", "persona_name": "  Gabe ", "avatar": "data:image/jpeg;base64,AAEC", "activity": full_activity()})).unwrap();
        assert_eq!(c.persona_name.as_deref(), Some("Gabe"));
        assert_eq!(c.avatar, Some(vec![0, 1, 2]));
        assert!(visible_activity(&c, true).is_some());
        let hidden = SteamCard { stats_hidden: true, ..c.clone() };
        assert!(visible_activity(&hidden, true).is_none());
        assert!(visible_activity(&hidden, false).is_some());
        assert!(read_steam_card(&json!({"steam_id": "12345"})).is_none());
        assert!(read_steam_card(&json!({"steam_id": "7656119796028793x"})).is_none());
        assert_eq!(steam_profile_url("javascript:alert(1)"), "https://steamcommunity.com/");
    }

    #[test]
    fn spotify_items_are_capped_and_urls_are_built_here() {
        let id = "37i9dQZF1DXcBWIGoYBM5M";
        let items = read_spotify_items(Some(&json!([
            {"kind": "playlist", "id": id, "title": "Hits", "cover": format!("spotify:i:{}", "a".repeat(40)), "url": "https://evil"},
            {"kind": "track", "id": id, "title": "nope"},
            {"kind": "album", "id": "short", "title": "nope"},
            {"kind": "album", "id": id, "title": "A", "cover": CAP},
            {"kind": "album", "id": id, "title": "B"},
            {"kind": "album", "id": id, "title": "C"},
        ])));
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].url, format!("https://open.spotify.com/playlist/{id}"));
        assert!(items[0].cover.is_some());
        assert_eq!(items[1].cover, None);
        assert!(read_spotify_items(Some(&json!({"x": 1}))).is_empty());
    }

    #[test]
    fn most_played_and_unlocked_lists_are_well_formed() {
        let g = read_most_played(&json!({"games": [{"game": "A", "minutes": 90.5}, {"game": "B", "minutes": 0}, {"game": 3, "minutes": 5}, {"game": "C", "minutes": 4}, {"game": "D", "minutes": 3}, {"game": "E", "minutes": 2}]}));
        assert_eq!(g.iter().map(|x| x.game.as_str()).collect::<Vec<_>>(), vec!["A", "C", "D"]);
        let u = read_unlocked(&json!({"unlocked": [{"id": "msgs-10", "month": "2026-10"}, "voice-10m", {"achievement_id": "fleet", "month": "bad"}, "msgs-10", "<script>", 5]}));
        assert_eq!(u, vec![("msgs-10".into(), Some("2026-10".into())), ("voice-10m".into(), None), ("fleet".into(), None)]);
    }

    #[test]
    fn display_formats_match_desktop() {
        assert_eq!(format_month("2012-03"), "Mar 2012");
        assert_eq!(format_day("2026-10-21"), "Oct 21");
        assert_eq!(years_since("2012-03", (2026, 2)), Some(13));
        assert_eq!(years_since("2012-03", (2026, 3)), Some(14));
        assert_eq!(years_since("2030-01", (2026, 3)), None);
        assert_eq!(format_hours(45), "45 min");
        assert_eq!(format_hours(110_400), "1,840 h");
        assert_eq!(format_steam_playtime(750), "13 h");
        assert_eq!(format_steam_playtime(150), "2.5 h");
        assert_eq!(format_steam_playtime(120), "2 h");
        assert_eq!(format_steam_playtime(72_240), "1,204 h");
        assert_eq!(format_play_time(0.2), "1 min");
        assert_eq!(format_play_time(150.0), "2.5 h");
        assert_eq!(format_play_time(120.0), "2 h");
        assert_eq!(format_play_time(720.0), "12 h");
        assert_eq!(steam_level_color(42), "#467A3C");
        assert_eq!(steam_level_color(105), "#9B9B9B");
    }

    #[test]
    fn level_progress_reads_like_desktop() {
        let m = level_progress(3, Some(12));
        assert_eq!((m.line.as_str(), m.remaining, m.next_points), ("12 of 16 points to level 4", Some(4), Some(16)));
        assert_eq!(level_progress(3, Some(40)).points, Some(15));
        assert_eq!(level_progress(3, None).line, "Level 3 of 10");
        assert_eq!(level_progress(10, Some(120)).line, "Max level · 120 points");
        assert_eq!(level_progress(12, None).line, "Max level");
        assert_eq!(level_progress(0, Some(1)).line, "1 of 3 points to level 1");
        assert_eq!(resolve_level_points(2, Some(5), None, 0), Some(5));
        assert_eq!(resolve_level_points(2, Some(50), None, 0), None);
        let ids = vec!["msgs-10".to_string(), "voice-500h".to_string()];
        assert_eq!(resolve_level_points(2, None, Some(&ids), 0), Some(4));
        assert_eq!(resolve_level_points(5, None, Some(&ids), 0), None);
        assert_eq!(level_points_how(), "Points per unlock: bronze 1 · silver 3 · gold 6 · easter egg 1");
    }

    #[test]
    fn steam_stats_and_highlight_read_like_desktop() {
        let a = read_steam_activity(&full_activity()).unwrap();
        let s = steam_stats(&a, (2026, 11));
        assert_eq!(s.iter().map(|x| (x.key, x.value.as_str(), x.label)).collect::<Vec<_>>(),
            vec![("games", "140", "games"), ("hours", "1,840", "hours played"), ("badges", "12", "badges"), ("years", "14", "years on Steam")]);
        assert_eq!(steam_highlight(&a, (2026, 11)), Some(("Dota 2".into(), "140 games · 1,840 h · 14 yrs".into(), true)));
        let mut p = full_activity();
        p["private"] = json!(true);
        let a = read_steam_activity(&p).unwrap();
        assert_eq!(steam_highlight(&a, (2026, 11)), Some(("Level 42".into(), "Steam profile is private".into(), false)));
        assert_eq!(steam_nothing_text(&a, false), None);
        let empty = read_steam_activity(&json!({})).unwrap();
        assert_eq!(steam_highlight(&empty, (2026, 11)), None);
        assert_eq!(steam_nothing_text(&empty, true), Some("Nothing played on Steam in the last two weeks."));
        assert!(steam_stats(&empty, (2026, 11)).is_empty());
    }

    /// Audit I-03: `month()` / `day()` sliced a peer's string by byte offset and panicked on multi-byte input of the right byte length.
    #[test]
    fn date_readers_refuse_multibyte_input_instead_of_panicking() {
        for s in ["202\u{20ac}-", "20\u{20ac}\u{20ac}-1", "2024-0\u{20ac}", "2024-\u{20ac}\u{20ac}"] {
            assert_eq!(month(Some(&Value::String(s.into()))), None, "{s:?}");
        }
        for s in ["2024-01-\u{20ac}1", "2024-01\u{20ac}0", "20\u{20ac}4-01-01", "2024-01-0\u{20ac}", "\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}"] {
            assert_eq!(day(Some(&Value::String(s.into()))), None, "{s:?}");
        }
        assert_eq!(month(Some(&Value::String("2024-03".into()))).as_deref(), Some("2024-03"));
        assert_eq!(day(Some(&Value::String("2024-03-31".into()))).as_deref(), Some("2024-03-31"));
    }
}
