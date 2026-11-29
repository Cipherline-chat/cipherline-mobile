//! App-store compliance policy for everything that mentions paying (docs/store-compliance.md).
//!
//! The subscription is bought on the website / desktop app, never through Apple or Google billing, so each
//! phone platform gets ONE small policy object (Kotlin `StorePolicy`, Swift `StorePolicy`) that is handed to
//! the core as JSON. The default — and the fallback for unparseable input — is STATUS ONLY: show the plan and
//! what it includes, but no price, no purchase / upgrade / manage button or link, no website name next to a
//! payment, no trial-ending sales sheet, no founder offer. Switching a platform to an external-link program or
//! to in-app purchase later is a change to that one object, not a hunt through screens.
//!
//! Nothing here decides an entitlement (the server does, `getEntitlements`); it only decides what is shown.
use serde_json::{json, Value};

use crate::billing_display as bd;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorePolicy {
    /// Show plan prices ("$4.99/mo", founding price, trial-ending price sheet).
    pub show_prices: bool,
    /// Show buttons / links that take the user to a place where they buy or manage the subscription
    /// (Upgrade / Manage / Update payment, the trial-ending sheet, banner actions).
    pub purchase_links: bool,
    /// May the in-app gift card redeem ("Accept gift")? Off: the card still shows its state, with neutral text.
    pub gift_redeem: bool,
}

impl StorePolicy {
    pub const fn status_only() -> Self { Self { show_prices: false, purchase_links: false, gift_redeem: true } }
    pub const fn full() -> Self { Self { show_prices: true, purchase_links: true, gift_redeem: true } }
    /// Fails CLOSED: anything unparseable is status-only (missing keys keep the status-only value).
    pub fn from_json(s: &str) -> Self {
        let v: Value = serde_json::from_str(s).unwrap_or(Value::Null);
        let d = Self::status_only();
        let f = |k: &str, dflt: bool| v.get(k).and_then(Value::as_bool).unwrap_or(dflt);
        Self { show_prices: f("show_prices", d.show_prices), purchase_links: f("purchase_links", d.purchase_links), gift_redeem: f("gift_redeem", d.gift_redeem) }
    }
    /// The status-only presentation applies when either half is off: a price with no way to buy is still
    /// pricing copy, and a link with no price is still a call to action.
    fn neutral(&self) -> bool { !(self.show_prices && self.purchase_links) }
}

pub fn plan_view(status: &Value, p: &StorePolicy) -> Value { bd::plan_view_impl(status, p.neutral()) }

/// Paid-feature gate copy. Status-only: says the feature is not part of this account's plan, no price, no CTA.
pub fn upgrade_prompt(reason: &str, status: Option<&Value>, p: &StorePolicy) -> Option<Value> {
    let full = bd::upgrade_prompt(reason, status)?;
    if !p.neutral() { return Some(full); }
    let (title, subtitle) = match reason {
        "video" => ("Video calling isn’t on your plan", "Camera video in calls is part of Cipherline Pro. Audio calls are always free."),
        "screenshare" => ("Screen sharing isn’t on your plan", "Sharing your screen in calls is part of Cipherline Pro. Audio calls are always free."),
        "video_call" => ("Video calls aren’t on your plan", "Video calls are part of Cipherline Pro. Voice calls are always free."),
        "upload" => ("File too large for your plan", "This file is over the 100 MB limit on the free plan. Pro accounts can upload files up to 2 GB."),
        "tag" => ("Changing your #number isn’t on your plan", "Picking the number after your name is part of Cipherline Pro."),
        _ => return None,
    };
    Some(json!({
        "reason": reason, "title": title, "subtitle": subtitle,
        "perks": full["perks"], "price": Value::Null, "cta": Value::Null, "url": Value::Null,
        "plan_note": "Your plan is tied to your Cipherline account.",
        "always_free": full["always_free"],
    }))
}

/// The home banner. Status-only: the same facts, no price and no action.
pub fn billing_banner(st: &Value, today: &str, dismissed_day: Option<&str>, past_due_shows: i64, p: &StorePolicy) -> Value {
    let mut b = bd::billing_banner(st, today, dismissed_day, past_due_shows);
    if !p.neutral() { return b; }
    if let Some(o) = b.as_object_mut() {
        o.insert("price".into(), Value::Null);
        o.insert("action".into(), Value::Null);
        o.insert("url".into(), Value::Null);
        if o.get("kind").and_then(Value::as_str) == Some("past_due") {
            o.insert("body".into(), "Your subscription payment didn’t go through. Pro stays active while it is retried.".into());
        } else if o.get("kind").and_then(Value::as_str) == Some("trial") {
            o.insert("body".into(), "Video, screen share and 2 GB uploads are part of Pro.".into());
        }
    }
    b
}

/// The trial-ending sales sheet (price + buy button) is never shown in status-only mode.
pub fn trial_prompt_to_show(st: &Value, record: Option<&str>, today: &str, blocked: bool, p: &StorePolicy) -> Option<&'static str> {
    if p.neutral() { return None; }
    bd::trial_prompt_to_show(st, record, today, blocked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(sub: &str, eff: &str) -> Value {
        json!({ "subscription_status": sub, "effective_status": eff, "plan_amount": 250, "plan_currency": "usd", "plan_interval": "month",
            "current_period_end": "2026-12-17T00:00:00Z", "trial_days_left": 2, "trial_ends_at": "2026-11-20T00:00:00Z", "has_subscription": sub == "active",
            "founder": { "open": true } })
    }
    fn mentions_commerce(v: &Value) -> bool {
        let s = v.to_string().to_lowercase();
        ["cipherline.chat", "$", "/mo", "upgrade", "resubscribe", "manage on", "subscribe", "price", "lock in"].iter().any(|w| s.contains(w))
    }

    #[test]
    fn default_and_garbage_are_status_only() {
        assert_eq!(StorePolicy::from_json("not json"), StorePolicy::status_only());
        assert_eq!(StorePolicy::from_json("{}"), StorePolicy::status_only());
        assert!(StorePolicy::from_json(r#"{"show_prices":true,"purchase_links":true}"#) == StorePolicy::full());
        // Half-on is still neutral.
        assert!(StorePolicy::from_json(r#"{"purchase_links":true}"#).neutral());
    }

    #[test]
    fn status_only_plan_view_has_no_commerce_for_every_state() {
        let p = StorePolicy::status_only();
        for (sub, eff) in [("active", "active"), ("trial", "active"), ("past_due", "active"), ("canceled_pending", "active"), ("expired", "expired"), ("none", "expired")] {
            let mut s = st(sub, eff);
            if sub == "active" { s["plan_interval"] = "year".into(); }
            let v = plan_view(&s, &p);
            assert!(v["cta"].is_null() && v["url"].is_null() && v["price_label"].is_null(), "{sub}");
            assert_eq!(v["actions"], false);
            // Strip the plan *copy that is inherently about Pro* before scanning: perks mention "2 GB" only.
            let mut scan = v.clone();
            for k in ["entitlements", "price_label", "cta", "url"] { scan.as_object_mut().unwrap().remove(k); }
            assert!(!mentions_commerce(&scan), "{sub}: {scan}");
        }
    }

    #[test]
    fn full_policy_is_unchanged() {
        let s = st("trial", "active");
        assert_eq!(plan_view(&s, &StorePolicy::full()), bd::plan_view(&s));
        assert_eq!(upgrade_prompt("video", Some(&s), &StorePolicy::full()), bd::upgrade_prompt("video", Some(&s)));
    }

    #[test]
    fn founder_offer_is_not_shown_status_only() {
        let mut s = st("trial", "active");
        assert!(plan_view(&s, &StorePolicy::status_only())["founder"].is_null());
        s["founder"] = json!({ "member": true, "price_locked": true });
        let f = &plan_view(&s, &StorePolicy::status_only())["founder"];
        assert_eq!(f["kind"], "member");
        assert!(!mentions_commerce(f));
    }

    #[test]
    fn gates_are_neutral_and_unknown_reason_is_none() {
        let p = StorePolicy::status_only();
        for r in ["video", "screenshare", "video_call", "upload", "tag"] {
            let v = upgrade_prompt(r, Some(&st("expired", "expired")), &p).unwrap();
            assert!(v["cta"].is_null() && v["price"].is_null() && v["url"].is_null());
            let mut scan = v.clone(); for k in ["perks", "price", "cta", "url"] { scan.as_object_mut().unwrap().remove(k); }
            assert!(!mentions_commerce(&scan), "{r}: {scan}");
        }
        assert!(upgrade_prompt("nope", None, &p).is_none());
    }

    #[test]
    fn banner_and_trial_sheet_are_quiet() {
        let p = StorePolicy::status_only();
        let b = billing_banner(&st("trial", "active"), "2026-11-18", None, 0, &p);
        assert_eq!(b["kind"], "trial");
        assert!(b["action"].is_null() && b["price"].is_null());
        assert!(!mentions_commerce(&json!({ "t": b["title"], "b": b["body"] })));
        let d = billing_banner(&st("past_due", "active"), "2026-11-18", None, 0, &p);
        assert!(d["action"].is_null());
        assert!(trial_prompt_to_show(&st("trial", "active"), None, "2026-11-18", false, &p).is_none());
        assert!(trial_prompt_to_show(&st("trial", "active"), None, "2026-11-18", false, &StorePolicy::full()).is_some());
        assert!(billing_banner(&st("active", "active"), "2026-11-18", None, 0, &p).is_null());
    }
}
