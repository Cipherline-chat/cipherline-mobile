//! The single source of truth for in-call annotations — a port of desktop
//! `utils/annotationStore.ts`, with the clock passed in (`now`, ms) so every rule is testable.
//!
//! ONE tool, the laser: a stroke is a whole mark, solid while the pen is down; when the pen lifts
//! (or the watchdog gives up on it) the whole stroke fades over `LASER_TTL_MS` and is gone. No
//! pen, no undo, no clear. Strokes are stored per TRACK (`identity|source`), points normalized to
//! the video's intrinsic frame. Bounds are enforced here on every mutation — the same limits a
//! receiver applies to remote strokes.
use super::geometry::Point;

/// How long a CLOSED stroke takes to fade from full opacity to gone.
pub const LASER_TTL_MS: i64 = 1500;
/// A live stroke that has had no new point for this long is treated as released.
pub const STROKE_IDLE_MS: i64 = LASER_TTL_MS;
pub const MAX_STROKES_PER_TRACK: usize = 2000;
pub const MAX_POINTS_PER_STROKE: usize = 5000;
pub const MAX_GRANTS: usize = 64;
/// A request to draw (either direction) lapses after this.
pub const REQUEST_TTL_MS: i64 = 60_000;
/// How long an explicit decline holds someone off.
pub const DENY_COOLDOWN_MS: i64 = 60_000;
/// How long an approval stays claimable by the auto-arm.
pub const AUTO_ARM_WINDOW_MS: i64 = 10_000;
pub const DEFAULT_WIDTH: f64 = 4.0;
pub const PALETTE: [&str; 6] = ["#25E0C8", "#FFC94D", "#FF6B5E", "#5E8EE0", "#4ADE80", "#FFFFFF"];
/// livekit-client's `Track.Source.ScreenShare` (and the Android SDK's wire name).
pub const SCREEN_SHARE_SOURCE: &str = "screen_share";
pub const CAMERA_SOURCE: &str = "camera";

pub fn track_key(identity: &str, source: &str) -> String {
    format!("{identity}|{source}")
}
pub fn is_screen_share_track(key: &str) -> bool {
    key.ends_with(&format!("|{SCREEN_SHARE_SOURCE}"))
}
/// The owner half of a track key (everything before the first `|`).
pub fn owner_of(track: &str) -> &str {
    track.split_once('|').map(|(a, _)| a).unwrap_or("")
}
fn pair_key(track: &str, identity: &str) -> String {
    format!("{track}\n{identity}")
}

/// A small insertion-ordered map (JS object semantics: keys keep the order they were added).
#[derive(Debug, Clone, PartialEq)]
pub struct OMap<V>(pub Vec<(String, V)>);

impl<V> Default for OMap<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> OMap<V> {
    pub fn get(&self, k: &str) -> Option<&V> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut V> {
        self.0.iter_mut().find(|(key, _)| key == k).map(|(_, v)| v)
    }
    pub fn contains(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    pub fn insert(&mut self, k: String, v: V) {
        match self.get_mut(&k) {
            Some(slot) => *slot = v,
            None => self.0.push((k, v)),
        }
    }
    pub fn remove(&mut self, k: &str) -> Option<V> {
        let i = self.0.iter().position(|(key, _)| key == k)?;
        Some(self.0.remove(i).1)
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(k, _)| k)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn retain(&mut self, mut f: impl FnMut(&String, &V) -> bool) {
        self.0.retain(|(k, v)| f(k, v))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub id: String,
    /// LiveKit identity of the participant who drew it.
    pub by: String,
    pub color: String,
    /// Line width at a 1920-wide frame (CSS px on desktop); renderers scale it.
    pub width: f64,
    pub points: Vec<Point>,
    /// LOCAL clock of the last point appended (watchdog only; never on the wire).
    pub updated_at: i64,
    /// LOCAL clock at which the stroke closed and started to fade; 0 while live.
    pub closed_at: i64,
}

impl Stroke {
    pub fn is_live(&self) -> bool {
        self.closed_at == 0
    }
}

/// Opacity of a WHOLE stroke at `at`: 1 while live, then a linear ramp to 0 over one TTL.
pub fn stroke_alpha(closed_at: i64, at: i64) -> f64 {
    if closed_at == 0 {
        1.0
    } else {
        (1.0 - (at - closed_at) as f64 / LASER_TTL_MS as f64).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// Draw mode is on.
    pub enabled: bool,
    pub color: String,
    pub width: f64,
    /// track -> strokes, oldest first.
    pub strokes: OMap<Vec<Stroke>>,
    /// track -> identities allowed to draw (authoritative for OUR tracks, a mirror otherwise).
    pub grants: OMap<Vec<String>>,
    /// track -> identities with a pending request (our tracks only).
    pub requests: OMap<Vec<String>>,
    /// OWNER side of the decline cooldown: `track\nidentity` -> when they may ask again.
    pub denied_until: OMap<i64>,
    /// VIEWER side of the same cooldown: track -> when we may ask again.
    pub cooldown_until: OMap<i64>,
    /// Tracks WE have asked to annotate and not yet heard back on.
    pub outgoing: Vec<String>,
    /// When each pending request was made: incoming `track\nidentity`, outgoing `track`.
    pub requested_at: OMap<i64>,
    /// VIEWER side: track -> when the owner APPROVED our pending request (one-shot auto-arm marker).
    pub approved_at: OMap<i64>,
    /// May the local user ASK in this call (DM/group: yes; server channel: ANNOTATE).
    pub can_request: bool,
    /// Tracks the local user is publishing right now (the surfaces we can hand out access to).
    pub owned_surfaces: Vec<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            enabled: false,
            color: PALETTE[0].to_owned(),
            width: DEFAULT_WIDTH,
            strokes: OMap::default(),
            grants: OMap::default(),
            requests: OMap::default(),
            denied_until: OMap::default(),
            cooldown_until: OMap::default(),
            outgoing: Vec::new(),
            requested_at: OMap::default(),
            approved_at: OMap::default(),
            can_request: true,
            owned_surfaces: Vec::new(),
        }
    }
}

fn clean(p: Point) -> Option<Point> {
    (p.x.is_finite() && p.y.is_finite()).then(|| Point::new(p.x.clamp(0.0, 1.0), p.y.clamp(0.0, 1.0)))
}

/// Options for a new stroke (remote strokes carry their own id / colour / width).
#[derive(Debug, Clone, Default)]
pub struct StrokeOpts {
    pub id: Option<String>,
    pub color: Option<String>,
    pub width: Option<f64>,
}

impl State {
    pub fn set_enabled(&mut self, v: bool) {
        self.enabled = v;
    }
    pub fn set_color(&mut self, c: &str) {
        self.color = c.to_owned();
    }
    pub fn set_width(&mut self, w: f64) {
        self.width = w.clamp(1.0, 24.0);
    }

    /// Start a stroke; `None` (nothing recorded) when the first point is malformed.
    pub fn begin_stroke(&mut self, key: &str, by: &str, first: Point, opts: StrokeOpts, new_id: impl FnOnce() -> String, now: i64) -> Option<String> {
        let p = clean(first)?;
        let stroke = Stroke {
            id: opts.id.unwrap_or_else(new_id),
            by: by.to_owned(),
            color: opts.color.unwrap_or_else(|| self.color.clone()),
            width: opts.width.unwrap_or(self.width),
            points: vec![p],
            updated_at: now,
            closed_at: 0,
        };
        let id = stroke.id.clone();
        let list = match self.strokes.get_mut(key) {
            Some(l) => l,
            None => {
                self.strokes.insert(key.to_owned(), Vec::new());
                self.strokes.get_mut(key).unwrap()
            }
        };
        list.push(stroke);
        // Oldest-first eviction keeps memory bounded on an hour-long share.
        if list.len() > MAX_STROKES_PER_TRACK {
            let extra = list.len() - MAX_STROKES_PER_TRACK;
            list.drain(..extra);
        }
        Some(id)
    }

    /// Extend a live stroke. `false` = nothing to extend (unknown, closed, or full — full CLOSES
    /// it) so the drawing surface starts a fresh stroke instead of leaving the pen dead.
    pub fn append_points(&mut self, key: &str, id: &str, points: &[Point], now: i64) -> bool {
        let Some(list) = self.strokes.get_mut(key) else { return false };
        let Some(s) = list.iter_mut().find(|s| s.id == id) else { return false };
        if s.closed_at != 0 {
            return false;
        }
        let add: Vec<Point> = points.iter().copied().filter_map(clean).collect();
        if add.is_empty() {
            return true; // alive; these points were junk
        }
        let room = MAX_POINTS_PER_STROKE.saturating_sub(s.points.len());
        if room == 0 {
            s.closed_at = now;
            return false;
        }
        s.points.extend(add.into_iter().take(room));
        s.updated_at = now;
        true
    }

    /// The pen lifted (locally, or a peer's `stroke.end` arrived): the stroke starts to fade now.
    pub fn end_stroke(&mut self, key: &str, id: &str, now: i64) {
        if let Some(s) = self.strokes.get_mut(key).and_then(|l| l.iter_mut().find(|s| s.id == id)) {
            if s.closed_at == 0 {
                s.closed_at = now;
            }
        }
    }

    /// Remove one stroke outright (reduced motion only).
    pub fn remove_stroke(&mut self, key: &str, id: &str) {
        if let Some(l) = self.strokes.get_mut(key) {
            l.retain(|s| s.id != id);
        }
    }

    pub fn clear_track(&mut self, key: &str) {
        if let Some(l) = self.strokes.get_mut(key) {
            l.clear();
        }
    }

    /// Age the lasers: watchdog-close idle live strokes, remove fully faded ones. True when the
    /// stroke DATA changed.
    pub fn expire_lasers(&mut self, at: i64) -> bool {
        let mut changed = false;
        for (_, list) in self.strokes.0.iter_mut() {
            list.retain_mut(|s| {
                if s.closed_at == 0 {
                    if at - s.updated_at >= STROKE_IDLE_MS {
                        s.closed_at = at;
                        changed = true;
                    }
                    return true;
                }
                if at - s.closed_at < LASER_TTL_MS {
                    return true;
                }
                changed = true;
                false
            });
        }
        changed
    }

    /// Everything for one track goes with the track: strokes, grants, requests, both halves of the
    /// decline cooldown, the outgoing ask, the owned-surface entry and the approval marker.
    pub fn drop_track(&mut self, key: &str) {
        let pref = format!("{key}\n");
        self.strokes.remove(key);
        self.grants.remove(key);
        self.requests.remove(key);
        self.cooldown_until.remove(key);
        self.denied_until.retain(|k, _| !k.starts_with(&pref));
        self.outgoing.retain(|k| k != key);
        self.requested_at.retain(|k, _| k != key && !k.starts_with(&pref));
        self.owned_surfaces.retain(|k| k != key);
        self.approved_at.remove(key);
    }

    // ── grants ──

    /// A viewer asked (streamer side). True only when NEWLY queued (worth the notification cue):
    /// never for a repeat, someone already granted, or someone inside their decline cooldown.
    pub fn add_request(&mut self, key: &str, identity: &str, now: i64) -> bool {
        if identity.is_empty() || self.grants.get(key).is_some_and(|g| g.iter().any(|i| i == identity)) {
            return false;
        }
        if let Some(until) = self.denied_until.get(&pair_key(key, identity)) {
            if now < *until {
                return false;
            }
        }
        let cur = self.requests.get(key).cloned().unwrap_or_default();
        if cur.iter().any(|i| i == identity) {
            return false;
        }
        let mut next = cur;
        next.push(identity.to_owned());
        if next.len() > MAX_GRANTS {
            next.drain(..next.len() - MAX_GRANTS);
        }
        self.requests.insert(key.to_owned(), next);
        self.requested_at.insert(pair_key(key, identity), now);
        true
    }

    /// Streamer declines: drops the request AND books the cooldown against that person.
    pub fn deny_request(&mut self, key: &str, identity: &str, now: i64) {
        if identity.is_empty() {
            return;
        }
        if let Some(r) = self.requests.get_mut(key) {
            r.retain(|i| i != identity);
        }
        self.requested_at.remove(&pair_key(key, identity));
        self.denied_until.insert(pair_key(key, identity), now + DENY_COOLDOWN_MS);
    }

    /// `identity` left: their pending asks go (their decline cooldown stays).
    pub fn drop_requests_from(&mut self, identity: &str) {
        if identity.is_empty() {
            return;
        }
        let tracks: Vec<String> = self.requests.iter().filter(|(_, ids)| ids.iter().any(|i| i == identity)).map(|(k, _)| k.clone()).collect();
        for k in tracks {
            if let Some(r) = self.requests.get_mut(&k) {
                r.retain(|i| i != identity);
            }
            self.requested_at.remove(&pair_key(&k, identity));
        }
    }

    /// Streamer grants (also clears their request and any decline cooldown — a yes outranks a no).
    pub fn grant(&mut self, key: &str, identity: &str) {
        if identity.is_empty() {
            return;
        }
        let cur = self.grants.get(key).cloned().unwrap_or_default();
        if !cur.iter().any(|i| i == identity) {
            let mut next = cur;
            next.push(identity.to_owned());
            if next.len() > MAX_GRANTS {
                next.drain(..next.len() - MAX_GRANTS);
            }
            self.grants.insert(key.to_owned(), next);
        }
        if let Some(r) = self.requests.get_mut(key) {
            r.retain(|i| i != identity);
        }
        self.requested_at.remove(&pair_key(key, identity));
        self.denied_until.remove(&pair_key(key, identity));
    }

    pub fn revoke(&mut self, key: &str, identity: &str) {
        if let Some(g) = self.grants.get_mut(key) {
            g.retain(|i| i != identity);
        }
    }

    /// Revoke `identity` from EVERY track `owner` owns (a name's menu means all of our surfaces).
    pub fn revoke_all_from(&mut self, owner: &str, identity: &str) -> Vec<String> {
        if owner.is_empty() || identity.is_empty() {
            return Vec::new();
        }
        let keys = self.owned_grant_tracks(owner, identity);
        for k in &keys {
            if let Some(g) = self.grants.get_mut(k) {
                g.retain(|i| i != identity);
            }
        }
        keys
    }

    /// Mirror the owner's published list for a track (replaces wholesale).
    pub fn set_grant_list(&mut self, key: &str, identities: &[String]) {
        let mut next: Vec<String> = Vec::new();
        for i in identities {
            if !i.is_empty() && !next.contains(i) {
                next.push(i.clone());
            }
        }
        next.truncate(MAX_GRANTS);
        if self.grants.get(key) == Some(&next) {
            return;
        }
        self.grants.insert(key.to_owned(), next);
    }

    pub fn set_can_request(&mut self, v: bool) {
        self.can_request = v;
    }

    pub fn set_owned_surfaces(&mut self, keys: &[String]) {
        let mut next: Vec<String> = Vec::new();
        for k in keys {
            if !k.is_empty() && !next.contains(k) {
                next.push(k.clone());
            }
        }
        if next.len() == self.owned_surfaces.len() && next.iter().all(|k| self.owned_surfaces.contains(k)) {
            return;
        }
        self.owned_surfaces = next;
    }

    /// The surface "Allow annotating" would grant on: our screen share, else our camera.
    pub fn grant_target(&self, owner: &str) -> Option<String> {
        let mine: Vec<&String> = self.owned_surfaces.iter().filter(|k| k.starts_with(&format!("{owner}|"))).collect();
        mine.iter().find(|k| is_screen_share_track(k)).or(mine.first()).map(|k| (*k).clone())
    }

    /// Give `identity` access unasked on our screen share (else camera). Returns the track.
    pub fn grant_on_owned_surface(&mut self, owner: &str, identity: &str) -> Option<String> {
        if owner.is_empty() || identity.is_empty() || identity == owner {
            return None;
        }
        let target = self.grant_target(owner)?;
        if !self.grants.get(&target).is_some_and(|g| g.iter().any(|i| i == identity)) {
            self.grant(&target, identity);
        }
        Some(target)
    }

    /// Viewer: ask the owner of `key`. Idempotent; a no-op inside a decline cooldown.
    pub fn request_access(&mut self, key: &str, now: i64) {
        if self.outgoing.iter().any(|k| k == key) || self.cooldown_left(key, now) > 0 {
            return;
        }
        self.outgoing.push(key.to_owned());
        self.requested_at.insert(key.to_owned(), now);
    }

    pub fn clear_outgoing(&mut self, key: &str) {
        if !self.outgoing.iter().any(|k| k == key) {
            return;
        }
        self.outgoing.retain(|k| k != key);
        self.requested_at.remove(key);
    }

    pub fn mark_approved(&mut self, key: &str, now: i64) {
        if !key.is_empty() {
            self.approved_at.insert(key.to_owned(), now);
        }
    }

    /// Spend the approval marker: true only when present and inside `window_ms`.
    pub fn consume_approval(&mut self, key: &str, window_ms: i64, now: i64) -> bool {
        match self.approved_at.remove(key) {
            Some(at) => now - at <= window_ms,
            None => false,
        }
    }

    /// Viewer: the owner said no — the ask ends and the countdown starts.
    pub fn enter_cooldown(&mut self, key: &str, ms: i64, now: i64) {
        self.requested_at.remove(key);
        self.outgoing.retain(|k| k != key);
        self.cooldown_until.insert(key.to_owned(), now + ms);
    }

    /// Drop requests older than `ttl` (both directions), lapsed cooldowns (both sides) and stale
    /// approval markers. True when something changed.
    pub fn expire_requests(&mut self, at: i64, ttl: i64) -> bool {
        let mut changed = false;
        let stale: Vec<String> = self.requested_at.iter().filter(|(_, t)| at - **t >= ttl).map(|(k, _)| k.clone()).collect();
        for k in stale {
            self.requested_at.remove(&k);
            changed = true;
            match k.split_once('\n') {
                None => self.outgoing.retain(|o| *o != k),
                Some((track, id)) => {
                    let mut list = self.requests.get(track).cloned().unwrap_or_default();
                    list.retain(|i| i != id);
                    self.requests.insert(track.to_owned(), list);
                }
            }
        }
        let n = self.denied_until.len();
        self.denied_until.retain(|_, until| at < *until);
        changed |= self.denied_until.len() != n;
        let n = self.cooldown_until.len();
        self.cooldown_until.retain(|_, until| at < *until);
        changed |= self.cooldown_until.len() != n;
        let n = self.approved_at.len();
        self.approved_at.retain(|_, t| at - *t <= AUTO_ARM_WINDOW_MS);
        changed |= self.approved_at.len() != n;
        changed
    }

    // ── selectors ──

    /// ms left on the decline cooldown for `key`, 0 when we may ask again.
    pub fn cooldown_left(&self, key: &str, now: i64) -> i64 {
        self.cooldown_until.get(key).map(|u| (u - now).max(0)).unwrap_or(0)
    }

    /// May `identity` draw on `key`? The owner always may; otherwise only if granted.
    pub fn is_granted(&self, key: &str, identity: &str) -> bool {
        key.starts_with(&format!("{identity}|")) || self.grants.get(key).is_some_and(|g| g.iter().any(|i| i == identity))
    }

    /// Tracks owned by `owner` that `identity` is granted on.
    pub fn owned_grant_tracks(&self, owner: &str, identity: &str) -> Vec<String> {
        if owner.is_empty() || identity.is_empty() {
            return Vec::new();
        }
        let pref = format!("{owner}|");
        self.grants.iter().filter(|(k, g)| k.starts_with(&pref) && g.iter().any(|i| i == identity)).map(|(k, _)| k.clone()).collect()
    }

    /// The pencil badge: `identity` holds an EXPLICIT grant somewhere in this call.
    pub fn can_annotate(&self, identity: &str) -> bool {
        !identity.is_empty() && self.grants.iter().any(|(_, g)| g.iter().any(|i| i == identity))
    }

    /// "Stop annotating" applies: they hold a grant on a surface WE own.
    pub fn can_revoke(&self, owner: &str, identity: &str) -> bool {
        !self.owned_grant_tracks(owner, identity).is_empty()
    }

    /// "Allow annotating" applies: we publish a surface and they hold no grant on any of ours.
    pub fn can_grant_annotation(&self, owner: &str, identity: &str) -> bool {
        if owner.is_empty() || identity.is_empty() || identity == owner || self.can_revoke(owner, identity) {
            return false;
        }
        self.owned_surfaces.iter().any(|k| k.starts_with(&format!("{owner}|")))
    }

    /// Requests waiting on OUR surfaces from people still present, oldest first (desktop
    /// `visibleAnnotationRequests`: the dock rows).
    pub fn visible_requests(&self, me: &str, is_present: impl Fn(&str) -> bool, at: i64) -> Vec<(String, String, i64)> {
        if me.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (track, ids) in self.requests.iter() {
            if owner_of(track) != me {
                continue;
            }
            for id in ids {
                if id.is_empty() || id == me {
                    continue;
                }
                let Some(t) = self.requested_at.get(&pair_key(track, id)) else { continue };
                if at - *t >= REQUEST_TTL_MS || !is_present(id) {
                    continue;
                }
                out.push((track.clone(), id.clone(), *t));
            }
        }
        out.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)).then_with(|| a.1.cmp(&b.1)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: &str = "alice|screen_share";
    fn id_gen() -> impl FnMut() -> String {
        let mut n = 0;
        move || {
            n += 1;
            format!("id{n}")
        }
    }
    fn begin(s: &mut State, key: &str, by: &str, p: Point, now: i64) -> Option<String> {
        let mut g = id_gen();
        s.begin_stroke(key, by, p, StrokeOpts::default(), || format!("{}-{}", g(), now), now)
    }

    #[test]
    fn starts_disabled_with_the_brand_colour_and_clamps_width() {
        let mut s = State::default();
        assert!(!s.enabled);
        assert_eq!(s.color, "#25E0C8");
        s.set_width(100.0);
        assert_eq!(s.width, 24.0);
        s.set_width(0.0);
        assert_eq!(s.width, 1.0);
    }

    #[test]
    fn begin_append_end_records_a_finished_stroke_with_normalized_points() {
        let mut s = State::default();
        let id = begin(&mut s, K, "alice", Point::new(0.1, 0.1), 0).unwrap();
        assert!(s.append_points(K, &id, &[Point::new(0.2, 0.2), Point::new(0.3, 0.3)], 10));
        s.end_stroke(K, &id, 20);
        let st = &s.strokes.get(K).unwrap()[0];
        assert_eq!(st.points.len(), 3);
        assert_eq!(st.closed_at, 20);
        assert_eq!(st.by, "alice");
    }

    #[test]
    fn rejects_a_malformed_first_point_and_clamps_drift() {
        let mut s = State::default();
        assert!(begin(&mut s, K, "a", Point::new(f64::NAN, 0.0), 0).is_none());
        let id = begin(&mut s, K, "a", Point::new(0.5, 0.5), 0).unwrap();
        s.append_points(K, &id, &[Point::new(1.5, -0.5), Point::new(f64::INFINITY, 0.2)], 1);
        assert_eq!(s.strokes.get(K).unwrap()[0].points, vec![Point::new(0.5, 0.5), Point::new(1.0, 0.0)]);
    }

    #[test]
    fn ignores_appends_after_end_and_for_unknown_ids() {
        let mut s = State::default();
        let id = begin(&mut s, K, "a", Point::new(0.5, 0.5), 0).unwrap();
        s.end_stroke(K, &id, 1);
        assert!(!s.append_points(K, &id, &[Point::new(0.6, 0.6)], 2));
        assert!(!s.append_points(K, "nope", &[Point::new(0.6, 0.6)], 2));
        assert_eq!(s.strokes.get(K).unwrap()[0].points.len(), 1);
    }

    #[test]
    fn caps_points_per_stroke_by_closing() {
        let mut s = State::default();
        let id = begin(&mut s, K, "a", Point::new(0.0, 0.0), 0).unwrap();
        let pts: Vec<Point> = (0..MAX_POINTS_PER_STROKE + 50).map(|i| Point::new((i % 100) as f64 / 100.0, 0.5)).collect();
        assert!(s.append_points(K, &id, &pts, 1));
        assert_eq!(s.strokes.get(K).unwrap()[0].points.len(), MAX_POINTS_PER_STROKE);
        assert!(!s.append_points(K, &id, &[Point::new(0.1, 0.1)], 2), "a full stroke closes");
        assert_eq!(s.strokes.get(K).unwrap()[0].closed_at, 2);
    }

    #[test]
    fn evicts_the_oldest_strokes_past_the_per_track_cap() {
        let mut s = State::default();
        for i in 0..MAX_STROKES_PER_TRACK + 5 {
            s.begin_stroke(K, "a", Point::new(0.1, 0.1), StrokeOpts { id: Some(format!("s{i}")), ..Default::default() }, String::new, 0);
        }
        let l = s.strokes.get(K).unwrap();
        assert_eq!(l.len(), MAX_STROKES_PER_TRACK);
        assert_eq!(l[0].id, "s5");
    }

    #[test]
    fn a_live_stroke_is_never_eroded_then_fades_whole_from_release() {
        let mut s = State::default();
        let id = begin(&mut s, K, "a", Point::new(0.1, 0.1), 0).unwrap();
        for t in (100..1400).step_by(100) {
            s.append_points(K, &id, &[Point::new(t as f64 / 2000.0, 0.1)], t);
            assert!(!s.expire_lasers(t));
        }
        assert_eq!(s.strokes.get(K).unwrap()[0].points.len(), 14);
        s.end_stroke(K, &id, 2000);
        assert!(!s.expire_lasers(2000 + LASER_TTL_MS - 1));
        assert_eq!(stroke_alpha(2000, 2000 + LASER_TTL_MS / 2), 0.5);
        assert!(s.expire_lasers(2000 + LASER_TTL_MS));
        assert!(s.strokes.get(K).unwrap().is_empty());
    }

    #[test]
    fn watchdog_closes_an_unreleased_stroke_then_it_fades() {
        let mut s = State::default();
        let id = begin(&mut s, K, "remote", Point::new(0.1, 0.1), 0).unwrap();
        assert!(!s.expire_lasers(STROKE_IDLE_MS - 1));
        assert!(s.expire_lasers(STROKE_IDLE_MS));
        assert_eq!(s.strokes.get(K).unwrap()[0].closed_at, STROKE_IDLE_MS);
        assert!(!s.append_points(K, &id, &[Point::new(0.2, 0.2)], STROKE_IDLE_MS + 1), "pen restarts instead of dying");
        assert!(s.expire_lasers(STROKE_IDLE_MS + LASER_TTL_MS));
        assert!(s.strokes.get(K).unwrap().is_empty());
    }

    #[test]
    fn stroke_alpha_ramp() {
        assert_eq!(stroke_alpha(0, 999_999), 1.0);
        assert_eq!(stroke_alpha(1000, 1000), 1.0);
        assert_eq!(stroke_alpha(1000, 1000 + LASER_TTL_MS), 0.0);
        assert_eq!(stroke_alpha(1000, 1000 + 10 * LASER_TTL_MS), 0.0);
    }

    #[test]
    fn grants_owner_implicit_request_grant_revoke() {
        let mut s = State::default();
        assert!(s.is_granted(K, "alice"));
        assert!(!s.is_granted(K, "bob"));
        assert!(s.add_request(K, "bob", 0));
        assert!(!s.add_request(K, "bob", 1), "a repeat is not queued");
        s.grant(K, "bob");
        assert!(s.is_granted(K, "bob"));
        assert!(s.requests.get(K).unwrap().is_empty());
        assert!(!s.add_request(K, "bob", 2), "already granted is not queued");
        s.revoke(K, "bob");
        assert!(!s.is_granted(K, "bob"));
    }

    #[test]
    fn set_grant_list_replaces_dedups_drops_empties_caps() {
        let mut s = State::default();
        let mut ids: Vec<String> = vec!["a".into(), "a".into(), "".into(), "b".into()];
        ids.extend((0..100).map(|i| format!("u{i}")));
        s.set_grant_list(K, &ids);
        let g = s.grants.get(K).unwrap();
        assert_eq!(g.len(), MAX_GRANTS);
        assert_eq!(&g[..2], &["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn drop_track_forgets_everything_for_that_track_only() {
        let mut s = State::default();
        let other = "carol|camera";
        begin(&mut s, K, "alice", Point::new(0.1, 0.1), 0);
        s.grant(K, "bob");
        s.add_request(K, "dan", 0);
        s.deny_request(K, "eve", 0);
        s.request_access(other, 0);
        s.drop_track(K);
        assert!(!s.strokes.contains(K) && !s.grants.contains(K) && !s.requests.contains(K));
        assert!(s.denied_until.is_empty());
        assert!(s.outgoing.contains(&other.to_string()));
        assert!(s.requested_at.contains(other));
    }

    #[test]
    fn revoke_all_from_takes_every_surface_i_own_and_nothing_else() {
        let mut s = State::default();
        s.grant("me|camera", "bob");
        s.grant("me|screen_share", "bob");
        s.grant("me|screen_share", "carol");
        s.set_grant_list("other|screen_share", &["bob".into()]);
        let mut changed = s.revoke_all_from("me", "bob");
        changed.sort();
        assert_eq!(changed, ["me|camera", "me|screen_share"]);
        assert!(s.is_granted("other|screen_share", "bob"));
        assert!(s.is_granted("me|screen_share", "carol"));
        assert!(s.revoke_all_from("me", "bob").is_empty());
    }

    #[test]
    fn grant_on_owned_surface_prefers_the_share_and_clears_a_cooldown() {
        let mut s = State::default();
        assert_eq!(s.grant_on_owned_surface("me", "bob"), None);
        s.set_owned_surfaces(&["me|camera".into()]);
        assert_eq!(s.grant_target("me").as_deref(), Some("me|camera"));
        s.set_owned_surfaces(&["me|camera".into(), "me|screen_share".into()]);
        s.deny_request("me|screen_share", "bob", 0);
        assert_eq!(s.grant_on_owned_surface("me", "bob").as_deref(), Some("me|screen_share"));
        assert!(s.denied_until.is_empty());
        assert_eq!(s.grant_on_owned_surface("me", "me"), None);
        assert!(!s.can_grant_annotation("me", "bob"));
        assert!(s.can_revoke("me", "bob"));
        assert!(s.can_grant_annotation("me", "carol"));
    }

    #[test]
    fn badge_is_explicit_grants_only() {
        let mut s = State::default();
        assert!(!s.can_annotate("alice"));
        s.grant(K, "bob");
        assert!(s.can_annotate("bob"));
        assert!(!s.can_annotate("alice"), "the owner's implicit right is not a badge");
        s.revoke(K, "bob");
        assert!(!s.can_annotate("bob"));
        assert!(!s.can_annotate(""));
    }

    #[test]
    fn requests_expire_on_both_sides() {
        let mut s = State::default();
        s.request_access("x|camera", 0);
        s.add_request(K, "bob", 0);
        assert!(!s.expire_requests(REQUEST_TTL_MS - 1, REQUEST_TTL_MS));
        assert!(s.expire_requests(REQUEST_TTL_MS, REQUEST_TTL_MS));
        assert!(s.outgoing.is_empty());
        assert!(s.requests.get(K).unwrap().is_empty());
        s.request_access("x|camera", REQUEST_TTL_MS);
        assert_eq!(s.outgoing, ["x|camera"]);
    }

    #[test]
    fn decline_cooldown_owner_side_refuses_until_it_lapses() {
        let mut s = State::default();
        s.add_request(K, "bob", 0);
        s.deny_request(K, "bob", 0);
        assert!(s.requests.get(K).unwrap().is_empty());
        assert!(!s.add_request(K, "bob", DENY_COOLDOWN_MS - 1));
        assert!(s.add_request(K, "bob", DENY_COOLDOWN_MS));
        s.deny_request(K, "bob", 100);
        s.grant(K, "bob");
        assert!(s.denied_until.is_empty(), "a yes outranks an earlier no");
    }

    #[test]
    fn decline_cooldown_viewer_side_blocks_asking_only_on_that_surface() {
        let mut s = State::default();
        s.request_access(K, 0);
        s.enter_cooldown(K, DENY_COOLDOWN_MS, 0);
        assert!(s.outgoing.is_empty());
        assert_eq!(s.cooldown_left(K, 1000), DENY_COOLDOWN_MS - 1000);
        s.request_access(K, 1000);
        assert!(s.outgoing.is_empty());
        s.request_access("alice|camera", 1000);
        assert_eq!(s.outgoing, ["alice|camera"]);
        assert!(s.expire_requests(DENY_COOLDOWN_MS, REQUEST_TTL_MS));
        assert_eq!(s.cooldown_left(K, DENY_COOLDOWN_MS), 0);
    }

    #[test]
    fn approval_marker_is_one_shot_and_windowed() {
        let mut s = State::default();
        s.mark_approved(K, 0);
        assert!(s.consume_approval(K, AUTO_ARM_WINDOW_MS, 5));
        assert!(!s.consume_approval(K, AUTO_ARM_WINDOW_MS, 6));
        s.mark_approved(K, 0);
        assert!(!s.consume_approval(K, AUTO_ARM_WINDOW_MS, AUTO_ARM_WINDOW_MS + 1));
    }

    #[test]
    fn visible_requests_are_mine_present_live_and_oldest_first() {
        let mut s = State::default();
        s.add_request("me|screen_share", "bob", 20);
        s.add_request("me|camera", "carol", 10);
        s.add_request("me|camera", "gone", 5);
        s.add_request("other|camera", "dan", 1);
        let v = s.visible_requests("me", |id| id != "gone", 30);
        assert_eq!(v, vec![("me|camera".to_string(), "carol".to_string(), 10), ("me|screen_share".to_string(), "bob".to_string(), 20)]);
        assert!(s.visible_requests("me", |_| true, 20 + REQUEST_TTL_MS).is_empty());
    }

    #[test]
    fn screen_share_is_read_off_the_source_half() {
        assert!(is_screen_share_track("a|screen_share"));
        assert!(!is_screen_share_track("screenprinter|camera"));
        assert_eq!(owner_of("bob|camera"), "bob");
        assert_eq!(owner_of("nopipe"), "");
    }
}
