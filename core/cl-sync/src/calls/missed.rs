//! Missed calls (docs/handoff/call-ring-routing.md).
//!
//! The server records a missed call for every member an unanswered ring rang, and wakes their phones through the ordinary message
//! wake (so when a computer of theirs is in use the wake is held back and released once it goes idle: calls follow the message
//! rule). A phone then asks `GET /calls/missed` (own records only: session id, conversation id, time), builds the text HERE from
//! what it already holds (the server never sends a name), posts one notification per call and acks.
//!
//! Dedupe: every call is returned once ([`SHOWN_KEY`] remembers the last ones if an ack is lost). Android also shows a "Missed call" the
//! moment its own ring ends; both use the same notification id (conversation tag + call id), so a call is never listed twice. A muted chat (`notif.chat.<id>` = none / mentions) shows nothing and is acked.
//! Old servers answer 404 to both routes: no records, nothing shown.

use cl_net::reqwest::Method;
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::Engine;

const SHOWN_KEY: &str = "missed_calls.shown";
const SHOWN_MAX: usize = 60;
/// A record older than this is not announced (the server's own TTL is 24 h).
const MAX_AGE_MS: i64 = 24 * 3_600_000;

/// A missed call to announce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissedCall {
    pub call_id: String,
    pub conversation_id: String,
    pub at_ms: i64,
    /// The caller (DM) or the group's title (group), when known; the platform says "Someone" otherwise.
    pub caller_name: Option<String>,
    pub is_group: bool,
}

/// `[{session_id, conversation_id, at}]` -> `(call, conversation, at_ms)`; anything malformed is skipped.
pub(crate) fn parse_records(v: &Value) -> Vec<(String, String, i64)> {
    v.as_array().map(|a| a.iter().filter_map(|r| Some((
        r.get("session_id")?.as_str()?.to_owned(),
        r.get("conversation_id")?.as_str()?.to_owned(),
        r.get("at")?.as_f64()? as i64,
    ))).collect()).unwrap_or_default()
}

pub(crate) fn shown_contains(raw: &str, id: &str) -> bool { raw.split(',').any(|s| s == id) }

/// Add `id` to the remembered list (newest last, bounded).
pub(crate) fn shown_push(raw: &str, id: &str) -> String {
    let mut ids: Vec<&str> = raw.split(',').filter(|s| !s.is_empty() && *s != id).collect();
    ids.push(id);
    let skip = ids.len().saturating_sub(SHOWN_MAX);
    ids[skip..].join(",")
}

impl Engine {
    /// The missed calls this phone has not announced yet (each is returned once), then acked on the server. Never fails: no network, no
    /// records or an old server is an empty list (the call row is in the chat regardless).
    pub async fn take_missed_calls(&self) -> Vec<MissedCall> {
        // DEV ONLY (`dev-missed-feed` feature, never in a shipped core): a hook may hand the phone the very JSON the route would answer.
        #[cfg(feature = "dev-missed-feed")]
        let fed = self.setting("dev.missed_calls_json").inspect(|_| { let _ = self.set_setting("dev.missed_calls_json", None); });
        #[cfg(not(feature = "dev-missed-feed"))]
        let fed: Option<String> = None;
        let v = match fed.and_then(|j| serde_json::from_str::<Value>(&j).ok()) {
            Some(v) => v,
            None => match self.api.request::<Value>(Method::GET, "/calls/missed", None::<&()>, true).await { Ok(v) => v, Err(_) => return vec![] },
        };
        let records = parse_records(&v);
        if records.is_empty() {
            return vec![];
        }
        let now = cl_net::api::now_ms();
        let convs = self.with_store(|s| repo::conversations(s.conn())).unwrap_or_default();
        let mut shown = self.setting(SHOWN_KEY).unwrap_or_default();
        let mut out = Vec::new();
        let mut ack = Vec::new();
        for (call_id, conversation_id, at_ms) in records {
            ack.push(call_id.clone());
            if shown_contains(&shown, &call_id) || now - at_ms > MAX_AGE_MS {
                continue;
            }
            // Chat mute (DM / group): a missed call is not a ping, so only "All" announces it.
            if !crate::push::alerts_for(self.chat_notif_mode(&conversation_id), false) {
                continue;
            }
            let conv = convs.iter().find(|c| c.id == conversation_id);
            let is_group = conv.is_some_and(|c| c.kind == "group");
            let caller_name = if is_group { conv.and_then(|c| c.title.clone()) } else { conv.and_then(|c| c.other_user_id.as_deref()).and_then(|u| self.user_name(u)) };
            shown = shown_push(&shown, &call_id);
            out.push(MissedCall { call_id, conversation_id, at_ms, caller_name, is_group });
        }
        let _ = self.set_setting(SHOWN_KEY, Some(&shown));
        let _ = self.api.request::<Value>(Method::POST, "/calls/missed/ack", Some(&json!({ "session_ids": ack })), true).await;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records_and_skips_malformed_ones() {
        let v = json!([{ "session_id": "s1", "conversation_id": "c1", "at": 1700000000000i64 }, { "session_id": "s2" }, "x"]);
        assert_eq!(parse_records(&v), vec![("s1".into(), "c1".into(), 1_700_000_000_000)]);
        assert!(parse_records(&json!({ "error": 1 })).is_empty());
    }

    #[test]
    fn shown_list_dedupes_and_stays_bounded() {
        let mut raw = String::new();
        for i in 0..(SHOWN_MAX + 10) { raw = shown_push(&raw, &format!("c{i}")); }
        assert_eq!(raw.split(',').count(), SHOWN_MAX);
        assert!(!shown_contains(&raw, "c0") && shown_contains(&raw, &format!("c{}", SHOWN_MAX + 9)));
        let again = shown_push(&raw, "c20");
        assert_eq!(again.split(',').filter(|s| *s == "c20").count(), 1);
        assert!(again.ends_with(",c20"));
    }
}
