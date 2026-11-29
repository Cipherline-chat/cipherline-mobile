//! The pure half of the network layer — a port of desktop `utils/annotationTransport.ts`: what to
//! SEND when local state changes, and what to DO with a message that arrived.
//!
//! Authorization: a stroke message for track `X|source` is accepted when the SFU-attested sender
//! is `X` (the owner) or is on the owner's published grant list as mirrored in our store. Grant
//! messages are believed only from the owner; requests are queued only by the owner. If the
//! owner's list was never received, nobody but the owner is allowed.
use super::codec::{AnnotMsg, Body, WireStroke, MAX_APPEND_POINTS};
use super::store::{owner_of, OMap, State, StrokeOpts, DENY_COOLDOWN_MS};

/// Store ids for remote strokes are namespaced by sender: two peers using the same local id can
/// never collide, and a peer cannot reach into another's stroke by guessing its id.
pub fn remote_id(sender: &str, wire_id: &str) -> String {
    format!("{sender}/{wire_id}")
}

/// Merge neighbouring `stroke.append`s of the SAME stroke (up to `max` points), leaving every
/// other message — and the order of everything — untouched.
pub fn coalesce_appends(msgs: Vec<AnnotMsg>, max: usize) -> Vec<AnnotMsg> {
    let mut out: Vec<AnnotMsg> = Vec::with_capacity(msgs.len());
    for m in msgs {
        if let (Body::StrokeAppend { id, pts }, Some(last)) = (&m.body, out.last_mut()) {
            if let Body::StrokeAppend { id: lid, pts: lpts } = &mut last.body {
                if lid == id && last.track == m.track && last.room == m.room && lpts.len() + pts.len() <= max {
                    lpts.extend(pts.iter().copied());
                    continue;
                }
            }
        }
        out.push(m);
    }
    out
}

/// Per-stroke send progress: how many points are on the wire, and whether `stroke.end` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentCursor {
    pub points: usize,
    pub ended: bool,
}

/// key: `track id`
pub type SentState = OMap<SentCursor>;
fn ck(track: &str, id: &str) -> String {
    format!("{track} {id}")
}

/// The parts of the previous state the outbound diff compares against (cheaper than a full copy:
/// strokes are compared by the cursor, not by content).
#[derive(Debug, Clone, Default)]
pub struct DiffBase {
    grants: OMap<Vec<String>>,
    denied_keys: Vec<String>,
    outgoing: Vec<String>,
    /// (track, ids of MY strokes) in the previous state.
    mine: Vec<(String, Vec<String>)>,
}

impl DiffBase {
    pub fn of(s: &State, me: &str) -> Self {
        Self {
            grants: s.grants.clone(),
            denied_keys: s.denied_until.keys().cloned().collect(),
            outgoing: s.outgoing.clone(),
            mine: s.strokes.iter().map(|(k, l)| (k.clone(), l.iter().filter(|st| st.by == me).map(|st| st.id.clone()).collect())).collect(),
        }
    }
}

/// Compare the previous and next state and produce the messages that carry the LOCAL user's
/// changes. Idempotent given `sent`.
pub fn diff_local_for_wire(prev: &DiffBase, next: &State, me: &str, room: &str, sent: &mut SentState) -> Vec<AnnotMsg> {
    let mut out = Vec::new();
    let msg = |track: &str, body: Body| AnnotMsg::new(room, track, body);

    // Grant lists for tracks WE own: publish whenever they change.
    let mut grant_tracks: Vec<String> = prev.grants.keys().cloned().collect();
    for k in next.grants.keys() {
        if !grant_tracks.contains(k) {
            grant_tracks.push(k.clone());
        }
    }
    let empty: Vec<String> = Vec::new();
    for track in &grant_tracks {
        if owner_of(track) != me {
            continue;
        }
        let a = prev.grants.get(track).unwrap_or(&empty);
        let b = next.grants.get(track).unwrap_or(&empty);
        if a == b {
            continue;
        }
        for id in b {
            if !a.contains(id) {
                out.push(msg(track, Body::GrantGrant { identity: id.clone() }));
            }
        }
        for id in a {
            if !b.contains(id) {
                out.push(msg(track, Body::GrantRevoke { identity: id.clone() }));
            }
        }
        out.push(msg(track, Body::GrantList { identities: b.clone() }));
    }
    // Declines on tracks WE own: one message per newly-recorded decline.
    for k in next.denied_until.keys() {
        if prev.denied_keys.contains(k) {
            continue;
        }
        let Some((track, identity)) = k.split_once('\n') else { continue };
        if track.is_empty() || identity.is_empty() || owner_of(track) != me {
            continue;
        }
        out.push(msg(track, Body::GrantDeny { identity: identity.to_owned() }));
    }
    // Our own requests to annotate someone else's track.
    for track in &next.outgoing {
        if !prev.outgoing.contains(track) && owner_of(track) != me {
            out.push(msg(track, Body::GrantRequest));
        }
    }

    let mut tracks: Vec<String> = prev.mine.iter().map(|(k, _)| k.clone()).collect();
    for k in next.strokes.keys() {
        if !tracks.contains(k) {
            tracks.push(k.clone());
        }
    }
    for track in &tracks {
        let after = next.strokes.get(track).map(Vec::as_slice).unwrap_or(&[]);
        // A local stroke that is gone finished fading (or left with its track): nothing goes on the
        // wire for it, only its cursor is retired.
        if let Some((_, before)) = prev.mine.iter().find(|(k, _)| k == track) {
            for id in before {
                if !after.iter().any(|s| &s.id == id) {
                    sent.remove(&ck(track, id));
                }
            }
        }
        for s in after.iter().filter(|s| s.by == me) {
            if s.points.is_empty() {
                continue;
            }
            let key = ck(track, &s.id);
            let mut cur = match sent.get(&key) {
                Some(c) => *c,
                None => {
                    out.push(msg(track, Body::StrokeBegin { id: s.id.clone(), color: s.color.clone(), width: s.width, p: s.points[0] }));
                    SentCursor { points: 1, ended: false }
                }
            };
            while cur.points < s.points.len() {
                let end = (cur.points + MAX_APPEND_POINTS).min(s.points.len());
                out.push(msg(track, Body::StrokeAppend { id: s.id.clone(), pts: s.points[cur.points..end].to_vec() }));
                cur.points = end;
            }
            // A stroke the WATCHDOG closed sends stroke.end like a released one.
            if s.closed_at != 0 && !cur.ended {
                out.push(msg(track, Body::StrokeEnd { id: s.id.clone() }));
                cur.ended = true;
            }
            sent.insert(key, cur);
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyResult {
    pub applied: bool,
    pub reason: Option<&'static str>,
    /// `grant.request` only: a NEW person is now waiting on us (worth one notification cue).
    pub queued_request: bool,
}

fn refused(reason: &'static str) -> ApplyResult {
    ApplyResult { applied: false, reason: Some(reason), queued_request: false }
}
fn ok() -> ApplyResult {
    ApplyResult { applied: true, reason: None, queued_request: false }
}

/// Apply one decoded live message. `sender` is the SFU-attested identity, never the payload.
pub fn apply_remote(state: &mut State, msg: &AnnotMsg, sender: &str, me: &str, now: i64) -> ApplyResult {
    if sender == me {
        return refused("own echo");
    }
    let track = msg.track.as_str();
    match &msg.body {
        Body::StrokeBegin { id, color, width, p } => {
            if !state.is_granted(track, sender) {
                return refused("not allowed");
            }
            let opts = StrokeOpts { id: Some(remote_id(sender, id)), color: Some(color.clone()), width: Some(*width) };
            let r = state.begin_stroke(track, sender, *p, opts, String::new, now);
            ApplyResult { applied: r.is_some(), ..Default::default() }
        }
        Body::StrokeAppend { id, pts } => {
            if !state.is_granted(track, sender) {
                return refused("not allowed");
            }
            state.append_points(track, &remote_id(sender, id), pts, now);
            ok()
        }
        Body::StrokeEnd { id } => {
            if !state.is_granted(track, sender) {
                return refused("not allowed");
            }
            state.end_stroke(track, &remote_id(sender, id), now);
            ok()
        }
        Body::GrantRequest => {
            if owner_of(track) != me {
                return refused("not my track");
            }
            ApplyResult { applied: true, reason: None, queued_request: state.add_request(track, sender, now) }
        }
        Body::GrantList { identities } => {
            if owner_of(track) != sender {
                return refused("not owner");
            }
            state.set_grant_list(track, identities);
            if identities.iter().any(|i| i == me) || !state.outgoing.iter().any(|k| k == track) {
                state.clear_outgoing(track);
            }
            ok()
        }
        Body::GrantGrant { identity } => {
            if owner_of(track) != sender {
                return refused("not owner");
            }
            if identity == me {
                // The ONE signal meaning "my request was just approved": read before clearing.
                let was_asking = state.outgoing.iter().any(|k| k == track);
                state.clear_outgoing(track);
                if was_asking {
                    state.mark_approved(track, now);
                }
            }
            ok()
        }
        Body::GrantDeny { identity } => {
            if owner_of(track) != sender {
                return refused("not owner");
            }
            if identity == me {
                state.enter_cooldown(track, DENY_COOLDOWN_MS, now);
            }
            ok()
        }
        Body::GrantRevoke { .. } => {
            if owner_of(track) != sender {
                return refused("not owner");
            }
            ok()
        }
        Body::SnapshotRequest | Body::Snapshot { .. } => refused("not a live message"),
    }
}

/// The streamer's current grant list for a track it owns.
pub fn grants_of(state: &State, track: &str) -> Vec<String> {
    state.grants.get(track).cloned().unwrap_or_default()
}

/// Wire form of a track's current strokes (streamer side).
///
/// DELIBERATE DIFFERENCE FROM DESKTOP (desktop bug, see docs/handoff/annotation.md): desktop
/// sends the STORE id, which for every remote stroke is the namespaced `sender/wireId` — and `/`
/// fails the codec's id rule, so every receiver (desktop and ours) drops the WHOLE snapshot,
/// grant list included, whenever it carries a stroke. We send the author's own wire id instead
/// (the namespace prefix stripped); [apply_snapshot] re-namespaces it by `by`, which is exactly
/// what makes later live messages for that stroke line up. A desktop receiver accepts this form.
pub fn snapshot_of(state: &State, track: &str) -> Vec<WireStroke> {
    state
        .strokes
        .get(track)
        .map(|l| {
            l.iter()
                .map(|s| {
                    let wire = s.id.strip_prefix(&format!("{}/", s.by)).unwrap_or(&s.id).to_owned();
                    WireStroke { id: wire, by: s.by.clone(), color: s.color.clone(), width: s.width, points: s.points.clone(), done: s.closed_at != 0 }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The most parts one snapshot may be split into (a snapshot is a few hundred strokes; 4 KiB per part).
pub const MAX_SNAPSHOT_PARTS: u64 = 64;

/// Collects chunked snapshot parts per (sender, track, seq); yields the complete set once.
#[derive(Debug, Default)]
pub struct SnapshotAssembler {
    /// key `sender track seq` -> (of, parts)
    parts: OMap<(u64, Vec<(u64, AnnotMsg)>)>,
    latest: OMap<u64>,
}

impl SnapshotAssembler {
    pub fn push(&mut self, msg: &AnnotMsg, sender: &str) -> Option<(Vec<WireStroke>, Vec<String>)> {
        let Body::Snapshot { seq, part, of, .. } = &msg.body else { return None };
        // Only the track's owner may replace its contents (`apply_snapshot` refuses anyone else's), so buffer nothing from anyone
        // else, and bound what one owner can make us hold: a participant used to be able to grow this without limit with
        // `of = 2^53` and rising `part` numbers (security-1 F-07).
        if owner_of(&msg.track) != sender || *of == 0 || *of > MAX_SNAPSHOT_PARTS || *part >= *of { return None; }
        let tkey = format!("{sender} {}", msg.track);
        let latest = self.latest.get(&tkey).copied();
        if latest.is_some_and(|l| *seq < l) {
            return None;
        }
        if latest.is_none_or(|l| *seq > l) {
            self.latest.insert(tkey.clone(), *seq);
            let pref = format!("{tkey} ");
            self.parts.retain(|k, _| !k.starts_with(&pref));
        }
        let key = format!("{tkey} {seq}");
        if !self.parts.contains(&key) {
            self.parts.insert(key.clone(), (*of, Vec::new()));
        }
        let entry = self.parts.get_mut(&key).unwrap();
        if entry.0 != *of {
            return None; // inconsistent set
        }
        match entry.1.iter_mut().find(|(p, _)| p == part) {
            Some(slot) => slot.1 = msg.clone(),
            None => entry.1.push((*part, msg.clone())),
        }
        if (entry.1.len() as u64) < entry.0 {
            return None;
        }
        let (_, mut got) = self.parts.remove(&key).unwrap();
        got.sort_by_key(|(p, _)| *p);
        let mut strokes = Vec::new();
        let mut ids = Vec::new();
        for (i, (_, m)) in got.into_iter().enumerate() {
            if let Body::Snapshot { strokes: s, identities, .. } = m.body {
                strokes.extend(s);
                if i == 0 {
                    ids = identities.unwrap_or_default();
                }
            }
        }
        Some((strokes, ids))
    }
}

/// Replace a track's contents with the owner's snapshot (anyone else's is refused).
pub fn apply_snapshot(state: &mut State, track: &str, sender: &str, strokes: &[WireStroke], identities: &[String], now: i64) -> bool {
    if owner_of(track) != sender {
        return false;
    }
    state.set_grant_list(track, identities);
    state.clear_track(track);
    for s in strokes {
        let id = remote_id(&s.by, &s.id);
        let opts = StrokeOpts { id: Some(id.clone()), color: Some(s.color.clone()), width: Some(s.width) };
        state.begin_stroke(track, &s.by, s.points[0], opts, String::new, now);
        if s.points.len() > 1 {
            state.append_points(track, &id, &s.points[1..], now);
        }
        if s.done {
            state.end_stroke(track, &id, now);
        }
    }
    true
}

#[cfg(test)]
mod assembler_tests {
    use super::*;

    fn part(track: &str, seq: u64, part: u64, of: u64) -> AnnotMsg {
        AnnotMsg::new("room", track, Body::Snapshot { seq, part, of, strokes: vec![], identities: Some(vec![]) })
    }

    /// security-1 F-07: only the track's owner can make us buffer anything, and one owner's set is bounded.
    #[test]
    fn only_the_owner_is_buffered_and_a_snapshot_has_a_bounded_part_count() {
        let mut a = SnapshotAssembler::default();
        // A participant feeding parts of somebody else's track (or an absurd `of`) leaves nothing behind.
        for p in 0..10_000 { assert!(a.push(&part("bob|cam", 1, p, 1u64 << 53), "mallory").is_none()); }
        assert!(a.parts.is_empty() && a.latest.is_empty(), "nothing from a non-owner is retained");
        assert!(a.push(&part("mallory|cam", 1, 0, 1u64 << 53), "mallory").is_none());
        assert!(a.push(&part("mallory|cam", 1, 5, 5), "mallory").is_none(), "part >= of");
        assert!(a.push(&part("mallory|cam", 1, 0, 0), "mallory").is_none(), "of == 0");
        assert!(a.parts.is_empty());
        // The owner's honest two-part snapshot still assembles.
        assert!(a.push(&part("alice|cam", 1, 0, 2), "alice").is_none());
        assert!(a.push(&part("alice|cam", 1, 1, 2), "alice").is_some());
    }
}
