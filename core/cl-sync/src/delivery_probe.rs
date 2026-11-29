//! Delivery probe (diagnostics, dev harness): one JSON line per text channel with what the phone holds LOCALLY — the cached
//! badge counts and the newest stored rows — so "did the message reach this phone before the channel was opened?" is a
//! measurement, not a guess. Read-only. Carries ids (short) and counts; the text prefix is only the first 16 characters of
//! the newest rows and is read by the host's dev-stack hook only (the Android hook lives in `src/devstack`).
use cl_store::repo;
use serde_json::json;

use crate::engine::Engine;

impl Engine {
    pub fn delivery_probe(&self) -> String {
        let mut out = Vec::new();
        for sv in self.servers().unwrap_or_default() {
            let Some(layout) = self.server_layout(&sv.server_id) else { out.push(json!({ "s": short(&sv.server_id), "layout": false }).to_string()); continue };
            for c in layout.channels.iter().filter(|c| c.kind == "text") {
                let rows = self.with_read(|s| repo::messages_before(s.conn(), &c.channel_id, None, 3)).unwrap_or_default();
                let newest: Vec<_> = rows.iter().rev().map(|m| json!({
                    "t": m.body_text.as_deref().unwrap_or("").chars().take(16).collect::<String>(),
                    "ph": m.placeholder, "at": m.order_at,
                })).collect();
                out.push(json!({ "s": short(&sv.server_id), "c": short(&c.channel_id), "n": c.name, "u": c.unread, "m": c.mentions, "rows": newest }).to_string());
            }
        }
        out.join("\n")
    }
}

fn short(id: &str) -> String { id.chars().take(8).collect() }
