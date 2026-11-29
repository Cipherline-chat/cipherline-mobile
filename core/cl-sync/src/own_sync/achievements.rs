//! `achievements` (magic `CLACH1`) — achievement progress that follows the account between its own
//! devices (desktop `services/achievementsSyncService.ts`).
//!
//! Payload: `{"v":1,"writtenAt":ms,"state":{ devices, days, bestStreak, servers, verified, unlocked,
//! prefs }}`. The merge (`achievements::state::merge_state`) is a CRDT: per-device counter MAX, sets
//! union, earliest unlock month, last-writer-wins preference. The server holds only the opaque blob.
use super::{Applied, Built, SlotKind};
use crate::achievements::state::{build_payload, is_empty_state, merge_state, parse_payload, AchievementsState};
use crate::engine::Engine;
use crate::{Result, SyncError};

pub const SLOT: &str = "achievements";
pub const MAGIC: &str = "CLACH1";

pub struct Achievements;

impl SlotKind for Achievements {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = AchievementsState;
    type Remote = AchievementsState;

    fn local(e: &Engine) -> Result<AchievementsState> {
        Ok(e.ach_state())
    }
    fn is_empty(s: &AchievementsState) -> bool {
        is_empty_state(s)
    }
    fn merge(a: &AchievementsState, b: &AchievementsState) -> AchievementsState {
        merge_state(a, b)
    }
    fn same(a: &AchievementsState, b: &AchievementsState) -> bool {
        a == b
    }
    fn decode(json: &str) -> Result<AchievementsState> {
        parse_payload(json).map_err(|_| SyncError::State("achievements snapshot is not valid JSON".into()))
    }
    fn apply(e: &Engine, remote: AchievementsState) -> Result<Applied<AchievementsState>> {
        let changed = e.ach_merge_remote(&remote);
        Ok(Applied { changed, view_state: remote })
    }
    fn build(e: &Engine, now: i64) -> Result<Option<Built<AchievementsState>>> {
        let state = e.ach_state();
        // A device with nothing to say publishes nothing (desktop: the slot-empty reason needs data).
        if is_empty_state(&state) {
            return Ok(None);
        }
        Ok(Some(Built { payload_json: build_payload(&state, now), state }))
    }
}
