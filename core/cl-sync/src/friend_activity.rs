//! Friends' activity: what they are doing NOW and what this device saw them do RECENTLY.
//!
//! Ports, rule for rule:
//! - desktop `utils/integrations/listening.ts` — the "Listening to / Watching" record (`readListening`,
//!   `listeningDetail`, `SOURCE_LABEL`), now held HERE (one store for Android and iOS), fed by the
//!   `GET /friends/listening` seed (every socket open) and the `friend:listening` / `friend:watching`
//!   events, each entry dropping itself at `ends_at` (server clock corrected by the measured skew);
//! - `utils/integrations/activityLinks.ts` — the link a viewer builds from the text it already has;
//! - `utils/gameCatalog.ts` + `utils/gameRow.ts` — what a friend's game NAME may claim (Steam art
//!   ref, "on Steam", link);
//! - `utils/friendActivity.ts` + `utils/friendActivityStore.ts` + `hooks/useFriendActivity.ts` — the
//!   Friends activity panel: "Active now" (calls you can see, games, music / video) and the
//!   "Recent" timeline.
//!
//! Privacy (desktop's header, kept): the Recent timeline is OBSERVED on this device while the app
//! runs, held in memory only (never written to disk, never in a backup), bounded (50 entries, 24 h,
//! one per friend per kind), only for people who are accepted friends right now (anyone removed or
//! blocked is purged), nothing is ever derived for someone whose presence is offline (so "appear
//! offline" can never produce "came online"), and there is no "went offline" entry. There is no
//! server feed: a server that kept "who did what, when" would hold exactly the metadata this app
//! promises not to keep.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;

use crate::engine::{Engine, EngineEvent};

// ── Listening / watching (utils/integrations/listening.ts) ──────────────────────────────────────

pub const LISTEN_SOURCES: [&str; 9] = ["spotify", "apple_music", "youtube_music", "tidal", "deezer", "amazon_music", "soundcloud", "browser", "other"];
pub const WATCH_SOURCES: [&str; 11] = ["youtube", "netflix", "prime_video", "disney_plus", "hulu", "crunchyroll", "twitch", "plex", "jellyfin", "browser", "other"];

/// Desktop `SOURCE_LABEL` (`browser` / `other` have none).
pub fn source_label(source: &str) -> Option<&'static str> {
    Some(match source {
        "spotify" => "Spotify",
        "apple_music" => "Apple Music",
        "youtube_music" => "YouTube Music",
        "tidal" => "TIDAL",
        "deezer" => "Deezer",
        "amazon_music" => "Amazon Music",
        "soundcloud" => "SoundCloud",
        "youtube" => "YouTube",
        "netflix" => "Netflix",
        "prime_video" => "Prime Video",
        "disney_plus" => "Disney+",
        "hulu" => "Hulu",
        "crunchyroll" => "Crunchyroll",
        "twitch" => "Twitch",
        "plex" => "Plex",
        "jellyfin" => "Jellyfin",
        _ => return None,
    })
}

fn is_source_of(kind: &str, s: &str) -> bool {
    if kind == "watching" { WATCH_SOURCES.contains(&s) } else { LISTEN_SOURCES.contains(&s) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Listening {
    /// `listening` | `watching`.
    pub kind: String,
    pub source: String,
    /// The song, or the video's title.
    pub track: String,
    /// The artist, or (watching) the channel / app name.
    pub artist: String,
    pub album: Option<String>,
    /// Epoch ms, LOCAL clock (corrected on receipt).
    pub started_at: i64,
    pub duration_ms: Option<i64>,
    pub ends_at: i64,
    /// Friends only: the cover the SERVER picked (`GET /friends/:id/listening/art?ref=`).
    pub art_ref: Option<String>,
    /// The item's own id (`spotify:track:…` / `youtube:…`), validated against kind + source.
    pub media_id: Option<String>,
    /// The sharer's own END-TO-END ENCRYPTED Spotify cover id (desktop friendCover.ts).
    pub cover_id: Option<String>,
}

fn clean(v: Option<&Value>, max: usize) -> Option<String> {
    let s: String = v?.as_str()?.chars().filter(|c| !c.is_control() && !is_format(*c)).collect();
    let t: String = s.trim().chars().take(max).collect();
    let t = t.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

/// Unicode `Cf` (format) characters a sender could use to reorder text: the common ones.
fn is_format(c: char) -> bool {
    matches!(c as u32, 0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB)
}

fn is_media_id(id: &str) -> bool {
    if id.len() > 40 { return false; }
    if let Some(t) = id.strip_prefix("spotify:track:") { return t.len() == 22 && t.bytes().all(|b| b.is_ascii_alphanumeric()); }
    if let Some(v) = id.strip_prefix("youtube:") { return v.len() == 11 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'); }
    false
}

/// Desktop `mediaIdFits`: a Spotify track only on Spotify music; a YouTube video on YouTube
/// (watching), YouTube Music (listening) or a browser tab.
pub fn media_id_fits(kind: &str, source: &str, id: &str) -> bool {
    if !is_media_id(id) { return false; }
    if id.starts_with("spotify:track:") { return kind == "listening" && source == "spotify"; }
    if kind == "watching" { source == "youtube" || source == "browser" } else { source == "youtube_music" || source == "browser" }
}

/// Desktop `LISTEN_ART_REF_RE`: a Spotify album-cover id or a MusicBrainz release group.
pub fn is_listen_art_ref(r: &str) -> bool {
    if r.len() > 60 { return false; }
    if let Some(t) = r.strip_prefix("spotify:i:ab67616d0000") {
        // Byte-wise: `t` is a peer string, so slicing at a byte offset can land inside a multi-byte character (I-02).
        let b = t.as_bytes();
        let (Some(size), Some(hex)) = (b.get(..4), b.get(4..)) else { return false };
        return matches!(size, b"b273" | b"1e02" | b"4851") && hex.len() == 24 && hex.iter().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b));
    }
    if let Some(u) = r.strip_prefix("mb:rg:") { return is_uuid_lower(u); }
    false
}

fn is_uuid_lower(u: &str) -> bool {
    let parts: Vec<&str> = u.split('-').collect();
    parts.len() == 5 && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

pub fn is_uuid(u: &str) -> bool { is_uuid_lower(&u.to_ascii_lowercase()) }

fn is_cover_id(s: &str) -> bool { s.len() == 22 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') }

/// Desktop `readListening`: a wire record (server clock) → [`Listening`] (local clock), or None.
/// `kind` is what the CHANNEL says; a record whose own kind disagrees is dropped.
pub fn read_listening(raw: &Value, skew_ms: i64, kind: &str) -> Option<Listening> {
    let o = raw.as_object()?;
    let track = clean(o.get("track"), 120)?;
    let artist = clean(o.get("artist"), 200)?;
    let num = |k: &str| o.get(k).and_then(Value::as_f64).filter(|f| f.is_finite()).map(|f| f as i64);
    let started = num("started_at")?;
    let ends = num("ends_at")?;
    let own = match o.get("kind") { None | Some(Value::Null) => "listening", Some(v) => v.as_str()? };
    if own != kind { return None; }
    let source = o.get("source").and_then(Value::as_str).filter(|s| is_source_of(kind, s))?.to_owned();
    let dur = o.get("duration_ms").and_then(Value::as_i64).filter(|d| *d > 0 && *d < 24 * 3_600_000);
    let str_of = |k: &str| o.get(k).and_then(Value::as_str);
    Some(Listening {
        album: if kind == "watching" { None } else { clean(o.get("album"), 120) },
        started_at: started + skew_ms,
        duration_ms: dur,
        ends_at: ends + skew_ms,
        art_ref: str_of("art_ref").filter(|r| kind == "listening" && is_listen_art_ref(r)).map(str::to_owned),
        media_id: str_of("media_id").filter(|m| media_id_fits(kind, &source, m)).map(str::to_owned),
        cover_id: str_of("cover_id").filter(|c| kind == "listening" && source == "spotify" && is_cover_id(c)).map(str::to_owned),
        kind: kind.to_owned(),
        source,
        track,
        artist,
    })
}

impl Listening {
    /// Desktop `listeningDetail`: "Massive Attack — Mezzanine" / "Kurzgesagt · YouTube".
    pub fn detail(&self) -> String {
        if self.kind == "watching" {
            match source_label(&self.source) {
                Some(app) if app != self.artist => format!("{} · {app}", self.artist),
                _ => self.artist.clone(),
            }
        } else {
            match &self.album { Some(a) if *a != self.artist => format!("{} — {a}", self.artist), _ => self.artist.clone() }
        }
    }

    /// The profile row's detail (desktop useIntegrationActivity): "by Artist on Spotify" / the watching detail.
    pub fn profile_detail(&self) -> String {
        if self.kind == "watching" { return self.detail(); }
        match source_label(&self.source) { Some(app) => format!("by {} on {app}", self.artist), None => format!("by {}", self.artist) }
    }

    pub fn label(&self) -> &'static str { if self.kind == "watching" { "Watching" } else { "Listening to" } }
}

// ── Activity links (utils/integrations/activityLinks.ts) ────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct ActivityLink {
    pub url: String,
    /// "Open Midnight City on Spotify" / "Search YouTube for …".
    pub label: String,
    pub exact: bool,
}

pub const SEARCH_MAX: usize = 200;

fn enc(q: &str) -> String {
    let mut out = String::new();
    for b in q.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}
fn enc_path(q: &str) -> String { enc(&q.replace('/', " ")) }

fn search_for(source: &str) -> Option<(&'static str, fn(&str) -> String)> {
    Some(match source {
        "spotify" => ("Spotify", |q| format!("https://open.spotify.com/search/{}", enc_path(q))),
        "apple_music" => ("Apple Music", |q| format!("https://music.apple.com/search?term={}", enc(q))),
        "youtube_music" => ("YouTube Music", |q| format!("https://music.youtube.com/search?q={}", enc(q))),
        "deezer" => ("Deezer", |q| format!("https://www.deezer.com/search/{}", enc_path(q))),
        "soundcloud" => ("SoundCloud", |q| format!("https://soundcloud.com/search?q={}", enc(q))),
        "youtube" => ("YouTube", |q| format!("https://www.youtube.com/results?search_query={}", enc(q))),
        "twitch" => ("Twitch", |q| format!("https://www.twitch.tv/search?term={}", enc(q))),
        _ => return None,
    })
}

/// Desktop `searchText`: the title, plus the artist unless that is just the app's own name.
pub fn search_text(track: &str, artist: &str, source: &str) -> String {
    let by = if !artist.is_empty() && Some(artist) != source_label(source) { artist } else { "" };
    let q = format!("{track} {by}").split_whitespace().collect::<Vec<_>>().join(" ");
    if q.chars().count() > SEARCH_MAX { q.chars().take(SEARCH_MAX).collect::<String>().trim().to_owned() } else { q }
}

/// Desktop `activityLink`: the exact item when the sharer's player gave its id, else a search on
/// that platform (only where search works signed out), else None.
pub fn activity_link(l: &Listening) -> Option<ActivityLink> {
    if let Some(id) = l.media_id.as_deref().filter(|m| is_media_id(m)) {
        if let Some(t) = id.strip_prefix("spotify:track:") {
            if l.source == "spotify" && l.kind == "listening" {
                return Some(ActivityLink { url: format!("https://open.spotify.com/track/{t}"), label: format!("Open {} on Spotify", l.track), exact: true });
            }
        }
        if let Some(v) = id.strip_prefix("youtube:") {
            if l.source == "youtube_music" && l.kind == "listening" {
                return Some(ActivityLink { url: format!("https://music.youtube.com/watch?v={v}"), label: format!("Open {} on YouTube Music", l.track), exact: true });
            }
            if l.source == "youtube" || l.source == "browser" {
                return Some(ActivityLink { url: format!("https://www.youtube.com/watch?v={v}"), label: format!("Open {} on YouTube", l.track), exact: true });
            }
        }
    }
    let (name, url) = search_for(&l.source)?;
    let q = search_text(&l.track, &l.artist, &l.source);
    if q.is_empty() { return None; }
    Some(ActivityLink { url: url(&q), label: format!("Search {name} for {}", l.track), exact: false })
}

// ── Game catalogue (utils/gameCatalog.ts + utils/gameRow.ts) ────────────────────────────────────

pub struct KnownGame {
    pub name: &'static str,
    pub names: &'static [&'static str],
    pub steam_app_id: Option<u32>,
    /// The single store a title is sold through (Valve's games, Riot's, …).
    pub only: Option<&'static str>,
    pub site: Option<&'static str>,
    /// `block` = the plain cube drawing (Minecraft).
    pub glyph: Option<&'static str>,
}

const fn g(name: &'static str, steam_app_id: Option<u32>, only: Option<&'static str>, names: &'static [&'static str], site: Option<&'static str>, glyph: Option<&'static str>) -> KnownGame {
    KnownGame { name, names, steam_app_id, only, site, glyph }
}

pub const KNOWN_GAMES: &[KnownGame] = &[
    g("Counter-Strike 2", Some(730), Some("steam"), &[], None, None),
    g("Dota 2", Some(570), Some("steam"), &[], None, None),
    g("Team Fortress 2", Some(440), Some("steam"), &[], None, None),
    g("Left 4 Dead 2", Some(550), Some("steam"), &[], None, None),
    g("Deadlock", Some(1422450), Some("steam"), &[], None, None),
    g("Garry's Mod", Some(4000), Some("steam"), &[], None, None),
    g("BeamNG.drive", Some(284160), None, &[], None, None),
    g("Euro Truck Simulator 2", Some(227300), None, &[], None, None),
    g("Apex Legends", Some(1172470), None, &[], None, None),
    g("PUBG: Battlegrounds", Some(578080), None, &[], None, None),
    g("Rust", Some(252490), None, &[], None, None),
    g("Grand Theft Auto V", Some(271590), None, &["Grand Theft Auto V Legacy", "Grand Theft Auto V Enhanced"], None, None),
    g("Red Dead Redemption 2", Some(1174180), None, &[], None, None),
    g("Elden Ring", Some(1245620), None, &[], None, None),
    g("Baldur's Gate 3", Some(1086940), None, &[], None, None),
    g("Cyberpunk 2077", Some(1091500), None, &[], None, None),
    g("The Witcher 3: Wild Hunt", Some(292030), None, &["The Witcher 3: Wild Hunt - Remastered"], None, None),
    g("Terraria", Some(105600), None, &[], None, None),
    g("Stardew Valley", Some(413150), None, &[], None, None),
    g("Helldivers 2", Some(553850), None, &[], None, None),
    g("Palworld", Some(1623730), None, &[], None, None),
    g("Lethal Company", Some(1966720), None, &[], None, None),
    g("Warframe", Some(230410), None, &[], None, None),
    g("Destiny 2", Some(1085660), None, &[], None, None),
    g("Marvel Rivals", Some(2767030), None, &[], None, None),
    g("Valheim", Some(892970), None, &[], None, None),
    g("Hades", Some(1145360), None, &[], None, None),
    g("Hollow Knight", Some(367520), None, &[], None, None),
    g("Among Us", Some(945360), None, &[], None, None),
    g("Fall Guys", Some(1097150), None, &[], None, None),
    g("Phasmophobia", Some(739630), None, &[], None, None),
    g("Schedule I", Some(3164500), None, &[], None, None),
    g("Black Myth: Wukong", Some(2358720), None, &[], None, None),
    g("Monster Hunter Wilds", Some(2246340), None, &[], None, None),
    g("Hogwarts Legacy", Some(990080), None, &[], None, None),
    g("Sea of Thieves", Some(1172620), None, &[], None, None),
    g("Call of Duty", Some(1938090), None, &["Call of Duty: Warzone"], None, None),
    g("Overwatch 2", Some(2357570), None, &["Overwatch"], None, None),
    g("Dead by Daylight", Some(381210), None, &[], None, None),
    g("Rainbow Six Siege", Some(359550), None, &["Tom Clancy's Rainbow Six Siege"], None, None),
    g("Satisfactory", Some(526870), None, &[], None, None),
    g("RimWorld", Some(294100), None, &[], None, None),
    g("Factorio", Some(427520), None, &[], None, None),
    g("Project Zomboid", Some(108600), None, &[], None, None),
    g("Deep Rock Galactic", Some(548430), None, &[], None, None),
    g("THE FINALS", Some(2073850), None, &[], None, None),
    g("Minecraft", None, None, &[], Some("https://www.minecraft.net/"), Some("block")),
    g("VALORANT", None, Some("riot"), &[], Some("https://playvalorant.com/"), None),
    g("League of Legends", None, Some("riot"), &[], Some("https://www.leagueoflegends.com/"), None),
    g("Fortnite", None, Some("epic"), &[], Some("https://www.fortnite.com/"), None),
    g("Rocket League", None, None, &[], Some("https://www.rocketleague.com/"), None),
    g("World of Warcraft", None, Some("battlenet"), &[], Some("https://worldofwarcraft.blizzard.com/"), None),
    g("Hearthstone", None, Some("battlenet"), &[], Some("https://hearthstone.blizzard.com/"), None),
];

pub fn store_label(id: &str) -> Option<&'static str> {
    Some(match id {
        "steam" => "Steam", "epic" => "Epic Games", "riot" => "Riot Games", "battlenet" => "Battle.net",
        "xbox" => "Xbox", "ea" => "EA app", "ubisoft" => "Ubisoft Connect", "gog" => "GOG",
        _ => return None,
    })
}

/// Desktop `normGameName`: lowercase, drop ™/®/©, accents off, apostrophes gone, other punctuation → one space.
pub fn norm_game_name(raw: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let no_marks: String = raw.chars().filter(|c| !matches!(c, '\u{2122}' | '\u{00ae}' | '\u{00a9}')).collect();
    let folded: String = no_marks.nfkd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase();
    let mut out = String::new();
    let mut gap = false;
    for c in folded.chars().filter(|c| *c != '\'' && *c != '\u{2019}') {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() { out.push(' '); }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

pub fn lookup_known_game(name: &str) -> Option<&'static KnownGame> {
    if name.is_empty() || name.chars().count() > 200 { return None; }
    let key = norm_game_name(name);
    KNOWN_GAMES.iter().find(|k| std::iter::once(k.name).chain(k.names.iter().copied()).any(|n| norm_game_name(n) == key))
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct GameRow {
    /// Art-proxy refs for the Steam store picture, best first (`GET /integrations/art?ref=`).
    pub art_refs: Vec<String>,
    /// "on Steam" — only when the catalogue says the title is sold through one store.
    pub detail: Option<String>,
    pub url: Option<String>,
    pub link_label: Option<String>,
    pub glyph: Option<String>,
}

/// Desktop `buildGameRow` for a FRIEND's game (a phone never detects its own): the catalogue's
/// Steam picture, "on <store>" only for single-store titles, the Steam link (never for a title
/// known to be sold elsewhere), else the publisher's website.
pub fn game_row(name: &str) -> GameRow {
    let Some(k) = lookup_known_game(name) else { return GameRow::default() };
    let link_app = if k.only.is_some_and(|s| s != "steam") { None } else { k.steam_app_id };
    let (url, link_label) = match (link_app, k.site) {
        (Some(id), _) => (Some(format!("https://store.steampowered.com/app/{id}/")), Some(format!("Open {name} on Steam"))),
        (None, Some(site)) => (Some(site.to_owned()), Some(format!("Open {name}\u{2019}s website"))),
        _ => (None, None),
    };
    GameRow {
        art_refs: k.steam_app_id.map(|id| vec![format!("steam:{id}:portrait"), format!("steam:{id}:header"), format!("steam:{id}:capsule")]).unwrap_or_default(),
        detail: k.only.and_then(store_label).map(|s| format!("on {s}")),
        url,
        link_label,
        glyph: k.glyph.map(str::to_owned),
    }
}

// ── Spotify showcase links (utils/integrations/api.ts `parseSpotifyLink`) ─────────────────────

/// A pasted link → (`playlist` | `album`, id), or None. Instant feedback only; the server decides.
pub fn parse_spotify_link(raw: &str) -> Option<(String, String)> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 300 { return None; }
    let id_ok = |i: &str| i.len() == 22 && i.bytes().all(|b| b.is_ascii_alphanumeric());
    if let Some(rest) = s.strip_prefix("spotify:") {
        let (k, id) = rest.split_once(':')?;
        return (matches!(k, "playlist" | "album") && id_ok(id)).then(|| (k.to_owned(), id.to_owned()));
    }
    let lower = s.to_ascii_lowercase();
    let body = if lower.starts_with("https://") { &s[8..] } else if lower.starts_with("http://") { &s[7..] } else if s.contains("://") { return None } else { s };
    let end = body.find(['/', '?', '#']).unwrap_or(body.len());
    let (host, rest) = body.split_at(end);
    if host.contains(['@', ':']) || !host.eq_ignore_ascii_case("open.spotify.com") { return None; }
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let mut segs: Vec<&str> = path.split('/').skip(1).collect();
    if segs.last() == Some(&"") { segs.pop(); }
    if let Some(first) = segs.first() {
        let f = first.to_ascii_lowercase();
        let intl = f.strip_prefix("intl-").is_some_and(|l| { let p: Vec<&str> = l.split('-').collect(); (p.len() == 1 || p.len() == 2) && p.iter().all(|x| x.len() == 2 && x.bytes().all(|b| b.is_ascii_lowercase())) });
        if intl { segs.remove(0); }
    }
    match segs.as_slice() {
        [k, id] if matches!(k.to_ascii_lowercase().as_str(), "playlist" | "album") && id_ok(id) => Some((k.to_ascii_lowercase(), (*id).to_owned())),
        _ => None,
    }
}

// ── The Recent timeline (utils/friendActivity.ts) ──────────────────────────────────────────────

pub const FEED_MAX: usize = 50;
pub const FEED_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// After a (re)connect the presence / listening seeds land in a burst: a baseline, not news.
pub const SETTLE_MS: i64 = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind { Online, Playing, Listening, Watching, Status, Avatar, Renamed, HighFive, NewFriend }

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Online => "online", Kind::Playing => "playing", Kind::Listening => "listening", Kind::Watching => "watching",
            Kind::Status => "status", Kind::Avatar => "avatar", Kind::Renamed => "renamed", Kind::HighFive => "high_five", Kind::NewFriend => "new_friend",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub user_id: String,
    pub kind: Kind,
    /// Epoch ms, local clock.
    pub at: i64,
    /// Game / track / video title / status text / new name.
    pub title: Option<String>,
    pub detail: Option<String>,
    /// Custom status emoji (unicode or `cl:` reference).
    pub emoji: Option<String>,
    /// High fives: how many in a row (merged).
    pub count: u32,
}

impl Entry {
    pub fn new(user_id: &str, kind: Kind, at: i64) -> Self { Entry { user_id: user_id.to_owned(), kind, at, title: None, detail: None, emoji: None, count: 1 } }
    pub fn id(&self) -> String { format!("{}:{}", self.user_id, self.kind.as_str()) }
}

/// Desktop `pruneEntries`: TTL + cap, newest first (nothing from more than a minute in the future).
pub fn prune_entries(mut v: Vec<Entry>, now: i64, ttl: i64, max: usize) -> Vec<Entry> {
    v.retain(|e| now - e.at < ttl && e.at <= now + 60_000);
    v.sort_by(|a, b| b.at.cmp(&a.at));
    v.truncate(max);
    v
}

/// Desktop `addEntry`: replaces the same friend + kind, ignores an older one arriving late, merges
/// high fives within the TTL.
pub fn add_entry(entries: &[Entry], mut entry: Entry, now: i64) -> Vec<Entry> {
    let prev = entries.iter().find(|e| e.user_id == entry.user_id && e.kind == entry.kind);
    if let Some(p) = prev {
        if p.at > entry.at { return prune_entries(entries.to_vec(), now, FEED_TTL_MS, FEED_MAX); }
        if entry.kind == Kind::HighFive && now - p.at < FEED_TTL_MS { entry.count = p.count.max(1) + entry.count.max(1); }
    }
    let mut next = vec![entry.clone()];
    next.extend(entries.iter().filter(|e| !(e.user_id == entry.user_id && e.kind == entry.kind)).cloned());
    prune_entries(next, now, FEED_TTL_MS, FEED_MAX)
}

/// Desktop `selectFeed`: current friends only, never blocked, within the TTL, newest first.
pub fn select_feed(entries: &[Entry], friends: &BTreeSet<String>, blocked: &BTreeSet<String>, now: i64) -> Vec<Entry> {
    prune_entries(entries.iter().filter(|e| friends.contains(&e.user_id) && !blocked.contains(&e.user_id)).cloned().collect(), now, FEED_TTL_MS, FEED_MAX)
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PresenceObs {
    pub present: bool,
    pub game: Option<String>,
    pub custom_text: Option<String>,
    pub custom_emoji: Option<String>,
}

fn norm(s: Option<&str>) -> Option<String> { s.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned) }

/// Desktop `observation`: an offline friend carries nothing at all.
pub fn observation(present: bool, game: Option<&str>, text: Option<&str>, emoji: Option<&str>) -> PresenceObs {
    if !present { return PresenceObs::default(); }
    PresenceObs { present: true, game: norm(game), custom_text: norm(text), custom_emoji: norm(emoji) }
}

/// Desktop `diffPresence`: only friends seen in BOTH snapshots, only while present in `next`.
pub fn diff_presence(prev: &BTreeMap<String, PresenceObs>, next: &BTreeMap<String, PresenceObs>, now: i64) -> Vec<Entry> {
    let mut out = vec![];
    for (id, n) in next {
        let Some(p) = prev.get(id) else { continue };
        if !n.present { continue; }
        if !p.present { out.push(Entry::new(id, Kind::Online, now)); }
        if let Some(gm) = &n.game { if Some(gm) != p.game.as_ref() { out.push(Entry { title: Some(gm.clone()), ..Entry::new(id, Kind::Playing, now) }); } }
        let changed = n.custom_text != p.custom_text || n.custom_emoji != p.custom_emoji;
        // Coming back online re-reveals an unchanged status: that is not a new one.
        if p.present && changed && (n.custom_text.is_some() || n.custom_emoji.is_some()) {
            out.push(Entry { title: n.custom_text.clone(), emoji: n.custom_emoji.clone(), ..Entry::new(id, Kind::Status, now) });
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListenObs { pub kind: String, pub track: String, pub artist: String }

/// Desktop `diffListening`: a new track / video (stopping is not news).
pub fn diff_listening(prev: &BTreeMap<String, ListenObs>, next: &BTreeMap<String, ListenObs>, now: i64) -> Vec<Entry> {
    next.iter()
        .filter(|(id, n)| prev.get(*id) != Some(*n))
        .map(|(id, n)| Entry { title: Some(n.track.clone()), detail: Some(n.artist.clone()), ..Entry::new(id, if n.kind == "watching" { Kind::Watching } else { Kind::Listening }, now) })
        .collect()
}

/// "now", "4m", "2h".
pub fn short_ago(at: i64, now: i64) -> String {
    let s = ((now - at) / 1000).max(0);
    if s < 60 { return "now".into(); }
    let m = s / 60;
    if m < 60 { return format!("{m}m"); }
    let h = m / 60;
    if h < 24 { return format!("{h}h"); }
    format!("{}d", h / 24)
}

/// The spoken "4 minutes ago".
pub fn long_ago(at: i64, now: i64) -> String {
    let s = ((now - at) / 1000).max(0);
    if s < 60 { return "just now".into(); }
    let m = s / 60;
    if m < 60 { return format!("{m} minute{} ago", if m == 1 { "" } else { "s" }); }
    let h = m / 60;
    format!("{h} hour{} ago", if h == 1 { "" } else { "s" })
}

/// Desktop `entryVerb`.
pub fn entry_verb(e: &Entry) -> String {
    match e.kind {
        Kind::Online => "came online".into(),
        Kind::Playing => "started playing".into(),
        Kind::Listening => "started listening to".into(),
        Kind::Watching => "started watching".into(),
        Kind::Status => "set a status".into(),
        Kind::Avatar => "got a new profile picture".into(),
        Kind::Renamed => "changed their username".into(),
        Kind::HighFive => if e.count > 1 { format!("high-fived you \u{d7}{}", e.count) } else { "high-fived you".into() },
        Kind::NewFriend => "and you are now friends".into(),
    }
}

/// The in-memory recorder (desktop `FriendActivityRecorder`). Never persisted.
#[derive(Default, Debug)]
pub struct Recorder {
    pub entries: Vec<Entry>,
    settle_until: i64,
    prev_presence: Option<BTreeMap<String, PresenceObs>>,
    prev_listening: Option<BTreeMap<String, ListenObs>>,
    friend_ids: BTreeSet<String>,
    baselined: bool,
}

impl Recorder {
    pub fn begin_settle(&mut self, now: i64) { self.settle_until = self.settle_until.max(now + SETTLE_MS); }
    fn settling(&self, now: i64) -> bool { now < self.settle_until }

    /// Who counts as a friend right now; anyone who stopped being one is purged. After the first
    /// LOADED list, anyone newly in it is a new friend. Returns whether the timeline changed.
    pub fn set_friends(&mut self, ids: &BTreeSet<String>, blocked: &BTreeSet<String>, now: i64, loaded: bool) -> bool {
        let allowed: BTreeSet<String> = ids.iter().filter(|i| !blocked.contains(*i)).cloned().collect();
        let before = std::mem::replace(&mut self.friend_ids, allowed.clone());
        let mut changed = false;
        if loaded {
            if self.baselined {
                let added: Vec<Entry> = allowed.iter().filter(|i| !before.contains(*i)).map(|i| Entry::new(i, Kind::NewFriend, now)).collect();
                changed |= self.add_all(added, now);
            }
            self.baselined = true;
        }
        let n = self.entries.len();
        self.entries.retain(|e| allowed.contains(&e.user_id));
        if self.entries.len() != n { self.entries = prune_entries(std::mem::take(&mut self.entries), now, FEED_TTL_MS, FEED_MAX); changed = true; }
        if let Some(p) = self.prev_presence.as_mut() { p.retain(|k, _| allowed.contains(k)); }
        if let Some(p) = self.prev_listening.as_mut() { p.retain(|k, _| allowed.contains(k)); }
        changed
    }

    pub fn observe_presence(&mut self, next: BTreeMap<String, PresenceObs>, now: i64) -> bool {
        let scoped: BTreeMap<_, _> = next.into_iter().filter(|(k, _)| self.friend_ids.contains(k)).collect();
        let prev = self.prev_presence.replace(scoped.clone());
        match prev { Some(p) if !self.settling(now) => self.add_all(diff_presence(&p, &scoped, now), now), _ => false }
    }

    pub fn observe_listening(&mut self, next: BTreeMap<String, ListenObs>, now: i64) -> bool {
        let scoped: BTreeMap<_, _> = next.into_iter().filter(|(k, _)| self.friend_ids.contains(k)).collect();
        let prev = self.prev_listening.replace(scoped.clone());
        match prev { Some(p) if !self.settling(now) => self.add_all(diff_listening(&p, &scoped, now), now), _ => false }
    }

    /// A pushed event (avatar, rename, high five): recorded for friends only.
    pub fn record(&mut self, e: Entry, now: i64) -> bool {
        if !self.friend_ids.contains(&e.user_id) { return false; }
        self.add_all(vec![e], now)
    }

    fn add_all(&mut self, list: Vec<Entry>, now: i64) -> bool {
        if list.is_empty() { return false; }
        let mut next = std::mem::take(&mut self.entries);
        for e in list { next = add_entry(&next, e, now); }
        self.entries = next;
        true
    }

    pub fn clear(&mut self) { *self = Recorder::default(); }
}

// ── "Active now" ───────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct FriendCall {
    /// `voice` | `huddle`.
    pub kind: String,
    /// Voice: the channel id. Huddle: the CALL id.
    pub id: String,
    pub channel_id: String,
    pub channel_name: String,
    pub server_id: String,
    pub server_name: String,
    pub participant_ids: Vec<String>,
    /// This device is connected to it.
    pub mine: bool,
}

/// Desktop `deriveFriendCalls` over the calls this client can see (unknown channel / server =
/// not visible to us = skipped): user id → the first call they are in, friends only.
pub fn derive_friend_calls(friends: &BTreeSet<String>, calls: &[FriendCall]) -> BTreeMap<String, FriendCall> {
    let mut out = BTreeMap::new();
    for c in calls.iter().filter(|c| !c.participant_ids.is_empty() && !c.channel_name.is_empty() && !c.server_name.is_empty()) {
        for u in &c.participant_ids {
            if friends.contains(u) && !out.contains_key(u) { out.insert(u.clone(), c.clone()); }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveCard {
    pub user_id: String,
    pub username: String,
    pub call: Option<FriendCall>,
    pub game: Option<String>,
    pub media: Option<Listening>,
}

pub struct FriendNow<'a> {
    pub user_id: &'a str,
    pub username: &'a str,
    pub present: bool,
    /// Already null while on mobile.
    pub game: Option<&'a str>,
    pub media: Option<Listening>,
}

/// Desktop `selectActiveNow`: present friends in a call / playing / listening; calls first, then
/// games, then media, then by name.
pub fn select_active_now(friends: Vec<FriendNow<'_>>, calls: &BTreeMap<String, FriendCall>, blocked: &BTreeSet<String>) -> Vec<ActiveCard> {
    let mut cards: Vec<ActiveCard> = friends.into_iter()
        .filter(|f| f.present && !blocked.contains(f.user_id))
        .filter_map(|f| {
            let call = calls.get(f.user_id).cloned();
            let game = norm(f.game);
            if call.is_none() && game.is_none() && f.media.is_none() { return None; }
            Some(ActiveCard { user_id: f.user_id.to_owned(), username: f.username.to_owned(), call, game, media: f.media })
        })
        .collect();
    let rank = |c: &ActiveCard| if c.call.is_some() { 0 } else if c.game.is_some() { 1 } else { 2 };
    cards.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.username.to_lowercase().cmp(&b.username.to_lowercase())));
    cards
}

#[derive(Clone, Debug, PartialEq)]
pub struct CallGroup { pub call: FriendCall, pub user_ids: Vec<String> }

/// Desktop `groupActiveNow`: friends in the same call share one card.
pub fn group_active_now(cards: &[ActiveCard]) -> (Vec<CallGroup>, Vec<ActiveCard>) {
    let mut calls: Vec<CallGroup> = vec![];
    let mut solo = vec![];
    for c in cards {
        match &c.call {
            None => solo.push(c.clone()),
            Some(call) => match calls.iter_mut().find(|g| g.call.kind == call.kind && g.call.id == call.id) {
                Some(g) => g.user_ids.push(c.user_id.clone()),
                None => calls.push(CallGroup { call: call.clone(), user_ids: vec![c.user_id.clone()] }),
            },
        }
    }
    (calls, solo)
}

/// Days since 1970-01-01 → (year, month 1-12, day) (Howard Hinnant's civil_from_days).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn local_date(ms: i64, tz_offset_min: i32) -> (i64, u32, u32) { civil((ms + i64::from(tz_offset_min) * 60_000).div_euclid(86_400_000)) }

fn leap(y: i64) -> bool { (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 }

/// Desktop `anniversaryYears` (profileExtras.ts): whole years when today (local) is the day; 29 Feb
/// counts on 28 Feb in a common year.
pub fn anniversary_years(since_iso: Option<&str>, now_ms: i64, tz_offset_min: i32) -> u32 {
    let Some(t) = since_iso.and_then(cl_crypto::time::parse_iso_ms) else { return 0 };
    let (sy, sm, mut sd) = local_date(t, tz_offset_min);
    let (ny, nm, nd) = local_date(now_ms, tz_offset_min);
    let years = ny - sy;
    if years < 1 { return 0; }
    if sm == 2 && sd == 29 && !leap(ny) { sd = 28; }
    if nm == sm && nd == sd { years as u32 } else { 0 }
}

// ── Engine wiring ──────────────────────────────────────────────────────────────────────────────

/// Everything this module keeps (in memory only).
#[derive(Default)]
pub struct ActivityState {
    pub(crate) listening: HashMap<String, Listening>,
    pub(crate) rec: Recorder,
    expiry_gen: u64,
}

/// The Live event the UI listens for: activity (listening store or Recent timeline) changed.
pub const CHANGED: &str = "friend_activity:changed";

/// What the Friends activity section draws (all filtered and ordered here).
#[derive(Clone, Debug, Default)]
pub struct ActivityView {
    /// The friends list has loaded at least once on this device.
    pub loaded: bool,
    pub friend_count: u32,
    pub calls: Vec<CallGroup>,
    pub solo: Vec<ActiveCard>,
    pub active_count: u32,
    pub recent: Vec<Entry>,
    /// (user id, years) whose friendship anniversary is today.
    pub today: Vec<(String, u32)>,
    pub names: HashMap<String, String>,
}

impl Engine {
    /// The activity store, recovered if a panic elsewhere poisoned it: friend activity is a cache, never worth taking the app down.
    pub(crate) fn act(&self) -> std::sync::MutexGuard<'_, ActivityState> {
        self.activity.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn activity_changed(&self) { self.emit(EngineEvent::Live { name: CHANGED.into(), data_json: "{}".into() }); }

    /// What someone is listening to / watching now (expired = none).
    pub fn listening(&self, user_id: &str) -> Option<Listening> {
        let now = cl_net::api::now_ms();
        self.act().listening.get(user_id).filter(|l| l.ends_at > now).cloned()
    }

    /// Every current record (friends' rows read this once per redraw).
    pub fn listening_all(&self) -> Vec<(String, Listening)> {
        let now = cl_net::api::now_ms();
        self.act().listening.iter().filter(|(_, l)| l.ends_at > now).map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// Socket (re)opened: the seeds that follow are a baseline; re-read who listens to what.
    pub(crate) fn activity_on_open(&self) {
        self.act().rec.begin_settle(cl_net::api::now_ms());
        let e = self.arc();
        tokio::spawn(async move { let _ = e.seed_listening().await; });
    }

    /// `GET /friends/listening` (desktop's connect / reconnect seed): replaces every record.
    pub async fn seed_listening(&self) -> crate::Result<()> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/friends/listening", None::<&()>, true).await?;
        let now = cl_net::api::now_ms();
        let skew = v.get("now").and_then(Value::as_i64).map(|n| now - n).unwrap_or(0);
        let mut m = HashMap::new();
        for kind in ["listening", "watching"] {
            for (id, rec) in v.get(kind).and_then(Value::as_object).into_iter().flatten() {
                if !is_uuid(id) { continue; }
                if let Some(l) = read_listening(rec, skew, kind).filter(|l| l.ends_at > now) { m.insert(id.clone(), l); }
            }
        }
        self.act().listening = m;
        self.listening_settled();
        Ok(())
    }

    /// `friend:listening` / `friend:watching` `{ user_id, listening|watching: record | null, now }`.
    /// A null clears only an entry of its own kind.
    pub(crate) fn on_listening_event(&self, name: &str, data: &Value) {
        let Some(id) = data.get("user_id").and_then(Value::as_str).filter(|i| is_uuid(i)) else { return };
        let kind = if name == "friend:watching" { "watching" } else { "listening" };
        let now = cl_net::api::now_ms();
        let skew = data.get("now").and_then(Value::as_i64).map(|n| now - n).unwrap_or(0);
        // Parse the peer's record BEFORE taking the lock: a panic in the reader must never poison the shared store.
        let parsed = data.get(kind).filter(|v| !v.is_null()).map(|rec| read_listening(rec, skew, kind).filter(|l| l.ends_at > now));
        {
            let mut st = self.act();
            match parsed {
                None => { if st.listening.get(id).is_some_and(|l| l.kind == kind) { st.listening.remove(id); } }
                Some(Some(l)) => { st.listening.insert(id.to_owned(), l); }
                Some(None) => { st.listening.remove(id); }
            }
        }
        self.listening_settled();
    }

    /// After the listening store changed: observe it, schedule the next expiry, tell the UI.
    fn listening_settled(&self) {
        self.activity_observe();
        let next = {
            let mut st = self.act();
            st.expiry_gen += 1;
            st.listening.values().map(|l| l.ends_at).min().map(|t| (t, st.expiry_gen))
        };
        if let Some((at, gen)) = next {
            let e = self.arc();
            tokio::spawn(async move {
                let wait = (at - cl_net::api::now_ms()).max(250) as u64;
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                let still = {
                    let mut st = e.act();
                    if st.expiry_gen != gen { false } else { let now = cl_net::api::now_ms(); st.listening.retain(|_, l| l.ends_at > now); true }
                };
                if still { e.listening_settled(); }
            });
        }
        self.activity_changed();
    }

    fn friend_sets(&self) -> Option<(BTreeSet<String>, BTreeSet<String>, crate::friends::Friends)> {
        let f = self.friends()?;
        let ids = f.accepted.iter().map(|p| p.user_id.clone()).collect();
        let blocked = f.blocked.iter().map(|p| p.user_id.clone()).collect();
        Some((ids, blocked, f))
    }

    /// The friends list was (re)loaded from the server.
    pub(crate) fn activity_friends_loaded(&self) {
        let Some((ids, blocked, _)) = self.friend_sets() else { return };
        let changed = self.act().rec.set_friends(&ids, &blocked, cl_net::api::now_ms(), true);
        self.activity_observe();
        if changed { self.activity_changed(); }
    }

    /// Presence or listening changed: diff both pictures against the last ones.
    pub(crate) fn activity_observe(&self) {
        let Some((ids, blocked, _)) = self.friend_sets() else { return };
        let now = cl_net::api::now_ms();
        let mut pres = BTreeMap::new();
        for id in &ids {
            let p = self.presence(id);
            let present = p.status != "offline";
            pres.insert(id.clone(), observation(present, if p.on_mobile { None } else { p.game.as_deref() }, p.custom_text.as_deref(), p.custom_emoji.as_deref()));
        }
        let changed = {
            let mut st = self.act();
            let lis: BTreeMap<String, ListenObs> = st.listening.iter()
                .filter(|(id, l)| ids.contains(*id) && l.ends_at > now && pres.get(*id).is_some_and(|o| o.present))
                .map(|(id, l)| (id.clone(), ListenObs { kind: l.kind.clone(), track: l.track.clone(), artist: l.artist.clone() }))
                .collect();
            // Before the first loaded list the recorder knows nobody: keep its friend set current.
            let mut ch = st.rec.set_friends(&ids, &blocked, now, false);
            ch |= st.rec.observe_presence(pres, now);
            ch |= st.rec.observe_listening(lis, now);
            ch
        };
        if changed { self.activity_changed(); }
    }

    /// Avatar / rename / high-five pushes (friends only).
    pub(crate) fn activity_record(&self, user_id: &str, kind: Kind, title: Option<String>) {
        let now = cl_net::api::now_ms();
        let changed = self.act().rec.record(Entry { title, ..Entry::new(user_id, kind, now) }, now);
        if changed { self.activity_changed(); }
    }

    /// Calls this client can see (voice channels + Calls-channel calls), for "Active now".
    fn visible_calls(&self) -> Vec<FriendCall> {
        let servers = self.servers().unwrap_or_default();
        let server_name = |sid: &str| servers.iter().find(|s| s.server_id == sid).map(|s| s.name.clone()).unwrap_or_default();
        let channel_name = |sid: &str, cid: &str| self.server_layout(sid).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == cid)).map(|c| c.name).unwrap_or_default();
        let voice_joined = self.joined_voice_channel();
        let huddle_joined = self.joined_huddle_call().map(|(_, c)| c);
        let mut out = vec![];
        for p in self.voice_presence() {
            let Some(sid) = p.server_id.clone().or_else(|| self.server_of_channel(&p.channel_id)) else { continue };
            out.push(FriendCall {
                kind: "voice".into(), id: p.channel_id.clone(), channel_name: channel_name(&sid, &p.channel_id), server_name: server_name(&sid),
                mine: voice_joined.as_deref() == Some(p.channel_id.as_str()), channel_id: p.channel_id, server_id: sid,
                participant_ids: p.members.into_iter().map(|m| m.user_id).collect(),
            });
        }
        for c in self.all_huddle_calls() {
            let Some(sid) = c.server_id.clone().or_else(|| self.server_of_channel(&c.huddle_id)) else { continue };
            let cname = channel_name(&sid, &c.huddle_id);
            out.push(FriendCall {
                kind: "huddle".into(), channel_name: if c.name.is_empty() || cname.is_empty() { cname } else { c.name.clone() }, server_name: server_name(&sid),
                mine: huddle_joined.as_deref() == Some(c.call_id.as_str()), id: c.call_id, channel_id: c.huddle_id, server_id: sid,
                participant_ids: c.members.into_iter().map(|m| m.user_id).collect(),
            });
        }
        out
    }

    /// The Friends activity section (desktop FriendsActivityPanel's inputs, already selected).
    pub fn friend_activity(&self, tz_offset_min: i32) -> ActivityView {
        let Some((ids, blocked, f)) = self.friend_sets() else { return ActivityView::default() };
        let now = cl_net::api::now_ms();
        let names: HashMap<String, String> = f.accepted.iter().map(|p| (p.user_id.clone(), p.username.clone())).collect();
        let calls = derive_friend_calls(&ids, &self.visible_calls());
        let pres: HashMap<String, crate::friends::Presence> = ids.iter().map(|i| (i.clone(), self.presence(i))).collect();
        let st = self.act();
        let friends_now: Vec<FriendNow<'_>> = f.accepted.iter().map(|p| {
            let pr = &pres[&p.user_id];
            FriendNow {
                user_id: &p.user_id, username: &p.username, present: pr.status != "offline",
                game: if pr.on_mobile { None } else { pr.game.as_deref() },
                media: st.listening.get(&p.user_id).filter(|l| l.ends_at > now).cloned(),
            }
        }).collect();
        let active = select_active_now(friends_now, &calls, &blocked);
        let (calls, solo) = group_active_now(&active);
        let recent = select_feed(&st.rec.entries, &ids, &blocked, now);
        let today = f.accepted.iter().filter(|p| !blocked.contains(&p.user_id))
            .filter_map(|p| { let y = anniversary_years(p.at.as_deref(), now, tz_offset_min); (y > 0).then(|| (p.user_id.clone(), y)) })
            .collect();
        ActivityView { loaded: true, friend_count: ids.len() as u32, active_count: active.len() as u32, calls, solo, recent, today, names }
    }

    /// A friend's cover for what they are listening to now (`GET /friends/:id/listening/art`):
    /// image bytes (JPEG / PNG / WebP, ≤ 512 KB, sniffed here too), or None (show the logo).
    pub async fn listening_art(&self, user_id: &str, art_ref: &str) -> crate::Result<Option<Vec<u8>>> {
        if !is_uuid(user_id) || !is_listen_art_ref(art_ref) { return Ok(None); }
        let path = format!("/friends/{user_id}/listening/art?ref={}", enc(art_ref));
        let Some(bytes) = self.api.get_octets(&path).await? else { return Ok(None) };
        Ok((bytes.len() <= 512 * 1024 && sniff_cover(&bytes)).then_some(bytes))
    }
}

/// JPEG / PNG / WebP by magic bytes (desktop `sniffCover`).
pub fn sniff_cover(b: &[u8]) -> bool {
    (b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff]) || (b.len() >= 8 && b[..4] == [0x89, 0x50, 0x4e, 0x47]) || (b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";

    fn set(ids: &[&str]) -> BTreeSet<String> { ids.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn listening_records_are_read_like_desktop() {
        let rec = json!({"track": "Teardrop\u{202e}", "artist": "Massive Attack", "album": "Mezzanine", "source": "spotify", "started_at": 1000, "ends_at": 5000, "duration_ms": 4000,
            "art_ref": format!("spotify:i:ab67616d0000b273{}", "a".repeat(24)), "media_id": format!("spotify:track:{}", "A".repeat(22)), "cover_id": "B".repeat(22)});
        let l = read_listening(&rec, 100, "listening").unwrap();
        assert_eq!((l.track.as_str(), l.started_at, l.ends_at, l.duration_ms), ("Teardrop", 1100, 5100, Some(4000)));
        assert!(l.art_ref.is_some() && l.media_id.is_some() && l.cover_id.is_some());
        assert_eq!(l.detail(), "Massive Attack — Mezzanine");
        assert_eq!(l.profile_detail(), "by Massive Attack on Spotify");
        // The channel decides the kind; a mismatching record is dropped.
        assert!(read_listening(&rec, 0, "watching").is_none());
        // Bad source / missing fields / bad ids.
        assert!(read_listening(&json!({"track": "x", "artist": "y", "source": "netflix", "started_at": 1, "ends_at": 2}), 0, "listening").is_none());
        assert!(read_listening(&json!({"track": " ", "artist": "y", "source": "spotify", "started_at": 1, "ends_at": 2}), 0, "listening").is_none());
        let w = read_listening(&json!({"kind": "watching", "track": "Video", "artist": "Kurzgesagt", "album": "nope", "source": "youtube", "started_at": 1, "ends_at": 2,
            "art_ref": format!("spotify:i:ab67616d0000b273{}", "a".repeat(24)), "media_id": "youtube:dQw4w9WgXcQ", "duration_ms": 0}), 0, "watching").unwrap();
        assert_eq!((w.album.clone(), w.art_ref.clone(), w.duration_ms), (None, None, None));
        assert_eq!(w.detail(), "Kurzgesagt · YouTube");
        assert_eq!(w.media_id.as_deref(), Some("youtube:dQw4w9WgXcQ"));
        // A Spotify track id on YouTube Music does not fit.
        assert!(!media_id_fits("listening", "youtube_music", &format!("spotify:track:{}", "A".repeat(22))));
    }

    #[test]
    fn art_refs_follow_the_api_grammar() {
        assert!(is_listen_art_ref(&format!("spotify:i:ab67616d00001e02{}", "0f".repeat(12))));
        assert!(is_listen_art_ref("mb:rg:0a1b2c3d-1234-4abc-8def-0123456789ab"));
        assert!(!is_listen_art_ref(&format!("spotify:i:ab67616d0000ffff{}", "0".repeat(24))));
        assert!(!is_listen_art_ref("steam:570:header"));
        assert!(sniff_cover(&[0xff, 0xd8, 0xff, 0]) && !sniff_cover(b"<svg"));
    }

    #[test]
    fn links_are_built_by_the_viewer() {
        let mut l = read_listening(&json!({"track": "Midnight City", "artist": "M83", "source": "spotify", "started_at": 1, "ends_at": 2, "media_id": "spotify:track:0123456789abcdefghijkl"}), 0, "listening").unwrap();
        let k = activity_link(&l).unwrap();
        assert_eq!((k.url.as_str(), k.label.as_str(), k.exact), ("https://open.spotify.com/track/0123456789abcdefghijkl", "Open Midnight City on Spotify", true));
        l.media_id = None;
        assert_eq!(activity_link(&l).unwrap().url, "https://open.spotify.com/search/Midnight%20City%20M83");
        l.source = "tidal".into();
        assert!(activity_link(&l).is_none());
        // Netflix-as-channel is not repeated in the search; a "/" never splits a path search.
        assert_eq!(search_text("Show", "Netflix", "netflix"), "Show");
        l.source = "deezer".into(); l.track = "AC/DC".into();
        assert_eq!(activity_link(&l).unwrap().url, "https://www.deezer.com/search/AC%20DC%20M83");
    }

    #[test]
    fn games_claim_only_what_the_name_proves() {
        assert_eq!(norm_game_name("Counter-Strike\u{2122} 2"), "counter strike 2");
        assert_eq!(norm_game_name("Baldur’s Gate 3"), "baldurs gate 3");
        let cs = game_row("counter strike 2");
        assert_eq!(cs.detail.as_deref(), Some("on Steam"));
        assert_eq!(cs.art_refs[0], "steam:730:portrait");
        assert_eq!(cs.url.as_deref(), Some("https://store.steampowered.com/app/730/"));
        let er = game_row("ELDEN RING");
        assert_eq!((er.detail, er.art_refs.len()), (None, 3));
        let val = game_row("VALORANT");
        assert_eq!((val.detail.as_deref(), val.url.as_deref(), val.link_label.as_deref()), (Some("on Riot Games"), Some("https://playvalorant.com/"), Some("Open VALORANT\u{2019}s website")));
        assert_eq!(game_row("Minecraft").glyph.as_deref(), Some("block"));
        assert_eq!(game_row("Grand Theft Auto V Enhanced").art_refs[0], "steam:271590:portrait");
        assert_eq!(game_row("Some Indie Game"), GameRow::default());
    }

    #[test]
    fn entries_replace_merge_and_prune() {
        let now = 10_000_000;
        let e = add_entry(&[], Entry { title: Some("Dota 2".into()), ..Entry::new(A, Kind::Playing, now - 5) }, now);
        let e = add_entry(&e, Entry { title: Some("Rust".into()), ..Entry::new(A, Kind::Playing, now) }, now);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].title.as_deref(), Some("Rust"));
        // An older one arriving late is ignored.
        let e = add_entry(&e, Entry { title: Some("Old".into()), ..Entry::new(A, Kind::Playing, now - 100) }, now);
        assert_eq!(e[0].title.as_deref(), Some("Rust"));
        let e = add_entry(&e, Entry::new(A, Kind::HighFive, now), now);
        let e = add_entry(&e, Entry::new(A, Kind::HighFive, now + 1), now + 1);
        assert_eq!(e.iter().find(|x| x.kind == Kind::HighFive).unwrap().count, 2);
        assert_eq!(entry_verb(e.iter().find(|x| x.kind == Kind::HighFive).unwrap()), "high-fived you \u{d7}2");
        // TTL and cap.
        let mut many = vec![];
        for i in 0..60 { many = add_entry(&many, Entry::new(&format!("{i:08}-1111-4111-8111-111111111111"), Kind::Online, now + i), now + 60); }
        assert_eq!(many.len(), FEED_MAX);
        assert!(prune_entries(many, now + FEED_TTL_MS + 100, FEED_TTL_MS, FEED_MAX).is_empty());
        // Only current, unblocked friends are shown.
        let both = vec![Entry::new(A, Kind::Online, now), Entry::new(B, Kind::Online, now)];
        assert_eq!(select_feed(&both, &set(&[A, B]), &set(&[B]), now).len(), 1);
    }

    #[test]
    fn presence_diffs_never_reveal_offline() {
        let now = 1;
        let off = observation(false, Some("Dota 2"), Some("hi"), None);
        assert_eq!(off, PresenceObs::default());
        let on = |g: Option<&str>, t: Option<&str>| observation(true, g, t, None);
        let p: BTreeMap<String, PresenceObs> = [(A.to_string(), off.clone()), (B.to_string(), on(None, None))].into();
        let n: BTreeMap<String, PresenceObs> = [(A.to_string(), on(Some("Dota 2"), Some("brb"))), (B.to_string(), on(Some("Rust"), Some("hi")))].into();
        let d = diff_presence(&p, &n, now);
        let kinds: Vec<(&str, Kind)> = d.iter().map(|e| (&e.user_id[..1], e.kind)).collect();
        // A came online (+ game); its unchanged-on-return status is not news. B: game + status.
        assert_eq!(kinds, vec![("1", Kind::Online), ("1", Kind::Playing), ("2", Kind::Playing), ("2", Kind::Status)]);
        // A first sighting is only a baseline; clearing is not news.
        assert!(diff_presence(&BTreeMap::new(), &n, now).is_empty());
        let cleared: BTreeMap<String, PresenceObs> = [(B.to_string(), on(None, None))].into();
        assert!(diff_presence(&n, &cleared, now).is_empty());
    }

    #[test]
    fn recorder_settles_baselines_and_purges() {
        let mut r = Recorder::default();
        r.begin_settle(0);
        assert!(!r.set_friends(&set(&[A]), &set(&[]), 0, true));
        let on = |p: bool| -> BTreeMap<String, PresenceObs> { [(A.to_string(), observation(p, None, None, None))].into() };
        r.observe_presence(on(false), 1);
        // Inside the settle window a change is only a baseline.
        assert!(!r.observe_presence(on(true), 2));
        r.observe_presence(on(false), SETTLE_MS + 1);
        assert!(r.observe_presence(on(true), SETTLE_MS + 2));
        assert_eq!(r.entries[0].kind, Kind::Online);
        // Listening: a new track is news, the same one is not, stopping is not.
        let l = |t: &str| -> BTreeMap<String, ListenObs> { [(A.to_string(), ListenObs { kind: "listening".into(), track: t.into(), artist: "x".into() })].into() };
        r.observe_listening(l("one"), SETTLE_MS + 3);
        assert!(r.observe_listening(l("two"), SETTLE_MS + 4));
        assert!(!r.observe_listening(l("two"), SETTLE_MS + 5));
        assert!(!r.observe_listening(BTreeMap::new(), SETTLE_MS + 6));
        // A new friend after the first loaded list; a stranger's push is ignored.
        assert!(r.set_friends(&set(&[A, B]), &set(&[]), SETTLE_MS + 7, true));
        assert!(r.entries.iter().any(|e| e.user_id == B && e.kind == Kind::NewFriend));
        assert!(!r.record(Entry::new("33333333-3333-4333-8333-333333333333", Kind::Avatar, 9), SETTLE_MS + 8));
        // Blocking purges.
        assert!(r.set_friends(&set(&[A, B]), &set(&[A]), SETTLE_MS + 9, true));
        assert!(r.entries.iter().all(|e| e.user_id != A));
    }

    #[test]
    fn active_now_orders_and_groups() {
        let call = FriendCall { kind: "voice".into(), id: "ch".into(), channel_id: "ch".into(), channel_name: "Lounge".into(), server_id: "s".into(), server_name: "Srv".into(), participant_ids: vec![A.into(), B.into(), "me".into()], mine: false };
        let hidden = FriendCall { channel_name: String::new(), ..call.clone() };
        let calls = derive_friend_calls(&set(&[A, B]), &[hidden, call.clone()]);
        assert_eq!(calls.len(), 2);
        let media = read_listening(&json!({"track": "t", "artist": "a", "source": "spotify", "started_at": 1, "ends_at": 2}), 0, "listening");
        let cards = select_active_now(vec![
            FriendNow { user_id: "c", username: "zed", present: true, game: None, media: media.clone() },
            FriendNow { user_id: "d", username: "amy", present: true, game: Some("Rust"), media: None },
            FriendNow { user_id: A, username: "bob", present: true, game: None, media: None },
            FriendNow { user_id: B, username: "al", present: true, game: Some("Dota 2"), media: None },
            FriendNow { user_id: "e", username: "off", present: false, game: Some("Rust"), media: media.clone() },
            FriendNow { user_id: "f", username: "idle", present: true, game: Some("  "), media: None },
        ], &calls, &BTreeSet::new());
        let order: Vec<&str> = cards.iter().map(|c| c.username.as_str()).collect();
        assert_eq!(order, vec!["al", "bob", "amy", "zed"]);
        let (groups, solo) = group_active_now(&cards);
        assert_eq!((groups.len(), groups[0].user_ids.len(), solo.len()), (1, 2, 2));
    }

    #[test]
    fn spotify_links_parse_like_desktop() {
        let id = "37i9dQZF1DXcBWIGoYBM5M";
        assert_eq!(parse_spotify_link(&format!("https://open.spotify.com/playlist/{id}?si=abc")), Some(("playlist".into(), id.into())));
        assert_eq!(parse_spotify_link(&format!("open.spotify.com/intl-de/album/{id}/")), Some(("album".into(), id.into())));
        assert_eq!(parse_spotify_link(&format!("spotify:album:{id}")), Some(("album".into(), id.into())));
        assert!(parse_spotify_link(&format!("https://open.spotify.com/track/{id}")).is_none());
        assert!(parse_spotify_link(&format!("https://evil.com/playlist/{id}")).is_none());
        assert!(parse_spotify_link(&format!("https://user@open.spotify.com/playlist/{id}")).is_none());
        assert!(parse_spotify_link(&format!("https://open.spotify.com:8443/playlist/{id}")).is_none());
        assert!(parse_spotify_link("https://open.spotify.com/playlist/short").is_none());
    }

    #[test]
    fn anniversaries_are_local_days() {
        // 2026-11-16 12:00 UTC.
        let now = 1_794_830_400_000;
        assert_eq!(anniversary_years(Some("2025-11-16T08:00:00.000Z"), now, 0), 1);
        assert_eq!(anniversary_years(Some("2024-11-16T08:00:00.000Z"), now, 0), 2);
        assert_eq!(anniversary_years(Some("2026-11-16T08:00:00.000Z"), now, 0), 0);
        assert_eq!(anniversary_years(Some("2025-11-15T08:00:00.000Z"), now, 0), 0);
        // 2025-11-17 03:00 UTC is still the 16th at UTC-6.
        assert_eq!(anniversary_years(Some("2025-11-17T03:00:00.000Z"), now, -360), 1);
        // 29 Feb on 28 Feb of a common year (2027-02-28 12:00 UTC).
        assert_eq!(anniversary_years(Some("2024-02-29T12:00:00.000Z"), 1_803_816_000_000, 0), 3);
        assert_eq!((short_ago(0, 30_000), short_ago(0, 240_000), short_ago(0, 7_200_000)), ("now".into(), "4m".into(), "2h".into()));
        assert_eq!(long_ago(0, 60_000), "1 minute ago");
    }

    /// Audit I-02: `split_at(4)` on a peer's `art_ref` panicked when byte 4 fell inside a multi-byte character.
    #[test]
    fn a_non_ascii_art_ref_is_refused_not_a_panic() {
        for r in ["spotify:i:ab67616d0000aa\u{20ac}", "spotify:i:ab67616d0000\u{20ac}\u{20ac}", "spotify:i:ab67616d0000b2\u{20ac}aaaaaaaaaaaaaaaaaaaaaa", "spotify:i:ab67616d0000\u{1F600}", "spotify:i:ab67616d0000", "mb:rg:\u{20ac}"] {
            assert!(!is_listen_art_ref(r), "{r:?}");
        }
        assert!(is_listen_art_ref(&format!("spotify:i:ab67616d0000b273{}", "a".repeat(24))));
    }

    /// The panic used to fire INSIDE the activity lock and poison it for good; the listening event is now parsed before locking, and a
    /// poisoned store is recovered rather than propagated.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hostile_listening_event_cannot_poison_the_activity_store() {
        let e = crate::engine::Engine::open(crate::engine::EngineConfig {
            db_path: None, db_key: [7; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
                platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap();
        let now = cl_net::api::now_ms();
        let rec = json!({"track": "t", "artist": "a", "source": "spotify", "started_at": now, "ends_at": now + 60_000, "art_ref": "spotify:i:ab67616d0000aa\u{20ac}"});
        e.on_listening_event("friend:listening", &json!({"user_id": A, "listening": rec, "now": now}));
        assert!(e.listening_all().iter().any(|(id, _)| id == A));
        // Even a store poisoned by a panic elsewhere keeps working.
        let e2 = e.clone();
        let _ = std::thread::spawn(move || { let _g = e2.activity.lock().unwrap(); panic!("poison"); }).join();
        assert!(e.activity.is_poisoned());
        assert_eq!(e.listening_all().len(), 1);
        e.on_listening_event("friend:listening", &json!({"user_id": B, "listening": null, "now": now}));
    }
}
