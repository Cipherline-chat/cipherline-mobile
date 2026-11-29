//! FFI for in-call annotation (lane annotation): the platform-free core in `cl_sync::annotation`.
//! The app binds LiveKit (topic `annot`, reliable) and the touch surface; every decision — wire
//! format, authorization, grants, expiry, snapshots, rate limits — is the core's. A separate file
//! so it merges cleanly.
use std::sync::{Arc, Mutex};

use cl_sync::annotation::{codec, geometry, session::Session, store};

use super::ClEngine;

#[derive(uniffi::Record, Clone)]
pub struct AnnotOutboundFfi {
    pub kind: String,
    pub bytes: Vec<u8>,
    /// Empty = everyone in the room.
    pub to: Vec<String>,
}

#[derive(uniffi::Record, Clone)]
pub struct AnnotInboundFfi {
    pub drop: Option<String>,
    pub queued_request: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct AnnotStrokeFfi {
    pub by: String,
    pub color: String,
    pub width: f64,
    /// 1 while the pen is down, then a linear fade to 0 over 1.5 s.
    pub alpha: f64,
    /// Normalized frame coordinates, flattened: x0, y0, x1, y1, …
    pub points: Vec<f32>,
}

#[derive(uniffi::Record, Clone)]
pub struct AnnotRequestFfi {
    pub track: String,
    pub identity: String,
    pub at: i64,
}

#[derive(uniffi::Record, Clone)]
pub struct AnnotGrantFfi {
    pub track: String,
    pub identities: Vec<String>,
}

#[derive(uniffi::Record, Clone)]
pub struct AnnotStateFfi {
    pub version: u64,
    pub me: String,
    pub enabled: bool,
    pub color: String,
    pub can_request: bool,
    /// Tracks we have asked about and not heard back on.
    pub outgoing: Vec<String>,
    /// (track, ms left) for every running decline cooldown we are serving.
    pub cooldown_tracks: Vec<String>,
    pub cooldown_left_ms: Vec<i64>,
    pub grants: Vec<AnnotGrantFfi>,
    pub owned_surfaces: Vec<String>,
    /// Tracks with at least one stroke (live or fading).
    pub tracks_with_strokes: Vec<String>,
}

#[derive(uniffi::Record, Clone)]
pub struct AnnotRectFfi {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The wire topic.
#[uniffi::export]
pub fn annot_topic() -> String {
    codec::ANNOT_TOPIC.into()
}

/// Desktop's six laser colours.
#[uniffi::export]
pub fn annot_palette() -> Vec<String> {
    store::PALETTE.iter().map(|c| (*c).to_owned()).collect()
}

#[uniffi::export]
pub fn annot_track_key(identity: String, source: String) -> String {
    store::track_key(&identity, &source)
}

/// Where the frame is painted inside a view box (`cover` = fill/crop, else fit/letterbox).
#[uniffi::export]
pub fn annot_content_rect(box_w: f64, box_h: f64, video_w: f64, video_h: f64, cover: bool) -> Option<AnnotRectFfi> {
    let fit = if cover { geometry::Fit::Cover } else { geometry::Fit::Contain };
    geometry::content_rect(box_w, box_h, video_w, video_h, fit).map(|r| AnnotRectFfi { x: r.x, y: r.y, width: r.width, height: r.height })
}

/// Decode-only check (used by the interop vector tests and diagnostics): the message type, or None.
#[uniffi::export]
pub fn annot_decode_kind(bytes: Vec<u8>, room: String) -> Option<String> {
    codec::decode(&bytes, &room).map(|m| m.kind().to_owned())
}

#[derive(uniffi::Object)]
pub struct AnnotationSessionFfi(Mutex<Session>);

fn out_ffi(v: Vec<cl_sync::annotation::session::Outbound>) -> Vec<AnnotOutboundFfi> {
    v.into_iter().map(|o| AnnotOutboundFfi { kind: o.kind.into(), bytes: o.bytes, to: o.to }).collect()
}

#[uniffi::export]
impl AnnotationSessionFfi {
    #[uniffi::constructor]
    pub fn new(me: String, room: String, salt: u64) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Session::new(&me, &room, salt))))
    }

    pub fn set_identity(&self, me: String, room: String) {
        self.0.lock().unwrap().set_identity(&me, &room);
    }

    /// Packets to publish now (call after every other method).
    pub fn take_outbox(&self) -> Vec<AnnotOutboundFfi> {
        out_ffi(self.0.lock().unwrap().take_outbox())
    }

    /// When to call [flush] (ms epoch), if a batch of stroke points is being held.
    pub fn flush_due(&self) -> Option<i64> {
        self.0.lock().unwrap().flush_due()
    }

    pub fn flush(&self, now_ms: i64) {
        self.0.lock().unwrap().flush(now_ms)
    }

    pub fn flush_all(&self, now_ms: i64) {
        self.0.lock().unwrap().flush_all(now_ms)
    }

    pub fn on_data(&self, sender: Option<String>, payload: Vec<u8>, now_ms: i64) -> AnnotInboundFfi {
        let r = self.0.lock().unwrap().on_data(sender.as_deref(), &payload, now_ms);
        AnnotInboundFfi { drop: r.drop, queued_request: r.queued_request }
    }

    pub fn sync_owned_surfaces(&self, keys: Vec<String>, now_ms: i64) {
        self.0.lock().unwrap().sync_owned_surfaces(&keys, now_ms)
    }

    pub fn sync_remote_surfaces(&self, keys: Vec<String>) {
        self.0.lock().unwrap().sync_remote_surfaces(&keys)
    }

    pub fn participant_left(&self, identity: String, now_ms: i64) {
        self.0.lock().unwrap().participant_left(&identity, now_ms)
    }

    /// The 1 s tick. True when anything changed.
    pub fn tick(&self, now_ms: i64) -> bool {
        self.0.lock().unwrap().tick(now_ms)
    }

    /// Frame-time expiry for a renderer. True when stroke data changed.
    pub fn expire_lasers(&self, now_ms: i64) -> bool {
        self.0.lock().unwrap().expire_lasers(now_ms)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.lock().unwrap().set_enabled(enabled)
    }
    pub fn set_color(&self, color: String) {
        self.0.lock().unwrap().set_color(&color)
    }
    pub fn set_can_request(&self, can: bool) {
        self.0.lock().unwrap().set_can_request(can)
    }

    pub fn begin_stroke(&self, track: String, x: f64, y: f64, now_ms: i64) -> Option<String> {
        self.0.lock().unwrap().begin_stroke(&track, geometry::Point::new(x, y), now_ms)
    }
    pub fn append_point(&self, track: String, id: String, x: f64, y: f64, now_ms: i64) -> bool {
        self.0.lock().unwrap().append_point(&track, &id, geometry::Point::new(x, y), now_ms)
    }
    pub fn end_stroke(&self, track: String, id: String, now_ms: i64) {
        self.0.lock().unwrap().end_stroke(&track, &id, now_ms)
    }
    pub fn remove_stroke(&self, track: String, id: String) {
        self.0.lock().unwrap().remove_stroke(&track, &id)
    }

    pub fn request_access(&self, track: String, now_ms: i64) {
        self.0.lock().unwrap().request_access(&track, now_ms)
    }
    pub fn grant(&self, track: String, identity: String, now_ms: i64) {
        self.0.lock().unwrap().grant(&track, &identity, now_ms)
    }
    pub fn deny(&self, track: String, identity: String, now_ms: i64) {
        self.0.lock().unwrap().deny(&track, &identity, now_ms)
    }
    pub fn revoke(&self, track: String, identity: String, now_ms: i64) {
        self.0.lock().unwrap().revoke(&track, &identity, now_ms)
    }
    pub fn revoke_all_from(&self, identity: String, now_ms: i64) -> Vec<String> {
        self.0.lock().unwrap().revoke_all_from(&identity, now_ms)
    }
    pub fn grant_on_owned_surface(&self, identity: String, now_ms: i64) -> Option<String> {
        self.0.lock().unwrap().grant_on_owned_surface(&identity, now_ms)
    }
    pub fn consume_approval(&self, track: String, now_ms: i64) -> bool {
        self.0.lock().unwrap().consume_approval(&track, now_ms)
    }
    pub fn reset(&self) {
        self.0.lock().unwrap().reset()
    }

    pub fn version(&self) -> u64 {
        self.0.lock().unwrap().version()
    }

    /// Strokes on one track at `now_ms` (only those by `only_by` when given).
    pub fn strokes(&self, track: String, now_ms: i64, only_by: Option<String>) -> Vec<AnnotStrokeFfi> {
        let s = self.0.lock().unwrap();
        let Some(list) = s.state.strokes.get(&track) else { return Vec::new() };
        list.iter()
            .filter(|st| only_by.as_deref().is_none_or(|b| st.by == b))
            .map(|st| AnnotStrokeFfi {
                by: st.by.clone(),
                color: st.color.clone(),
                width: st.width,
                alpha: store::stroke_alpha(st.closed_at, now_ms),
                points: st.points.iter().flat_map(|p| [p.x as f32, p.y as f32]).collect(),
            })
            .filter(|v| v.alpha > 0.0)
            .collect()
    }

    pub fn state(&self, now_ms: i64) -> AnnotStateFfi {
        let s = self.0.lock().unwrap();
        let st = &s.state;
        let cool: Vec<(String, i64)> = st.cooldown_until.iter().map(|(k, _)| (k.clone(), st.cooldown_left(k, now_ms))).filter(|(_, l)| *l > 0).collect();
        AnnotStateFfi {
            version: s.version(),
            me: s.me().to_owned(),
            enabled: st.enabled,
            color: st.color.clone(),
            can_request: st.can_request,
            outgoing: st.outgoing.clone(),
            cooldown_tracks: cool.iter().map(|c| c.0.clone()).collect(),
            cooldown_left_ms: cool.iter().map(|c| c.1).collect(),
            grants: st.grants.iter().map(|(k, v)| AnnotGrantFfi { track: k.clone(), identities: v.clone() }).collect(),
            owned_surfaces: st.owned_surfaces.clone(),
            tracks_with_strokes: st.strokes.iter().filter(|(_, l)| !l.is_empty()).map(|(k, _)| k.clone()).collect(),
        }
    }

    /// The dock rows: requests on OUR surfaces from people in `present`, oldest first.
    pub fn visible_requests(&self, present: Vec<String>, now_ms: i64) -> Vec<AnnotRequestFfi> {
        let s = self.0.lock().unwrap();
        s.state
            .visible_requests(s.me(), |id| present.iter().any(|p| p == id), now_ms)
            .into_iter()
            .map(|(track, identity, at)| AnnotRequestFfi { track, identity, at })
            .collect()
    }

    pub fn is_granted(&self, track: String, identity: String) -> bool {
        self.0.lock().unwrap().state.is_granted(&track, &identity)
    }
    /// The pencil badge beside a name.
    pub fn can_annotate(&self, identity: String) -> bool {
        self.0.lock().unwrap().state.can_annotate(&identity)
    }
    pub fn can_revoke(&self, identity: String) -> bool {
        let s = self.0.lock().unwrap();
        s.state.can_revoke(s.me(), &identity)
    }
    pub fn can_grant(&self, identity: String) -> bool {
        let s = self.0.lock().unwrap();
        s.state.can_grant_annotation(s.me(), &identity)
    }
    /// "your screen" / "your video" target of a name-menu "Allow annotating".
    pub fn grant_target(&self) -> Option<String> {
        let s = self.0.lock().unwrap();
        s.state.grant_target(s.me())
    }
}

#[uniffi::export]
impl ClEngine {
    /// May the local user ASK to draw in this server call channel (desktop SidebarConference:
    /// ANNOTATE, or permissions not loaded). DM / group calls: always true (don't call this).
    pub fn annot_can_request_in(&self, server_id: String, channel_id: String) -> bool {
        let Some(ch) = self.engine.server_layout(&server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)) else { return true };
        match cl_sync::calls::presence::perm_bits(&ch.my_permissions) {
            None => true,
            Some(p) => p & (cl_sync::server_admin::bits::ANNOTATE | cl_sync::server_admin::bits::ADMINISTRATOR) != 0,
        }
    }
}
