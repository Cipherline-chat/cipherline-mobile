//! Who gets your custom sound, and when (desktop `sendPlanner.ts`). Pure, clock-injected.
//!
//! Each peer is sent a given sound id ONCE while they are in the call with you. A peer who leaves is
//! forgotten but is not re-sent within 30 s of the last send, so someone bouncing in and out cannot make you
//! upload over and over. A burst never starts within 1 s of the previous one (re-ask at `retry_in_ms`), and
//! there is a hard cap of 40 bursts per call. Changing your sound mid-call makes every present peer due again.
use std::collections::HashMap;

pub const MIN_GAP_MS: i64 = 1_000;
pub const RESEND_FLOOR_MS: i64 = 30_000;
pub const MAX_BURSTS: u32 = 40;

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Nothing,
    RetryIn(i64),
    SendTo(Vec<String>),
}

struct Sent {
    id: String,
    at: i64,
    gone: bool,
}

pub struct SendPlanner {
    sent: HashMap<String, Sent>,
    last_burst_at: i64,
    bursts: u32,
}

impl Default for SendPlanner {
    fn default() -> Self {
        Self { sent: HashMap::new(), last_burst_at: i64::MIN / 2, bursts: 0 }
    }
}

impl SendPlanner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plan(&mut self, peers: &[String], id: Option<&str>, now: i64) -> Plan {
        let Some(id) = id else { return Plan::Nothing };
        if self.bursts >= MAX_BURSTS {
            return Plan::Nothing;
        }
        let mut due = Vec::new();
        for p in peers {
            match self.sent.get_mut(p) {
                None => due.push(p.clone()),
                Some(s) if s.id != id || (s.gone && now - s.at >= RESEND_FLOOR_MS) => due.push(p.clone()),
                Some(s) if s.gone => s.gone = false, // back within the floor: they still have it
                Some(_) => {}
            }
        }
        if due.is_empty() {
            return Plan::Nothing;
        }
        let wait = self.last_burst_at + MIN_GAP_MS - now;
        if wait > 0 {
            return Plan::RetryIn(wait);
        }
        Plan::SendTo(due)
    }

    pub fn mark_sent(&mut self, peers: &[String], id: &str, now: i64) {
        for p in peers {
            self.sent.insert(p.clone(), Sent { id: id.to_owned(), at: now, gone: false });
        }
        self.last_burst_at = now;
        self.bursts += 1;
    }

    pub fn left(&mut self, peer: &str) {
        if let Some(s) = self.sent.get_mut(peer) {
            s.gone = true;
        }
    }

    pub fn burst_count(&self) -> u32 {
        self.bursts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn sends_once_per_peer_and_id_then_again_for_a_new_id() {
        let mut p = SendPlanner::new();
        assert_eq!(p.plan(&v(&["a", "b"]), Some("x"), 0), Plan::SendTo(v(&["a", "b"])));
        p.mark_sent(&v(&["a", "b"]), "x", 0);
        assert_eq!(p.plan(&v(&["a", "b"]), Some("x"), 5_000), Plan::Nothing);
        assert_eq!(p.plan(&v(&["a", "b", "c"]), Some("x"), 5_000), Plan::SendTo(v(&["c"])));
        assert_eq!(p.plan(&v(&["a"]), Some("y"), 5_000), Plan::SendTo(v(&["a"])), "a changed sound is due again");
        assert_eq!(p.plan(&v(&["a"]), None, 5_000), Plan::Nothing);
    }

    #[test]
    fn bursts_are_spaced_and_a_bouncing_peer_is_not_resent_within_the_floor() {
        let mut p = SendPlanner::new();
        p.mark_sent(&v(&["a"]), "x", 1_000);
        assert_eq!(p.plan(&v(&["b"]), Some("x"), 1_400), Plan::RetryIn(600));
        p.left("a");
        assert_eq!(p.plan(&v(&["a"]), Some("x"), 10_000), Plan::Nothing, "back inside 30 s: they still have it");
        p.left("a");
        assert_eq!(p.plan(&v(&["a"]), Some("x"), 40_000), Plan::SendTo(v(&["a"])), "gone for 30 s+: send again");
    }

    #[test]
    fn caps_the_bursts_per_call() {
        let mut p = SendPlanner::new();
        for i in 0..MAX_BURSTS as i64 {
            p.mark_sent(&v(&["a"]), &format!("id{i}"), i * 2_000);
        }
        assert_eq!(p.plan(&v(&["z"]), Some("new"), 1_000_000), Plan::Nothing);
        assert_eq!(p.burst_count(), MAX_BURSTS);
    }
}
