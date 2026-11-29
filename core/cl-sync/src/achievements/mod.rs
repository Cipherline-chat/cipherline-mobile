//! Achievements, easter eggs and levels (desktop `utils/achievements/*`, `utils/eggProgress.ts`,
//! `utils/levelProgress.ts`). See `docs/handoff/achievements.md` for the inventory and the contract.
pub mod catalog;
pub mod eggs;
pub mod engine;
pub mod levels;
pub mod moments;
pub mod state;

pub(crate) use engine::AchievementsRt;

#[cfg(test)]
mod tests;
