//! FFI for server calls (docs/handoff/srv-calls.md): Calls ("huddle") channels, voice-channel
//! moderation, the rail badge and Home "Happening now". A separate file so it merges cleanly.
//!
//! Key rule (unchanged from voice channels): a Calls call's room key is
//! `voice_key_gate(huddle_id, …)` — derived from the Calls CHANNEL's Sender Key, never the call id.
//! Connect LiveKit only on `connect == true`.
use cl_sync::calls::presence;

use super::{gate_ffi, join, key_ffi, voice_member_ffi, CallKeyFfi, ClEngine, ClError, VoiceMemberFfi};

#[derive(uniffi::Record)]
pub struct HuddleCallFfi {
    pub call_id: String,
    pub huddle_id: String,
    pub server_id: Option<String>,
    pub name: String,
    pub spawner_user_id: String,
    pub spawned_at_ms: Option<i64>,
    pub members: Vec<VoiceMemberFfi>,
}

#[derive(uniffi::Record)]
pub struct HuddleSessionFfi {
    pub call_id: String,
    pub huddle_id: String,
    pub server_id: Option<String>,
    pub name: String,
    pub spawner_user_id: String,
    pub livekit_url: String,
    pub livekit_token: String,
    /// Moved in as a guest (no channel key on native: the gate stays blocked).
    pub guest: bool,
    /// None = wait on `voice_key_gate(huddle_id, …)`; NEVER connect without a key.
    pub key: Option<CallKeyFfi>,
}

#[derive(uniffi::Record)]
pub struct ForceMoveFfi {
    pub huddle_id: String,
    pub call_id: String,
    pub call_name: String,
    pub livekit_url: String,
    pub livekit_token: String,
    pub moved_by: String,
    pub from_call_id: Option<String>,
    pub server_id: Option<String>,
    pub guest: bool,
    pub notice: Option<String>,
}

#[derive(uniffi::Record)]
pub struct HuddleJoinedFfi {
    pub huddle_id: String,
    pub call_id: String,
}

#[derive(uniffi::Record)]
pub struct ServerCallPresenceFfi {
    pub server_id: String,
    pub channel_ids: Vec<String>,
    pub user_ids: Vec<String>,
}

/// One Home "Happening now" row. `kind`: `voice` (join by `channel_id`) | `huddle` (join by `call_id`).
#[derive(uniffi::Record)]
pub struct HappeningNowFfi {
    pub kind: String,
    pub server_id: String,
    pub server_name: String,
    pub channel_id: String,
    pub channel_name: String,
    pub call_id: Option<String>,
    /// The call's name (Calls) or the channel's name (voice).
    pub title: String,
    pub started_at_ms: Option<i64>,
    pub members: Vec<VoiceMemberFfi>,
    /// This device is in it (desktop `isLocalCallRow`): show "Return", not Join.
    pub mine: bool,
}

/// What the UI offers in a Calls / voice channel (UX mirror; the server decides every action).
#[derive(uniffi::Record)]
pub struct CallsChannelInfoFfi {
    pub kind: String,
    pub can_join: bool,
    pub can_start: bool,
    /// May join running calls but not start one: show the start affordance disabled with
    /// `start_denied_message`.
    pub join_only: bool,
    pub at_call_limit: bool,
    pub max_calls: Option<u32>,
    pub active_calls: u32,
    pub people: u32,
    /// "2 calls · 5 in voice" / "Tap to start a call" / "No call running · you can't start one here".
    pub status_line: String,
    pub start_denied_message: String,
    pub limit_message: String,
    pub can_manage_members: bool,
    pub can_moderate_media: bool,
    pub can_manage_channel: bool,
    /// Paid + VIDEO bit (free tier is audio-only; the token enforces it).
    pub can_video: bool,
    pub can_screen_share: bool,
    pub video_locked_copy: String,
    /// Calls channels: people allowed in one call (`None` = unlimited) — "X/Y in call".
    pub member_limit: Option<u32>,
    /// "End call when the starter leaves" is on for this channel.
    pub ends_when_starter_leaves: bool,
    /// SPEAK (or not loaded). Without it you join to listen: the token has no mic grant.
    pub can_speak: bool,
    /// "You don't have permission to speak in this channel".
    pub speak_denied_message: String,
    pub call_names_locked: bool,
    pub starter_can_rename: bool,
}

/// One call card's lines and offers (desktop HuddleCallCard + its More menu).
#[derive(uniffi::Record)]
pub struct HuddleCallCardFfi {
    /// "3 in call" / "3/5 in call", + " · you started this".
    pub count_line: String,
    /// "This call ends when Ann leaves" / "Ends for everyone when you leave"; None = setting off.
    pub ends_note: Option<String>,
    pub can_rename: bool,
    /// The starter or MANAGE_CHANNELS may end it for everyone (server `destroyCall`).
    pub can_end: bool,
    /// At the member limit: the server refuses a join.
    pub full: bool,
    pub full_message: String,
}

#[derive(uniffi::Record)]
pub struct VoiceModerationFfi {
    pub user_id: String,
    pub muted_until_ms: i64,
    pub deafened_until_ms: i64,
}

pub(super) fn force_move_ffi(m: cl_sync::calls::ForceMove) -> ForceMoveFfi {
    ForceMoveFfi { huddle_id: m.huddle_id, call_id: m.call_id, call_name: m.call_name, livekit_url: m.livekit_url, livekit_token: m.livekit_token, moved_by: m.moved_by, from_call_id: m.from_call_id, server_id: m.server_id, guest: m.guest, notice: m.notice }
}

fn call_ffi(c: cl_sync::calls::HuddleCall) -> HuddleCallFfi {
    HuddleCallFfi { call_id: c.call_id, huddle_id: c.huddle_id, server_id: c.server_id, name: c.name, spawner_user_id: c.spawner_user_id, spawned_at_ms: c.spawned_at_ms, members: c.members.into_iter().map(voice_member_ffi).collect() }
}

fn session_ffi(s: cl_sync::calls::HuddleSession) -> HuddleSessionFfi {
    HuddleSessionFfi { call_id: s.call_id, huddle_id: s.huddle_id, server_id: s.server_id, name: s.name, spawner_user_id: s.spawner_user_id, livekit_url: s.livekit_url, livekit_token: s.livekit_token, guest: s.guest, key: s.key.map(key_ffi) }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The calls running in a Calls channel (only ones somebody is in; spawn order). Re-read on
    /// `VoiceStateChanged { channel_id: huddle_id | None }`.
    pub fn huddle_calls(&self, huddle_id: String) -> Vec<HuddleCallFfi> {
        self.engine.huddle_calls(&huddle_id).into_iter().map(call_ffi).collect()
    }

    pub fn all_huddle_calls(&self) -> Vec<HuddleCallFfi> {
        self.engine.all_huddle_calls().into_iter().map(call_ffi).collect()
    }

    pub fn joined_huddle_call(&self) -> Option<HuddleJoinedFfi> {
        self.engine.joined_huddle_call().map(|(huddle_id, call_id)| HuddleJoinedFfi { huddle_id, call_id })
    }

    pub async fn huddle_refresh(&self, huddle_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.refresh_huddle_calls(&huddle_id).await }).await.map_err(join)??)
    }

    /// Re-read one server's live calls (voice channels + every Calls channel). Call when its
    /// channel list opens; the cross-server seed already runs on every (re)connect + every 5 min.
    pub async fn server_calls_refresh(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.refresh_server_calls(&server_id).await }).await.map_err(join)??)
    }

    /// Start a new call in a Calls channel and join it.
    pub async fn huddle_spawn(&self, huddle_id: String) -> Result<HuddleSessionFfi, ClError> {
        let e = self.engine.clone();
        Ok(session_ffi(self.rt.spawn(async move { e.spawn_huddle_call(&huddle_id).await }).await.map_err(join)??))
    }

    /// Join a running call.
    pub async fn huddle_join(&self, call_id: String) -> Result<HuddleSessionFfi, ClError> {
        let e = self.engine.clone();
        Ok(session_ffi(self.rt.spawn(async move { e.join_huddle_call(&call_id).await }).await.map_err(join)??))
    }

    /// Leave a call. `deliberate` = the person pressed Leave (or switched calls).
    pub async fn huddle_leave(&self, call_id: String, deliberate: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.leave_huddle_call(&call_id, deliberate).await }).await.map_err(join)??)
    }

    pub async fn huddle_rename(&self, call_id: String, name: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.rename_huddle_call(&call_id, &name).await }).await.map_err(join)??)
    }

    pub async fn huddle_end(&self, call_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.end_huddle_call(&call_id).await }).await.map_err(join)??)
    }

    /// Move a member into a running call (`to_call_id`) or, with `to_huddle_id`, into a new call
    /// in a Calls channel with none running. MANAGE_CALL_MEMBERS.
    pub async fn call_move_member(&self, user_id: String, to_call_id: Option<String>, to_huddle_id: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move {
            match (to_call_id, to_huddle_id) {
                (Some(c), _) => e.move_call_member(&c, &user_id).await,
                (None, Some(h)) => e.move_call_member_new(&h, &user_id).await,
                _ => Err(cl_sync::SyncError::State("Nowhere to move them.".into())),
            }
        }).await.map_err(join)??)
    }

    /// Disconnect a member: a Calls call by `call_id`, a legacy voice channel by `channel_id`.
    pub async fn call_disconnect_member(&self, user_id: String, call_id: Option<String>, channel_id: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.disconnect_call_member(call_id.as_deref(), channel_id.as_deref(), &user_id).await }).await.map_err(join)??)
    }

    /// Live server mutes / deafens in a server (MODERATE_CALL_MEDIA).
    pub async fn voice_moderation_refresh(&self, server_id: String) -> Result<Vec<VoiceModerationFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.refresh_voice_moderation(&server_id).await }).await.map_err(join)??;
        Ok(v.into_iter().map(|m| VoiceModerationFfi { user_id: m.user_id, muted_until_ms: m.muted_until_ms, deafened_until_ms: m.deafened_until_ms }).collect())
    }

    pub fn voice_moderation_of(&self, server_id: String, user_id: String) -> Option<VoiceModerationFfi> {
        self.engine.voice_moderation_of(&server_id, &user_id).map(|m| VoiceModerationFfi { user_id: m.user_id, muted_until_ms: m.muted_until_ms, deafened_until_ms: m.deafened_until_ms })
    }

    /// `track_type`: audio (server mute) | deafen | video | screenshare. `room_name`: the call id
    /// (Calls) or session id (voice); omit only to REMOVE a restriction from someone out of voice.
    pub async fn server_call_mute(&self, server_id: String, user_id: String, track_type: String, muted: bool, room_name: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.server_call_mute(&server_id, &user_id, &track_type, muted, room_name.as_deref()).await }).await.map_err(join)??)
    }

    /// The rail's live-call badge, per server.
    pub fn server_call_presence(&self) -> Vec<ServerCallPresenceFfi> {
        self.engine.server_call_presence().into_iter().map(|p| ServerCallPresenceFfi { server_id: p.server_id, channel_ids: p.channel_ids, user_ids: p.user_ids }).collect()
    }

    /// Home "Happening now": every live call you can see, across servers (newest first).
    pub fn happening_now(&self) -> Vec<HappeningNowFfi> {
        let e = &self.engine;
        let servers = e.servers().unwrap_or_default();
        let server_name = |sid: &str| servers.iter().find(|s| s.server_id == sid).map(|s| s.name.clone()).unwrap_or_default();
        let channel_name = |sid: &str, cid: &str| e.server_layout(sid).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == cid)).map(|c| c.name).unwrap_or_default();
        let voice_joined = e.joined_voice_channel();
        let huddle_joined = e.joined_huddle_call().map(|(_, c)| c);
        let mut out = Vec::new();
        for p in e.voice_presence() {
            let Some(sid) = p.server_id.clone().or_else(|| e.server_of_channel(&p.channel_id)) else { continue };
            let row = presence::HomeCallRow::Voice { channel_id: p.channel_id.clone() };
            let cname = channel_name(&sid, &p.channel_id);
            out.push(HappeningNowFfi {
                kind: "voice".into(), server_name: server_name(&sid), channel_name: cname.clone(), title: cname,
                mine: presence::is_local_call_row(&row, voice_joined.as_deref(), huddle_joined.as_deref()),
                server_id: sid, channel_id: p.channel_id, call_id: None, started_at_ms: None,
                members: p.members.into_iter().map(voice_member_ffi).collect(),
            });
        }
        for c in e.all_huddle_calls() {
            let Some(sid) = c.server_id.clone().or_else(|| e.server_of_channel(&c.huddle_id)) else { continue };
            let row = presence::HomeCallRow::Huddle { call_id: c.call_id.clone(), channel_id: c.huddle_id.clone() };
            let cname = channel_name(&sid, &c.huddle_id);
            out.push(HappeningNowFfi {
                kind: "huddle".into(), server_name: server_name(&sid), title: if c.name.is_empty() { cname.clone() } else { c.name.clone() }, channel_name: cname,
                mine: presence::is_local_call_row(&row, voice_joined.as_deref(), huddle_joined.as_deref()),
                server_id: sid, channel_id: c.huddle_id, call_id: Some(c.call_id), started_at_ms: c.spawned_at_ms,
                members: c.members.into_iter().map(voice_member_ffi).collect(),
            });
        }
        out.sort_by(|a, b| b.started_at_ms.cmp(&a.started_at_ms));
        out
    }

    /// What to offer for a Calls / voice channel row (and in the call panel).
    pub fn calls_channel_info(&self, server_id: String, channel_id: String) -> Option<CallsChannelInfoFfi> {
        let ch = self.engine.server_layout(&server_id)?.channels.into_iter().find(|c| c.channel_id == channel_id)?;
        let perms = presence::perm_bits(&ch.my_permissions);
        let p = perms.unwrap_or(0);
        let calls = self.engine.huddle_calls(&channel_id);
        let active = calls.len() as u32;
        let people = if ch.kind == "huddle" { calls.iter().map(|c| c.members.len() as u32).sum() } else { self.engine.voice_members(&channel_id).len() as u32 };
        let can_start = presence::can_start_calls_in(ch.can_start_call, perms);
        let join_only = presence::is_join_only_in(ch.can_start_call, perms);
        let paid = self.engine.is_paid();
        Some(CallsChannelInfoFfi {
            can_join: presence::can_join_calls_in(perms),
            can_start,
            join_only,
            at_call_limit: presence::is_huddle_at_call_limit(active, ch.max_calls),
            max_calls: ch.max_calls,
            active_calls: active,
            people,
            status_line: presence::huddle_status_line(active, people, ch.max_calls, join_only || !can_start),
            start_denied_message: presence::START_CALLS_DENIED_MESSAGE.into(),
            limit_message: presence::call_limit_message(active, ch.max_calls),
            can_manage_members: presence::has_manage_call_members(p),
            can_moderate_media: presence::has_moderate_call_media(p),
            can_manage_channel: p & (presence::bits::MANAGE_CHANNELS | presence::bits::ADMINISTRATOR) != 0,
            can_video: presence::can_publish_video(paid, perms, false),
            can_screen_share: presence::can_publish_video(paid, perms, true),
            video_locked_copy: presence::video_locked_copy(false).into(),
            member_limit: ch.member_limit,
            ends_when_starter_leaves: ch.end_call_when_starter_leaves,
            can_speak: presence::can_speak_in(perms),
            speak_denied_message: presence::SPEAK_DENIED_MESSAGE.into(),
            call_names_locked: ch.call_names_locked,
            starter_can_rename: ch.starter_can_rename,
            kind: ch.kind,
        })
    }

    /// The lines and offers of one running call in a Calls channel (None = unknown call).
    pub fn huddle_call_card(&self, server_id: String, channel_id: String, call_id: String) -> Option<HuddleCallCardFfi> {
        let ch = self.engine.server_layout(&server_id)?.channels.into_iter().find(|c| c.channel_id == channel_id)?;
        let call = self.engine.huddle_calls(&channel_id).into_iter().find(|c| c.call_id == call_id)?;
        let me = self.engine.user_id();
        let p = presence::perm_bits(&ch.my_permissions).unwrap_or(0);
        let manage = p & (presence::bits::MANAGE_CHANNELS | presence::bits::ADMINISTRATOR) != 0;
        let starter = me.as_deref() == Some(call.spawner_user_id.as_str());
        let people = call.members.len() as u32;
        let starter_name = call.members.iter().find(|m| m.user_id == call.spawner_user_id).and_then(|m| m.name.clone());
        Some(HuddleCallCardFfi {
            count_line: presence::call_count_line(people, ch.member_limit, starter),
            ends_note: presence::ends_when_notice(ch.end_call_when_starter_leaves, starter, starter_name.as_deref()),
            can_rename: presence::can_rename_call(ch.call_names_locked, ch.starter_can_rename, starter, manage),
            can_end: starter || manage,
            full: presence::is_call_full(people, ch.member_limit),
            full_message: ch.member_limit.map(presence::member_limit_message).unwrap_or_default(),
        })
    }

    /// The Calls-channel key gate (same as `voice_key_gate`, named for the huddle path): pass the
    /// HUDDLE channel id.
    pub fn huddle_key_gate(&self, huddle_id: String, waiting_since_ms: Option<i64>) -> super::CallKeyGateFfi {
        gate_ffi(self.engine.voice_key_gate(&huddle_id, waiting_since_ms))
    }
}

/// Desktop disconnect confirmation: [title, message, confirm label].
#[uniffi::export]
pub fn call_disconnect_copy(name: String) -> Vec<String> {
    let (a, b, c) = presence::disconnect_confirm_copy(&name);
    vec![a, b, c]
}

/// "Server muted · 23 h left" (`deafen` = the deafen badge).
#[uniffi::export]
pub fn describe_voice_moderation(deafen: bool, until_ms: Option<i64>, now_ms: i64) -> String {
    presence::describe_voice_moderation(deafen, until_ms, now_ms)
}

/// Desktop locked-video tooltip (free tier).
#[uniffi::export]
pub fn call_video_locked_copy(screen: bool) -> String {
    presence::video_locked_copy(screen).into()
}
