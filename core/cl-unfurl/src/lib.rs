//! Sender-side link previews for the phone apps (desktop `electron/unfurl/*`, `media-embed/pinned-fetch.ts`,
//! `src/utils/linkEmbeds/thumb.ts`), in one implementation shared by Android and iOS.
//!
//! The sender's device visits the link; receivers never do. Everything fetched here is untrusted: it is read as plain
//! text only (nothing is executed or rendered), every request goes through the guarded transport in [`fetch`], and every
//! picture is decoded under hard bounds and re-encoded in [`thumb`] before it can leave the device.
pub mod clip;
pub mod designed;
pub mod fetch;
pub mod frame;
pub mod guard;
pub mod html;
pub mod links;
pub mod media_probe;
pub mod media_sniff;
pub mod page_media;
pub mod snapshot;
pub mod social;
pub mod text;
pub mod thumb;
pub mod unfurl;

#[cfg(test)]
mod testnet;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod live_probe;
#[cfg(test)]
mod media_tests;
#[cfg(test)]
mod net_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod reliability_tests;

pub use fetch::{Net, PinnedNet};
pub use social::Fetched;
pub use unfurl::{unfurl_link, Refusal, Unfurled};
