//! "Who is typing" — desktop's `typingStore.ts`, `typingLabel.ts` and `useRealtime`'s send
//! throttle. Structural only: the server relays `typing:start` / `typing:stop` with a conversation
//! id and a user id to the other members; nothing anyone writes is involved.
//!
//! - Send: one `typing:start` per conversation per second at most; `typing:stop` always goes
//!   (the composer sends it after 3 s idle, on send, and on leaving) and re-arms the next start.
//! - Receive: an entry expires 5 s after its last start, so a lost stop never sticks.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};

pub const TYPING_EXPIRY: Duration = Duration::from_millis(5000);
pub const TYPING_START_MIN_GAP: Duration = Duration::from_millis(1000);
pub const EVERYONE_TYPING_AT: usize = 8;
pub const SEVERAL_TYPING_AT: usize = 4;

#[derive(Default)]
pub struct TypingState {
    /// conversation → user → last start.
    incoming: HashMap<String, HashMap<String, Instant>>,
    /// conversation → when this device last sent a start.
    last_start: HashMap<String, Instant>,
}

/// Desktop `typingLabel`: names in order; `others` = the other members' count when known.
pub fn typing_label(names: &[String], others: Option<usize>) -> Option<String> {
    let n = names.len();
    if n == 0 {
        return None;
    }
    let everyone = n >= EVERYONE_TYPING_AT || (n >= SEVERAL_TYPING_AT && others.is_some_and(|o| o > 0 && n >= o));
    Some(if everyone {
        "Everyone is typing. Brace yourself.".into()
    } else if n >= SEVERAL_TYPING_AT {
        "Several people are typing…".into()
    } else if n == 3 {
        format!("{}, {}, and {} are typing…", names[0], names[1], names[2])
    } else if n == 2 {
        format!("{} and {} are typing…", names[0], names[1])
    } else {
        format!("{} is typing…", names[0])
    })
}

impl Engine {
    /// The composer's text changed (`active`) or it went idle / sent / closed (`!active`).
    pub fn set_typing(&self, conversation_id: &str, active: bool) {
        // Privacy → "Show typing indicators" off: others never see you composing.
        if active && self.setting("privacy.typing_indicators").as_deref() == Some("false") {
            return;
        }
        {
            let mut t = self.typing.lock().unwrap();
            if active {
                let now = Instant::now();
                if t.last_start.get(conversation_id).is_some_and(|l| now.duration_since(*l) < TYPING_START_MIN_GAP) {
                    return;
                }
                t.last_start.insert(conversation_id.into(), now);
            } else if t.last_start.remove(conversation_id).is_none() {
                // Never started (or already stopped): nothing to tell anyone.
                return;
            }
        }
        let event = if active { "typing:start" } else { "typing:stop" };
        let sent = self.gateway.lock().unwrap().as_ref().map(|g| g.send(event, json!({ "conversation_id": conversation_id }))).is_some();
        if !sent && active {
            // Not actually sent: don't let the throttle swallow the next one.
            self.typing.lock().unwrap().last_start.remove(conversation_id);
        }
    }

    pub(crate) fn on_typing_event(&self, name: &str, data: &Value) {
        let (Some(conv), Some(user)) = (data.get("conversation_id").and_then(Value::as_str), data.get("user_id").and_then(Value::as_str)) else { return };
        if self.user_id().as_deref() == Some(user) {
            return; // our own other device
        }
        {
            let mut t = self.typing.lock().unwrap();
            let users = t.incoming.entry(conv.into()).or_default();
            if name == "typing:start" {
                users.insert(user.into(), Instant::now());
            } else if users.remove(user).is_none() {
                return;
            }
        }
        self.emit(EngineEvent::Typing(conv.into()));
        if name == "typing:start" {
            // Re-check once the entry could have expired, so the line clears on its own.
            let e = self.arc();
            let conv = conv.to_owned();
            tokio::spawn(async move {
                tokio::time::sleep(TYPING_EXPIRY + Duration::from_millis(100)).await;
                e.emit(EngineEvent::Typing(conv));
            });
        }
    }

    /// A message from `user` arrived: they are no longer typing it.
    pub(crate) fn clear_typing(&self, conversation_id: &str, user: &str) {
        let removed = self.typing.lock().unwrap().incoming.get_mut(conversation_id).is_some_and(|u| u.remove(user).is_some());
        if removed {
            self.emit(EngineEvent::Typing(conversation_id.into()));
        }
    }

    /// The line above the composer, or None.
    pub fn typing_label(&self, conversation_id: &str) -> Option<String> {
        let now = Instant::now();
        let mut users: Vec<(String, Instant)> = {
            let mut t = self.typing.lock().unwrap();
            let entry = t.incoming.get_mut(conversation_id)?;
            entry.retain(|_, at| now.duration_since(*at) < TYPING_EXPIRY);
            entry.iter().map(|(u, at)| (u.clone(), *at)).collect()
        };
        // Desktop lists them in the order they started.
        users.sort_by_key(|(_, at)| *at);
        let names: Vec<String> = users.iter().map(|(u, _)| self.user_name(u).unwrap_or_else(|| "Someone".into())).collect();
        // A server channel: the room is the server's members (desktop passes the member count).
        let channel_others = self.server_of_channel(conversation_id).and_then(|sid| self.server_member_count(&sid)).map(|n| (n as usize).saturating_sub(1));
        let others = channel_others.or_else(|| self.rosters.lock().unwrap().get(conversation_id).map(|(_, r)| {
            let me = self.user_id();
            let mut ids: Vec<&str> = r.iter().map(|d| d.user_id.as_str()).filter(|u| Some(*u) != me.as_deref()).collect();
            ids.sort_unstable();
            ids.dedup();
            ids.len()
        }));
        typing_label(&names, others)
    }
}

#[cfg(test)]
mod tests {
    use super::typing_label;

    fn n(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn labels_match_desktop() {
        assert_eq!(typing_label(&[], None), None);
        assert_eq!(typing_label(&n(&["Ada"]), None).unwrap(), "Ada is typing…");
        assert_eq!(typing_label(&n(&["Ada", "Bo"]), None).unwrap(), "Ada and Bo are typing…");
        assert_eq!(typing_label(&n(&["Ada", "Bo", "Cy"]), None).unwrap(), "Ada, Bo, and Cy are typing…");
        assert_eq!(typing_label(&n(&["a", "b", "c", "d"]), None).unwrap(), "Several people are typing…");
        assert_eq!(typing_label(&n(&["a", "b", "c", "d"]), Some(4)).unwrap(), "Everyone is typing. Brace yourself.");
        assert_eq!(typing_label(&n(&["a", "b", "c", "d"]), Some(9)).unwrap(), "Several people are typing…");
        assert_eq!(typing_label(&n(&["a", "b", "c", "d", "e", "f", "g", "h"]), None).unwrap(), "Everyone is typing. Brace yourself.");
        // Three is listed by name even in a room of three.
        assert_eq!(typing_label(&n(&["a", "b", "c"]), Some(3)).unwrap(), "a, b, and c are typing…");
    }
}
