//! One call's annotation state machine — the platform-free half of desktop's
//! `hooks/useAnnotationTransport.ts`. The app owns the LiveKit room: it feeds packets and track /
//! participant lifecycle in, sends what lands in the outbox, and renders from the views. Every
//! decision (what to send, what to accept, when to snapshot, what expires) lives here.
use super::codec::{chunk_snapshot, decode, encode, AnnotMsg, Body, MAX_APPEND_POINTS, MAX_PAYLOAD_BYTES};
use super::geometry::Point;
use super::rate::{GateAction, LeadingTrailingGate, PerSenderRateLimiter, OUTBOUND_MIN_INTERVAL_MS};
use super::store::{owner_of, track_key, State, StrokeOpts, AUTO_ARM_WINDOW_MS, CAMERA_SOURCE, REQUEST_TTL_MS, SCREEN_SHARE_SOURCE};
use super::transport::{apply_remote, apply_snapshot, coalesce_appends, diff_local_for_wire, grants_of, snapshot_of, DiffBase, SentState, SnapshotAssembler};

/// One packet to publish on topic `annot` (reliable). `to` empty = everyone in the room.
#[derive(Debug, Clone, PartialEq)]
pub struct Outbound {
    pub kind: &'static str,
    pub bytes: Vec<u8>,
    pub to: Vec<String>,
}

/// What an inbound packet did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inbound {
    /// Dropped before or after decode: `rate` | `decode` | `not_granted` | other refusals.
    pub drop: Option<String>,
    /// A NEW person is asking to draw on something of ours (play the request cue once).
    pub queued_request: bool,
}

pub struct Session {
    pub state: State,
    me: String,
    room: String,
    sent: SentState,
    assembler: SnapshotAssembler,
    limiter: PerSenderRateLimiter,
    gate: LeadingTrailingGate,
    pending_appends: Vec<AnnotMsg>,
    outbox: Vec<Outbound>,
    snapshot_seq: u64,
    /// Remote video surfaces we hold a mirror for (snapshot asked once each).
    remote_live: Vec<String>,
    id_salt: u64,
    id_seq: u64,
    /// Bumped on every change a renderer could care about.
    version: u64,
}

fn b36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut s = Vec::new();
    while n > 0 {
        s.push(D[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

impl Session {
    /// `id_salt`: any per-session random value (stroke ids only need to be unique per sender).
    pub fn new(me: &str, room: &str, id_salt: u64) -> Self {
        Self {
            state: State::default(),
            me: me.to_owned(),
            room: room.to_owned(),
            sent: SentState::default(),
            assembler: SnapshotAssembler::default(),
            limiter: PerSenderRateLimiter::default(),
            gate: LeadingTrailingGate::new(OUTBOUND_MIN_INTERVAL_MS),
            pending_appends: Vec::new(),
            outbox: Vec::new(),
            snapshot_seq: 0,
            remote_live: Vec::new(),
            id_salt,
            id_seq: 0,
            version: 0,
        }
    }

    pub fn me(&self) -> &str {
        &self.me
    }
    pub fn room(&self) -> &str {
        &self.room
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    /// Identity and room arrive with the join response; read fresh at every use, so they self-heal.
    pub fn set_identity(&mut self, me: &str, room: &str) {
        self.me = me.to_owned();
        self.room = room.to_owned();
    }

    pub fn take_outbox(&mut self) -> Vec<Outbound> {
        std::mem::take(&mut self.outbox)
    }
    /// When the platform should call [Session::flush] (a held batch of stroke points).
    pub fn flush_due(&self) -> Option<i64> {
        self.gate.due()
    }

    fn new_id(&mut self, now: i64) -> String {
        self.id_seq += 1;
        format!("{}-{}-{}", b36(now.max(0) as u64), b36(self.id_seq), b36(self.id_salt % 1_679_616))
    }

    fn push_out(&mut self, msgs: Vec<AnnotMsg>, to: &[String]) {
        for m in msgs {
            if let Ok(bytes) = encode(&m) {
                self.outbox.push(Outbound { kind: m.kind(), bytes, to: to.to_vec() });
            }
        }
    }

    /// Mutate the store and narrate the LOCAL user's change to the room (desktop: the store
    /// subscription). Pure stroke appends are held for the ~30 Hz gate; anything else goes now,
    /// behind whatever appends were waiting.
    fn narrate<R>(&mut self, now: i64, f: impl FnOnce(&mut State) -> R) -> R {
        let base = DiffBase::of(&self.state, &self.me);
        let r = f(&mut self.state);
        self.version += 1;
        let msgs = diff_local_for_wire(&base, &self.state, &self.me, &self.room, &mut self.sent);
        if msgs.is_empty() {
            return r;
        }
        if msgs.iter().all(AnnotMsg::is_append) {
            self.pending_appends.extend(msgs);
            if self.gate.request(now) == GateAction::Fire {
                self.flush_appends();
            }
            return r;
        }
        let mut all = std::mem::take(&mut self.pending_appends);
        all.extend(msgs);
        self.gate.cancel();
        let out = coalesce_appends(all, MAX_APPEND_POINTS);
        self.push_out(out, &[]);
        r
    }

    /// Mutate without narrating (mirrors of other people's state, purges every peer runs itself).
    fn silently<R>(&mut self, f: impl FnOnce(&mut State) -> R) -> R {
        let r = f(&mut self.state);
        self.version += 1;
        r
    }

    fn flush_appends(&mut self) {
        let out = coalesce_appends(std::mem::take(&mut self.pending_appends), MAX_APPEND_POINTS);
        self.push_out(out, &[]);
    }

    /// The platform timer for [Session::flush_due] fired.
    pub fn flush(&mut self, now: i64) {
        if self.gate.poll(now) {
            self.flush_appends();
        }
    }

    /// Teardown: nothing may be left unsent.
    pub fn flush_all(&mut self, now: i64) {
        if self.gate.flush(now) || !self.pending_appends.is_empty() {
            self.flush_appends();
        }
    }

    // ── inbound ──

    /// One data packet on topic `annot` from the SFU-attested `sender` (None = server-originated).
    pub fn on_data(&mut self, sender: Option<&str>, payload: &[u8], now: i64) -> Inbound {
        let Some(sender) = sender.filter(|s| !s.is_empty()) else { return Inbound { drop: Some("server".into()), ..Default::default() } };
        if !self.limiter.allow(sender, now) {
            return Inbound { drop: Some("rate".into()), ..Default::default() };
        }
        let Some(msg) = decode(payload, &self.room) else { return Inbound { drop: Some("decode".into()), ..Default::default() } };
        match &msg.body {
            Body::SnapshotRequest => {
                if owner_of(&msg.track) != self.me {
                    return Inbound { drop: Some("not my track".into()), ..Default::default() };
                }
                self.snapshot_seq += 1;
                let parts = chunk_snapshot(&self.room, &msg.track, self.snapshot_seq, &snapshot_of(&self.state, &msg.track), &grants_of(&self.state, &msg.track), MAX_PAYLOAD_BYTES);
                self.push_out(parts, &[sender.to_owned()]);
                Inbound::default()
            }
            Body::Snapshot { .. } => {
                if let Some((strokes, ids)) = self.assembler.push(&msg, sender) {
                    let track = msg.track.clone();
                    let sender = sender.to_owned();
                    self.silently(|s| apply_snapshot(s, &track, &sender, &strokes, &ids, now));
                }
                Inbound::default()
            }
            _ => {
                let me = self.me.clone();
                let res = self.silently(|s| apply_remote(s, &msg, sender, &me, now));
                Inbound {
                    drop: if res.applied { None } else { res.reason.map(|r| if r == "not allowed" { "not_granted".to_owned() } else { r.to_owned() }) },
                    queued_request: res.queued_request,
                }
            }
        }
    }

    // ── lifecycle ──

    /// The local user's live video surfaces (`me|camera` unmuted, `me|screen_share`). A surface
    /// that disappeared is dropped OUT LOUD (revoke + empty list), so every peer clears the grant.
    pub fn sync_owned_surfaces(&mut self, keys: &[String], now: i64) {
        let gone: Vec<String> = self.state.owned_surfaces.iter().filter(|k| !keys.contains(k)).cloned().collect();
        for key in gone {
            let pref = format!("{key} ");
            self.sent.retain(|k, _| !k.starts_with(&pref));
            self.narrate(now, |s| s.drop_track(&key));
        }
        // A key may also carry grants from before it went (a camera turned off, grants dropped above).
        let keys = keys.to_vec();
        self.silently(|s| s.set_owned_surfaces(&keys));
    }

    /// Remote video surfaces we receive right now (subscribed and not muted). New ones get a
    /// snapshot request (late joiner); ones that went away are dropped silently — every peer drops
    /// them itself.
    pub fn sync_remote_surfaces(&mut self, keys: &[String]) {
        let gone: Vec<String> = self.remote_live.iter().filter(|k| !keys.contains(k)).cloned().collect();
        for k in &gone {
            self.silently(|s| s.drop_track(k));
        }
        let fresh: Vec<String> = keys.iter().filter(|k| !self.remote_live.contains(k)).cloned().collect();
        for k in fresh {
            let owner = owner_of(&k).to_owned();
            if owner.is_empty() || owner == self.me {
                continue;
            }
            let m = AnnotMsg::new(&self.room, &k, Body::SnapshotRequest);
            self.push_out(vec![m], &[owner]);
        }
        self.remote_live = keys.iter().filter(|k| !owner_of(k).is_empty() && owner_of(k) != self.me).cloned().collect();
    }

    /// A participant left: forget their budget, drop their surfaces and pending asks silently,
    /// then withdraw their grants on OUR surfaces out loud.
    pub fn participant_left(&mut self, identity: &str, now: i64) {
        self.limiter.forget(identity);
        let id = identity.to_owned();
        self.silently(|s| {
            s.drop_track(&track_key(&id, CAMERA_SOURCE));
            s.drop_track(&track_key(&id, SCREEN_SHARE_SOURCE));
            s.drop_requests_from(&id);
        });
        self.remote_live.retain(|k| owner_of(k) != identity);
        let me = self.me.clone();
        self.narrate(now, |s| s.revoke_all_from(&me, &id));
    }

    /// The 1 s tick: requests lapse silently; the laser watchdog and fade run out loud (a stroke the
    /// watchdog closes sends its stroke.end). True when anything changed.
    pub fn tick(&mut self, now: i64) -> bool {
        let a = self.silently(|s| s.expire_requests(now, REQUEST_TTL_MS));
        let b = self.narrate(now, |s| s.expire_lasers(now));
        a || b
    }

    /// Frame-rate expiry for renderers (no packets unless a watchdog closes one of ours).
    pub fn expire_lasers(&mut self, now: i64) -> bool {
        self.narrate(now, |s| s.expire_lasers(now))
    }

    // ── the local user's actions ──

    pub fn set_enabled(&mut self, v: bool) {
        self.silently(|s| s.set_enabled(v));
    }
    pub fn set_color(&mut self, c: &str) {
        if super::codec::is_color(c) {
            let c = c.to_owned();
            self.silently(|s| s.set_color(&c));
        }
    }
    pub fn set_can_request(&mut self, v: bool) {
        self.silently(|s| s.set_can_request(v));
    }

    /// Start drawing at normalized `p` (the caller rejects a start in the letterbox bar).
    /// Allowed only on a track we are granted on and do not own (the owner never draws on their own).
    pub fn begin_stroke(&mut self, track: &str, p: Point, now: i64) -> Option<String> {
        if owner_of(track) == self.me || !self.state.is_granted(track, &self.me) {
            return None;
        }
        let id = self.new_id(now);
        let me = self.me.clone();
        let track = track.to_owned();
        self.narrate(now, move |s| s.begin_stroke(&track, &me, p, StrokeOpts { id: Some(id), ..Default::default() }, String::new, now))
    }

    pub fn append_point(&mut self, track: &str, id: &str, p: Point, now: i64) -> bool {
        let (track, id) = (track.to_owned(), id.to_owned());
        self.narrate(now, move |s| s.append_points(&track, &id, &[p], now))
    }

    pub fn end_stroke(&mut self, track: &str, id: &str, now: i64) {
        let (track, id) = (track.to_owned(), id.to_owned());
        self.narrate(now, move |s| s.end_stroke(&track, &id, now));
    }

    /// Reduced motion: our released stroke goes at once locally (peers fade it normally).
    pub fn remove_stroke(&mut self, track: &str, id: &str) {
        let (track, id) = (track.to_owned(), id.to_owned());
        self.silently(move |s| s.remove_stroke(&track, &id));
    }

    pub fn request_access(&mut self, track: &str, now: i64) {
        if !self.state.can_request || owner_of(track) == self.me {
            return;
        }
        let track = track.to_owned();
        self.narrate(now, move |s| s.request_access(&track, now));
    }
    pub fn grant(&mut self, track: &str, identity: &str, now: i64) {
        if owner_of(track) != self.me {
            return;
        }
        let (t, i) = (track.to_owned(), identity.to_owned());
        self.narrate(now, move |s| s.grant(&t, &i));
    }
    pub fn deny(&mut self, track: &str, identity: &str, now: i64) {
        if owner_of(track) != self.me {
            return;
        }
        let (t, i) = (track.to_owned(), identity.to_owned());
        self.narrate(now, move |s| s.deny_request(&t, &i, now));
    }
    pub fn revoke(&mut self, track: &str, identity: &str, now: i64) {
        if owner_of(track) != self.me {
            return;
        }
        let (t, i) = (track.to_owned(), identity.to_owned());
        self.narrate(now, move |s| s.revoke(&t, &i));
    }
    pub fn revoke_all_from(&mut self, identity: &str, now: i64) -> Vec<String> {
        let (me, i) = (self.me.clone(), identity.to_owned());
        self.narrate(now, move |s| s.revoke_all_from(&me, &i))
    }
    pub fn grant_on_owned_surface(&mut self, identity: &str, now: i64) -> Option<String> {
        let (me, i) = (self.me.clone(), identity.to_owned());
        self.narrate(now, move |s| s.grant_on_owned_surface(&me, &i))
    }
    pub fn consume_approval(&mut self, track: &str, now: i64) -> bool {
        let t = track.to_owned();
        self.silently(move |s| s.consume_approval(&t, AUTO_ARM_WINDOW_MS, now))
    }

    /// Call end.
    pub fn reset(&mut self) {
        self.state = State::default();
        self.sent = SentState::default();
        self.pending_appends.clear();
        self.gate.cancel();
        self.remote_live.clear();
        self.version += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::super::codec::{to_json, WireStroke};
    use super::super::store::{DENY_COOLDOWN_MS, LASER_TTL_MS, STROKE_IDLE_MS};
    use super::*;

    const ROOM: &str = "room-1";
    const SHARE: &str = "alice|screen_share";

    fn kinds(o: &[Outbound]) -> Vec<&'static str> {
        o.iter().map(|x| x.kind).collect()
    }
    fn deliver(from: &mut Session, to: &mut Session, now: i64) -> Vec<Inbound> {
        let me = from.me().to_owned();
        let to_me = to.me().to_owned();
        from.take_outbox().into_iter().filter(|o| o.to.is_empty() || o.to.contains(&to_me)).map(|o| to.on_data(Some(&me), &o.bytes, now)).collect()
    }

    fn pair() -> (Session, Session) {
        let mut alice = Session::new("alice", ROOM, 1);
        let mut bob = Session::new("bob", ROOM, 2);
        alice.sync_owned_surfaces(&[SHARE.into()], 0);
        bob.sync_remote_surfaces(&[SHARE.into()]);
        // bob's snapshot.request -> alice answers with an empty snapshot
        deliver(&mut bob, &mut alice, 0);
        deliver(&mut alice, &mut bob, 0);
        (alice, bob)
    }

    #[test]
    fn late_joiner_asks_the_owner_for_a_snapshot_and_gets_one_only_back() {
        let mut alice = Session::new("alice", ROOM, 1);
        let mut bob = Session::new("bob", ROOM, 2);
        alice.sync_owned_surfaces(&[SHARE.into()], 0);
        bob.sync_remote_surfaces(&[SHARE.into()]);
        let out = bob.take_outbox();
        assert_eq!(kinds(&out), ["snapshot.request"]);
        assert_eq!(out[0].to, ["alice"]);
        alice.on_data(Some("bob"), &out[0].bytes, 0);
        let snap = alice.take_outbox();
        assert_eq!(kinds(&snap), ["snapshot"]);
        assert_eq!(snap[0].to, ["bob"]);
        // asking again for an already mirrored surface sends nothing
        bob.sync_remote_surfaces(&[SHARE.into()]);
        assert!(bob.take_outbox().is_empty());
    }

    #[test]
    fn request_grant_draw_revoke_end_to_end() {
        let (mut alice, mut bob) = pair();
        // bob cannot draw before a grant
        assert!(bob.begin_stroke(SHARE, Point::new(0.5, 0.5), 10).is_none());
        bob.request_access(SHARE, 10);
        assert_eq!(kinds(&bob.outbox), ["grant.request"]);
        let r = deliver(&mut bob, &mut alice, 10);
        assert!(r[0].queued_request);
        assert_eq!(alice.state.visible_requests("alice", |_| true, 11).len(), 1);
        alice.grant(SHARE, "bob", 20);
        assert_eq!(kinds(&alice.outbox), ["grant.grant", "grant.list"]);
        deliver(&mut alice, &mut bob, 20);
        assert!(bob.state.is_granted(SHARE, "bob"));
        assert!(bob.state.outgoing.is_empty());
        assert!(bob.consume_approval(SHARE, 21), "auto-arm marker set by the live grant");
        // draw
        let id = bob.begin_stroke(SHARE, Point::new(0.1, 0.1), 100).unwrap();
        assert!(bob.append_point(SHARE, &id, Point::new(0.2, 0.2), 110));
        bob.flush(200);
        bob.end_stroke(SHARE, &id, 210);
        let out = bob.take_outbox();
        assert_eq!(kinds(&out), ["stroke.begin", "stroke.append", "stroke.end"]);
        for o in &out {
            assert_eq!(alice.on_data(Some("bob"), &o.bytes, 220).drop, None);
        }
        let st = &alice.state.strokes.get(SHARE).unwrap()[0];
        assert_eq!((st.by.as_str(), st.points.len(), st.closed_at), ("bob", 2, 220));
        assert_eq!(st.id, format!("bob/{id}"));
        // revoke: the next stroke is dropped by the owner
        alice.revoke(SHARE, "bob", 300);
        assert_eq!(kinds(&alice.outbox), ["grant.revoke", "grant.list"]);
        deliver(&mut alice, &mut bob, 300);
        assert!(!bob.state.is_granted(SHARE, "bob"));
        assert!(bob.begin_stroke(SHARE, Point::new(0.3, 0.3), 310).is_none());
        // a forged stroke.begin from bob (patched client) is refused by alice
        let forged = encode(&AnnotMsg::new(ROOM, SHARE, Body::StrokeBegin { id: "x".into(), color: "#FFFFFF".into(), width: 4.0, p: Point::new(0.5, 0.5) })).unwrap();
        assert_eq!(alice.on_data(Some("bob"), &forged, 320).drop.as_deref(), Some("not_granted"));
    }

    #[test]
    fn grant_messages_from_a_non_owner_are_ignored() {
        let (_, mut bob) = pair();
        let fake = encode(&AnnotMsg::new(ROOM, SHARE, Body::GrantList { identities: vec!["bob".into()] })).unwrap();
        assert_eq!(bob.on_data(Some("mallory"), &fake, 0).drop.as_deref(), Some("not owner"));
        assert!(!bob.state.is_granted(SHARE, "bob"));
    }

    #[test]
    fn decline_starts_the_askers_countdown_and_the_owner_enforces_it() {
        let (mut alice, mut bob) = pair();
        bob.request_access(SHARE, 0);
        deliver(&mut bob, &mut alice, 0);
        alice.deny(SHARE, "bob", 5);
        assert_eq!(kinds(&alice.outbox), ["grant.deny"]);
        deliver(&mut alice, &mut bob, 5);
        assert_eq!(bob.state.cooldown_left(SHARE, 10), DENY_COOLDOWN_MS - 5);
        bob.request_access(SHARE, 10);
        assert!(bob.take_outbox().is_empty());
        // a patched asker knocks anyway: queued nothing, no cue
        let knock = encode(&AnnotMsg::new(ROOM, SHARE, Body::GrantRequest)).unwrap();
        assert!(!alice.on_data(Some("bob"), &knock, 20).queued_request);
    }

    #[test]
    fn appends_are_held_to_the_gate_and_never_reordered_past_the_end() {
        let (mut alice, mut bob) = pair();
        bob.request_access(SHARE, 0);
        deliver(&mut bob, &mut alice, 0);
        alice.grant(SHARE, "bob", 0);
        deliver(&mut alice, &mut bob, 0);
        let id = bob.begin_stroke(SHARE, Point::new(0.1, 0.1), 1000).unwrap();
        deliver(&mut bob, &mut alice, 1000);
        // 240 Hz for 100 ms
        let mut t = 1000;
        for i in 0..24 {
            t = 1000 + (i * 1000 / 240);
            bob.append_point(SHARE, &id, Point::new(0.1 + i as f64 * 0.01, 0.1), t);
            if let Some(d) = bob.flush_due() {
                if d <= t {
                    bob.flush(t);
                }
            }
        }
        bob.end_stroke(SHARE, &id, t + 1);
        let out = bob.take_outbox();
        assert!(out.len() <= 5, "{:?}", kinds(&out));
        assert_eq!(*kinds(&out).last().unwrap(), "stroke.end");
        for o in &out {
            alice.on_data(Some("bob"), &o.bytes, t + 2);
        }
        assert_eq!(alice.state.strokes.get(SHARE).unwrap()[0].points.len(), 25, "every point arrived exactly once");
    }

    #[test]
    fn the_watchdog_closes_an_abandoned_stroke_on_every_client_and_sends_its_end() {
        let (mut alice, mut bob) = pair();
        bob.request_access(SHARE, 0);
        deliver(&mut bob, &mut alice, 0);
        alice.grant(SHARE, "bob", 0);
        deliver(&mut alice, &mut bob, 0);
        bob.begin_stroke(SHARE, Point::new(0.1, 0.1), 1000).unwrap();
        deliver(&mut bob, &mut alice, 1000);
        assert!(bob.tick(1000 + STROKE_IDLE_MS));
        assert_eq!(kinds(&bob.outbox), ["stroke.end"]);
        alice.tick(1000 + STROKE_IDLE_MS);
        assert!(alice.state.strokes.get(SHARE).unwrap()[0].closed_at != 0);
        alice.tick(1000 + STROKE_IDLE_MS + LASER_TTL_MS);
        assert!(alice.state.strokes.get(SHARE).unwrap().is_empty(), "laser expiry");
    }

    #[test]
    fn a_surface_that_ends_takes_its_grants_with_it_out_loud() {
        let (mut alice, mut bob) = pair();
        alice.grant(SHARE, "bob", 0);
        deliver(&mut alice, &mut bob, 0);
        assert!(bob.state.can_annotate("bob"));
        alice.sync_owned_surfaces(&[], 10);
        assert_eq!(kinds(&alice.outbox), ["grant.revoke", "grant.list"]);
        deliver(&mut alice, &mut bob, 10);
        assert!(!bob.state.can_annotate("bob"));
        // re-share: no stale grant
        alice.sync_owned_surfaces(&[SHARE.into()], 20);
        assert!(!alice.state.is_granted(SHARE, "bob"));
    }

    #[test]
    fn a_leaver_loses_their_grants_on_my_surfaces_and_their_asks() {
        let (mut alice, mut bob) = pair();
        alice.sync_owned_surfaces(&[SHARE.into(), "alice|camera".into()], 0);
        alice.grant(SHARE, "bob", 0);
        alice.grant("alice|camera", "bob", 0);
        alice.take_outbox();
        bob.request_access("alice|camera", 0);
        alice.participant_left("bob", 5);
        let k = kinds(&alice.take_outbox());
        assert_eq!(k.iter().filter(|x| **x == "grant.list").count(), 2);
        assert!(!alice.state.can_annotate("bob"));
    }

    #[test]
    fn snapshot_brings_a_late_joiner_up_to_date_with_grants_and_strokes() {
        let (mut alice, mut bob) = pair();
        bob.request_access(SHARE, 0);
        deliver(&mut bob, &mut alice, 0);
        alice.grant(SHARE, "bob", 0);
        deliver(&mut alice, &mut bob, 0);
        let id = bob.begin_stroke(SHARE, Point::new(0.1, 0.1), 10).unwrap();
        bob.append_point(SHARE, &id, Point::new(0.2, 0.2), 11);
        bob.flush_all(12);
        deliver(&mut bob, &mut alice, 12);
        let mut carol = Session::new("carol", ROOM, 3);
        carol.sync_remote_surfaces(&[SHARE.into()]);
        deliver(&mut carol, &mut alice, 20);
        deliver(&mut alice, &mut carol, 20);
        assert!(carol.state.is_granted(SHARE, "bob"));
        let st = &carol.state.strokes.get(SHARE).unwrap()[0];
        assert_eq!((st.by.as_str(), st.points.len()), ("bob", 2));
        // and bob's next live append lines up with the snapshot copy
        bob.append_point(SHARE, &id, Point::new(0.3, 0.3), 30);
        bob.flush_all(31);
        deliver(&mut bob, &mut carol, 31);
        assert_eq!(carol.state.strokes.get(SHARE).unwrap()[0].points.len(), 3);
    }

    #[test]
    fn a_snapshot_from_a_non_owner_is_refused() {
        let mut carol = Session::new("carol", ROOM, 3);
        let snap = AnnotMsg::new(ROOM, SHARE, Body::Snapshot { seq: 1, part: 0, of: 1, strokes: vec![WireStroke { id: "a".into(), by: "mallory".into(), color: "#FFFFFF".into(), width: 4.0, points: vec![Point::new(0.5, 0.5)], done: false }], identities: Some(vec!["mallory".into()]) });
        carol.on_data(Some("mallory"), &encode(&snap).unwrap(), 0);
        assert!(carol.state.strokes.get(SHARE).is_none());
        assert!(!carol.state.is_granted(SHARE, "mallory"));
    }

    #[test]
    fn the_owner_never_draws_on_their_own_surface() {
        let mut alice = Session::new("alice", ROOM, 1);
        alice.sync_owned_surfaces(&[SHARE.into()], 0);
        assert!(alice.begin_stroke(SHARE, Point::new(0.5, 0.5), 0).is_none());
    }

    #[test]
    fn a_packet_for_another_room_or_a_flood_is_dropped() {
        let (mut alice, _) = pair();
        let other = encode(&AnnotMsg::new("room-2", SHARE, Body::GrantRequest)).unwrap();
        assert_eq!(alice.on_data(Some("bob"), &other, 0).drop.as_deref(), Some("decode"));
        let req = encode(&AnnotMsg::new(ROOM, SHARE, Body::GrantRequest)).unwrap();
        let drops = (0..1000).filter(|_| alice.on_data(Some("eve"), &req, 0).drop.as_deref() == Some("rate")).count();
        assert_eq!(drops, 400);
        assert_eq!(alice.on_data(None, &req, 0).drop.as_deref(), Some("server"));
    }

    #[test]
    fn outbound_bytes_are_desktop_json() {
        let (mut alice, mut bob) = pair();
        bob.request_access(SHARE, 0);
        let o = bob.take_outbox();
        assert_eq!(String::from_utf8(o[0].bytes.clone()).unwrap(), to_json(&AnnotMsg::new(ROOM, SHARE, Body::GrantRequest)));
        alice.grant(SHARE, "bob", 0);
        assert_eq!(String::from_utf8(alice.take_outbox()[1].bytes.clone()).unwrap(), r#"{"t":"grant.list","room":"room-1","track":"alice|screen_share","identities":["bob"]}"#);
    }
}
