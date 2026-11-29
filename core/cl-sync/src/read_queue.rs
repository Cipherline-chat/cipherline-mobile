//! late-notif: reads made while the socket was down are not lost.
//!
//! `mark_read` tells the server over the socket (`message:read`), which drops the event when the socket is down (a notification's "Mark as
//! read" from the background, the first seconds after launch). The server's durable cursor then never moves, so the user's OTHER devices keep
//! the chat unread and may ring for it. So a read made while the socket is not open is queued durably (`read_pending:<conversation>` =
//! `<newest message id>|<its order_at>`) and reported over REST (`POST /conversations/:id/read`, which acks with the stored cursor):
//! at once, when the socket opens, and at the start of every wake pass. An older server answers 404: remembered for a day, the queue is
//! dropped and behaviour is what it always was (best effort).
use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use cl_store::repo;

use crate::engine::Engine;

const PENDING: &str = "read_pending:";
const NO_ROUTE_KEY: &str = "read_route_no";
const NO_ROUTE_RECHECK_MS: i64 = 24 * 60 * 60 * 1000;

impl Engine {
    /// Queue a read the socket may not carry. Keeps the NEWEST position per conversation.
    pub(crate) fn queue_read(&self, conversation_id: &str, newest_id: &str, order_at: &str) {
        if self.route_known_missing() { return; }
        let key = format!("{PENDING}{conversation_id}");
        let newer = match self.with_read(|s| repo::meta_get(s.conn(), &key)).ok().flatten().and_then(|v| v.split_once('|').map(|(_, at)| at.to_owned())) {
            Some(old) => order_at > old.as_str(),
            None => true,
        };
        if newer { let _ = self.with_store(|s| repo::meta_set(s.conn(), &key, &format!("{newest_id}|{order_at}"))); }
    }

    /// Reads waiting to be reported: (conversation id, newest message id, order_at).
    pub(crate) fn pending_reads(&self) -> Vec<(String, String, String)> {
        self.with_read(|s| repo::meta_with_prefix(s.conn(), PENDING)).unwrap_or_default().into_iter()
            .filter_map(|(k, v)| { let (id, at) = v.split_once('|')?; Some((k[PENDING.len()..].to_owned(), id.to_owned(), at.to_owned())) })
            .collect()
    }

    fn route_known_missing(&self) -> bool {
        self.with_read(|s| repo::meta_get(s.conn(), NO_ROUTE_KEY)).ok().flatten().and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|t| cl_net::api::now_ms() - t < NO_ROUTE_RECHECK_MS)
    }

    /// Report every queued read. An ack (the stored cursor, or null = not a member) drops the entry; a refusal that retrying cannot fix
    /// (400/403/422) drops it too; a missing route (404/405) drops the whole queue and is remembered; anything else keeps it for next time.
    /// Returns how many were reported. Single flight: a second caller while one runs returns 0 (the running pass covers its entries).
    pub async fn flush_pending_reads(&self) -> usize {
        if self.read_flush_running.swap(true, Ordering::AcqRel) { return 0; }
        let mut done = 0;
        if !self.route_known_missing() {
            for (conv, msg_id, at) in self.pending_reads() {
                let body = json!({ "last_read_at": at, "last_read_message_id": msg_id });
                let key = format!("{PENDING}{conv}");
                match self.api.request::<Value>(cl_net::reqwest::Method::POST, &format!("/conversations/{conv}/read"), Some(&body), true).await {
                    Ok(_) => {
                        // Only forget what was reported: a newer read queued meanwhile stays.
                        let still = self.with_read(|s| repo::meta_get(s.conn(), &key)).ok().flatten();
                        if still.as_deref() == Some(format!("{msg_id}|{at}").as_str()) { let _ = self.with_store(|s| repo::meta_delete(s.conn(), &key)); }
                        done += 1;
                    }
                    Err(e) => match e.status() {
                        Some(404 | 405) => {
                            let _ = self.with_store(|s| repo::meta_set(s.conn(), NO_ROUTE_KEY, &cl_net::api::now_ms().to_string()));
                            for (c, _, _) in self.pending_reads() { let _ = self.with_store(|s| repo::meta_delete(s.conn(), &format!("{PENDING}{c}"))); }
                            break;
                        }
                        Some(400 | 403 | 422) => { let _ = self.with_store(|s| repo::meta_delete(s.conn(), &key)); }
                        _ => break, // offline / throttled / server error: keep the queue, try at the next connect or wake
                    },
                }
            }
        }
        self.read_flush_running.store(false, Ordering::Release);
        done
    }

    pub(crate) fn spawn_flush_reads(&self) {
        // No runtime (a plain unit test, or a caller outside the FFI's `enter()`): the queue stays and the next connect / wake flushes it.
        let Ok(h) = tokio::runtime::Handle::try_current() else { return };
        let e = self.arc();
        h.spawn(async move { e.flush_pending_reads().await; });
    }
}
