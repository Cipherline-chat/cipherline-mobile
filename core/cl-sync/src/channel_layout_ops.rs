//! Engine side of sub-categories + dividers: the writes desktop's `ServerChannelList.tsx`,
//! `CategoryFormDialog.tsx` and `DividerFormDialog.tsx` make, each optimistic on the cached layout
//! and rolled back on refusal (the server's message is surfaced), plus the blocked-delete check.
//! Every write is re-checked by the server (MANAGE_CHANNELS + category authority).
use std::collections::HashSet;

use cl_net::reqwest::Method;
use serde_json::{json, Value};

use crate::channel_layout::{self as cl, DeleteConfirm, Divider, Kind};
use crate::engine::{Engine, EngineEvent};
use crate::server_admin::{bits, clean_error, has, is_plain_name};
use crate::servers::ServerLayout;
use crate::{Result, SyncError};

fn err(e: impl ToString) -> SyncError { SyncError::State(e.to_string()) }
fn nerr(e: cl_net::NetError) -> SyncError { SyncError::State(clean_error(&e)) }
fn layout_key(sid: &str) -> String { format!("server_layout_v1:{sid}") }

/// The checked divider fields for a write: label / emoji / colour only for the labelled style.
fn divider_body(style: &str, label: Option<&str>, emoji: Option<&str>, color: Option<&str>, update: bool) -> Result<serde_json::Map<String, Value>> {
    if !cl::is_divider_style(style) { return Err(err("Pick a divider style")); }
    let mut b = serde_json::Map::new();
    b.insert("style".into(), style.into());
    let labelled = cl::is_label_divider_style(style);
    let label = label.map(crate::display_name::js_trim).filter(|l| !l.is_empty() && labelled);
    if let Some(l) = label { if let Some(e) = cl::divider_label_error(l) { return Err(err(e)); } }
    // Free emoji on dividers are retired (the API accepts only "" = clear): an emoji goes into the
    // label itself, exactly as typed (desktop DividerFormDialog). Nothing is ever sent but a clear.
    let _ = emoji;
    let color = match color.filter(|_| labelled) {
        Some(c) => Some(cl::normalize_divider_color(c).ok_or_else(|| err("color must be a #rrggbb hex colour"))?),
        None => None,
    };
    // Create omits what is empty; update sends '' / null to clear (desktop `updateDivider`).
    if update {
        b.insert("label".into(), label.unwrap_or("").into());
        b.insert("emoji".into(), "".into());
        b.insert("color".into(), color.map(Value::from).unwrap_or(Value::Null));
    } else {
        if let Some(l) = label { b.insert("label".into(), l.into()); }
        if let Some(c) = color { b.insert("color".into(), c.into()); }
    }
    Ok(b)
}

fn check_name(name: &str, noun: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 50 { return Err(err(format!("{noun} name must be 1–50 characters"))); }
    if !is_plain_name(n) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
    Ok(n.to_owned())
}

impl Engine {
    fn put_layout(&self, sid: &str, l: &ServerLayout) {
        let _ = self.cache_put_pub(&layout_key(sid), l);
        self.emit(EngineEvent::ServersChanged);
    }

    /// Optimistic edit of the cached layout; returns the previous one for a rollback.
    fn edit_layout(&self, sid: &str, f: impl FnOnce(&mut ServerLayout)) -> Option<ServerLayout> {
        let before = self.server_layout(sid)?;
        let mut l = before.clone();
        f(&mut l);
        self.put_layout(sid, &l);
        Some(before)
    }

    fn rollback(&self, sid: &str, before: Option<ServerLayout>) {
        if let Some(l) = before { self.put_layout(sid, &l); }
    }

    /// The viewer may manage channels here (UX gate; server re-checks).
    pub fn can_manage_channels(&self, server_id: &str) -> bool {
        let p = self.server_perms(server_id);
        has(p, bits::MANAGE_CHANNELS) || has(p, bits::ADMINISTRATOR)
    }

    /// Create a sub-category inside a top-level text category (desktop CategoryFormDialog, sub mode).
    /// `icon_name` = one of the approved channel icons (free emoji are retired server-side).
    pub async fn create_subcategory(&self, server_id: &str, parent_id: &str, name: &str, icon_name: Option<&str>) -> Result<String> {
        let name = check_name(name, "Sub-category")?;
        let mut body = json!({ "name": name, "kind": "text", "parent_category_id": parent_id });
        if let Some(i) = icon_name.filter(|e| !e.is_empty()) { body["icon_name"] = i.into(); }
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/categories"), Some(&body), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        v.get("category_id").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| err("Failed to create sub-category"))
    }

    /// PATCH a category / sub-category: `name`, `icon_emoji` (`Some("")` clears) and `parent`
    /// (`Some("")` = top level, `Some(id)` = sub-category of it). `None` = untouched.
    /// `icon_name`: `""` clears, None = untouched (a left-over free emoji is cleared with it, as desktop
    /// does: free emoji are retired). `parent`: `""` = top level. `look`: Some(None) = an ordinary
    /// category, Some(Some((style, colour))) = a DIVIDER CATEGORY; None = untouched.
    pub async fn update_category(&self, server_id: &str, category_id: &str, name: Option<&str>, icon_name: Option<&str>, parent: Option<&str>, look: Option<Option<(String, Option<String>)>>) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(n) = name { body.insert("name".into(), check_name(n, "Category")?.into()); }
        if let Some(i) = icon_name {
            body.insert("icon_name".into(), if i.is_empty() { Value::Null } else { i.into() });
            if self.server_layout(server_id).is_some_and(|l| l.categories.iter().any(|c| c.category_id == category_id && c.icon_emoji.is_some())) {
                body.insert("icon_emoji".into(), "".into());
            }
        }
        if let Some(p) = parent { body.insert("parent_category_id".into(), p.into()); }
        let look = match look {
            Some(Some((st, col))) => {
                if !cl::is_label_divider_style(&st) { return Err(err("Pick a divider style")); }
                let col = match col { Some(c) => Some(cl::normalize_divider_color(&c).ok_or_else(|| err("color must be a #rrggbb hex colour"))?), None => None };
                Some((Some(st), col))
            }
            Some(None) => Some((None, None)),
            None => None,
        };
        if let Some((st, col)) = &look {
            body.insert("header_style".into(), st.clone().map(Value::from).unwrap_or(Value::Null));
            body.insert("header_color".into(), col.clone().map(Value::from).unwrap_or(Value::Null));
        }
        if body.is_empty() { return Ok(()); }
        let before = self.edit_layout(server_id, |l| {
            if let Some(c) = l.categories.iter_mut().find(|c| c.category_id == category_id) {
                if let Some(n) = name { c.name = n.trim().to_owned(); }
                if let Some(i) = icon_name { c.icon_name = Some(i.to_owned()).filter(|e| !e.is_empty()); c.icon_emoji = None; }
                if let Some((st, col)) = &look { c.header_style = st.clone(); c.header_color = col.clone(); }
                if let Some(p) = parent { c.parent_category_id = Some(p.to_owned()).filter(|p| !p.is_empty()); c.position = i64::MAX / 4; }
            }
        });
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/categories/{category_id}"), Some(&Value::Object(body)), true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(()) }
            Err(e) => { self.rollback(server_id, before); Err(nerr(e)) }
        }
    }

    /// Desktop "Move to top level" on a sub-category.
    /// A new TOP-LEVEL category drawn as a DIVIDER CATEGORY (desktop CategoryFormDialog "Looks like").
    pub async fn create_divider_category(&self, server_id: &str, name: &str, kind: &str, style: &str, color: Option<&str>) -> Result<String> {
        let name = check_name(name, "Category")?;
        if !matches!(kind, "text" | "huddle") { return Err(err("Unknown category type")); }
        if !cl::is_label_divider_style(style) { return Err(err("Pick a divider style")); }
        let color = match color { Some(c) => Some(cl::normalize_divider_color(c).ok_or_else(|| err("color must be a #rrggbb hex colour"))?), None => None };
        let body = json!({ "name": name, "kind": kind, "header_style": style, "header_color": color });
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/categories"), Some(&body), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        v.get("category_id").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| err("Failed to create category"))
    }

    pub async fn move_subcategory_to_top(&self, server_id: &str, category_id: &str) -> Result<()> {
        self.update_category(server_id, category_id, None, None, Some(""), None).await
    }

    /// What the delete confirm says, decided BEFORE the request (`categoryDeleteConfirm`): a private
    /// top-level category that still holds sub-categories is blocked (the server would 409).
    pub async fn category_delete_check(&self, server_id: &str, category_id: &str) -> Result<DeleteConfirm> {
        let l = self.server_layout(server_id).ok_or_else(|| err("Server not loaded"))?;
        let cat = l.categories.iter().find(|c| c.category_id == category_id).ok_or_else(|| err("Category not found"))?;
        let parent = cat.parent_category_id.as_deref().filter(|p| *p != category_id).and_then(|p| l.categories.iter().find(|c| c.category_id == p));
        let is_sub = parent.is_some_and(|p| p.parent_category_id.is_none());
        let has_subs = !is_sub && l.categories.iter().any(|c| c.parent_category_id.as_deref() == Some(category_id) && c.category_id != category_id);
        let is_private = if has_subs {
            let roles = self.refresh_admin_roles(server_id).await;
            let ovs = self.list_overrides(server_id, "category", category_id).await;
            match (roles, ovs) { (Ok(r), Ok(o)) => Some(cl::category_restricts_view(&r, &o)), _ => None }
        } else { None };
        Ok(cl::category_delete_confirm(&cat.name, is_sub, parent.map(|p| p.name.as_str()), has_subs, is_private))
    }

    /// Create a divider at the end of `container` (None = top of the list). Optimistic.
    /// `calls` = a divider for the Calls block: at the top of it (no container) the API needs
    /// `list_kind: calls`; inside a Calls category the category's kind decides.
    pub async fn create_divider(&self, server_id: &str, container: Option<&str>, style: &str, label: Option<&str>, emoji: Option<&str>, color: Option<&str>, calls: bool) -> Result<Divider> {
        let mut body = divider_body(style, label, emoji, color, false)?;
        let container = container.filter(|c| !c.is_empty());
        match container {
            Some(c) => { body.insert("parent_category_id".into(), c.into()); }
            None if calls => { body.insert("list_kind".into(), "calls".into()); }
            None => {}
        }
        if self.server_layout(server_id).is_some_and(|l| l.dividers.len() >= cl::MAX_DIVIDERS_PER_SERVER) {
            return Err(err(format!("A server can have at most {} dividers", cl::MAX_DIVIDERS_PER_SERVER)));
        }
        let temp = Divider::from_json(&json!({ "divider_id": "pending:div", "parent_category_id": container, "position": i64::MAX / 4,
            "style": style, "label": body.get("label"), "color": body.get("color"), "list_kind": if calls { "calls" } else { "text" } })).unwrap_or_default();
        let before = self.edit_layout(server_id, |l| l.dividers.push(temp));
        match self.api.request::<Value>(Method::POST, &format!("/servers/{server_id}/dividers"), Some(&Value::Object(body)), true).await {
            Ok(v) => {
                let d = Divider::from_json(&v).ok_or_else(|| err("Couldn't add that divider."))?;
                let _ = self.refresh_server_layout(server_id).await;
                Ok(d)
            }
            Err(e) => { self.rollback(server_id, before); Err(nerr(e)) }
        }
    }

    /// Edit a divider (style / label / emoji / colour). Optimistic; rolled back on refusal.
    pub async fn update_divider(&self, server_id: &str, divider_id: &str, style: &str, label: Option<&str>, emoji: Option<&str>, color: Option<&str>) -> Result<()> {
        let body = divider_body(style, label, emoji, color, true)?;
        let before = self.edit_layout(server_id, |l| {
            if let Some(d) = l.dividers.iter_mut().find(|d| d.divider_id == divider_id) {
                let labelled = cl::is_label_divider_style(style);
                d.style = style.into();
                d.label = body.get("label").and_then(Value::as_str).filter(|s| !s.is_empty() && labelled).map(str::to_owned);
                d.emoji = None;
                d.color = body.get("color").and_then(Value::as_str).filter(|_| labelled).map(str::to_owned);
            }
        });
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/dividers/{divider_id}"), Some(&Value::Object(body)), true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(()) }
            Err(e) => { self.rollback(server_id, before); Err(nerr(e)) }
        }
    }

    /// Delete a divider (a 404 = already gone = success). Optimistic.
    pub async fn delete_divider(&self, server_id: &str, divider_id: &str) -> Result<()> {
        let before = self.edit_layout(server_id, |l| l.dividers.retain(|d| d.divider_id != divider_id));
        match self.api.request::<Value>(Method::DELETE, &format!("/servers/{server_id}/dividers/{divider_id}"), None::<&()>, true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(()) }
            Err(e) if e.status() == Some(404) => { let _ = self.refresh_server_layout(server_id).await; Ok(()) }
            Err(e) => { self.rollback(server_id, before); Err(nerr(e)) }
        }
    }

    /// The list as the phone draws it, from the cached layout (`keep_empty` = viewer manages channels).
    /// A Calls-block move (desktop `planCallsDrop`): `drag` next to `over` (None = the end) in the
    /// container `to` (None = the top of the Calls block, Some = a Calls category). Optimistic.
    pub async fn apply_calls_drop(&self, server_id: &str, drag: &str, over: Option<&str>, to: Option<&str>) -> Result<bool> {
        let layout = self.server_layout(server_id).ok_or_else(|| err("Server not loaded"))?;
        let Some(plan) = cl::plan_calls_drop(&layout, drag, over, to) else { return Ok(false) };
        let mut next = layout.clone();
        for (c, items) in &plan {
            for (i, k) in items.iter().enumerate() {
                let pos = (i as i64 + 1) * 1000;
                match cl::parse_item_key(k) {
                    Some((Kind::Channel, id)) => if let Some(ch) = next.channels.iter_mut().find(|x| x.channel_id == id) { ch.position = pos; ch.category_id = c.clone(); },
                    Some((Kind::Divider, id)) => if let Some(d) = next.dividers.iter_mut().find(|x| x.divider_id == id) { d.position = pos; d.parent_category_id = c.clone(); },
                    _ => {}
                }
            }
        }
        if next == layout { return Ok(false); }
        self.put_layout(server_id, &next);
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/channel-layout"), Some(&cl::calls_patch_body(&plan)), true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(true) }
            Err(e) => { self.put_layout(server_id, &layout); Err(err(format!("Couldn't move that. It's back where it was. ({})", clean_error(&e)))) }
        }
    }

    pub fn channel_list_view(&self, server_id: &str, keep_empty: bool) -> Option<(ServerLayout, cl::ListView)> {
        let l = self.server_layout(server_id)?;
        let v = cl::list_view(&l, keep_empty);
        Some((l, v))
    }

    /// Would dropping `active` on `over` change anything? (For drop-line feedback.)
    pub fn layout_drop_allowed(&self, server_id: &str, active: &str, over: &str, after: bool) -> bool {
        let Some((_, v)) = self.channel_list_view(server_id, true) else { return false };
        let tops: HashSet<String> = v.tree.categories.iter().map(|c| c.id.clone()).collect();
        let order = cl::layout_order(&v.tree);
        cl::plan_layout_drop(&order, active, over, after, &tops).is_some()
    }

    /// A finished drag (or a TalkBack "Move…" pick): plan from the cached layout, apply it
    /// optimistically, then one `PATCH …/channel-layout` (or, on an API that predates it, the old
    /// `PATCH …/channels/reorder` — channels only). Returns false when nothing would change.
    pub async fn apply_layout_drop(&self, server_id: &str, active: &str, over: &str, after: bool) -> Result<bool> {
        let (layout, view) = self.channel_list_view(server_id, true).ok_or_else(|| err("Server not loaded"))?;
        let tops: HashSet<String> = view.tree.categories.iter().map(|c| c.id.clone()).collect();
        let order = cl::layout_order(&view.tree);
        let Some(plan) = cl::plan_layout_drop(&order, active, over, after, &tops) else { return Ok(false) };
        if !layout.layout_supported {
            // Old API: only channels move, through the slot-free legacy reorder.
            if !matches!(cl::parse_item_key(active), Some((Kind::Channel, _))) { return Ok(false); }
            let items = cl::legacy_channel_order(&plan.order, &view.tree);
            self.reorder_channels(server_id, &items).await?;
            return Ok(true);
        }
        let mut next = layout.clone();
        cl::apply_plan(&mut next, &plan);
        self.put_layout(server_id, &next);
        let body = cl::layout_patch_body(&plan);
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/channel-layout"), Some(&body), true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(true) }
            Err(e) => { self.put_layout(server_id, &layout); Err(err(format!("Couldn't move that. It's back where it was. ({})", clean_error(&e)))) }
        }
    }

    /// Reorder TOP-LEVEL categories (a category header drag): `ids` = the new top-level order.
    pub async fn reorder_top_categories(&self, server_id: &str, ids: &[String]) -> Result<()> {
        let before = self.edit_layout(server_id, |l| {
            for (i, id) in ids.iter().enumerate() {
                if let Some(c) = l.categories.iter_mut().find(|c| &c.category_id == id) { c.position = (i as i64 + 1) * 1000; }
            }
        });
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/categories/reorder"), Some(&json!({ "category_ids": ids })), true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(()) }
            Err(e) => { self.rollback(server_id, before); Err(err(format!("Couldn't move that category. It's back where it was. ({})", clean_error(&e)))) }
        }
    }
}
