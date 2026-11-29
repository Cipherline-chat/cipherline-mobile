//! Own-device ledger (desktop `utils/ownDeviceLedger.ts`, the ghost-device fix). A pure port: the
//! install's memory of which devices belong to the signed-in account. First COMPLETE listing is
//! the trust-on-first-use baseline; a device id never seen after that is `pending` and raises the
//! alarm; a changed key for a known id is REPORTED, never adopted. See desktop docs/ghost-device.md.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const MAX_OWN_DEVICES: usize = 64;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status { Baseline, Confirmed, Pending, Rejected }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub pub_b64: String,
    pub status: Status,
    pub first_seen: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Ledger {
    pub v: u8,
    pub created_at: i64,
    pub devices: BTreeMap<String, Record>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed { pub device_id: String, pub pub_b64: String }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfId { pub device_id: String, pub pub_b64: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind { New, RejectedStillListed, KeyChanged }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert { pub device_id: String, pub pub_b64: String, pub kind: AlertKind, pub first_seen: i64, pub gone: bool }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Derived { pub alerts: Vec<Alert>, pub self_key_mismatch: bool, pub unreviewed_baseline: Vec<String> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetVerdict { Ok, Unconfirmed, OwnKeyChanged, SelfMissing, SelfKeyMismatch }

fn clean(rows: &[Listed]) -> Vec<Listed> {
    let mut seen = std::collections::HashSet::new();
    rows.iter().filter(|r| !r.device_id.is_empty() && !r.pub_b64.is_empty() && seen.insert(r.device_id.clone())).cloned().collect()
}

/// Fold one listing into the ledger. `complete` = the full own listing (only that may CREATE it).
pub fn apply_observation(ledger: Option<&Ledger>, me: &SelfId, rows_in: &[Listed], complete: bool, now: i64) -> Option<Ledger> {
    let rows = clean(rows_in);
    if me.device_id.is_empty() || me.pub_b64.is_empty() { return ledger.cloned(); }
    let mut next = match ledger {
        None => {
            if !complete { return None; }
            let mut l = Ledger { v: 1, created_at: now, devices: BTreeMap::new() };
            for r in &rows {
                if r.device_id == me.device_id { continue; }
                if l.devices.len() >= MAX_OWN_DEVICES { break; }
                l.devices.insert(r.device_id.clone(), Record { pub_b64: r.pub_b64.clone(), status: Status::Baseline, first_seen: now, reviewed: Some(false), gone_at: None });
            }
            l
        }
        Some(cur) => {
            let mut l = cur.clone();
            for r in &rows {
                if r.device_id == me.device_id { continue; }
                if let Some(rec) = l.devices.get_mut(&r.device_id) { rec.gone_at = None; continue; }
                if l.devices.len() >= MAX_OWN_DEVICES { continue; }
                l.devices.insert(r.device_id.clone(), Record { pub_b64: r.pub_b64.clone(), status: Status::Pending, first_seen: now, reviewed: None, gone_at: None });
            }
            l
        }
    };
    match next.devices.get_mut(&me.device_id) {
        None => { next.devices.insert(me.device_id.clone(), Record { pub_b64: me.pub_b64.clone(), status: Status::Confirmed, first_seen: now, reviewed: None, gone_at: None }); }
        Some(s) => { s.pub_b64 = me.pub_b64.clone(); s.status = Status::Confirmed; s.gone_at = None; s.reviewed = None; }
    }
    if complete {
        let listed: std::collections::HashSet<&str> = rows.iter().map(|r| r.device_id.as_str()).collect();
        for (id, rec) in next.devices.iter_mut() {
            if *id == me.device_id || listed.contains(id.as_str()) { continue; }
            if rec.gone_at.is_none() { rec.gone_at = Some(now); }
        }
    }
    Some(next)
}

/// May "your code" be shown over this listing? (desktop `assessOwnDeviceSet`)
pub fn assess(ledger: Option<&Ledger>, rows_in: &[Listed], me: &SelfId) -> SetVerdict {
    let rows = clean(rows_in);
    if let Some(sr) = rows.iter().find(|r| r.device_id == me.device_id) {
        if sr.pub_b64 != me.pub_b64 { return SetVerdict::SelfKeyMismatch; }
    }
    for r in rows.iter().filter(|r| r.device_id != me.device_id) {
        if let Some(rec) = ledger.and_then(|l| l.devices.get(&r.device_id)) {
            if rec.pub_b64 != r.pub_b64 { return SetVerdict::OwnKeyChanged; }
        }
    }
    if !rows.iter().any(|r| r.device_id == me.device_id) { return SetVerdict::SelfMissing; }
    let unconfirmed = rows.iter().filter(|r| r.device_id != me.device_id).any(|r| {
        !matches!(ledger.and_then(|l| l.devices.get(&r.device_id)).map(|x| x.status), Some(Status::Baseline | Status::Confirmed))
    });
    if unconfirmed { SetVerdict::Unconfirmed } else { SetVerdict::Ok }
}

pub fn confirm(l: &Ledger, id: &str, pub_b64: &str, now: i64) -> Ledger {
    let mut n = l.clone();
    let first = n.devices.get(id).map_or(now, |p| p.first_seen);
    n.devices.insert(id.into(), Record { pub_b64: pub_b64.into(), status: Status::Confirmed, first_seen: first, reviewed: None, gone_at: None });
    n
}

pub fn reject(l: &Ledger, id: &str, pub_b64: &str, now: i64) -> Ledger {
    let mut n = l.clone();
    let prev = n.devices.get(id).cloned();
    n.devices.insert(id.into(), Record {
        pub_b64: prev.as_ref().map_or(pub_b64.into(), |p| p.pub_b64.clone()), status: Status::Rejected,
        first_seen: prev.as_ref().map_or(now, |p| p.first_seen), reviewed: None, gone_at: prev.and_then(|p| p.gone_at),
    });
    n
}

pub fn mark_reviewed(l: &Ledger) -> Ledger {
    let mut n = l.clone();
    for r in n.devices.values_mut() { if r.status == Status::Baseline { r.reviewed = Some(true); } }
    n
}

pub fn derive(ledger: Option<&Ledger>, me: &SelfId, latest: &[Listed]) -> Derived {
    let Some(l) = ledger else { return Derived::default() };
    let rows = clean(latest);
    let listed: BTreeMap<&str, &str> = rows.iter().map(|r| (r.device_id.as_str(), r.pub_b64.as_str())).collect();
    let mut d = Derived::default();
    for (id, rec) in &l.devices {
        if *id == me.device_id { continue; }
        let gone = rec.gone_at.is_some() && !listed.contains_key(id.as_str());
        let served = listed.get(id.as_str());
        if let Some(s) = served.filter(|s| **s != rec.pub_b64) {
            d.alerts.push(Alert { device_id: id.clone(), pub_b64: (*s).into(), kind: AlertKind::KeyChanged, first_seen: rec.first_seen, gone: false });
        } else if rec.status == Status::Pending {
            d.alerts.push(Alert { device_id: id.clone(), pub_b64: rec.pub_b64.clone(), kind: AlertKind::New, first_seen: rec.first_seen, gone });
        } else if rec.status == Status::Rejected && !gone {
            d.alerts.push(Alert { device_id: id.clone(), pub_b64: rec.pub_b64.clone(), kind: AlertKind::RejectedStillListed, first_seen: rec.first_seen, gone });
        } else if rec.status == Status::Baseline && rec.reviewed != Some(true) && !gone {
            d.unreviewed_baseline.push(id.clone());
        }
    }
    d.alerts.sort_by_key(|a| a.first_seen);
    d.self_key_mismatch = listed.get(me.device_id.as_str()).is_some_and(|s| *s != me.pub_b64);
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(i: &str, p: &str) -> Listed { Listed { device_id: i.into(), pub_b64: p.into() } }
    fn me() -> SelfId { SelfId { device_id: "me".into(), pub_b64: "PM".into() } }

    #[test]
    fn partial_listing_never_creates_the_ledger() {
        assert!(apply_observation(None, &me(), &[row("a", "PA")], false, 1).is_none());
    }

    #[test]
    fn first_complete_listing_is_baseline_then_new_device_is_pending_alarm() {
        let l = apply_observation(None, &me(), &[row("me", "PM"), row("a", "PA")], true, 10).unwrap();
        assert_eq!(l.devices["a"].status, Status::Baseline);
        assert_eq!(derive(Some(&l), &me(), &[row("me", "PM"), row("a", "PA")]).unreviewed_baseline, vec!["a"]);
        let rows = [row("me", "PM"), row("a", "PA"), row("ghost", "PG")];
        let l2 = apply_observation(Some(&l), &me(), &rows, true, 20).unwrap();
        assert_eq!(l2.devices["ghost"].status, Status::Pending);
        let d = derive(Some(&l2), &me(), &rows);
        assert_eq!(d.alerts.len(), 1);
        assert_eq!(d.alerts[0].kind, AlertKind::New);
        assert_eq!(assess(Some(&l2), &rows, &me()), SetVerdict::Unconfirmed);
        let l3 = confirm(&l2, "ghost", "PG", 30);
        assert_eq!(assess(Some(&l3), &rows, &me()), SetVerdict::Ok);
        assert!(derive(Some(&l3), &me(), &rows).alerts.is_empty());
    }

    #[test]
    fn a_changed_key_is_reported_never_adopted() {
        let l = apply_observation(None, &me(), &[row("me", "PM"), row("a", "PA")], true, 1).unwrap();
        let rows = [row("me", "PM"), row("a", "EVIL")];
        let l2 = apply_observation(Some(&l), &me(), &rows, true, 2).unwrap();
        assert_eq!(l2.devices["a"].pub_b64, "PA");
        assert_eq!(derive(Some(&l2), &me(), &rows).alerts[0].kind, AlertKind::KeyChanged);
        assert_eq!(assess(Some(&l2), &rows, &me()), SetVerdict::OwnKeyChanged);
    }

    #[test]
    fn rejected_still_listed_stays_an_alarm_and_self_key_mismatch_detected() {
        let l = apply_observation(None, &me(), &[row("me", "PM")], true, 1).unwrap();
        let rows = [row("me", "PM"), row("x", "PX")];
        let l = apply_observation(Some(&l), &me(), &rows, true, 2).unwrap();
        let l = reject(&l, "x", "PX", 3);
        assert_eq!(derive(Some(&l), &me(), &rows).alerts[0].kind, AlertKind::RejectedStillListed);
        let bad = [row("me", "OTHER")];
        assert_eq!(assess(Some(&l), &bad, &me()), SetVerdict::SelfKeyMismatch);
        assert!(derive(Some(&l), &me(), &bad).self_key_mismatch);
    }
}
