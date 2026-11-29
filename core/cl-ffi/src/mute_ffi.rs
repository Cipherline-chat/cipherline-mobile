//! FFI for timed mute (desktop `channelMute.ts`; rules in `cl_sync::timed_mute`). The apps only draw what this says: the
//! core judges expiry (at read time) and re-announces a lapse with a `ServersChanged` event.
use super::{ClEngine, ClError};

/// One live mute record. `until_ms` is the wall-clock end (epoch ms); none = until turned back on.
#[derive(uniffi::Record)]
pub struct MuteRecFfi {
    pub id: String,
    pub until_ms: Option<i64>,
}

/// One server's mute state from one read: draw rows from it, do not call per row.
#[derive(uniffi::Record)]
pub struct MuteViewFfi {
    pub now_ms: i64,
    pub server_muted: bool,
    /// Live records on this server's own ids (the server, its categories, its channels).
    pub own: Vec<MuteRecFfi>,
    /// Channels muted by themselves, their category chain or the server.
    pub muted_channels: Vec<String>,
    /// Categories muted by themselves, their parent or the server.
    pub muted_categories: Vec<String>,
}

/// A duration the mute menu offers: `id` goes back into `mute_set`, `label` is desktop's wording.
#[derive(uniffi::Record)]
pub struct MuteDurationFfi {
    pub id: String,
    pub label: String,
}

#[uniffi::export]
impl ClEngine {
    /// Desktop's durations in desktop's order and words, plus any test-only extra (a `short-mute` test core only).
    pub fn mute_durations(&self) -> Vec<MuteDurationFfi> {
        let mut v: Vec<MuteDurationFfi> = cl_sync::timed_mute::DURATIONS.iter().map(|(id, label, _)| MuteDurationFfi { id: (*id).into(), label: (*label).into() }).collect();
        for id in cl_sync::engine::Engine::debug_mute_durations() { v.insert(0, MuteDurationFfi { label: format!("For {id} (test build)"), id }); }
        v
    }

    /// Mute a channel, category or server: `15m` | `1h` | `8h` | `24h` | `forever`. Returns the end (none = until turned off).
    pub fn mute_set(&self, id: String, duration: String) -> Result<Option<i64>, ClError> {
        let d = cl_sync::timed_mute::MuteDuration::parse(&duration).ok_or_else(|| ClError::Failed { message: "unknown mute duration".into() })?;
        Ok(self.engine.mute_set(&id, d)?)
    }

    pub fn unmute(&self, id: String) -> Result<(), ClError> {
        Ok(self.engine.unmute(&id)?)
    }

    /// Everything muted on this server, with the cascade resolved; also starts the expiry watcher.
    pub fn mute_view(&self, server_id: String) -> MuteViewFfi {
        let v = self.engine.mute_view(&server_id);
        self.engine.arm_mute_timer();
        MuteViewFfi {
            now_ms: v.now_ms, server_muted: v.server_muted,
            own: v.own.into_iter().map(|(id, until_ms)| MuteRecFfi { id, until_ms }).collect(),
            muted_channels: v.muted_channels, muted_categories: v.muted_categories,
        }
    }

    /// The live record of one id itself (none = not muted by its own record).
    pub fn mute_rec(&self, id: String) -> Option<MuteRecFfi> {
        self.engine.mute_state(&id).map(|until_ms| MuteRecFfi { id, until_ms })
    }
}
