//! The network layer: one REST client and one WebSocket gateway, sharing a TLS config.
//!
//! TLS is rustls on `ring` with the Mozilla root set, plus any extra roots the build is given
//! (the dev stack's local CA). One code path on every platform — no JNI, no OpenSSL. Pinning
//! comes later in the same `ClientConfig`.
pub mod api;
pub mod auth_ext;
pub mod dto;
pub mod gateway;
pub mod tls;
pub mod ws_auth;

pub use api::{Api, ApiConfig, NetError, TokenPair, TokenSink};
pub use reqwest;
pub use gateway::{ConnState, Gateway, GatewayEvent, GatewayStop};
