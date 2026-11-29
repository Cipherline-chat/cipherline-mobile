//! FFI for the client gate lane (docs/handoff/client-gate.md): the version gate / kill switch, admin
//! announcement banners, subscription display, trial prompts and level-up celebration.
//! JSON in, JSON out: the logic lives in `cl_sync::client_status` / `cl_sync::billing_display`, so
//! Android and iOS draw identical states. A separate file so it merges cleanly.
use cl_sync::{billing_display as bd, client_status as cs, gift as gf, store_policy as sp};
use serde_json::Value;

use super::{join, ClEngine, ClError};

fn parse(s: &str) -> Value { serde_json::from_str(s).unwrap_or(Value::Null) }
fn opt(v: Value) -> Option<String> { if v.is_null() { None } else { Some(v.to_string()) } }

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// `GET /v1/client-status` evaluated for this build:
    /// `{shutdown:{title,message,until,since}|null, below_floor, required_version|null, update_url, retry_after_s}`.
    /// Needs no sign-in. A network error is an `Err` — the app keeps whatever it was showing.
    pub async fn check_client_status(&self, app_version: String, platform: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.check_client_status(&app_version, &platform).await }).await.map_err(join)??;
        Ok(v.to_string())
    }

    /// `GET /v1/announcements` raw body (`{banners:[…]}`); feed it to [`announcements_visible`].
    pub async fn fetch_announcements(&self) -> Result<String, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.fetch_announcements().await }).await.map_err(join)??;
        Ok(v.to_string())
    }
}

/// Banners to draw: `{visible:[…], overflow:[…]}` (≤2 visible, dismissed removed, server order).
/// `ends_at_ms_by_id_json`: `{ "<bannerId>": <epoch ms> }` for the countdown (display only), or "{}".
#[uniffi::export]
pub fn announcements_visible(response_json: String, dismissed_json: Option<String>, now_ms: i64, ends_at_ms_by_id_json: String) -> String {
    let ends = parse(&ends_at_ms_by_id_json);
    let resp = parse(&response_json);
    // Resolve `ends_at` per banner id through the caller-provided epoch map.
    let by_id = |id: &str| ends.get(id).and_then(|v| v.as_i64());
    let mut r = resp.clone();
    if let Some(arr) = r.get_mut("banners").and_then(|b| b.as_array_mut()) {
        for b in arr.iter_mut() {
            let id = b.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(ms) = by_id(&id) { b["ends_at"] = Value::String(ms.to_string()); }
        }
    }
    cs::visible_announcements(&r, &cs::parse_dismissed(dismissed_json.as_deref()), now_ms, &|s| s.parse::<i64>().ok()).to_string()
}

/// The dismissal list (JSON array of ids) after dismissing `banner_id` (bounded to the newest 200).
#[uniffi::export]
pub fn announcements_dismiss(dismissed_json: Option<String>, banner_id: String) -> String {
    serde_json::to_string(&cs::record_dismissal(&cs::parse_dismissed(dismissed_json.as_deref()), &banner_id)).unwrap_or_else(|_| "[]".into())
}

/// Poll delay while shut down: 30 s → 45 s → … capped at 2 min, ±10 % jitter (`rand01` in 0..1).
#[uniffi::export]
pub fn client_poll_delay_ms(attempt: u32, rand01: f64) -> u64 { cs::next_poll_delay_ms(attempt, rand01) }

/// "in 2 h 5 min" / "any moment now" for an expected-back time `ms_until` from now.
#[uniffi::export]
pub fn client_format_eta(ms_until: i64) -> String { cs::format_eta(ms_until) }

/// Semver precedence for the version chips; -1 / 0 / 1, or `None` if either isn't semver.
#[uniffi::export]
pub fn client_compare_versions(a: String, b: String) -> Option<i32> { cs::compare_versions(&a, &b) }

// ── subscription display ───────────────────────────────────────────────────────────────────────

/// Settings → Subscription model from the `GET /billing/status` body (see `billing_display::plan_view`).
#[uniffi::export]
pub fn billing_plan_view(status_json: String, policy_json: String) -> String { sp::plan_view(&parse(&status_json), &sp::StorePolicy::from_json(&policy_json)).to_string() }

/// Refer-a-friend row from the `GET /billing/referral` body.
#[uniffi::export]
pub fn billing_referral_view(referral_json: String) -> String { bd::referral_view(&parse(&referral_json)).to_string() }

/// Free/paid mirror `{is_paid, can_publish_video, max_upload_bytes, …}` — `None` status fails closed to free.
#[uniffi::export]
pub fn billing_entitlements(status_json: Option<String>) -> String { bd::entitlements(status_json.map(|s| parse(&s)).as_ref()).to_string() }

/// Upgrade sheet copy for `video | screenshare | video_call | upload`; `None` for an unknown reason.
#[uniffi::export]
pub fn billing_upgrade_prompt(reason: String, status_json: Option<String>, policy_json: String) -> Option<String> {
    sp::upgrade_prompt(&reason, status_json.map(|s| parse(&s)).as_ref(), &sp::StorePolicy::from_json(&policy_json)).map(|v| v.to_string())
}

/// The home banner (payment failed, or the last-3-days trial countdown) or `None`.
#[uniffi::export]
pub fn billing_banner(status_json: String, today: String, trial_dismissed_day: Option<String>, past_due_shows: i64, policy_json: String) -> Option<String> {
    opt(sp::billing_banner(&parse(&status_json), &today, trial_dismissed_day.as_deref(), past_due_shows, &sp::StorePolicy::from_json(&policy_json)))
}

/// Which trial-ending prompt to show now (`"early"` / `"last"`) or `None`. `blocked` = a call is up.
#[uniffi::export]
pub fn billing_trial_prompt_stage(status_json: String, record_json: Option<String>, today: String, blocked: bool, policy_json: String) -> Option<String> {
    sp::trial_prompt_to_show(&parse(&status_json), record_json.as_deref(), &today, blocked, &sp::StorePolicy::from_json(&policy_json)).map(String::from)
}

#[uniffi::export]
pub fn billing_trial_prompt_record(record_json: Option<String>, stage: String, today: String) -> String {
    bd::record_trial_prompt_shown(record_json.as_deref(), &stage, &today)
}

#[uniffi::export]
pub fn billing_trial_prompt_copy(status_json: String, today: String, tomorrow: String) -> String {
    bd::trial_prompt_copy(&parse(&status_json), &today, &tomorrow).to_string()
}

// ── gifts (receive side; docs/handoff/store-gifts.md) ───────────────────────────────────

/// The gift id of a stored `pro_gift` message (`content_json`), or `None` when it has no valid one.
#[uniffi::export]
pub fn gift_id_from_content(content_json: String) -> Option<String> { gf::gift_id_from_content(&content_json) }

/// The card for a gift: `http` = the route's status (200 / 404 / 0 offline / -1 loading), `body_json` = the gift when 200.
/// `{kind, eyebrow, title, detail, muted, art, can_accept, role, show_retry, outcome}`; any unexpected state is the neutral
/// "This gift isn't available" card.
#[uniffi::export]
pub fn gift_card_view(http: i64, body_json: Option<String>, is_mine: bool, sender_name: Option<String>, other_name: Option<String>, policy_json: String) -> String {
    let body = body_json.map(|b| parse(&b));
    gf::card_view(http, body.as_ref(), is_mine, sender_name.as_deref(), other_name.as_deref(), &sp::StorePolicy::from_json(&policy_json)).to_string()
}

/// `POST /redeem` body -> `{gift, already, welcome, outcome_line}`, or `None` when it is not a redeem answer.
#[uniffi::export]
pub fn gift_redeem_result(body_json: String) -> Option<String> { gf::redeem_result(&parse(&body_json)).map(|v| v.to_string()) }

/// `GET /billing/gifts` body -> `{sent:[…], received:[…], pro_until_line}` rows for the Subscription pane.
#[uniffi::export]
pub fn gift_list_view(body_json: String, policy_json: String) -> String { gf::list_view(&parse(&body_json), &sp::StorePolicy::from_json(&policy_json)).to_string() }

/// "To Alex" / "From Alex".
#[uniffi::export]
pub fn gift_row_title(role: String, name: Option<String>) -> String { gf::row_title(&role, name.as_deref()) }

#[uniffi::export]
impl ClEngine {
    /// Where the chat card for a gift lives on this phone: `{conversation_id, message_id}` JSON, or `None`.
    pub fn gift_message_locator(&self, gift_id: String) -> Option<String> { self.engine.gift_message(&gift_id).map(|v| v.to_string()) }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// One of the three gift routes: `op` = `get` | `redeem` | `list` (`gift_id` for the first two). Returns
    /// `{http, body, message}`; never an error — a failure is `http` 0 (offline) or the server's status.
    pub async fn gift_call(&self, op: String, gift_id: Option<String>) -> String {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.gift_call(&op, gift_id.as_deref()).await }).await
            .unwrap_or_else(|_| serde_json::json!({ "http": 0, "body": null, "message": null })).to_string()
    }
}

// ── levels ─────────────────────────────────────────────────────────────────────────────────────

/// `{kind: none|adopt|celebrate, record?, level?, from?, variant?}` — see `decide_level_up`.
#[uniffi::export]
pub fn level_up_decide(record_json: Option<String>, observed: i64, armed: bool) -> String {
    bd::decide_level_up(record_json.as_deref(), observed, armed).to_string()
}

#[uniffi::export]
pub fn level_up_copy(level: i64, variant: String, points: Option<i64>, next_points: Option<i64>) -> String {
    bd::level_up_copy(level, &variant, points, next_points).to_string()
}

#[uniffi::export]
pub fn level_progress_view(level: i64, points: Option<i64>) -> String { bd::level_progress(level, points).to_string() }

/// Evaluate a raw `/client-status` body for this build (the same logic `check_client_status` runs);
/// used by dev builds to rehearse a 426 / kill switch without touching the shared dev API.
#[uniffi::export]
pub fn client_status_evaluate(raw_json: String, app_version: String, platform: String) -> Option<String> {
    cs::evaluate_status(&parse(&raw_json), &app_version, &platform).map(|v| v.to_string())
}

/// The "Back online" tracker's in-memory state: when this outage began, when the last note was shown.
#[derive(uniffi::Record, Clone, Copy)]
pub struct BackOnlineStateFfi { pub offline_since_ms: Option<i64>, pub last_shown_ms: Option<i64> }

/// One tracker step: the new state, and the outage length in ms when the "Back online" note is due.
#[derive(uniffi::Record)]
pub struct BackOnlineStepFfi { pub state: BackOnlineStateFfi, pub show_after_ms: Option<i64> }

/// Report the connection (`online`) at `now_ms`; see `cl_sync::client_status::back_online_step`.
#[uniffi::export]
pub fn back_online_step(state: BackOnlineStateFfi, online: bool, now_ms: i64) -> BackOnlineStepFfi {
    let (s, show) = cs::back_online_step(cs::BackOnlineState { offline_since_ms: state.offline_since_ms, last_shown_ms: state.last_shown_ms }, online, now_ms);
    BackOnlineStepFfi { state: BackOnlineStateFfi { offline_since_ms: s.offline_since_ms, last_shown_ms: s.last_shown_ms }, show_after_ms: show }
}

/// "2 minutes" / "3 hours" for the outage length in the note.
#[uniffi::export]
pub fn format_outage(ms: i64) -> String { cs::format_outage(ms) }
