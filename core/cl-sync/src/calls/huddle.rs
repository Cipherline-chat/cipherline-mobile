//! "Calls" channels (DB `kind = 'huddle'`) — desktop's default server voice type
//! (`hooks/useServers.ts` huddle half, `Dashboard.handleSpawnHuddleCall` / `handleJoinExistingHuddleCall`
//! / `handleLeaveHuddleCall`, `useRealtime.ts` `huddle:*`, API `servers/huddles.controller.ts`).
//!
//! A Calls channel is a permission template: any member with START_CALLS spawns a *call* under it
//! (`POST /huddles/:hid/calls`), several can run at once (`max_calls`), and anyone with CONNECT
//! joins a running one (`POST /huddles/calls/:cid/join`).
//!
//! **The media key** is NOT the DM `call_key` flow. Desktop (`useCallsChannelKey.ts`) derives it
//! from the Calls channel's own Sender Key: `HKDF(senderKey, info = "cipherline/voice-key/v1/
//! <huddle channel id>/<epoch>")` — exactly what [`Engine::voice_key`] already does for any
//! channel id. So a huddle call's gate is [`Engine::voice_key_gate`] with the **huddle channel
//! id** (never the call id), fail closed. [`Engine::ensure_calls_channel_key`] is desktop's
//! `ensureChannelKeyBootstrap` for the call paths: mint epoch 1 on a channel nobody ever keyed,
//! else pull / request what this device is missing.
//!
//! Moved-in *guests* (`huddle:guest_key*`, a moderator moving you into a call whose channel you
//! cannot see) live in `guest.rs`: the room key arrives from a key holder as an E2EE envelope and
//! feeds the same `voice_key_gate` a member's derived key does.
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use cl_net::reqwest::Method;
use serde_json::{json, Value};

use super::voice::{member_from, VoiceMember};
use super::{presence, CallKeyInfo};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

/// One call running under a Calls channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuddleCall {
    pub call_id: String,
    /// The Calls channel it runs under.
    pub huddle_id: String,
    pub server_id: Option<String>,
    pub name: String,
    pub spawner_user_id: String,
    pub spawned_at_ms: Option<i64>,
    /// Who is in it (with their camera / screen / mute / deafen flags and moderator state).
    pub members: Vec<VoiceMember>,
}

/// What a spawn / join gives the UI to build the room.
#[derive(Debug, Clone)]
pub struct HuddleSession {
    pub call_id: String,
    pub huddle_id: String,
    pub server_id: Option<String>,
    pub name: String,
    pub spawner_user_id: String,
    pub livekit_url: String,
    pub livekit_token: String,
    /// Moved in as a guest of a call whose channel you cannot see (no channel key: the gate
    /// stays blocked — guests are not supported on native yet).
    pub guest: bool,
    /// The room key, if this device already holds the channel key. `None` = wait on
    /// `voice_key_gate(huddle_id, …)`; NEVER connect without it.
    pub key: Option<CallKeyInfo>,
}

/// `huddle:force_move` addressed to this device (it is in the source call).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceMove {
    pub huddle_id: String,
    pub call_id: String,
    pub call_name: String,
    pub livekit_url: String,
    pub livekit_token: String,
    pub moved_by: String,
    pub from_call_id: Option<String>,
    pub server_id: Option<String>,
    pub guest: bool,
    /// Desktop's toast (`announceForceMove`), or None when you moved yourself.
    pub notice: Option<String>,
}

/// One live server mute / deafen (`GET /servers/:sid/voice-moderation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceModeration {
    pub user_id: String,
    /// Epoch ms the server mute lapses (0 = not muted).
    pub muted_until_ms: i64,
    pub deafened_until_ms: i64,
}

#[derive(Default)]
pub(crate) struct HuddleState {
    /// huddle channel id → its calls (spawn order).
    pub calls: HashMap<String, Vec<HuddleCall>>,
    /// (huddle id, call id) this device is in.
    pub joined: Option<(String, String)>,
    pub moderation: HashMap<String, Vec<VoiceModeration>>,
    pub reconcile_running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Moved-in guest bookkeeping (`calls/guest.rs`).
    pub guest: super::guest::GuestState,
}

/// Desktop `CALLS_PRESENCE_RECONCILE_MS`: a 5-minute re-seed purely to self-heal a missed event.
pub const PRESENCE_RECONCILE_MS: u64 = 5 * 60_000;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

/// A `HuddleCallSummary` (list / seed / spawn event) → [`HuddleCall`].
pub(crate) fn parse_call(v: &Value, huddle_id: &str, server_id: Option<&str>, names: &HashMap<String, (String, Option<String>)>) -> Option<HuddleCall> {
    let call_id = s(v, "call_id")?;
    let spawner = s(v, "spawner_user_id").unwrap_or_default();
    let media = v.get("media");
    let participants: Vec<String> = match v.get("participants").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        // Older emitters: the spawner is in it (desktop `addSpawnedCall` legacy seed).
        None if !spawner.is_empty() => vec![spawner.clone()],
        None => vec![],
    };
    let mut members: Vec<VoiceMember> = Vec::new();
    for u in participants {
        if !members.iter().any(|m| m.user_id == u) {
            members.push(member_from(&u, media.and_then(|m| m.get(&u)), names));
        }
    }
    Some(HuddleCall {
        call_id,
        huddle_id: s(v, "huddle_id").unwrap_or_else(|| huddle_id.to_owned()),
        server_id: server_id.map(str::to_owned),
        name: s(v, "name").unwrap_or_default(),
        spawner_user_id: spawner,
        spawned_at_ms: s(v, "spawned_at").and_then(|t| cl_crypto::time::parse_iso_ms(&t)),
        members,
    })
}

/// Desktop wording for the errors a call action can hit.
pub(crate) fn call_err(e: cl_net::NetError) -> SyncError {
    match &e {
        cl_net::NetError::Api { status: 403, code: Some(c), .. } if c == "missing_permission" => {
            SyncError::State(format!("{}. You can still join a call someone else has started.", presence::START_CALLS_DENIED_MESSAGE))
        }
        cl_net::NetError::Api { status: 426, .. } => SyncError::State("Update Cipherline to join calls.".into()),
        cl_net::NetError::Api { status: 429, retry_after, .. } => {
            SyncError::State(format!("Slow down — wait {}s", retry_after.unwrap_or(10).max(1)))
        }
        cl_net::NetError::Api { status: 400 | 403 | 404 | 409, message, .. } if !message.is_empty() => SyncError::State(message.clone()),
        _ => SyncError::Net(e),
    }
}

impl Engine {
    fn huddle_names(&self) -> HashMap<String, (String, Option<String>)> {
        self.calls.lock().unwrap().voice.names.clone()
    }

    /// The Calls channel's layout row (kind, permissions, `can_start_call`, `max_calls`).
    fn calls_channel(&self, channel_id: &str) -> Option<crate::servers::Channel> {
        let sid = self.server_of_channel(channel_id)?;
        self.server_layout(&sid)?.channels.into_iter().find(|c| c.channel_id == channel_id)
    }

    /// The calls running under a Calls channel (only ones somebody is in; spawn order).
    pub fn huddle_calls(&self, huddle_id: &str) -> Vec<HuddleCall> {
        let mut v: Vec<HuddleCall> = self.calls.lock().unwrap().huddle.calls.get(huddle_id).cloned().unwrap_or_default();
        v.retain(|c| !c.members.is_empty());
        v.sort_by_key(|c| c.spawned_at_ms.unwrap_or(i64::MAX));
        v
    }

    /// Every running call this device knows of, across servers.
    pub fn all_huddle_calls(&self) -> Vec<HuddleCall> {
        let st = self.calls.lock().unwrap();
        let mut v: Vec<HuddleCall> = st.huddle.calls.values().flatten().filter(|c| !c.members.is_empty()).cloned().collect();
        v.sort_by(|a, b| a.spawned_at_ms.cmp(&b.spawned_at_ms).then(a.call_id.cmp(&b.call_id)));
        v
    }

    /// The rail's live-call badge per server (desktop `deriveServerCallPresence`). Channels are
    /// attributed through the cached server layouts, else the server id the (VIEW_CHANNEL-filtered)
    /// seed itself carried; an unattributable channel yields no badge.
    pub fn server_call_presence(&self) -> Vec<presence::ServerCallPresence> {
        let mut index: HashMap<String, String> = HashMap::new();
        for sv in self.servers().unwrap_or_default() {
            if let Some(l) = self.server_layout(&sv.server_id) {
                for c in l.channels { index.insert(c.channel_id, sv.server_id.clone()); }
            }
        }
        let voice: Vec<(String, Vec<String>)> = self.voice_presence().into_iter().map(|p| {
            if let Some(sid) = p.server_id { index.entry(p.channel_id.clone()).or_insert(sid); }
            (p.channel_id, p.members.into_iter().map(|m| m.user_id).collect())
        }).collect();
        let mut by_huddle: HashMap<String, Vec<Vec<String>>> = HashMap::new();
        for c in self.all_huddle_calls() {
            if let Some(sid) = &c.server_id { index.entry(c.huddle_id.clone()).or_insert_with(|| sid.clone()); }
            by_huddle.entry(c.huddle_id).or_default().push(c.members.into_iter().map(|m| m.user_id).collect());
        }
        let mut huddles: Vec<(String, Vec<Vec<String>>)> = by_huddle.into_iter().collect();
        huddles.sort_by(|a, b| a.0.cmp(&b.0));
        presence::derive_server_call_presence(&voice, &huddles, &index)
    }

    /// The Calls-channel call this device is in: (huddle id, call id).
    pub fn joined_huddle_call(&self) -> Option<(String, String)> {
        self.calls.lock().unwrap().huddle.joined.clone()
    }

    /// `GET /huddles/:hid/calls` — re-read one Calls channel's calls (desktop loads these for
    /// every Calls channel of the server you open; the boot seed covers the rest).
    pub async fn refresh_huddle_calls(&self, huddle_id: &str) -> Result<()> {
        let v: Value = self.api.request(Method::GET, &format!("/huddles/{huddle_id}/calls"), None::<&()>, true).await?;
        let sid = self.server_of_channel(huddle_id);
        let names = self.huddle_names();
        let calls: Vec<HuddleCall> = v.as_array().into_iter().flatten().filter_map(|c| parse_call(c, huddle_id, sid.as_deref(), &names)).collect();
        self.calls.lock().unwrap().huddle.calls.insert(huddle_id.to_owned(), calls);
        self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(huddle_id.to_owned()) });
        Ok(())
    }

    /// Re-read one server's live calls: its voice channels (`GET /servers/:id/voice-participants`)
    /// and every Calls channel's calls. Call when the server's channel list is opened.
    pub async fn refresh_server_calls(&self, server_id: &str) -> Result<()> {
        let voice = self.refresh_server_voice(server_id).await;
        if let Some(l) = self.server_layout(server_id) {
            for c in l.channels.iter().filter(|c| c.kind == "huddle") {
                let _ = self.refresh_huddle_calls(&c.channel_id).await;
            }
        }
        voice
    }

    /// The seed's `huddles[]` for one server (`GET /v1/voice-participants`).
    pub(crate) fn seed_huddles(server: &Value, sid: Option<&str>, names: &HashMap<String, (String, Option<String>)>, out: &mut HashMap<String, Vec<HuddleCall>>) {
        for h in server.get("huddles").and_then(Value::as_array).into_iter().flatten() {
            let Some(hid) = s(h, "huddle_id") else { continue };
            let calls: Vec<HuddleCall> = h.get("calls").and_then(Value::as_array).into_iter().flatten()
                .filter_map(|c| parse_call(c, &hid, sid, names)).filter(|c| !c.members.is_empty()).collect();
            if !calls.is_empty() {
                out.entry(hid).or_default().extend(calls);
            }
        }
    }

    /// Start the 5-minute self-heal re-seed once (desktop: seed at boot + reconnect, then live on
    /// events, plus a 5-min reconcile — never per-server polling).
    pub(crate) fn ensure_presence_reconcile(&self) {
        let flag = self.calls.lock().unwrap().huddle.reconcile_running.clone();
        if flag.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.me.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(PRESENCE_RECONCILE_MS)).await;
                let Some(e) = me.upgrade() else { break };
                // battery-3: a self-heal read nobody is looking at; the foreground return refreshes the roster (a full socket open pass).
                if !e.sweep_allowed() { continue; }
                let _ = e.refresh_voice_participants().await;
            }
            flag.store(false, Ordering::SeqCst);
        });
    }

    fn session_from(&self, v: &Value, huddle_fallback: Option<&str>) -> Result<HuddleSession> {
        let (Some(call_id), Some(livekit_url), Some(livekit_token)) = (s(v, "call_id"), s(v, "livekit_url"), s(v, "livekit_token")) else {
            return Err(SyncError::State("The server did not return a LiveKit connection.".into()));
        };
        let huddle_id = s(v, "huddle_id").or_else(|| huddle_fallback.map(str::to_owned))
            .or_else(|| self.huddle_of_call(&call_id))
            .ok_or_else(|| SyncError::State("Unknown Calls channel.".into()))?;
        let known = self.huddle_calls(&huddle_id).into_iter().find(|c| c.call_id == call_id);
        let guest = v.get("guest").and_then(Value::as_bool) == Some(true);
        Ok(HuddleSession {
            server_id: s(v, "server_id").or_else(|| self.server_of_channel(&huddle_id)),
            name: s(v, "name").or_else(|| known.as_ref().map(|c| c.name.clone())).unwrap_or_default(),
            spawner_user_id: s(v, "spawner_user_id").or_else(|| known.map(|c| c.spawner_user_id)).unwrap_or_default(),
            key: self.voice_key(&huddle_id),
            call_id,
            huddle_id,
            livekit_url,
            livekit_token,
            guest,
        })
    }

    fn huddle_of_call(&self, call_id: &str) -> Option<String> {
        self.calls.lock().unwrap().huddle.calls.iter().find(|(_, v)| v.iter().any(|c| c.call_id == call_id)).map(|(h, _)| h.clone())
    }

    /// Put `user` (only) into `call_id`, out of every other call (one device, one call).
    fn place_member(&self, huddle_id: &str, call_id: &str, user: &str) {
        let mut st = self.calls.lock().unwrap();
        let names = st.voice.names.clone();
        for calls in st.huddle.calls.values_mut() {
            for c in calls.iter_mut() {
                if c.call_id != call_id {
                    c.members.retain(|m| m.user_id != user);
                }
            }
        }
        if let Some(c) = st.huddle.calls.get_mut(huddle_id).and_then(|v| v.iter_mut().find(|c| c.call_id == call_id)) {
            if !c.members.iter().any(|m| m.user_id == user) {
                c.members.push(member_from(user, None, &names));
            }
        }
    }

    fn after_join(&self, sess: &HuddleSession) {
        {
            let mut st = self.calls.lock().unwrap();
            st.huddle.joined = Some((sess.huddle_id.clone(), sess.call_id.clone()));
            let bucket = st.huddle.calls.entry(sess.huddle_id.clone()).or_default();
            if !bucket.iter().any(|c| c.call_id == sess.call_id) {
                bucket.push(HuddleCall {
                    call_id: sess.call_id.clone(),
                    huddle_id: sess.huddle_id.clone(),
                    server_id: sess.server_id.clone(),
                    name: sess.name.clone(),
                    spawner_user_id: sess.spawner_user_id.clone(),
                    spawned_at_ms: Some(cl_net::api::now_ms()),
                    members: vec![],
                });
            }
        }
        if let Some(me) = self.user_id() {
            self.place_member(&sess.huddle_id, &sess.call_id, &me);
        }
        self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(sess.huddle_id.clone()) });
        // Desktop's ensure effect on `activeCall.callsChannelId`: every join path makes sure the
        // channel has a key this device can derive from (it never connects sooner because of it).
        if !sess.guest {
            let e = self.arc();
            let hid = sess.huddle_id.clone();
            tokio::spawn(async move { e.ensure_calls_channel_key(&hid).await });
        }
    }

    /// Start a new call in a Calls channel (`POST /huddles/:hid/calls`) and join it. Refused
    /// locally (UX mirror; the server enforces it) without START_CALLS or at the call limit.
    pub async fn spawn_huddle_call(&self, huddle_id: &str) -> Result<HuddleSession> {
        if let Some(ch) = self.calls_channel(huddle_id) {
            if !presence::can_start_calls_in(ch.can_start_call, presence::perm_bits(&ch.my_permissions)) {
                return Err(SyncError::State(format!("{}. You can still join a call someone else has started.", presence::START_CALLS_DENIED_MESSAGE)));
            }
            let running = self.huddle_calls(huddle_id).len() as u32;
            if presence::is_huddle_at_call_limit(running, ch.max_calls) {
                return Err(SyncError::State(presence::call_limit_message(running, ch.max_calls)));
            }
        }
        let v: Value = self.api.request(Method::POST, &format!("/huddles/{huddle_id}/calls"), Some(&json!({})), true).await.map_err(call_err)?;
        let sess = self.session_from(&v, Some(huddle_id))?;
        self.after_join(&sess);
        Ok(sess)
    }

    /// Join a call that is already running (`POST /huddles/calls/:cid/join`; CONNECT only).
    pub async fn join_huddle_call(&self, call_id: &str) -> Result<HuddleSession> {
        let fallback = self.huddle_of_call(call_id);
        let v: Value = self.api.request(Method::POST, &format!("/huddles/calls/{call_id}/join"), Some(&json!({})), true).await.map_err(call_err)?;
        let sess = self.session_from(&v, fallback.as_deref())?;
        self.after_join(&sess);
        Ok(sess)
    }

    /// Leave a call (`POST /huddles/calls/:cid/leave`). `deliberate` = the person chose to leave
    /// (Leave, or switching calls): only that can end the call for everyone when its creator set
    /// "End call when the starter leaves". Retried like desktop (idempotent server-side).
    ///
    /// Only a call THIS device is in can be left: the request carries `x-device-id` and the server
    /// takes it as this device's own departure, so a leave for a call this device is not in (a
    /// device that was moved out, evicted by LiveKit `DUPLICATE_IDENTITY`, or a stale UI) would
    /// remove the account's OTHER device from the call. No request is sent then (`Ok`, nothing done).
    pub async fn leave_huddle_call(&self, call_id: &str, deliberate: bool) -> Result<()> {
        let me = self.user_id();
        let huddle = {
            let mut st = self.calls.lock().unwrap();
            if !st.huddle.joined.as_ref().is_some_and(|(_, c)| c == call_id) {
                return Ok(());
            }
            st.huddle.joined = None;
            st.huddle.guest.forget_call(call_id);
            let mut hid = None;
            for (h, calls) in st.huddle.calls.iter_mut() {
                if let Some(c) = calls.iter_mut().find(|c| c.call_id == call_id) {
                    if let Some(me) = &me { c.members.retain(|m| &m.user_id != me); }
                    hid = Some(h.clone());
                }
            }
            hid
        };
        if let Some(h) = &huddle {
            self.calls.lock().unwrap().voice.last_good.remove(h);
            self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(h.clone()) });
        }
        let body = if deliberate { json!({ "deliberate": true }) } else { json!({}) };
        let mut last = None;
        for attempt in 0..4u32 {
            match self.api.request::<Value>(Method::POST, &format!("/huddles/calls/{call_id}/leave"), Some(&body), true).await {
                Ok(v) => {
                    if v.get("destroyed").and_then(Value::as_bool) == Some(true) {
                        let mut st = self.calls.lock().unwrap();
                        for calls in st.huddle.calls.values_mut() { calls.retain(|c| c.call_id != call_id); }
                    }
                    if let Some(h) = huddle { self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(h) }); }
                    return Ok(());
                }
                Err(e) if e.is_transient() && attempt < 3 => {
                    tokio::time::sleep(Duration::from_millis(1000 << attempt)).await;
                    last = Some(e);
                }
                Err(e) => return Err(call_err(e)),
            }
        }
        Err(last.map(SyncError::Net).unwrap_or_else(|| SyncError::State("leave failed".into())))
    }

    /// Rename a call (`PATCH /huddles/calls/:cid`; its starter or MANAGE_CHANNELS, per the channel's
    /// call-names setting — the server decides).
    pub async fn rename_huddle_call(&self, call_id: &str, name: &str) -> Result<()> {
        let n = name.trim();
        if n.is_empty() || n.chars().count() > 100 {
            return Err(SyncError::State("Call names must be 1–100 characters.".into()));
        }
        let v: Value = self.api.request(Method::PATCH, &format!("/huddles/calls/{call_id}"), Some(&json!({ "name": n })), true).await.map_err(call_err)?;
        let new_name = s(&v, "name").unwrap_or_else(|| n.to_owned());
        self.apply_rename(call_id, &new_name);
        Ok(())
    }

    /// End a call for everyone (`DELETE /huddles/calls/:cid`; its starter or MANAGE_CHANNELS).
    pub async fn end_huddle_call(&self, call_id: &str) -> Result<()> {
        let _: Value = self.api.request(Method::DELETE, &format!("/huddles/calls/{call_id}"), None::<&()>, true).await.map_err(call_err)?;
        Ok(())
    }

    /// Move a member into a running call (MANAGE_CALL_MEMBERS).
    pub async fn move_call_member(&self, call_id: &str, user_id: &str) -> Result<()> {
        let v: Value = self.api.request(Method::POST, &format!("/huddles/calls/{call_id}/move"), Some(&json!({ "user_id": user_id })), true).await.map_err(call_err)?;
        let huddle = self.huddle_of_call(call_id);
        self.after_move(&v, call_id, huddle, user_id);
        Ok(())
    }

    /// Move a member into a Calls channel with no call yet: the server spawns one first.
    pub async fn move_call_member_new(&self, huddle_id: &str, user_id: &str) -> Result<()> {
        let v: Value = self.api.request(Method::POST, &format!("/huddles/{huddle_id}/move"), Some(&json!({ "user_id": user_id })), true).await.map_err(call_err)?;
        let landed = s(&v, "call_id").unwrap_or_default();
        self.after_move(&v, &landed, Some(huddle_id.to_owned()), user_id);
        Ok(())
    }

    /// Disconnect someone from a call (MANAGE_CALL_MEMBERS): a Calls call by `call_id`, a legacy
    /// voice channel by `channel_id` (desktop `disconnectPath`).
    pub async fn disconnect_call_member(&self, call_id: Option<&str>, channel_id: Option<&str>, user_id: &str) -> Result<()> {
        let path = match (call_id, channel_id) {
            (Some(c), _) => format!("/huddles/calls/{c}/participants/{user_id}/disconnect"),
            (None, Some(ch)) => format!("/channels/{ch}/participants/{user_id}/disconnect"),
            _ => return Err(SyncError::State("Nothing to disconnect from.".into())),
        };
        self.api.request::<Value>(Method::POST, &path, Some(&json!({})), true).await.map_err(|e| match e {
            cl_net::NetError::Api { message, .. } if !message.is_empty() => SyncError::State(message),
            _ => SyncError::State("The request was rejected - they may have left the call already.".into()),
        })?;
        Ok(())
    }

    /// `GET /servers/:sid/voice-moderation` (MODERATE_CALL_MEDIA): live server mutes / deafens.
    pub async fn refresh_voice_moderation(&self, server_id: &str) -> Result<Vec<VoiceModeration>> {
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/voice-moderation"), None::<&()>, true).await?;
        let now = cl_net::api::now_ms();
        let t = |e: &Value, k: &str| s(e, k).and_then(|x| cl_crypto::time::parse_iso_ms(&x)).unwrap_or(0);
        let list: Vec<VoiceModeration> = v.as_array().into_iter().flatten().filter_map(|e| {
            let m = VoiceModeration { user_id: s(e, "user_id")?, muted_until_ms: t(e, "muted_until"), deafened_until_ms: t(e, "deafened_until") };
            (m.muted_until_ms > now || m.deafened_until_ms > now).then_some(m)
        }).collect();
        self.calls.lock().unwrap().huddle.moderation.insert(server_id.to_owned(), list.clone());
        Ok(list)
    }

    /// What the last `refresh_voice_moderation` said about one member (only live restrictions).
    pub fn voice_moderation_of(&self, server_id: &str, user_id: &str) -> Option<VoiceModeration> {
        let now = cl_net::api::now_ms();
        let st = self.calls.lock().unwrap();
        let m = st.huddle.moderation.get(server_id)?.iter().find(|m| m.user_id == user_id)?.clone();
        let live = VoiceModeration { user_id: m.user_id, muted_until_ms: if m.muted_until_ms > now { m.muted_until_ms } else { 0 }, deafened_until_ms: if m.deafened_until_ms > now { m.deafened_until_ms } else { 0 } };
        (live.muted_until_ms > 0 || live.deafened_until_ms > 0).then_some(live)
    }

    /// Server mute / deafen / disable video / disable screen share (MODERATE_CALL_MEDIA;
    /// `PATCH /servers/:sid/members/:uid/call-mute`). `track_type`: audio | video | screenshare |
    /// deafen. `room_name` = the call id (Calls) or session id (voice); may be omitted to REMOVE a
    /// restriction from someone out of voice. Mute / deafen last 24 h and survive a rejoin.
    pub async fn server_call_mute(&self, server_id: &str, user_id: &str, track_type: &str, muted: bool, room_name: Option<&str>) -> Result<()> {
        if !matches!(track_type, "audio" | "video" | "screenshare" | "deafen") {
            return Err(SyncError::State("unknown track type".into()));
        }
        let mut body = json!({ "track_type": track_type, "muted": muted });
        if let Some(r) = room_name { body["room_name"] = r.into(); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}/members/{user_id}/call-mute"), Some(&body), true).await.map_err(call_err)?;
        if !muted {
            let bit = track_type;
            let mut st = self.calls.lock().unwrap();
            if let Some(list) = st.huddle.moderation.get_mut(server_id) {
                for m in list.iter_mut().filter(|m| m.user_id == user_id) {
                    if bit == "audio" { m.muted_until_ms = 0 }
                    if bit == "deafen" { m.deafened_until_ms = 0 }
                }
                list.retain(|m| m.muted_until_ms > 0 || m.deafened_until_ms > 0);
            }
        }
        Ok(())
    }

    /// Desktop `ensureChannelKeyBootstrap` for a Calls / voice channel: the room key derives from
    /// the channel's Sender Key, so a channel nobody ever keyed must be minted (epoch 1, the
    /// server's `latest_epoch == 0` is the ONLY mint signal — a new member never mints), and a
    /// missing / stale key must be pulled or requested. Never throws; never connects anything.
    pub async fn ensure_calls_channel_key(&self, channel_id: &str) {
        let Some(server_id) = self.server_of_channel(channel_id) else {
            self.emit(EngineEvent::Diagnostic("calls key: channel not in any cached server".into()));
            return;
        };
        let local = self.keyring(channel_id).latest_epoch(channel_id);
        let registered = self.registered_epoch(channel_id).await;
        match (local, registered) {
            (Some(l), Some(r)) if (l as i64) < r => {
                // Held, but older than the server's newest epoch: everyone else is on a different
                // room key. Ask for the missing ones.
                // `r` is the SERVER's number: never size a list from it (4 000 000 000 asked for ~16 GiB; security-1 F-06).
                let missing = bounded_missing_epochs(l, r);
                let _ = self.request_channel_keys(&server_id, channel_id, &missing).await;
            }
            (Some(_), _) => {}
            (None, _) => {
                let _ = self.pull_channel_keys(&server_id).await;
                if self.keyring(channel_id).latest_epoch(channel_id).is_none() {
                    // Mints on `latest_epoch == 0`, else files a key request and waits.
                    if let Err(why) = self.sending_key(&server_id, channel_id).await {
                        self.emit(EngineEvent::Diagnostic(format!("calls key: {why}")));
                    }
                }
            }
        }
        if self.keyring(channel_id).latest_epoch(channel_id).is_some() {
            self.emit(EngineEvent::ChannelKeysChanged(vec![channel_id.to_owned()]));
        }
    }

    fn apply_rename(&self, call_id: &str, name: &str) {
        let hid = {
            let mut st = self.calls.lock().unwrap();
            let mut hid = None;
            for (h, calls) in st.huddle.calls.iter_mut() {
                if let Some(c) = calls.iter_mut().find(|c| c.call_id == call_id) {
                    c.name = name.to_owned();
                    hid = Some(h.clone());
                }
            }
            hid
        };
        if let Some(h) = hid { self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(h) }); }
    }

    /// `call:media_state` for a Calls call (`call_id` set): update that member. True if applied.
    pub(crate) fn apply_huddle_media(&self, data: &Value) -> bool {
        let (Some(call_id), Some(user_id)) = (s(data, "call_id"), s(data, "user_id")) else { return false };
        let flag = |k: &str| data.get(k).and_then(Value::as_bool) == Some(true);
        let mut st = self.calls.lock().unwrap();
        for calls in st.huddle.calls.values_mut() {
            if let Some(m) = calls.iter_mut().find(|c| c.call_id == call_id).and_then(|c| c.members.iter_mut().find(|m| m.user_id == user_id)) {
                m.camera = flag("camera");
                m.screen_share = flag("screen_share");
                m.muted = flag("muted");
                m.deafened = flag("deafened");
                m.server_muted = flag("server_muted");
                m.server_deafened = flag("server_deafened");
                return true;
            }
        }
        false
    }

    /// `huddle:*` WS events. Returns true when handled.
    pub(crate) fn on_huddle_event(&self, name: &str, data: &Value) -> bool {
        match name {
            "huddle:call_spawned" => {
                let Some(hid) = s(data, "huddle_id") else { return true };
                let Some(raw) = data.get("call") else { return true };
                let sid = self.server_of_channel(&hid);
                let names = self.huddle_names();
                if let Some(call) = parse_call(raw, &hid, sid.as_deref(), &names) {
                    let mut st = self.calls.lock().unwrap();
                    let bucket = st.huddle.calls.entry(hid.clone()).or_default();
                    // Idempotent (our own spawn already recorded it).
                    if !bucket.iter().any(|c| c.call_id == call.call_id) {
                        bucket.push(call);
                    }
                }
                self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(hid) });
                true
            }
            "huddle:call_destroyed" => {
                let (Some(hid), Some(cid)) = (s(data, "huddle_id"), s(data, "call_id")) else { return true };
                {
                    let mut st = self.calls.lock().unwrap();
                    if let Some(b) = st.huddle.calls.get_mut(&hid) { b.retain(|c| c.call_id != cid); }
                }
                self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(hid) });
                true
            }
            "huddle:call_renamed" => {
                if let (Some(cid), Some(n)) = (s(data, "call_id"), s(data, "name")) { self.apply_rename(&cid, &n); }
                true
            }
            "huddle:participant" => {
                let (Some(hid), Some(cid), Some(uid), Some(action)) = (s(data, "huddle_id"), s(data, "call_id"), s(data, "user_id"), s(data, "action")) else { return true };
                let mut unknown = false;
                {
                    let mut st = self.calls.lock().unwrap();
                    if let Some(n) = s(data, "display_name") {
                        st.voice.names.insert(uid.clone(), (n, s(data, "avatar_url")));
                    }
                    let names = st.voice.names.clone();
                    let sid_known = st.huddle.calls.get(&hid).and_then(|b| b.first()).and_then(|c| c.server_id.clone());
                    let bucket = st.huddle.calls.entry(hid.clone()).or_default();
                    let pos = bucket.iter().position(|c| c.call_id == cid);
                    match (action.as_str(), pos) {
                        ("join", Some(i)) => {
                            // A (re)join starts with nothing on.
                            bucket[i].members.retain(|m| m.user_id != uid);
                            bucket[i].members.push(member_from(&uid, None, &names));
                        }
                        ("join", None) => {
                            unknown = true;
                            bucket.push(HuddleCall { call_id: cid.clone(), huddle_id: hid.clone(), server_id: sid_known, name: String::new(), spawner_user_id: String::new(), spawned_at_ms: None, members: vec![member_from(&uid, None, &names)] });
                        }
                        ("leave", Some(i)) => bucket[i].members.retain(|m| m.user_id != uid),
                        _ => {}
                    }
                    // Someone is in one call at a time.
                    if action == "join" {
                        for calls in st.huddle.calls.values_mut() {
                            for c in calls.iter_mut().filter(|c| c.call_id != cid) { c.members.retain(|m| m.user_id != uid); }
                        }
                    }
                }
                if unknown {
                    // A call we never saw spawn (the server's channel list was not open): read it.
                    let e = self.arc();
                    let h = hid.clone();
                    tokio::spawn(async move { let _ = e.refresh_huddle_calls(&h).await; });
                }
                self.emit(EngineEvent::VoiceStateChanged { channel_id: Some(hid) });
                true
            }
            "huddle:force_move" => {
                let (Some(hid), Some(cid), Some(url), Some(token)) = (s(data, "huddle_id"), s(data, "call_id"), s(data, "livekit_url"), s(data, "livekit_token")) else { return true };
                let from = s(data, "from_call_id");
                let moved_by = s(data, "moved_by").unwrap_or_default();
                // The move goes to every device of the account; only the one in the source call acts.
                let applies = {
                    let st = self.calls.lock().unwrap();
                    match (&from, &st.huddle.joined) {
                        (Some(f), Some((_, cur))) => f == cur,
                        (None, Some(_)) => true,
                        _ => false,
                    }
                };
                if !applies {
                    return true;
                }
                let me = self.user_id();
                let call_name = s(data, "call_name").unwrap_or_default();
                let notice = presence::was_moved_by_other(&moved_by, me.as_deref()).then(|| {
                    let mover = s(data, "moved_by_name").or_else(|| self.calls.lock().unwrap().voice.names.get(&moved_by).map(|n| n.0.clone()).filter(|n| !n.trim().is_empty()))
                        .unwrap_or_else(|| presence::UNKNOWN_MOVER_LABEL.to_owned());
                    presence::moved_toast_message(&call_name, &mover)
                });
                let guest = data.get("guest").and_then(Value::as_bool) == Some(true);
                // The server already moved our presence: record the destination, no leave request.
                self.calls.lock().unwrap().huddle.joined = Some((hid.clone(), cid.clone()));
                if let Some(me) = &me {
                    {
                        let mut st = self.calls.lock().unwrap();
                        let names = st.voice.names.clone();
                        let b = st.huddle.calls.entry(hid.clone()).or_default();
                        if !b.iter().any(|c| c.call_id == cid) {
                            b.push(HuddleCall { call_id: cid.clone(), huddle_id: hid.clone(), server_id: s(data, "server_id"), name: call_name.clone(), spawner_user_id: String::new(), spawned_at_ms: None, members: vec![member_from(me, None, &names)] });
                        }
                    }
                    self.place_member(&hid, &cid, me);
                }
                if guest {
                    self.begin_guest_call(&hid, &cid, s(data, "server_id"));
                } else {
                    let e = self.arc();
                    let h = hid.clone();
                    tokio::spawn(async move { e.ensure_calls_channel_key(&h).await });
                }
                self.emit(EngineEvent::CallForceMove(ForceMove {
                    huddle_id: hid, call_id: cid, call_name, livekit_url: url, livekit_token: token, moved_by,
                    from_call_id: from, server_id: s(data, "server_id"), guest, notice,
                }));
                true
            }
            "huddle:force_disconnect" => {
                let (Some(cid), Some(chid)) = (s(data, "call_id"), s(data, "channel_id")) else { return true };
                let in_it = {
                    let mut st = self.calls.lock().unwrap();
                    let in_huddle = st.huddle.joined.as_ref().is_some_and(|(_, c)| *c == cid);
                    let in_voice = st.voice.joined.as_deref() == Some(chid.as_str());
                    if in_huddle { st.huddle.joined = None; st.huddle.guest.forget_call(&cid); }
                    if in_voice { st.voice.joined = None; }
                    in_huddle || in_voice
                };
                if !in_it {
                    // Another device of this account, or a call already left.
                    return true;
                }
                let by = s(data, "by_name");
                let (notice_title, notice) = if s(data, "reason").as_deref() == Some("creator_left") {
                    presence::call_ended_by_creator_toast(by.as_deref())
                } else {
                    presence::disconnected_toast(by.as_deref())
                };
                self.emit(EngineEvent::CallForceDisconnect { call_id: cid, channel_id: chid, notice_title, notice });
                true
            }
            "huddle:guest_key" => { self.on_guest_key(data); true }
            "huddle:guest_key_request" => { self.on_guest_key_request(data); true }
            _ => false,
        }
    }
}

/// The epochs above `held` up to the server-reported `latest` (the newest ones), at most `MAX_EPOCHS_PER_REQUEST` of them
/// (the same bound the key-serving side applies), whatever number the server reported.
pub(crate) fn bounded_missing_epochs(held: u32, latest: i64) -> Vec<u32> {
    let hi = latest.clamp(0, i64::from(u32::MAX)) as u32;
    let cap = crate::channels::MAX_EPOCHS_PER_REQUEST as u32;
    if held >= hi { return Vec::new(); }
    let lo = (held + 1).max(hi.saturating_sub(cap - 1));
    (lo..=hi).collect()
}

#[cfg(test)]
mod bounded_epoch_tests {
    use super::bounded_missing_epochs as b;

    #[test]
    fn a_hostile_epoch_never_sizes_a_list() {
        assert_eq!(b(3, 5), vec![4, 5]);
        assert!(b(5, 5).is_empty() && b(9, 5).is_empty());
        let huge = b(1, 4_000_000_000);
        assert_eq!(huge.len(), 100);
        assert_eq!(*huge.last().unwrap(), 4_000_000_000u32);
        assert_eq!(b(1, i64::MAX).len(), 100);
        assert!(b(u32::MAX, i64::MAX).is_empty());
    }
}
