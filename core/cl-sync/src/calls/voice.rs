//! Server voice channels — desktop `VoiceChannelService` client side: join / leave, the roster of
//! who is in which channel (seeded once at boot / on reconnect, then live on `channel:voice_state`
//! and `call:media_state`), and the channel-derived media key (`utils/voiceChannelKey.ts`,
//! `hooks/useCallsChannelKey.ts`).
use std::collections::HashMap;

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use super::gate::{self, CallKeyGate};
use super::{CallKeyInfo};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

/// Somebody in a voice channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceMember {
    pub user_id: String,
    /// Their display name (server nickname wins), once the server has told us.
    pub name: Option<String>,
    pub avatar_id: Option<String>,
    pub camera: bool,
    pub screen_share: bool,
    pub muted: bool,
    pub deafened: bool,
    /// Moderator state, overlaid by the server — never client-reported.
    pub server_muted: bool,
    pub server_deafened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceChannelPresence {
    pub server_id: Option<String>,
    pub channel_id: String,
    pub members: Vec<VoiceMember>,
}

#[derive(Debug, Clone)]
pub struct VoiceSession {
    pub channel_id: String,
    /// The channel's call session id (what `call:media_state` calls `call_id`).
    pub session_id: String,
    pub livekit_url: String,
    pub livekit_token: String,
    /// The channel-derived media key, if this device already holds the channel key. `None` = the
    /// UI must wait on [`Engine::voice_key_gate`] (the key arrives with `ChannelKeysChanged`).
    pub key: Option<CallKeyInfo>,
}

#[derive(Default)]
pub(crate) struct VoiceState {
    pub channels: HashMap<String, VoiceChannelPresence>,
    pub names: HashMap<String, (String, Option<String>)>,
    pub joined: Option<String>,
    pub last_good: HashMap<String, (String, i64)>,
}

fn flag(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool) == Some(true)
}

pub(crate) fn member_from(user_id: &str, media: Option<&Value>, names: &HashMap<String, (String, Option<String>)>) -> VoiceMember {
    let n = names.get(user_id);
    VoiceMember {
        user_id: user_id.to_owned(),
        name: n.map(|n| n.0.clone()),
        avatar_id: n.and_then(|n| n.1.clone()),
        camera: media.is_some_and(|m| flag(m, "camera")),
        screen_share: media.is_some_and(|m| flag(m, "screen_share")),
        muted: media.is_some_and(|m| flag(m, "muted")),
        deafened: media.is_some_and(|m| flag(m, "deafened")),
        server_muted: media.is_some_and(|m| flag(m, "server_muted")),
        server_deafened: media.is_some_and(|m| flag(m, "server_deafened")),
    }
}

fn channel_entry(v: &Value, server_id: Option<&str>, names: &HashMap<String, (String, Option<String>)>) -> Option<VoiceChannelPresence> {
    let channel_id = v.get("channel_id").and_then(Value::as_str)?.to_owned();
    let media = v.get("media");
    let members: Vec<VoiceMember> = v.get("participants").and_then(Value::as_array)?
        .iter().filter_map(Value::as_str)
        .map(|u| member_from(u, media.and_then(|m| m.get(u)), names))
        .collect();
    (!members.is_empty()).then_some(VoiceChannelPresence { server_id: server_id.map(str::to_owned), channel_id, members })
}

impl Engine {
    /// The channel's current media key (the newest channel epoch this device holds), derived like
    /// desktop `deriveVoiceChannelKey`. `None` until the channel key has been delivered.
    pub fn voice_key(&self, channel_id: &str) -> Option<CallKeyInfo> {
        let kr = self.keyring(channel_id);
        let Some(epoch) = kr.latest_epoch(channel_id) else { return self.guest_voice_key(channel_id) };
        let sender_key = kr.key(channel_id, epoch)?;
        let derived = cl_crypto::kdf::voice_channel_key(&sender_key, channel_id, epoch).ok()?;
        let info = CallKeyInfo { key_b64: cl_crypto::encoding::b64(derived.as_ref()), epoch: epoch as i64, ring_index: gate::ring_index_for_epoch(epoch as i64), rotates_at_ms: None };
        self.calls.lock().unwrap().voice.last_good.insert(channel_id.to_owned(), (info.key_b64.clone(), info.epoch));
        Some(info)
    }

    /// The fail-closed gate for a voice-channel room: connect only on `Connect`. Re-ask when
    /// `ChannelKeysChanged` names this channel. A previously derived key keeps the room up while
    /// the channel key is briefly unavailable (`degraded` after 15 s).
    pub fn voice_key_gate(&self, channel_id: &str, waiting_since_ms: Option<i64>) -> CallKeyGate {
        let ready = self.voice_key(channel_id).map(|k| (k.key_b64, k.epoch));
        let last_good = self.calls.lock().unwrap().voice.last_good.get(channel_id).cloned();
        gate::resolve_channel_gate(ready, last_good, waiting_since_ms, now_ms())
    }

    /// `POST /channels/:cid/join_voice`.
    pub async fn join_voice(&self, channel_id: &str) -> Result<VoiceSession> {
        let res: Value = self.api.request(Method::POST, &format!("/channels/{channel_id}/join_voice"), Some(&json!({})), true).await?;
        let s = |k: &str| res.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let (session_id, livekit_url, livekit_token) = (s("session_id"), s("livekit_url"), s("livekit_token"));
        if livekit_url.is_empty() || livekit_token.is_empty() {
            return Err(SyncError::State("The server did not return a LiveKit connection.".into()));
        }
        self.calls.lock().unwrap().voice.joined = Some(channel_id.to_owned());
        {
            let e = self.arc();
            let ch = channel_id.to_owned();
            tokio::spawn(async move { e.ensure_calls_channel_key(&ch).await });
        }
        Ok(VoiceSession { channel_id: channel_id.into(), session_id, livekit_url, livekit_token, key: self.voice_key(channel_id) })
    }

    /// `POST /channels/:cid/leave_voice`. Only the voice channel THIS device is in can be left (see
    /// `leave_huddle_call`: the request names this device, so a stale leave would drop the other one).
    pub async fn leave_voice(&self, channel_id: &str) -> Result<()> {
        {
            let mut st = self.calls.lock().unwrap();
            if st.voice.joined.as_deref() != Some(channel_id) {
                return Ok(());
            }
            st.voice.joined = None;
            st.voice.last_good.remove(channel_id);
        }
        let _: Value = self.api.request(Method::POST, &format!("/channels/{channel_id}/leave_voice"), Some(&json!({})), true).await?;
        Ok(())
    }

    /// The voice channel this device is in.
    pub fn joined_voice_channel(&self) -> Option<String> {
        self.calls.lock().unwrap().voice.joined.clone()
    }

    /// The user's own camera / screen-share / mute / deafen state, so everyone else's roster shows
    /// it (`call:media_report`; the server overlays moderator state and ignores anything for a
    /// call you are not in). Pass the channel id for a voice channel.
    pub fn report_call_media(&self, channel_id: Option<&str>, call_id: Option<&str>, camera: bool, screen_share: bool, muted: bool, deafened: bool) {
        let mut body = json!({ "camera": camera, "screen_share": screen_share, "muted": muted, "deafened": deafened });
        if let Some(c) = channel_id { body["channel_id"] = c.into(); }
        if let Some(c) = call_id { body["call_id"] = c.into(); }
        if let Some(g) = self.gateway.lock().unwrap().as_ref() {
            g.send("call:media_report", body);
        }
    }

    /// `GET /v1/voice-participants` — who is in a voice channel in EVERY server you belong to.
    /// Seed once at boot and on reconnect (`Connection(Open)`), then stay live on events; a
    /// server whose only call is in a channel you cannot see is omitted by the server.
    pub async fn refresh_voice_participants(&self) -> Result<()> {
        let v: Value = self.api.request(Method::GET, "/voice-participants", None::<&()>, true).await?;
        let mut channels: HashMap<String, VoiceChannelPresence> = HashMap::new();
        let mut names: HashMap<String, (String, Option<String>)> = HashMap::new();
        let mut huddles: HashMap<String, Vec<super::huddle::HuddleCall>> = HashMap::new();
        for server in v.as_array().into_iter().flatten() {
            let sid = server.get("server_id").and_then(Value::as_str);
            for u in server.get("users").and_then(Value::as_array).into_iter().flatten() {
                if let Some(id) = u.get("user_id").and_then(Value::as_str) {
                    names.insert(id.to_owned(), (u.get("name").and_then(Value::as_str).unwrap_or("").to_owned(), u.get("avatar_url").and_then(Value::as_str).map(str::to_owned)));
                }
            }
            let names_ref = names.clone();
            for c in server.get("channels").and_then(Value::as_array).into_iter().flatten() {
                if let Some(p) = channel_entry(c, sid, &names_ref) {
                    channels.insert(p.channel_id.clone(), p);
                }
            }
            // Calls ("huddle") channels — the kind every server actually has.
            Self::seed_huddles(server, sid, &names_ref, &mut huddles);
        }
        {
            let mut st = self.calls.lock().unwrap();
            st.voice.names.extend(names);
            st.voice.channels = channels;
            // A moved-in guest's own call is invisible to the seed (its channel is): carry it over.
            if let Some((hid, cid)) = st.huddle.joined.clone() {
                if st.huddle.guest.is_guest_of(&cid) && !huddles.get(&hid).is_some_and(|v| v.iter().any(|c| c.call_id == cid)) {
                    if let Some(row) = st.huddle.calls.get(&hid).and_then(|v| v.iter().find(|c| c.call_id == cid)).cloned() {
                        huddles.entry(hid).or_default().push(row);
                    }
                }
            }
            st.huddle.calls = huddles;
        }
        self.ensure_presence_reconcile();
        self.emit(EngineEvent::VoiceStateChanged { channel_id: None });
        Ok(())
    }

    /// `GET /v1/servers/:id/voice-participants` — the re-seed of one server.
    pub async fn refresh_server_voice(&self, server_id: &str) -> Result<()> {
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/voice-participants"), None::<&()>, true).await?;
        {
            let mut st = self.calls.lock().unwrap();
            let names = st.voice.names.clone();
            st.voice.channels.retain(|_, p| p.server_id.as_deref() != Some(server_id));
            for c in v.as_array().into_iter().flatten() {
                if let Some(p) = channel_entry(c, Some(server_id), &names) {
                    st.voice.channels.insert(p.channel_id.clone(), p);
                }
            }
        }
        self.emit(EngineEvent::VoiceStateChanged { channel_id: None });
        Ok(())
    }

    /// Everyone currently in a voice channel the server told us about (all servers).
    pub fn voice_presence(&self) -> Vec<VoiceChannelPresence> {
        let mut v: Vec<_> = self.calls.lock().unwrap().voice.channels.values().cloned().collect();
        v.sort_by(|a, b| a.channel_id.cmp(&b.channel_id));
        v
    }

    pub fn voice_members(&self, channel_id: &str) -> Vec<VoiceMember> {
        self.calls.lock().unwrap().voice.channels.get(channel_id).map(|p| p.members.clone()).unwrap_or_default()
    }

    /// `channel:voice_state {channel_id, user_id, action: join|leave, display_name?, avatar_url?}`.
    pub(crate) fn on_voice_state(&self, data: &Value) {
        let (Some(channel_id), Some(user_id), Some(action)) = (
            data.get("channel_id").and_then(Value::as_str),
            data.get("user_id").and_then(Value::as_str),
            data.get("action").and_then(Value::as_str),
        ) else { return };
        let server_id = self.server_of_channel(channel_id);
        {
            let mut st = self.calls.lock().unwrap();
            if let Some(name) = data.get("display_name").and_then(Value::as_str) {
                st.voice.names.insert(user_id.to_owned(), (name.to_owned(), data.get("avatar_url").and_then(Value::as_str).map(str::to_owned)));
            }
            match action {
                "join" => {
                    let m = member_from(user_id, None, &st.voice.names);
                    let p = st.voice.channels.entry(channel_id.to_owned()).or_insert_with(|| VoiceChannelPresence { server_id: server_id.clone(), channel_id: channel_id.to_owned(), members: vec![] });
                    if p.server_id.is_none() { p.server_id = server_id; }
                    // A (re)join starts with nothing on.
                    p.members.retain(|x| x.user_id != user_id);
                    p.members.push(m);
                }
                "leave" => {
                    if let Some(p) = st.voice.channels.get_mut(channel_id) {
                        p.members.retain(|x| x.user_id != user_id);
                        if p.members.is_empty() {
                            st.voice.channels.remove(channel_id);
                        }
                    }
                }
                _ => return,
            }
        }
        self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(channel_id.to_owned()) });
    }

    /// `call:media_state {channel_id, call_id, user_id, camera, screen_share, muted, deafened, server_muted?, server_deafened?}`.
    pub(crate) fn on_voice_media_state(&self, data: &Value) {
        let (Some(channel_id), Some(user_id)) = (data.get("channel_id").and_then(Value::as_str), data.get("user_id").and_then(Value::as_str)) else { return };
        // A Calls call (`call_id` = the call; `channel_id` = its Calls channel).
        if !self.apply_huddle_media(data) {
            let mut st = self.calls.lock().unwrap();
            if let Some(m) = st.voice.channels.get_mut(channel_id).and_then(|p| p.members.iter_mut().find(|m| m.user_id == user_id)) {
                m.camera = flag(data, "camera");
                m.screen_share = flag(data, "screen_share");
                m.muted = flag(data, "muted");
                m.deafened = flag(data, "deafened");
                m.server_muted = flag(data, "server_muted");
                m.server_deafened = flag(data, "server_deafened");
            }
        }
        self.emit(EngineEvent::CallMediaState {
            channel_id: channel_id.to_owned(),
            call_id: data.get("call_id").and_then(Value::as_str).map(str::to_owned),
            user_id: user_id.to_owned(),
            camera: flag(data, "camera"),
            screen_share: flag(data, "screen_share"),
            muted: flag(data, "muted"),
            deafened: flag(data, "deafened"),
            server_muted: flag(data, "server_muted"),
            server_deafened: flag(data, "server_deafened"),
        });
    }
}
