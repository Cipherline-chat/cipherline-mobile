//! Servers, stage 1 (docs/inventory/servers.md): the user's servers, each server's categories
//! and visible channels, and per-channel unread — cached in the store so the Servers page
//! renders offline and instantly, refreshed from the API like desktop's Dashboard does.
use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Server {
    pub server_id: String,
    pub name: String,
    pub description: Option<String>,
    pub owner_user_id: Option<String>,
    pub nickname: Option<String>,
    pub muted_until: Option<String>,
    pub system_channel_id: Option<String>,
    /// The server's own default notification level (`all` | `mentions` | `none`).
    #[serde(default)]
    pub default_notification_level: Option<String>,
    /// Icon / banner: encrypted attachments whose key + nonce the server row itself carries
    /// (public by design, desktop `ServerIcon.tsx`); see `server_life::server_image`.
    #[serde(default)]
    pub icon_attachment: Option<String>,
    #[serde(default)]
    pub icon_key_b64: Option<String>,
    #[serde(default)]
    pub icon_nonce_b64: Option<String>,
    #[serde(default)]
    pub banner_attachment: Option<String>,
    #[serde(default)]
    pub banner_key_b64: Option<String>,
    #[serde(default)]
    pub banner_nonce_b64: Option<String>,
    /// The server's "Message styles" for its channels: `on` / `no_animation` / `off` (absent = on).
    #[serde(default)]
    pub message_styles: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Category {
    pub category_id: String,
    pub name: String,
    pub kind: String,
    pub position: i64,
    pub icon_name: Option<String>,
    /// Sub-categories (API with `?tree=1`): the parent top-level category. None = top-level.
    #[serde(default)]
    pub parent_category_id: Option<String>,
    /// Emoji shown before a sub-category's name.
    #[serde(default)]
    pub icon_emoji: Option<String>,
    /// DIVIDER CATEGORY (2026-11-17): the header is drawn as a labelled divider in this style
    /// (`label` | `header` | `pill` | `text`); None = an ordinary category.
    #[serde(default)]
    pub header_style: Option<String>,
    /// The divider colour (`#rrggbb`), only with `header_style`.
    #[serde(default)]
    pub header_color: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Channel {
    pub channel_id: String,
    pub server_id: String,
    pub kind: String,
    pub name: String,
    pub topic: Option<String>,
    pub category_id: Option<String>,
    pub position: i64,
    pub icon_emoji: Option<String>,
    pub icon_name: Option<String>,
    pub my_permissions: String,
    pub latest_epoch: u32,
    /// 'all' = every member can see it; 'restricted' = ask GET …/viewers.
    #[serde(default)]
    pub view_scope: String,
    pub unread: u32,
    /// Unread messages that ping the viewer (a subset of `unread`; counted on this device —
    /// the server cannot read the text).
    #[serde(default)]
    pub mentions: u32,
    /// Calls channels only, from an API that knows START_CALLS (desktop `can_start_call`).
    #[serde(default)]
    pub can_start_call: Option<bool>,
    /// Calls channels: the concurrent-call cap (`None` = unlimited).
    #[serde(default)]
    pub max_calls: Option<u32>,
    /// Calls channels: people allowed in a call (`None` = unlimited). Desktop shows "X/Y in call".
    #[serde(default)]
    pub member_limit: Option<u32>,
    /// Calls channels: "End call when the starter leaves" (desktop endCallOnLeave.ts).
    #[serde(default)]
    pub end_call_when_starter_leaves: bool,
    /// Calls channels' `call_naming.locked` (nobody may rename calls).
    #[serde(default)]
    pub call_names_locked: bool,
    /// Calls channels' `call_naming.starter_can_rename` (default true).
    #[serde(default = "yes")]
    pub starter_can_rename: bool,
    /// Calls channels: the "Call names" policy as the API sent it (None = defaults / old API).
    #[serde(default)]
    pub call_naming: Option<serde_json::Value>,
    /// Text channels: SLOWMODE, seconds between one member's messages (0 = off; absent from an older API = off).
    /// Server-enforced (429 `SLOWMODE_ACTIVE`); this is for display (channel_moderation.rs).
    #[serde(default)]
    pub slowmode_seconds: u32,
    /// Text channels: AGE-RESTRICTED (18+). The API refuses its history until the account confirmed.
    #[serde(default)]
    pub age_restricted: bool,
    /// Present on an age-restricted channel: has THIS account confirmed 18+? (`None` on any other channel.)
    #[serde(default)]
    pub age_gate_confirmed: Option<bool>,
}

fn yes() -> bool { true }

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerLayout {
    pub categories: Vec<Category>,
    pub channels: Vec<Channel>,
    /// Decorative channel-list dividers this member may see (channel_layout.rs).
    #[serde(default)]
    pub dividers: Vec<crate::channel_layout::Divider>,
    /// The API knows sub-categories + dividers (`GET …/dividers` answered with a list). False for
    /// an API that predates them (404): the list stays flat and no layout action is offered.
    #[serde(default)]
    pub layout_supported: bool,
    /// The API knows DIVIDER CATEGORIES (its categories carry `header_style`; 2026-11-17). False on
    /// an API that predates them (prod 76dbcc7): the "Looks like" choice is not offered.
    #[serde(default)]
    pub category_look_supported: bool,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

pub(crate) const SERVERS_KEY: &str = "servers_cache_v1";
pub(crate) fn layout_key(server_id: &str) -> String {
    format!("server_layout_v1:{server_id}")
}

impl Engine {
    fn cache_get<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Option<T> {
        let raw = self.with_read(|st| repo::meta_get(st.conn(), key)).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }
    pub(crate) fn cache_put_pub<T: Serialize>(&self, key: &str, v: &T) -> Result<()> { self.cache_put(key, v) }
    fn cache_put<T: Serialize>(&self, key: &str, v: &T) -> Result<()> {
        let json = serde_json::to_string(v).map_err(|e| SyncError::State(e.to_string()))?;
        Ok(self.with_store(|st| repo::meta_set(st.conn(), key, &json))?)
    }

    pub fn servers(&self) -> Option<Vec<Server>> {
        self.cache_get(SERVERS_KEY)
    }

    pub async fn refresh_servers(&self) -> Result<Vec<Server>> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/servers", None::<&()>, true).await?;
        let list: Vec<Server> = v.as_array().into_iter().flatten().filter_map(|x| {
            Some(Server {
                server_id: s(x, "server_id")?,
                name: s(x, "name").unwrap_or_else(|| "Server".into()),
                description: s(x, "description"),
                owner_user_id: s(x, "owner_user_id"),
                nickname: s(x, "nickname"),
                muted_until: s(x, "muted_until"),
                system_channel_id: s(x, "system_channel_id"),
                default_notification_level: s(x, "default_notification_level"),
                icon_attachment: s(x, "icon_attachment"),
                icon_key_b64: s(x, "icon_key_b64"),
                icon_nonce_b64: s(x, "icon_nonce_b64"),
                banner_attachment: s(x, "banner_attachment"),
                banner_key_b64: s(x, "banner_key_b64"),
                banner_nonce_b64: s(x, "banner_nonce_b64"),
                message_styles: s(x, "message_styles").filter(|m| crate::card_style::SERVER_MODES.contains(&m.as_str())),
            })
        }).collect();
        // A server this account is no longer in (left or removed on ANOTHER device: the API sends
        // `server:updated`, not `server:removed`) must leave the rail, its saved order and its caches now.
        let gone: Vec<String> = self.servers().unwrap_or_default().into_iter().map(|x| x.server_id)
            .filter(|id| !list.iter().any(|n| &n.server_id == id)).collect();
        self.cache_put(SERVERS_KEY, &list)?;
        for id in &gone { self.forget_server_local(id); }
        self.emit(EngineEvent::ServersChanged);
        // Keys distributed while this device was away are waiting on the server. bg-wake-4: not from a BACKGROUNDED phone: this ran on every socket
        // open / nudge and cost a key pull + a serve pass (key-requests/pending + a viewers list per channel) per server each time, the owner's
        // top background routes. A backgrounded phone is not expected to serve keys (requests go to online members); a key it needs for a
        // message it just pulled is pulled on demand by the wake pass.
        if self.backgrounded() { return Ok(list); }
        for sv in &list {
            let e = self.arc();
            let sid = sv.server_id.clone();
            tokio::spawn(async move { let _ = e.pull_channel_keys(&sid).await; let _ = e.serve_key_requests(&sid).await; });
        }
        Ok(list)
    }

    /// wake-cost: a full layout (categories + channels + dividers + counts) was just read for this server.
    fn note_layout_full(&self, server_id: &str) {
        let now = cl_net::api::now_ms().to_string();
        let _ = self.with_store(|st| { repo::meta_set(st.conn(), &format!("layout_full_at:{server_id}"), &now)?; repo::meta_set(st.conn(), &format!("layout_flag:{server_id}"), "") });
    }

    /// wake-cost: is the cached layout old (or flagged because a wake met a channel it did not know)? Then the foreground reads it in full.
    pub(crate) fn layout_needs_full(&self, server_id: &str) -> bool {
        if self.server_layout(server_id).is_none() { return true; }
        let flagged = self.with_read(|st| repo::meta_get(st.conn(), &format!("layout_flag:{server_id}"))).ok().flatten().is_some_and(|v| !v.is_empty());
        let at = self.with_read(|st| repo::meta_get(st.conn(), &format!("layout_full_at:{server_id}"))).ok().flatten().and_then(|v| v.parse::<i64>().ok());
        flagged || at.is_none_or(|t| cl_net::api::now_ms() - t >= crate::wake_pass::LAYOUT_MAX_AGE_MS)
    }

    /// wake-cost: put the server's per-channel counts into the cached layout (what `refresh_server_layout_opts` does with its `unread` call),
    /// WITHOUT re-reading categories / channels / dividers. False when the layout is missing or the counts name a channel it does not hold.
    pub(crate) fn apply_unread_rows(&self, server_id: &str, rows: &[crate::wake_pass::UnreadRow]) -> bool {
        let Some(mut layout) = self.server_layout(server_id) else { return false };
        if rows.iter().any(|r| !layout.channels.iter().any(|c| c.channel_id == r.channel_id)) { return false; }
        let by: std::collections::HashMap<&str, u32> = rows.iter().map(|r| (r.channel_id.as_str(), r.count)).collect();
        let mut changed = false;
        for c in layout.channels.iter_mut() {
            if let Some(n) = by.get(c.channel_id.as_str()) {
                let shown = if *n > 0 { self.memo_count(&c.channel_id, *n) } else { self.drop_lowered_memo(&c.channel_id); 0 };
                if c.unread != shown { c.unread = shown; changed = true; }
                let m = c.mentions.min(c.unread);
                if m != c.mentions { c.mentions = m; changed = true; }
            }
        }
        if changed { if self.cache_put(&layout_key(server_id), &layout).is_err() { return false; } self.emit(EngineEvent::ServersChanged); }
        true
    }

    /// wake-cost: the server's counts for the layout this phone already holds, ONE request (`GET /servers/:id/unread`); the full layout only when
    /// it is missing / old / does not know a counted channel. What the foreground return and the read-state refresh use instead of 4 reads per server.
    pub(crate) async fn refresh_server_counts(&self, server_id: &str, spawn_reconcile: bool) -> Result<()> {
        // bg-wake-4: a backgrounded phone never re-reads a layout because it is OLD (categories / channels / dividers feed screens nobody sees);
        // only a missing cache or a channel the counts name that the cache lacks (below) does.
        let stale = if self.backgrounded() { self.server_layout(server_id).is_none() } else { self.layout_needs_full(server_id) };
        if stale { return self.refresh_server_layout_opts(server_id, spawn_reconcile).await.map(|_| ()); }
        let Some(rows) = self.server_unread_rows(server_id).await else { return Err(SyncError::State("the server's unread counts could not be read".into())); };
        if !self.apply_unread_rows(server_id, &rows) { return self.refresh_server_layout_opts(server_id, spawn_reconcile).await.map(|_| ()); }
        crate::server_ext::note_layout_read(&self.stamp_key(server_id), cl_net::api::now_ms());
        if spawn_reconcile { if let Some(l) = self.server_layout(server_id) { self.reconcile_after_layout(server_id, &l); } }
        Ok(())
    }

    pub fn server_layout(&self, server_id: &str) -> Option<ServerLayout> {
        self.cache_get(&layout_key(server_id))
    }

    /// Rewrite the cached channel rows `f` changes (returns true) in every cached server layout; emits
    /// `ServersChanged` when anything changed. Returns whether anything did.
    pub(crate) fn update_cached_channels(&self, f: impl Fn(&mut Channel) -> bool) -> bool {
        let mut any = false;
        for sv in self.servers().unwrap_or_default() {
            let Some(mut l) = self.server_layout(&sv.server_id) else { continue };
            let mut changed = false;
            for c in l.channels.iter_mut() { changed |= f(c); }
            if changed { any = true; let _ = self.cache_put(&layout_key(&sv.server_id), &l); }
        }
        if any { self.emit(EngineEvent::ServersChanged); }
        any
    }

    /// Categories (as a tree) + dividers + visible channels + unread for one server, like desktop's
    /// open (`useServers.loadChannels`): `?tree=1` asks for sub-categories (an API that predates
    /// them ignores it and sends the flat list); `GET …/dividers` 404 = an API without dividers.
    pub async fn refresh_server_layout(&self, server_id: &str) -> Result<ServerLayout> { self.refresh_server_layout_opts(server_id, true).await }

    /// `spawn_reconcile = false`: do not start the background unread reconcile this read would start (a wake pass runs the same
    /// reconcile inline right after, and two of them read every counted channel's newest page twice).
    pub(crate) async fn refresh_server_layout_opts(&self, server_id: &str, spawn_reconcile: bool) -> Result<ServerLayout> {
        let (p_cats, p_chans, p_unread, p_divs) = (format!("/servers/{server_id}/categories?tree=1"), format!("/servers/{server_id}/channels"), format!("/servers/{server_id}/unread?include_system=1"), format!("/servers/{server_id}/dividers?list=all"));
        let (cats, chans, unread, divs) = tokio::join!(
            self.api.request::<Value>(cl_net::reqwest::Method::GET, &p_cats, None::<&()>, true),
            self.api.request::<Value>(cl_net::reqwest::Method::GET, &p_chans, None::<&()>, true),
            self.api.request::<Value>(cl_net::reqwest::Method::GET, &p_unread, None::<&()>, true),
            self.api.request::<Value>(cl_net::reqwest::Method::GET, &p_divs, None::<&()>, true),
        );
        let chans = chans?;
        // `None` = the unread call FAILED (a timeout, a 429/5xx, an API without the route, an answer that is not a list): that is
        // not "nothing is unread". Counts must never be wiped by a failed fetch, so the previous ones are carried over below.
        let counts: Option<std::collections::HashMap<String, u32>> = unread.ok().and_then(|u| u.as_array().cloned()).map(|a| a.iter()
            .filter_map(|r| Some((s(r, "channel_id")?, r.get("unread_count").and_then(Value::as_u64).unwrap_or(0) as u32)))
            .collect());
        crate::server_ext::note_unread_fetch(&self.stamp_key(server_id), counts.is_some());
        if counts.is_none() { crate::diagnostics::record_delivery("unread_fetch", "server unread count unavailable; kept the previous counts"); }
        let old = self.server_layout(server_id);
        // Dividers: a list = the API supports the layout; 404 = it predates it; anything else
        // (offline, 5xx) = keep what was cached.
        let (dividers, layout_supported) = match divs {
            Ok(v) => (v.as_array().into_iter().flatten().filter_map(crate::channel_layout::Divider::from_json).collect(), v.is_array()),
            Err(e) if e.status() == Some(404) => (Vec::new(), false),
            Err(_) => old.as_ref().map(|o| (o.dividers.clone(), o.layout_supported)).unwrap_or_default(),
        };
        let cats_arr: Vec<Value> = cats.ok().and_then(|c| c.as_array().cloned()).unwrap_or_default();
        // Divider categories: the API sends the key (null for an ordinary category) once it knows them.
        let category_look_supported = cats_arr.iter().any(|c| c.get("header_style").is_some())
            || (cats_arr.is_empty() && old.as_ref().is_some_and(|o| o.category_look_supported));
        let mut categories: Vec<Category> = cats_arr.iter().filter_map(|c| {
            Some(Category {
                category_id: s(c, "category_id")?,
                name: s(c, "name").unwrap_or_default(),
                kind: s(c, "kind").unwrap_or_else(|| "text".into()),
                position: c.get("position").and_then(Value::as_i64).unwrap_or(0),
                icon_name: s(c, "icon_name"),
                parent_category_id: s(c, "parent_category_id"),
                icon_emoji: s(c, "icon_emoji"),
                header_style: s(c, "header_style"),
                header_color: s(c, "header_color"),
            })
        }).collect();
        categories.sort_by_key(|c| c.position);
        let channels: Vec<Channel> = chans.as_array().into_iter().flatten().filter_map(|c| {
            let id = s(c, "channel_id")?;
            Some(Channel {
                unread: match &counts {
                    Some(m) => { let raw = m.get(&id).copied().unwrap_or(0); if raw > 0 { self.memo_count(&id, raw) } else { self.drop_lowered_memo(&id); raw } }
                    None => old.as_ref().and_then(|o| o.channels.iter().find(|x| x.channel_id == id)).map(|x| x.unread).unwrap_or(0),
                },
                channel_id: id,
                server_id: server_id.to_owned(),
                kind: s(c, "kind").unwrap_or_else(|| "text".into()),
                name: s(c, "name").unwrap_or_default(),
                topic: s(c, "topic"),
                category_id: s(c, "parent_category_id").or_else(|| s(c, "category_id")),
                position: c.get("position").and_then(Value::as_i64).unwrap_or(0),
                icon_emoji: s(c, "icon_emoji"),
                icon_name: s(c, "icon_name"),
                my_permissions: c.get("my_permissions").and_then(Value::as_str).unwrap_or("0").to_owned(),
                latest_epoch: c.get("latest_epoch").and_then(Value::as_u64).unwrap_or(0) as u32,
                view_scope: s(c, "view_scope").unwrap_or_else(|| "restricted".into()),
                mentions: 0,
                can_start_call: c.get("can_start_call").and_then(Value::as_bool),
                max_calls: c.get("max_calls").and_then(Value::as_u64).map(|n| n as u32),
                member_limit: c.get("member_limit").and_then(Value::as_u64).filter(|n| *n > 0).map(|n| n as u32),
                end_call_when_starter_leaves: c.get("end_call_when_starter_leaves").and_then(Value::as_bool) == Some(true),
                call_names_locked: c.pointer("/call_naming/locked").and_then(Value::as_bool) == Some(true),
                starter_can_rename: c.pointer("/call_naming/starter_can_rename").and_then(Value::as_bool).unwrap_or(true),
                call_naming: c.get("call_naming").filter(|v| v.is_object()).cloned(),
                slowmode_seconds: c.get("slowmode_seconds").and_then(Value::as_u64).filter(|n| *n > 0).map(|n| n.min(u32::MAX as u64) as u32).unwrap_or(0),
                age_restricted: c.get("age_restricted").and_then(Value::as_bool) == Some(true),
                age_gate_confirmed: c.get("age_gate_confirmed").and_then(Value::as_bool),
            })
        }).collect();
        let mut layout = ServerLayout { categories, channels, dividers, layout_supported, category_look_supported };
        // Mentions are counted here (E2EE): keep what we counted, drop it once the server says read.
        if let Some(old) = old {
            for c in layout.channels.iter_mut().filter(|c| c.unread > 0) {
                if let Some(o) = old.channels.iter().find(|o| o.channel_id == c.channel_id) { c.mentions = o.mentions.min(c.unread); }
            }
        }
        self.cache_put(&layout_key(server_id), &layout)?;
        self.note_layout_full(server_id);
        // Only a read that really brought the server's counts counts as "read in full" (a failed unread call kept the old ones).
        if counts.is_some() { crate::server_ext::note_layout_read(&self.stamp_key(server_id), cl_net::api::now_ms()); }
        // The counts above are the server's raw ones (edit / delete / reaction rows included): re-derive them in the background.
        if spawn_reconcile { self.reconcile_after_layout(server_id, &layout); }
        self.emit(EngineEvent::ServersChanged);
        Ok(layout)
    }

    /// Desktop JoinServerModal: a link, `cipherline://invite/X`, or a bare code → accept.
    pub async fn join_server(&self, input: &str) -> Result<String> {
        let t = input.trim();
        let code = ["cipherline://invite/", "/invite/"].iter().find_map(|p| t.find(p).map(|i| &t[i + p.len()..]))
            .map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>())
            .unwrap_or_else(|| t.to_owned());
        if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(SyncError::State("Please enter a valid invite code or link".into()));
        }
        let r: std::result::Result<Value, _> = self.api.request(cl_net::reqwest::Method::POST, &format!("/invites/{code}/accept"), None::<&()>, true).await;
        let v = r.map_err(|e| {
            let msg = e.to_string();
            SyncError::State(if msg.contains("banned") { "You are banned from this server".into() }
                else if msg.contains("expired") || msg.contains("exhausted") { "This invite has expired or reached its usage limit".into() }
                else { msg })
        })?;
        let _ = self.refresh_servers().await;
        let joined = s(&v, "server_id").unwrap_or_default();
        // Desktop JoinServer: request every channel's keys now, and again 3 s later (the first holders may have just seen the member join).
        if !joined.is_empty() {
            let (e, sid) = (self.arc(), joined.clone());
            tokio::spawn(async move {
                // join-history: desktop's onJoin loads the joined server's channels before anything else. The key pull that the holders'
                // answers trigger a moment later reads the channel list from this cache (each channel's view scope and newest epoch):
                // without it every channel cost its own `/viewers` lookup, and the API's 20-per-10-s bucket for that route held the
                // rest of a big server's keys (the channel the joiner had just opened among them) back for a cool-down.
                if e.server_layout(&sid).is_none() { let _ = e.refresh_server_layout(&sid).await; }
                let _ = e.prefetch_server_keys(&sid, crate::key_prefetch::Mode::Event, true).await;
                tokio::time::sleep(std::time::Duration::from_millis(3_000)).await;
                let _ = e.prefetch_server_keys(&sid, crate::key_prefetch::Mode::Event, true).await;
            });
        }
        Ok(joined)
    }

    /// Which cached server layout holds this channel.
    pub fn server_of_channel(&self, channel_id: &str) -> Option<String> {
        self.servers()?.into_iter().map(|sv| sv.server_id).find(|sid| {
            self.server_layout(sid).is_some_and(|l| l.channels.iter().any(|c| c.channel_id == channel_id))
        })
    }

    /// `server:*` gateway events: a layout or membership change re-reads what changed.
    pub(crate) fn on_server_event(&self, name: &str, data: &Value) -> bool {
        self.on_server_mod_event(name, data);
        // Lifecycle events (removed / updated list refresh / storage status): server_life.rs.
        if self.on_server_life_event(name, data) { return true; }
        match name {
            "server:channels_changed" | "server:categories_changed" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { e.on_layout_changed(&sid).await; });
                }
                true
            }
            // Name / description / icon / default level / system channel: the layout here (lane D refreshes
            // the server row in server_life.rs, which returns false so this also runs).
            "server:updated" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { e.on_layout_changed(&sid).await; });
                }
                true
            }
            "channel:system_message" => { self.on_system_message_event(data); true }
            "channel:system_event" => { self.on_legacy_system_event(data); true }
            "channel:message_new" => {
                if let Some(cid) = s(data, "channel_id") {
                    if let Some(sid) = s(data, "server_id").or_else(|| self.server_of_channel(&cid)) {
                        let e = self.arc();
                        let from_me = s(data, "sender_user_id").is_some_and(|u| Some(u) == self.user_id());
                        let everyone = data.get("mentions_everyone").and_then(Value::as_bool).unwrap_or(false);
                        let inline = data.clone();
                        tokio::spawn(async move {
                            // Bounded: a hung roster call must not hold the message back (it only feeds names and role mentions).
                            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), e.refresh_roster(&sid, false)).await;
                            // A channel the cached layout does not know yet (created while this device was away) has nowhere to count:
                            // read the layout first. Its server count already includes this message, so it is not counted again.
                            let known = e.server_layout(&sid).is_some_and(|l| l.channels.iter().any(|c| c.channel_id == cid));
                            let refreshed = if known { false } else { e.refresh_server_layout(&sid).await.is_ok() };
                            // The page read; when it is refused (a member without Read Message History) or fails, the message the
                            // event itself carries is ingested instead.
                            if e.sync_channel(&sid, &cid, None).await.is_err() { let _ = e.ingest_live_channel_message(&sid, &inline).await; }
                            if !from_me {
                                if !refreshed { e.count_new_channel_messages(&sid, &cid, everyone); }
                                // The banner pass runs on `MessagesChanged`, which the page sync emitted BEFORE this count raised the
                                // channel's unread (a banner needs `unread > 0`): tell it again now that the count is in.
                                e.emit(crate::engine::EngineEvent::MessagesChanged(vec![cid.clone()]));
                            }
                        });
                    }
                }
                true
            }
            "server:key_requested" => {
                if let Some(sid) = s(data, "server_id") {
                    self.on_key_requested(&sid);
                }
                true
            }
            "server:channel_key_envelopes_ready" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.pull_channel_keys(&sid).await; });
                }
                true
            }
            // Your roles / the server's permissions moved: cached `my_permissions`, the roles and
            // the roster are all stale (desktop re-fetches myPermissions + channels).
            "server:permissions_changed" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.refresh_servers().await; e.on_permissions_changed(&sid).await; });
                }
                true
            }
            "server:channel_key_rotation_needed" => {
                if let (Some(sid), Some(cid)) = (s(data, "server_id"), s(data, "channel_id")) {
                    let e = self.arc();
                    let reason = s(data, "reason").unwrap_or_default();
                    let at = data.get("epoch_at_signal").and_then(Value::as_i64).filter(|n| (0..=9_007_199_254_740_991).contains(n)); // desktop requires a safe integer
                    tokio::spawn(async move { e.rotate_after_access_loss(&sid, &cid, &reason, at).await; });
                }
                true
            }
            // Nickname / mute / kick / ban / unban / role assignment: reload the roster (not the
            // 5-minute cache).
            "server:members_changed" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.refresh_roster(&sid, true).await; });
                }
                true
            }
            // A member joined (the API's real name, W13). `server:removed` is lane D's (server_life.rs).
            "server:member_joined" => {
                let e = self.arc();
                let (sid, joined) = (s(data, "server_id"), if name == "server:member_joined" { s(data, "user_id") } else { None });
                tokio::spawn(async move {
                    let _ = e.refresh_servers().await;
                    if let Some(sid) = sid {
                        let _ = e.refresh_roster(&sid, true).await;
                        // A25: give the joiner this device's channel keys.
                        if let Some(uid) = joined { let _ = e.serve_keys_to(&sid, &uid).await; }
                    }
                });
                true
            }
            other => self.on_server_event_ext(other, data),
        }
    }
}

/// Kinds that are calls, not text: Calls channels (`huddle`) and legacy `voice` channels.
pub fn is_call_channel(kind: &str) -> bool {
    matches!(kind, "huddle" | "voice")
}

/// The server channel list as the phone draws it (owner 2026-11-14: "the call channels in servers
/// I want to always be listed at the bottom of the channels list"). Indexes into the layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelListOrder {
    /// Non-call channels with no (known) category, in layout order — drawn first.
    pub loose: Vec<usize>,
    /// (category index, its non-call channels) in category order.
    pub categories: Vec<(usize, Vec<usize>)>,
    /// Every call channel (voice + Calls), wherever the server filed it, in the order the full
    /// list would have shown them (uncategorised first, then category by category) — drawn
    /// last under one "Calls" header.
    pub calls: Vec<usize>,
}

/// Splits a layout into text sections above and one calls block at the bottom. A category is kept
/// when it still has a text channel, or when it was already empty and is not a Calls category
/// (an empty text category still shows its header, as before); a category that only held call
/// channels disappears, its channels live in the calls block.
pub fn channel_list_order(layout: &ServerLayout) -> ChannelListOrder {
    let known = |cid: &Option<String>| cid.as_ref().is_some_and(|id| layout.categories.iter().any(|c| &c.category_id == id));
    let mut out = ChannelListOrder::default();
    for (i, c) in layout.channels.iter().enumerate().filter(|(_, c)| !known(&c.category_id)) {
        if is_call_channel(&c.kind) { out.calls.push(i) } else { out.loose.push(i) }
    }
    for (ci, cat) in layout.categories.iter().enumerate() {
        let inside: Vec<usize> = layout.channels.iter().enumerate()
            .filter(|(_, c)| c.category_id.as_deref() == Some(cat.category_id.as_str())).map(|(i, _)| i).collect();
        let (calls, text): (Vec<usize>, Vec<usize>) = inside.iter().partition(|&&i| is_call_channel(&layout.channels[i].kind));
        out.calls.extend(calls);
        if !text.is_empty() || (inside.is_empty() && cat.kind != "huddle") { out.categories.push((ci, text)) }
    }
    out
}

#[cfg(test)]
mod channel_list_tests {
    use super::*;

    fn ch(id: &str, kind: &str, cat: Option<&str>) -> Channel {
        Channel { channel_id: id.into(), kind: kind.into(), category_id: cat.map(Into::into), ..Default::default() }
    }
    fn cat(id: &str, kind: &str) -> Category {
        Category { category_id: id.into(), name: id.into(), kind: kind.into(), ..Default::default() }
    }
    fn ids(l: &ServerLayout, v: &[usize]) -> Vec<String> {
        v.iter().map(|&i| l.channels[i].channel_id.clone()).collect()
    }

    #[test]
    fn calls_go_to_the_bottom_whatever_their_category() {
        let l = ServerLayout {
            categories: vec![cat("top", "text"), cat("calls", "huddle"), cat("empty", "text"), cat("emptycalls", "huddle")],
            channels: vec![
                ch("voice-loose", "voice", None),
                ch("general", "text", None),
                ch("lounge", "huddle", Some("top")),
                ch("chat", "text", Some("top")),
                ch("gaming", "huddle", Some("calls")),
                ch("orphan", "text", Some("gone")),
                ch("orphan-call", "huddle", Some("gone")),
            ],
            ..Default::default()
        };
        let o = channel_list_order(&l);
        assert_eq!(ids(&l, &o.loose), ["general", "orphan"]);
        // "calls" only held a call channel → dropped; "empty" text category keeps its header;
        // an empty Calls category is not drawn.
        let cats: Vec<(&str, Vec<String>)> = o.categories.iter().map(|(c, v)| (l.categories[*c].category_id.as_str(), ids(&l, v))).collect();
        assert_eq!(cats, vec![("top", vec!["chat".to_string()]), ("empty", vec![])]);
        assert_eq!(ids(&l, &o.calls), ["voice-loose", "orphan-call", "lounge", "gaming"]);
    }

    #[test]
    fn text_only_server_has_no_calls_block() {
        let l = ServerLayout { categories: vec![], channels: vec![ch("a", "text", None), ch("b", "text", None)], ..Default::default() };
        let o = channel_list_order(&l);
        assert_eq!(ids(&l, &o.loose), ["a", "b"]);
        assert!(o.calls.is_empty() && o.categories.is_empty());
    }
}
