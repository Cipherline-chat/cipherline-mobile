//! FFI for the social-activity lane (docs/handoff/social-activity.md): friends' listening /
//! watching (one store in the core), the Friends activity section (Active now / Recent / today's
//! anniversaries), what a friend's game may claim, the "Right now" words, and the Activity &
//! Style pane's Spotify showcase / most-played toggle. Logic in `cl_sync::friend_activity`; this
//! file maps types and precomputes the words so Android and iOS show the same. Own file so it
//! merges cleanly.
use cl_sync::friend_activity as fa;

use cl_net::reqwest::Method as M;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct ListeningFfi {
    pub user_id: String,
    /// `listening` | `watching`.
    pub kind: String,
    pub source: String,
    /// "Spotify", "YouTube", … (None for a browser / other player).
    pub source_label: Option<String>,
    pub track: String,
    pub artist: String,
    /// "Listening to" / "Watching".
    pub label: String,
    /// "Listening to <track>" — the one-line status (friend rows, conversation rows).
    pub line: String,
    /// Desktop `listeningDetail`: "Artist — Album" / "Channel · YouTube".
    pub detail: String,
    /// The profile row's detail: "by Artist on Spotify" (watching: as `detail`).
    pub profile_detail: String,
    pub started_at_ms: i64,
    pub duration_ms: Option<i64>,
    pub ends_at_ms: i64,
    /// The server-picked cover (`listening_art(user_id, art_ref)`); None = the platform logo.
    pub art_ref: Option<String>,
    /// The song / video link the VIEWER built (exact item or a search on that platform).
    pub link_url: Option<String>,
    pub link_label: Option<String>,
}

fn listening_ffi(user_id: String, l: fa::Listening) -> ListeningFfi {
    let link = fa::activity_link(&l);
    ListeningFfi {
        user_id,
        source_label: fa::source_label(&l.source).map(str::to_owned),
        label: l.label().into(),
        line: format!("{} {}", l.label(), l.track),
        detail: l.detail(),
        profile_detail: l.profile_detail(),
        started_at_ms: l.started_at,
        duration_ms: l.duration_ms,
        ends_at_ms: l.ends_at,
        link_url: link.as_ref().map(|k| k.url.clone()),
        link_label: link.map(|k| k.label),
        art_ref: l.art_ref,
        kind: l.kind,
        source: l.source,
        track: l.track,
        artist: l.artist,
    }
}

#[derive(uniffi::Record)]
pub struct GameRowFfi {
    /// Steam store picture refs, best first (`integration_art`); empty = the controller glyph.
    pub art_refs: Vec<String>,
    /// "on Steam" (single-store titles only).
    pub detail: Option<String>,
    pub url: Option<String>,
    pub link_label: Option<String>,
    /// `block` = the plain cube (Minecraft).
    pub glyph: Option<String>,
}

#[derive(uniffi::Record)]
pub struct FriendCallFfi {
    /// `voice` | `huddle`.
    pub kind: String,
    /// Voice: the channel id; huddle: the call id.
    pub id: String,
    pub channel_id: String,
    pub channel_name: String,
    pub server_id: String,
    pub server_name: String,
    /// Your friends in it (card order).
    pub friend_ids: Vec<String>,
    /// "sa_ana & sa_bo", "a, b +2".
    pub who: String,
    /// " and 3 others" (people who are not your friends, never you), or empty.
    pub others: String,
    pub participant_count: u32,
    /// This device is in it: "You're here", no Join.
    pub mine: bool,
}

#[derive(uniffi::Record)]
pub struct SoloCardFfi {
    pub user_id: String,
    pub username: String,
    /// `game` | `listening` | `watching`.
    pub kind: String,
    /// "Playing" / "Listening to" / "Watching".
    pub kind_label: String,
    pub title: String,
    /// Media: "Artist · Spotify" (listening) / the channel (watching); games: none.
    pub detail: Option<String>,
    /// Playing AND listening: "Listening to <track>" as a small second line.
    pub also: Option<String>,
    pub media: Option<ListeningFfi>,
    /// The spoken label (desktop's aria-label).
    pub spoken: String,
}

#[derive(uniffi::Record)]
pub struct ActivityEntryFfi {
    /// `<user>:<kind>` (stable per friend and kind).
    pub id: String,
    pub user_id: String,
    pub username: String,
    /// online | playing | listening | watching | status | avatar | renamed | high_five | new_friend
    pub kind: String,
    pub at_ms: i64,
    /// "came online", "started playing", "high-fived you ×2", …
    pub verb: String,
    /// The bold thing after the verb (game / track / video), when there is one.
    pub what: Option<String>,
    /// The second line: artist / channel (media), the status text.
    pub sub: Option<String>,
    /// Status emoji (unicode, or a `cl:` personal reference the UI may not resolve).
    pub emoji: Option<String>,
    /// "now", "4m", "2h".
    pub ago: String,
    pub spoken: String,
}

#[derive(uniffi::Record)]
pub struct AnniversaryFfi {
    pub user_id: String,
    pub username: String,
    pub years: u32,
    /// "One year" / "3 years".
    pub label: String,
}

#[derive(uniffi::Record)]
pub struct FriendActivityFfi {
    /// The friends list has loaded at least once (else: show the loading state).
    pub loaded: bool,
    pub friend_count: u32,
    pub active_count: u32,
    pub calls: Vec<FriendCallFfi>,
    pub solo: Vec<SoloCardFfi>,
    pub recent: Vec<ActivityEntryFfi>,
    pub today: Vec<AnniversaryFfi>,
}

#[derive(uniffi::Record)]
pub struct MyIntegrationsFfi {
    /// The server can read Steam stats (`STEAM_WEB_API_KEY`).
    pub steam_data: bool,
    /// The server offers the Spotify showcase.
    pub spotify_showcase: bool,
    /// Your saved showcase, as pasted-back links (open.spotify.com/<kind>/<id>).
    pub spotify_links: Vec<String>,
    pub spotify_titles: Vec<String>,
}

fn who_line(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{} & {}", names[0], names[1]),
        n => format!("{}, {} +{}", names[0], names[1], n - 2),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// What this person is listening to / watching now (friends only; expired = None).
    pub fn listening(&self, user_id: String) -> Option<ListeningFfi> {
        self.engine.listening(&user_id).map(|l| listening_ffi(user_id, l))
    }

    /// Every current record (the rows' status lines). Re-read on `Live { friend_activity:changed }`.
    pub fn listening_all(&self) -> Vec<ListeningFfi> {
        self.engine.listening_all().into_iter().map(|(id, l)| listening_ffi(id, l)).collect()
    }

    /// Re-read `GET /friends/listening` (the core also does this on every socket open).
    pub async fn seed_listening(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.seed_listening().await }).await.map_err(join)??)
    }

    /// A friend's cover for what they are listening to (image bytes), or None (draw the logo).
    pub async fn listening_art(&self, user_id: String, art_ref: String) -> Result<Option<Vec<u8>>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.listening_art(&user_id, &art_ref).await }).await.map_err(join)??)
    }

    /// The game someone's presence says they are playing (None while offline or on mobile).
    pub fn live_game(&self, user_id: String) -> Option<String> {
        let p = self.engine.presence(&user_id);
        if p.status == "offline" || p.on_mobile { None } else { p.game }
    }

    /// What a friend's game NAME may show and claim (desktop gameCatalog + gameRow).
    pub fn game_row(&self, name: String) -> GameRowFfi {
        let g = fa::game_row(&name);
        GameRowFfi { art_refs: g.art_refs, detail: g.detail, url: g.url, link_label: g.link_label, glyph: g.glyph }
    }

    /// The Friends activity section, ready to draw. `tz_offset_min` = the phone's UTC offset now
    /// (anniversaries are local days).
    pub fn friend_activity(&self, tz_offset_min: i32) -> FriendActivityFfi {
        let v = self.engine.friend_activity(tz_offset_min);
        let now = cl_net::api::now_ms();
        let name = |id: &str| v.names.get(id).cloned().unwrap_or_else(|| "Someone".into());
        let calls = v.calls.iter().map(|g| {
            let names: Vec<String> = g.user_ids.iter().map(|i| name(i)).collect();
            let others = g.call.participant_ids.len() as i64 - g.user_ids.len() as i64 - i64::from(g.call.mine);
            FriendCallFfi {
                kind: g.call.kind.clone(), id: g.call.id.clone(), channel_id: g.call.channel_id.clone(), channel_name: g.call.channel_name.clone(),
                server_id: g.call.server_id.clone(), server_name: g.call.server_name.clone(), friend_ids: g.user_ids.clone(), who: who_line(&names),
                others: if others > 0 { format!(" and {others} other{}", if others == 1 { "" } else { "s" }) } else { String::new() },
                participant_count: g.call.participant_ids.len() as u32, mine: g.call.mine,
            }
        }).collect();
        let solo = v.solo.iter().map(|c| {
            let (kind, kind_label, title, detail) = match (&c.game, &c.media) {
                (Some(gm), _) => ("game".to_owned(), "Playing".to_owned(), gm.clone(), None),
                (None, Some(m)) => {
                    let detail = [Some(m.artist.clone()), if m.kind == "listening" { fa::source_label(&m.source).map(str::to_owned) } else { None }]
                        .into_iter().flatten().collect::<Vec<_>>().join(" · ");
                    (m.kind.clone(), m.label().to_owned(), m.track.clone(), Some(detail).filter(|d| !d.is_empty()))
                }
                (None, None) => ("game".to_owned(), "Playing".to_owned(), String::new(), None),
            };
            let also = c.game.as_ref().and(c.media.as_ref()).map(|m| format!("{} {}", m.label(), m.track));
            let spoken = format!("{}, {} {}{}. Open profile", c.username, kind_label.to_lowercase(), title, detail.as_ref().map(|d| format!(", {d}")).unwrap_or_default());
            SoloCardFfi { user_id: c.user_id.clone(), username: c.username.clone(), kind, kind_label, title, detail, also, media: c.media.clone().map(|m| listening_ffi(c.user_id.clone(), m)), spoken }
        }).collect();
        let recent = v.recent.iter().map(|e| {
            let who = name(&e.user_id);
            let media = matches!(e.kind, fa::Kind::Playing | fa::Kind::Listening | fa::Kind::Watching);
            let what = if media { e.title.clone() } else { None };
            let sub = match e.kind {
                fa::Kind::Status => e.title.clone(),
                fa::Kind::Listening | fa::Kind::Watching => e.detail.clone(),
                _ => None,
            };
            let verb = fa::entry_verb(e);
            let sentence = if e.kind == fa::Kind::NewFriend { format!("You and {who} are now friends") } else {
                format!("{who} {verb}{}", e.title.as_ref().filter(|_| e.kind != fa::Kind::Renamed).map(|t| format!(" {t}")).unwrap_or_default())
            };
            ActivityEntryFfi {
                id: e.id(), user_id: e.user_id.clone(), username: who, kind: e.kind.as_str().into(), at_ms: e.at, verb, what, sub,
                emoji: if e.kind == fa::Kind::Status { e.emoji.clone() } else { None },
                ago: fa::short_ago(e.at, now), spoken: format!("{sentence}, {}. Open profile", fa::long_ago(e.at, now)),
            }
        }).collect();
        let today = v.today.iter().map(|(id, y)| AnniversaryFfi { user_id: id.clone(), username: name(id), years: *y, label: if *y == 1 { "One year".into() } else { format!("{y} years") } }).collect();
        FriendActivityFfi { loaded: v.loaded, friend_count: v.friend_count, active_count: v.active_count, calls, solo, recent, today }
    }

    /// `GET /integrations/me`: what this server offers + your Spotify showcase.
    pub async fn my_integrations(&self) -> Result<MyIntegrationsFfi, ClError> {
        let e = self.engine.clone();
        let v: serde_json::Value = self.rt.spawn(async move { e.api_raw(M::GET, "/integrations/me", None).await }).await.map_err(join)??;
        let a = v.get("available");
        let items = cl_sync::profile_tabs::read_spotify_items(v.get("spotify"));
        Ok(MyIntegrationsFfi {
            steam_data: a.and_then(|a| a.get("steam_data")).and_then(serde_json::Value::as_bool) == Some(true),
            spotify_showcase: a.and_then(|a| a.get("spotify_showcase")).and_then(serde_json::Value::as_bool) == Some(true),
            spotify_links: items.iter().map(|i| i.url.clone()).collect(),
            spotify_titles: items.into_iter().map(|i| i.title).collect(),
        })
    }

    /// `PUT /integrations/spotify` with 0-3 links (the server resolves each; its refusal names the link).
    pub async fn save_spotify_showcase(&self, links: Vec<String>) -> Result<Vec<String>, ClError> {
        let e = self.engine.clone();
        let body = serde_json::json!({ "links": links });
        let v: serde_json::Value = self.rt.spawn(async move { e.api_raw(M::PUT, "/integrations/spotify", Some(&body)).await }).await.map_err(join)??;
        Ok(cl_sync::profile_tabs::read_spotify_items(v.get("spotify")).into_iter().map(|i| i.title).collect())
    }

    /// Desktop `parseSpotifyLink` (instant feedback; the server decides): a playlist / album link?
    pub fn is_spotify_link(&self, raw: String) -> bool {
        fa::parse_spotify_link(&raw).is_some()
    }

    /// "Show my most played games to friends" (account-wide, rides the achievements slot; a tie
    /// resolves to OFF). Off also deletes what was published (`DELETE /most-played/me`).
    pub async fn set_most_played(&self, on: bool) -> Result<(), ClError> {
        self.engine.ach_set_most_played(on);
        if !on {
            let e = self.engine.clone();
            let _: serde_json::Value = self.rt.spawn(async move { e.api_raw(M::DELETE, "/most-played/me", None).await }).await.map_err(join)??;
        }
        Ok(())
    }

    /// `PUT /steam/stats {show}`: show (default) or hide your Steam stats on your profile.
    pub async fn set_steam_stats_shown(&self, show: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        let body = serde_json::json!({ "show": show });
        let _: serde_json::Value = self.rt.spawn(async move { e.api_raw(M::PUT, "/steam/stats", Some(&body)).await }).await.map_err(join)??;
        Ok(())
    }
}
