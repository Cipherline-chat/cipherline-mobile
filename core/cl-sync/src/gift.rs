//! Gift Pro, receive side (desktop `billing/gifts/*`, `packages/shared/gifts.ts`).
//!
//! A friend buys Pro time ON THE WEB / DESKTOP and sends a `pro_gift` card into the DM. The card carries the
//! gift id ONLY; its whole state comes from the server's buyer/recipient-only read `GET /billing/gifts/:id`,
//! and "Accept" is `POST /billing/gifts/:id/redeem`. The server decides every state and entitlement; this
//! module only validates the id, talks to those two routes and maps what came back to words — the same words
//! as desktop's `giftCopy.ts`. No buying exists on the phone.
//!
//! Both inputs are untrusted (the card is a peer message; the state is a server body): an id that is not a
//! UUID is "not found" without any request, and an unknown status / role / malformed body is the NEUTRAL
//! "This gift isn't available" card, never a panic and never an actionable one.
use serde_json::{json, Value};

use crate::billing_display::{format_billing_date, format_money};
use crate::store_policy::StorePolicy;

/// `8-4-4-4-12` hex, any case (desktop `GIFT_ID_PATTERN`).
pub fn is_gift_id(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 { return false; }
    b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// Desktop `proGiftProblem`: other keys are ignored (the send pipeline seals transport fields into every payload).
pub fn gift_content_problem(c: &Value) -> Option<&'static str> {
    if !c.is_object() { return Some("pro_gift must be an object"); }
    match c.get("gift_id").and_then(Value::as_str) {
        Some(id) if is_gift_id(id) => None,
        _ => Some("pro_gift.gift_id must be a uuid"),
    }
}

/// The gift id of a stored `pro_gift` message, or `None` when the stored content has none that is valid.
pub fn gift_id_from_content(content_json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(content_json).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("pro_gift") { return None; }
    if gift_content_problem(&v).is_some() { return None; }
    v.get("gift_id").and_then(Value::as_str).map(str::to_owned)
}

pub fn length_label(months: i64) -> &'static str { if months == 12 { "12 months" } else { "1 month" } }

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> { v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()) }
fn clean(n: Option<&str>) -> Option<String> { n.map(str::trim).filter(|x| !x.is_empty()).map(str::to_owned) }

/// "Pro until Dec 17, 2026" / "$5.00 off your renewals" / `None` when the server sent neither.
pub fn redeemed_outcome_line(v: &Value) -> Option<String> {
    let kind = s(v, "redemption_kind");
    let credit = v.get("credit_amount").and_then(Value::as_i64);
    let grant = s(v, "grant_end");
    if kind == Some("credit") || (kind.is_none() && credit.is_some() && grant.is_none()) {
        return Some(match credit {
            Some(c) => format!("{} off your renewals", format_money(c, s(v, "currency").unwrap_or("usd"))),
            None => "Added as credit to your renewals".into(),
        });
    }
    format_billing_date(grant).map(|d| format!("Pro until {d}"))
}

fn art_for(kind: &str) -> &'static str {
    match kind { "unopened" => "idle", "opened" | "sent_accepted" => "open", "sent_waiting" => "closed", _ => "muted" }
}

/// What a gift card in a DM looks like.
///
/// `http`: 200 = `body` is the gift; 404 = not the buyer / recipient (or no such gift); -1 = still loading;
/// anything else (0 = offline, 5xx, 429…) = could not load.
pub fn card_view(http: i64, body: Option<&Value>, is_mine: bool, sender_name: Option<&str>, other_name: Option<&str>, p: &StorePolicy) -> Value {
    let unavailable = || json!({ "kind": "unavailable", "eyebrow": "Gift", "title": "This gift isn’t available", "detail": null, "muted": true, "art": "muted", "can_accept": false, "role": null, "show_retry": false });
    if http == -1 { return json!({ "kind": "loading", "eyebrow": "Gift", "title": "Opening the gift card…", "detail": null, "muted": false, "art": "muted", "can_accept": false, "role": null, "show_retry": false }); }
    if http == 404 { return unavailable(); }
    if http != 200 {
        return json!({ "kind": "error", "eyebrow": "Gift", "title": "Couldn’t load this gift", "detail": "Check your connection and try again.", "muted": true, "art": "muted", "can_accept": false, "role": null, "show_retry": true });
    }
    let Some(v) = body.filter(|b| b.is_object()) else { return unavailable() };
    let role = match s(v, "role") { Some(r @ ("sender" | "recipient")) => r, _ => return unavailable() };
    let months = v.get("months").and_then(Value::as_i64).filter(|m| *m == 1 || *m == 12);
    let eyebrow = months.map_or("Gift".to_string(), |m| format!("Gift · {} of Pro", length_label(m)));
    let ended = s(v, "ended_reason");
    let kind = match s(v, "status") {
        Some("void") | Some("revoked") => if ended == Some("expired") { "expired" } else { "refunded" },
        Some("redeemed") => if role == "recipient" { "opened" } else { "sent_accepted" },
        Some("paid") => if role == "recipient" { "unopened" } else { "sent_waiting" },
        Some("pending") => "processing",
        _ => return unavailable(),
    };
    // On the recipient's side `other_name` is the buyer; on the buyer's side it is the recipient.
    let other = clean(other_name);
    let buyer = other.clone().or_else(|| if is_mine { None } else { clean(sender_name) }).unwrap_or_else(|| "A friend".into());
    let recipient = other.clone();
    let (title, detail, muted): (String, Option<String>, bool) = match kind {
        "unopened" => if p.gift_redeem {
            (format!("{buyer} sent you Cipherline Pro"), Some("Open it to add it to your account.".into()), false)
        } else {
            (format!("{buyer} sent you Cipherline Pro"), Some("It’s waiting on your account. You can open it in the Cipherline desktop app.".into()), false)
        },
        "opened" => ("Accepted".into(), Some(redeemed_outcome_line(v).unwrap_or_else(|| format!("From {buyer}"))), false),
        "sent_waiting" => ("Gift sent".into(), Some(format!("Waiting for {} to open it", recipient.as_deref().unwrap_or("your friend"))), false),
        "sent_accepted" => ("Accepted".into(), Some(format!("{} opened your gift", recipient.as_deref().unwrap_or("Your friend"))), false),
        "refunded" => ("This gift was refunded".into(), None, true),
        "expired" => if role == "sender" {
            ("Refunded — not opened in 90 days".into(), Some("The payment went back to your card.".into()), true)
        } else { ("This gift expired and was refunded".into(), None, true) },
        _ => ("Payment processing".into(), Some("It can be opened once the payment clears.".into()), true),
    };
    json!({
        "kind": kind, "eyebrow": eyebrow, "title": title, "detail": detail, "muted": muted, "art": art_for(kind),
        "can_accept": kind == "unopened" && p.gift_redeem, "role": role, "show_retry": false,
        "outcome": if kind == "opened" { redeemed_outcome_line(v).map_or(Value::Null, Value::from) } else { Value::Null },
    })
}

/// A `POST /redeem` answer → `{ gift, welcome, already, outcome_line }`. `welcome` = a Pro TIME grant this call made
/// (a subscriber's credit changes nothing they can see, and an `already` retry is not a new unlock).
pub fn redeem_result(body: &Value) -> Option<Value> {
    let gift = body.get("gift").filter(|g| g.is_object())?;
    let already = body.get("already").and_then(Value::as_bool).unwrap_or(false);
    let time = s(body, "outcome") == Some("time");
    Some(json!({ "gift": gift, "already": already, "welcome": !already && time, "outcome_line": redeemed_outcome_line(gift) }))
}

// ── Settings → Subscription gift list ───────────────────────────────────────────────────────────

pub fn status_chip(v: &Value) -> (String, &'static str) {
    let status = s(v, "status").unwrap_or("");
    let sender = s(v, "role") == Some("sender");
    let ended = s(v, "ended_reason");
    if matches!(status, "void" | "revoked") && ended == Some("expired") {
        return ((if sender { "Refunded — not opened in 90 days" } else { "Expired and refunded" }).into(), "muted");
    }
    if matches!(status, "void" | "revoked") && ended == Some("recipient_deleted") { return ("Refunded — account closed".into(), "muted"); }
    match status {
        "paid" => ((if sender { "Waiting to be opened" } else { "Not opened yet" }).into(), "warm"),
        "redeemed" => ("Accepted".into(), "lume"),
        "void" | "revoked" => ("Refunded".into(), "muted"),
        _ => ("Processing".into(), "muted"),
    }
}

/// `GET /billing/gifts` → the rows the Subscription pane shows. Only rows with a valid id, role and status are kept
/// (the rest are dropped, never shown half-formed). The buyer's price is shown only when the policy allows prices.
pub fn list_view(body: &Value, p: &StorePolicy) -> Value {
    let rows = |key: &str| -> Vec<Value> {
        body.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| {
            let id = s(v, "gift_id").filter(|i| is_gift_id(i))?;
            let role = s(v, "role").filter(|r| matches!(*r, "sender" | "recipient"))?;
            s(v, "status")?;
            let (label, tone) = status_chip(v);
            let mut parts: Vec<String> = Vec::new();
            if let Some(m) = v.get("months").and_then(Value::as_i64).filter(|m| *m == 1 || *m == 12) { parts.push(length_label(m).into()); }
            if role == "sender" {
                if p.show_prices { if let (Some(t), Some(c)) = (v.get("amount_total").and_then(Value::as_i64), s(v, "currency")) { parts.push(format_money(t, c)); } }
            } else if s(v, "status") == Some("redeemed") {
                if let Some(l) = redeemed_outcome_line(v) { parts.push(l); }
            }
            Some(json!({ "gift_id": id, "role": role, "other_user_id": s(v, "other_user_id"), "chip": label, "tone": tone, "detail": parts.join(" · ") }))
        }).collect()).unwrap_or_default()
    };
    json!({
        "sent": rows("sent"), "received": rows("received"),
        "pro_until_line": format_billing_date(s(body, "pro_until")).map(|d| format!("Gifted Pro until {d}")),
    })
}

pub fn row_title(role: &str, name: Option<&str>) -> String {
    let who = clean(name).unwrap_or_else(|| "a friend".into());
    if role == "sender" { format!("To {who}") } else { format!("From {who}") }
}

// ── the two routes ──────────────────────────────────────────────────────────────────────────────

use crate::engine::Engine;

/// What a gift route answered: `{ "http": 200|404|…|0 (offline), "body": <json>|null, "message": <server text>|null }`.
/// A non-UUID id is answered 404 WITHOUT any request, so a malformed id can never become a different route.
impl Engine {
    /// `{conversation_id, message_id}` of the chat card for this gift on this phone, or `None`.
    pub fn gift_message(&self, gift_id: &str) -> Option<Value> {
        if !is_gift_id(gift_id) { return None; }
        let (id, conv) = self.with_read(|s| cl_store::repo::gift_message(s.conn(), gift_id)).ok().flatten()?;
        Some(json!({ "conversation_id": conv, "message_id": id }))
    }

    pub async fn gift_call(&self, op: &str, gift_id: Option<&str>) -> Value {
        use cl_net::reqwest::Method;
        let (method, path, body) = match (op, gift_id) {
            ("get", Some(id)) if is_gift_id(id) => (Method::GET, format!("/billing/gifts/{id}"), None),
            ("redeem", Some(id)) if is_gift_id(id) => (Method::POST, format!("/billing/gifts/{id}/redeem"), Some(json!({}))),
            ("list", None) => (Method::GET, "/billing/gifts".to_string(), None),
            _ => return json!({ "http": 404, "body": null, "message": null }),
        };
        match self.api.request::<Value>(method, &path, body.as_ref(), true).await {
            Ok(v) => json!({ "http": 200, "body": v, "message": null }),
            Err(cl_net::NetError::Api { status, message, .. }) => json!({ "http": status, "body": null, "message": message }),
            Err(_) => json!({ "http": 0, "body": null, "message": null }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    fn gift(status: &str, role: &str) -> Value { json!({ "gift_id": ID, "months": 12, "status": status, "role": role, "other_user_id": "u2", "grant_end": "2027-12-17T00:00:00Z", "redemption_kind": "time" }) }
    fn card(http: i64, b: Option<Value>, mine: bool) -> Value { card_view(http, b.as_ref(), mine, Some("Sam"), None, &StorePolicy::status_only()) }

    #[test]
    fn ids_are_uuids_only() {
        assert!(is_gift_id(ID) && is_gift_id(&ID.to_uppercase()));
        for bad in ["", "../x", "0f8fad5b-d9cb-469f-a165-70867728950", "0f8fad5b-d9cb-469f-a165-70867728950g", "0f8fad5bd9cb469fa16570867728950e0000"] { assert!(!is_gift_id(bad), "{bad}"); }
        assert!(gift_content_problem(&json!({ "type": "pro_gift", "gift_id": "x" })).is_some());
        assert!(gift_content_problem(&json!({ "type": "pro_gift", "gift_id": ID, "_fk": "x", "price": 1 })).is_none());
        assert_eq!(gift_id_from_content(&json!({ "type": "pro_gift", "gift_id": ID }).to_string()).as_deref(), Some(ID));
        assert_eq!(gift_id_from_content(&json!({ "type": "text", "gift_id": ID }).to_string()), None);
        assert_eq!(gift_id_from_content("garbage"), None);
    }

    #[test]
    fn every_state_matches_desktop_copy() {
        let k = |http, b: Option<Value>, mine| card(http, b, mine);
        assert_eq!(k(-1, None, false)["kind"], "loading");
        assert_eq!(k(404, None, false)["title"], "This gift isn’t available");
        assert_eq!(k(0, None, false)["kind"], "error");
        assert_eq!(k(503, None, false)["show_retry"], true);
        let u = k(200, Some(gift("paid", "recipient")), false);
        assert_eq!((u["kind"].as_str(), u["title"].as_str(), u["eyebrow"].as_str(), u["can_accept"].as_bool()), (Some("unopened"), Some("Sam sent you Cipherline Pro"), Some("Gift · 12 months of Pro"), Some(true)));
        assert_eq!(u["detail"], "Open it to add it to your account.");
        let o = k(200, Some(gift("redeemed", "recipient")), false);
        assert_eq!((o["title"].as_str(), o["detail"].as_str(), o["art"].as_str()), (Some("Accepted"), Some("Pro until Dec 17, 2027"), Some("open")));
        let w = k(200, Some(gift("paid", "sender")), true);
        assert_eq!((w["title"].as_str(), w["detail"].as_str()), (Some("Gift sent"), Some("Waiting for your friend to open it")));
        let a = card_view(200, Some(&gift("redeemed", "sender")), true, None, Some("Alex"), &StorePolicy::status_only());
        assert_eq!(a["detail"], "Alex opened your gift");
        assert_eq!(k(200, Some(gift("void", "recipient")), false)["title"], "This gift was refunded");
        assert_eq!(k(200, Some(gift("revoked", "sender")), true)["title"], "This gift was refunded");
        let mut e = gift("void", "sender"); e["ended_reason"] = "expired".into();
        assert_eq!(k(200, Some(e.clone()), true)["title"], "Refunded — not opened in 90 days");
        e["role"] = "recipient".into();
        assert_eq!(k(200, Some(e), false)["title"], "This gift expired and was refunded");
        assert_eq!(k(200, Some(gift("pending", "recipient")), false)["title"], "Payment processing");
    }

    #[test]
    fn credit_outcome_and_policy_off() {
        let mut g = gift("redeemed", "recipient");
        g["redemption_kind"] = "credit".into(); g["credit_amount"] = 499.into(); g["currency"] = "usd".into(); g["grant_end"] = Value::Null;
        assert_eq!(redeemed_outcome_line(&g).as_deref(), Some("$4.99 off your renewals"));
        let off = StorePolicy { gift_redeem: false, ..StorePolicy::status_only() };
        let c = card_view(200, Some(&gift("paid", "recipient")), false, Some("Sam"), None, &off);
        assert_eq!(c["kind"], "unopened");
        assert_eq!(c["can_accept"], false);
    }

    #[test]
    fn hostile_state_is_neutral_never_actionable() {
        for b in [json!(null), json!([]), json!({}), json!({ "status": "paid" }), json!({ "status": "paid", "role": "admin" }), json!({ "status": "zzz", "role": "recipient" }),
                  json!({ "status": 5, "role": "recipient" }), json!({ "status": "paid", "role": "recipient", "months": "lots" })] {
            let c = card_view(200, Some(&b), false, None, None, &StorePolicy::full());
            if b.get("months").is_some() { assert_eq!(c["kind"], "unopened"); assert_eq!(c["eyebrow"], "Gift"); continue; }
            assert_eq!((c["kind"].as_str(), c["can_accept"].as_bool()), (Some("unavailable"), Some(false)), "{b}");
        }
        assert_eq!(card_view(200, None, false, None, None, &StorePolicy::full())["kind"], "unavailable");
    }

    #[test]
    fn redeem_result_and_list() {
        let r = redeem_result(&json!({ "gift": gift("redeemed", "recipient"), "outcome": "time", "already": false })).unwrap();
        assert_eq!(r["welcome"], true);
        assert_eq!(redeem_result(&json!({ "gift": gift("redeemed", "recipient"), "outcome": "time", "already": true })).unwrap()["welcome"], false);
        assert_eq!(redeem_result(&json!({ "gift": gift("redeemed", "recipient"), "outcome": "credit" })).unwrap()["welcome"], false);
        assert!(redeem_result(&json!({ "outcome": "time" })).is_none());
        let mut sent = gift("paid", "sender"); sent["amount_total"] = 4999.into(); sent["currency"] = "usd".into();
        let body = json!({ "sent": [sent.clone(), { "gift_id": "bad" }, "x"], "received": [gift("redeemed", "recipient")], "pro_until": "2027-12-17T00:00:00Z" });
        let l = list_view(&body, &StorePolicy::status_only());
        assert_eq!(l["sent"].as_array().unwrap().len(), 1);
        assert_eq!(l["sent"][0]["detail"], "12 months");
        assert_eq!(l["sent"][0]["chip"], "Waiting to be opened");
        assert_eq!(l["received"][0]["detail"], "12 months · Pro until Dec 17, 2027");
        assert_eq!(l["pro_until_line"], "Gifted Pro until Dec 17, 2027");
        assert_eq!(list_view(&body, &StorePolicy::full())["sent"][0]["detail"], "12 months · $49.99");
        assert_eq!(row_title("sender", Some(" Alex ")), "To Alex");
        assert_eq!(row_title("recipient", None), "From a friend");
    }
}
