//! The server rail's layout: servers and server FOLDERS interleaved in one user-chosen order.
//! A port of desktop `components/rail/serverFolders.ts` (the pure model) and the persistence
//! rules of `useServerRailLayout.ts`. Client-owned and per account (the store is per account):
//! it never reaches the server. The JSON form is desktop's v2 (`{v:2, items:[id | {id,name,color,
//! servers}]}`), so a backup can carry it either way.
//!
//! Invariants every operation returns with (`normalize`): a server id appears at most once in
//! the whole layout; a folder holds at least two servers (one left dissolves into that server in
//! place, none is dropped); folder ids are unique. Operations never mutate their input; a no-op
//! returns an equal layout, so callers compare with `==` to skip a persist.
use serde_json::Value;

pub const FOLDER_COLORS: [&str; 5] = ["lume", "glow", "flash", "ok", "slate"];
pub const DEFAULT_FOLDER_NAME: &str = "Folder";
pub const MAX_FOLDER_NAME: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RailFolder {
    pub id: String,
    pub name: String,
    /// One of `FOLDER_COLORS`, or none.
    pub color: Option<String>,
    pub server_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RailItem {
    Server(String),
    Folder(RailFolder),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RailLayout {
    pub items: Vec<RailItem>,
}

pub fn is_folder_color(c: &str) -> bool {
    FOLDER_COLORS.contains(&c)
}

pub fn sanitize_folder_name(name: &str) -> String {
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = collapsed.chars().take(MAX_FOLDER_NAME).collect();
    let t = t.trim();
    if t.is_empty() { DEFAULT_FOLDER_NAME.to_owned() } else { t.to_owned() }
}

/// `srv:<id>` / `fld:<id>`: the key an item is addressed by.
pub fn server_key(id: &str) -> String { format!("srv:{id}") }
pub fn folder_key(id: &str) -> String { format!("fld:{id}") }

impl RailItem {
    pub fn key(&self) -> String {
        match self { RailItem::Server(id) => server_key(id), RailItem::Folder(f) => folder_key(&f.id) }
    }
}

// ── persistence form ───────────────────────────────────────────────────────────────────

/// Desktop `parseRailLayout`: a v2 object, or the legacy flat id array. Anything malformed is empty.
pub fn parse(raw: &Value) -> RailLayout {
    if let Some(arr) = raw.as_array() {
        return normalize(RailLayout { items: arr.iter().filter_map(|x| x.as_str().filter(|s| !s.is_empty())).map(|s| RailItem::Server(s.to_owned())).collect() });
    }
    let Some(items) = raw.get("items").and_then(Value::as_array) else { return RailLayout::default() };
    let mut out = Vec::new();
    for it in items {
        if let Some(s) = it.as_str() {
            if !s.is_empty() { out.push(RailItem::Server(s.to_owned())); }
            continue;
        }
        let (Some(id), Some(servers)) = (it.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()), it.get("servers").and_then(Value::as_array)) else { continue };
        out.push(RailItem::Folder(RailFolder {
            id: id.to_owned(),
            name: sanitize_folder_name(it.get("name").and_then(Value::as_str).unwrap_or("")),
            color: it.get("color").and_then(Value::as_str).filter(|c| is_folder_color(c)).map(str::to_owned),
            server_ids: servers.iter().filter_map(|x| x.as_str().filter(|s| !s.is_empty())).map(str::to_owned).collect(),
        }));
    }
    normalize(RailLayout { items: out })
}

pub fn parse_str(raw: &str) -> RailLayout {
    serde_json::from_str::<Value>(raw).map(|v| parse(&v)).unwrap_or_default()
}

/// Desktop `serializeRailLayout`, byte for byte (`JSON.stringify` key order: `v`, `items`; a folder
/// `id`, `name`, `color`, `servers`) — the own-device sync payload embeds it verbatim.
pub fn serialize(l: &RailLayout) -> String {
    let s = |x: &str| Value::String(x.to_owned()).to_string();
    let items: Vec<String> = l.items.iter().map(|it| match it {
        RailItem::Server(id) => s(id),
        RailItem::Folder(f) => format!(
            r#"{{"id":{},"name":{},"color":{},"servers":[{}]}}"#,
            s(&f.id), s(&f.name), f.color.as_deref().map(s).unwrap_or_else(|| "null".into()),
            f.server_ids.iter().map(|x| s(x)).collect::<Vec<_>>().join(","),
        ),
    }).collect();
    format!(r#"{{"v":2,"items":[{}]}}"#, items.join(","))
}

// ── queries ────────────────────────────────────────────────────────────────────────────

pub fn flatten_server_ids(l: &RailLayout) -> Vec<String> {
    let mut out = Vec::new();
    for it in &l.items {
        match it { RailItem::Server(id) => out.push(id.clone()), RailItem::Folder(f) => out.extend(f.server_ids.iter().cloned()) }
    }
    out
}

pub fn find_folder<'a>(l: &'a RailLayout, folder_id: &str) -> Option<&'a RailFolder> {
    l.items.iter().find_map(|it| match it { RailItem::Folder(f) if f.id == folder_id => Some(f), _ => None })
}

pub fn folder_of_server<'a>(l: &'a RailLayout, server_id: &str) -> Option<&'a RailFolder> {
    l.items.iter().find_map(|it| match it { RailItem::Folder(f) if f.server_ids.iter().any(|s| s == server_id) => Some(f), _ => None })
}

fn key_index(items: &[RailItem], key: &str) -> Option<usize> {
    items.iter().position(|it| it.key() == key)
}

// ── invariants ─────────────────────────────────────────────────────────────────────────

pub fn normalize(l: RailLayout) -> RailLayout {
    let mut seen_servers: Vec<String> = Vec::new();
    let mut seen_folders: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for it in l.items {
        match it {
            RailItem::Server(id) => {
                if seen_servers.contains(&id) { continue; }
                seen_servers.push(id.clone());
                out.push(RailItem::Server(id));
            }
            RailItem::Folder(f) => {
                if seen_folders.contains(&f.id) {
                    // A duplicate folder id: its servers fall out as plain servers (first claim wins).
                    for id in f.server_ids { if !seen_servers.contains(&id) { seen_servers.push(id.clone()); out.push(RailItem::Server(id)); } }
                    continue;
                }
                seen_folders.push(f.id.clone());
                let mut ids = Vec::new();
                for id in &f.server_ids { if !seen_servers.contains(id) { seen_servers.push(id.clone()); ids.push(id.clone()); } }
                match ids.len() {
                    0 => {}
                    1 => out.push(RailItem::Server(ids.remove(0))),
                    _ => out.push(RailItem::Folder(RailFolder { server_ids: ids, ..f })),
                }
            }
        }
    }
    RailLayout { items: out }
}

/// Align a saved layout to the servers that exist now: drop what's gone (a folder may dissolve),
/// append what's new at the end in API order.
pub fn reconcile(l: &RailLayout, current: &[String]) -> RailLayout {
    let mut kept = Vec::new();
    for it in &l.items {
        match it {
            RailItem::Server(id) => if current.contains(id) { kept.push(it.clone()); },
            RailItem::Folder(f) => kept.push(RailItem::Folder(RailFolder { server_ids: f.server_ids.iter().filter(|s| current.contains(s)).cloned().collect(), ..f.clone() })),
        }
    }
    let mut out = normalize(RailLayout { items: kept });
    let mut placed = flatten_server_ids(&out);
    for id in current {
        if !placed.contains(id) { placed.push(id.clone()); out.items.push(RailItem::Server(id.clone())); }
    }
    out
}

// ── operations ─────────────────────────────────────────────────────────────────────────

fn detach_server(items: Vec<RailItem>, server_id: &str) -> Vec<RailItem> {
    items.into_iter().filter_map(|it| match it {
        RailItem::Server(id) => (id != server_id).then_some(RailItem::Server(id)),
        RailItem::Folder(f) if f.server_ids.iter().any(|s| s == server_id) => {
            let ids = f.server_ids.iter().filter(|s| *s != server_id).cloned().collect();
            Some(RailItem::Folder(RailFolder { server_ids: ids, ..f }))
        }
        other => Some(other),
    }).collect()
}

fn map_folder(l: &RailLayout, folder_id: &str, f: impl Fn(&RailFolder) -> RailFolder) -> RailLayout {
    let mut hit = false;
    let items = l.items.iter().map(|it| match it {
        RailItem::Folder(x) if x.id == folder_id => { hit = true; RailItem::Folder(f(x)) }
        other => other.clone(),
    }).collect();
    if hit { normalize(RailLayout { items }) } else { l.clone() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side { Before, After }

/// Move a server (`srv:`) or folder (`fld:`) next to a top-level target (desktop `moveToRailPosition`).
pub fn move_to_position(l: &RailLayout, active_key: &str, target_key: &str, side: Side) -> RailLayout {
    if active_key == target_key { return l.clone(); }
    let (moving, rest) = if let Some(id) = active_key.strip_prefix("srv:") {
        if !flatten_server_ids(l).iter().any(|s| s == id) { return l.clone(); }
        (RailItem::Server(id.to_owned()), detach_server(l.items.clone(), id))
    } else if active_key.starts_with("fld:") {
        let Some(at) = key_index(&l.items, active_key) else { return l.clone() };
        let mut items = l.items.clone();
        let m = items.remove(at);
        (m, items)
    } else { return l.clone() };
    let Some(t) = key_index(&rest, target_key) else { return l.clone() };
    let at = if side == Side::Before { t } else { t + 1 };
    let mut items = rest;
    items.insert(at, moving);
    normalize(RailLayout { items })
}

/// Shift a top-level item up or down by `delta` places (the phone's reorder; desktop `moveRailItemBy`).
pub fn move_by(l: &RailLayout, key: &str, delta: i32) -> RailLayout {
    let Some(from) = key_index(&l.items, key) else { return l.clone() };
    let to = (from as i32 + delta).clamp(0, l.items.len() as i32 - 1) as usize;
    if to == from { return l.clone(); }
    let mut items = l.items.clone();
    let m = items.remove(from);
    items.insert(to, m);
    RailLayout { items }
}

/// Drop `dragged` onto `target` (both top-level or in folders): they become a new folder at the target's place.
pub fn create_folder(l: &RailLayout, target_id: &str, dragged_id: &str, folder_id: &str, name: &str) -> RailLayout {
    if target_id == dragged_id { return l.clone(); }
    if key_index(&l.items, &server_key(target_id)).is_none() { return l.clone(); }
    if !flatten_server_ids(l).iter().any(|s| s == dragged_id) { return l.clone(); }
    if find_folder(l, folder_id).is_some() { return l.clone(); }
    let mut items = detach_server(l.items.clone(), dragged_id);
    let Some(t) = key_index(&items, &server_key(target_id)) else { return l.clone() };
    items[t] = RailItem::Folder(RailFolder { id: folder_id.to_owned(), name: sanitize_folder_name(name), color: None, server_ids: vec![target_id.to_owned(), dragged_id.to_owned()] });
    normalize(RailLayout { items })
}

pub fn add_server_to_folder(l: &RailLayout, folder_id: &str, server_id: &str, index: Option<usize>) -> RailLayout {
    let Some(target) = find_folder(l, folder_id) else { return l.clone() };
    if !flatten_server_ids(l).iter().any(|s| s == server_id) { return l.clone(); }
    let from = target.server_ids.iter().position(|s| s == server_id);
    let mut at = index.map(|i| i.min(target.server_ids.len())).unwrap_or(target.server_ids.len());
    if let Some(f) = from { if f < at { at -= 1; } }
    let items = detach_server(l.items.clone(), server_id).into_iter().map(|it| match it {
        RailItem::Folder(mut f) if f.id == folder_id => {
            let a = at.min(f.server_ids.len());
            f.server_ids.insert(a, server_id.to_owned());
            RailItem::Folder(f)
        }
        other => other,
    }).collect();
    normalize(RailLayout { items })
}

/// Take a server out of its folder, to just after the folder.
pub fn remove_from_folder(l: &RailLayout, server_id: &str) -> RailLayout {
    let Some(f) = folder_of_server(l, server_id) else { return l.clone() };
    move_to_position(l, &server_key(server_id), &folder_key(&f.id), Side::After)
}

pub fn ungroup_folder(l: &RailLayout, folder_id: &str) -> RailLayout {
    let Some(at) = key_index(&l.items, &folder_key(folder_id)) else { return l.clone() };
    let RailItem::Folder(f) = &l.items[at] else { return l.clone() };
    let mut items: Vec<RailItem> = l.items[..at].to_vec();
    items.extend(f.server_ids.iter().map(|id| RailItem::Server(id.clone())));
    items.extend_from_slice(&l.items[at + 1..]);
    normalize(RailLayout { items })
}

pub fn rename_folder(l: &RailLayout, folder_id: &str, name: &str) -> RailLayout {
    let clean = sanitize_folder_name(name);
    map_folder(l, folder_id, |f| RailFolder { name: clean.clone(), ..f.clone() })
}

pub fn set_folder_color(l: &RailLayout, folder_id: &str, color: Option<&str>) -> RailLayout {
    let c = color.filter(|c| is_folder_color(c)).map(str::to_owned);
    map_folder(l, folder_id, |f| RailFolder { color: c.clone(), ..f.clone() })
}

/// A server left / was removed: out of the layout (a folder may dissolve).
pub fn forget_server(l: &RailLayout, server_id: &str) -> RailLayout {
    if !flatten_server_ids(l).iter().any(|s| s == server_id) { return l.clone(); }
    normalize(RailLayout { items: detach_server(l.items.clone(), server_id) })
}

/// The folder's tile badge: the summed alert counts, else one quiet dot, else none
/// (desktop `aggregateFolderBadge`). Input is `(count, quiet)` per member, 0 = no badge.
pub fn aggregate_folder_badge(badges: &[(u32, bool)]) -> Option<(u32, bool)> {
    let alert: u32 = badges.iter().filter(|(c, q)| *c > 0 && !*q).map(|(c, _)| *c).sum();
    if alert > 0 { return Some((alert, false)); }
    badges.iter().any(|(c, _)| *c > 0).then_some((1, true))
}

/// Desktop `reorderInFolder`: put `server_id` before/after `target_id` inside one folder.
pub fn reorder_in_folder(l: &RailLayout, folder_id: &str, server_id: &str, target_id: &str, side: Side) -> RailLayout {
    let Some(f) = find_folder(l, folder_id) else { return l.clone() };
    if server_id == target_id { return l.clone(); }
    let Some(t) = f.server_ids.iter().position(|s| s == target_id) else { return l.clone() };
    if !f.server_ids.iter().any(|s| s == server_id) { return l.clone(); }
    add_server_to_folder(l, folder_id, server_id, Some(if side == Side::Before { t } else { t + 1 }))
}

// ── drag-and-drop resolution (desktop `parseKey` / `canMerge` / `resolveRailDrop` / `applyRailDrop`) ──

/// A dnd key. `fsrv:` is a server tile shown INSIDE an open folder (desktop: the popover; the
/// phone: an expanded folder in the rail); `fpop:` is the open folder's own empty drop area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DndKey { Server(String), Folder(String), FolderServer(String), FolderPopover(String) }

pub fn folder_server_key(id: &str) -> String { format!("fsrv:{id}") }

pub fn parse_key(key: &str) -> Option<DndKey> {
    let (prefix, id) = key.split_once(':')?;
    if id.is_empty() { return None; }
    let id = id.to_owned();
    Some(match prefix {
        "srv" => DndKey::Server(id),
        "fld" => DndKey::Folder(id),
        "fsrv" => DndKey::FolderServer(id),
        "fpop" => DndKey::FolderPopover(id),
        _ => return None,
    })
}

/// Only a SERVER can go into a folder (folders never nest), never into the folder it is already
/// in, never onto itself.
pub fn can_merge(l: &RailLayout, active_key: &str, over_key: &str) -> bool {
    let (Some(a), Some(o)) = (parse_key(active_key), parse_key(over_key)) else { return false };
    let aid = match a { DndKey::Server(id) | DndKey::FolderServer(id) => id, _ => return false };
    match o {
        DndKey::Server(oid) => oid != aid,
        DndKey::Folder(fid) => find_folder(l, &fid).is_some_and(|f| !f.server_ids.contains(&aid)),
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropAction {
    None,
    Move { active_key: String, target_key: String, side: Side },
    CreateFolder { target_id: String, dragged_id: String },
    AddToFolder { folder_id: String, server_id: String, index: Option<usize> },
    ReorderInFolder { folder_id: String, server_id: String, target_id: String, side: Side },
}

/// Turn a finished drag into one layout operation. `merge` = the merge highlight was armed on
/// `over_key` at drop time (the dwell completed); otherwise it is a reorder by `side`.
pub fn resolve_drop(l: &RailLayout, active_key: &str, over_key: Option<&str>, side: Side, merge: bool) -> DropAction {
    let Some(over_key) = over_key else { return DropAction::None };
    if active_key == over_key { return DropAction::None; }
    let (Some(a), Some(o)) = (parse_key(active_key), parse_key(over_key)) else { return DropAction::None };
    let a_id = match &a { DndKey::Server(x) | DndKey::Folder(x) | DndKey::FolderServer(x) | DndKey::FolderPopover(x) => x.clone() };
    if merge && can_merge(l, active_key, over_key) {
        match &o {
            DndKey::Server(t) => return DropAction::CreateFolder { target_id: t.clone(), dragged_id: a_id },
            DndKey::Folder(fid) => return DropAction::AddToFolder { folder_id: fid.clone(), server_id: a_id, index: None },
            _ => {}
        }
    }
    if matches!(a, DndKey::Folder(_)) {
        return match o {
            DndKey::Server(_) | DndKey::Folder(_) => DropAction::Move { active_key: active_key.to_owned(), target_key: over_key.to_owned(), side },
            _ => DropAction::None,
        };
    }
    if matches!(a, DndKey::FolderPopover(_)) { return DropAction::None; }
    match o {
        DndKey::Server(_) | DndKey::Folder(_) => DropAction::Move { active_key: server_key(&a_id), target_key: over_key.to_owned(), side },
        DndKey::FolderServer(oid) => {
            if oid == a_id { return DropAction::None; }
            let Some(f) = folder_of_server(l, &oid) else { return DropAction::None };
            if f.server_ids.contains(&a_id) {
                return DropAction::ReorderInFolder { folder_id: f.id.clone(), server_id: a_id, target_id: oid, side };
            }
            let t = f.server_ids.iter().position(|s| *s == oid).unwrap_or(0);
            DropAction::AddToFolder { folder_id: f.id.clone(), server_id: a_id, index: Some(if side == Side::Before { t } else { t + 1 }) }
        }
        DndKey::FolderPopover(fid) => match find_folder(l, &fid) {
            Some(f) if !f.server_ids.contains(&a_id) => DropAction::AddToFolder { folder_id: f.id.clone(), server_id: a_id, index: None },
            _ => DropAction::None,
        },
    }
}

pub fn apply_drop(l: &RailLayout, action: &DropAction, new_folder_id: impl FnOnce() -> String) -> RailLayout {
    match action {
        DropAction::None => l.clone(),
        DropAction::Move { active_key, target_key, side } => move_to_position(l, active_key, target_key, *side),
        DropAction::CreateFolder { target_id, dragged_id } => create_folder(l, target_id, dragged_id, &new_folder_id(), DEFAULT_FOLDER_NAME),
        DropAction::AddToFolder { folder_id, server_id, index } => add_server_to_folder(l, folder_id, server_id, *index),
        DropAction::ReorderInFolder { folder_id, server_id, target_id, side } => reorder_in_folder(l, folder_id, server_id, target_id, *side),
    }
}

// ── the backup / device-transfer `kv` form (desktop `backupRegistry.ts` + `useServerRailLayout.ts`) ──

/// The v2 layout, per account, portable form (`{uid}` stands for the account).
pub const KV_LAYOUT: &str = "cipherline_server_rail_layout_{uid}";
/// The legacy flat order, still written alongside v2 as the flattened order.
pub const KV_ORDER: &str = "cipherline_server_rail_order_{uid}";

fn kv_get<'a>(kv: &'a serde_json::Map<String, Value>, portable: &str, me: &str) -> Option<&'a str> {
    kv.get(portable).or_else(|| kv.get(&portable.replace("{uid}", me))).and_then(Value::as_str)
}

/// Whether a `kv` key is one of the two rail records (portable or literal form).
pub fn is_rail_kv_key(key: &str) -> bool {
    key.starts_with("cipherline_server_rail_layout_") || key.starts_with("cipherline_server_rail_order_")
}

/// What restoring a desktop `kv` map does to the rail, `None` = leave the local layout alone.
/// Desktop: `applyIncludedKv` writes both strings verbatim (replace, no merger), then
/// `dropShadowingRailLayout` drops a local v2 record when the backup has only the legacy order,
/// and `loadRailLayout` reads v2 (falling back to the legacy order when v2 is not JSON).
pub fn from_kv(kv: &serde_json::Map<String, Value>, me: &str) -> Option<RailLayout> {
    let layout = kv_get(kv, KV_LAYOUT, me);
    let order = kv_get(kv, KV_ORDER, me);
    if let Some(raw) = layout {
        if let Ok(v) = serde_json::from_str::<Value>(raw) { return Some(parse(&v)); }
    }
    let raw = order?;
    serde_json::from_str::<Value>(raw).ok().map(|v| parse(&v))
}

/// The two `kv` entries desktop writes for a layout (portable keys, JSON-text values).
pub fn to_kv(l: &RailLayout) -> [(String, Value); 2] {
    [
        (KV_LAYOUT.to_owned(), Value::String(serialize(l))),
        (KV_ORDER.to_owned(), Value::String(Value::from(flatten_server_ids(l)).to_string())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str) -> RailItem { RailItem::Server(id.into()) }
    fn f(id: &str, ids: &[&str]) -> RailItem { RailItem::Folder(RailFolder { id: id.into(), name: "Folder".into(), color: None, server_ids: ids.iter().map(|x| x.to_string()).collect() }) }
    fn l(items: Vec<RailItem>) -> RailLayout { RailLayout { items } }

    #[test]
    fn normalize_enforces_invariants() {
        // duplicate server, one-server folder dissolves, empty folder dropped
        let n = normalize(l(vec![s("a"), s("a"), f("x", &["b"]), f("y", &[]), f("z", &["c", "a", "d"])]));
        assert_eq!(n, l(vec![s("a"), s("b"), f("z", &["c", "d"])]));
        // duplicate folder id: its servers become plain servers
        let n = normalize(l(vec![f("x", &["a", "b"]), f("x", &["c", "d"])]));
        assert_eq!(n, l(vec![f("x", &["a", "b"]), s("c"), s("d")]));
    }

    #[test]
    fn parse_and_serialize_round_trip_desktop_v2() {
        let raw = r#"{"v":2,"items":["a",{"id":"f1","name":"  Work   stuff ","color":"ok","servers":["b","c"]},"d"]}"#;
        let p = parse_str(raw);
        assert_eq!(p.items.len(), 3);
        match &p.items[1] { RailItem::Folder(x) => { assert_eq!(x.name, "Work stuff"); assert_eq!(x.color.as_deref(), Some("ok")); } _ => panic!() }
        assert_eq!(parse_str(&serialize(&p)), p);
        // legacy flat order, garbage, unknown colour
        assert_eq!(parse_str(r#"["a","b","a"]"#), l(vec![s("a"), s("b")]));
        assert_eq!(parse_str("not json"), RailLayout::default());
        match &parse_str(r#"{"items":[{"id":"f","name":"","color":"neon","servers":["a","b"]}]}"#).items[0] {
            RailItem::Folder(x) => { assert_eq!(x.name, "Folder"); assert_eq!(x.color, None); }
            _ => panic!(),
        }
    }

    #[test]
    fn name_is_trimmed_collapsed_and_capped() {
        assert_eq!(sanitize_folder_name(""), "Folder");
        assert_eq!(sanitize_folder_name("   "), "Folder");
        assert_eq!(sanitize_folder_name(&"x".repeat(50)).chars().count(), 32);
        assert_eq!(sanitize_folder_name("a \n b"), "a b");
    }

    #[test]
    fn reconcile_drops_gone_appends_new() {
        let saved = l(vec![s("a"), f("x", &["b", "c", "gone"]), s("gone2")]);
        let cur: Vec<String> = ["c", "b", "a", "new"].iter().map(|x| x.to_string()).collect();
        assert_eq!(reconcile(&saved, &cur), l(vec![s("a"), f("x", &["b", "c"]), s("new")]));
        // a folder left with one member dissolves in place
        let cur: Vec<String> = ["a", "b"].iter().map(|x| x.to_string()).collect();
        assert_eq!(reconcile(&saved, &cur), l(vec![s("a"), s("b")]));
        // empty saved layout = API order
        assert_eq!(reconcile(&RailLayout::default(), &cur), l(vec![s("a"), s("b")]));
    }

    #[test]
    fn move_by_and_move_to_position() {
        let lay = l(vec![s("a"), s("b"), s("c")]);
        assert_eq!(move_by(&lay, "srv:b", -1), l(vec![s("b"), s("a"), s("c")]));
        assert_eq!(move_by(&lay, "srv:a", -1), lay, "clamped at the top");
        assert_eq!(move_by(&lay, "srv:c", 5), lay, "clamped at the bottom");
        assert_eq!(move_by(&lay, "srv:nope", 1), lay);
        assert_eq!(move_to_position(&lay, "srv:a", "srv:c", Side::After), l(vec![s("b"), s("c"), s("a")]));
        assert_eq!(move_to_position(&lay, "srv:c", "srv:a", Side::Before), l(vec![s("c"), s("a"), s("b")]));
        let with_folder = l(vec![s("a"), f("x", &["b", "c"])]);
        assert_eq!(move_to_position(&with_folder, "fld:x", "srv:a", Side::Before), l(vec![f("x", &["b", "c"]), s("a")]));
    }

    #[test]
    fn folders_form_grow_shrink_and_dissolve() {
        let lay = l(vec![s("a"), s("b"), s("c")]);
        let made = create_folder(&lay, "a", "c", "f1", "Pals");
        assert_eq!(made.items.len(), 2);
        assert_eq!(made.items[0], RailItem::Folder(RailFolder { id: "f1".into(), name: "Pals".into(), color: None, server_ids: vec!["a".into(), "c".into()] }));
        assert_eq!(made.items[1], s("b"));
        // self / unknown / existing id are no-ops
        assert_eq!(create_folder(&lay, "a", "a", "f1", "x"), lay);
        assert_eq!(create_folder(&lay, "a", "zzz", "f1", "x"), lay);
        // add b to the folder
        let grown = add_server_to_folder(&made, "f1", "b", None);
        assert_eq!(grown, l(vec![f("f1", &["a", "c", "b"]).named("Pals")]));
        // remove from folder puts it just after
        let back = remove_from_folder(&grown, "a");
        assert_eq!(back.items[1], s("a"));
        assert_eq!(flatten_server_ids(&back), vec!["c", "b", "a"]);
        // a folder down to one member dissolves
        let two = l(vec![f("f", &["a", "b"])]);
        assert_eq!(remove_from_folder(&two, "a"), l(vec![s("b"), s("a")]));
        // ungroup keeps order
        assert_eq!(ungroup_folder(&grown, "f1"), l(vec![s("a"), s("c"), s("b")]));
        // forget dissolves too
        assert_eq!(forget_server(&two, "a"), l(vec![s("b")]));
        assert_eq!(forget_server(&two, "nope"), two);
    }

    #[test]
    fn rename_and_colour() {
        let lay = l(vec![f("f", &["a", "b"])]);
        let r = rename_folder(&lay, "f", "  Games  ");
        assert!(matches!(&r.items[0], RailItem::Folder(x) if x.name == "Games"));
        let c = set_folder_color(&r, "f", Some("glow"));
        assert!(matches!(&c.items[0], RailItem::Folder(x) if x.color.as_deref() == Some("glow")));
        assert!(matches!(&set_folder_color(&c, "f", Some("neon")).items[0], RailItem::Folder(x) if x.color.is_none()));
        assert_eq!(rename_folder(&lay, "missing", "x"), lay);
    }

    #[test]
    fn folder_badge_sums_alerts_else_one_quiet_dot() {
        assert_eq!(aggregate_folder_badge(&[]), None);
        assert_eq!(aggregate_folder_badge(&[(0, false), (0, true)]), None);
        assert_eq!(aggregate_folder_badge(&[(3, false), (2, false), (9, true)]), Some((5, false)));
        assert_eq!(aggregate_folder_badge(&[(4, true), (7, true)]), Some((1, true)));
    }


    // Desktop serverFolders.test.ts notation: L(['a', ['f','x','y']]).
    fn dl(spec: &[&[&str]]) -> RailLayout {
        l(spec.iter().map(|x| if x.len() == 1 { s(x[0]) } else { f(x[0], &x[1..]) }).collect())
    }

    #[test]
    fn reorder_in_folder_matches_desktop() {
        let lay = dl(&[&["f", "a", "b", "c", "d"]]);
        assert_eq!(reorder_in_folder(&lay, "f", "a", "c", Side::After), dl(&[&["f", "b", "c", "a", "d"]]));
        assert_eq!(reorder_in_folder(&lay, "f", "d", "b", Side::Before), dl(&[&["f", "a", "d", "b", "c"]]));
        assert_eq!(reorder_in_folder(&lay, "f", "b", "a", Side::After), lay);
    }

    #[test]
    fn resolve_drop_decision_table_matches_desktop() {
        let lay = dl(&[&["a"], &["b"], &["f", "x", "y", "z"], &["c"]]);
        let mv = |a: &str, t: &str, side| DropAction::Move { active_key: a.into(), target_key: t.into(), side };
        assert_eq!(resolve_drop(&lay, "srv:a", Some("srv:c"), Side::After, true), DropAction::CreateFolder { target_id: "c".into(), dragged_id: "a".into() });
        assert_eq!(resolve_drop(&lay, "srv:a", Some("srv:c"), Side::After, false), mv("srv:a", "srv:c", Side::After));
        assert_eq!(resolve_drop(&lay, "srv:a", Some("fld:f"), Side::Before, true), DropAction::AddToFolder { folder_id: "f".into(), server_id: "a".into(), index: None });
        assert!(!can_merge(&lay, "fld:f", "srv:a"));
        assert_eq!(resolve_drop(&lay, "fld:f", Some("srv:a"), Side::Before, true), mv("fld:f", "srv:a", Side::Before));
        assert!(!can_merge(&lay, "fsrv:x", "fld:f"));
        assert_eq!(resolve_drop(&lay, "fsrv:x", Some("fld:f"), Side::After, false), mv("srv:x", "fld:f", Side::After));
        assert_eq!(resolve_drop(&lay, "fsrv:y", Some("srv:b"), Side::After, true), DropAction::CreateFolder { target_id: "b".into(), dragged_id: "y".into() });
        assert_eq!(resolve_drop(&lay, "fsrv:x", Some("fsrv:z"), Side::After, false), DropAction::ReorderInFolder { folder_id: "f".into(), server_id: "x".into(), target_id: "z".into(), side: Side::After });
        assert_eq!(resolve_drop(&lay, "srv:a", Some("fsrv:y"), Side::Before, false), DropAction::AddToFolder { folder_id: "f".into(), server_id: "a".into(), index: Some(1) });
        assert_eq!(resolve_drop(&lay, "srv:c", Some("fpop:f"), Side::After, false), DropAction::AddToFolder { folder_id: "f".into(), server_id: "c".into(), index: None });
        assert_eq!(resolve_drop(&lay, "fsrv:x", Some("fpop:f"), Side::After, false), DropAction::None);
        assert_eq!(resolve_drop(&lay, "srv:a", None, Side::After, false), DropAction::None);
        assert_eq!(resolve_drop(&lay, "srv:a", Some("srv:a"), Side::After, true), DropAction::None);
        assert_eq!(resolve_drop(&lay, "bogus", Some("srv:a"), Side::After, true), DropAction::None);
        // applyRailDrop
        let a = apply_drop(&lay, &resolve_drop(&lay, "srv:a", Some("srv:c"), Side::After, true), || "new".into());
        assert_eq!(a, dl(&[&["b"], &["f", "x", "y", "z"], &["new", "c", "a"]]));
        let a = apply_drop(&lay, &resolve_drop(&lay, "fsrv:x", Some("srv:a"), Side::Before, false), || "new".into());
        assert_eq!(a, dl(&[&["x"], &["a"], &["b"], &["f", "y", "z"], &["c"]]));
        assert_eq!(apply_drop(&lay, &DropAction::None, || "new".into()), lay);
        // createFolder fixtures
        assert_eq!(create_folder(&dl(&[&["a"], &["b"], &["c"], &["d"]]), "b", "d", "n", "N"), l(vec![s("a"), f("n", &["b", "d"]).named("N"), s("c")]));
        assert_eq!(create_folder(&dl(&[&["g", "x", "y"], &["a"]]), "a", "y", "n", "Folder"), dl(&[&["x"], &["n", "a", "y"]]));
    }

    /// The exact `kv` strings a desktop backup / history transfer carries (useServerRailLayout +
    /// serializeRailLayout: `{"v":2,"items":[...]}`, folder = `{id,name,color,servers}`).
    #[test]
    fn kv_from_desktop_fixture_and_back() {
        let me = "u-1";
        let desktop: serde_json::Map<String, Value> = serde_json::from_str(r#"{
            "cipherline_server_rail_layout_{uid}": "{\"v\":2,\"items\":[\"s3\",{\"id\":\"fmh2k1a7f3c9d2e1\",\"name\":\"Gaming\",\"color\":\"glow\",\"servers\":[\"s1\",\"s4\"]},\"s2\"]}",
            "cipherline_server_rail_order_{uid}": "[\"s3\",\"s1\",\"s4\",\"s2\"]",
            "cipherline_home_pins_{uid}": "[]"
        }"#).unwrap();
        let got = from_kv(&desktop, me).unwrap();
        assert_eq!(got, l(vec![s("s3"), RailItem::Folder(RailFolder { id: "fmh2k1a7f3c9d2e1".into(), name: "Gaming".into(), color: Some("glow".into()), server_ids: vec!["s1".into(), "s4".into()] }), s("s2")]));
        // Back out: desktop's parser reads ours (same shape; key order is irrelevant to JSON.parse).
        let out = to_kv(&got);
        assert_eq!(out[0].0, KV_LAYOUT);
        let v: Value = serde_json::from_str(out[0].1.as_str().unwrap()).unwrap();
        assert_eq!(v["v"], 2);
        assert_eq!(v["items"][1], serde_json::json!({ "id": "fmh2k1a7f3c9d2e1", "name": "Gaming", "color": "glow", "servers": ["s1", "s4"] }));
        assert_eq!(out[1].1.as_str().unwrap(), r#"["s3","s1","s4","s2"]"#);
        // A folder without a colour is written `"color":null`, as desktop does.
        let plain = to_kv(&dl(&[&["f", "a", "b"]]));
        assert!(plain[0].1.as_str().unwrap().contains(r#""color":null"#));
    }

    #[test]
    fn kv_restore_rules_match_desktop() {
        let me = "u-1";
        let m = |j: &str| -> serde_json::Map<String, Value> { serde_json::from_str(j).unwrap() };
        // Neither key: the local layout is left alone.
        assert_eq!(from_kv(&m(r#"{"cipherline_home_pins_{uid}":"[]"}"#), me), None);
        // Only the legacy order (a pre-folder desktop): it wins over the local v2 (dropShadowingRailLayout).
        assert_eq!(from_kv(&m(r#"{"cipherline_server_rail_order_{uid}":"[\"b\",\"a\"]"}"#), me), Some(dl(&[&["b"], &["a"]])));
        // The literal (non-portable) key form is read too.
        assert_eq!(from_kv(&m(r#"{"cipherline_server_rail_order_u-1":"[\"b\"]"}"#), me), Some(dl(&[&["b"]])));
        // A v2 record that is not JSON falls back to the legacy order (loadRailLayout's catch).
        assert_eq!(from_kv(&m(r#"{"cipherline_server_rail_layout_{uid}":"{oops","cipherline_server_rail_order_{uid}":"[\"c\"]"}"#), me), Some(dl(&[&["c"]])));
        // A crafted colour is dropped; non-string values are ignored (applyIncludedKv skips them).
        let got = from_kv(&m(r#"{"cipherline_server_rail_layout_{uid}":"{\"v\":2,\"items\":[{\"id\":\"f\",\"name\":\"x\",\"color\":\"red;}\",\"servers\":[\"a\",\"b\"]}]}"}"#), me).unwrap();
        assert!(matches!(&got.items[0], RailItem::Folder(x) if x.color.is_none()));
        assert_eq!(from_kv(&m(r#"{"cipherline_server_rail_layout_{uid}":{"v":2,"items":["a"]}}"#), me), None);
        assert!(is_rail_kv_key("cipherline_server_rail_layout_{uid}") && !is_rail_kv_key("cipherline_home_pins_{uid}"));
    }

    impl RailItem {
        fn named(self, n: &str) -> RailItem {
            match self { RailItem::Folder(x) => RailItem::Folder(RailFolder { name: n.into(), ..x }), o => o }
        }
    }
}
