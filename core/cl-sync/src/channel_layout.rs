//! Sub-categories and decorative dividers in the server channel list.
//!
//! Ports, from the monorepo branch `channel-subcategories-dividers` (f9d1f2ac) plus the
//! integration follow-up b93aab2e (divider labels follow the display-name rule):
//!   * `packages/shared/channel-layout.ts` — the shared rules (styles, label / emoji / colour
//!     checks, `compareLayoutItems`);
//!   * desktop `components/server/channelTree.ts` — the tree model and divider visibility;
//!   * desktop `components/server/layoutDrop.ts` — the pure drop planner + PATCH body;
//!   * desktop `components/server/categoryDelete.ts` — the blocked-delete decision;
//!   * desktop `components/server/offscreenUnread.ts` — rollups through sub-categories.
//!
//! The server is the only load-bearing check: every rule here is UX (inline feedback, never
//! showing an action that can only fail). The API that predates sub-categories (today's prod)
//! answers `GET …/dividers` with 404 and sends categories without `parent_category_id`: the
//! layout then has `layout_supported = false`, no dividers, and every category is top-level —
//! the flat list exactly as before.
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::OnceLock;

use crate::display_name::{display_name_error, js_trim};
use crate::server_admin::{bits, resolve_effective, AdminRole, Override, Subject, Tier};
use crate::servers::{is_call_channel, Category, Channel, ServerLayout};

// ── shared rules (packages/shared/channel-layout.ts) ─────────────────────────────────────────

/// How a divider draws (2026-11-16 round: `header`, `pill`, `text` joined the original four). The
/// LABEL styles (`label` centred, `header` left + one rule, `pill` capsule on a rule, `text` tinted
/// text only) are the only ones that show text or a colour.
pub const DIVIDER_STYLES: [&str; 7] = ["label", "header", "pill", "text", "line", "dots", "space"];
/// Styles that carry a label and a colour (`DIVIDER_LABEL_STYLES`).
pub const DIVIDER_LABEL_STYLES: [&str; 4] = ["label", "header", "pill", "text"];
/// The two lists a divider can sit in: the text list, or the Calls panel (the phone's Calls block).
pub const DIVIDER_LIST_KINDS: [&str; 2] = ["text", "calls"];
/// Longest divider label (graphemes AND code points, after trimming).
pub const DIVIDER_LABEL_MAX: usize = 32;
/// The colour palette (glow-in-the-deep tokens); the first is the default.
pub const DIVIDER_COLOR_PRESETS: [&str; 8] = ["#ffc94d", "#25e0c8", "#ff6b5e", "#4ade80", "#5e8ee0", "#a78bfa", "#ff8fb1", "#9aa6c8"];
pub const DIVIDER_DEFAULT_COLOR: &str = "#ffc94d";
/// Emoji field: one emoji, at most 16 UTF-16 code units.
pub const LAYOUT_EMOJI_MAX: usize = 16;
/// Most dividers one server may hold.
pub const MAX_DIVIDERS_PER_SERVER: usize = 100;

pub fn is_divider_style(v: &str) -> bool { DIVIDER_STYLES.contains(&v) }
pub fn is_label_divider_style(v: &str) -> bool { DIVIDER_LABEL_STYLES.contains(&v) }
/// `listKindOfCategoryKind`: a `huddle` category belongs to the Calls list.
pub fn list_kind_of_category_kind(kind: &str) -> &'static str { if kind == "huddle" { "calls" } else { "text" } }

/// `categoryDividerLook`: a DIVIDER CATEGORY (owner 2026-11-17) draws its header as a labelled
/// divider. Some((style, colour)) for one, None for an ordinary category. A malformed stored
/// colour falls back to the default; a non-label style is an ordinary category.
pub fn category_divider_look(header_style: Option<&str>, header_color: Option<&str>) -> Option<(String, String)> {
    let st = header_style.filter(|s| is_label_divider_style(s))?;
    Some((st.to_owned(), header_color.and_then(normalize_divider_color).unwrap_or_else(|| DIVIDER_DEFAULT_COLOR.into())))
}

/// `dividerLabelError` (integration b93aab2e): the display-name rule capped at 32 graphemes, plus
/// 32 code points (the DB CHECK counts code points). Trims first, like the desktop form.
pub fn divider_label_error(v: &str) -> Option<String> {
    let t = js_trim(v);
    if t.chars().count() > DIVIDER_LABEL_MAX { return Some(format!("label must be at most {DIVIDER_LABEL_MAX} characters")); }
    display_name_error(t, DIVIDER_LABEL_MAX, 1)
}

pub fn is_valid_divider_label(v: &str) -> bool { divider_label_error(v).is_none() }

/// Strict `#rrggbb`, lower-cased; None when invalid.
pub fn normalize_divider_color(v: &str) -> Option<String> {
    let b = v.as_bytes();
    (b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)).then(|| v.to_ascii_lowercase())
}

fn emoji_res() -> &'static (Regex, Regex) {
    static R: OnceLock<(Regex, Regex)> = OnceLock::new();
    R.get_or_init(|| (
        Regex::new(r"^[\p{Extended_Pictographic}\p{Emoji_Component}\p{Regional_Indicator}\x{200D}\x{FE0F}\x{20E3}]+$").expect("emoji all"),
        Regex::new(r"[\p{Extended_Pictographic}\p{Regional_Indicator}\x{20E3}]").expect("emoji picto"),
    ))
}

/// `isValidLayoutEmoji`: one emoji (ZWJ sequences, skin tones, keycaps, flags), ≤ 16 UTF-16 units.
pub fn is_valid_layout_emoji(v: &str) -> bool {
    let n = v.encode_utf16().count();
    if n < 1 || n > LAYOUT_EMOJI_MAX { return false; }
    let (all, picto) = emoji_res();
    all.is_match(v) && picto.is_match(v)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind { Channel, Subcategory, Divider }

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self { Kind::Channel => "channel", Kind::Subcategory => "subcategory", Kind::Divider => "divider" }
    }
    fn rank(self) -> u8 { match self { Kind::Channel => 0, Kind::Subcategory => 1, Kind::Divider => 2 } }
}

/// `compareLayoutItems`: position, then kind (channel < sub-category < divider), then id.
pub fn compare_layout_items(a: (Kind, &str, i64), b: (Kind, &str, i64)) -> Ordering {
    a.2.cmp(&b.2).then(a.0.rank().cmp(&b.0.rank())).then(a.1.cmp(b.1))
}

// ── divider rows ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Divider {
    pub divider_id: String,
    /// Container: None = the top of the list.
    pub parent_category_id: Option<String>,
    pub position: i64,
    pub style: String,
    pub label: Option<String>,
    pub emoji: Option<String>,
    /// `#rrggbb` (labelled only); None = the default.
    pub color: Option<String>,
    /// `text` (the channel list) or `calls` (the Calls block). Older APIs send none = `text`.
    #[serde(default = "text_kind")]
    pub list_kind: String,
}

fn text_kind() -> String { "text".into() }

impl Divider {
    pub fn from_json(v: &Value) -> Option<Divider> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned);
        // An unknown style (a newer client's) draws as a line rather than nothing (desktop).
        let style = s("style").filter(|x| is_divider_style(x)).unwrap_or_else(|| "line".into());
        let label_style = is_label_divider_style(&style);
        Some(Divider {
            divider_id: s("divider_id")?,
            parent_category_id: s("parent_category_id"),
            position: v.get("position").and_then(Value::as_i64).unwrap_or(0),
            // Only the labelled style ever shows text / an emoji / a colour.
            label: s("label").filter(|_| label_style),
            emoji: s("emoji").filter(|_| label_style),
            color: s("color").and_then(|c| normalize_divider_color(&c)).filter(|_| label_style),
            list_kind: s("list_kind").filter(|k| k == "calls").unwrap_or_else(text_kind),
            style,
        })
    }

    /// The colour a labelled divider draws in (a malformed value falls back to the default).
    pub fn draw_color(&self) -> String {
        self.color.as_deref().and_then(normalize_divider_color).unwrap_or_else(|| DIVIDER_DEFAULT_COLOR.into())
    }
}

/// Screen-reader text for a divider (`dividerAriaLabel`).
pub fn divider_a11y_label(style: &str, label: Option<&str>) -> String {
    match label { Some(l) if is_label_divider_style(style) && !l.is_empty() => format!("Section: {l}"), _ => "Divider".into() }
}

// ── the tree (channelTree.ts) ───────────────────────────────────────────────────────────────

/// One item in a container: a channel, a divider, or (inside a top-level category) a
/// sub-category with its own channels + dividers.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub id: String,
    pub position: i64,
    /// Sub-categories only: their items.
    pub items: Vec<Node>,
}

impl Node {
    pub fn key(&self) -> String { item_key(self.kind, &self.id) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeCategory {
    pub id: String,
    pub items: Vec<Node>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelTree {
    pub top: Vec<Node>,
    pub categories: Vec<TreeCategory>,
}

/// List keys (desktop's dnd ids): `ch:` / `div:` / `sub:`; `cat:` is a top-level category section.
pub fn item_key(kind: Kind, id: &str) -> String {
    match kind { Kind::Channel => format!("ch:{id}"), Kind::Divider => format!("div:{id}"), Kind::Subcategory => format!("sub:{id}") }
}

pub fn parse_item_key(key: &str) -> Option<(Kind, &str)> {
    if let Some(id) = key.strip_prefix("ch:") { return Some((Kind::Channel, id)); }
    if let Some(id) = key.strip_prefix("div:") { return Some((Kind::Divider, id)); }
    if let Some(id) = key.strip_prefix("sub:") { return Some((Kind::Subcategory, id)); }
    None
}

/// One row of input to the tree: id, container (category / parent), position.
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub parent: Option<String>,
    pub position: i64,
}

fn sort_nodes(v: &mut [Node]) {
    v.sort_by(|a, b| compare_layout_items((a.kind, &a.id, a.position), (b.kind, &b.id, b.position)));
}

/// `buildChannelTree`. Pass TEXT channels and TEXT categories only. Defensive like desktop: a
/// sub-category whose parent is missing or is itself a sub-category is drawn top-level; a channel or
/// divider whose container is missing goes to the top.
pub fn build_tree(channels: &[Entry], categories: &[Entry], dividers: &[Entry]) -> ChannelTree {
    let by_id: HashMap<&str, &Entry> = categories.iter().map(|c| (c.id.as_str(), c)).collect();
    let is_top = |c: &Entry| -> bool {
        match c.parent.as_deref() {
            None => true,
            Some(p) if p == c.id => true,
            Some(p) => by_id.get(p).is_none_or(|parent| parent.parent.is_some()),
        }
    };
    let mut tops: Vec<&Entry> = categories.iter().filter(|c| is_top(c)).collect();
    tops.sort_by(|a, b| a.position.cmp(&b.position).then(a.id.cmp(&b.id)));
    let subs: Vec<&Entry> = categories.iter().filter(|c| !is_top(c)).collect();

    let container = |p: &Option<String>| -> Option<String> { p.as_ref().filter(|p| by_id.contains_key(p.as_str())).cloned() };
    let mut leaves: HashMap<Option<String>, Vec<Node>> = HashMap::new();
    for c in channels {
        leaves.entry(container(&c.parent)).or_default().push(Node { kind: Kind::Channel, id: c.id.clone(), position: c.position, items: vec![] });
    }
    for d in dividers {
        leaves.entry(container(&d.parent)).or_default().push(Node { kind: Kind::Divider, id: d.id.clone(), position: d.position, items: vec![] });
    }
    let mut take = |k: Option<String>| -> Vec<Node> { let mut v = leaves.remove(&k).unwrap_or_default(); sort_nodes(&mut v); v };
    let mut top = take(None);
    sort_nodes(&mut top);
    let mut cats = Vec::new();
    for t in &tops {
        let mut items = take(Some(t.id.clone()));
        for s in subs.iter().filter(|s| s.parent.as_deref() == Some(t.id.as_str())) {
            items.push(Node { kind: Kind::Subcategory, id: s.id.clone(), position: s.position, items: take(Some(s.id.clone())) });
        }
        sort_nodes(&mut items);
        cats.push(TreeCategory { id: t.id.clone(), items });
    }
    ChannelTree { top, categories: cats }
}

/// Every channel id in a list of items (sub-categories included), in display order (`channelsIn`).
pub fn channels_in(items: &[Node]) -> Vec<String> {
    let mut out = Vec::new();
    for it in items {
        match it.kind {
            Kind::Channel => out.push(it.id.clone()),
            Kind::Subcategory => out.extend(it.items.iter().filter(|l| l.kind == Kind::Channel).map(|l| l.id.clone())),
            Kind::Divider => {}
        }
    }
    out
}

/// `dividerVisibility`: a labelled divider is drawn only when the section AFTER it (to the next
/// divider / container end) has a visible channel or sub-category; line / dots / space when EITHER
/// side has one. `keep_empty` (managers): everything is drawn, would-be-hidden ones in `faded`.
pub fn divider_visibility(tree: &ChannelTree, is_label: &dyn Fn(&str) -> bool, keep_empty: bool) -> (HashSet<String>, HashSet<String>) {
    let mut shown = HashSet::new();
    let mut faded = HashSet::new();
    fn walk(items: &[Node], is_label: &dyn Fn(&str) -> bool, keep: bool, shown: &mut HashSet<String>, faded: &mut HashSet<String>) {
        let content = |seg: &[Node]| seg.iter().any(|n| n.kind != Kind::Divider);
        for (i, it) in items.iter().enumerate() {
            if it.kind == Kind::Subcategory { walk(&it.items, is_label, keep, shown, faded); continue; }
            if it.kind != Kind::Divider { continue; }
            let end = (i + 1..items.len()).find(|&j| items[j].kind == Kind::Divider).unwrap_or(items.len());
            let start = (0..i).rev().find(|&j| items[j].kind == Kind::Divider).map_or(0, |j| j + 1);
            let after = content(&items[i + 1..end]);
            let before = content(&items[start..i]);
            let visible = if is_label(&it.id) { after } else { after || before };
            if visible { shown.insert(it.id.clone()); } else if keep { shown.insert(it.id.clone()); faded.insert(it.id.clone()); }
        }
    }
    walk(&tree.top, is_label, keep_empty, &mut shown, &mut faded);
    for c in &tree.categories { walk(&c.items, is_label, keep_empty, &mut shown, &mut faded); }
    (shown, faded)
}

// ── the phone's list: text tree above, every call channel in one block at the bottom ─────────

/// The server channel list as the phone draws it. Owner 2026-11-14 rule kept: every call channel
/// (voice + Calls) sits in ONE block at the bottom (desktop draws them in its Calls panel; the
/// text list there only holds `text` channels, which is exactly the tree here).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListView {
    pub tree: ChannelTree,
    /// Call channel ids in list order (no category first, then category by category, a
    /// category's sub-categories after its own).
    pub calls: Vec<String>,
    /// The Calls block row by row: Calls-category headers, channels and Calls dividers.
    pub calls_rows: Vec<CallsItem>,
    /// Dividers to draw; `faded` = drawn only because the viewer manages channels.
    pub shown_dividers: HashSet<String>,
    pub faded_dividers: HashSet<String>,
}

/// One row of the phone's Calls block (desktop's Calls panel): a Calls-category header, a call
/// channel, or a Calls divider. `section` = the Calls category the row sits in (its collapse).
#[derive(Clone, Debug, PartialEq)]
pub enum CallsRow {
    Header(String),
    Channel(String),
    Divider(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CallsItem {
    pub row: CallsRow,
    pub section: Option<String>,
}

/// Builds the list. A (sub-)category that only held CALL channels disappears (its channels are in
/// the calls block); an empty one keeps its header (a fresh category must show up); Calls
/// categories (`huddle`) never appear above — they head their channels in the Calls block.
pub fn list_view(layout: &ServerLayout, keep_empty: bool) -> ListView {
    let text_cats: Vec<&Category> = layout.categories.iter().filter(|c| c.kind != "huddle").collect();
    let known: HashSet<&str> = layout.categories.iter().map(|c| c.category_id.as_str()).collect();
    let text_known: HashSet<&str> = text_cats.iter().map(|c| c.category_id.as_str()).collect();
    // Which (text) categories only held call channels.
    let mut has_text: HashSet<&str> = HashSet::new();
    let mut has_call: HashSet<&str> = HashSet::new();
    for c in &layout.channels {
        if let Some(p) = c.category_id.as_deref() {
            if is_call_channel(&c.kind) { has_call.insert(p); } else { has_text.insert(p); }
        }
    }
    let parent_of = |id: &str| text_cats.iter().find(|c| c.category_id == id).and_then(|c| c.parent_category_id.clone());
    // A sub-category is dropped when it holds calls and no text; a top-level one also needs no kept sub.
    let sub_dropped = |id: &str| has_call.contains(id) && !has_text.contains(id);
    let kept: Vec<&Category> = text_cats.iter().copied().filter(|c| {
        let id = c.category_id.as_str();
        let is_sub = c.parent_category_id.as_deref().is_some_and(|p| p != id && text_known.contains(p) && parent_of(p).is_none());
        if is_sub { return !sub_dropped(id); }
        let kept_sub = text_cats.iter().any(|s| s.parent_category_id.as_deref() == Some(id) && s.category_id != id && !sub_dropped(&s.category_id));
        !(has_call.contains(id) && !has_text.contains(id) && !kept_sub)
    }).collect();
    let kept_ids: HashSet<&str> = kept.iter().map(|c| c.category_id.as_str()).collect();
    let entry_parent = |p: &Option<String>| p.as_ref().filter(|p| kept_ids.contains(p.as_str())).cloned();
    let chans: Vec<Entry> = layout.channels.iter().filter(|c| !is_call_channel(&c.kind))
        .map(|c| Entry { id: c.channel_id.clone(), parent: entry_parent(&c.category_id), position: c.position }).collect();
    let cats: Vec<Entry> = kept.iter().map(|c| Entry { id: c.category_id.clone(), parent: c.parent_category_id.clone(), position: c.position }).collect();
    let huddle_ids: HashSet<&str> = layout.categories.iter().filter(|c| c.kind == "huddle").map(|c| c.category_id.as_str()).collect();
    // A Calls divider (list_kind `calls`, or one filed in a Calls category) is drawn in the Calls block.
    let is_calls_div = |d: &Divider| d.list_kind == "calls" || d.parent_category_id.as_deref().is_some_and(|p| huddle_ids.contains(p));
    // Dividers of a dropped category go with it (nothing visible next to them anyway).
    let divs: Vec<Entry> = layout.dividers.iter().filter(|d| !is_calls_div(d))
        .filter(|d| d.parent_category_id.as_deref().is_none_or(|p| kept_ids.contains(p) || !text_known.contains(p)))
        .map(|d| Entry { id: d.divider_id.clone(), parent: d.parent_category_id.clone(), position: d.position }).collect();
    let tree = build_tree(&chans, &cats, &divs);
    let label_ids: HashSet<&str> = layout.dividers.iter().filter(|d| is_label_divider_style(&d.style)).map(|d| d.divider_id.as_str()).collect();
    let (mut shown_dividers, mut faded_dividers) = divider_visibility(&tree, &|id| label_ids.contains(id), keep_empty);

    // ── Calls block (desktop ServerContextPanel's Calls list: `buildChannelTree(huddles,
    // huddleCats, callsDividers)`), plus the phone's owner rule: voice / Calls channels filed in a
    // TEXT category are listed here too, right after the top of the block, without a header.
    let mut by_pos: Vec<&Channel> = layout.channels.iter().filter(|c| is_call_channel(&c.kind)).collect();
    by_pos.sort_by(|a, b| a.position.cmp(&b.position).then(a.channel_id.cmp(&b.channel_id)));
    let huddle_cats: Vec<Entry> = layout.categories.iter().filter(|c| c.kind == "huddle")
        .map(|c| Entry { id: c.category_id.clone(), parent: None, position: c.position }).collect();
    let calls_chans: Vec<Entry> = by_pos.iter()
        .filter(|c| c.category_id.as_deref().is_none_or(|p| !known.contains(p) || huddle_ids.contains(p)))
        .map(|c| Entry { id: c.channel_id.clone(), parent: c.category_id.clone().filter(|p| huddle_ids.contains(p.as_str())), position: c.position }).collect();
    let calls_divs: Vec<Entry> = layout.dividers.iter().filter(|d| is_calls_div(d))
        .map(|d| Entry { id: d.divider_id.clone(), parent: d.parent_category_id.clone().filter(|p| huddle_ids.contains(p.as_str())), position: d.position }).collect();
    let calls_tree = build_tree(&calls_chans, &huddle_cats, &calls_divs);
    let (cs, cf) = divider_visibility(&calls_tree, &|id| label_ids.contains(id), keep_empty);
    shown_dividers.extend(cs);
    faded_dividers.extend(cf);
    let mut rows: Vec<CallsItem> = Vec::new();
    let push_leaf = |rows: &mut Vec<CallsItem>, n: &Node, section: Option<&str>| match n.kind {
        Kind::Channel => rows.push(CallsItem { row: CallsRow::Channel(n.id.clone()), section: section.map(str::to_owned) }),
        Kind::Divider if shown_dividers.contains(&n.id) => rows.push(CallsItem { row: CallsRow::Divider(n.id.clone()), section: section.map(str::to_owned) }),
        _ => {}
    };
    for n in &calls_tree.top { push_leaf(&mut rows, n, None); }
    // Call channels filed in text categories, category by category (sub-categories after their parent).
    let mut tops: Vec<&Category> = layout.categories.iter().filter(|c| c.kind != "huddle" && c.parent_category_id.as_deref().is_none_or(|p| !known.contains(p) || p == c.category_id)).collect();
    tops.sort_by_key(|c| c.position);
    let mut subs_of: Vec<&Category> = layout.categories.iter().filter(|c| c.kind != "huddle" && !tops.iter().any(|t| t.category_id == c.category_id)).collect();
    subs_of.sort_by_key(|c| c.position);
    let mut placed: HashSet<&str> = HashSet::new();
    let filed = |rows: &mut Vec<CallsItem>, cat: &str| {
        for c in by_pos.iter().filter(|c| c.category_id.as_deref() == Some(cat)) { rows.push(CallsItem { row: CallsRow::Channel(c.channel_id.clone()), section: None }); }
    };
    for t in &tops {
        filed(&mut rows, &t.category_id);
        placed.insert(&t.category_id);
        for s in subs_of.iter().filter(|s| s.parent_category_id.as_deref() == Some(t.category_id.as_str())) {
            placed.insert(&s.category_id);
            filed(&mut rows, &s.category_id);
        }
    }
    // A sub-category of a sub-category (never sent by the server) still gets its calls listed.
    for s in subs_of.iter().filter(|s| !placed.contains(s.category_id.as_str())) { filed(&mut rows, &s.category_id); }
    // Calls categories, each headed (an ordinary or a DIVIDER category header) over its items.
    for c in &calls_tree.categories {
        rows.push(CallsItem { row: CallsRow::Header(c.id.clone()), section: Some(c.id.clone()) });
        for n in &c.items { push_leaf(&mut rows, n, Some(&c.id)); }
    }
    let calls = rows.iter().filter_map(|r| match &r.row { CallsRow::Channel(id) => Some(id.clone()), _ => None }).collect();
    ListView { tree, calls, calls_rows: rows, shown_dividers, faded_dividers }
}

/// `planCallsDrop` (desktop callsLayout.ts): the destination container's new order with the
/// dragged Calls item next to `over` (at the end when `over` is None / a header), plus the source
/// container's order when it changed containers. Containers: None = the top of the Calls block,
/// Some(id) = a Calls category. Items are `ch:` / `div:` keys; positions renumber `(i+1)*1000`.
pub fn plan_calls_drop(layout: &ServerLayout, drag_key: &str, over_key: Option<&str>, to: Option<&str>) -> Option<Vec<(Option<String>, Vec<String>)>> {
    let huddle_ids: HashSet<&str> = layout.categories.iter().filter(|c| c.kind == "huddle").map(|c| c.category_id.as_str()).collect();
    let order_of = |parent: Option<&str>| -> Vec<(Kind, String, i64)> {
        let mut v: Vec<(Kind, String, i64)> = layout.channels.iter()
            .filter(|c| c.kind == "huddle" && c.category_id.as_deref().filter(|p| huddle_ids.contains(p)) == parent)
            .map(|c| (Kind::Channel, c.channel_id.clone(), c.position))
            .chain(layout.dividers.iter()
                .filter(|d| (d.list_kind == "calls" || d.parent_category_id.as_deref().is_some_and(|p| huddle_ids.contains(p))) && d.parent_category_id.as_deref() == parent)
                .map(|d| (Kind::Divider, d.divider_id.clone(), d.position)))
            .collect();
        v.sort_by(|a, b| compare_layout_items((a.0, &a.1, a.2), (b.0, &b.1, b.2)));
        v
    };
    let (dk, did) = parse_item_key(drag_key)?;
    let from: Option<String> = match dk {
        Kind::Channel => layout.channels.iter().find(|c| c.channel_id == did && c.kind == "huddle")?.category_id.clone().filter(|p| huddle_ids.contains(p.as_str())),
        Kind::Divider => layout.dividers.iter().find(|d| d.divider_id == did)?.parent_category_id.clone(),
        Kind::Subcategory => return None,
    };
    if to.is_some_and(|t| !huddle_ids.contains(t)) { return None; }
    let keys = |v: &[(Kind, String, i64)]| v.iter().map(|(k, id, _)| item_key(*k, id)).collect::<Vec<_>>();
    let mut dest = keys(&order_of(to));
    if from.as_deref() != to { dest.push(drag_key.to_owned()); }
    let at = dest.iter().position(|k| k == drag_key)?;
    let moved = dest.remove(at);
    let idx = over_key.filter(|o| *o != drag_key).and_then(|o| dest.iter().position(|k| k == o).map(|i| if i >= at { i + 1 } else { i })).unwrap_or(dest.len());
    dest.insert(idx.min(dest.len()), moved);
    let mut out = vec![(to.map(str::to_owned), dest)];
    if from.as_deref() != to {
        let src: Vec<String> = keys(&order_of(from.as_deref())).into_iter().filter(|k| k != drag_key).collect();
        out.push((from, src));
    }
    Some(out)
}

/// `PATCH …/channel-layout` body for a Calls drop.
pub fn calls_patch_body(plan: &[(Option<String>, Vec<String>)]) -> Value {
    json!({ "containers": plan.iter().map(|(c, items)| json!({
        "parent_category_id": c, "list_kind": "calls",
        "items": items.iter().filter_map(|k| parse_item_key(k)).map(|(k, id)| json!({ "kind": k.as_str(), "id": id })).collect::<Vec<_>>(),
    })).collect::<Vec<_>>() })
}

// ── drops (layoutDrop.ts) ────────────────────────────────────────────────────────────────────

/// Container key of the top of the list.
pub const TOP: &str = "";
/// Drop target "end of the top of the list" (desktop `UNCATEGORIZED_END_ID`).
pub const END_TOP: &str = "end:top";

/// Ordered item keys per container ("" = top, else a category / sub-category id).
pub type LayoutOrder = BTreeMap<String, Vec<String>>;

/// `layoutOrderFromTree`.
pub fn layout_order(tree: &ChannelTree) -> LayoutOrder {
    // Placeholder rows (`pending:` ids, not real yet) are never part of a write.
    let keys = |v: &[Node]| v.iter().filter(|n| !n.id.starts_with("pending:")).map(Node::key).collect::<Vec<_>>();
    let mut o = LayoutOrder::new();
    o.insert(TOP.into(), keys(&tree.top));
    for c in &tree.categories {
        o.insert(c.id.clone(), keys(&c.items));
        for it in c.items.iter().filter(|i| i.kind == Kind::Subcategory) {
            o.insert(it.id.clone(), keys(&it.items));
        }
    }
    o
}

fn container_of(order: &LayoutOrder, key: &str) -> Option<String> {
    order.iter().find(|(_, v)| v.iter().any(|k| k == key)).map(|(c, _)| c.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropPlan {
    pub order: LayoutOrder,
    /// Containers whose order changed (source first) — the PATCH body.
    pub changed: Vec<String>,
}

/// `planLayoutDrop`: what dropping `active` (`ch:` / `div:` / `sub:`) on `over` does. `after` = the
/// pointer is in the lower half of the target. Targets: [`END_TOP`], `cat:<id>` (end of that
/// category), `sub:<id>` for a channel / divider (INTO it: start when `!after`, else end), any item
/// in the same container (sortable semantics), any item elsewhere (before / after it). A
/// sub-category only ever sits directly inside a top-level category. None = no change / refused.
pub fn plan_layout_drop(start: &LayoutOrder, active: &str, over: &str, after: bool, tops: &HashSet<String>) -> Option<DropPlan> {
    let (akind, aid) = parse_item_key(active)?;
    let source = container_of(start, active)?;
    if over == active { return None; }
    let mut target: Option<String>;
    let mut over_key: Option<String> = None;
    let mut at_start = false;
    if over == END_TOP {
        target = Some(TOP.into());
    } else if let Some(c) = over.strip_prefix("cat:") {
        target = Some(c.into());
    } else {
        let (okind, oid) = parse_item_key(over)?;
        if okind == Kind::Subcategory && akind != Kind::Subcategory {
            target = Some(oid.into());
            at_start = !after;
        } else {
            target = container_of(start, over);
            over_key = Some(over.into());
        }
    }
    if !target.as_ref().is_some_and(|t| start.contains_key(t)) { return None; }
    if akind == Kind::Subcategory {
        let t = target.clone()?;
        if !tops.contains(&t) {
            let sk = item_key(Kind::Subcategory, &t);
            target = container_of(start, &sk);
            over_key = Some(sk);
            at_start = false;
        }
        let t = target.clone()?;
        if !tops.contains(&t) { return None; }
        if t == aid || over_key.as_deref() == Some(active) { return None; }
    }
    let target = target?;
    let mut next = start.clone();
    let without = |c: &str, n: &LayoutOrder| -> Vec<String> { n[c].iter().filter(|k| *k != active).cloned().collect() };
    if target == source && over_key.is_some() {
        let mut list = next[&source].clone();
        let from = list.iter().position(|k| k == active)?;
        let to = list.iter().position(|k| Some(k) == over_key.as_ref())?;
        let item = list.remove(from);
        list.insert(to, item);
        next.insert(source.clone(), list);
    } else {
        let mut list = without(&target, &next);
        let index = match &over_key {
            Some(ok) => list.iter().position(|k| k == ok).map_or(list.len(), |at| at + usize::from(after)),
            None => if at_start { 0 } else { list.len() },
        };
        list.insert(index, active.to_owned());
        if source != target { let s = without(&source, &next); next.insert(source.clone(), s); }
        next.insert(target.clone(), list);
    }
    let mut changed: Vec<String> = Vec::new();
    for c in [&source, &target] {
        if !changed.contains(c) && next[c] != start[c] { changed.push(c.clone()); }
    }
    if changed.is_empty() { return None; }
    Some(DropPlan { order: next, changed })
}

/// The `PATCH /servers/:sid/channel-layout` body for the changed containers.
pub fn layout_patch_body(plan: &DropPlan) -> Value {
    json!({ "containers": plan.changed.iter().map(|c| json!({
        "parent_category_id": if c == TOP { Value::Null } else { Value::String(c.clone()) },
        "items": plan.order[c].iter().filter_map(|k| parse_item_key(k)).map(|(k, id)| json!({ "kind": k.as_str(), "id": id })).collect::<Vec<_>>(),
    })).collect::<Vec<_>>() })
}

/// `applyPlanPositions`: every item in a changed container gets its container and `(i+1)*1000` —
/// what the server writes (channel-layout.ts `planLayoutWrites`).
pub fn plan_positions(plan: &DropPlan) -> HashMap<String, (Option<String>, i64)> {
    let mut out = HashMap::new();
    for c in &plan.changed {
        for (i, k) in plan.order[c].iter().enumerate() {
            out.insert(k.clone(), (if c == TOP { None } else { Some(c.clone()) }, (i as i64 + 1) * 1000));
        }
    }
    out
}

/// Apply a plan to a cached layout (the optimistic update).
pub fn apply_plan(layout: &mut ServerLayout, plan: &DropPlan) {
    let moves = plan_positions(plan);
    for c in &mut layout.channels {
        if let Some((p, pos)) = moves.get(&item_key(Kind::Channel, &c.channel_id)) { c.category_id = p.clone(); c.position = *pos; }
    }
    for c in &mut layout.categories {
        if let Some((p, pos)) = moves.get(&item_key(Kind::Subcategory, &c.category_id)) { c.parent_category_id = p.clone(); c.position = *pos; }
    }
    for d in &mut layout.dividers {
        if let Some((p, pos)) = moves.get(&item_key(Kind::Divider, &d.divider_id)) { d.parent_category_id = p.clone(); d.position = *pos; }
    }
}

/// The OLD API's channel drag (`PATCH …/channels/reorder`): the full (channel, category) list in
/// display order. Only meaningful when the layout has no sub-categories / dividers.
pub fn legacy_channel_order(order: &LayoutOrder, tree: &ChannelTree) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    let push = |c: &str, out: &mut Vec<(String, Option<String>)>| {
        for k in order.get(c).into_iter().flatten() {
            if let Some((Kind::Channel, id)) = parse_item_key(k) { out.push((id.to_owned(), if c == TOP { None } else { Some(c.to_owned()) })); }
        }
    };
    push(TOP, &mut out);
    for cat in &tree.categories { push(&cat.id, &mut out); }
    out
}

// ── TalkBack / keyboard alternative to dragging ─────────────────────────────────────────────

/// One "Move…" destination: label for the sheet + the drop it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveTarget {
    pub label: String,
    pub over: String,
    pub after: bool,
}

/// Every place `active` can be moved to without dragging: up / down within its container, then
/// each other container (its end). Each is a [`plan_layout_drop`] that changes something.
/// `names` maps a category id to what the list shows ("Crafting", "Crafting › Woodworking").
pub fn move_targets(tree: &ChannelTree, active: &str, names: &dyn Fn(&str) -> String) -> Vec<MoveTarget> {
    let order = layout_order(tree);
    let tops: HashSet<String> = tree.categories.iter().map(|c| c.id.clone()).collect();
    let Some(src) = container_of(&order, active) else { return vec![] };
    let Some((akind, _)) = parse_item_key(active) else { return vec![] };
    let mut out = Vec::new();
    let list = &order[&src];
    let i = list.iter().position(|k| k == active).unwrap_or(0);
    let mut push = |label: String, over: String, after: bool| {
        if plan_layout_drop(&order, active, &over, after, &tops).is_some() && !out.iter().any(|t: &MoveTarget| t.over == over && t.after == after) {
            out.push(MoveTarget { label, over, after });
        }
    };
    if i > 0 { push("Move up".into(), list[i - 1].clone(), false); }
    if i + 1 < list.len() { push("Move down".into(), list[i + 1].clone(), true); }
    // "Into" the container it is already in would only mean "to its end": not offered.
    if akind != Kind::Subcategory && src != TOP { push("Move to the top of the list".into(), END_TOP.into(), true); }
    for c in &tree.categories {
        if c.id != src { push(format!("Move into {}", names(&c.id)), format!("cat:{}", c.id), true); }
        if akind != Kind::Subcategory {
            for s in c.items.iter().filter(|n| n.kind == Kind::Subcategory && n.id != src) {
                push(format!("Move into {}", names(&s.id)), s.key(), true);
            }
        }
    }
    out
}

// ── deleting a category (categoryDelete.ts) ─────────────────────────────────────────────────

/// `categoryRestrictsView`: the category's tier takes VIEW_CHANNEL from @everyone or from a holder
/// of any single role (compared with that role base alone), or a member override denies it.
pub fn category_restricts_view(roles: &[AdminRole], overrides: &[Override]) -> bool {
    let view = bits::VIEW_CHANNEL;
    if overrides.iter().any(|o| o.target_kind == "member" && o.deny & view != 0) { return true; }
    let tier = Tier { kind: "category", label: "this category".into(), overrides: overrides.to_vec() };
    for r in roles {
        let subject = Subject::Role { role_id: &r.role_id };
        if !resolve_effective(roles, None, &[], &subject, 0).has(view) { continue; }
        if !resolve_effective(roles, None, std::slice::from_ref(&tier), &subject, 0).has(view) { return true; }
    }
    false
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeleteConfirm {
    pub title: String,
    pub message: String,
    pub hint: Option<String>,
    /// No Delete button at all, just "Got it".
    pub blocked: bool,
}

/// The server's 409 wording (`CATEGORY_PRIVATE_HAS_SUBCATEGORIES`).
pub fn private_parent_message(name: &str) -> String {
    format!("Move or delete the sub-categories in \"{name}\" first. It's private, and deleting it would make them visible to everyone who can see the server.")
}

/// `categoryDeleteConfirm`. `is_private` None = unknown (let the server decide).
pub fn category_delete_confirm(name: &str, is_sub: bool, parent_name: Option<&str>, has_subcategories: bool, is_private: Option<bool>) -> DeleteConfirm {
    if is_sub {
        return DeleteConfirm {
            title: format!("Delete \"{name}\"?"),
            message: format!("Its channels and dividers move up into ‘{}’.", parent_name.unwrap_or("the category")),
            hint: None, blocked: false,
        };
    }
    if has_subcategories && is_private == Some(true) {
        return DeleteConfirm {
            title: format!("Can't delete \"{name}\" yet"),
            message: private_parent_message(name),
            hint: Some("Drag each sub-category into another category, or use \"Move to top level\" in its menu.".into()),
            blocked: true,
        };
    }
    DeleteConfirm {
        title: format!("Delete \"{name}\"?"),
        message: if has_subcategories { "Channels inside will become uncategorized; its sub-categories become categories.".into() } else { "Channels inside will become uncategorized.".into() },
        hint: None, blocked: false,
    }
}

// ── unread rollups (offscreenUnread.ts) ─────────────────────────────────────────────────────

/// One unread anchor in list order: a channel row (`ch:<id>`) or a collapsed (sub-)category header
/// standing in for its channels (`cat:<id>`). kind: 0 quiet, 1 unread, 2 mention.
#[derive(Clone, Debug, PartialEq)]
pub struct UnreadEntry {
    pub key: String,
    pub kind: u8,
    pub mentions: u32,
    /// Header rollups: the sum the header shows (mentions for a mention rollup, unread for an
    /// unread one, 0 for quiet).
    pub count: u32,
    pub channel_id: String,
    pub expand: Option<String>,
}

/// `buildUnreadModel` with sub-categories: a collapsed category rolls up EVERYTHING under it
/// (sub-categories included); under an open category a collapsed sub-category stands in for its own
/// channels. `badge(id)` = (kind, unread, mentions) or None when the channel shows nothing.
pub fn unread_model(tree: &ChannelTree, collapsed: &HashSet<String>, badge: &dyn Fn(&str) -> Option<(u8, u32, u32)>) -> Vec<UnreadEntry> {
    let mut out = Vec::new();
    let row = |id: &str, out: &mut Vec<UnreadEntry>| {
        if let Some((k, _, m)) = badge(id) { out.push(UnreadEntry { key: item_key(Kind::Channel, id), kind: k, mentions: m, count: 0, channel_id: id.to_owned(), expand: None }); }
    };
    let rollup = |cat: &str, ids: &[String], out: &mut Vec<UnreadEntry>| {
        let (mut kind, mut unread, mut mentions, mut first) = (None::<u8>, 0u32, 0u32, None::<String>);
        for id in ids {
            let Some((k, u, m)) = badge(id) else { continue };
            kind = Some(kind.map_or(k, |x| x.max(k)));
            unread += u;
            mentions += m;
            first.get_or_insert_with(|| id.clone());
        }
        if let (Some(k), Some(f)) = (kind, first) {
            let count = match k { 2 => mentions, 1 => unread, _ => 0 };
            out.push(UnreadEntry { key: format!("cat:{cat}"), kind: k, mentions, count, channel_id: f, expand: Some(cat.to_owned()) });
        }
    };
    for n in tree.top.iter().filter(|n| n.kind == Kind::Channel) { row(&n.id, &mut out); }
    for c in &tree.categories {
        if collapsed.contains(&c.id) { rollup(&c.id, &channels_in(&c.items), &mut out); continue; }
        for n in &c.items {
            match n.kind {
                Kind::Channel => row(&n.id, &mut out),
                Kind::Subcategory => {
                    let ids = channels_in(&n.items);
                    if collapsed.contains(&n.id) { rollup(&n.id, &ids, &mut out) } else { for id in &ids { row(id, &mut out) } }
                }
                Kind::Divider => {}
            }
        }
    }
    out
}

/// What a collapsed header shows (`subUnread`): the rollup entry of `cat:<id>`, if any.
pub fn header_rollup(tree: &ChannelTree, category_id: &str, badge: &dyn Fn(&str) -> Option<(u8, u32, u32)>) -> Option<(u8, u32)> {
    let mut set = HashSet::new();
    set.insert(category_id.to_owned());
    let ids: Vec<String> = tree.categories.iter().find(|c| c.id == category_id).map(|c| channels_in(&c.items))
        .or_else(|| tree.categories.iter().flat_map(|c| c.items.iter()).find(|n| n.kind == Kind::Subcategory && n.id == category_id).map(|s| channels_in(&s.items)))?;
    let (mut kind, mut unread, mut mentions) = (None::<u8>, 0u32, 0u32);
    for id in &ids {
        let Some((k, u, m)) = badge(id) else { continue };
        kind = Some(kind.map_or(k, |x| x.max(k)));
        unread += u;
        mentions += m;
    }
    kind.map(|k| (k, match k { 2 => mentions, 1 => unread, _ => 0 }))
}

/// Breadcrumb a category shows in pickers: "Parent › emoji Sub" for a sub-category.
pub fn category_path(categories: &[Category], id: &str) -> Option<String> {
    let c = categories.iter().find(|c| c.category_id == id)?;
    let own = match c.icon_emoji.as_deref().filter(|e| !e.is_empty()) { Some(e) => format!("{e} {}", c.name), None => c.name.clone() };
    match c.parent_category_id.as_deref().filter(|p| *p != id).and_then(|p| categories.iter().find(|x| x.category_id == p)) {
        Some(parent) => Some(format!("{} › {own}", parent.name)),
        None => Some(own),
    }
}

#[cfg(test)]
#[path = "channel_layout_tests.rs"]
mod tests;
