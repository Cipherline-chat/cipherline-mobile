//! Friends and presence, as desktop's FriendsPane and useRealtime see them: `GET /friends`
//! (cached in the store so the list shows offline), requests by full tag, accept, decline /
//! remove, block / unblock, and live presence from `user:status_changed`,
//! `user:friends_status_batch` and `presence:snapshot`.
use std::collections::HashMap;

use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

const CACHE_KEY: &str = "friends_cache_v1";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Person {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    /// The friendship row's id (accept uses it).
    pub friend_table_id: String,
    /// requested_at / blocked_at / friends_since, ISO.
    pub at: Option<String>,
    /// The badges the server sent with the row (admin-granted + egg hunter), icon-only on a Friends row (desktop `ProfileBadgeRow size="sm"`).
    #[serde(default)]
    pub badges: Vec<PersonBadge>,
}

/// One profile badge as `/friends` carries it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PersonBadge {
    pub id: String,
    /// A Lucide icon name from the admin allow-list.
    pub icon: String,
    /// A colour NAME (gold, red, cyan, …); unknown = accent.
    pub color: String,
    pub label: String,
    pub sort_order: i64,
}

/// Desktop `sortProfileBadges`: by `sort_order`, then id; at most 6 on a row.
pub fn parse_badges(v: &Value) -> Vec<PersonBadge> {
    let mut out: Vec<PersonBadge> = v.get("badges").and_then(Value::as_array).map(|a| a.iter().filter_map(|b| {
        let id = s(b, "badge_id")?;
        Some(PersonBadge { id, icon: s(b, "icon").unwrap_or_default(), color: s(b, "color").unwrap_or_default(), label: s(b, "label").unwrap_or_default().chars().take(48).collect(), sort_order: b.get("sort_order").and_then(Value::as_i64).unwrap_or(0) })
    }).collect()).unwrap_or_default();
    out.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then_with(|| a.id.cmp(&b.id)));
    out.truncate(6);
    out
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Friends {
    pub accepted: Vec<Person>,
    pub incoming: Vec<Person>,
    pub outgoing: Vec<Person>,
    pub blocked: Vec<Person>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presence {
    /// online · away · dnd · offline
    pub status: String,
    pub custom_text: Option<String>,
    pub custom_emoji: Option<String>,
    pub game: Option<String>,
    pub on_mobile: bool,
    /// ISO instant the custom status clears (server-enforced; mirrored on read).
    pub custom_expires_at: Option<String>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

fn person(v: &Value, id_key: &str, at_key: &str) -> Option<Person> {
    Some(Person {
        user_id: s(v, id_key)?,
        username: s(v, "username").unwrap_or_else(|| "Someone".into()),
        discriminator: v.get("discriminator").and_then(Value::as_u64).map(|d| d.min(9999) as u32),
        friend_table_id: s(v, "friend_table_id")?,
        at: s(v, at_key),
        badges: parse_badges(v),
    })
}

/// Desktop/shared `parseUserTag`: `Name#1234`, name 3–32 of [A-Za-z0-9_].
pub fn parse_user_tag(input: &str) -> Option<(String, u32)> {
    let (name, num) = input.trim().split_once('#')?;
    let ok_name = (3..=32).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let ok_num = num.len() == 4 && num.chars().all(|c| c.is_ascii_digit());
    if !(ok_name && ok_num) {
        return None;
    }
    Some((name.to_owned(), num.parse().ok()?))
}

fn parse_presence(v: &Value) -> Option<(String, Presence)> {
    let id = s(v, "user_id")?;
    Some((id, Presence {
        status: s(v, "status").unwrap_or_else(|| "offline".into()),
        custom_text: s(v, "custom_status_text"),
        custom_emoji: s(v, "custom_status_emoji"),
        game: s(v, "game_name").or_else(|| s(v, "current_game")),
        on_mobile: v.get("on_mobile").and_then(Value::as_bool).unwrap_or(false),
        custom_expires_at: s(v, "custom_status_expires_at"),
    }))
}

impl Engine {
    /// The last list this device saw (store cache), so the page renders offline and instantly.
    pub fn friends(&self) -> Option<Friends> {
        let raw = self.with_read(|s| repo::meta_get(s.conn(), CACHE_KEY)).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn presence(&self, user_id: &str) -> Presence {
        let mut p = self.presence.lock().unwrap().get(user_id).cloned().unwrap_or_else(|| Presence { status: "offline".into(), ..Default::default() });
        // Yourself (a self-chat row, a "you" tile): your chosen status, as desktop draws it; the presence map never lists you.
        if self.user_id().as_deref() == Some(user_id) { p.status = crate::server_mod::own_presence_status(&self.own_status_cached().status); }
        // An expired custom status is nothing (desktop `activeCustom`), even before the server's
        // own clear reaches us.
        if crate::own_profile::is_expired(p.custom_expires_at.as_deref(), cl_net::api::now_ms()) {
            p.custom_text = None;
            p.custom_emoji = None;
            p.custom_expires_at = None;
        }
        p
    }

    /// Incoming friend requests not yet announced (marks them). The first call on a fresh
    /// install only records what is already pending, so old requests never notify.
    pub fn take_friend_notices(&self) -> Vec<Person> {
        let Some(f) = self.friends() else { return vec![] };
        let key = "friend_notified_v1";
        let raw = self.with_store(|s| repo::meta_get(s.conn(), key)).ok().flatten();
        let seen: Option<Vec<String>> = raw.as_deref().and_then(|j| serde_json::from_str(j).ok());
        let ids: Vec<String> = f.incoming.iter().map(|p| p.friend_table_id.clone()).collect();
        // ios-nse: compare-and-set, so the app and its Notification Service Extension never both announce the same request.
        if !self.with_store(|s| repo::meta_cas(s.conn(), key, raw.as_deref(), &serde_json::to_string(&ids).unwrap_or_default())).unwrap_or(false) { return vec![] }
        let Some(seen) = seen else { return vec![] };
        f.incoming.into_iter().filter(|p| !seen.contains(&p.friend_table_id)).collect()
    }

    /// `GET /friends`: refresh the cache, the users table (names) and the presence map.
    pub async fn refresh_friends(&self) -> Result<Friends> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/friends", None::<&()>, true).await?;
        let list = |k: &str, id: &str, at: &str| -> Vec<Person> {
            v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| person(x, id, at)).collect()).unwrap_or_default()
        };
        let f = Friends {
            accepted: list("accepted", "user_id", "friends_since"),
            incoming: list("pending_incoming", "requester_id", "requested_at"),
            outgoing: list("pending_outgoing", "recipient_id", "requested_at"),
            blocked: list("blocked", "user_id", "blocked_at"),
        };
        {
            let mut p = self.presence.lock().unwrap();
            for x in v.get("accepted").and_then(Value::as_array).into_iter().flatten() {
                if let Some((id, pr)) = parse_presence(x) {
                    // A live event beats the list's snapshot of the users table.
                    p.entry(id).or_insert(pr);
                }
            }
        }
        for (k, id_key) in [("accepted", "user_id"), ("pending_incoming", "requester_id"), ("pending_outgoing", "recipient_id")] {
            for x in v.get(k).and_then(Value::as_array).into_iter().flatten() {
                if let Some(id) = x.get(id_key).and_then(Value::as_str) {
                    self.note_avatar(id, x);
                }
            }
        }
        let json = serde_json::to_string(&f).map_err(|e| SyncError::State(e.to_string()))?;
        self.with_store(|st| -> cl_store::Result<()> {
            for p in f.accepted.iter().chain(&f.incoming).chain(&f.outgoing).chain(&f.blocked) {
                repo::upsert_user(st.conn(), &p.user_id, Some(&p.username), None)?;
            }
            repo::meta_set(st.conn(), CACHE_KEY, &json)
        })?;
        self.emit(EngineEvent::FriendsChanged);
        self.emit(EngineEvent::ConversationsChanged); // names may have changed
        self.activity_friends_loaded();
        self.warm_avatars();
        Ok(f)
    }

    /// AddFriendModal: `Name#1234` → `POST /friends/request`. Errors carry desktop's copy.
    pub async fn send_friend_request(&self, tag: &str) -> Result<()> {
        let input = tag.trim();
        if input.is_empty() {
            return Err(SyncError::State("Please enter a username".into()));
        }
        let Some((username, discriminator)) = parse_user_tag(input) else { return Err(SyncError::State("Format: Username#1234".into())) };
        if self.my_tag().is_some_and(|t| t.eq_ignore_ascii_case(&format!("{username}#{discriminator:04}"))) {
            // Desktop SELF_FRIEND_ERRORS (rotating); the first line.
            return Err(SyncError::State("That’s your own tag. Request not sent.".into()));
        }
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, "/friends/request", Some(&serde_json::json!({ "target_username": username, "target_discriminator": discriminator })), true).await?;
        let _ = self.refresh_friends().await;
        Ok(())
    }

    pub async fn accept_friend(&self, friend_table_id: &str) -> Result<()> {
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, "/friends/accept", Some(&serde_json::json!({ "friend_id": friend_table_id })), true).await?;
        let _ = self.refresh_friends().await;
        Ok(())
    }

    /// Decline a request, cancel your own, or remove a friend (all `DELETE /friends/:userId`).
    pub async fn remove_friend(&self, user_id: &str) -> Result<()> {
        let _: Value = self.api.request(cl_net::reqwest::Method::DELETE, &format!("/friends/{}", urlencoding(user_id)), None::<&()>, true).await?;
        let _ = self.refresh_friends().await;
        Ok(())
    }

    pub async fn set_blocked(&self, user_id: &str, blocked: bool) -> Result<()> {
        let path = if blocked { "/friends/block" } else { "/friends/unblock" };
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, path, Some(&serde_json::json!({ "target_id": user_id })), true).await?;
        let _ = self.refresh_friends().await;
        Ok(())
    }

    /// Presence and friendship events from the gateway; returns whether it handled `name`.
    pub(crate) fn on_social_event(&self, name: &str, data: &Value) -> bool {
        match name {
            "user:status_changed" => {
                if let Some((id, p)) = parse_presence(data) {
                    self.presence.lock().unwrap().insert(id, p);
                    self.emit(EngineEvent::FriendsChanged);
                    self.activity_observe();
                }
            }
            "user:friends_status_batch" | "presence:snapshot" => {
                let rows = if name == "presence:snapshot" { data.get("users") } else { Some(data) };
                let complete = data.get("complete").and_then(Value::as_bool) == Some(true);
                let mut p = self.presence.lock().unwrap();
                if complete {
                    crate::server_mod::set_presence_authoritative(true);
                    // A complete snapshot: anyone missing from it is offline.
                    let fresh: HashMap<String, Presence> = rows.and_then(Value::as_array).into_iter().flatten().filter_map(parse_presence).collect();
                    *p = fresh;
                } else {
                    for (id, pr) in rows.and_then(Value::as_array).into_iter().flatten().filter_map(parse_presence) {
                        p.insert(id, pr);
                    }
                }
                drop(p);
                self.emit(EngineEvent::FriendsChanged);
                self.activity_observe();
            }
            // A group's roster / title / picture changed: re-read the conversations (and forget the
            // cached recipient list so the next send reaches the new members).
            "group:updated" | "group:member_added" => {
                if let Some(id) = data.get("conversation_id").and_then(Value::as_str) {
                    self.rosters.lock().unwrap().remove(id);
                }
                let e = self.arc();
                tokio::spawn(async move {
                    let _ = e.sync_conversations().await;
                });
            }
            // A friend (or you, on another device) changed picture / name: update what the rows read.
            "user:avatar_updated" => {
                if let Some(id) = data.get("user_id").and_then(Value::as_str).filter(|i| crate::avatars::valid_id(i)) {
                    self.note_avatar(id, data);
                    self.emit(EngineEvent::FriendsChanged);
                    self.emit(EngineEvent::ConversationsChanged);
                    self.activity_record(id, crate::friend_activity::Kind::Avatar, None);
                }
            }
            "user:username_updated" => {
                if let (Some(id), Some(name)) = (data.get("user_id").and_then(Value::as_str).filter(|i| crate::avatars::valid_id(i)), data.get("username").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= 64)) {
                    let _ = self.with_store(|s| repo::upsert_user(s.conn(), id, Some(name), None));
                    self.activity_record(id, crate::friend_activity::Kind::Renamed, Some(name.chars().take(64).collect()));
                    // Rows (DM titles, headers, member lists) read the stored name: redraw now.
                    self.emit(EngineEvent::FriendsChanged);
                    self.emit(EngineEvent::ConversationsChanged);
                    let e = self.arc();
                    tokio::spawn(async move {
                        let _ = e.refresh_friends().await;
                        let _ = e.sync_me().await;
                        let _ = e.sync_conversations().await;
                    });
                    self.emit(EngineEvent::FriendsChanged);
                    self.emit(EngineEvent::ConversationsChanged);
                }
            }
            // Listening / watching live in the core now (friend_activity.rs); the UI hears
            // `friend_activity:changed`.
            "friend:listening" | "friend:watching" => self.on_listening_event(name, data),
            "user:cosmetics_updated" | "user:high_five" | "announcements:changed" | "gift:updated" | "app:suspended" | "presence:self" => {
                if name == "user:high_five" {
                    if let Some(from) = data.get("from_user_id").and_then(Value::as_str) {
                        self.activity_record(from, crate::friend_activity::Kind::HighFive, None);
                    }
                }
                // `presence:self` (own status changed on another device): adopt it into the status cache the notification rules read
                // (status DND / Away auto-pause). Desktop adopts it the same way (`ownStatusSync.onSelfEvent`); without this the cache
                // only moved when the Profile screen happened to re-read it, so a DND picked on the PC did not hold this phone's banners.
                if name == "presence:self" {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.own_status().await; });
                }
                self.emit(EngineEvent::Live { name: name.to_string(), data_json: data.to_string() });
            }
            "friend:request" | "friend:accepted" | "friend:removed" => {
                // Who may receive from you changed (desktop invalidates its recipient bundles on `friend:removed`).
                if name == "friend:removed" { self.rosters.lock().unwrap().clear(); }
                let e = self.arc();
                tokio::spawn(async move {
                    let _ = e.refresh_friends().await;
                    let _ = e.sync_conversations().await;
                });
            }
            _ => return false,
        }
        true
    }
}

fn urlencoding(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_parse_like_shared() {
        assert_eq!(parse_user_tag(" Dawson#8437 "), Some(("Dawson".into(), 8437)));
        assert_eq!(parse_user_tag("ab#1234"), None);
        assert_eq!(parse_user_tag("name#123"), None);
        assert_eq!(parse_user_tag("na me#1234"), None);
        assert_eq!(parse_user_tag("Zed_9#0007"), Some(("Zed_9".into(), 7)));
    }

    use crate::engine::{keys as k, EngineConfig};
    use cl_net::ApiConfig;

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [3; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap();
        e.with_store(|s| repo::meta_set(s.conn(), k::USER_ID, "me").unwrap());
        e
    }

    fn cache(e: &Engine, incoming: &[&str]) {
        let f = Friends { incoming: incoming.iter().map(|id| Person { user_id: format!("u-{id}"), username: id.to_string(), friend_table_id: id.to_string(), ..Default::default() }).collect(), ..Default::default() };
        e.with_store(|s| repo::meta_set(s.conn(), CACHE_KEY, &serde_json::to_string(&f).unwrap())).unwrap();
    }

    #[test]
    fn friend_notices_announce_only_new_requests_once() {
        let e = engine();
        assert!(e.take_friend_notices().is_empty(), "no friends list yet");
        cache(&e, &["a"]);
        assert!(e.take_friend_notices().is_empty(), "the first look only records what is already pending");
        cache(&e, &["a", "b"]);
        let n = e.take_friend_notices();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].username, "b");
        assert!(e.take_friend_notices().is_empty(), "each request is announced once");
        cache(&e, &[]);
        assert!(e.take_friend_notices().is_empty());
        cache(&e, &["a"]);
        assert_eq!(e.take_friend_notices().len(), 1, "a request that returns after being cleared is new again");
    }

    #[test]
    fn mentions_and_key_warnings_are_counted_per_conversation() {
        let e = engine();
        e.with_store(|s| {
            let c = s.conn();
            repo::upsert_conversation(c, &repo::Conversation { id: "g".into(), kind: "group".into(), title: Some("G".into()), other_user_id: None, created_at: "t0".into(), last_order_at: None, hidden_at: None }).unwrap();
            for (id, text, at) in [("m1", "hi <@u:me:Me>", "t1"), ("m2", "hello all", "t2"), ("m3", "@everyone lunch", "t3")] {
                repo::insert_message(c, &repo::Message {
                    id: id.into(), conversation_id: "g".into(), author_user_id: Some("them".into()), author_device_id: None, kind: "text".into(),
                    content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.into(), order_at: at.into(), status: "received".into(),
                    edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
                }).unwrap();
            }
        });
        assert_eq!(e.mention_count("g"), 2);
        assert_eq!(e.unread_count("g"), 3);
        e.mark_read("g").unwrap();
        assert_eq!(e.mention_count("g"), 0);
        assert!(!e.key_warning("u-x"));
        e.with_store(|s| repo::meta_set(s.conn(), "key_warn:u-x", "1")).unwrap();
        assert!(e.key_warning("u-x"));
    }

    /// perf-1: the SQL fast path of `mention_count` (no keywords) counts exactly what the Rust scan (`mentions_me`) does.
    #[test]
    fn the_sql_mention_count_equals_the_rust_scan() {
        let e = engine();
        let rows = [("m1", "them", "text", "hi <@u:me:Me> there"), ("m2", "them", "text", "<@u:someone:Other> only"), ("m3", "them", "text", "x @here y"),
                    ("m4", "them", "text", "@Everyone shouted"), ("m5", "me", "text", "@everyone from me"), ("m6", "them", "text", "plain"),
                    ("m7", "them", "text", "<@u:me2:Nope> prefix of me"), ("m8", "them", "image", "@everyone in a non-text row"), ("m9", "them", "text", "@everyone")];
        e.with_store(|s| {
            let c = s.conn();
            repo::upsert_conversation(c, &repo::Conversation { id: "g".into(), kind: "group".into(), title: Some("G".into()), other_user_id: None, created_at: "t0".into(), last_order_at: None, hidden_at: None }).unwrap();
            for (i, (id, who, kind, text)) in rows.iter().enumerate() {
                let at = format!("t{}", i + 1);
                repo::insert_message(c, &repo::Message {
                    id: (*id).into(), conversation_id: "g".into(), author_user_id: Some((*who).into()), author_device_id: None, kind: (*kind).into(),
                    content_json: "{}".into(), body_text: Some((*text).into()), sent_at: at.clone(), order_at: at, status: "received".into(),
                    edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
                }).unwrap();
            }
        });
        let me = e.user_id().unwrap_or_default();
        let scan = e.with_read(|s| repo::unread_texts(s.conn(), "g", &me)).unwrap().iter().filter(|t| crate::text::mentions_me(t, &me)).count() as u32;
        assert_eq!(scan, 3, "the fixture: m1, m3, m9 ping (m5 is mine, m8 is not text, m4 is another case)");
        assert_eq!(e.mention_count("g"), scan);
    }
}

#[cfg(test)]
mod badge_tests {
    use super::*;
    #[test]
    fn friend_badges_parse_sort_and_cap() {
        let v = serde_json::json!({ "badges": [
            { "badge_id": "b", "icon": "star", "color": "gold", "label": "Founder", "sort_order": 5 },
            { "badge_id": "a", "icon": "bug", "color": "red", "label": "Tester", "sort_order": 5 },
            { "badge_id": "egg-hunter", "icon": "egg", "color": "pink", "label": "Egg hunter", "sort_order": 1000 },
            { "icon": "no id" }
        ]});
        let b = parse_badges(&v);
        assert_eq!(b.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "b", "egg-hunter"]);
        assert_eq!(parse_badges(&serde_json::json!({})).len(), 0);
        let many = serde_json::json!({ "badges": (0..9).map(|i| serde_json::json!({"badge_id": format!("b{i}"), "sort_order": i})).collect::<Vec<_>>() });
        assert_eq!(parse_badges(&many).len(), 6);
        // The cached list round-trips and an old cache without badges still loads.
        let p = person(&serde_json::json!({ "user_id": "u", "friend_table_id": "t", "username": "x", "badges": [{"badge_id":"a"}] }), "user_id", "at").unwrap();
        assert_eq!(p.badges.len(), 1);
        let old: Person = serde_json::from_str(r#"{"user_id":"u","username":"x","discriminator":null,"friend_table_id":"t","at":null}"#).unwrap();
        assert!(old.badges.is_empty());
    }
}
