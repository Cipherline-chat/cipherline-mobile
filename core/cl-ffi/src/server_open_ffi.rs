//! iPhone speed lane D: everything the server panel draws its first frame from, in ONE call (was ~8 calls plus one
//! `channel_notif_override` per text channel, all on the main thread). The app runs `server_open` on a worker (`engineIO`)
//! and the sheet/column renders from the result. Each field is exactly what the matching single call returns, so the
//! two paths cannot drift: this is composed from them, not a second implementation.
use super::*;

/// One collapsed header's rollup (the map `category_header_rollup` was called for, per collapsed id).
#[derive(uniffi::Record)]
pub struct ServerOpenRollupFfi {
    pub category_id: String,
    pub rollup: HeaderRollupFfi,
}

/// The server panel's whole first read.
#[derive(uniffi::Record)]
pub struct ServerOpenFfi {
    pub layout: Option<ServerLayoutFfi>,
    pub mute: MuteViewFfi,
    pub tree: Option<ChannelTreeFfi>,
    /// Only for the ids in `collapsed` that have something unread.
    pub rollups: Vec<ServerOpenRollupFfi>,
    pub unread: Vec<UnreadEntryFfi>,
    /// Text channels whose own notification level is `none` (what `channel_notif_override == "none"` selected).
    pub notif_none: Vec<String>,
    pub access: SettingsAccessFfi,
    pub can_create_invite: bool,
}

#[uniffi::export]
impl ClEngine {
    /// The server panel's first read in one call: layout, mute view, tree, collapsed headers' rollups, unread anchors,
    /// per-channel "none" overrides, settings access and the invite bit. `collapsed` = the collapsed (sub-)category ids.
    pub fn server_open(&self, server_id: String, collapsed: Vec<String>) -> ServerOpenFfi {
        use super::channel_layout_ffi::{badge_of, tree_ffi};
        use cl_sync::channel_layout as cl;
        let e = &*self.engine;
        let mute = self.mute_view(server_id.clone());
        let set: std::collections::HashSet<String> = collapsed.iter().cloned().collect();
        // The cached layout is parsed ONCE and shared by the layout, the tree, the rollups and the unread model (each single call parses it again).
        let (layout, tree, rollups, unread, notif_none) = match e.server_layout(&server_id) {
            None => (None, None, Vec::new(), Vec::new(), Vec::new()),
            Some(l) => {
                let manage = e.can_manage_channels(&server_id);
                let vm = cl::list_view(&l, manage);                          // the tree keeps empty categories for a manager
                let vf_owned = manage.then(|| cl::list_view(&l, false));     // rollups + unread never do
                let vf = vf_owned.as_ref().unwrap_or(&vm);
                let tree = tree_ffi(e, &l, &vm, manage);
                let rollups = collapsed.iter().filter_map(|id| {
                    cl::header_rollup(&vf.tree, id, &|c| badge_of(e, &l, c)).map(|(kind, count)| ServerOpenRollupFfi { category_id: id.clone(), rollup: HeaderRollupFfi { kind, count } })
                }).collect();
                let unread = cl::unread_model(&vf.tree, &set, &|c| badge_of(e, &l, c)).into_iter()
                    .map(|x| UnreadEntryFfi { key: x.key, kind: x.kind, mentions: x.mentions, count: x.count, channel_id: x.channel_id, expand: x.expand })
                    .collect();
                let none = l.channels.iter().filter(|c| c.kind == "text" && e.channel_notif_override(&c.channel_id).is_some_and(|m| m.as_str() == "none")).map(|c| c.channel_id.clone()).collect();
                (Some(super::layout_ffi(e, l.clone())), Some(tree), rollups, unread, none)
            }
        };
        let access = self.server_settings_access(server_id.clone());
        let can_create_invite = self.srv_access(server_id).can_create_invite;
        ServerOpenFfi { layout, mute, tree, rollups, unread, notif_none, access, can_create_invite }
    }

    /// DEV ONLY (perf measurement): a server with `channels` channels in the SEPARATE demo database (refuses an account DB).
    pub fn dev_seed_server(&self, server_id: String, channels: u32) -> Result<(), ClError> {
        Ok(self.engine.dev_seed_server(&server_id, channels)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(account: bool) -> Arc<ClEngine> {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("cl-srvopen-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let e = ClEngine::open(EngineSettings {
            db_path: d.join("core.db").to_string_lossy().into(), db_key: vec![8u8; 32],
            api_base_url: "http://127.0.0.1:9/v1".into(), ws_url: "ws://127.0.0.1:9/v1/ws".into(), app_version: "0.0.0".into(), platform: "test".into(),
            device_name: "test".into(), attest_secret: None, extra_roots_pem: None, media_dir: d.join("media").to_string_lossy().into(), resolve_overrides: vec![],
        }).unwrap();
        if account { e.engine.with_store(|s| cl_store::repo::meta_set(s.conn(), "user_id", "real-account").unwrap()); }
        e
    }

    #[test]
    fn batch_equals_the_single_calls() {
        let e = open(false);
        e.dev_seed_server("s1".into(), 60).unwrap();
        let cat0 = "s1-cat-0".to_string();
        let collapsed = vec![cat0.clone(), "s1-sub-1".to_string(), "not-a-category".to_string()];
        let b = e.server_open("s1".into(), collapsed.clone());
        let lay = e.server_layout("s1".into()).unwrap();
        assert_eq!(b.layout.as_ref().unwrap().channels.len(), lay.channels.len());
        assert_eq!(b.layout.as_ref().unwrap().channels.len(), 60);
        let tr = e.server_channel_tree("s1".into()).unwrap();
        assert_eq!(b.tree.as_ref().unwrap().channel_count, tr.channel_count);
        assert_eq!(b.tree.as_ref().unwrap().categories.len(), tr.categories.len());
        let single_un = e.channel_unread_model("s1".into(), collapsed.clone());
        assert_eq!(b.unread.iter().map(|u| (u.key.clone(), u.count, u.mentions)).collect::<Vec<_>>(), single_un.iter().map(|u| (u.key.clone(), u.count, u.mentions)).collect::<Vec<_>>());
        assert!(!b.unread.is_empty());
        for id in &collapsed {
            let one = e.category_header_rollup("s1".into(), id.clone());
            let got = b.rollups.iter().find(|r| &r.category_id == id);
            assert_eq!(one.as_ref().map(|r| (r.kind.clone(), r.count)), got.map(|r| (r.rollup.kind.clone(), r.rollup.count)), "rollup {id}");
        }
        let none: Vec<String> = lay.channels.iter().filter(|c| c.kind == "text" && e.channel_notif_override(c.channel_id.clone()).as_deref() == Some("none")).map(|c| c.channel_id.clone()).collect();
        assert_eq!(b.notif_none, none);
        assert_eq!(b.mute.muted_channels, e.mute_view("s1".into()).muted_channels);
        assert!(!b.mute.muted_channels.is_empty(), "the seed mutes a few channels");
        assert_eq!(b.access.can_open, e.server_settings_access("s1".into()).can_open);
        assert_eq!(b.can_create_invite, e.srv_access("s1".into()).can_create_invite);
    }

    #[test]
    fn unknown_server_is_empty_not_a_failure() {
        let e = open(false);
        let b = e.server_open("nope".into(), vec!["x".into()]);
        assert!(b.layout.is_none() && b.tree.is_none() && b.unread.is_empty() && b.rollups.is_empty() && b.notif_none.is_empty());
    }

    #[test]
    fn ffi_seeder_refuses_an_account_database() {
        let e = open(true);
        assert!(e.dev_seed_server("s1".into(), 60).is_err());
        assert!(e.server_layout("s1".into()).is_none());
    }

    /// Measurement, not a gate: `cargo test -p cl-ffi server_open_timing -- --ignored --nocapture`. Counts the engine calls the old open made
    /// (7 + one per text channel) against the one `server_open`, and times both on this machine (a phone is several times slower).
    #[test]
    #[ignore]
    fn server_open_timing() {
        let e = open(false);
        e.dev_seed_server("s1".into(), 60).unwrap();
        let coll = vec!["s1-cat-0".to_string()];
        let old = |e: &ClEngine| {
            let mut calls = 0;
            let l = e.server_layout("s1".into()); calls += 1;
            let _ = e.mute_view("s1".into()); calls += 1;
            let _ = e.server_channel_tree("s1".into()); calls += 1;
            for id in &coll { let _ = e.category_header_rollup("s1".into(), id.clone()); calls += 1; }
            let _ = e.channel_unread_model("s1".into(), coll.clone()); calls += 1;
            for c in l.iter().flat_map(|l| l.channels.iter()).filter(|c| c.kind == "text") { let _ = e.channel_notif_override(c.channel_id.clone()); calls += 1; }
            let _ = e.server_settings_access("s1".into()); calls += 1;
            let _ = e.srv_access("s1".into()); calls += 1;
            calls
        };
        let n = 200;
        let t = std::time::Instant::now(); let mut calls = 0; for _ in 0..n { calls = old(&e); }
        let old_us = t.elapsed().as_micros() as f64 / n as f64;
        let t = std::time::Instant::now(); for _ in 0..n { let _ = e.server_open("s1".into(), coll.clone()); }
        let new_us = t.elapsed().as_micros() as f64 / n as f64;
        println!("TIMING old: {calls} calls, {old_us:.0} us per open | new: 1 call, {new_us:.0} us per open");
    }
}
