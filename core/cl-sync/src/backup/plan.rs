//! What goes INTO the backup — desktop `backupRecords.ts` `splitVaultForRecords` / `monthBucket` /
//! `specsFromVault` / `fingerprintFromSpecs`.
//!
//! Messages are bucketed by calendar month so an in-place update only rewrites the month that
//! changed; the fingerprint is SHA-256 over every record's `id\thash` line (sorted), so an
//! unchanged vault skips the whole run.
use std::collections::BTreeMap;

use cl_crypto::backup_container::sha256_hex;
use cl_crypto::time::parse_iso_ms;
use serde_json::{Map, Value};

use super::{BackupError, Result};

/// Vault keys that never ride in `meta` (they become their own records, or are transfer-only).
const NOT_META: [&str; 5] = ["history", "channelHistory", "gifFiles", "attachmentBlobs", "transferMeta"];

/// Where a record's bytes come from: JSON built in memory, or a file on disk (a blob —
/// attachments can be large, so they are read only when a record is actually written).
pub enum Source {
    Bytes(Vec<u8>),
    File(std::path::PathBuf),
}

pub struct Spec {
    pub id: String,
    pub source: Source,
    pub hash: String,
}

impl Spec {
    /// The record's bytes; `None` when a blob's file is gone or unreadable (left out, as desktop
    /// does for an unavailable record).
    pub fn load(&self) -> Option<std::borrow::Cow<'_, [u8]>> {
        match &self.source {
            Source::Bytes(b) => Some(std::borrow::Cow::Borrowed(b)),
            Source::File(p) => std::fs::read(p).ok().filter(|b| !b.is_empty()).map(std::borrow::Cow::Owned),
        }
    }
}

pub struct Plan {
    pub user_id: String,
    pub fingerprint: String,
    pub specs: Vec<Spec>,
    /// Attachment ids referenced by the history rows, with the declared size (0 = unknown) —
    /// desktop `collectAttachmentRefs`. Sorted, unique.
    pub attachments: Vec<(String, i64)>,
}

fn spec(id: String, value: &Value) -> Spec {
    let bytes = serde_json::to_vec(value).expect("a Value serialises");
    let hash = sha256_hex(&bytes);
    Spec { id, source: Source::Bytes(bytes), hash }
}

/// Days since 1970-01-01 → (year, month) in the proleptic Gregorian calendar (Hinnant).
fn year_month(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m)
}

/// `YYYY-MM` (UTC) from whichever timestamp field a row has; `na` when it has none.
pub fn month_bucket(row: &Value) -> String {
    let t = ["timestamp", "sent_at", "created_at"].iter().find_map(|k| row.get(*k).filter(|v| !v.is_null()));
    let ms = match t {
        Some(Value::Number(n)) => n.as_f64().map(|f| f as i64),
        Some(Value::String(s)) => parse_iso_ms(s),
        _ => None,
    };
    match ms {
        Some(ms) => {
            let (y, m) = year_month(ms.div_euclid(86_400_000));
            format!("{y:04}-{m:02}")
        }
        None => "na".into(),
    }
}

fn bucket(rows: &[Value]) -> BTreeMap<String, Vec<Value>> {
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for r in rows {
        out.entry(month_bucket(r)).or_default().push(r.clone());
    }
    out
}

pub fn fingerprint(specs: &[Spec]) -> String {
    let mut lines: Vec<String> = specs.iter().map(|s| format!("{}\t{}", s.id, s.hash)).collect();
    lines.sort();
    sha256_hex(lines.join("\n").as_bytes())
}

impl Plan {
    /// Add blob records (`gif:` / `emoji:` / `att:` / `sound:`): immutable per id, so unchanged ones
    /// are carried by reference and never re-read. Re-fingerprints.
    pub fn add_blobs(&mut self, blobs: Vec<(String, std::path::PathBuf)>) {
        for (id, path) in blobs {
            self.specs.push(Spec { id, source: Source::File(path), hash: cl_crypto::backup_container::IMMUTABLE_HASH.into() });
        }
        self.fingerprint = fingerprint(&self.specs);
    }
}

/// Split a vault payload (`history_vault::export_vault`'s plaintext, or any desktop vault) into
/// record specs. `extra_meta` (a JSON object, or empty) is merged into `meta` — desktop-shaped
/// settings the platform wants to carry (`userStatus`, …).
pub fn plan_from_vault(vault: &[u8], user_id: &str, extra_meta: Option<&str>) -> Result<Plan> {
    let parsed: Value = serde_json::from_slice(vault).map_err(|e| BackupError::Other(format!("the history could not be read: {e}")))?;
    let Value::Object(mut all) = parsed else {
        return Err(BackupError::Other("the history is not a vault".into()));
    };
    let history = all.get("history").cloned();
    let channel_history = all.get("channelHistory").cloned();
    for k in NOT_META {
        all.remove(k);
    }
    if let Some(extra) = extra_meta.filter(|e| !e.trim().is_empty()) {
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(extra) {
            for (k, v) in m {
                if !NOT_META.contains(&k.as_str()) && k != "userId" {
                    all.insert(k, v);
                }
            }
        }
    }
    all.insert("userId".into(), user_id.into());
    let mut specs = vec![spec("meta".into(), &Value::Object(all))];
    let mut atts: BTreeMap<String, i64> = BTreeMap::new();
    for (prefix, map) in [("dm", history), ("ch", channel_history)] {
        let Some(Value::Object(threads)) = map else { continue };
        for (key, rows) in threads {
            let Value::Array(rows) = rows else { continue };
            for r in &rows {
                let Some(c) = r.get("content") else { continue };
                if let Some(id) = c.get("attachment_id").and_then(Value::as_str).filter(|i| !i.is_empty()) {
                    let size = ["size", "file_size", "byte_size"].iter().find_map(|k| c.get(*k).and_then(Value::as_i64)).unwrap_or(0);
                    atts.entry(id.to_owned()).or_insert(size);
                }
            }
            for (b, part) in bucket(&rows) {
                specs.push(spec(format!("{prefix}:{key}:{b}"), &Value::Array(part)));
            }
        }
    }
    let fp = fingerprint(&specs);
    Ok(Plan { user_id: user_id.to_owned(), fingerprint: fp, specs, attachments: atts.into_iter().collect() })
}

/// Rebuild the vault object from decoded records (desktop `applyBackupContainer`): month buckets
/// are merged back into one thread each, in chronological key order with `na` first.
pub fn merge_buckets(buckets: BTreeMap<String, BTreeMap<String, Vec<Value>>>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, by_bucket) in buckets {
        let mut order: Vec<&String> = by_bucket.keys().collect();
        order.sort_by(|a, b| match (a.as_str() == "na", b.as_str() == "na") {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        });
        let rows: Vec<Value> = order.into_iter().flat_map(|b| by_bucket[b].clone()).collect();
        out.insert(key, Value::Array(rows));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn month_buckets_at_utc_edges() {
        assert_eq!(month_bucket(&json!({"timestamp": "2026-09-30T23:59:59.000Z"})), "2026-09");
        assert_eq!(month_bucket(&json!({"timestamp": "2026-10-01T00:00:01.000Z"})), "2026-10");
        assert_eq!(month_bucket(&json!({"sent_at": "2024-02-29T12:00:00.000Z"})), "2024-02");
        assert_eq!(month_bucket(&json!({"timestamp": 1_000_000_000_000i64})), "2001-09");
        assert_eq!(month_bucket(&json!({})), "na");
        assert_eq!(month_bucket(&json!({"timestamp": "garbage"})), "na");
    }

    #[test]
    fn splits_and_fingerprints() {
        let vault = json!({
            "version": 4, "userId": "u", "deviceId": "d", "topics": [],
            "transferMeta": {"exported_at": "x"},
            "history": {"c1": [
                {"id": "a", "timestamp": "2026-09-30T23:59:59.000Z"},
                {"id": "b", "timestamp": "2026-10-01T00:00:01.000Z"},
                {"id": "c", "timestamp": "2026-10-03T00:00:01.000Z"}]},
            "channelHistory": {"k1": [{"id": "z", "timestamp": "2026-10-02T00:00:00.000Z"}]},
        });
        let bytes = serde_json::to_vec(&vault).unwrap();
        let p = plan_from_vault(&bytes, "u", None).unwrap();
        let ids: Vec<&str> = p.specs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["meta", "dm:c1:2026-09", "dm:c1:2026-10", "ch:k1:2026-10"]);
        let Source::Bytes(mb) = &p.specs[0].source else { panic!() };
        let meta: Value = serde_json::from_slice(mb).unwrap();
        assert!(meta.get("history").is_none() && meta.get("transferMeta").is_none());
        // transferMeta.exported_at changes every export; it must not move the fingerprint.
        let mut v2 = vault.clone();
        v2["transferMeta"]["exported_at"] = "y".into();
        assert_eq!(plan_from_vault(&serde_json::to_vec(&v2).unwrap(), "u", None).unwrap().fingerprint, p.fingerprint);
        // One new message changes exactly one bucket and the fingerprint.
        let mut v3 = vault.clone();
        v3["history"]["c1"].as_array_mut().unwrap().push(json!({"id": "d", "timestamp": "2026-10-09T00:00:00.000Z"}));
        let p3 = plan_from_vault(&serde_json::to_vec(&v3).unwrap(), "u", None).unwrap();
        assert_ne!(p3.fingerprint, p.fingerprint);
        let changed: Vec<&str> = p3.specs.iter().zip(&p.specs).filter(|(a, b)| a.hash != b.hash).map(|(a, _)| a.id.as_str()).collect();
        assert_eq!(changed, ["dm:c1:2026-10"]);
    }

    #[test]
    fn merge_orders_na_first_then_chronological() {
        let mut b = BTreeMap::new();
        let mut t = BTreeMap::new();
        t.insert("2026-10".to_owned(), vec![json!("oct")]);
        t.insert("na".to_owned(), vec![json!("na")]);
        t.insert("2026-09".to_owned(), vec![json!("sep")]);
        b.insert("c".to_owned(), t);
        assert_eq!(merge_buckets(b)["c"], json!(["na", "sep", "oct"]));
    }
}
