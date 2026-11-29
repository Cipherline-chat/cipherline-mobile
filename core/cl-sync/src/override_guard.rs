//! The channel / category permission editor's guard and LIVE preview (desktop
//! `components/server/channelPerms/editorGuard.ts`, `effectivePermissions.ts` + the row logic of
//! `ChannelPermissionEditor.tsx`): what the signed-in user may change (UI gating only — the server's
//! override guard is the authority), why a target is locked, the effective result of every
//! permission under the UNSAVED draft, the "Same as inherited" marker, a preview-as-member, and the
//! "you won't see this channel yourself" warning. All pure over the cached roles / roster plus the
//! overrides the editor already holds, so it is unit-tested without a server.
use std::collections::BTreeMap;

use crate::server_admin::{bits, describe_reason, has, resolve_effective, AdminRole, Override, Subject, Tier};

/// A member as the guard / preview sees them.
#[derive(Clone, Debug)]
pub struct GuardMember {
    pub user_id: String,
    pub role_ids: Vec<String>,
    pub muted_until_ms: Option<i64>,
}

pub fn role_key(id: &str) -> String { format!("role:{id}") }
pub fn member_key(id: &str) -> String { format!("member:{id}") }

const SCOPE_BITS: u64 = bits::VIEW_CHANNEL | bits::MANAGE_CHANNELS;

pub struct GuardInput<'a> {
    pub roles: &'a [AdminRole],
    pub members: &'a [GuardMember],
    pub owner_user_id: Option<&'a str>,
    pub current_user_id: Option<&'a str>,
    /// The caller's resolved SERVER-level bits (owner / admin verdict, fallback for `editable`).
    pub my_permissions: u64,
    /// Overrides as currently saved for the edited target.
    pub baseline: &'a [Override],
    /// `channel` | `category`.
    pub scope: &'static str,
    /// The tiers the edited target inherits (a channel's parent category).
    pub inherited: &'a [Tier],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guard {
    /// Owner or ADMINISTRATOR: nothing is gated.
    pub privileged: bool,
    /// The bits the caller may change (a bit they do not hold HERE cannot be changed either way).
    pub editable: u64,
    /// `role:<id>` / `member:<id>` → why that target is read-only for the caller.
    pub locked: BTreeMap<String, String>,
    pub can_manage_here: bool,
}

fn tier_of(scope: &'static str, label: &str, draft: &[Override], omit: Option<&str>) -> Tier {
    Tier {
        kind: scope,
        label: label.to_owned(),
        overrides: draft.iter().filter(|o| omit != Some(format!("{}:{}", o.target_kind, o.target_id).as_str())).cloned().collect(),
    }
}

fn subject_of<'a>(m: Option<&'a GuardMember>, user_id: &'a str) -> Subject<'a> {
    match m {
        Some(m) => Subject::Member { user_id: &m.user_id, role_ids: &m.role_ids, muted_until_ms: m.muted_until_ms },
        None => Subject::Member { user_id, role_ids: &[], muted_until_ms: None },
    }
}

/// The caller's effective bits in the target for an arbitrary override set of it — what the server
/// sees as "before" at each step of a save. `None` when the caller has no roster row.
pub fn resolve_mine(input: &GuardInput, draft: &[Override], now_ms: i64) -> Option<u64> {
    let me = input.members.iter().find(|m| Some(m.user_id.as_str()) == input.current_user_id)?;
    let label = if input.scope == "channel" { "this channel" } else { "this category" };
    let mut tiers: Vec<Tier> = input.inherited.to_vec();
    tiers.push(tier_of(input.scope, label, draft, None));
    Some(resolve_effective(input.roles, input.owner_user_id, &tiers, &subject_of(Some(me), &me.user_id), now_ms).perms)
}

pub fn compute_guard(input: &GuardInput, now_ms: i64) -> Guard {
    let privileged = input.current_user_id.is_some() && input.current_user_id == input.owner_user_id
        || has(input.my_permissions, bits::ADMINISTRATOR)
        || input.my_permissions == bits::ALL;
    if privileged {
        return Guard { privileged, editable: !0u64, locked: BTreeMap::new(), can_manage_here: true };
    }
    let pos = |id: &str| input.roles.iter().find(|r| r.role_id == id).map_or(-1, |r| r.position);
    let highest_of = |ids: &[String]| ids.iter().map(|i| pos(i)).max().unwrap_or(-1);
    let me = input.members.iter().find(|m| Some(m.user_id.as_str()) == input.current_user_id);
    let my_highest = me.map_or(-1, |m| highest_of(&m.role_ids));
    let mut locked = BTreeMap::new();
    // Hierarchy: STRICTLY below (equal is locked too, as the server enforces). @everyone is always below.
    for r in input.roles.iter().filter(|r| !r.is_everyone) {
        if r.position >= my_highest { locked.insert(role_key(&r.role_id), "At or above your highest role".to_owned()); }
    }
    for m in input.members {
        if Some(m.user_id.as_str()) == input.owner_user_id { locked.insert(member_key(&m.user_id), "Server owner".into()); }
        else if Some(m.user_id.as_str()) != input.current_user_id && highest_of(&m.role_ids) >= my_highest {
            locked.insert(member_key(&m.user_id), "Has a role at or above yours".into());
        }
    }
    let mine = resolve_mine(input, input.baseline, now_ms).unwrap_or(input.my_permissions);
    let can_manage_here = mine & SCOPE_BITS == SCOPE_BITS;
    Guard { privileged, editable: if can_manage_here { mine } else { 0 }, locked, can_manage_here }
}

/// One permission's result for the selected target under the draft.
#[derive(Clone, Debug, PartialEq)]
pub struct BitView {
    pub bit: u64,
    pub allowed: bool,
    pub why: String,
    /// The target is on Inherit for this bit, so the result is what it inherits.
    pub inherits: bool,
    /// An explicit Allow / Deny that changes nothing: the target would get the same by inheriting.
    pub redundant: bool,
    /// The caller cannot change this bit here (they do not hold it).
    pub cant_change: bool,
}

pub struct PreviewInput<'a> {
    pub roles: &'a [AdminRole],
    pub owner_user_id: Option<&'a str>,
    pub members: &'a [GuardMember],
    pub scope: &'static str,
    pub inherited: &'a [Tier],
    /// The UNSAVED draft.
    pub draft: &'a [Override],
    /// The selected target (`role` | `member`, id).
    pub target: (&'a str, &'a str),
    /// "Preview as member": show this member's result instead of the selected target's.
    pub preview_member: Option<&'a str>,
    pub bits: &'a [u64],
    pub editable: u64,
}

/// The effective result of every shown permission under the draft (desktop's row logic): `effSel`
/// the selected target under the draft, `inhSel` the same with that target's own row left out (what
/// Inherit would give), `effPreview` a member picked in the preview selector.
pub fn preview_bits(i: &PreviewInput, now_ms: i64) -> Vec<BitView> {
    let label = if i.scope == "channel" { "this channel" } else { "this category" };
    let key = format!("{}:{}", i.target.0, i.target.1);
    let member = |id: &str| i.members.iter().find(|m| m.user_id == id);
    let subj_sel: Subject = if i.target.0 == "role" { Subject::Role { role_id: i.target.1 } } else { subject_of(member(i.target.1), i.target.1) };
    let with = |omit: Option<&str>| { let mut t: Vec<Tier> = i.inherited.to_vec(); t.push(tier_of(i.scope, label, i.draft, omit)); t };
    let eff = resolve_effective(i.roles, i.owner_user_id, &with(None), &subj_sel, now_ms);
    let inh = resolve_effective(i.roles, i.owner_user_id, &with(Some(key.as_str())), &subj_sel, now_ms);
    let eff_preview = i.preview_member.and_then(member).map(|m| resolve_effective(i.roles, i.owner_user_id, &with(None), &subject_of(Some(m), &m.user_id), now_ms));
    let entry = i.draft.iter().find(|o| o.target_kind == i.target.0 && o.target_id == i.target.1);
    i.bits.iter().map(|&bit| {
        let tri: i32 = entry.map_or(0, |o| if has(o.allow, bit) { 1 } else if has(o.deny, bit) { -1 } else { 0 });
        let shown = eff_preview.as_ref().unwrap_or(if tri == 0 { &inh } else { &eff });
        let redundant = eff_preview.is_none() && tri != 0 && eff.short_circuit.is_none() && inh.has(bit) == (tri > 0);
        BitView { bit, allowed: shown.has(bit), why: describe_reason(&shown.explain(bit)), inherits: eff_preview.is_none() && tri == 0, redundant, cant_change: bit & !i.editable != 0 }
    }).collect()
}

/// Would the person editing still see the target after saving this draft? (Owner / admins always do.)
pub fn self_lockout(input: &GuardInput, guard: &Guard, draft: &[Override], now_ms: i64) -> bool {
    if guard.privileged { return false; }
    let Some(me_id) = input.current_user_id else { return false };
    if !input.members.iter().any(|m| m.user_id == me_id) { return false; }
    resolve_mine(input, draft, now_ms).is_some_and(|p| p & bits::VIEW_CHANNEL == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERYONE_BITS: u64 = bits::VIEW_CHANNEL | bits::SEND_MESSAGES;

    fn role(id: &str, name: &str, pos: i64, perms: u64, everyone: bool) -> AdminRole {
        AdminRole { role_id: id.into(), name: name.into(), color: -1, position: pos, permissions: perms, mentionable: false, hoisted: false, is_everyone: everyone, icon: Default::default(), secondary_color: None }
    }
    fn member(id: &str, roles: &[&str]) -> GuardMember { GuardMember { user_id: id.into(), role_ids: roles.iter().map(|s| s.to_string()).collect(), muted_until_ms: None } }
    fn ov(k: &str, id: &str, a: u64, d: u64) -> Override { Override { target_kind: k.into(), target_id: id.into(), allow: a, deny: d } }

    fn fixture() -> (Vec<AdminRole>, Vec<GuardMember>) {
        let roles = vec![
            role("ev", "@everyone", 0, EVERYONE_BITS, true),
            role("mod", "Mod", 5, bits::MANAGE_CHANNELS, false),
            role("jr", "Junior", 3, 0, false),
            role("boss", "Boss", 9, 0, false),
        ];
        let members = vec![member("me", &["mod"]), member("low", &["jr"]), member("peer", &["mod"]), member("top", &["boss"]), member("own", &[])];
        (roles, members)
    }

    fn input<'a>(roles: &'a [AdminRole], members: &'a [GuardMember], baseline: &'a [Override], inherited: &'a [Tier]) -> GuardInput<'a> {
        GuardInput { roles, members, owner_user_id: Some("own"), current_user_id: Some("me"), my_permissions: bits::MANAGE_CHANNELS | EVERYONE_BITS, baseline, scope: "channel", inherited }
    }

    #[test]
    fn owner_and_admin_are_never_gated() {
        let (roles, members) = fixture();
        let mut i = input(&roles, &members, &[], &[]);
        i.current_user_id = Some("own");
        let g = compute_guard(&i, 0);
        assert!(g.privileged && g.editable == !0 && g.locked.is_empty() && g.can_manage_here);
        let mut a = input(&roles, &members, &[], &[]);
        a.my_permissions = bits::ADMINISTRATOR;
        assert!(compute_guard(&a, 0).privileged);
    }

    #[test]
    fn hierarchy_locks_roles_and_members_at_or_above_the_caller() {
        let (roles, members) = fixture();
        let g = compute_guard(&input(&roles, &members, &[], &[]), 0);
        assert!(!g.privileged);
        assert_eq!(g.locked.get("role:mod").map(String::as_str), Some("At or above your highest role"), "equal is locked too");
        assert_eq!(g.locked.get("role:boss").map(String::as_str), Some("At or above your highest role"));
        assert!(!g.locked.contains_key("role:jr"), "strictly below is editable");
        assert!(!g.locked.contains_key("role:ev"), "@everyone is always below");
        assert_eq!(g.locked.get("member:own").map(String::as_str), Some("Server owner"));
        assert_eq!(g.locked.get("member:top").map(String::as_str), Some("Has a role at or above yours"));
        assert_eq!(g.locked.get("member:peer").map(String::as_str), Some("Has a role at or above yours"));
        assert!(!g.locked.contains_key("member:low"));
        assert!(!g.locked.contains_key("member:me"), "your own member override is editable, within the diff rule");
    }

    #[test]
    fn editable_bits_are_what_the_caller_holds_in_the_target() {
        let (roles, members) = fixture();
        let g = compute_guard(&input(&roles, &members, &[], &[]), 0);
        assert!(g.can_manage_here);
        assert_eq!(g.editable & bits::SEND_MESSAGES, bits::SEND_MESSAGES);
        assert_eq!(g.editable & bits::BAN_MEMBERS, 0, "a bit you do not hold cannot be changed either way");
        // A deny on the caller's own role in this channel removes the bit from what they can change.
        let base = vec![ov("role", "mod", 0, bits::SEND_MESSAGES)];
        let g2 = compute_guard(&input(&roles, &members, &base, &[]), 0);
        assert_eq!(g2.editable & bits::SEND_MESSAGES, 0);
        // Without VIEW_CHANNEL or MANAGE_CHANNELS here the server refuses every write: nothing editable.
        let base = vec![ov("role", "ev", 0, bits::VIEW_CHANNEL)];
        let g3 = compute_guard(&input(&roles, &members, &base, &[]), 0);
        assert!(!g3.can_manage_here && g3.editable == 0);
    }

    #[test]
    fn the_draft_previews_live_with_inherited_and_redundant_markers() {
        let (roles, members) = fixture();
        let bitsv = [bits::VIEW_CHANNEL, bits::SEND_MESSAGES];
        let draft = vec![ov("role", "ev", 0, bits::SEND_MESSAGES), ov("role", "jr", bits::SEND_MESSAGES, 0)];
        let pi = |target: (&'static str, &'static str), preview: Option<&'static str>, d: &'static [Override]| -> Vec<BitView> {
            preview_bits(&PreviewInput { roles: &roles, owner_user_id: Some("own"), members: &members, scope: "channel", inherited: &[], draft: d, target, preview_member: preview, bits: &bitsv, editable: !0 }, 0)
        };
        let draft: &'static [Override] = Box::leak(draft.into_boxed_slice());
        // @everyone: SEND denied in the draft (not yet saved) -> the row shows it NOW.
        let v = pi(("role", "ev"), None, draft);
        assert!(v[0].allowed && v[0].inherits, "VIEW untouched: inherits the base grant");
        assert!(!v[1].allowed && !v[1].inherits && !v[1].redundant, "an unsaved explicit deny shows its effect at once");
        // Junior: explicit Allow of SEND, but @everyone's draft deny is beaten by the role allow -> allowed, not redundant.
        let v = pi(("role", "jr"), None, draft);
        assert!(v[1].allowed && !v[1].redundant);
        // Redundant: an explicit allow that inheriting already gives.
        let d2: &'static [Override] = Box::leak(vec![ov("role", "jr", bits::VIEW_CHANNEL, 0)].into_boxed_slice());
        let v = pi(("role", "jr"), None, d2);
        assert!(v[0].redundant, "Allow VIEW where @everyone already gives it: Same as inherited");
        // Preview as a member: that person's result replaces the selected target's (low = Junior).
        let v = pi(("role", "ev"), Some("low"), draft);
        assert!(v[1].allowed && !v[1].inherits, "low holds Junior, whose allow beats @everyone's deny");
        let v = pi(("role", "ev"), Some("peer"), draft);
        assert!(!v[1].allowed);
        // The owner short-circuits everything.
        let v = pi(("role", "ev"), Some("own"), draft);
        assert!(v.iter().all(|b| b.allowed) && v[0].why.contains("Server owner"));
    }

    #[test]
    fn cant_change_marks_bits_the_caller_lacks() {
        let (roles, members) = fixture();
        let draft: Vec<Override> = vec![];
        let v = preview_bits(&PreviewInput { roles: &roles, owner_user_id: None, members: &members, scope: "channel", inherited: &[], draft: &draft, target: ("role", "ev"), preview_member: None, bits: &[bits::SEND_MESSAGES, bits::BAN_MEMBERS], editable: bits::SEND_MESSAGES }, 0);
        assert!(!v[0].cant_change && v[1].cant_change);
    }

    #[test]
    fn warns_when_the_draft_would_lock_the_caller_out() {
        let (roles, members) = fixture();
        let i = input(&roles, &members, &[], &[]);
        let g = compute_guard(&i, 0);
        assert!(!self_lockout(&i, &g, &[], 0));
        // Making it private (@everyone VIEW denied) with nothing letting the caller back in.
        assert!(self_lockout(&i, &g, &[ov("role", "ev", 0, bits::VIEW_CHANNEL)], 0));
        // Keeping their own role in lets them see it.
        assert!(!self_lockout(&i, &g, &[ov("role", "ev", 0, bits::VIEW_CHANNEL), ov("role", "mod", bits::VIEW_CHANNEL, 0)], 0));
        let mut o = input(&roles, &members, &[], &[]);
        o.current_user_id = Some("own");
        let go = compute_guard(&o, 0);
        assert!(!self_lockout(&o, &go, &[ov("role", "ev", 0, bits::VIEW_CHANNEL)], 0), "the owner always sees");
    }
}

// ── engine glue: the editor's context + one call per redraw ───────────────────────────────

use std::sync::{Mutex, OnceLock};

use crate::engine::Engine;
use crate::server_admin::{channel_permission_rows, ChannelKind};
use crate::Result;

#[derive(Clone)]
struct Ctx {
    roles: Vec<AdminRole>,
    members: Vec<GuardMember>,
    owner: Option<String>,
    me: Option<String>,
    my_permissions: u64,
    inherited: Vec<Tier>,
}

fn ctxs() -> &'static Mutex<std::collections::HashMap<String, Ctx>> {
    static C: OnceLock<Mutex<std::collections::HashMap<String, Ctx>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn ctx_key(server_id: &str, scope: &str, id: Option<&str>) -> String { format!("{server_id}|{scope}|{}", id.unwrap_or("new")) }

/// What the editor needs to say once it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorOpen {
    /// The parent category's name when this channel inherits one ("Sync with ‘Name’").
    pub category_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorView {
    pub privileged: bool,
    pub can_manage_here: bool,
    pub editable: u64,
    pub locked: Vec<(String, String)>,
    pub self_lockout: bool,
    /// One per bit of the channel kind, in editor order.
    pub rows: Vec<BitView>,
}

impl Engine {
    /// Load what the guard and the live preview resolve against: roles, roster, owner, my server
    /// bits and — for a channel in a category — that category's overrides (the tier it inherits).
    /// Call when the editor opens; `override_editor_view` is then pure and instant.
    pub async fn override_editor_open(&self, server_id: &str, scope: &str, id: Option<&str>, category_id: Option<&str>) -> Result<EditorOpen> {
        let roles = if self.admin_roles(server_id).is_empty() { self.refresh_admin_roles(server_id).await? } else { self.admin_roles(server_id) };
        let roster = self.refresh_roster(server_id, false).await?;
        let _ = self.refresh_server_perms(server_id).await;
        let layout = self.server_layout(server_id).unwrap_or_default();
        // The tiers the target inherits, OUTERMOST first: a channel in a sub-category inherits the
        // sub-category, which inherits its parent category (sub-categories nest).
        // A category not created yet (id None, channel-create lane): `category_id` is the parent it will go in.
        let start = if scope == "channel" { category_id.map(str::to_owned) } else { match id { Some(c) => layout.categories.iter().find(|x| x.category_id == c).and_then(|x| x.parent_category_id.clone()), None => category_id.map(str::to_owned) } };
        let mut chain: Vec<String> = Vec::new();
        let mut cur = start;
        while let Some(cat) = cur {
            if chain.contains(&cat) || chain.len() >= 6 { break; }
            cur = layout.categories.iter().find(|x| x.category_id == cat).and_then(|x| x.parent_category_id.clone());
            chain.push(cat);
        }
        chain.reverse();
        let mut inherited: Vec<Tier> = Vec::new();
        let mut category_name = None;
        for cat in &chain {
            let name = layout.categories.iter().find(|c| c.category_id == *cat).map(|c| c.name.clone()).unwrap_or_default();
            inherited.push(Tier { kind: "category", label: format!("‘{name}’ category"), overrides: self.list_overrides(server_id, "category", cat).await.unwrap_or_default() });
            if scope == "channel" && Some(cat.as_str()) == category_id { category_name = Some(name); }
        }
        let owner = self.servers().and_then(|l| l.into_iter().find(|s| s.server_id == server_id)).and_then(|s| s.owner_user_id);
        let ctx = Ctx {
            roles,
            members: roster.members.iter().map(|m| GuardMember { user_id: m.user_id.clone(), role_ids: m.role_ids.clone(), muted_until_ms: None }).collect(),
            owner, me: self.user_id(), my_permissions: self.server_perms(server_id), inherited,
        };
        ctxs().lock().unwrap_or_else(|e| e.into_inner()).insert(ctx_key(server_id, scope, id), ctx);
        Ok(EditorOpen { category_name })
    }

    /// The guard + per-permission result of the UNSAVED draft for the selected target. `baseline`
    /// is what the server has now; `kind` picks the permission rows. Empty until `open` ran.
    #[allow(clippy::too_many_arguments)]
    pub fn override_editor_view(&self, server_id: &str, scope: &str, id: Option<&str>, kind: &str, baseline: &[Override], draft: &[Override], selected: Option<(&str, &str)>, preview_member: Option<&str>) -> EditorView {
        let Some(c) = ctxs().lock().unwrap_or_else(|e| e.into_inner()).get(&ctx_key(server_id, scope, id)).cloned() else { return EditorView::default() };
        let now = cl_net::api::now_ms();
        let scope_s: &'static str = if scope == "category" { "category" } else { "channel" };
        let input = GuardInput { roles: &c.roles, members: &c.members, owner_user_id: c.owner.as_deref(), current_user_id: c.me.as_deref(), my_permissions: c.my_permissions, baseline, scope: scope_s, inherited: &c.inherited };
        let guard = compute_guard(&input, now);
        let rows_def = channel_permission_rows(ChannelKind::parse(kind));
        let bits_v: Vec<u64> = rows_def.iter().map(|r| r.bit).collect();
        let rows = selected.map(|t| preview_bits(&PreviewInput { roles: &c.roles, owner_user_id: c.owner.as_deref(), members: &c.members, scope: scope_s, inherited: &c.inherited, draft, target: t, preview_member, bits: &bits_v, editable: guard.editable }, now)).unwrap_or_default();
        EditorView {
            self_lockout: self_lockout(&input, &guard, draft, now),
            privileged: guard.privileged, can_manage_here: guard.can_manage_here, editable: guard.editable,
            locked: guard.locked.into_iter().collect(), rows,
        }
    }
}
