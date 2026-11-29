//! In-call annotation (laser pointer on a shared screen / camera), ported from desktop
//! (`apps/desktop/src/utils/annotation*.ts`, `hooks/useAnnotationTransport.ts`,
//! `docs/video-annotation-design.md`). Wire-compatible with desktop on LiveKit data topic `annot`.
//!
//! - [`codec`]: wire schema + strict decoder (4 KiB cap, room + track binding)
//! - [`store`]: strokes, laser expiry, grants, requests, decline cooldowns, snapshots
//! - [`geometry`]: letterbox-aware video-rect mapping
//! - [`rate`]: per-sender receive budget, ~30 Hz send gate
//! - [`transport`]: what to send / what to accept (authorization by SFU-attested sender)
//! - [`session`]: one call's state machine the apps drive
pub mod codec;
pub mod geometry;
pub mod rate;
pub mod session;
pub mod store;
pub mod transport;
