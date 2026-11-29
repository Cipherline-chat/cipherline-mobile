//! Collapsed channel categories AND sub-categories in backups / history transfers.
//!
//! Desktop (`services/backupRegistry.ts`, branch `channel-subcategories-dividers`):
//! `cipherline_category_collapsed_{uid}_<serverId>` — "Collapsed channel categories and
//! sub-categories (one map per server)" — is INCLUDED, as a JSON object `{ "<categoryId>": true }`
//! (sub-category ids share the map; ids never collide). The phone keeps the same set per server
//! in the setting `cat_collapsed.<serverId>` (comma list; `@calls` = its own Calls block, which
//! desktop has no key for: it is never exported and a restore keeps this device's).
use cl_store::rusqlite::Connection;
use serde_json::{Map, Value};

use cl_store::repo;

pub const KV_PREFIX: &str = "cipherline_category_collapsed_{uid}_";
const SETTING_PREFIX: &str = "setting:cat_collapsed.";
const CALLS: &str = "@calls";
/// A server's map is tiny; anything far beyond is not one.
pub const MAX_KV_BYTES: usize = 64 * 1024;

fn id_ok(s: &str) -> bool { !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') }

pub fn is_kv_key(k: &str) -> bool { k.strip_prefix(KV_PREFIX).is_some_and(id_ok) }

/// The ids of one setting value (comma list) without the phone-only `@calls`.
fn ids_of(raw: &str) -> Vec<&str> { raw.split(',').map(str::trim).filter(|s| id_ok(s)).collect() }

/// Every server's collapsed set as desktop `kv` entries.
pub fn export(c: &Connection) -> Map<String, Value> {
    let mut out = Map::new();
    let Ok(mut st) = c.prepare("SELECT key, value FROM meta WHERE key LIKE 'setting:cat_collapsed.%'") else { return out };
    let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else { return out };
    for (k, v) in rows.flatten() {
        let Some(sid) = k.strip_prefix(SETTING_PREFIX).filter(|s| id_ok(s)) else { continue };
        let map: Map<String, Value> = ids_of(&v).into_iter().map(|id| (id.to_owned(), Value::Bool(true))).collect();
        if map.is_empty() { continue; }
        out.insert(format!("{KV_PREFIX}{sid}"), Value::String(Value::Object(map).to_string()));
    }
    out
}

/// Apply desktop `kv` collapse maps: each carried server's set REPLACES this device's (desktop's
/// restore rule for settings), keeping the phone-only `@calls` flag. Returns how many servers.
pub fn import(c: &Connection, kv: &Map<String, Value>) -> usize {
    let mut n = 0;
    for (k, v) in kv {
        let Some(sid) = k.strip_prefix(KV_PREFIX).filter(|s| id_ok(s)) else { continue };
        let Some(raw) = v.as_str().filter(|s| s.len() <= MAX_KV_BYTES) else { continue };
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(raw) else { continue };
        let key = format!("{SETTING_PREFIX}{sid}");
        let keep_calls = repo::meta_get(c, &key).ok().flatten().is_some_and(|cur| cur.split(',').any(|x| x == CALLS));
        let mut ids: Vec<String> = m.iter().filter(|(id, on)| id_ok(id) && on.as_bool() == Some(true)).map(|(id, _)| id.clone()).collect();
        if keep_calls { ids.push(CALLS.into()); }
        ids.sort();
        let _ = if ids.is_empty() { repo::meta_delete(c, &key) } else { repo::meta_set(c, &key, &ids.join(",")) };
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
        c
    }

    #[test]
    fn round_trips_desktop_maps_and_keeps_the_phone_only_calls_flag() {
        let c = db();
        repo::meta_set(&c, "setting:cat_collapsed.s1", "@calls,catA,subB").unwrap();
        repo::meta_set(&c, "setting:cat_collapsed.s2", "@calls").unwrap();
        let kv = export(&c);
        assert_eq!(kv.len(), 1, "a server with only @calls exports nothing");
        let m: Value = serde_json::from_str(kv["cipherline_category_collapsed_{uid}_s1"].as_str().unwrap()).unwrap();
        assert_eq!(m, serde_json::json!({ "catA": true, "subB": true }));

        // A desktop map (false entries ignored) replaces the set, @calls survives.
        let mut inc = Map::new();
        inc.insert("cipherline_category_collapsed_{uid}_s1".into(), Value::String(r#"{"x":true,"catA":false}"#.into()));
        inc.insert("cipherline_category_collapsed_{uid}_s3".into(), Value::String(r#"{"y":true}"#.into()));
        inc.insert("cipherline_category_collapsed_{uid}_bad id".into(), Value::String(r#"{"z":true}"#.into()));
        inc.insert("cipherline_server_rail_layout_{uid}".into(), Value::String("{}".into()));
        assert_eq!(import(&c, &inc), 2);
        assert_eq!(repo::meta_get(&c, "setting:cat_collapsed.s1").unwrap().as_deref(), Some("@calls,x"));
        assert_eq!(repo::meta_get(&c, "setting:cat_collapsed.s3").unwrap().as_deref(), Some("y"));
        assert!(is_kv_key("cipherline_category_collapsed_{uid}_abc-1") && !is_kv_key("cipherline_category_collapsed_{uid}_") && !is_kv_key("cipherline_srv_channels_{uid}_x"));
    }
}
