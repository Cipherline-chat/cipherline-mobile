//! Subscription DISPLAY (owner decision: every billing action opens the web, https://cipherline.chat/account):
//! plan states, the trial / payment-failed banners, the trial-ending prompt rule + copy, the founder panel,
//! upgrade-prompt copy, the free/paid entitlement mirror and the level-up celebration rules.
//!
//! Ported from desktop `billing/BillingTab.tsx`, `trialBannerRule.ts`, `trialEndingPromptRule.ts`,
//! `TrialBanner.tsx`, `UpgradePromptModal.tsx`, `packages/shared/billing.ts` (founder helpers) and
//! `utils/levelUp.ts` / `levelProgress.ts`. Pure functions over the `GET /billing/status` JSON: nothing
//! here is load-bearing (the server enforces every entitlement) — it only decides what to show.
use serde_json::{json, Value};

pub const WEBSITE_ACCOUNT_URL: &str = "https://cipherline.chat/account";
pub const FOUNDER_BADGE_NAME: &str = "Founder badge";
const FOUNDER_LIMIT_LABEL: &str = "10,000";
pub const REGULAR_PRICE_AFTER_FOUNDERS_MINOR: i64 = 499;
pub const REGULAR_YEARLY_PRICE_MINOR: i64 = 4999;
pub const FALLBACK_PLAN_AMOUNT_MINOR: i64 = 250;
pub const FREE_TIER_MAX_UPLOAD_BYTES: i64 = 100 * 1024 * 1024;
pub const PAID_TIER_MAX_UPLOAD_BYTES: i64 = 2 * 1024 * 1024 * 1024;
pub const TRIAL_PROMPT_WINDOW_DAYS: i64 = 3;
pub const PAST_DUE_MAX_SHOWS: i64 = 3;
pub const MAX_LEVEL: i64 = 10;
pub const LEVEL_1_POINTS: i64 = 3;

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(|x| x.as_str()).unwrap_or("") }
fn b(v: &Value, k: &str) -> bool { v.get(k).and_then(|x| x.as_bool()).unwrap_or(false) }
fn i(v: &Value, k: &str) -> Option<i64> { v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))) }
fn opt_s<'a>(v: &'a Value, k: &str) -> Option<&'a str> { v.get(k).and_then(|x| x.as_str()).filter(|x| !x.is_empty()) }

// ── money & dates ───────────────────────────────────────────────────────────────────────────────

pub fn format_money(minor: i64, currency: &str) -> String {
    let cur = if currency.is_empty() { "usd".to_string() } else { currency.to_ascii_lowercase() };
    let decimals = if ["jpy", "krw", "vnd", "clp", "isk", "ugx", "xaf", "xof", "pyg", "rwf"].contains(&cur.as_str()) { 0 } else { 2 };
    let value = minor as f64 / 10f64.powi(decimals);
    let num = if decimals == 0 { format!("{}", value.round() as i64) } else { format!("{value:.2}") };
    match cur.as_str() {
        "usd" => format!("${num}"), "eur" => format!("€{num}"), "gbp" => format!("£{num}"), "jpy" => format!("¥{num}"),
        "cad" => format!("CA${num}"), "aud" => format!("A${num}"),
        other => format!("{num} {}", other.to_ascii_uppercase()),
    }
}

/// `period`: Some("mo"|"yr") or None for a bare amount.
pub fn format_plan_price(amount: Option<i64>, currency: Option<&str>, period: Option<&str>, tax: bool) -> String {
    let yearly = period == Some("yr");
    let base = match (amount, currency.filter(|c| !c.is_empty())) {
        (Some(a), Some(c)) => { let m = format_money(a, c); period.map_or(m.clone(), |p| format!("{m}/{p}")) }
        _ => { let f = if yearly { "$30" } else { "$2.50" }; period.map_or(f.to_string(), |p| format!("{f}/{p}")) }
    };
    if tax { format!("{base} + tax") } else { base }
}

fn regular_after_founders(period: Option<&str>, tax: bool) -> String {
    let yearly = period == Some("yr");
    format_plan_price(Some(if yearly { REGULAR_YEARLY_PRICE_MINOR } else { REGULAR_PRICE_AFTER_FOUNDERS_MINOR }), Some("usd"), period, tax)
}

/// "Nov 14, 2026" from an ISO timestamp / date (UTC date part), or `None`.
pub fn format_billing_date(iso: Option<&str>) -> Option<String> {
    let d = iso?.get(0..10)?;
    let mut p = d.split('-');
    let (y, m, day): (i32, usize, u32) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    (1..=12).contains(&m).then(|| format!("{} {day}, {y}", MONTHS[m - 1]))
}

// ── entitlements mirror (UX only; the server enforces) ────────────────────────────────────────

pub fn is_paid(status: &Value) -> bool { s(status, "effective_status") == "active" }

pub fn entitlements(status: Option<&Value>) -> Value {
    let paid = status.map_or(false, is_paid);   // fails CLOSED to free
    json!({
        "is_paid": paid,
        "can_publish_video": paid,
        "max_upload_bytes": if paid { PAID_TIER_MAX_UPLOAD_BYTES } else { FREE_TIER_MAX_UPLOAD_BYTES },
        "free_upload_label": "100 MB", "pro_upload_label": "2 GB",
    })
}

/// `UpgradePromptModal` copy for `video | screenshare | video_call | upload`, or `None` for an unknown reason.
pub fn upgrade_prompt(reason: &str, status: Option<&Value>) -> Option<Value> {
    let (title, subtitle) = match reason {
        "video" => ("Video calling is a Pro feature", "Turn your camera on in calls with Cipherline Pro. Audio calls are always free."),
        "screenshare" => ("Screen sharing is a Pro feature", "Share your screen in calls with Cipherline Pro. Audio calls are always free."),
        "video_call" => ("Video calls are a Pro feature", "Start face-to-face calls with Cipherline Pro. Voice calls are always free."),
        "upload" => ("File too large for the free plan", "This file exceeds the 100 MB free-tier upload limit. Cipherline Pro lifts it to 2 GB."),
        // profile-polish A3: the user-editable #number (desktop DISCRIMINATOR_PRO_MESSAGE).
        "tag" => ("Changing your #number is a Pro feature", "Pick the number after your name with Cipherline Pro. It is not included in the free trial."),
        _ => return None,
    };
    let price = status.map(|st| format_plan_price(i(st, "plan_amount"), opt_s(st, "plan_currency"), Some("mo"), true))
        .unwrap_or_else(|| format_plan_price(None, None, Some("mo"), true));
    Some(json!({
        "reason": reason, "title": title, "subtitle": subtitle,
        "perks": ["HD video calls & screen sharing", "Upload files up to 2 GB", "Bigger saved storage that grows with your server (100 MB to 10 GB)"],
        "price": price, "cta": "Upgrade on cipherline.chat", "url": WEBSITE_ACCOUNT_URL,
        "always_free": "Messaging, audio calls and encrypted backups are always free.",
    }))
}

// ── founder ───────────────────────────────────────────────────────────────────────────────────

/// `member` (current API) or, from an API that still sends the founder `number` instead (the older shape the
/// dev stack runs), a numeric `number`: either way this account holds a founder slot.
fn is_member(f: &Value) -> bool { b(f, "member") || f.get("number").map_or(false, Value::is_number) }
fn founder_lock_active(f: &Value) -> bool { is_member(f) && b(f, "price_locked") && opt_s(f, "lock_ended_at").is_none() }
fn founder_lock_ended(f: &Value) -> bool { is_member(f) && !founder_lock_active(f) }
pub fn founder_offer_applies(f: Option<&Value>) -> bool { f.map_or(false, |f| f.get("open").and_then(|x| x.as_bool()) == Some(true) && !is_member(f)) }

const FOUNDER_LOCK_ENDS_SENTENCE: &str = "The lock ends only if your subscription ends: when a cancellation takes effect at the end of a paid period, or when a renewal still can't be collected after every retry. Scheduling a cancel doesn't end it, and neither does a card that's being retried.";

/// Status-only founder panel: who holds a slot, never a price, never an offer to take one.
pub fn founder_panel_neutral(status: &Value) -> Value {
    let Some(f) = status.get("founder").filter(|f| f.is_object()) else { return Value::Null };
    if founder_lock_active(f) {
        return json!({ "kind": "member", "title": "Founding member", "subtitle": "Founding status active", "details": [],
            "badge": format!("You have the {FOUNDER_BADGE_NAME} on your profile. It stays yours even if the lock ever ends.") });
    }
    if founder_lock_ended(f) {
        return json!({ "kind": "former", "title": "Founding member", "subtitle": "Founding status ended", "details": [],
            "badge": format!("Your {FOUNDER_BADGE_NAME} is yours for good.") });
    }
    Value::Null
}

pub fn founder_panel(status: &Value) -> Value {
    let Some(f) = status.get("founder").filter(|f| f.is_object()) else { return Value::Null };
    let period = if s(status, "plan_interval") == "year" { "yr" } else { "mo" };
    let (amount, cur) = (i(status, "plan_amount"), opt_s(status, "plan_currency"));
    let price = format_plan_price(amount, cur, Some(period), true);
    let regular = regular_after_founders(Some(period), true);
    let cancel_scheduled = s(status, "subscription_status") == "canceled_pending" && s(status, "effective_status") != "expired";
    if founder_lock_active(f) {
        return json!({
            "kind": "member", "title": "Founding member",
            "subtitle": format!("{price} · locked in while you stay subscribed"),
            "details": [
                if cancel_scheduled { format!("Your subscription is set to end. When it does, your founding price ends with it, and it can't be claimed again. Resume before then to keep {}.", format_plan_price(amount, cur, Some(period), false)) } else { FOUNDER_LOCK_ENDS_SENTENCE.to_string() },
                format!("After the first {FOUNDER_LIMIT_LABEL} subscribers, new subscribers pay {regular}. You don't, for as long as you stay subscribed."),
            ],
            "badge": format!("You have the {FOUNDER_BADGE_NAME} on your profile. It stays yours even if the lock ever ends."),
        });
    }
    if founder_lock_ended(f) {
        return json!({
            "kind": "former", "title": "Founding member", "subtitle": "Founding price ended",
            "details": ["Your founding price ended when your last subscription did, so a new subscription is at the regular price."],
            "badge": format!("Your {FOUNDER_BADGE_NAME} is yours for good."),
        });
    }
    if founder_offer_applies(Some(f)) {
        return json!({
            "kind": "offer", "title": format!("Founding price: {price}"), "subtitle": "Locked in for as long as you stay subscribed",
            "details": [
                format!("Only the first {FOUNDER_LIMIT_LABEL} subscribers get it. After that, Pro goes up to {regular} for new subscribers."),
                "If your subscription ever ends, the founding price ends with it.",
            ],
            "badge": format!("Founding members also get the {FOUNDER_BADGE_NAME} on their profile."),
        });
    }
    json!({ "kind": "closed", "title": format!("Pro is {price}"), "subtitle": null, "details": [], "badge": null })
}

// ── plan display (Settings → Subscription) ───────────────────────────────────────────────────────

pub fn plan_view(status: &Value) -> Value { plan_view_impl(status, false) }

/// Days from 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Epoch seconds of an ISO timestamp (date + optional `THH:MM:SS`, treated as UTC), or `None`.
fn iso_epoch_secs(iso: &str) -> Option<i64> {
    let date = iso.get(0..10)?;
    let mut p = date.split('-');
    let (y, m, d): (i64, i64, i64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    let hms = iso.get(11..19).unwrap_or("00:00:00");
    let mut t = hms.split(':');
    let (hh, mm, ss): (i64, i64, i64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// Desktop `giftDaysLeft`: whole days (rounded up, floor 0) until the gift ends.
pub fn gift_days_left(gift_until: &str, now_secs: i64) -> i64 {
    iso_epoch_secs(gift_until).map_or(0, |e| ((e - now_secs).max(0) + 86_399) / 86_400)
}

fn now_secs() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

/// Desktop `giftLive` (BillingTab.tsx): a gifted period is running and the account is not a comp, expired, or a
/// subscriber (`active` / `past_due`: a paid subscriber's gift became renewal credit, never time). Returns the end date.
fn gift_live<'a>(status: &'a Value, expired: bool) -> Option<&'a str> {
    let sub = s(status, "subscription_status");
    opt_s(status, "gift_pro_until").filter(|_| !expired && !b(status, "is_comp") && sub != "active" && sub != "past_due")
}

/// `neutral` = store-compliance status-only mode (`store_policy`): no price, no website, no purchase wording anywhere in the result.
pub(crate) fn plan_view_impl(status: &Value, neutral: bool) -> Value { plan_view_at(status, neutral, now_secs()) }

pub(crate) fn plan_view_at(status: &Value, neutral: bool, now: i64) -> Value {
    let sub = s(status, "subscription_status");
    let past_due = sub == "past_due";
    let expired = s(status, "effective_status") == "expired" && !past_due;
    let comp = b(status, "is_comp");
    let gift_until = gift_live(status, expired);
    let gift = gift_until.is_some();
    let trial_live = sub == "trial" && !expired && !comp && !gift;
    let had_pro = b(status, "has_subscription") || opt_s(status, "current_period_end").is_some();
    let yearly = s(status, "plan_interval") == "year";
    let date = |k: &str| format_billing_date(opt_s(status, k)).unwrap_or_else(|| "—".into());
    let days = i(status, "trial_days_left").unwrap_or(0);

    let name = if comp { "Cipherline Pro — complimentary".to_string() }
        else if gift { "Cipherline Pro — gift".into() }
        else if sub == "active" { if yearly { "Cipherline Pro, billed yearly".into() } else { "Cipherline Pro".into() } }
        else if trial_live { "Free trial".into() }
        else if sub == "canceled_pending" && !expired { "Pro — cancelled".into() }
        else if past_due { "Cipherline Pro".into() }
        else { "Free".into() };
    let detail = if sub == "active" && !comp {
        let mut d = format!("Renews on {}", date("current_period_end"));
        if yearly && !neutral { d.push_str(&format!(" · {}", format_plan_price(i(status, "plan_amount"), opt_s(status, "plan_currency"), Some("yr"), true))); }
        d
    } else if comp {
        match opt_s(status, "comp_expires_at") {
            Some(_) => format!("Complimentary access until {}. Nothing to pay, and no card on file.", date("comp_expires_at")),
            None => "Complimentary access, with no expiry. Nothing to pay, and no card on file.".into(),
        }
    } else if let Some(until) = gift_until {
        format!("A friend gifted you Pro. It runs until {}, with nothing to pay and nothing that renews.", format_billing_date(Some(until)).unwrap_or_else(|| "—".into()))
    } else if trial_live { format!("Ends {} — {days} day{} left", date("trial_ends_at"), if days == 1 { "" } else { "s" }) }
    else if sub == "canceled_pending" && !expired {
        if neutral { format!("Active until {}.", date("current_period_end")) }
        else { format!("Active until {} — resubscribe anytime before then to keep access uninterrupted.", date("current_period_end")) }
    }
    else if past_due { if neutral { "Retrying your card automatically.".into() } else { "Retrying your card — fix it on cipherline.chat.".into() } }
    else if expired {
        if had_pro {
            let on = opt_s(status, "current_period_end").map(|_| format!(" on {}", date("current_period_end"))).unwrap_or_default();
            if neutral { format!("Your Pro subscription ended{on} — you’re on the free tier now. Text, audio calls, and encrypted backups keep working; video, screen share and big uploads aren’t included, and servers you own keep a flat 25 MB of saved storage.") }
            else { format!("Your Pro subscription ended{on} — you’re on the free tier now. Text, audio calls, and encrypted backups keep working; video, screen share and big uploads are paused until you resubscribe, and servers you own keep a flat 25 MB of saved storage.") }
        } else {
            let on = opt_s(status, "trial_ends_at").map(|_| format!(" on {}", date("trial_ends_at"))).unwrap_or_default();
            format!("Your trial ended{on} — you’re on the free tier now. Text, audio calls, and encrypted backups keep working.")
        }
    } else { "Messaging & audio calls are free. Pro adds video, 2 GB uploads & bigger server storage.".into() };

    let chip = if expired { Some(if had_pro { "Pro expired" } else { "Trial expired" }) } else if past_due { Some("Payment failed") } else { None };
    let tone = if past_due || expired { "flash" } else if gift || sub == "canceled_pending" { "warm" } else if sub == "active" || trial_live || comp { "lume" } else { "dim" };
    // While a gift runs, subscribing would only bill alongside time a friend already paid for: the offer is the gift's last week.
    let gift_last_week = gift_until.map_or(false, |u| gift_days_left(u, now) <= 7);
    let can_upgrade = trial_live || expired || gift_last_week;
    let cta = if sub == "active" && !comp { "Manage on cipherline.chat" } else if comp { "View on cipherline.chat" }
        else if can_upgrade && expired && had_pro { "Resubscribe on cipherline.chat" } else { "Upgrade on cipherline.chat" };
    // A gift outside its last week has nothing to buy or manage: no button (desktop shows none either).
    let show_cta = !neutral && (!gift || gift_last_week);
    let (cta, url): (Option<&str>, Option<&str>) = if show_cta { (Some(cta), Some(WEBSITE_ACCOUNT_URL)) } else { (None, None) };
    json!({
        "name": name, "detail": detail, "chip": chip, "tone": tone,
        "is_pro": is_paid(status), "past_due": past_due, "expired": expired, "trial_live": trial_live, "comp": comp, "gift": gift, "gift_until": gift_until,
        "price_label": if neutral { Value::Null } else { json!(format_plan_price(i(status, "plan_amount"), opt_s(status, "plan_currency"), Some(if yearly { "yr" } else { "mo" }), true)) },
        "past_due_card": if past_due { json!({
            "title": "Your payment didn’t go through",
            "subtitle": "Your card was declined for the last renewal.",
            "body": "Pro stays active while the charge is retried automatically over the next few days. If every retry fails, your account drops to the free tier — your messages, keys, and encrypted backups are not affected either way. The usual causes are an expired card, insufficient funds, or a bank block on online payments.",
        }) } else { Value::Null },
        "founder": if neutral { founder_panel_neutral(status) } else { founder_panel(status) },
        "cta": cta, "url": url, "actions": !neutral,
        "perks": [
            { "perk": "HD video calls + screen sharing", "free": "free: audio calls" },
            { "perk": "2 GB file uploads", "free": "free: 100 MB" },
            { "perk": "Bigger saved storage that grows with your server (100 MB to 10 GB)", "free": "free: 25 MB per server" },
        ],
        "always": "Always: unlimited E2EE messages and no ads — encryption was never the paid part",
        "entitlements": entitlements(Some(status)),
    })
}

/// Refer a friend (the `GET /billing/referral` body) → what the row shows.
pub fn referral_view(r: &Value) -> Value {
    let code = opt_s(r, "referral_code");
    let (count, max, per) = (i(r, "referrals_count").unwrap_or(0), i(r, "max_referrals").unwrap_or(5).max(1), i(r, "days_per_referral").unwrap_or(7));
    json!({
        "code": code, "link": code.map(|c| format!("https://cipherline.chat/ref/{c}")),
        "subtitle": format!("You both get +{per} trial days when they sign up with your code. Up to {max} friends."),
        "progress": format!("{count} of {max} friends referred"),
        "days_earned": count * per, "fraction": (count as f64 / max as f64).min(1.0),
        "privacy": "Anyone with this link sees your username and profile picture.",
        "share_text": code.map(|c| format!("Join me on Cipherline — private, end-to-end encrypted chat and calls: https://cipherline.chat/ref/{c}")),
    })
}

// ── trial banner / payment-failed banner / trial-ending prompt ────────────────────────────────

pub fn is_trial_banner_eligible(st: &Value) -> bool { !b(st, "is_comp") && opt_s(st, "gift_pro_until").is_none() && s(st, "subscription_status") == "trial" && s(st, "effective_status") == "active" }

/// The home banner: payment failed (up to 3 dismissals) outranks the trial countdown (last 3 days, dismissed until tomorrow).
/// `dismissed_day` = local day the trial banner was dismissed; `past_due_shows` = dismissals so far.
pub fn billing_banner(st: &Value, today: &str, dismissed_day: Option<&str>, past_due_shows: i64) -> Value {
    if s(st, "subscription_status") == "past_due" {
        if past_due_shows >= PAST_DUE_MAX_SHOWS { return Value::Null; }
        return json!({ "kind": "past_due", "tone": "danger", "title": "Your last payment failed", "body": "Update your card to keep your subscription active.", "action": "Update payment", "url": WEBSITE_ACCOUNT_URL });
    }
    if !is_trial_banner_eligible(st) { return Value::Null; }
    let days = i(st, "trial_days_left").unwrap_or(99);
    if days > 3 || dismissed_day == Some(today) { return Value::Null; }
    let price = format_plan_price(i(st, "plan_amount"), opt_s(st, "plan_currency"), Some("mo"), true);
    json!({
        "kind": "trial", "tone": if days <= 1 { "warning" } else { "info" },
        "title": if days <= 0 { "Your trial ends today".to_string() } else if days == 1 { "Your trial ends tomorrow".into() } else { format!("{days} days left in your trial") },
        "body": "Keep video, screen share and 2 GB uploads with Pro.", "price": price, "action": "Upgrade", "url": WEBSITE_ACCOUNT_URL,
    })
}

pub fn trial_prompt_stage(st: &Value) -> Option<&'static str> {
    if !is_trial_banner_eligible(st) || b(st, "has_subscription") { return None; }
    let days = i(st, "trial_days_left")?;
    if days > TRIAL_PROMPT_WINDOW_DAYS { return None; }
    Some(if days <= 1 { "last" } else { "early" })
}

/// Which stage to show right now (`"early" | "last"`) or `None`. `record` = `{early?:day,last?:day}` JSON.
/// Never twice in one local day, never the same stage twice, never while `blocked` (a call).
pub fn trial_prompt_to_show(st: &Value, record_json: Option<&str>, today: &str, blocked: bool) -> Option<&'static str> {
    if blocked { return None; }
    let stage = trial_prompt_stage(st)?;
    let rec: Value = record_json.and_then(|r| serde_json::from_str(r).ok()).unwrap_or(Value::Null);
    let day = |k: &str| rec.get(k).and_then(|x| x.as_str()).map(String::from);
    if day("early").as_deref() == Some(today) || day("last").as_deref() == Some(today) { return None; }
    if day(stage).is_some() { return None; }
    Some(stage)
}

pub fn record_trial_prompt_shown(record_json: Option<&str>, stage: &str, today: &str) -> String {
    let mut rec: Value = record_json.and_then(|r| serde_json::from_str(r).ok()).filter(|v: &Value| v.is_object()).unwrap_or_else(|| json!({}));
    let mut o = rec.as_object().cloned().unwrap_or_default();
    o.retain(|k, v| (k == "early" || k == "last") && v.is_string());
    o.insert(stage.to_string(), Value::String(today.into()));
    rec = Value::Object(o);
    rec.to_string()
}

fn ends_phrase(st: &Value, today: &str, tomorrow: &str) -> String {
    let days = i(st, "trial_days_left").unwrap_or(0).max(0);
    if days >= 2 { return format!("ends in {days} days"); }
    match opt_s(st, "trial_ends_at").and_then(|e| e.get(0..10)) {
        Some(e) if e == today => "ends today".into(),
        Some(e) if e == tomorrow => "ends tomorrow".into(),
        _ => "ends in less than a day".into(),
    }
}

pub fn trial_prompt_copy(st: &Value, today: &str, tomorrow: &str) -> Value {
    let days = i(st, "trial_days_left").unwrap_or(0).max(0);
    let founder_open = founder_offer_applies(st.get("founder"));
    let (amount, cur) = (i(st, "plan_amount"), opt_s(st, "plan_currency"));
    let bare = format_plan_price(amount, cur, None, false);
    let per_month = format_plan_price(amount, cur, Some("mo"), false);
    let ends = ends_phrase(st, today, tomorrow);
    let yearly_note = st.get("plan_prices").and_then(|p| p.get("year")).and_then(|y| Some(format_plan_price(i(y, "amount"), opt_s(y, "currency"), Some("yr"), true)))
        .filter(|_| st.get("intervals_available").and_then(|a| a.as_array()).map_or(false, |a| a.iter().any(|x| x == "year")))
        .map(|p| format!("Prefer yearly? {p}."));
    let mut out = json!({
        "title": format!("Your Pro trial {ends}"),
        "price_amount": bare, "price_suffix": "/mo + tax", "secondary_label": "Maybe later",
        "yearly_note": yearly_note,
        "footnote": "If you do nothing you move to the free plan: messages, audio calls and encrypted backups keep working.",
        "url": WEBSITE_ACCOUNT_URL,
    });
    let o = out.as_object_mut().unwrap();
    if founder_open {
        let half = s(st, "plan_currency").to_ascii_lowercase() == "usd" || cur.is_none();
        let a = amount.unwrap_or(FALLBACK_PLAN_AMOUNT_MINOR);
        let headline = if half && (a * 2 - REGULAR_PRICE_AFTER_FOUNDERS_MINOR).abs() <= 2 { "Lock in half price" } else { "Lock in your founding price" };
        o.insert("variant".into(), "founder".into());
        o.insert("eyebrow".into(), format!("Founding offer · trial {ends}").into());
        o.insert("headline".into(), headline.into());
        o.insert("qualifier".into(), "for as long as you stay subscribed".into());
        o.insert("was_price".into(), regular_after_founders(None, false).into());
        o.insert("price_note".into(), "If your subscription ever ends, so does the founding price.".into());
        o.insert("rise_note".into(), format!("After the first {FOUNDER_LIMIT_LABEL} subscribers, Pro goes up to {}.", regular_after_founders(Some("mo"), true)).into());
        o.insert("perks".into(), json!([format!("The {FOUNDER_BADGE_NAME} on your profile"), "Video calls and screen share", "2 GB uploads and bigger server storage"]));
        o.insert("primary_label".into(), format!("Lock in {per_month}").into());
    } else {
        o.insert("variant".into(), "regular".into());
        o.insert("eyebrow".into(), if days <= 1 { "Pro trial · last day".to_string() } else { format!("Pro trial · {days} days left") }.into());
        o.insert("price_note".into(), "Renews monthly until you cancel.".into());
        for k in ["rise_note", "headline", "qualifier", "was_price"] { o.insert(k.into(), Value::Null); }
        o.insert("perks".into(), json!(["Video calls and screen share", "2 GB uploads", "Bigger server storage"]));
        o.insert("primary_label".into(), format!("Keep Pro at {per_month}").into());
    }
    out
}

// ── levels ────────────────────────────────────────────────────────────────────────────────────

pub fn points_for_level(n: i64) -> i64 { if n == 1 { LEVEL_1_POINTS } else { n * n } }

/// Level progress for the profile / settings view (desktop `levelProgress.ts`).
pub fn level_progress(level: i64, points: Option<i64>) -> Value {
    let level = level.clamp(0, MAX_LEVEL);
    let max = level >= MAX_LEVEL;
    let next = if max { None } else { Some(points_for_level(level + 1)) };
    match points {
        None => json!({ "level": level, "points": null, "max": max, "next_points": next, "remaining": null,
            "fraction": level as f64 / MAX_LEVEL as f64, "line": if max { "Max level".to_string() } else { format!("Level {level} of {MAX_LEVEL}") } }),
        Some(p) if max => json!({ "level": level, "points": p, "max": true, "next_points": null, "remaining": null, "fraction": 1.0, "line": format!("Max level · {p} points") }),
        Some(p) => { let n = next.unwrap(); let shown = p.min(n - 1);
            json!({ "level": level, "points": shown, "max": false, "next_points": n, "remaining": n - shown,
                "fraction": (shown as f64 / n as f64).clamp(0.0, 1.0), "line": format!("{shown} of {n} points to level {}", level + 1) }) }
    }
}

/// What to do now that the server says the account is at `observed` (desktop `decideLevelUp`).
/// `record` = `{level, big}` JSON or `None`. Returns `{kind: none|adopt|celebrate, record?, level?, from?, variant?}`.
pub fn decide_level_up(record_json: Option<&str>, observed: i64, armed: bool) -> Value {
    if !(0..=MAX_LEVEL).contains(&observed) { return json!({ "kind": "none" }); }
    let rec = record_json.and_then(|r| serde_json::from_str::<Value>(r).ok())
        .and_then(|v| { let l = v.get("level")?.as_i64()?; (0..=MAX_LEVEL).contains(&l).then(|| (l, v.get("big").and_then(|x| x.as_bool()) == Some(true))) });
    let Some((level, big)) = rec else { return json!({ "kind": "adopt", "record": { "level": observed, "big": false } }) };
    if observed <= level { return json!({ "kind": "none" }); }
    if !armed { return json!({ "kind": "adopt", "record": { "level": observed, "big": big } }); }
    let variant = if !big && level <= 1 { "big" } else { "short" };
    json!({ "kind": "celebrate", "level": observed, "from": level, "variant": variant, "record": { "level": observed, "big": big || variant == "big" } })
}

/// The words on the celebration card (desktop `levelUpCopy`); `points` / `next_points` from `/auth/me` `profile_level`.
pub fn level_up_copy(level: i64, variant: &str, points: Option<i64>, next_points: Option<i64>) -> Value {
    let top = level >= MAX_LEVEL;
    let floor = points_for_level(level);
    let progress = match (top, points, next_points) {
        (false, Some(p), Some(n)) if n > floor && p >= floor && p < n => Some(json!({ "label": format!("{p} of {n} points to level {}", level + 1), "fraction": (p - floor) as f64 / (n - floor) as f64 })),
        _ => None,
    };
    json!({
        "eyebrow": if variant == "big" { "Your first level up" } else { "Level up" },
        "title": if top { format!("Level {level}. The top.") } else if variant == "big" { format!("Level {level}!") } else { format!("Level {level}") },
        "line": if top { "Nothing deeper than this. Every light down here is yours." } else if variant == "big" { "Every achievement and easter egg you find lights the way up." } else { "Still rising. Keep exploring." },
        "progress": progress,
        "announcement": format!("Level up! You reached profile level {level}."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trial(days: i64) -> Value { json!({ "subscription_status": "trial", "effective_status": "active", "trial_days_left": days, "plan_amount": 250, "plan_currency": "usd", "trial_ends_at": "2026-11-16T12:00:00Z" }) }

    #[test]
    fn money_and_dates() {
        assert_eq!(format_plan_price(Some(250), Some("usd"), Some("mo"), true), "$2.50/mo + tax");
        assert_eq!(format_plan_price(None, None, Some("yr"), false), "$30/yr");
        assert_eq!(format_money(150, "jpy"), "¥150");
        assert_eq!(format_billing_date(Some("2026-11-14T00:00:00Z")).as_deref(), Some("Nov 14, 2026"));
        assert_eq!(format_billing_date(Some("junk")), None);
    }

    #[test]
    fn plan_states() {
        let p = plan_view(&json!({ "subscription_status": "active", "effective_status": "active", "current_period_end": "2026-12-01T00:00:00Z", "plan_amount": 250, "plan_currency": "usd" }));
        assert_eq!(p["name"], "Cipherline Pro"); assert_eq!(p["detail"], "Renews on Dec 1, 2026"); assert_eq!(p["is_pro"], true);
        let p = plan_view(&json!({ "subscription_status": "active", "effective_status": "active", "is_comp": true }));
        assert_eq!(p["name"], "Cipherline Pro — complimentary");
        let p = plan_view(&json!({ "subscription_status": "past_due", "effective_status": "active" }));
        assert_eq!(p["chip"], "Payment failed"); assert!(p["past_due_card"].is_object());
        let p = plan_view(&json!({ "subscription_status": "expired", "effective_status": "expired", "has_subscription": true }));
        assert_eq!(p["chip"], "Pro expired"); assert_eq!(p["is_pro"], false); assert_eq!(p["cta"], "Resubscribe on cipherline.chat");
        let p = plan_view(&json!({ "subscription_status": "canceled_pending", "effective_status": "active", "current_period_end": "2026-12-01" }));
        assert_eq!(p["name"], "Pro — cancelled");
        assert_eq!(plan_view(&trial(2))["name"], "Free trial");
    }

    #[test]
    fn gifted_pro_matches_desktop() {
        let now = iso_epoch_secs("2026-11-20T00:00:00Z").unwrap();
        // A free account holding a gift (raw status 'none', effective active).
        let g = json!({ "subscription_status": "none", "effective_status": "active", "gift_pro_until": "2027-03-01T12:00:00.000Z", "plan_amount": 250, "plan_currency": "usd" });
        let p = plan_view_at(&g, false, now);
        assert_eq!(p["name"], "Cipherline Pro — gift");
        assert_eq!(p["detail"], "A friend gifted you Pro. It runs until Mar 1, 2027, with nothing to pay and nothing that renews.");
        assert_eq!(p["gift"], true); assert_eq!(p["tone"], "warm"); assert_eq!(p["is_pro"], true); assert_eq!(p["trial_live"], false);
        assert!(p["cta"].is_null() && p["url"].is_null(), "no upgrade offer until the gift's last week");
        // Last week: the upgrade offer appears (desktop canUpgrade).
        let p = plan_view_at(&g, false, iso_epoch_secs("2027-02-25T00:00:00Z").unwrap());
        assert_eq!(p["cta"], "Upgrade on cipherline.chat");
        // Gift stacked after a live trial: the gift wins, no trial countdown.
        let mut t = trial(2); t["gift_pro_until"] = json!("2027-03-01T00:00:00Z");
        let p = plan_view_at(&t, false, now);
        assert_eq!(p["name"], "Cipherline Pro — gift"); assert_eq!(p["trial_live"], false);
        assert!(!is_trial_banner_eligible(&t));
        // A paying subscriber, a comp and an expired account are not "gifted".
        for (sub, eff, comp, name) in [("active", "active", false, "Cipherline Pro"), ("active", "active", true, "Cipherline Pro — complimentary"), ("expired", "expired", false, "Free")] {
            let mut s = json!({ "subscription_status": sub, "effective_status": eff, "is_comp": comp, "gift_pro_until": "2027-03-01T00:00:00Z" });
            let p = plan_view_at(&s, false, now);
            assert_eq!(p["gift"], false, "{sub}"); assert_eq!(p["name"], name);
            s["gift_pro_until"] = Value::Null; assert_eq!(plan_view_at(&s, false, now)["gift"], false);
        }
        // Store-compliance status-only mode: gift shows, with no purchase wording or button.
        let p = plan_view_at(&g, true, iso_epoch_secs("2027-02-25T00:00:00Z").unwrap());
        assert_eq!(p["gift"], true); assert!(p["cta"].is_null());
        assert_eq!(gift_days_left("2026-11-21T00:00:00Z", now), 1);
        assert_eq!(gift_days_left("2026-11-20T00:00:01Z", now), 1);
        assert_eq!(gift_days_left("2026-11-19T00:00:00Z", now), 0);
    }

    #[test]
    fn comp_never_sees_a_countdown() {
        let mut c = trial(2); c["is_comp"] = json!(true);
        assert!(!is_trial_banner_eligible(&c));
        assert!(billing_banner(&c, "2026-11-14", None, 0).is_null());
        assert_eq!(billing_banner(&trial(2), "2026-11-14", None, 0)["title"], "2 days left in your trial");
        assert_eq!(billing_banner(&trial(1), "2026-11-14", None, 0)["tone"], "warning");
        assert!(billing_banner(&trial(5), "2026-11-14", None, 0).is_null());
        assert!(billing_banner(&trial(2), "2026-11-14", Some("2026-11-14"), 0).is_null());
        let pd = json!({ "subscription_status": "past_due", "effective_status": "active" });
        assert_eq!(billing_banner(&pd, "d", None, 2)["kind"], "past_due");
        assert!(billing_banner(&pd, "d", None, 3).is_null());
    }

    #[test]
    fn trial_prompt_rule() {
        assert_eq!(trial_prompt_to_show(&trial(3), None, "2026-11-14", false), Some("early"));
        assert_eq!(trial_prompt_to_show(&trial(1), None, "2026-11-14", false), Some("last"));
        assert_eq!(trial_prompt_to_show(&trial(4), None, "2026-11-14", false), None);
        assert_eq!(trial_prompt_to_show(&trial(3), None, "2026-11-14", true), None);   // during a call
        let rec = record_trial_prompt_shown(None, "early", "2026-11-14");
        assert_eq!(trial_prompt_to_show(&trial(1), Some(&rec), "2026-11-14", false), None);  // same day
        assert_eq!(trial_prompt_to_show(&trial(1), Some(&rec), "2026-11-15", false), Some("last"));
        assert_eq!(trial_prompt_to_show(&trial(2), Some(&rec), "2026-11-15", false), None);  // same stage twice
        let mut paid = trial(2); paid["has_subscription"] = json!(true);
        assert_eq!(trial_prompt_to_show(&paid, None, "d", false), None);
    }

    #[test]
    fn trial_prompt_copy_variants() {
        let mut t = trial(2); t["founder"] = json!({ "open": true, "member": false, "price_locked": false });
        let c = trial_prompt_copy(&t, "2026-11-14", "2026-11-15");
        assert_eq!(c["variant"], "founder"); assert_eq!(c["headline"], "Lock in half price"); assert_eq!(c["primary_label"], "Lock in $2.50/mo");
        assert!(c["rise_note"].as_str().unwrap().contains("$4.99/mo + tax"));
        let c = trial_prompt_copy(&trial(1), "2026-11-16", "2026-11-17");
        assert_eq!(c["variant"], "regular"); assert_eq!(c["title"], "Your Pro trial ends in less than a day".replace("ends in less than a day", "ends today")); assert!(c["headline"].is_null());
        t["founder"] = json!({ "open": false, "member": false });
        assert_eq!(trial_prompt_copy(&t, "a", "b")["variant"], "regular");
    }

    #[test]
    fn founder_panel_kinds() {
        let mut st = json!({ "plan_amount": 250, "plan_currency": "usd", "founder": { "open": false, "member": true, "price_locked": true } });
        assert_eq!(founder_panel(&st)["kind"], "member");
        assert_eq!(founder_panel(&st)["subtitle"], "$2.50/mo + tax · locked in while you stay subscribed");
        st["founder"] = json!({ "open": true, "member": true, "price_locked": false, "lock_ended_at": "2026-11-01" });
        assert_eq!(founder_panel(&st)["kind"], "former");
        st["founder"] = json!({ "open": true, "member": false, "price_locked": false });
        assert_eq!(founder_panel(&st)["kind"], "offer");
        st["founder"] = json!({ "open": false, "member": false });
        assert_eq!(founder_panel(&st)["kind"], "closed");
        // The older API shape: a numeric `number` and no `member` still reads as a member.
        st["founder"] = json!({ "open": true, "number": 9991, "price_locked": true, "lock_ended_at": null });
        assert_eq!(founder_panel(&st)["kind"], "member");
        st["founder"] = json!({ "open": true, "number": null, "price_locked": false });
        assert_eq!(founder_panel(&st)["kind"], "offer");
        assert!(founder_panel(&json!({})).is_null());
    }

    #[test]
    fn upgrade_prompt_for_tag() {
        let v = upgrade_prompt("tag", None).unwrap();
        assert_eq!(v["title"], "Changing your #number is a Pro feature");
    }

    #[test]
    fn upgrade_prompts_and_entitlements() {
        assert_eq!(upgrade_prompt("video", None).unwrap()["title"], "Video calling is a Pro feature");
        assert!(upgrade_prompt("servers", None).is_none());
        assert_eq!(entitlements(None)["can_publish_video"], false);
        assert_eq!(entitlements(Some(&json!({ "effective_status": "active" })))["max_upload_bytes"], PAID_TIER_MAX_UPLOAD_BYTES);
    }

    #[test]
    fn level_up_rules() {
        assert_eq!(decide_level_up(None, 3, true)["kind"], "adopt");                                          // first run: silent
        assert_eq!(decide_level_up(Some(r#"{"level":3,"big":true}"#), 3, true)["kind"], "none");
        assert_eq!(decide_level_up(Some(r#"{"level":3,"big":true}"#), 2, true)["kind"], "none");              // never on decrease
        assert_eq!(decide_level_up(Some(r#"{"level":1,"big":false}"#), 2, false)["kind"], "adopt");           // other device
        let c = decide_level_up(Some(r#"{"level":0,"big":false}"#), 1, true);
        assert_eq!(c["kind"], "celebrate"); assert_eq!(c["variant"], "big"); assert_eq!(c["record"]["big"], true);
        assert_eq!(decide_level_up(Some(r#"{"level":2,"big":false}"#), 3, true)["variant"], "short");
        assert_eq!(decide_level_up(Some("junk"), 4, true)["kind"], "adopt");
        assert_eq!(decide_level_up(None, 99, true)["kind"], "none");
    }

    #[test]
    fn level_copy_and_progress() {
        let p = level_progress(3, Some(12)); assert_eq!(p["line"], "12 of 16 points to level 4");
        assert_eq!(level_progress(10, Some(120))["line"], "Max level · 120 points");
        assert_eq!(level_progress(2, None)["line"], "Level 2 of 10");
        assert_eq!(level_up_copy(1, "big", Some(3), Some(4))["title"], "Level 1!");
        assert_eq!(level_up_copy(10, "short", None, None)["title"], "Level 10. The top.");
    }

    #[test]
    fn referral_row() {
        let r = referral_view(&json!({ "referral_code": "ABC123", "referrals_count": 2, "max_referrals": 5, "days_per_referral": 7 }));
        assert_eq!(r["link"], "https://cipherline.chat/ref/ABC123"); assert_eq!(r["days_earned"], 14); assert_eq!(r["progress"], "2 of 5 friends referred");
    }
}
