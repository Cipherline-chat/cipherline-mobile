//! FFI for the profile-tabs lane (docs/handoff/profile-tabs.md): the full profile's Achievements,
//! Integrations (Steam + Spotify showcases, art through our API) and Overview's most-played.
//! Logic and validation live in `cl_sync::profile_tabs`; this file maps types and precomputes the
//! display strings so Android and iOS read the same words. Own file so it merges cleanly.
use cl_sync::profile_tabs as pt;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct SteamGameFfi {
    pub app_id: u32,
    pub name: String,
    /// Art refs to try, in order (capsule, header, icon); fetch with `integration_art`.
    pub art_refs: Vec<String>,
    pub minutes_2w: u64,
    pub minutes_total: u64,
    /// The Steam store page, built from the app id.
    pub store_url: String,
}

#[derive(uniffi::Record)]
pub struct SteamAchievementFfi {
    pub name: String,
    pub description: Option<String>,
    /// "Oct 21"
    pub unlocked_on: Option<String>,
    pub icon_ref: Option<String>,
}

#[derive(uniffi::Record)]
pub struct SteamGameAchievementsFfi {
    pub game: String,
    pub unlocked: u64,
    pub total: u64,
    pub recent: Vec<SteamAchievementFfi>,
}

#[derive(uniffi::Record)]
pub struct SteamStatFfi {
    pub key: String,
    pub value: String,
    pub label: String,
}

#[derive(uniffi::Record)]
pub struct SteamActivityFfi {
    pub private: bool,
    pub games_private: bool,
    pub level: Option<u64>,
    /// '#RRGGBB' ring colour for the level.
    pub level_color: Option<String>,
    pub xp_into_level: Option<u64>,
    pub xp_level_span: Option<u64>,
    pub xp_to_next: Option<u64>,
    /// "Member since Mar 2012", else "Verified on Steam".
    pub member_line: String,
    pub stats: Vec<SteamStatFfi>,
    /// What Steam hides (for you: the exact Steam setting to change).
    pub privacy_text: Option<String>,
    pub now_playing: Option<SteamGameFfi>,
    pub top_games: Vec<SteamGameFfi>,
    pub recent: Vec<SteamGameFfi>,
    pub achievements: Option<SteamGameAchievementsFfi>,
    /// The overview's one-row summary: (title, subtitle, playing now).
    pub highlight_title: Option<String>,
    pub highlight_subtitle: Option<String>,
    pub highlight_live: bool,
    /// "Nothing played on Steam lately." when there is nothing to list.
    pub nothing_text: Option<String>,
}

#[derive(uniffi::Record)]
pub struct SteamCardFfi {
    pub steam_id: String,
    pub persona_name: Option<String>,
    /// The Steam avatar's bytes (PNG/JPEG/GIF), proxied by our API.
    pub avatar: Option<Vec<u8>>,
    pub profile_url: String,
    /// The stats this viewer may see (None on your own profile while you hide them).
    pub activity: Option<SteamActivityFfi>,
    pub stats_hidden: bool,
}

#[derive(uniffi::Record)]
pub struct SpotifyItemFfi {
    /// playlist | album
    pub kind: String,
    pub id: String,
    pub title: String,
    pub cover_ref: Option<String>,
    /// https://open.spotify.com/<kind>/<id>
    pub url: String,
}

#[derive(uniffi::Record)]
pub struct PlayedGameFfi {
    pub game: String,
    pub minutes: f64,
    /// "2.5 h"
    pub label: String,
}

#[derive(uniffi::Record)]
pub struct UnlockedAchievementFfi {
    pub id: String,
    /// 'YYYY-MM'
    pub month: Option<String>,
}

/// (year, month 1..=12) in UTC, for "years on Steam".
fn year_month_now() -> (i32, i32) {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86_400).unwrap_or(0);
    let (y, m, _) = cl_sync::achievements::state::civil_from_days(days);
    (y as i32, m as i32)
}

fn game(g: pt::SteamGame) -> SteamGameFfi {
    SteamGameFfi { art_refs: g.art.wide(), store_url: pt::steam_app_url(g.app_id), app_id: g.app_id, name: g.name, minutes_2w: g.minutes_2w, minutes_total: g.minutes_total }
}

fn activity(a: &pt::SteamActivity, is_self: bool) -> SteamActivityFfi {
    let now = year_month_now();
    let hl = pt::steam_highlight(a, now);
    SteamActivityFfi {
        private: a.private,
        games_private: a.games_private,
        level: a.level,
        level_color: a.level.map(|l| pt::steam_level_color(l).to_owned()),
        xp_into_level: a.xp.as_ref().map(|x| x.into_level),
        xp_level_span: a.xp.as_ref().map(|x| x.level_span),
        xp_to_next: a.xp.as_ref().map(|x| x.to_next),
        member_line: a.member_since.as_deref().map(|m| format!("Member since {}", pt::format_month(m))).unwrap_or_else(|| "Verified on Steam".into()),
        stats: pt::steam_stats(a, now).into_iter().map(|s| SteamStatFfi { key: s.key.into(), value: s.value, label: s.label.into() }).collect(),
        privacy_text: pt::steam_privacy_text(a, is_self).map(str::to_owned),
        now_playing: a.now_playing.clone().map(|n| SteamGameFfi {
            app_id: n.app_id.unwrap_or(0),
            store_url: n.app_id.map(pt::steam_app_url).unwrap_or_default(),
            art_refs: n.art.map(|x| x.wide()).unwrap_or_default(),
            name: n.name, minutes_2w: 0, minutes_total: 0,
        }),
        top_games: a.top_games.iter().cloned().map(game).collect(),
        recent: a.recent.iter().cloned().map(game).collect(),
        achievements: a.achievements.clone().map(|x| SteamGameAchievementsFfi {
            game: x.game, unlocked: x.unlocked, total: x.total,
            recent: x.recent.into_iter().map(|r| SteamAchievementFfi { unlocked_on: r.unlocked_on.as_deref().map(pt::format_day), name: r.name, description: r.description, icon_ref: r.icon }).collect(),
        }),
        highlight_title: hl.as_ref().map(|h| h.0.clone()),
        highlight_subtitle: hl.as_ref().map(|h| h.1.clone()),
        highlight_live: hl.as_ref().is_some_and(|h| h.2),
        nothing_text: pt::steam_nothing_text(a, is_self).map(str::to_owned),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The verified Steam card (None = no linked Steam account). `is_self` hides your own stats
    /// while you hide them, like desktop `visibleSteamActivity`.
    pub async fn steam_card(&self, user_id: String, is_self: bool) -> Result<Option<SteamCardFfi>, ClError> {
        let e = self.engine.clone();
        let c = self.rt.spawn(async move { e.steam_card(&user_id).await }).await.map_err(join)??;
        Ok(c.map(|c| SteamCardFfi {
            activity: pt::visible_activity(&c, is_self).map(|a| activity(a, is_self)),
            profile_url: pt::steam_profile_url(&c.steam_id),
            steam_id: c.steam_id, persona_name: c.persona_name, avatar: c.avatar, stats_hidden: c.stats_hidden,
        }))
    }

    /// Someone's Spotify showcase (at most three playlists / albums).
    pub async fn user_integrations(&self, user_id: String) -> Result<Vec<SpotifyItemFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.user_integrations(&user_id).await }).await.map_err(join)??;
        Ok(v.into_iter().map(|i| SpotifyItemFfi { kind: i.kind, id: i.id, title: i.title, cover_ref: i.cover, url: i.url }).collect())
    }

    /// A Steam / Spotify picture by art ref, through our API. None = none.
    pub async fn integration_art(&self, art_ref: String) -> Result<Option<Vec<u8>>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.integration_art(&art_ref).await }).await.map_err(join)??)
    }

    /// "Most played this week" (self and accepted friends; else empty).
    pub async fn most_played(&self, user_id: String) -> Result<Vec<PlayedGameFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.most_played(&user_id).await }).await.map_err(join)??;
        Ok(v.into_iter().map(|g| PlayedGameFfi { label: pt::format_play_time(g.minutes), game: g.game, minutes: g.minutes }).collect())
    }

    /// The achievements someone has unlocked, with the month.
    pub async fn user_achievements(&self, user_id: String) -> Result<Vec<UnlockedAchievementFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.user_achievements(&user_id).await }).await.map_err(join)??;
        Ok(v.into_iter().map(|(id, month)| UnlockedAchievementFfi { id, month }).collect())
    }
}

/// All-time Steam hours: "45 min", "1,840 h".
#[uniffi::export]
pub fn format_steam_hours(minutes: u64) -> String {
    pt::format_hours(minutes)
}

/// Steam playtime: "45 min", "12.5 h", "1,204 h".
#[uniffi::export]
pub fn format_steam_playtime(minutes: u64) -> String {
    pt::format_steam_playtime(minutes)
}

/// "Mar 2012" from 'YYYY-MM' (achievement unlock months, member-since lines).
#[uniffi::export]
pub fn format_year_month(ym: String) -> String {
    pt::format_month(&ym)
}

#[derive(uniffi::Record)]
pub struct LevelProgressFfi {
    pub level: u64,
    pub points: Option<u64>,
    pub max: bool,
    pub next_points: Option<u64>,
    /// "4 points to go"
    pub to_go: Option<String>,
    pub fraction: f64,
    pub line: String,
    /// "Points per unlock: bronze 1 · …"
    pub how: String,
}

/// Desktop LevelProgress for a profile's Achievements tab: the server's level and points (or an
/// estimate from the unlocked ids + egg count when the server sent no points).
#[uniffi::export]
pub fn profile_level_progress(level: u64, server_points: Option<u64>, unlocked_ids: Option<Vec<String>>, egg_count: u64) -> LevelProgressFfi {
    let p = pt::resolve_level_points(level, server_points, unlocked_ids.as_deref(), egg_count);
    let m = pt::level_progress(level, p);
    LevelProgressFfi {
        to_go: m.remaining.map(|n| format!("{n} point{} to go", if n == 1 { "" } else { "s" })),
        level: m.level, points: m.points, max: m.max, next_points: m.next_points, fraction: m.fraction, line: m.line, how: pt::level_points_how(),
    }
}
