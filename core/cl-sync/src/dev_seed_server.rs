//! DEV ONLY (perf measurement, iPhone speed lane D): a big server in the cache, so opening a server with
//! ~60 channels is measurable on a simulator without a network. Writes only the servers / layout caches (and
//! a few per-channel notification / mute records) of THIS engine's database, and refuses an account database
//! exactly like `dev_seed_bulk`: the only user id it accepts is none yet or `demo-me`.
use cl_store::repo;

use crate::engine::{keys as k, Engine, EngineEvent};
use crate::servers::{layout_key, Category, Channel, Server, ServerLayout, SERVERS_KEY};
use crate::{Result, SyncError};

/// Hard cap: this is a measuring aid, not a load generator.
pub const MAX_SEED_CHANNELS: u32 = 400;

impl Engine {
    /// A server `server_id` owned by `demo-me` with `channels` channels: text channels spread over categories (two of
    /// them with a sub-category), a Calls category, ~1 in 7 text channels unread (every 5th of those with mentions),
    /// a few with their own notification level or a mute. Deterministic. Replaces any earlier seed of the same id.
    pub fn dev_seed_server(&self, server_id: &str, channels: u32) -> Result<()> {
        if self.user_id().as_deref().is_some_and(|u| u != "demo-me") {
            return Err(SyncError::State("refusing to seed an account database".into()));
        }
        if server_id.is_empty() || channels == 0 || channels > MAX_SEED_CHANNELS {
            return Err(SyncError::State("dev_seed_server: bad arguments".into()));
        }
        self.with_store(|st| -> Result<()> {
            repo::meta_set(st.conn(), k::USER_ID, "demo-me")?;
            repo::meta_set(st.conn(), k::DEVICE_ID, "demo-device")?;
            Ok(())
        })?;
        let (layout, server) = build(server_id, channels);
        let mut list: Vec<Server> = self.servers().unwrap_or_default();
        list.retain(|s| s.server_id != server_id);
        list.push(server);
        self.cache_put_pub(SERVERS_KEY, &list)?;
        self.cache_put_pub(&layout_key(server_id), &layout)?;
        // Per-channel records (what the old open read once per text channel).
        for c in layout.channels.iter().filter(|c| c.kind == "text") {
            let n = index_of(&c.channel_id);
            if n % 11 == 3 { self.set_channel_notif_override(&c.channel_id, Some(crate::server_ext::NotifMode::Mentions))?; }
            if n % 17 == 5 { self.mute_set(&c.channel_id, crate::timed_mute::MuteDuration::Forever)?; }
        }
        self.emit(EngineEvent::ServersChanged);
        Ok(())
    }
}

fn index_of(channel_id: &str) -> u32 { channel_id.rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(0) }

fn build(server_id: &str, channels: u32) -> (ServerLayout, Server) {
    let names = ["welcome", "rules", "general", "random", "dev", "design", "music", "games", "memes", "help", "news", "builds", "bugs", "ideas", "off-topic"];
    // 6 text categories; categories 1 and 3 each own one sub-category. The last 15% of channels are calls channels.
    let calls_n = (channels / 7).max(1).min(channels.saturating_sub(1));
    let text_n = channels - calls_n;
    let mut cats: Vec<Category> = Vec::new();
    let mut mk = |id: String, name: String, kind: &str, pos: i64, parent: Option<String>| {
        cats.push(Category { category_id: id, name, kind: kind.into(), position: pos, parent_category_id: parent, ..Default::default() });
    };
    for i in 0..6 { mk(format!("{server_id}-cat-{i}"), format!("Category {i}"), "text", i as i64, None); }
    mk(format!("{server_id}-sub-1"), "Sub one".into(), "text", 0, Some(format!("{server_id}-cat-1")));
    mk(format!("{server_id}-sub-3"), "Sub three".into(), "text", 0, Some(format!("{server_id}-cat-3")));
    mk(format!("{server_id}-cat-calls"), "Calls".into(), "huddle", 100, None);
    let homes: Vec<String> = ["cat-0", "cat-1", "sub-1", "cat-2", "cat-3", "sub-3", "cat-4", "cat-5"].iter().map(|s| format!("{server_id}-{s}")).collect();
    let mut chans: Vec<Channel> = Vec::new();
    for n in 0..text_n {
        let unread = if n % 7 == 2 { 1 + n % 9 } else { 0 };
        chans.push(Channel {
            channel_id: format!("{server_id}-ch-{n}"), server_id: server_id.into(), kind: "text".into(),
            name: format!("{}-{n}", names[n as usize % names.len()]), category_id: Some(homes[n as usize % homes.len()].clone()), position: (n / 8) as i64,
            my_permissions: "0".into(), view_scope: "all".into(), unread, mentions: if unread > 0 && n % 5 == 2 { 1 } else { 0 },
            ..Default::default()
        });
    }
    for n in 0..calls_n {
        chans.push(Channel {
            channel_id: format!("{server_id}-ch-{}", text_n + n), server_id: server_id.into(), kind: "huddle".into(),
            name: format!("Call room {n}"), category_id: Some(format!("{server_id}-cat-calls")), position: n as i64,
            my_permissions: "0".into(), view_scope: "all".into(), starter_can_rename: true, ..Default::default()
        });
    }
    let layout = ServerLayout { categories: cats, channels: chans, dividers: vec![], layout_supported: true, category_look_supported: false };
    let server = Server { server_id: server_id.into(), name: format!("Perf server ({channels})"), owner_user_id: Some("demo-me".into()), ..Default::default() };
    (layout, server)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;

    fn engine() -> std::sync::Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [6; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "ios".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap()
    }

    #[test]
    fn seeds_the_requested_channel_count_and_a_tree() {
        let e = engine();
        e.dev_seed_server("perf-1", 60).unwrap();
        let l = e.server_layout("perf-1").unwrap();
        assert_eq!(l.channels.len(), 60);
        assert!(l.channels.iter().any(|c| c.kind == "huddle") && l.channels.iter().any(|c| c.unread > 0 && c.mentions > 0));
        assert_eq!(e.servers().unwrap().len(), 1);
        assert!(e.can_manage_channels("perf-1"), "owner manages");
        assert!(e.channel_list_view("perf-1", true).is_some());
        // some per-channel records exist (what the old open read per channel)
        assert!((0..60).any(|n| e.channel_notif_override(&format!("perf-1-ch-{n}")).is_some()));
    }

    #[test]
    fn reseeding_replaces_not_duplicates() {
        let e = engine();
        e.dev_seed_server("perf-1", 20).unwrap();
        e.dev_seed_server("perf-1", 30).unwrap();
        assert_eq!(e.servers().unwrap().len(), 1);
        assert_eq!(e.server_layout("perf-1").unwrap().channels.len(), 30);
    }

    #[test]
    fn refuses_an_account_database() {
        let e = engine();
        e.with_store(|s| repo::meta_set(s.conn(), k::USER_ID, "real-user-id").unwrap());
        assert!(e.dev_seed_server("perf-1", 60).is_err());
        assert!(e.server_layout("perf-1").is_none());
        assert!(e.servers().is_none());
    }

    #[test]
    fn rejects_bad_sizes() {
        let e = engine();
        assert!(e.dev_seed_server("", 10).is_err());
        assert!(e.dev_seed_server("x", 0).is_err());
        assert!(e.dev_seed_server("x", MAX_SEED_CHANNELS + 1).is_err());
    }
}
