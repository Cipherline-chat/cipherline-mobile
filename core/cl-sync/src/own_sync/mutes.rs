//! `mutes` (magic `CLMUT1`) — every notification mute (channels, categories, servers, DMs, group chats) follows the account between
//! its own devices (desktop `utils/muteSync.ts` + `services/muteSyncService.ts`). The rules and payload live in
//! [`crate::mute_state`]; this file is the slot glue. Design: `docs/specs/mute-sync.md`.
//!
//! The record is the engine's `notif.mutes` setting (v2: stamped entries + tombstones). A pull MERGES into it (per-id last writer
//! wins) and never publishes (no echo); a local edit (`Engine::mute_set` / `unmute`) marks the slot dirty and publishes ~3 s later.
//! An API without the slot answers 400: silent 30-minute stand-down, local mutes keep working.
use super::{Applied, Built, SlotKind};
use crate::engine::{Engine, EngineEvent};
use crate::mute_state::{self, MuteState};
use crate::timed_mute::SETTING;
use crate::Result;

pub const SLOT: &str = mute_state::SLOT;
pub const MAGIC: &str = mute_state::MAGIC;

fn now() -> i64 { cl_net::api::now_ms() }

pub(crate) struct Mutes;

impl SlotKind for Mutes {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = MuteState;
    type Remote = MuteState;

    fn local(e: &Engine) -> Result<MuteState> { Ok(e.mute_record()) }
    fn is_empty(s: &MuteState) -> bool { s.is_empty() }
    fn merge(a: &MuteState, b: &MuteState) -> MuteState { mute_state::merge(a, b, now()) }
    fn same(a: &MuteState, b: &MuteState) -> bool { mute_state::same(a, b) }
    fn decode(text: &str) -> Result<MuteState> {
        mute_state::parse(Some(text), now(), true).map_err(|e| crate::SyncError::State(format!("mutes snapshot refused: {e}")))
    }
    fn apply(e: &Engine, remote: MuteState) -> Result<Applied<MuteState>> {
        let local = e.mute_record();
        let merged = mute_state::merge(&local, &remote, now());
        let changed = !mute_state::same(&merged, &local);
        if changed {
            // Adopting another device's record is not a user edit: persist and redraw, never publish.
            e.write_mute_record(&merged, false)?;
            e.emit(EngineEvent::ServersChanged);
        }
        Ok(Applied { changed, view_state: remote })
    }
    fn build(e: &Engine, now_ms: i64) -> Result<Option<Built<MuteState>>> {
        let state = mute_state::prune(&e.mute_record(), now_ms);
        if state.is_empty() { return Ok(None); }
        Ok(Some(Built { payload_json: mute_state::serialize(&state), state }))
    }
}

impl Engine {
    /// Raw setting access for tests / diagnostics: the stored record text.
    pub fn mute_record_text(&self) -> Option<String> { self.setting(SETTING) }
}
