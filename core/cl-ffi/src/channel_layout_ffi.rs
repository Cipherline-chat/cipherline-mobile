//! FFI for the subcategories lane (docs/handoff/subcategories.md): the channel list as a tree
//! (categories → sub-categories → channels + dividers, calls block at the bottom), its writes,
//! the blocked-delete check and the shared layout rules. Own file so it merges cleanly.
use std::collections::HashSet;

use super::{category_ffi, channel_ffi, join, CategoryFfi, ChannelFfi, ClEngine, ClError};
use cl_sync::channel_layout as cl;
use cl_sync::servers::ServerLayout;

#[derive(uniffi::Record)]
pub struct DividerFfi {
    pub divider_id: String,
    /// Container: None = the top of the list.
    pub container: Option<String>,
    /// `label` | `line` | `dots` | `space`
    pub style: String,
    pub label: Option<String>,
    pub emoji: Option<String>,
    /// The colour it draws in (`#rrggbb`, the default when none is stored).
    pub draw_color: String,
    /// The stored colour (None = default).
    pub color: Option<String>,
    /// Screen-reader text ("Section: Community" / "Divider").
    pub a11y: String,
    /// `text` (channel list) | `calls` (the Calls block).
    pub list_kind: String,
}

/// One row of the Calls block: a Calls-category header, a call channel or a Calls divider
/// (exactly one is set). `section` = the Calls category it sits in (collapse), None = the top.
#[derive(uniffi::Record)]
pub struct CallsRowFfi {
    /// `hcat:<id>` / `ch:<id>` / `div:<id>`
    pub key: String,
    pub header: Option<CategoryFfi>,
    pub channel: Option<ChannelFfi>,
    pub divider: Option<DividerFfi>,
    pub section: Option<String>,
    pub faded: bool,
}

/// A row inside a container: a channel or a divider. `faded` = a divider members would not see
/// (drawn only because the viewer manages channels).
#[derive(uniffi::Record)]
pub struct LayoutLeafFfi {
    pub key: String,
    pub channel: Option<ChannelFfi>,
    pub divider: Option<DividerFfi>,
    pub faded: bool,
}

#[derive(uniffi::Record)]
pub struct LayoutSubFfi {
    /// `sub:<id>`
    pub key: String,
    pub category: CategoryFfi,
    pub items: Vec<LayoutLeafFfi>,
}

/// An item of a top-level category: a leaf or a sub-category (exactly one is set).
#[derive(uniffi::Record)]
pub struct LayoutItemFfi {
    pub leaf: Option<LayoutLeafFfi>,
    pub sub: Option<LayoutSubFfi>,
}

#[derive(uniffi::Record)]
pub struct LayoutCategoryFfi {
    /// `cat:<id>`
    pub key: String,
    pub category: CategoryFfi,
    pub items: Vec<LayoutItemFfi>,
}

/// The server channel list as drawn: the text tree, then every voice / Calls channel in one block.
#[derive(uniffi::Record)]
pub struct ChannelTreeFfi {
    /// The API knows sub-categories + dividers (false = an API that predates them: flat list,
    /// no sub-category / divider actions).
    pub layout_supported: bool,
    /// The viewer may manage channels (UX gate; the server re-checks every write).
    pub can_manage: bool,
    pub top: Vec<LayoutLeafFfi>,
    pub categories: Vec<LayoutCategoryFfi>,
    pub calls: Vec<ChannelFfi>,
    /// The Calls block as drawn (Calls categories with their channels + Calls dividers).
    pub calls_rows: Vec<CallsRowFfi>,
    /// The API knows divider categories (`header_style`).
    pub category_look_supported: bool,
    /// Every channel the viewer can see (text + calls).
    pub channel_count: u32,
}

#[derive(uniffi::Record)]
pub struct UnreadEntryFfi {
    /// `ch:<id>` (a row) or `cat:<id>` (a collapsed header standing in).
    pub key: String,
    /// 0 quiet, 1 unread, 2 mention.
    pub kind: u8,
    pub mentions: u32,
    /// What a header rollup shows (mentions / unread / 0).
    pub count: u32,
    pub channel_id: String,
    /// The collapsed category to open when jumping to it.
    pub expand: Option<String>,
}

#[derive(uniffi::Record)]
pub struct HeaderRollupFfi {
    pub kind: u8,
    pub count: u32,
}

#[derive(uniffi::Record)]
pub struct MoveTargetFfi {
    pub label: String,
    pub over: String,
    pub after: bool,
}

#[derive(uniffi::Record)]
pub struct CategoryDeleteConfirmFfi {
    pub title: String,
    pub message: String,
    pub hint: Option<String>,
    /// No Delete at all: one "Got it".
    pub blocked: bool,
}

fn divider_ffi(d: &cl::Divider) -> DividerFfi {
    DividerFfi {
        divider_id: d.divider_id.clone(), container: d.parent_category_id.clone(), style: d.style.clone(),
        label: d.label.clone(), emoji: d.emoji.clone(), draw_color: d.draw_color(), color: d.color.clone(),
        a11y: cl::divider_a11y_label(&d.style, d.label.as_deref()),
        list_kind: if d.list_kind == "calls" { "calls".into() } else { "text".into() },
    }
}

/// (kind, unread, mentions) for a channel row — the same rule the row badge uses.
pub(super) fn badge_of(e: &cl_sync::engine::Engine, l: &ServerLayout, id: &str) -> Option<(u8, u32, u32)> {
    let c = l.channels.iter().find(|c| c.channel_id == id)?;
    if c.mentions > 0 { return Some((2, c.unread, c.mentions)); }
    let (_, quiet) = cl_sync::server_ext::resolve_badge(c.unread, c.mentions, e.channel_notif_mode(&c.server_id, &c.channel_id))?;
    Some((if quiet { 0 } else { 1 }, c.unread, c.mentions))
}

pub(super) fn tree_ffi(e: &cl_sync::engine::Engine, l: &ServerLayout, v: &cl::ListView, can_manage: bool) -> ChannelTreeFfi {
    let leaf = |n: &cl::Node| -> Option<LayoutLeafFfi> {
        match n.kind {
            cl::Kind::Channel => l.channels.iter().find(|c| c.channel_id == n.id).map(|c| LayoutLeafFfi { key: n.key(), channel: Some(channel_ffi(e, c.clone())), divider: None, faded: false }),
            cl::Kind::Divider => {
                if !v.shown_dividers.contains(&n.id) { return None; }
                l.dividers.iter().find(|d| d.divider_id == n.id).map(|d| LayoutLeafFfi { key: n.key(), channel: None, divider: Some(divider_ffi(d)), faded: v.faded_dividers.contains(&n.id) })
            }
            cl::Kind::Subcategory => None,
        }
    };
    let cat = |id: &str| l.categories.iter().find(|c| c.category_id == id).cloned();
    ChannelTreeFfi {
        layout_supported: l.layout_supported,
        can_manage,
        top: v.tree.top.iter().filter_map(leaf).collect(),
        categories: v.tree.categories.iter().filter_map(|c| Some(LayoutCategoryFfi {
            key: format!("cat:{}", c.id),
            category: category_ffi(cat(&c.id)?),
            items: c.items.iter().filter_map(|n| match n.kind {
                cl::Kind::Subcategory => Some(LayoutItemFfi { leaf: None, sub: Some(LayoutSubFfi { key: n.key(), category: category_ffi(cat(&n.id)?), items: n.items.iter().filter_map(leaf).collect() }) }),
                _ => leaf(n).map(|x| LayoutItemFfi { leaf: Some(x), sub: None }),
            }).collect(),
        })).collect(),
        calls: v.calls.iter().filter_map(|id| l.channels.iter().find(|c| &c.channel_id == id)).map(|c| channel_ffi(e, c.clone())).collect(),
        calls_rows: v.calls_rows.iter().filter_map(|r| {
            let section = r.section.clone();
            match &r.row {
                cl::CallsRow::Header(id) => Some(CallsRowFfi { key: format!("hcat:{id}"), header: Some(category_ffi(cat(id)?)), channel: None, divider: None, section, faded: false }),
                cl::CallsRow::Channel(id) => l.channels.iter().find(|c| &c.channel_id == id).map(|c| CallsRowFfi { key: format!("ch:{id}"), header: None, channel: Some(channel_ffi(e, c.clone())), divider: None, section, faded: false }),
                cl::CallsRow::Divider(id) => l.dividers.iter().find(|d| &d.divider_id == id).map(|d| CallsRowFfi { key: format!("div:{id}"), header: None, channel: None, divider: Some(divider_ffi(d)), section, faded: v.faded_dividers.contains(id) }),
            }
        }).collect(),
        category_look_supported: l.category_look_supported,
        channel_count: l.channels.len() as u32,
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The cached channel list as a tree (sub-categories, dividers), calls at the bottom.
    pub fn server_channel_tree(&self, server_id: String) -> Option<ChannelTreeFfi> {
        let manage = self.engine.can_manage_channels(&server_id);
        let (l, v) = self.engine.channel_list_view(&server_id, manage)?;
        Some(tree_ffi(&self.engine, &l, &v, manage))
    }

    /// Unread anchors in list order for the off-screen pills, given the collapsed (sub-)category ids.
    pub fn channel_unread_model(&self, server_id: String, collapsed: Vec<String>) -> Vec<UnreadEntryFfi> {
        let Some((l, v)) = self.engine.channel_list_view(&server_id, false) else { return vec![] };
        let set: HashSet<String> = collapsed.into_iter().collect();
        cl::unread_model(&v.tree, &set, &|id| badge_of(&self.engine, &l, id)).into_iter()
            .map(|x| UnreadEntryFfi { key: x.key, kind: x.kind, mentions: x.mentions, count: x.count, channel_id: x.channel_id, expand: x.expand })
            .collect()
    }

    /// What a collapsed (sub-)category header shows: strongest kind + count; None = nothing unread.
    pub fn category_header_rollup(&self, server_id: String, category_id: String) -> Option<HeaderRollupFfi> {
        let (l, v) = self.engine.channel_list_view(&server_id, false)?;
        cl::header_rollup(&v.tree, &category_id, &|id| badge_of(&self.engine, &l, id)).map(|(kind, count)| HeaderRollupFfi { kind, count })
    }

    /// Non-drag moves for a list item (`ch:` / `div:` / `sub:`): up / down / into each container.
    pub fn layout_move_targets(&self, server_id: String, key: String) -> Vec<MoveTargetFfi> {
        let Some((l, v)) = self.engine.channel_list_view(&server_id, true) else { return vec![] };
        // On an API that predates the layout only channels move.
        if !l.layout_supported && !key.starts_with("ch:") { return vec![]; }
        let names = |id: &str| cl::category_path(&l.categories, id).unwrap_or_default();
        cl::move_targets(&v.tree, &key, &names).into_iter().map(|t| MoveTargetFfi { label: t.label, over: t.over, after: t.after }).collect()
    }

    /// Would this drop change anything (and is it allowed)?
    pub fn layout_drop_allowed(&self, server_id: String, active: String, over: String, after: bool) -> bool {
        if !active.starts_with("ch:") && !self.engine.server_layout(&server_id).is_some_and(|l| l.layout_supported) { return false; }
        self.engine.layout_drop_allowed(&server_id, &active, &over, after)
    }

    /// "Parent › emoji Sub" for a sub-category, the name for a category.
    pub fn category_path(&self, server_id: String, category_id: String) -> Option<String> {
        cl::category_path(&self.engine.server_layout(&server_id)?.categories, &category_id)
    }

    /// Apply a finished drag / a "Move…" pick. false = nothing changed.
    pub async fn apply_layout_drop(&self, server_id: String, active: String, over: String, after: bool) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.apply_layout_drop(&server_id, &active, &over, after).await }).await.map_err(join)??)
    }

    /// New TOP-LEVEL category order (a category header drag).
    pub async fn reorder_top_categories(&self, server_id: String, ids: Vec<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.reorder_top_categories(&server_id, &ids).await }).await.map_err(join)??)
    }

    /// `icon_name`: an approved channel icon (free emoji are retired server-side).
    pub async fn create_subcategory(&self, server_id: String, parent_id: String, name: String, icon_name: Option<String>) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.create_subcategory(&server_id, &parent_id, &name, icon_name.as_deref()).await }).await.map_err(join)??)
    }

    /// `name` / `icon_name` (`""` clears; also clears a left-over free emoji) / `parent` (`""` = top level). None = untouched.
    pub async fn update_category(&self, server_id: String, category_id: String, name: Option<String>, icon_name: Option<String>, parent: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.update_category(&server_id, &category_id, name.as_deref(), icon_name.as_deref(), parent.as_deref(), None).await }).await.map_err(join)??)
    }

    /// DIVIDER CATEGORY look: `style` None = an ordinary category; Some(label style) + optional colour.
    pub async fn set_category_look(&self, server_id: String, category_id: String, style: Option<String>, color: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        let look = Some(style.map(|s| (s, color)));
        Ok(self.rt.spawn(async move { e.update_category(&server_id, &category_id, None, None, None, look).await }).await.map_err(join)??)
    }

    /// A new top-level category drawn as a divider (`kind` text | huddle).
    pub async fn create_divider_category(&self, server_id: String, name: String, kind: String, style: String, color: Option<String>) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.create_divider_category(&server_id, &name, &kind, &style, color.as_deref()).await }).await.map_err(join)??)
    }

    /// Move a Calls-block item (`ch:` / `div:`) next to `over` (None = end) in `to` (None = the top of the block, id = a Calls category).
    pub async fn apply_calls_drop(&self, server_id: String, drag: String, over: Option<String>, to: Option<String>) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.apply_calls_drop(&server_id, &drag, over.as_deref(), to.as_deref()).await }).await.map_err(join)??)
    }

    pub async fn move_subcategory_to_top(&self, server_id: String, category_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.move_subcategory_to_top(&server_id, &category_id).await }).await.map_err(join)??)
    }

    /// The delete confirm (blocked for a private category that still holds sub-categories).
    pub async fn category_delete_check(&self, server_id: String, category_id: String) -> Result<CategoryDeleteConfirmFfi, ClError> {
        let e = self.engine.clone();
        let c = self.rt.spawn(async move { e.category_delete_check(&server_id, &category_id).await }).await.map_err(join)??;
        Ok(CategoryDeleteConfirmFfi { title: c.title, message: c.message, hint: c.hint, blocked: c.blocked })
    }

    /// `calls` = a divider for the Calls block (needed at its top, where there is no container).
    pub async fn create_divider(&self, server_id: String, container: Option<String>, style: String, label: Option<String>, emoji: Option<String>, color: Option<String>, calls: bool) -> Result<DividerFfi, ClError> {
        let e = self.engine.clone();
        let d = self.rt.spawn(async move { e.create_divider(&server_id, container.as_deref(), &style, label.as_deref(), emoji.as_deref(), color.as_deref(), calls).await }).await.map_err(join)??;
        Ok(divider_ffi(&d))
    }

    pub async fn update_divider(&self, server_id: String, divider_id: String, style: String, label: Option<String>, emoji: Option<String>, color: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.update_divider(&server_id, &divider_id, &style, label.as_deref(), emoji.as_deref(), color.as_deref()).await }).await.map_err(join)??)
    }

    pub async fn delete_divider(&self, server_id: String, divider_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.delete_divider(&server_id, &divider_id).await }).await.map_err(join)??)
    }
}

/// Shared rule: the divider label's error ("" = none / empty is allowed: no label).
#[uniffi::export]
pub fn divider_label_error(label: String) -> Option<String> {
    if cl_sync::display_name::js_trim(&label).is_empty() { return None; }
    cl::divider_label_error(&label)
}

/// Shared rule: one emoji (divider / sub-category emoji field).
#[uniffi::export]
pub fn is_valid_layout_emoji(value: String) -> bool { cl::is_valid_layout_emoji(&value) }

/// Strict `#rrggbb` (lower-cased), None when invalid.
#[uniffi::export]
pub fn normalize_divider_color(value: String) -> Option<String> { cl::normalize_divider_color(&value) }

/// Every divider style, in desktop's tile order.
#[uniffi::export]
pub fn divider_styles() -> Vec<String> { cl::DIVIDER_STYLES.iter().map(|s| s.to_string()).collect() }

/// The styles that carry a label + colour (also the divider-category looks).
#[uniffi::export]
pub fn is_label_divider_style(style: String) -> bool { cl::is_label_divider_style(&style) }

/// The divider palette; the first is the default.
#[uniffi::export]
pub fn divider_color_presets() -> Vec<String> { cl::DIVIDER_COLOR_PRESETS.iter().map(|s| s.to_string()).collect() }
