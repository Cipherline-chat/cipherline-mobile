//! The engine object the apps hold: one per signed-in account.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use cl_net::dto::ConversationDevice;
use cl_net::{Api, ApiConfig, ConnState, Gateway, GatewayEvent, GatewayStop, TokenPair, TokenSink};
use cl_store::{repo, ReadPool, Reader, Store};
use tokio::sync::{broadcast, mpsc};

use crate::Result;

#[derive(Clone)]
pub struct EngineConfig {
    /// `None` = an encrypted in-memory database (tests, headless tools).
    pub db_path: Option<PathBuf>,
    /// The raw SQLCipher key, from the platform keystore.
    pub db_key: [u8; 32],
    pub api: ApiConfig,
    /// Shown in Settings → Devices on every other device.
    pub device_name: String,
    /// Where downloaded attachment CIPHERTEXT is cached (`None` = no disk cache, tests).
    pub media_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    Connection(ConnState),
    /// Rows changed in these conversations — re-read them.
    MessagesChanged(Vec<String>),
    ConversationsChanged,
    /// The friends list or someone's presence changed — re-read them.
    FriendsChanged,
    /// A gateway event the core only relays (payload as JSON): `user:cosmetics_updated`,
    /// `friend:listening`, `friend:watching`, `user:high_five`, `announcements:changed`, `app:suspended`, `presence:self` (own status changed on another device).
    Live { name: String, data_json: String },
    /// The server list or a server's layout / unread changed.
    ServersChanged,
    /// New channel keys were installed for these channels — re-decrypt their history.
    ChannelKeysChanged(Vec<String>),
    /// An attachment's transfer state or progress (0..=1) changed.
    Media { message_id: String, conversation_id: String, state: String, progress: f32 },
    /// The server ended the session (refresh rejected, device revoked): sign out.
    SessionEnded(String),
    /// The server requires a newer app.
    UpgradeRequired,
    Diagnostic(String),
    /// Who is typing in this conversation changed — re-read `typing_label`.
    Typing(String),
    /// Data that syncs between this account's own devices changed (a slot name: `personal_saves`,
    /// `gif_library`, `personal_emojis`, `profile_notes`) — re-read it.
    OwnDataChanged(String),
    /// A call is ringing: a verified `call_key` from someone else for a live call arrived (via
    /// the socket, or via the pull a `{t:call}` push triggered). Show the incoming-call UI.
    IncomingCall(crate::calls::IncomingCall),
    /// A ring stopped: timed out (15 s), the call ended, it was answered on another device, or
    /// it was dismissed / answered here. Stop the ringtone and remove the incoming-call UI.
    CallRingStopped { call_id: String, reason: crate::calls::RingStop },
    /// `call:ended` (or the `call_end` push): the call is over for everyone. Hang up if in it.
    CallEnded { call_id: String },
    /// `call:answered_elsewhere`: another of this account's devices answered.
    CallAnsweredElsewhere { call_id: String },
    /// `call:solo_kick`: the server removed you after 15 minutes alone — show "removed for inactivity".
    CallSoloKick { call_id: String },
    /// The key of a call changed (a joiner's key arrived, or a rotation): re-read `call_key` and
    /// install the new epoch's key in LiveKit.
    CallKeyChanged { conversation_id: String, call_id: String, epoch: i64 },
    /// Somebody's camera / screen-share / mute / deafen changed in a voice channel.
    CallMediaState { channel_id: String, call_id: Option<String>, user_id: String, camera: bool, screen_share: bool, muted: bool, deafened: bool, server_muted: bool, server_deafened: bool },
    /// Who is in which voice channel changed (`None` = a re-seed: re-read all).
    VoiceStateChanged { channel_id: Option<String> },
    /// `server:removed`: you were kicked / banned from a server, or it was deleted
    /// (`reason`: `kick` | `ban` | `deleted`). The local clean-up has already run.
    ServerRemoved { server_id: String, server_name: String, reason: String },
    /// `huddle:force_move`: a moderator moved you into another call. If you are in `from_call_id`
    /// (or, when absent, any Calls call), leave that room WITHOUT a leave request and enter
    /// `call_id` with the enclosed LiveKit token (still behind the channel-key gate).
    CallForceMove(crate::calls::ForceMove),
    /// `huddle:force_disconnect`: a moderator disconnected you (or, `reason == "creator_left"`,
    /// the call's creator ended it). `call_id` is the room (a voice channel's session id);
    /// `channel_id` the Calls / voice channel. Leave if you are in it; show `notice`.
    CallForceDisconnect { call_id: String, channel_id: String, notice_title: String, notice: String },
    /// `referral:redeemed`: someone finished signup with this account's referral link.
    ReferralRedeemed { username: String, discriminator: Option<u32> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInStep {
    SignedIn,
    TwoFactorRequired { method: String, pending_token: String },
    VerificationRequired { email: String },
}

pub(crate) mod keys {
    pub const USER_ID: &str = "user_id";
    pub const DEVICE_ID: &str = "device_id";
    pub const ACCESS: &str = "access_token";
    pub const REFRESH: &str = "refresh_token";
    pub const IDENTITY_SEED: &str = "identity_seed_hex";
    pub const REGISTRATION_ID: &str = "registration_id";
    pub const BUNDLE_UPLOADED: &str = "bundle_uploaded";
    pub const KEYS_CHECKED_MS: &str = "keys_checked_ms";
}

pub struct Engine {
    pub(crate) store: crate::store_cell::StoreCell,
    /// Read-only connections for UI queries (None = in-memory / no WAL: reads use `store`).
    pub(crate) readers: Option<ReadPool>,
    #[cfg(test)]
    pub(crate) _test_dir: Option<tempfile::TempDir>,
    pub(crate) api: Arc<Api>,
    pub(crate) cfg: EngineConfig,
    events: broadcast::Sender<EngineEvent>,
    pub(crate) gateway: Mutex<Option<Gateway>>,
    /// The platform's "can this app use the network right now?" (battery-3); None until the app provides one. Asked only by a relaxed (background) dial.
    net_probe: Mutex<Option<cl_net::gateway::NetProbe>>,
    pub(crate) drain_gate: tokio::sync::Mutex<()>,
    pub(crate) drain_again: AtomicBool,
    pub(crate) outbox_gate: tokio::sync::Mutex<()>,
    /// One key-upkeep run at a time (account.rs `maintain_keys`).
    pub(crate) keys_gate: tokio::sync::Mutex<()>,
    pub(crate) outbox_again: AtomicBool,
    /// Server ids being fetched because the server pinned them (see `fetch_channel_rows_by_ids`). Per engine.
    pub(crate) wanted_ids: Mutex<std::collections::HashSet<String>>,
    /// Outbox ids of status-emoji shares the server accepted but nobody of the friend received (settled without a ledger row). Per engine.
    pub(crate) skipped_shares: Mutex<std::collections::BTreeSet<String>>,
    /// When the last rate-limited "no one-time prekey" note was emitted (ms). Per engine.
    pub(crate) spk_only_note_ms: std::sync::atomic::AtomicI64,
    /// Whether the API takes `permission_overrides` on a channel / category create (server_admin.rs): 0 unknown, 1 yes, 2 no. Per session; reset on (re)connect.
    pub(crate) create_overrides_cap: std::sync::atomic::AtomicU8,
    pub(crate) rosters: Mutex<HashMap<String, (Instant, Vec<ConversationDevice>)>>,
    /// Identity warnings derived from the server's device directory: this session only (see `raise_session_identity_warning`).
    pub(crate) session_warn: Mutex<HashMap<String, (String, String, String)>>,
    pub(crate) media_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Where first-frame avatar stills go when it is not `media_dir` (iOS: the App Group cache the notification extension reads; the
    /// app's own `media_dir` is in its private sandbox, which the extension cannot see). See `avatars.rs`.
    pub(crate) still_dir: Mutex<Option<std::path::PathBuf>>,
    /// scroll-fix-2: bounds concurrent attachment downloads, newest request first (media_gate.rs).
    pub(crate) download_gate: Arc<crate::media_gate::DownloadGate>,
    pub(crate) presence: Mutex<HashMap<String, crate::friends::Presence>>,
    /// Friends' listening / watching records + the Recent timeline (friend_activity.rs; memory only).
    pub(crate) activity: Mutex<crate::friend_activity::ActivityState>,
    pub(crate) typing: Mutex<crate::typing::TypingState>,
    /// A retention sweep is running (retention.rs).
    pub(crate) sweeping: std::sync::atomic::AtomicBool,
    /// Other members' read cursors (conversation → user → ms), from live `message:read` events —
    /// desktop's `readReceipts` (in memory, not seeded).
    /// Until this instant (ms) no banner is built: other devices' read state has not been refreshed yet after a
    /// (re)connect, so a message already read elsewhere could ring here. Cleared by `refresh_read_state`.
    pub(crate) notify_hold_until: std::sync::atomic::AtomicI64,
    /// One `take_notifications` pass at a time (see there).
    pub(crate) take_gate: Mutex<()>,
    /// What the UI may be told about the connection (conn_judge.rs: a blip is silent) and the timer generation for its next look.
    pub(crate) conn: Mutex<crate::conn_judge::ConnJudge>,
    /// calls-4: dials skipped because the OS reported no usable network (a NOTE, not an error): summarised on the next `conn: drop` line.
    pub(crate) dial_skips: std::sync::atomic::AtomicU32,
    pub(crate) conn_gen: std::sync::atomic::AtomicU64,
    /// Whether the last read-state refresh fully succeeded (false: banners were built from the freshest state we had).
    pub(crate) read_state_ok: std::sync::atomic::AtomicBool,
    /// late-notif: a wake pass began and no read-cursor refresh has succeeded since. While set, `take_notifications` withholds a chat whose
    /// unread message is old (`STALE_UNVERIFIED_MS`): another device may have read it and this phone cannot know yet.
    pub(crate) read_state_unverified: std::sync::atomic::AtomicBool,
    /// late-notif: the gateway socket is open right now (a read made while it is not is queued, see read_queue.rs).
    /// late-notif: the age past which an unread message is withheld while read cursors are unverified (tests move it).
    pub(crate) stale_unverified_ms: std::sync::atomic::AtomicI64,
    /// item 7: when the last wake pass began (ms). While a pass is recent and the server said another device is attentive, nothing is announced.
    pub(crate) last_wake_ms: std::sync::atomic::AtomicI64,
    pub(crate) socket_open: std::sync::atomic::AtomicBool,
    pub(crate) read_flush_running: std::sync::atomic::AtomicBool,
    pub(crate) receipts: Mutex<std::collections::HashMap<String, std::collections::HashMap<String, i64>>>,
    pub(crate) me: Weak<Engine>,
    /// Own-device sync scheduling (own_sync).
    pub(crate) own_sync: crate::own_sync::OwnSyncState,
    /// Achievements tracker runtime (achievements/engine.rs).
    pub(crate) achievements: crate::achievements::AchievementsRt,
    /// Calls: the call key store, rings, the active call, voice rosters (calls/).
    pub(crate) calls: Mutex<crate::calls::CallsState>,
    /// Woken whenever a call key lands (`wait_for_call_key`).
    pub(crate) call_key_notify: tokio::sync::Notify,
    /// Client send rate limit + 429 cooldown (chat_perms.rs).
    pub(crate) send_limit: Mutex<crate::chat_perms::SendLimiter>,
    /// Reactions that failed for good (chat_perms.rs).
    pub(crate) failed_reactions: Mutex<Vec<crate::chat_perms::FailedReaction>>,
    pub(crate) last_entitlement_refresh: std::sync::atomic::AtomicI64,
    /// When the foreground sweep (key pull, layout asks, unread reconcile) last ran (`nudge`).
    pub(crate) last_foreground_sweep: std::sync::atomic::AtomicI64,
    /// bg-wake-4: when a backgrounded nudge last started a wake pass.
    pub(crate) last_bg_nudge: std::sync::atomic::AtomicI64,
    /// Battery: the periodic self-heal sweeps (key serve / key check / periodic rotation / retention) do not run while the app is in the
    /// background (nothing is looking, and FCM + the live socket event cover real work); one that was skipped is made up on the next
    /// foreground (`nudge`). `bg_gate` is off in unit tests, whose engines never report a foreground.
    pub(crate) bg_sweeps_skipped: std::sync::atomic::AtomicBool,
    /// 0xdead10cc: something database-backed was skipped while the gate was up (a socket event, a pull): `resume_db` makes it up once.
    pub(crate) db_missed: AtomicBool,
    pub(crate) bg_gate: std::sync::atomic::AtomicBool,
    /// True only after the app said it is backgrounded (`set_attention(Some(false))`); an engine that never reported (cli, tests) is not.
    pub(crate) in_background: std::sync::atomic::AtomicBool,
    /// presence-wake: the last thing the app said about being on screen, kept on the ENGINE (-1 = never told, 0 = background, 1 = foreground), so a
    /// gateway created later (`start` after the platform already reported, a restart after sign-in) opens with it instead of an unknown.
    pub(crate) told_attention: std::sync::atomic::AtomicI8,
    /// A socket (re)opened while backgrounded ran the lean pass (`lean_open`); the UI-only half is made up on the next foreground.
    pub(crate) open_deferred: std::sync::atomic::AtomicBool,
    /// battery-3: a backgrounded app closes its socket after a grace (bg_socket.rs) and counts what it did in the background.
    pub(crate) bgs: crate::bg_socket::BgSocket,
    /// Servers with a follow-up key pull scheduled (`channels.rs schedule_deferred_key_pull`): one chain per server.
    pub(crate) deferred_key_pulls: Mutex<std::collections::HashSet<String>>,
    /// Desktop `firstKeyRequestTimeRef`: channel -> when its first still-unanswered key ask was made (key_fallback.rs).
    pub(crate) first_key_ask: Mutex<std::collections::HashMap<String, i64>>,
    /// Channel history coverage (session state; see history_cov.rs).
    pub(crate) channel_cov: Mutex<std::collections::HashMap<String, crate::history_cov::Coverage>>,
    /// A sign-in held back until the person confirms removing another account's local data
    /// (account_switch.rs).
    pub(crate) pending_switch: Mutex<Option<crate::account_switch::PendingSwitch>>,
    /// Proximity sign-in / local-network transfer: the one active session and its observable state (near/).
    pub(crate) near: crate::near::NearRt,
    /// Passkey ceremonies in flight (passkeys.rs) and the recovery state (recovery.rs).
    pub(crate) passkeys: crate::passkeys::PasskeyRt,
    pub(crate) recovery: crate::recovery::RecoveryRt,
    /// ios-nse: cross-process state (lean mode, the refresh-lease holder id, the suspension hold). See xproc.rs.
    pub(crate) xproc: crate::xproc::XprocState,
}

struct StoreTokenSink(Weak<Engine>);

impl TokenSink for StoreTokenSink {
    fn on_refreshed(&self, t: &TokenPair) {
        if let Some(e) = self.0.upgrade() {
            // The rotated pair MUST reach the database even if the suspension gate went up while the refresh was in flight: the server
            // has already invalidated the old refresh token, and a reused one revokes every session of the account.
            let s = e.store.lock_critical().unwrap();
            let _ = repo::meta_set(s.conn(), keys::ACCESS, &t.access);
            let _ = repo::meta_set(s.conn(), keys::REFRESH, &t.refresh);
        }
    }
    fn on_session_ended(&self, reason: &str) {
        if let Some(e) = self.0.upgrade() {
            e.end_session(reason);
        }
    }
    fn stored(&self) -> Option<Option<TokenPair>> {
        self.0.upgrade().and_then(|e| e.stored_tokens())
    }
    fn try_lease(&self) -> bool {
        self.0.upgrade().is_none_or(|e| e.try_refresh_lease())
    }
    fn release_lease(&self) {
        if let Some(e) = self.0.upgrade() { e.release_refresh_lease(); }
    }
}

impl Engine {
    /// The server ended this session (device revoked, refresh refused): forget the tokens so a
    /// cold start lands on sign-in instead of a stale "signed in" app that can never connect
    /// (ut-daily: after "This device was signed out." a relaunch restored the dead session).
    /// Keys and history stay in the encrypted store, like a user sign-out.
    pub(crate) fn end_session(&self, reason: &str) {
        self.stop();
        self.reset_session_state();
        crate::session_reset::reset_process_state_on_session_end();
        self.api.set_tokens(None);
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            repo::meta_delete(s.conn(), keys::ACCESS)?;
            repo::meta_delete(s.conn(), keys::REFRESH)
        });
        self.emit(EngineEvent::SessionEnded(reason.to_owned()));
    }

    /// Open the database and restore any saved session. Does not touch the network.
    pub fn open(cfg: EngineConfig) -> Result<Arc<Self>> {
        // Franking commits to text + its link previews (desktop textWithEmbeds); cl-crypto needs our link finder for that.
        crate::link_embeds::install_franking_hook();
        // Tests run on a REAL file database by default, so UI reads take the read-only WAL pool (and a
        // `with_read` closure that writes fails here, not on a phone). `CL_TEST_MEMORY_DB=1` restores the
        // old in-memory engine for comparison. The directory is removed when the engine drops.
        #[cfg(test)]
        let (cfg, test_dir) = {
            let mut cfg = cfg;
            let mut dir = None;
            if cfg.db_path.is_none() && std::env::var_os("CL_TEST_MEMORY_DB").is_none() {
                let d = tempfile::tempdir().expect("test db dir");
                cfg.db_path = Some(d.path().join("c.db"));
                dir = Some(d);
            }
            (cfg, dir)
        };
        let store = match &cfg.db_path {
            Some(p) => Store::open(p, &cfg.db_key)?,
            None => Store::open_in_memory(&cfg.db_key)?,
        };
        // `CL_DISABLE_READ_POOL` = the pre-pool behaviour (every read on the writer): a debug A/B
        // switch for the benchmark script, never set in production.
        let readers = if std::env::var_os("CL_DISABLE_READ_POOL").is_some() { None } else { store.read_pool() };
        let api = Api::new(cfg.api.clone())?;
        let (events, _) = broadcast::channel(256);
        let engine = Arc::new_cyclic(|me| Self {
            store: crate::store_cell::StoreCell::new(store),
            readers,
            #[cfg(test)]
            _test_dir: test_dir,
            api,
            cfg,
            events,
            gateway: Mutex::new(None),
            net_probe: Mutex::new(None),
            drain_gate: tokio::sync::Mutex::new(()),
            drain_again: AtomicBool::new(false),
            outbox_gate: tokio::sync::Mutex::new(()),
            keys_gate: tokio::sync::Mutex::new(()),
            outbox_again: AtomicBool::new(false),
            wanted_ids: Mutex::new(Default::default()),
            skipped_shares: Mutex::new(Default::default()),
            spk_only_note_ms: std::sync::atomic::AtomicI64::new(0),
            create_overrides_cap: std::sync::atomic::AtomicU8::new(crate::server_admin::CREATE_OVERRIDES_UNKNOWN),
            rosters: Mutex::new(HashMap::new()),
            session_warn: Mutex::new(HashMap::new()),
            media_locks: Mutex::new(HashMap::new()),
            still_dir: Mutex::new(None),
            download_gate: crate::media_gate::DownloadGate::new(crate::media_gate::MAX_CONCURRENT_DOWNLOADS),
            presence: Mutex::new(HashMap::new()),
            activity: Mutex::new(Default::default()),
            typing: Mutex::new(Default::default()),
            sweeping: std::sync::atomic::AtomicBool::new(false),
            notify_hold_until: std::sync::atomic::AtomicI64::new(0),
            take_gate: Mutex::new(()),
            conn: Mutex::new(crate::conn_judge::ConnJudge::new()),
            dial_skips: std::sync::atomic::AtomicU32::new(0),
            conn_gen: std::sync::atomic::AtomicU64::new(0),
            read_state_ok: std::sync::atomic::AtomicBool::new(true),
            read_state_unverified: std::sync::atomic::AtomicBool::new(false),
            stale_unverified_ms: std::sync::atomic::AtomicI64::new(crate::push::STALE_UNVERIFIED_MS),
            last_wake_ms: std::sync::atomic::AtomicI64::new(0),
            socket_open: std::sync::atomic::AtomicBool::new(false),
            read_flush_running: std::sync::atomic::AtomicBool::new(false),
            bg_sweeps_skipped: std::sync::atomic::AtomicBool::new(false),
            db_missed: AtomicBool::new(false),
            bg_gate: std::sync::atomic::AtomicBool::new(!cfg!(test)),
            in_background: std::sync::atomic::AtomicBool::new(false),
            told_attention: std::sync::atomic::AtomicI8::new(-1),
            open_deferred: std::sync::atomic::AtomicBool::new(false),
            bgs: Default::default(),
            deferred_key_pulls: Mutex::new(Default::default()),
            first_key_ask: Mutex::new(Default::default()),
            receipts: Mutex::new(Default::default()),
            own_sync: Default::default(),
            achievements: Default::default(),
            calls: Mutex::new(crate::calls::CallsState::new()),
            call_key_notify: tokio::sync::Notify::new(),
            send_limit: Mutex::new(Default::default()),
            failed_reactions: Mutex::new(Vec::new()),
            last_entitlement_refresh: std::sync::atomic::AtomicI64::new(0),
            last_foreground_sweep: std::sync::atomic::AtomicI64::new(0),
            last_bg_nudge: std::sync::atomic::AtomicI64::new(0),
            channel_cov: Mutex::new(std::collections::HashMap::new()),
            pending_switch: Mutex::new(None),
            near: Default::default(),
            passkeys: Default::default(),
            recovery: Default::default(),
            xproc: Default::default(),
            me: me.clone(),
        });
        engine.api.set_token_sink(Arc::new(StoreTokenSink(engine.me.clone())));
        {
            let s = engine.store.lock().unwrap();
            let c = s.conn();
            if let (Some(a), Some(r)) = (repo::meta_get(c, keys::ACCESS)?, repo::meta_get(c, keys::REFRESH)?) {
                engine.api.set_tokens(Some(TokenPair { access: a, refresh: r }));
            }
            engine.api.set_device_id(repo::meta_get(c, keys::DEVICE_ID)?);
        }
        engine.bg_install_tap();
        engine.conn_install_reach_tap();
        Ok(engine)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }

    pub(crate) fn emit(&self, e: EngineEvent) {
        // Troubleshooting logs: every failure the engine reports is also kept (bounded, in memory).
        if let EngineEvent::Diagnostic(d) = &e {
            // A note (a skipped dial the OS made pointless) is not a failure: counted, summarised on the next `conn: drop` line.
            if crate::diagnostics::is_note(d) { self.dial_skips.fetch_add(1, Ordering::Relaxed); }
            else { crate::diagnostics::record_delivery(crate::diagnostics::kind_of(d), d); }
        }
        // ios-nse: the lean process (Notification Service Extension) remembers what it changed, for the app to re-read.
        if self.is_lean() { self.note_dirty(&e); }
        let _ = self.events.send(e);
    }

    pub(crate) fn arc(&self) -> Arc<Engine> {
        self.me.upgrade().expect("engine alive while in use")
    }

    pub(crate) fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.with_read(|r| repo::meta_get(r.conn(), key))?)
    }

    pub fn user_id(&self) -> Option<String> {
        self.meta(keys::USER_ID).ok().flatten()
    }

    pub fn device_id(&self) -> Option<String> {
        self.meta(keys::DEVICE_ID).ok().flatten()
    }

    pub fn is_signed_in(&self) -> bool {
        self.api.tokens().is_some() && self.user_id().is_some()
    }

    /// Run `f` against the database through the WRITER connection. Use it for anything that
    /// writes, and for read-then-write sequences that must not see a stale snapshot. It shares
    /// one lock with the sync engine, so a UI read here waits for a draining transaction.
    pub fn with_store<T>(&self, f: impl FnOnce(&Store) -> T) -> T {
        f(&self.store.lock().unwrap())
    }

    /// Run a READ-ONLY query for the UI. Goes through a read-only WAL connection, so it never
    /// waits for the sync engine's writes; it sees everything committed before it started (a
    /// write that has returned is always visible). Writes inside `f` fail (`query_only`).
    /// Falls back to the writer for in-memory databases and while the pool is closed (wipe).
    pub fn with_read<T>(&self, f: impl FnOnce(&Reader) -> T) -> T {
        let mut f = Some(f);
        if let Some(pool) = &self.readers {
            if let Some(v) = pool.with(|c| (f.take().expect("f is taken once"))(&Reader::new(c))) {
                return v;
            }
        }
        let f = f.expect("pool did not run f");
        let s = self.store.lock().unwrap();
        f(&Reader::new(s.conn()))
    }

    /// Give the write-ahead log back: after a burst of writes, when the app goes to the
    /// background. PASSIVE — never blocks a reader; skipped if the writer is busy right now.
    pub(crate) fn checkpoint_wal(&self) {
        // Suspended (backgrounded): the close checkpoints, and a reopen just to checkpoint would only be closed again.
        if self.store.is_suspended() { return; }
        if let Some(s) = self.store.try_lock_open() {
            let _ = s.checkpoint();
        }
    }

    /// Connect the realtime gateway and keep the account in sync until [`Engine::stop`].
    /// Must be called on a Tokio runtime.
    pub fn start(&self) {
        let mut slot = self.gateway.lock().unwrap();
        if slot.is_some() {
            return;
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        // A call in progress keeps the socket as fresh as in the foreground even while the app is backgrounded (call events ride it);
        // otherwise a backgrounded phone's redials back off to 60 s (cl-net `backoff_relaxed`: delivery is by push, not by this socket).
        let call_me = self.me.clone();
        let needs_socket: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || call_me.upgrade().is_none_or(|e| e.active_call().is_some()));
        // Read through the slot at ask time, so a probe provided after `start` (or replaced) is used by the running gateway.
        let probe_me = self.me.clone();
        let net_usable: cl_net::gateway::NetProbe = Arc::new(move || {
            let p = probe_me.upgrade()?.net_probe.lock().unwrap().clone()?;
            p()
        });
        let gw = Gateway::spawn_probed(self.api.clone(), tx, needs_socket, net_usable);
        // presence-wake: the platform may have reported before this start (set_attention with no gateway was a no-op, so a phone that said
        // "foreground" first opened as unknown = background, and one that said "background" first opened unknown). Carry what it said.
        match self.told_attention.load(Ordering::Relaxed) { -1 => {}, a => gw.set_attention(Some(a == 1)) }
        *slot = Some(gw);
        let me = self.me.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                let Some(engine) = me.upgrade() else { break };
                engine.on_gateway_event(ev);
            }
        });
        // Anything queued while offline is due now.
        let _ = repo::outbox_retry_now(self.store.lock().unwrap().conn(), cl_net::api::now_ms());
        // ios-stability: a send a kill interrupted is resumed NOW, not when the socket first opens (a flaky first connect left it "sending").
        self.requeue_orphan_sends();
        self.spawn_outbox_flush();
        drop(slot);
        self.purge_ephemeral_rows();
        // A13: plaintext share-outbox copies nothing points at any more (a failed / abandoned share) go on every start.
        { let me = self.me.clone(); tokio::task::spawn_blocking(move || { if let Some(e) = me.upgrade() { e.sweep_share_outbox(); } }); }
        self.spawn_retention_timer();
        self.spawn_key_serve_timer();
        self.spawn_key_prefetch_timers();
        self.spawn_key_check_timer();
        self.spawn_periodic_rotation_timer();
        // Key deliveries a previous run left owed (persisted) are finished now.
        self.resume_owed_after_start();
        self.spawn_entitlement_refresh(true);
    }

    /// Mirror the server's entitlements (paid/trial vs free). On start always; on foreground at
    /// most once a minute. Fails closed: a failed fetch keeps the last known value.
    pub(crate) fn spawn_entitlement_refresh(&self, force: bool) {
        let now = cl_net::api::now_ms();
        let last = self.last_entitlement_refresh.swap(now, std::sync::atomic::Ordering::Relaxed);
        if !force && now - last < 60_000 {
            self.last_entitlement_refresh.store(last, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        let e = self.arc();
        tokio::spawn(async move {
            let _ = e.refresh_entitlements().await;
        });
    }

    pub(crate) fn on_gateway_event(&self, ev: GatewayEvent) {
        // 0xdead10cc: the process is suspending / suspended (the database gate is up). Every handler below reads or writes the database
        // (and the pull they trigger would ACK what a refused read made look empty), so none runs: the socket's own bookkeeping
        // (state, the connection judge) does not touch the database, everything else is skipped and made up by `resume_db`.
        if self.db_refused() {
            match ev {
                GatewayEvent::State(s) => {
                    self.socket_open.store(s == ConnState::Open, Ordering::Relaxed);
                    self.conn_feed(&mut |j, now| { j.on_state(now, &s); None });
                }
                GatewayEvent::Lost { cause } => self.conn_feed(&mut |j, now| { j.on_lost(now, &cause); None }),
                GatewayEvent::DialFailed { cause, .. } => self.conn_feed(&mut |j, _| { j.on_dial_failed(&cause); None }),
                _ => {}
            }
            return;
        }
        match ev {
            GatewayEvent::State(s) => {
                self.bg_note_state(&s);
                self.socket_open.store(s == ConnState::Open, Ordering::Relaxed);
                if s == ConnState::Open {
                    // phone-battery-keys: the link works: a "no answer" back-off the key / count passes were holding is stale.
                    self.cooldown_link_proven();
                    // late-notif: reads made while the socket was down go to the server first.
                    self.spawn_flush_reads();
                    // The API may have been upgraded while the socket was down: probe `permission_overrides` again on the next create.
                    self.create_overrides_cap.store(crate::server_admin::CREATE_OVERRIDES_UNKNOWN, Ordering::Relaxed);
                    // A (re)connect may have missed `message:new` triggers: pull, flush, refresh. No banner until
                    // what other devices read meanwhile is known (cleared by `refresh_read_state`, or after 5 s).
                    self.hold_notifications(5_000);
                    self.spawn_drain();
                    self.spawn_outbox_flush();
                    // battery-2: a socket that (re)opens while the app is backgrounded (the OS cut it and let it back, or a pod rolled) runs only
                    // what DELIVERY needs: pull, read state, the per-channel reconcile. The reads that only feed screens nobody is looking at
                    // (friends, own profile, voice roster, key maintenance, own-device slots, listening) are made up ONCE on the next foreground.
                    let lean = self.lean_open();
                    if lean { self.open_deferred.store(true, Ordering::Relaxed); }
                    let e = self.arc();
                    tokio::spawn(async move {
                        let _ = e.sync_conversations().await;
                        if lean {
                            // bg-wake-4: the same minimal pass a push wake runs (DMs, ONE cross-server unread, delta pages for what changed), single flight
                            // with it. The old lean open read every server's counts twice, the server list (which spawned a key pull + serve pass per
                            // server) and the per-server reconcile: ~60 requests per OS cut of the socket.
                            let _ = e.wake_coalesced_as(false).await;
                            e.emit(EngineEvent::MessagesChanged(Vec::new()));
                            return;
                        }
                        e.refresh_read_state().await;
                        // Banners held back until now may go out (what is still unread, nothing read elsewhere).
                        e.emit(EngineEvent::MessagesChanged(Vec::new()));
                        // Friends, the own profile and the server list are independent reads: one round trip instead of three in a row
                        // (speed-pass; each used to wait for the one before it on every (re)connect).
                        let _ = tokio::join!(e.refresh_friends(), e.sync_me(), e.refresh_servers());
                        // Belt and braces (delivery_reconcile.rs): the server's per-channel state against this phone's, every channel.
                        e.reconcile_delivery("open").await;
                        // (Counts and mentions for what arrived while the socket was down: `refresh_read_state` above re-reads every server's
                        // layout, and a layout read with unread channels starts the background page reconcile.)
                        let _ = e.refresh_voice_participants().await;
                        let _ = e.maintain_keys(false).await;
                    });
                    if !lean {
                        // key-parity: a (re)connect in the foreground files the key asks for EVERY channel of every server this device lacks
                        // a key for (desktop's connect-time sweep), not only for the channels the person opens. Never from the lean
                        // background open: that one is made up by `catch_up_open_deferred`.
                        let e = self.arc();
                        tokio::spawn(async move {
                            // After the server list has been read, spread over ~0-2 s so a pod roll does not align every device.
                            let jitter = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64 % 2000).unwrap_or(0);
                            tokio::time::sleep(std::time::Duration::from_millis(1500 + jitter)).await;
                            e.prefetch_all_servers(false).await;
                        });
                        // Own-device data (pins, GIFs, emojis, notes): pull what the other devices changed.
                        self.spawn_own_sync();
                        // Friends' activity: the seeds that follow are a baseline; re-read listening.
                        self.activity_on_open();
                    }
                    // Channels read this session may have missed live events while the socket was
                    // down: fetch each one's newest page again (desktop useRealtime refetches on
                    // reconnect). A newest page that does not join the loaded history leaves a
                    // history gap row (history_cov), never a silent hole.
                    // bg-wake-4: not in the background (8 newest pages of 100 rows per OS cut of the socket, for screens nobody sees; the wake pass reads what changed).
                    let ids: Vec<String> = if lean { Vec::new() } else { self.channel_cov.lock().unwrap().keys().take(8).cloned().collect() };
                    if !ids.is_empty() {
                        let e = self.arc();
                        tokio::spawn(async move {
                            for id in ids {
                                if let Some(sid) = e.server_of_channel(&id) { let _ = e.sync_channel(&sid, &id, None).await; }
                            }
                        });
                    }
                }
                if s != ConnState::Open { self.demote_live_tops(); }
                self.conn_feed(&mut |j, now| j.on_state(now, &s));
            }
            GatewayEvent::Lost { cause } => self.conn_feed(&mut |j, now| { j.on_lost(now, &cause); None }),
            GatewayEvent::DialFailed { cause, .. } => self.conn_feed(&mut |j, _| { j.on_dial_failed(&cause); None }),
            GatewayEvent::Stalled { ms } => self.emit(EngineEvent::Diagnostic(format!(
                "conn: the socket task was not scheduled for {:.1}s (the process or the core's runtime stalled)", ms as f64 / 1000.0
            ))),
            GatewayEvent::Event { name, data } => match name.as_str() {
                // A heartbeat answer proves the link works end to end: an older "the OS says no network" verdict is stale.
                "presence:ack" => self.conn_feed(&mut |j, now| { j.on_round_trip(now); None }),
                "message:new" => self.spawn_drain(),
                // The retired server-relayed history sync (old clients still send these). History moves only
                // by the own-device LAN transfer now (near/own.rs): no prompt, no request, no state, no import.
                // A legacy `transfer_key_b64` / wrapped key in `device:approved` is never read (history_offer.rs tests).
                "device:history_request" | "device:approved" | "device:history_declined" => {}
                // Device approval (live on desktop: useRealtime -> DeviceApprovalHost / Devices pane):
                // a new device is waiting / asked for a reset / a request ended. Only a re-read
                // trigger: the requests themselves come from GET /devices/pending (the server's
                // record), never from this frame, so a forged frame cannot plant a prompt.
                "device:approval_pending" | "device:reset_requested" | "device:approval_resolved" | "device:recovery_pending" => {
                    if name == "device:approval_resolved" { self.recovery_on_resolved(&data); }
                    self.emit(EngineEvent::OwnDataChanged(crate::device_trust::SLOT.into()));
                }
                // Account recovery completed (a passkey, or the authenticator after its wait): "A new device was added by recovery" with Sign it out.
                "device:recovery_signin" => {
                    self.rosters.lock().unwrap().clear();
                    if let Some(j) = crate::recovery::recovery_signin_json(&data) { self.emit(EngineEvent::Live { name: "device:recovery_signin".into(), data_json: j }); }
                    self.emit(EngineEvent::OwnDataChanged(crate::device_trust::SLOT.into()));
                }
                // Server v14: a passkey was added to / removed from the account. Only a notice; the list itself is re-read from the server.
                "account:passkey_changed" => {
                    if let Some(j) = crate::recovery::passkey_changed_json(&data) { self.emit(EngineEvent::Live { name: "account:passkey_changed".into(), data_json: j }); }
                }
                // A device was just linked by QR sign-in (desktop: "New device linked" warning toast).
                "device:linked" => {
                    // This account's own device list changed: every cached recipient list is suspect.
                    self.rosters.lock().unwrap().clear();
                    if let Some(j) = crate::device_trust::device_linked_json(&data) {
                        self.emit(EngineEvent::Live { name: "device:linked".into(), data_json: j });
                    }
                    // The own-device ledger flags the new device too: re-read it now.
                    self.emit(EngineEvent::OwnDataChanged(crate::device_trust::SLOT.into()));
                }
                // Another of THIS account's devices wrote an own-device slot (mutes, themes, ...): a content-free "pull now"
                // (`{slot, updated_at}`, nothing else). Only the slot NAME is read, and only to pick which slot to re-pull from the
                // server: a forged frame can at worst trigger one metadata probe.
                "own_slot:changed" => {
                    if let Some(slot) = data.get("slot").and_then(|v| v.as_str()).filter(|s| s.len() <= 32) { self.own_sync_on_nudge(slot); }
                }
                "typing:start" | "typing:stop" => self.on_typing_event(&name, &data),
                "message:read" => {
                    // Only our own reads move our cursor (other members' reads are receipts).
                    let me = self.user_id();
                    let reader = data.get("reader_user_id").and_then(|v| v.as_str());
                    if me.is_some() && reader == me.as_deref() {
                        if let (Some(c), Some(at)) = (data.get("conversation_id").and_then(|v| v.as_str()), data.get("last_read_at").and_then(|v| v.as_str())) {
                            self.apply_read_cursor(c, at);
                        }
                    } else if let (Some(c), Some(r)) = (data.get("conversation_id").and_then(|v| v.as_str()), reader) {
                        // Someone else read up to here: a receipt ("Seen").
                        let at = data.get("last_read_at").and_then(|v| v.as_str()).and_then(cl_crypto::time::parse_iso_ms).unwrap_or_else(cl_net::api::now_ms);
                        let changed = {
                            let mut m = self.receipts.lock().unwrap();
                            let e = m.entry(c.to_owned()).or_default().entry(r.to_owned()).or_insert(0);
                            if at > *e { *e = at; true } else { false }
                        };
                        if changed { self.emit(EngineEvent::MessagesChanged(vec![c.to_owned()])); }
                    }
                }
                "conversation:created" | "conversation:updated" | "conversation:member_added" | "conversation:member_left" => {
                    if let Some(id) = data.get("conversation_id").and_then(|v| v.as_str()) {
                        self.rosters.lock().unwrap().remove(id);
                    }
                    let e = self.arc();
                    tokio::spawn(async move {
                        let _ = e.sync_conversations().await;
                    });
                }
                other => {
                    if !self.on_call_event(other, &data) && !self.on_social_event(other, &data) && !self.on_onboarding_event(other, &data) {
                        self.on_server_event(other, &data);
                    }
                }
            },
            GatewayEvent::Diagnostic(d) => self.emit(EngineEvent::Diagnostic(d)),
            GatewayEvent::Stopped(why) => match why {
                GatewayStop::SessionRevoked => self.end_session("This device was signed out."),
                GatewayStop::SignedOut => self.end_session("Your session expired."),
                GatewayStop::UpgradeRequired => self.emit(EngineEvent::UpgradeRequired),
                GatewayStop::AttestationRequired => self.emit(EngineEvent::Diagnostic("The server requires an official build.".into())),
                GatewayStop::Shutdown => {}
            },
        }
    }

    /// Feed the connection judge (conn_judge.rs) and tell the UI what changed. `f` returns the record of an outage that just
    /// ended (written to the troubleshooting log). Arms one timer for the judge's next deadline (grace / minimum display time).
    pub(crate) fn conn_feed(&self, f: &mut dyn FnMut(&mut crate::conn_judge::ConnJudge, i64) -> Option<crate::conn_judge::DropRecord>) {
        use crate::conn_judge::Shown;
        let now = cl_net::api::now_ms();
        let (rec, changed, wake, quiet) = {
            let mut j = self.conn.lock().unwrap();
            let rec = f(&mut j, now);
            let changed = j.evaluate(now).map(|sh| match sh {
                Shown::Quiet => ConnState::Open,
                Shown::Connecting => ConnState::Connecting,
                Shown::Reconnecting => ConnState::Reconnecting { in_ms: 0, attempt: 0 },
                Shown::Paused => ConnState::Paused,
                Shown::Stopped => ConnState::Stopped,
            });
            (rec, changed, j.next_wake(now), matches!(j.shown(), Shown::Quiet))
        };
        let reconnected = rec.is_some();
        if let Some(r) = rec {
            let mut line = r.line();
            let skipped = self.dial_skips.swap(0, Ordering::Relaxed);
            if skipped > 0 { line.push_str(&format!(" skipped_dials={skipped}")); }
            self.emit(EngineEvent::Diagnostic(line));
        }
        match changed {
            Some(c) => self.emit(EngineEvent::Connection(c)),
            // A silent blip is over: the screens that refresh on "connected again" (announcements, level, gate) still hear it, and the UI
            // state does not move (Open -> Open).
            None if reconnected && quiet => self.emit(EngineEvent::Connection(ConnState::Open)),
            None => {}
        }
        let gen = self.conn_gen.fetch_add(1, Ordering::AcqRel) + 1;
        if let (Some(at), Ok(h)) = (wake, tokio::runtime::Handle::try_current()) {
            let e = self.arc();
            h.spawn(async move {
                tokio::time::sleep(Duration::from_millis((at - cl_net::api::now_ms()).max(1) as u64)).await;
                if e.conn_gen.load(Ordering::Acquire) == gen { e.conn_feed(&mut |_, _| None); }
            });
        }
    }

    /// An API request reached the server (or could not). Only fed to the judge while it could matter (an outage in progress or a notice up).
    pub(crate) fn conn_note_reach(&self, reached: bool) {
        if !self.conn.lock().unwrap().wants_http_verdicts() { return; }
        self.conn_feed(&mut |j, now| { if reached { j.on_http_ok(now) } else { j.on_http_fail(now) }; None });
    }

    /// Provide (or clear) the platform's cheap, synchronous "is the network usable for this app right now?" (`Some(false)` = the OS blocks it,
    /// `None` = cannot say). Only a backgrounded, call-less gateway asks it, right before a redial; see `Gateway::spawn_probed`.
    pub fn set_net_probe(&self, probe: Option<cl_net::gateway::NetProbe>) {
        *self.net_probe.lock().unwrap() = probe;
    }

    /// The OS's verdict on the default network (Android `NET_CAPABILITY_VALIDATED`, iOS `NWPath.status == .satisfied`).
    pub fn os_network(&self, validated: bool) {
        self.conn_feed(&mut |j, now| j.on_os_network(now, validated));
        // Ask the socket now whether it still works: a healthy answer (the ack, a round trip) beats a pessimistic verdict (an unvalidated
        // network can still carry our traffic), a missing one is the proof the notice needs.
        if !validated {
            if let Some(g) = self.gateway.lock().unwrap().as_ref() { g.probe(); }
        }
    }

    /// The gateway's own state, as it is (the UI gets the judged one: a blip is silent). For the troubleshooting screen.
    pub fn connection_raw(&self) -> String {
        format!("{:?}", self.conn.lock().unwrap().raw())
    }

    /// App came to the foreground / network came back.
    pub fn nudge(&self) {
        // phone-battery-keys: foreground / network back: a "no answer" back-off from the dead link is stale (a 429 / 5xx one stays).
        self.cooldown_link_proven();
        // battery-3: a nudge leaves a paused gateway; if the app is still backgrounded the grace starts over.
        self.bg_socket_unpaused();
        if let Some(g) = self.gateway.lock().unwrap().as_ref() {
            g.nudge();
        }
        let _ = repo::outbox_retry_now(self.store.lock().unwrap().conn(), cl_net::api::now_ms());
        self.spawn_outbox_flush();
        // Foreground / network back: whatever the socket could not tell us meanwhile (no 60 s gap; a pass in flight is not doubled).
        // bg-wake-4: a nudge while backgrounded (the network came back, the OS let the process run) is NOT a foreground return: it runs the minimal
        // wake pass, at most every 30 s, and nothing else. The foreground sweep below (key pulls, key plan, per-server counts, conversation
        // reconcile, retention sweep, own-device sync) was running on every network blip.
        if self.backgrounded() {
            let now = cl_net::api::now_ms();
            if self.is_signed_in() && now - self.last_bg_nudge.swap(now, Ordering::Relaxed) >= 30_000 {
                let e = self.arc();
                tokio::spawn(async move { let _ = e.wake_coalesced_as(false).await; e.emit(EngineEvent::MessagesChanged(Vec::new())); });
            }
            return;
        }
        if self.is_signed_in() { let e = self.arc(); tokio::spawn(async move { e.reconcile_delivery("nudge").await; }); }
        self.catch_up_skipped_sweeps();
        // Desktop re-syncs its own-device slots on focus too (at most once a minute).
        self.own_sync_on_foreground();
        // A chat left / removed on another device of this account leaves no event on this one.
        self.reconcile_conversations_soon();
        self.spawn_entitlement_refresh(false);
        // Desktop also sweeps when the window regains focus.
        let e = self.arc();
        tokio::task::spawn_blocking(move || e.sweep_retention(None));
        // The server's unread counts include edit / delete / reaction rows and a read on another device may have been
        // missed while away: re-derive them from what the channels really hold (at most once a minute).
        {
            let now = cl_net::api::now_ms();
            if now - self.last_foreground_sweep.load(Ordering::Relaxed) >= 60_000 && self.is_signed_in() {
                self.last_foreground_sweep.store(now, Ordering::Relaxed);
                let e = self.arc();
                tokio::spawn(async move {
                    // Back in the foreground (or the network is back): what the socket could not tell us meanwhile. Keys
                    // distributed while away are pulled, channels this device gained (or was created) while away are
                    // asked for (the layout event that normally does so may have been missed), then the counts.
                    for sv in e.servers().unwrap_or_default() {
                        let _ = e.pull_channel_keys(&sv.server_id).await;
                        // wake-cost: the full layout + key plan only for a server whose cached layout is old / flagged (a wake met a channel it did not know).
                        if e.layout_needs_full(&sv.server_id) { e.on_layout_changed(&sv.server_id).await; } else { e.keys_for_cached_layout(&sv.server_id).await; }
                    }
                    let _ = e.sync_unread_channels().await;
                });
            }
        }
    }

    /// Whether a periodic self-heal sweep may run now. False in the background (and remembered, so the next foreground makes it up).
    pub(crate) fn sweep_allowed(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if self.db_refused() { return false }   // 0xdead10cc: also remembered (bg_sweeps_skipped) for the next foreground
        if !self.bg_gate.load(Relaxed) || self.own_sync.foreground.load(Relaxed) { return true }
        self.bg_sweeps_skipped.store(true, Relaxed);
        false
    }

    /// The sweeps skipped while away (`sweep_allowed`), once, as the app comes back.
    fn catch_up_skipped_sweeps(&self) {
        if !self.bg_sweeps_skipped.swap(false, Ordering::Relaxed) || !self.is_signed_in() { return }
        let e = self.arc();
        tokio::spawn(async move {
            for sv in e.servers().unwrap_or_default() { let _ = e.serve_key_requests(&sv.server_id).await; }
            let _ = e.maintain_keys(false).await;
            e.sweep_periodic_rotation().await;
            e.prefetch_all_servers(true).await;
        });
    }

    /// A socket that (re)opens now runs the lean, delivery-only pass: the app is explicitly backgrounded and no call is in progress.
    /// Off in unit tests unless they turn `bg_gate` on, and never for an engine that has not been told it is backgrounded.
    /// The app is explicitly backgrounded and no call is running (`lean_open`): the work of a screen nobody is looking at is not done.
    pub(crate) fn backgrounded(&self) -> bool { self.lean_open() }

    pub(crate) fn lean_open(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.bg_gate.load(Relaxed) && self.in_background.load(Relaxed) && self.active_call().is_none()
    }

    /// The reads a lean open skipped (`lean_open`), once, as the app comes back.
    fn catch_up_open_deferred(&self) {
        if !self.open_deferred.swap(false, Ordering::Relaxed) || !self.is_signed_in() { return }
        // `set_attention` is called from the platform's UI thread, which is not inside the runtime.
        let Some(handle) = self.own_rt() else { self.open_deferred.store(true, Ordering::Relaxed); return };
        let _in_runtime = handle.enter();
        let e = self.arc();
        tokio::spawn(async move {
            let _ = tokio::join!(e.refresh_friends(), e.sync_me());
            let _ = e.refresh_voice_participants().await;
            let _ = e.maintain_keys(false).await;
            e.prefetch_all_servers(false).await;
        });
        self.spawn_own_sync();
        self.activity_on_open();
    }

    pub fn set_attention(&self, active: Option<bool>) {
        self.told_attention.store(active.map_or(-1, i8::from), Ordering::Relaxed);
        // Own-device sync polls only while the app is in the foreground.
        if let Some(fg) = active {
            self.in_background.store(!fg, Ordering::Relaxed);
            self.own_sync_set_foreground(fg);
            self.reconcile_poll(fg);
            self.bg_note_attention(fg);
            // battery-3: back on screen = resume a socket the grace closed; backgrounded = start the grace.
            if fg { self.bg_socket_foreground(); self.catch_up_open_deferred(); } else { self.bg_socket_arm(); }
        }
        if let Some(g) = self.gateway.lock().unwrap().as_ref() {
            g.set_attention(active);
        }
    }

    pub fn pause(&self) {
        // Backgrounded: hand the log back to the main file (off the caller's thread).
        let e = self.arc();
        std::thread::spawn(move || e.checkpoint_wal());
        if let Some(g) = self.gateway.lock().unwrap().as_ref() {
            g.pause();
        }
    }

    pub fn resume(&self) {
        if let Some(g) = self.gateway.lock().unwrap().as_ref() {
            g.resume();
        }
    }

    pub fn stop(&self) {
        self.gateway.lock().unwrap().take();
        // No sweep keeps running for a stopped engine, and a later start() cannot double any of them.
        self.retire_timers();
        self.reask_reset();
        self.prefetch_reset();
    }

    pub(crate) fn spawn_drain(&self) {
        let e = self.arc();
        tokio::spawn(async move {
            if let Err(err) = e.drain().await {
                e.emit(EngineEvent::Diagnostic(format!("pull failed: {err}")));
            }
        });
    }

    pub(crate) fn spawn_outbox_flush(&self) {
        let e = self.arc();
        tokio::spawn(async move {
            e.flush_outbox().await;
        });
    }

    pub(crate) fn drain_requested(&self) -> bool {
        self.drain_again.swap(false, Ordering::AcqRel)
    }

    /// `GET /conversations` → local rows. The server's list is the truth for which chats this
    /// account is still in: a chat the server no longer lists (left, or removed, on ANOTHER device
    /// of this account) is dropped here too, with its history and unsent rows, exactly as leaving
    /// it on this phone does. Returns the ids dropped.
    pub async fn sync_conversations(&self) -> Result<Vec<String>> {
        let list = self.api.conversations().await?;
        let mut dropped = Vec::new();
        {
            let mut s = self.store.lock().unwrap();
            s.tx(|c| {
                for v in &list {
                    repo::upsert_conversation(
                        c,
                        &repo::Conversation {
                            id: v.conversation_id.clone(),
                            kind: v.kind.clone(),
                            title: v.title.clone(),
                            other_user_id: v.other_user_id.clone(),
                            created_at: v.created_at.clone(),
                            last_order_at: None,
                            hidden_at: None,
                        },
                    )?;
                }
                // An EMPTY answer never prunes: a server hiccup must not wipe every chat on the phone.
                if !list.is_empty() {
                    let live: std::collections::HashSet<&str> = list.iter().map(|v| v.conversation_id.as_str()).collect();
                    for local in repo::conversations(c)? {
                        if !live.contains(local.id.as_str()) {
                            repo::delete_conversation(c, &local.id)?;
                            dropped.push(local.id);
                        }
                    }
                }
                Ok(())
            })?;
        }
        for id in &dropped { self.forget_conversation_local(id); }
        self.emit(EngineEvent::ConversationsChanged);
        Ok(dropped)
    }

    /// Open (or find) the DM with a friend. The server requires mutual friendship.
    /// Desktop CreateGroupModal: `POST /conversations/group {title, initial_user_ids}`.
    pub async fn create_group(&self, title: &str, user_ids: &[String]) -> Result<String> {
        let v: serde_json::Value = self.api.request(cl_net::reqwest::Method::POST, "/conversations/group",
            Some(&serde_json::json!({ "title": title.trim(), "initial_user_ids": user_ids })), true).await?;
        let id = v.get("conversation_id").and_then(|x| x.as_str()).ok_or_else(|| crate::SyncError::State("Failed to create group".into()))?.to_owned();
        let _ = self.sync_conversations().await;
        Ok(id)
    }

    pub async fn open_dm(&self, other_user_id: &str) -> Result<String> {
        let created = self.api.create_dm(other_user_id).await?;
        let _ = self.sync_conversations().await;
        Ok(created.conversation_id)
    }
}

#[cfg(test)]
mod session_end_tests {
    use super::*;

    /// Negative control for the file-database test default: a write smuggled into a `with_read`
    /// closure must FAIL (query_only), so such a bug is caught by `cargo test`, not on a phone.
    #[test]
    #[cfg(test)]
    fn a_write_inside_with_read_fails_on_the_default_file_engine() {
        if std::env::var_os("CL_TEST_MEMORY_DB").is_some() {
            return; // the in-memory fallback cannot tell a read from a write
        }
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [6; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        assert!(e.readers.is_some(), "tests default to a file database with a read pool");
        assert!(e.with_read(|r| repo::meta_set(r.conn(), "x", "y")).is_err(), "a write through the read pool must fail");
        assert!(e.with_store(|s| repo::meta_set(s.conn(), "x", "y")).is_ok());
    }

    #[test]
    fn a_revoked_session_does_not_survive_a_restart() {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [6; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap();
        e.with_store(|s| {
            repo::meta_set(s.conn(), keys::ACCESS, "a").unwrap();
            repo::meta_set(s.conn(), keys::REFRESH, "r").unwrap();
        });
        let mut rx = e.subscribe();
        e.end_session("This device was signed out.");
        let left = e.with_store(|s| (repo::meta_get(s.conn(), keys::ACCESS).unwrap(), repo::meta_get(s.conn(), keys::REFRESH).unwrap()));
        assert_eq!(left, (None, None));
        assert!(e.api.tokens().is_none());
        assert!(matches!(rx.try_recv(), Ok(EngineEvent::SessionEnded(r)) if r == "This device was signed out."));
    }
}

#[cfg(test)]
mod bg_gate_tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    fn eng() -> Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [3; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap()
    }

    #[tokio::test]
    async fn periodic_sweeps_wait_for_the_foreground_and_are_made_up_once() {
        let e = eng();
        assert!(e.sweep_allowed(), "the gate is off in unit tests (no engine here ever reports a foreground)");
        e.bg_gate.store(true, Relaxed);
        assert!(!e.sweep_allowed(), "backgrounded: the sweep is skipped");
        assert!(e.bg_sweeps_skipped.load(Relaxed), "and remembered, so the next foreground makes it up");
        e.own_sync_set_foreground(true);
        assert!(e.sweep_allowed(), "on screen: sweeps run");
        e.own_sync_set_foreground(false);
        assert!(!e.sweep_allowed(), "off screen again");
        // Not signed in: the make-up does nothing and (still) consumes the flag exactly once.
        e.catch_up_skipped_sweeps();
        assert!(!e.bg_sweeps_skipped.load(Relaxed));
    }

    use cl_net::gateway::{ConnState, GatewayEvent};
    use crate::key_pacing::tests::{engine_on, serve};
    use std::sync::Mutex as StdMutex;

    fn gets(log: &Arc<StdMutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle)).count() }

    async fn open_and_settle(e: &Arc<Engine>) {
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_socket_that_opens_in_the_background_runs_only_the_delivery_pass_and_the_rest_is_made_up_once_on_foreground() {
        let log = Arc::new(StdMutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (200, "[]".into())).await);
        e.set_runtime_handle(tokio::runtime::Handle::current());
        e.bg_gate.store(true, Relaxed);
        e.set_attention(Some(false));
        open_and_settle(&e).await;
        assert!(gets(&log, "/messages/pull") >= 1, "delivery: the pull still runs: {:?}", log.lock().unwrap());
        assert!(gets(&log, "/conversations/read-states") >= 1, "delivery: the read state still runs");
        // bg-wake-4: the lean open runs the wake pass (cached server list, ONE counts read); re-reading the server list spawned a key pull + serve pass per server.
        assert_eq!(gets(&log, "/servers"), 0, "no server-list read in the background: {:?}", log.lock().unwrap());
        // (`/friends` is one request of the wake pass itself: a friend request arrives as a content-free push, so every pass looks.)
        for screen_only in ["/auth/me", "/voice-participants"] {
            assert_eq!(gets(&log, screen_only), 0, "{screen_only} only feeds a screen nobody is looking at: {:?}", log.lock().unwrap());
        }
        assert!(e.open_deferred.load(Relaxed), "and the skipped half is remembered");
        // Back on screen: made up once.
        e.set_attention(Some(true));
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        assert!(gets(&log, "/auth/me") >= 1, "the foreground makes it up: {:?}", log.lock().unwrap());
        assert!(!e.open_deferred.load(Relaxed));
        let (f, m) = (gets(&log, "/friends"), gets(&log, "/auth/me"));
        e.set_attention(Some(true));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!((gets(&log, "/friends"), gets(&log, "/auth/me")), (f, m), "exactly once");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_socket_that_opens_on_screen_or_for_an_engine_never_told_it_is_backgrounded_runs_the_whole_pass() {
        // control 1: foreground
        let log = Arc::new(StdMutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (200, "[]".into())).await);
        e.set_runtime_handle(tokio::runtime::Handle::current());
        e.bg_gate.store(true, Relaxed);
        e.set_attention(Some(true));
        open_and_settle(&e).await;
        assert!(gets(&log, "/friends") >= 1 && gets(&log, "/auth/me") >= 1, "on screen: unchanged {:?}", log.lock().unwrap());
        assert!(!e.open_deferred.load(Relaxed));
        // control 2: never reported (cli, a fresh process before the activity starts): the whole pass, even with the gate on
        let log = Arc::new(StdMutex::new(vec![]));
        let e = engine_on(serve(log.clone(), |_, _, _| (200, "[]".into())).await);
        e.set_runtime_handle(tokio::runtime::Handle::current());
        e.bg_gate.store(true, Relaxed);
        open_and_settle(&e).await;
        assert!(gets(&log, "/friends") >= 1 && gets(&log, "/auth/me") >= 1, "unknown attention: unchanged {:?}", log.lock().unwrap());
    }
}
