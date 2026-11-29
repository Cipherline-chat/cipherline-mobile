//! Role editor: what a role really gives its members, and where each permission comes from.
//!
//! Owner 2026-11-19: "Roles don't do a good job of showing you what they inherit from other roles
//! below it." The server's rule (apps/api `PermissionsService.resolveServerPermissions`, mirrored
//! bit-exactly by `server_admin::resolve_effective`) is:
//!
//!   member permissions = @everyone OR every role the member holds; ADMINISTRATOR → everything.
//!
//! So a role inherits from exactly ONE other role: @everyone, which every member holds. Roles
//! positioned BELOW a role pass nothing up to it — position only decides who may manage whom
//! (and whose colour wins). A member who holds several roles gets all of them combined. This
//! module computes that, per permission, with the server's resolver, so the editor can show
//! "this role" / "from @everyone" / "Administrator" / "from <another role>" (when previewing a
//! member who also holds that role) honestly — never an inheritance that does not exist.
use crate::server_admin::{bits, has, resolve_effective, AdminRole, Subject};

/// Where an effective permission comes from, strongest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// This role's own bit (the only thing its editor can change).
    Own,
    /// ADMINISTRATOR (held by the named role) turns everything on.
    Admin(String),
    /// @everyone grants it: every member has it whether or not this role does.
    Everyone,
    /// Another role in the preview combination grants it (its name).
    Role(String),
    /// Nobody in the combination grants it.
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermLine {
    pub bit: u64,
    /// This role's own bit (the toggle's state).
    pub own: bool,
    /// What a member holding this role (+ the previewed roles) ends up with.
    pub effective: bool,
    pub source: Source,
    /// Other grants of the same bit beyond the main source (names; "@everyone" included).
    pub also: Vec<String>,
}

/// Every role, positions as the API sends them, with `role_id`'s permissions replaced by the
/// editor's unsaved `draft_bits`.
fn with_draft(roles: &[AdminRole], role_id: &str, draft_bits: u64) -> Vec<AdminRole> {
    roles.iter().map(|r| if r.role_id == role_id { AdminRole { permissions: draft_bits, ..r.clone() } } else { r.clone() }).collect()
}

fn mention(name: &str) -> String { if name.starts_with('@') { name.to_owned() } else { format!("@{name}") } }

/// Per permission bit (in `bits_in_order`), the effective state for a member holding `role_id`
/// plus `preview` (other role ids), and where it comes from. The effective set is exactly the
/// server resolver's answer for such a member (no channel overrides, no timeout).
pub fn role_permission_lines(roles: &[AdminRole], role_id: &str, draft_bits: u64, preview: &[String], bits_in_order: &[u64]) -> Vec<PermLine> {
    let roles = with_draft(roles, role_id, draft_bits);
    let Some(me) = roles.iter().find(|r| r.role_id == role_id) else { return vec![] };
    let everyone = roles.iter().find(|r| r.is_everyone);
    let mut held: Vec<String> = Vec::new();
    if !me.is_everyone { held.push(me.role_id.clone()); }
    for p in preview { if p != role_id && !held.contains(p) && roles.iter().any(|r| &r.role_id == p && !r.is_everyone) { held.push(p.clone()); } }
    let res = resolve_effective(&roles, None, &[], &Subject::Member { user_id: "\u{0}preview", role_ids: &held, muted_until_ms: None }, 0);
    // Others in the combination, highest position first (desktop names the highest role).
    let mut others: Vec<&AdminRole> = held.iter().filter(|id| *id != role_id).filter_map(|id| roles.iter().find(|r| &r.role_id == id)).collect();
    others.sort_by(|a, b| b.position.cmp(&a.position));
    // Who holds ADMINISTRATOR in the combination (this role first, then @everyone, then the highest other).
    let admin_by: Option<String> = if has(me.permissions, bits::ADMINISTRATOR) { Some(if me.is_everyone { "@everyone".into() } else { me.name.clone() }) }
        else if everyone.is_some_and(|e| has(e.permissions, bits::ADMINISTRATOR)) { Some("@everyone".into()) }
        else { others.iter().find(|r| has(r.permissions, bits::ADMINISTRATOR)).map(|r| r.name.clone()) };
    bits_in_order.iter().map(|&bit| {
        let own = has(me.permissions, bit);
        let via_everyone = !me.is_everyone && everyone.is_some_and(|e| has(e.permissions, bit));
        let granting: Vec<String> = others.iter().filter(|r| has(r.permissions, bit)).map(|r| r.name.clone()).collect();
        let effective = res.has(bit);
        let source = if own { Source::Own }
            else if let Some(a) = admin_by.clone().filter(|_| effective) { Source::Admin(a) }
            else if via_everyone { Source::Everyone }
            else if let Some(n) = granting.first() { Source::Role(n.clone()) }
            else { Source::Off };
        let mut also = Vec::new();
        if !matches!(source, Source::Everyone) && via_everyone { also.push("@everyone".to_owned()); }
        for n in &granting { if source != Source::Role(n.clone()) { also.push(mention(n)); } }
        PermLine { bit, own, effective, source, also }
    }).collect()
}

/// The role's place in the ladder and the one-paragraph "what it builds on" summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleSummary {
    /// Roles above it, nearest first (they can manage it).
    pub above: Vec<String>,
    /// Roles below it, nearest first (it can manage them with Manage Roles).
    pub below: Vec<String>,
    /// Permissions only @everyone gives (this role does not set them itself).
    pub from_everyone: u32,
    /// Permissions this role sets itself.
    pub own: u32,
    /// Of `own`, how many @everyone already gives.
    pub own_redundant: u32,
    pub admin: bool,
    pub headline: String,
    pub detail: String,
}

pub fn role_summary(roles: &[AdminRole], role_id: &str, draft_bits: u64, bits_in_order: &[u64]) -> Option<RoleSummary> {
    let roles = with_draft(roles, role_id, draft_bits);
    let me = roles.iter().find(|r| r.role_id == role_id)?;
    let everyone_bits = roles.iter().find(|r| r.is_everyone).map(|r| r.permissions).unwrap_or(0);
    let mut ladder: Vec<&AdminRole> = roles.iter().filter(|r| !r.is_everyone).collect();
    ladder.sort_by(|a, b| b.position.cmp(&a.position).then(a.role_id.cmp(&b.role_id)));
    let (above, below) = if me.is_everyone { (ladder.iter().map(|r| r.name.clone()).rev().collect(), vec![]) } else {
        let i = ladder.iter().position(|r| r.role_id == role_id).unwrap_or(0);
        (ladder[..i].iter().rev().map(|r| r.name.clone()).collect(), ladder[i + 1..].iter().map(|r| r.name.clone()).collect())
    };
    let own = bits_in_order.iter().filter(|&&b| has(me.permissions, b)).count() as u32;
    let own_redundant = if me.is_everyone { 0 } else { bits_in_order.iter().filter(|&&b| has(me.permissions, b) && has(everyone_bits, b)).count() as u32 };
    let from_everyone = if me.is_everyone { 0 } else { bits_in_order.iter().filter(|&&b| !has(me.permissions, b) && has(everyone_bits, b)).count() as u32 };
    let admin = has(me.permissions, bits::ADMINISTRATOR);
    let plural = |n: u32, w: &str| if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") };
    let (headline, detail) = if me.is_everyone {
        ("The base every member starts from".to_owned(),
         format!("Every member has these {}. Each role adds its own on top; a member with several roles gets all of them combined.", plural(own, "permission")))
    } else if admin {
        ("Administrator: everything".to_owned(),
         "Members with this role can do anything in the server, whatever @everyone, their other roles or channel settings say.".to_owned())
    } else {
        ("Builds on @everyone".to_owned(),
         format!("Members get @everyone's {} plus {} from this role. Roles below it don't pass anything up: a member with several roles gets all of them combined.",
            plural(from_everyone + own_redundant, "permission"), if own > own_redundant { format!("{} more", own - own_redundant) } else { "nothing more".to_owned() }))
    };
    Some(RoleSummary { above, below, from_everyone, own, own_redundant, admin, headline, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_admin::bits::*;

    fn role(id: &str, name: &str, pos: i64, perms: u64, everyone: bool) -> AdminRole {
        AdminRole { role_id: id.into(), name: name.into(), position: pos, permissions: perms, is_everyone: everyone, color: -1, ..Default::default() }
    }
    /// The 4-role ladder used on the emulator: Admin > Moderator > Helper > Member, then @everyone.
    fn ladder() -> Vec<AdminRole> {
        vec![
            role("ev", "@everyone", 0, VIEW_CHANNEL | SEND_MESSAGES | CONNECT | SPEAK, true),
            role("member", "Member", 1, ATTACH_FILES | EMBED_LINKS, false),
            role("helper", "Helper", 2, MANAGE_MESSAGES | SEND_MESSAGES, false),
            role("mod", "Moderator", 3, KICK_MEMBERS | BAN_MEMBERS, false),
            role("admin", "Admin", 4, ADMINISTRATOR, false),
        ]
    }
    const ORDER: [u64; 9] = [ADMINISTRATOR, VIEW_CHANNEL, SEND_MESSAGES, MANAGE_MESSAGES, ATTACH_FILES, EMBED_LINKS, KICK_MEMBERS, BAN_MEMBERS, CONNECT];
    fn line(v: &[PermLine], bit: u64) -> &PermLine { v.iter().find(|l| l.bit == bit).unwrap() }

    #[test]
    fn a_role_inherits_only_from_everyone_never_from_roles_below() {
        let r = ladder();
        let v = role_permission_lines(&r, "mod", r[3].permissions, &[], &ORDER);
        assert_eq!(line(&v, KICK_MEMBERS).source, Source::Own);
        assert_eq!(line(&v, VIEW_CHANNEL).source, Source::Everyone);
        assert!(line(&v, VIEW_CHANNEL).effective && !line(&v, VIEW_CHANNEL).own);
        // Helper (below) has MANAGE_MESSAGES, Member (below) ATTACH_FILES: the server gives a
        // Moderator-only member neither (resolveServerPermissions ORs only HELD roles).
        assert_eq!(line(&v, MANAGE_MESSAGES).source, Source::Off);
        assert!(!line(&v, MANAGE_MESSAGES).effective);
        assert_eq!(line(&v, ATTACH_FILES).source, Source::Off);
    }

    #[test]
    fn own_bit_that_everyone_also_gives_is_own_with_everyone_noted() {
        let r = ladder();
        let v = role_permission_lines(&r, "helper", r[2].permissions, &[], &ORDER);
        let l = line(&v, SEND_MESSAGES);
        assert_eq!(l.source, Source::Own);
        assert_eq!(l.also, vec!["@everyone".to_string()]);
    }

    #[test]
    fn administrator_turns_everything_on_and_says_so() {
        let r = ladder();
        let v = role_permission_lines(&r, "admin", r[4].permissions, &[], &ORDER);
        assert!(v.iter().all(|l| l.effective));
        assert_eq!(line(&v, ADMINISTRATOR).source, Source::Own);
        assert_eq!(line(&v, BAN_MEMBERS).source, Source::Admin("Admin".into()));
    }

    #[test]
    fn previewing_a_member_with_more_roles_names_the_role_that_gives_it() {
        let r = ladder();
        let v = role_permission_lines(&r, "mod", r[3].permissions, &["helper".into(), "member".into()], &ORDER);
        assert_eq!(line(&v, MANAGE_MESSAGES).source, Source::Role("Helper".into()));
        assert_eq!(line(&v, ATTACH_FILES).source, Source::Role("Member".into()));
        // SEND_MESSAGES: @everyone wins the label (every member has it), Helper is noted.
        let s = line(&v, SEND_MESSAGES);
        assert_eq!(s.source, Source::Everyone);
        assert_eq!(s.also, vec!["@Helper".to_string()]);
        // Admin held via preview: Admin source for everything not set by this role.
        let a = role_permission_lines(&r, "member", r[1].permissions, &["admin".into()], &ORDER);
        assert_eq!(line(&a, KICK_MEMBERS).source, Source::Admin("Admin".into()));
        assert_eq!(line(&a, ATTACH_FILES).source, Source::Own);
    }

    #[test]
    fn unsaved_draft_bits_are_what_is_shown() {
        let r = ladder();
        let v = role_permission_lines(&r, "member", ATTACH_FILES | KICK_MEMBERS, &[], &ORDER);
        assert_eq!(line(&v, KICK_MEMBERS).source, Source::Own);
        assert_eq!(line(&v, EMBED_LINKS).source, Source::Off);
    }

    #[test]
    fn everyone_role_inherits_nothing() {
        let r = ladder();
        let v = role_permission_lines(&r, "ev", r[0].permissions, &[], &ORDER);
        assert_eq!(line(&v, VIEW_CHANNEL).source, Source::Own);
        assert!(line(&v, VIEW_CHANNEL).also.is_empty());
        assert_eq!(line(&v, KICK_MEMBERS).source, Source::Off);
        let s = role_summary(&r, "ev", r[0].permissions, &ORDER).unwrap();
        assert_eq!(s.from_everyone, 0);
        assert_eq!(s.above, vec!["Member", "Helper", "Moderator", "Admin"]);
    }

    /// Parity with the server: for every combination of held roles, the effective set equals the
    /// resolver's base (`@everyone | held roles`, ADMINISTRATOR → all) — the API's
    /// resolveServerPermissions minus the owner / timeout / START_CALLS-legacy cases the editor
    /// does not model.
    #[test]
    fn effective_matches_the_server_rule_for_every_combination() {
        let r = ladder();
        let ids = ["member", "helper", "mod", "admin"];
        for mask in 0u32..16 {
            let held: Vec<String> = ids.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, s)| s.to_string()).collect();
            let Some(first) = held.first().cloned() else { continue };
            let me = r.iter().find(|x| x.role_id == first).unwrap();
            let v = role_permission_lines(&r, &first, me.permissions, &held, &ORDER);
            let base = r.iter().filter(|x| x.is_everyone || held.contains(&x.role_id)).fold(0u64, |m, x| m | x.permissions);
            let expect = if base & ADMINISTRATOR != 0 { ALL } else { base };
            for l in &v { assert_eq!(l.effective, expect & l.bit == l.bit, "mask {mask} bit {:#x}", l.bit); }
        }
    }

    #[test]
    fn summary_ladder_and_wording() {
        let r = ladder();
        let s = role_summary(&r, "helper", r[2].permissions, &ORDER).unwrap();
        assert_eq!(s.above, vec!["Moderator", "Admin"]);
        assert_eq!(s.below, vec!["Member"]);
        assert_eq!((s.own, s.own_redundant, s.from_everyone), (2, 1, 2));
        assert_eq!(s.headline, "Builds on @everyone");
        assert!(s.detail.contains("@everyone's 3 permissions plus 1 more"), "{}", s.detail);
        assert!(s.detail.contains("Roles below it don't pass anything up"));
        let a = role_summary(&r, "admin", r[4].permissions, &ORDER).unwrap();
        assert!(a.admin && a.headline.starts_with("Administrator"));
        assert!(a.above.is_empty());
    }
}
