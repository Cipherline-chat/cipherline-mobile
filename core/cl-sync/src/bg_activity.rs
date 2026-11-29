//! battery-3: what the app did in the BACKGROUND over the last 24 hours, for Settings > Advanced > Troubleshooting.
//!
//! Counters only: how many push wakes were handled, for how many seconds a socket was open while the app was backgrounded, how often the
//! socket (re)connected / was dialled in the background, and how often the background grace closed it. Nothing here names a chat, a person
//! or a message, and nothing leaves the phone (the numbers are read by the app's own screen and by the owner's "copy"). Hourly buckets, the
//! last 24 kept, persisted as one small JSON value in the encrypted store (`meta` key [`META_KEY`]) so a push-woken process that is killed a
//! minute later still adds to the same totals.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const META_KEY: &str = "bg_activity.v1";
const HOUR_MS: i64 = 3_600_000;
const KEEP_HOURS: i64 = 24;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Bucket {
    /// `now_ms / HOUR_MS`.
    hour: i64,
    wakes: u32,
    connected_ms: u64,
    reconnects: u32,
    dials: u32,
    grace_closes: u32,
    /// API requests made while the app was not on screen, by route SHAPE ("GET /servers/:id/unread"): no id, no query, no body.
    #[serde(default)]
    req: BTreeMap<String, u32>,
}

/// At most this many distinct route shapes per hour; the rest count as [`OTHER`].
const MAX_SHAPES: usize = 24;
const OTHER: &str = "(other)";

/// "GET /servers/9f1c…/unread?x=1" -> "GET /servers/:id/unread". Segments that look like an id (a UUID, a long hex or numeric run) become
/// `:id`; anything else that is not a short lowercase word becomes `:x`. Never longer than 64 characters.
pub fn route_shape(method: &str, path: &str) -> String {
    let path = path.split('?').next().unwrap_or("");
    let segs: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(|s| {
        let hex = s.len() >= 8 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        let num = s.chars().all(|c| c.is_ascii_digit());
        let word = s.len() <= 32 && s.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c == '-');
        if hex || num { ":id".to_owned() } else if word { s.to_owned() } else { ":x".to_owned() }
    }).collect();
    let mut out = format!("{} /{}", method.to_ascii_uppercase(), segs.join("/"));
    out.truncate(64);
    out
}

/// What the screen shows (the last 24 hours, including a socket that is open right now).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BgSummary {
    pub wakes: u32,
    pub connected_secs: u64,
    pub reconnects: u32,
    pub dials: u32,
    pub grace_closes: u32,
    pub requests: u32,
    /// The busiest route shapes of the 24 hours, most first (at most 6).
    pub top: Vec<(String, u32)>,
}

#[derive(Debug, Default)]
pub struct BgActivity {
    buckets: Vec<Bucket>,
    /// Since when a socket has been open while the app is in the background (this process only).
    open_since: Option<i64>,
}

impl BgActivity {
    pub fn from_json(s: &str) -> Self {
        let buckets: Vec<Bucket> = serde_json::from_str(s).unwrap_or_default();
        Self { buckets, open_since: None }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.buckets).unwrap_or_else(|_| "[]".into())
    }

    fn bucket(&mut self, now: i64) -> &mut Bucket {
        let hour = now.div_euclid(HOUR_MS);
        self.buckets.retain(|b| b.hour > hour - KEEP_HOURS);
        if let Some(i) = self.buckets.iter().position(|b| b.hour == hour) { return &mut self.buckets[i]; }
        self.buckets.push(Bucket { hour, ..Bucket::default() });
        self.buckets.last_mut().unwrap()
    }

    pub fn note_wake(&mut self, now: i64) { self.bucket(now).wakes += 1; }
    pub fn note_reconnect(&mut self, now: i64) { self.bucket(now).reconnects += 1; }
    pub fn note_dial(&mut self, now: i64) { self.bucket(now).dials += 1; }
    pub fn note_grace_close(&mut self, now: i64) { self.bucket(now).grace_closes += 1; }
    /// One API request made while the app was not on screen.
    pub fn note_request(&mut self, now: i64, method: &str, path: &str) {
        let shape = route_shape(method, path);
        let b = self.bucket(now);
        let key = if b.req.contains_key(&shape) || b.req.len() < MAX_SHAPES { shape } else { OTHER.to_owned() };
        *b.req.entry(key).or_insert(0) += 1;
    }

    /// A socket is (not) open while the app is in the background, from `now` on. The time in between is booked to the hours it fell in.
    /// Returns whether anything was written (a change worth persisting).
    pub fn set_bg_open(&mut self, now: i64, open: bool) -> bool {
        match (self.open_since, open) {
            (None, true) => { self.open_since = Some(now); false }
            (Some(since), false) => { self.open_since = None; self.book(since, now); true }
            (Some(since), true) => { self.book(since, now); self.open_since = Some(now); true }
            (None, false) => false,
        }
    }

    /// Book `[from, to)` to the hourly buckets it overlaps.
    fn book(&mut self, from: i64, to: i64) {
        let mut at = from;
        while at < to {
            let hour_end = (at.div_euclid(HOUR_MS) + 1) * HOUR_MS;
            let upto = to.min(hour_end);
            self.bucket(at).connected_ms += (upto - at) as u64;
            at = upto;
        }
    }

    pub fn summary(&self, now: i64) -> BgSummary {
        let hour = now.div_euclid(HOUR_MS);
        let mut s = BgSummary::default();
        let mut ms = 0u64;
        let mut routes: BTreeMap<&str, u32> = BTreeMap::new();
        for b in self.buckets.iter().filter(|b| b.hour > hour - KEEP_HOURS) {
            s.wakes += b.wakes; s.reconnects += b.reconnects; s.dials += b.dials; s.grace_closes += b.grace_closes; ms += b.connected_ms;
            for (k, n) in &b.req { *routes.entry(k.as_str()).or_insert(0) += n; s.requests += n; }
        }
        let mut top: Vec<(String, u32)> = routes.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        top.truncate(6);
        s.top = top;
        if let Some(since) = self.open_since {
            // Not booked yet; cap at what still falls inside the 24-hour window.
            ms += (now - since.max(now - KEEP_HOURS * HOUR_MS)).max(0) as u64;
        }
        s.connected_secs = ms / 1000;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000_000;

    #[test]
    fn counts_add_up_and_stay_content_free() {
        let mut a = BgActivity::default();
        a.note_wake(T0); a.note_wake(T0 + 1000); a.note_reconnect(T0); a.note_dial(T0); a.note_dial(T0); a.note_grace_close(T0);
        assert_eq!(a.summary(T0 + 2000), BgSummary { wakes: 2, connected_secs: 0, reconnects: 1, dials: 2, grace_closes: 1, requests: 0, top: vec![] });
    }

    #[test]
    fn connected_time_is_booked_when_the_socket_closes_and_counts_while_open() {
        let mut a = BgActivity::default();
        assert!(!a.set_bg_open(T0, true), "opening writes nothing yet");
        assert_eq!(a.summary(T0 + 90_000).connected_secs, 90, "a socket open right now is included");
        assert!(a.set_bg_open(T0 + 60_000, false));
        assert_eq!(a.summary(T0 + 3_600_000).connected_secs, 60);
        assert!(!a.set_bg_open(T0 + 61_000, false), "closing a closed socket is a no-op");
    }

    #[test]
    fn an_interval_spanning_hours_is_split_between_them() {
        let mut a = BgActivity::default();
        let start = (T0 / HOUR_MS) * HOUR_MS + HOUR_MS - 10_000; // 10 s before the hour turns
        a.set_bg_open(start, true);
        a.set_bg_open(start + 30_000, false);
        let hours: Vec<(i64, u64)> = a.buckets.iter().map(|b| (b.hour, b.connected_ms)).collect();
        assert_eq!(hours.len(), 2);
        assert_eq!(hours[0].1 + hours[1].1, 30_000);
        assert!(hours.iter().any(|h| h.1 == 10_000));
    }

    #[test]
    fn only_the_last_24_hours_count_and_old_buckets_are_dropped() {
        let mut a = BgActivity::default();
        a.note_wake(T0);
        a.note_wake(T0 + 23 * HOUR_MS);
        assert_eq!(a.summary(T0 + 23 * HOUR_MS).wakes, 2);
        assert_eq!(a.summary(T0 + 25 * HOUR_MS).wakes, 1, "the first fell out of the window");
        a.note_wake(T0 + 30 * HOUR_MS);
        assert!(a.buckets.iter().all(|b| b.hour > (T0 + 30 * HOUR_MS) / HOUR_MS - KEEP_HOURS), "stale buckets are pruned on write");
    }

    #[test]
    fn it_survives_a_restart_through_json_but_an_open_socket_does_not() {
        let mut a = BgActivity::default();
        a.note_wake(T0); a.set_bg_open(T0, true); a.set_bg_open(T0 + 5_000, false); a.set_bg_open(T0 + 6_000, true);
        let b = BgActivity::from_json(&a.to_json());
        assert_eq!(b.summary(T0 + 60_000), BgSummary { wakes: 1, connected_secs: 5, ..BgSummary::default() });
        assert_eq!(BgActivity::from_json("garbage").summary(T0), BgSummary::default(), "unreadable data starts empty");
    }

    #[test]
    fn nothing_in_the_persisted_form_but_numbers() {
        let mut a = BgActivity::default();
        a.note_wake(T0); a.note_dial(T0); a.set_bg_open(T0, true); a.set_bg_open(T0 + 1000, false);
        let v: serde_json::Value = serde_json::from_str(&a.to_json()).unwrap();
        let allowed = ["hour", "wakes", "connected_ms", "reconnects", "dials", "grace_closes", "req"];
        for b in v.as_array().unwrap() {
            for (k, x) in b.as_object().unwrap() { assert!(allowed.contains(&k.as_str()) && (x.is_number() || k == "req"), "{k}: {x}"); }
        }
    }

    #[test]
    fn route_shapes_carry_no_id_no_query_and_no_name() {
        assert_eq!(route_shape("get", "/servers/80ed78f0-732b-4053-ac7c-dcf6b6fa9546/unread?x=1"), "GET /servers/:id/unread");
        assert_eq!(route_shape("POST", "/channels/409ac21f-cb69-4836-bd88-04b8d2d7f04f/read"), "POST /channels/:id/read");
        assert_eq!(route_shape("GET", "/users/12345/profile"), "GET /users/:id/profile");
        assert_eq!(route_shape("GET", "/friends/Some.Name@example.com"), "GET /friends/:x", "anything unrecognised is :x, never kept");
        assert_eq!(route_shape("GET", "/conversations/read-states"), "GET /conversations/read-states");
        assert!(route_shape("GET", &format!("/{}", "a".repeat(200))).len() <= 64);
    }

    #[test]
    fn requests_are_counted_by_shape_bounded_and_ranked() {
        let mut a = BgActivity::default();
        for _ in 0..5 { a.note_request(T0, "GET", "/servers/80ed78f0-732b-4053-ac7c-dcf6b6fa9546/unread"); }
        for _ in 0..2 { a.note_request(T0, "GET", "/conversations"); }
        a.note_request(T0 + 1000, "POST", "/devices/ping");
        let s = a.summary(T0 + 2000);
        assert_eq!(s.requests, 8);
        assert_eq!(s.top[0], ("GET /servers/:id/unread".to_owned(), 5));
        assert_eq!(s.top[1], ("GET /conversations".to_owned(), 2));
        // more than MAX_SHAPES distinct shapes in an hour fold into (other)
        let mut b = BgActivity::default();
        for i in 0..(MAX_SHAPES + 10) { let w: String = [(b'a' + (i / 26) as u8) as char, (b'a' + (i % 26) as u8) as char].iter().collect(); b.note_request(T0, "GET", &format!("/{w}")); }
        let hour = b.buckets.iter().find(|x| x.hour == T0 / HOUR_MS).unwrap();
        assert!(hour.req.len() <= MAX_SHAPES + 1, "{}", hour.req.len());
        assert_eq!(b.summary(T0).requests as usize, MAX_SHAPES + 10);
    }
}
