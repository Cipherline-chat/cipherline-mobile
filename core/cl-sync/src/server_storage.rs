//! Server Settings → Storage (desktop `ServerStoragePanel` + `ServerStorageGracePanel` +
//! `utils/serverStorageCopy.ts`): the quota meter, the tier ladder, the saves/emoji split, the
//! per-channel breakdown, and the grace card (same words and buttons as the banner, laid out for a
//! page). The API enforces every limit; this only explains it.
use cl_net::reqwest::Method;
use serde_json::Value;

use crate::engine::Engine;
use crate::server_life::{days_left_label, format_bytes, format_date, storage_banner, StorageStatus, FREE_STORAGE_BYTES, GRACE_DAYS};
use crate::{Result, SyncError};

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;

/// `packages/shared/storage-tiers.ts` `STORAGE_TIERS`.
pub const TIERS: [(u64, u64, u64, &str); 6] = [
    (1, 100, 100 * MB, "1–100 members"),
    (101, 500, 500 * MB, "101–500 members"),
    (501, 1000, GB, "501–1k members"),
    (1001, 5000, 2 * GB, "1k–5k members"),
    (5001, 10000, 5 * GB, "5k–10k members"),
    (10001, u64::MAX, 10 * GB, "10k+ members"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct TierView {
    pub label: String,
    pub quota: String,
    pub current: bool,
    pub unlocked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChannelStorageView {
    pub channel_id: String,
    pub name: String,
    pub saves_label: String,
    pub total: String,
    /// This channel's share of the whole quota, 0–100.
    pub pct: u32,
    pub messages: String,
    pub text_saves: String,
    pub attachments: String,
    pub files: String,
}

/// The grace card (`ServerStorageGraceCard`); `None` when the API says `ok`.
#[derive(Clone, Debug, PartialEq)]
pub struct GraceCard {
    pub state: String,
    /// `calm` | `amber` | `red` | `neutral` | `ok`
    pub tone: String,
    /// "12 days left" for a grace in progress.
    pub headline: String,
    pub until: String,
    pub lead: String,
    pub text: String,
    /// "40 MB used · 25 MB free limit · 15 MB over" when over the free target.
    pub usage_line: String,
    /// Share of the usage that fits in the free target, 0–100 (bar fill).
    pub fit_pct: u32,
    pub actions: Vec<String>,
    pub no_pro_members: bool,
    pub can_free_space: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StorageDetail {
    pub used: String,
    pub limit: String,
    pub pct: u32,
    pub fill: String,
    pub tier_label: String,
    pub flat_plan: bool,
    pub tier_note: String,
    pub member_count: u64,
    pub tiers: Vec<TierView>,
    /// "Saved messages 2.0 MB · Custom emojis 14 KB (3)" parts; empty when the API omits the split.
    pub saves: String,
    pub emojis: String,
    pub has_split: bool,
    pub warning: String,
    pub channels: Vec<ChannelStorageView>,
    pub empty: bool,
    pub grace: Option<GraceCard>,
}

pub fn near_limit_message(flat: bool) -> String {
    // Store compliance (docs/store-compliance.md): no "upgrade to Pro" nudge in a phone app; desktop still says it.
    if flat { "Near the storage limit. Remove server saves or custom emojis to free up space.".into() }
    else { "Near the storage limit. Remove server saves or custom emojis, or grow your member count to unlock the next tier.".into() }
}

pub fn over_limit_message(flat: bool) -> String {
    let free = format_bytes(FREE_STORAGE_BYTES);
    if flat { format!("Over the {free} free limit. New saves and emojis are paused. Unless the owner gets Pro again, moves the server to a member with Pro, or frees space before its {GRACE_DAYS}-day grace period ends, it's trimmed back to {free}: oldest custom emojis first, then the oldest saved messages.") }
    else { "Over the storage limit. New saves and emojis are paused until space is freed; nothing already saved is removed.".into() }
}

pub fn tier_note(flat: bool) -> String {
    if flat { "The server owner is on the Free plan, so this server has a flat 25 MB of saved storage. With Cipherline Pro the owner's limit grows as the server gains members:".into() }
    else { "Quota grows automatically as your server gains members.".into() }
}

fn u(v: &Value, k: &str) -> Option<u64> { v.get(k).and_then(Value::as_u64) }
fn st(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned() }

/// Whole-number percentage, clamped to 0–100 (desktop `Math.min(100, used/limit*100)`).
fn pct_of(used: u64, limit: u64) -> f64 { if limit > 0 { (used as f64 / limit as f64 * 100.0).min(100.0) } else { 0.0 } }

pub fn grace_card(status: &StorageStatus, server_name: &str, now_ms: i64) -> Option<GraceCard> {
    let model = storage_banner(status, server_name, &[], now_ms)?;
    let days = if status.state == "grace" {
        Some(status.days_left.map(|d| d.max(0)).unwrap_or_else(|| {
            status.grace_deadline.as_deref().and_then(cl_crypto::time::parse_iso_ms).map(|t| ((t - now_ms) as f64 / 86_400_000.0).ceil().max(0.0) as i64).unwrap_or(0)
        }))
    } else { None };
    let target = FREE_STORAGE_BYTES;
    let usage = status.usage_bytes;
    let over = usage.filter(|x| *x > target).map(|x| x - target).unwrap_or(0);
    let fit_pct = match usage { Some(x) if x > 0 => ((target as f64 / x as f64) * 100.0).min(100.0).round() as u32, _ => 100 };
    let usage_line = match usage {
        Some(x) if over > 0 => format!("{} used · {} free limit · {} over", format_bytes(x), format_bytes(target), format_bytes(over)),
        _ => String::new(),
    };
    Some(GraceCard {
        state: status.state.clone(),
        tone: model.tone,
        headline: days.map(days_left_label).unwrap_or_default(),
        until: if days.is_some() { status.grace_deadline.as_deref().and_then(format_date).map(|d| format!("until {d}")).unwrap_or_default() } else { String::new() },
        lead: if days.is_none() { model.lead } else { String::new() },
        text: model.text,
        usage_line,
        fit_pct,
        actions: model.actions.into_iter().filter(|a| a != "manage_storage").collect(),
        no_pro_members: model.no_pro_members,
        can_free_space: status.audience != "member" && (status.state == "grace" || status.state == "pending"),
    })
}

/// The two sources (`/storage` and `/storage-status`) are fetched separately and can disagree for a
/// moment (the status row is re-evaluated by a sweep). A card must never contradict the meter on the
/// same page, so a "resolved" notice whose reason no longer matches the meter is dropped: "back under
/// the limit" while the meter is over it, "you have Pro again" while the plan is the free 25 MB.
pub fn reconcile_grace(grace: Option<GraceCard>, status: Option<&StorageStatus>, used: u64, limit: u64, flat_plan: bool) -> Option<GraceCard> {
    let g = grace?;
    if g.state != "resolved" { return Some(g); }
    let reason = status.and_then(|s| s.resolved_reason.as_deref()).unwrap_or("");
    let over = limit > 0 && used > limit;
    let contradicts = (reason == "under_limit" && (over || used > FREE_STORAGE_BYTES))
        || ((reason == "owner_pro" || reason == "transfer_pro") && flat_plan);
    if contradicts { None } else { Some(g) }
}

/// Compose the page model from `GET /storage` and `GET /storage/channels`.
pub fn build_detail(quota: &Value, channels: &Value, grace: Option<GraceCard>) -> Option<StorageDetail> {
    let used = u(quota, "used_bytes")?;
    let limit = u(quota, "limit_bytes")?;
    let members = u(quota, "member_count").unwrap_or(0);
    let flat = quota.get("storage_plan").and_then(Value::as_str) == Some("flat25");
    let pct = pct_of(used, limit);
    let fill = if pct >= 90.0 { "red" } else if pct >= 50.0 { "amber" } else { "lume" };
    let over = limit > 0 && used > limit;
    let emoji_bytes = u(quota, "emoji_bytes");
    let has_split = emoji_bytes.is_some();
    let saves_b = u(quota, "saves_bytes").unwrap_or_else(|| used.saturating_sub(emoji_bytes.unwrap_or(0)));
    let rows: Vec<ChannelStorageView> = channels.get("channels").and_then(Value::as_array).map(|a| a.iter().map(|c| {
        let total = u(c, "total_bytes").unwrap_or(0);
        let att = u(c, "attachment_bytes").unwrap_or(0);
        let saves = u(c, "save_count").unwrap_or(0);
        let files = u(c, "attachment_count").unwrap_or(0);
        ChannelStorageView {
            channel_id: st(c, "channel_id"),
            name: st(c, "channel_name"),
            saves_label: format!("{saves} {}", if saves == 1 { "save" } else { "saves" }),
            total: format_bytes(total),
            pct: pct_of(total, limit).round() as u32,
            messages: format_bytes(total.saturating_sub(att)),
            text_saves: format!("{} text saves", saves.saturating_sub(files)),
            attachments: format_bytes(att),
            files: format!("{files} file{}", if files == 1 { "" } else { "s" }),
        }
    }).collect()).unwrap_or_default();
    Some(StorageDetail {
        used: format_bytes(used),
        limit: format_bytes(limit),
        pct: pct.round() as u32,
        fill: fill.into(),
        tier_label: st(quota, "tier_label"),
        flat_plan: flat,
        tier_note: tier_note(flat),
        member_count: members,
        tiers: TIERS.iter().map(|(lo, hi, bytes, label)| TierView {
            label: (*label).into(), quota: format_bytes(*bytes),
            current: !flat && members >= *lo && members <= *hi,
            unlocked: !flat && members >= *lo,
        }).collect(),
        saves: format_bytes(saves_b),
        emojis: emoji_bytes.map(|b| format!("{}{}", format_bytes(b), u(quota, "emoji_count").map(|c| format!(" ({c})")).unwrap_or_default())).unwrap_or_default(),
        has_split,
        warning: if pct >= 90.0 { if over { over_limit_message(flat) } else { near_limit_message(flat) } } else { String::new() },
        empty: rows.is_empty() && used == 0,
        channels: rows,
        grace,
    })
}

impl Engine {
    /// Everything the Storage tab shows. The grace status is best effort (a 429 or an older API
    /// just hides the card).
    pub async fn server_storage_detail(&self, server_id: &str) -> Result<StorageDetail> {
        let q: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/storage"), None::<&()>, true).await
            .map_err(|e| SyncError::State(crate::server_life::api_message(&e)))?;
        let ch: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/storage/channels"), None::<&()>, true).await.unwrap_or(Value::Null);
        let name = self.servers().and_then(|s| s.into_iter().find(|x| x.server_id == server_id)).map(|s| s.name).unwrap_or_default();
        let status = match self.refresh_storage_status(server_id).await { Ok(s) => Some(s), Err(_) => self.storage_status_cached(server_id) };
        let grace = status.as_ref().and_then(|s| grace_card(s, &name, cl_net::api::now_ms()));
        let (used, limit) = (u(&q, "used_bytes").unwrap_or(0), u(&q, "limit_bytes").unwrap_or(0));
        let flat = q.get("storage_plan").and_then(Value::as_str) == Some("flat25");
        let grace = reconcile_grace(grace, status.as_ref(), used, limit, flat);
        build_detail(&q, &ch, grace).ok_or_else(|| SyncError::State("Storage unavailable".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn meter_flat_plan_over_limit() {
        let q = json!({"used_bytes": 27_000_000u64, "limit_bytes": 26_214_400u64, "member_count": 3, "tier_label": "Free", "storage_plan": "flat25", "emoji_bytes": 2048, "emoji_count": 2, "saves_bytes": 26_997_952u64});
        let d = build_detail(&q, &json!({"channels": []}), None).unwrap();
        assert_eq!(d.pct, 100);
        assert_eq!(d.fill, "red");
        assert!(d.warning.starts_with("Over the 25 MB free limit"));
        assert!(d.tiers.iter().all(|t| !t.current && !t.unlocked), "no ladder tier on the flat plan");
        assert_eq!(d.emojis, "2 KB (2)");
    }

    #[test]
    fn ladder_marks_current_tier_and_near_warning() {
        let q = json!({"used_bytes": 95u64 * MB, "limit_bytes": 100u64 * MB, "member_count": 150, "tier_label": "101–500 members"});
        let d = build_detail(&q, &json!({}), None).unwrap();
        assert_eq!(d.pct, 95);
        assert!(d.warning.starts_with("Near the storage limit. Remove server saves or custom emojis, or grow"));
        let cur: Vec<_> = d.tiers.iter().filter(|t| t.current).map(|t| t.label.as_str()).collect();
        assert_eq!(cur, ["101–500 members"]);
        assert_eq!(d.tiers.iter().filter(|t| t.unlocked).count(), 2);
        assert!(!d.has_split);
        assert_eq!(d.saves, "95 MB");
    }

    #[test]
    fn channel_rows_split_messages_and_attachments() {
        let q = json!({"used_bytes": 3_000_000u64, "limit_bytes": 100u64 * MB, "member_count": 2, "tier_label": "x"});
        let c = json!({"channels": [{"channel_id": "c1", "channel_name": "general", "kind": "text", "save_count": 3, "total_bytes": 3_000_000u64, "attachment_bytes": 2_000_000u64, "attachment_count": 1}]});
        let d = build_detail(&q, &c, None).unwrap();
        let r = &d.channels[0];
        assert_eq!((r.saves_label.as_str(), r.text_saves.as_str(), r.files.as_str()), ("3 saves", "2 text saves", "1 file"));
        assert_eq!(r.messages, "977 KB");
        assert!(!d.empty);
    }

    #[test]
    fn grace_card_counts_down_and_shows_overage() {
        let s = StorageStatus { server_id: "s".into(), audience: "owner".into(), state: "grace".into(), usage_bytes: Some(40 * MB), limit_bytes: Some(25 * MB), days_left: Some(12), notice_id: Some("n".into()), grace_deadline: Some("2026-12-01T00:00:00.000Z".into()), pro_member_count: Some(0), ..Default::default() };
        let g = grace_card(&s, "Lab", 0).unwrap();
        assert_eq!(g.headline, "12 days left");
        assert_eq!(g.until, "until Dec 1, 2026");
        assert_eq!(g.usage_line, "40 MB used · 25 MB free limit · 15 MB over");
        assert_eq!(g.fit_pct, 63);
        assert_eq!(g.tone, "amber");
        assert!(g.no_pro_members && g.can_free_space && g.actions == ["transfer", "resubscribe"]);
    }

    #[test]
    fn resolved_card_never_contradicts_the_meter() {
        let st = |r: &str| StorageStatus { audience: "owner".into(), state: "resolved".into(), resolved_reason: Some(r.into()), notice_id: Some("n".into()), ..Default::default() };
        let card = |r: &str| grace_card(&st(r), "L", 0);
        assert!(reconcile_grace(card("under_limit"), Some(&st("under_limit")), 40 * MB, 25 * MB, true).is_none(), "over the limit: no 'back under'");
        assert!(reconcile_grace(card("under_limit"), Some(&st("under_limit")), 10 * MB, 25 * MB, true).is_some());
        assert!(reconcile_grace(card("owner_pro"), Some(&st("owner_pro")), 1, 25 * MB, true).is_none(), "free plan: no 'you have Pro'");
        assert!(reconcile_grace(card("owner_pro"), Some(&st("owner_pro")), 1, 100 * MB, false).is_some());
    }

    #[test]
    fn ok_status_has_no_card_and_member_cannot_free_space() {
        assert!(grace_card(&StorageStatus { state: "ok".into(), notice_id: Some("n".into()), ..Default::default() }, "L", 0).is_none());
        let m = StorageStatus { audience: "member".into(), state: "grace".into(), notice_id: Some("n".into()), days_left: Some(2), ..Default::default() };
        let g = grace_card(&m, "L", 0).unwrap();
        assert!(!g.can_free_space);
        assert_eq!(g.tone, "neutral");
    }
}
