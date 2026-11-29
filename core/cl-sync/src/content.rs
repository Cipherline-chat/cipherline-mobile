//! What a decrypted `ClientContent` does to local state. Mirrors the mobile app's
//! `features/messages/content.ts`: the timeline types become rows; an UNKNOWN type also
//! becomes a row (it round-trips, and the UI shows "needs a newer version" rather than
//! nothing); edit/delete/reaction mutate existing rows; the other known control types are
//! consumed by features this engine does not run yet.
use serde_json::Value;

pub const TIMELINE_TYPES: &[&str] = &["text", "attachment", "server_invite", "safety_number", "klipy_gif", "call_event", "system", "pro_gift"];
pub const KNOWN_TYPES: &[&str] = &[
    "text", "attachment", "server_invite", "safety_number", "klipy_gif", "call_event", "system", "pro_gift", "edit", "delete",
    "reaction", "pin", "call_key", "call_key_request", "channel_key", "channel_message", "group_update", "profile_update",
    // Proximity transfer between this account's own devices (near/own.rs): control, never a row.
    "near_offer", "near_answer", "near_msg",
];
pub const MAX_CLIENT_MSG_ID_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A new timeline row.
    Row { kind: String, client_msg_id: Option<String>, body_text: Option<String> },
    Edit { target_id: String, text: String },
    Delete { target_id: String },
    Reaction { target_id: String, emoji: String, add: bool },
    /// A personal pin from one of the sender's OWN devices (the pipeline checks the sender).
    Pin { conversation_id: String, target_id: String, add: bool, at: i64 },
    /// A known control message this engine does not handle yet (pins, call keys, …).
    Unhandled { kind: String },
    /// Not a valid content object at all.
    Invalid(String),
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty())
}

pub fn classify(content: &Value) -> Effect {
    let Some(kind) = s(content, "type") else { return Effect::Invalid("no type".into()) };
    // `ph:` (placeholders) and `legacy-sys:` (local system lines) are this device's own row-id namespaces: a sender-chosen id
    // inside them could replace evidence (L2), so such an id is treated as absent and the envelope id is used instead.
    let client_msg_id = s(content, "client_msg_id").filter(|id| id.chars().count() <= MAX_CLIENT_MSG_ID_LEN && !id.starts_with("ph:") && !id.starts_with("legacy-sys:")).map(str::to_owned);
    match kind {
        "edit" => match (s(content, "target_id"), content.get("text").and_then(Value::as_str)) {
            (Some(t), Some(text)) => Effect::Edit { target_id: t.into(), text: text.into() },
            _ => Effect::Invalid("edit without target_id/text".into()),
        },
        "delete" => match s(content, "target_id") {
            Some(t) => Effect::Delete { target_id: t.into() },
            None => Effect::Invalid("delete without target_id".into()),
        },
        "reaction" => match (s(content, "target_id"), s(content, "emoji"), s(content, "action")) {
            (Some(_), Some(e), Some("add" | "remove")) if !crate::reaction_key::is_valid_reaction_key(e) => Effect::Invalid("reaction key is not a single emoji".into()),
            (Some(t), Some(e), Some(a @ ("add" | "remove"))) => Effect::Reaction { target_id: t.into(), emoji: e.into(), add: a == "add" },
            _ => Effect::Invalid("malformed reaction".into()),
        },
        "pin" => match (s(content, "conversation_id"), s(content, "target_id"), s(content, "action"), content.get("at").and_then(Value::as_f64)) {
            (Some(c), Some(t), Some(a @ ("add" | "remove")), Some(at)) if at.is_finite() => {
                Effect::Pin { conversation_id: c.into(), target_id: t.into(), add: a == "add", at: at as i64 }
            }
            _ => Effect::Invalid("malformed pin".into()),
        },
        "text" => match content.get("text").and_then(Value::as_str) {
            Some(t) => Effect::Row { kind: kind.into(), client_msg_id, body_text: Some(t.into()) },
            None => Effect::Invalid("text without text".into()),
        },
        // The call bar. A key handed to a joiner / minted / rotated is control, not a row;
        // a malformed one is not valid content at all (desktop `contentValidation.call_key`).
        "call_key" => {
            if let Some(why) = crate::calls::call_key_problem(content) {
                return Effect::Invalid(why.into());
            }
            if crate::calls::is_call_key_control(content) || content.get("epoch").and_then(Value::as_f64).is_some_and(|e| e > 1.0) {
                return Effect::Unhandled { kind: kind.into() };
            }
            Effect::Row { kind: kind.into(), client_msg_id, body_text: None }
        }
        "call_key_request" => match crate::calls::call_key_request_problem(content) {
            Some(why) => Effect::Invalid(why.into()),
            None => Effect::Unhandled { kind: kind.into() },
        },
        // App chrome (join / leave / ban lines, security notices) is only ever written by this device or by the SERVER's own
        // system rows (`system_rows.rs`, which do not pass through here). A peer-authored one would render as an authorless
        // pill indistinguishable from the real thing, so it is not valid peer content.
        // A gift card is the gift id and nothing else (desktop `proGiftProblem`); the state is read from the server by id.
        "pro_gift" => match crate::gift::gift_content_problem(content) {
            Some(why) => Effect::Invalid(why.into()),
            None => Effect::Row { kind: kind.into(), client_msg_id, body_text: None },
        },
        "system" => Effect::Invalid("system rows are not peer content".into()),
        k if TIMELINE_TYPES.contains(&k) || !KNOWN_TYPES.contains(&k) => {
            Effect::Row { kind: k.into(), client_msg_id, body_text: s(content, "text").or(s(content, "caption")).map(str::to_owned) }
        }
        k => Effect::Unhandled { kind: k.into() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_like_mobile() {
        assert!(matches!(classify(&json!({"type":"text","text":"hi","client_msg_id":"c"})), Effect::Row { ref kind, .. } if kind == "text"));
        assert!(matches!(classify(&json!({"type":"some_future_type"})), Effect::Row { ref kind, .. } if kind == "some_future_type"));
        assert!(matches!(classify(&json!({"type":"pin","target_id":"x"})), Effect::Invalid(_)));
        assert_eq!(
            classify(&json!({"type":"pin","conversation_id":"c","target_id":"x","action":"add","at":1700000000000u64})),
            Effect::Pin { conversation_id: "c".into(), target_id: "x".into(), add: true, at: 1_700_000_000_000 }
        );
        assert_eq!(classify(&json!({"type":"reaction","target_id":"t","emoji":"👍","action":"add"})), Effect::Reaction { target_id: "t".into(), emoji: "👍".into(), add: true });
        assert!(matches!(classify(&json!({"type":"reaction","target_id":"t","emoji":"x","action":"toggle"})), Effect::Invalid(_)));
        assert!(matches!(classify(&json!([1])), Effect::Invalid(_)));
        // M1: a peer cannot author an app-chrome line.
        assert!(matches!(classify(&json!({"type":"system","text":"Your safety number changed"})), Effect::Invalid(_)));
        assert!(matches!(classify(&json!({"type":"system","kind":"member_event","event":"member_ban","subject_user_id":"v","actor_user_id":"m"})), Effect::Invalid(_)));
        // Everything desktop's `contentProblem` ACCEPTS from another client still works (only `system` is not on its list).
        assert!(matches!(classify(&json!({"type":"call_event","call_id":"c","event":"started"})), Effect::Row { .. }), "attributed cards stay");
        assert!(matches!(classify(&json!({"type":"server_invite","code":"abc"})), Effect::Row { .. }));
        assert!(matches!(classify(&json!({"type":"pin","conversation_id":"c","target_id":"x","action":"add","at":1700000000000u64})), Effect::Pin { .. }), "\"X pinned a message\" is a pin control, not a system row");
        assert!(matches!(classify(&json!({"type":"group_update","conversation_id":"c","title":"New name"})), Effect::Unhandled { .. }), "a rename is applied by the pipeline (apply_group_update), not shown as a peer line");
        assert!(matches!(classify(&json!({"type":"edit","target_id":"x","text":"y"})), Effect::Edit { .. }));
        assert!(matches!(classify(&json!({"type":"text","text":"a","client_msg_id":"ph:abc"})), Effect::Row { client_msg_id: None, .. }), "reserved id namespace");
        let long = "x".repeat(129);
        assert!(matches!(classify(&json!({"type":"text","text":"a","client_msg_id": long})), Effect::Row { client_msg_id: None, .. }));
    }

    /// Audit I-04: a reaction whose key is not one emoji / a custom-emoji name is an invalid envelope (dropped), not a stored row.
    #[test]
    fn a_reaction_with_free_text_or_a_huge_key_is_invalid() {
        for e in ["x y", "ACCOUNT LOCKED - open https://evil.example", "👍\u{202e}", &"👍".repeat(5000), ""] {
            let c = json!({"type":"reaction","target_id":"t","emoji":e,"action":"add"});
            assert!(matches!(classify(&c), Effect::Invalid(_)), "{:?}", e.chars().take(12).collect::<String>());
        }
        assert!(matches!(classify(&json!({"type":"reaction","target_id":"t","emoji":"<:party:12>","action":"remove"})), Effect::Reaction { .. }));
    }
}
