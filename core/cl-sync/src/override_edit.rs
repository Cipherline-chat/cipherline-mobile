//! Bulk edits on a channel / category override draft (desktop `overrideDraft.ts` reducer actions:
//! `set`, `setTarget`, `replaceAll`). Every edit touches only the bits in `mask` (the ones the
//! editor SHOWS); bits outside it ride through untouched, so a stale MANAGE_CHANNELS override on a
//! text channel is never silently dropped. Targets already in the draft stay (even when emptied, so
//! the editor row doesn't vanish under the finger); a target that would be created empty is not.
use crate::server_admin::Override;

fn find<'a>(d: &'a [Override], kind: &str, id: &str) -> Option<&'a Override> {
    d.iter().find(|o| o.target_kind == kind && o.target_id == id)
}

/// `tri`: -1 deny, 0 inherit, 1 allow. Sets every bit in `mask` on one target.
pub fn set_mask(draft: &[Override], kind: &str, id: &str, mask: u64, tri: i32) -> Vec<Override> {
    let cur = find(draft, kind, id).cloned().unwrap_or(Override { target_kind: kind.into(), target_id: id.into(), allow: 0, deny: 0 });
    let (mut allow, mut deny) = (cur.allow & !mask, cur.deny & !mask);
    if tri > 0 { allow |= mask } else if tri < 0 { deny |= mask }
    upsert(draft, Override { allow, deny, ..cur })
}

/// Replace the `mask` bits of one target with `from_allow` / `from_deny` ("Paste").
pub fn overlay_target(draft: &[Override], kind: &str, id: &str, from_allow: u64, from_deny: u64, mask: u64) -> Vec<Override> {
    let cur = find(draft, kind, id).cloned().unwrap_or(Override { target_kind: kind.into(), target_id: id.into(), allow: 0, deny: 0 });
    upsert(draft, Override { allow: (cur.allow & !mask) | (from_allow & mask), deny: (cur.deny & !mask) | (from_deny & mask), ..cur })
}

/// Replace the `mask` bits of EVERY target with those of `from` ("Paste all", "Copy from…").
pub fn replace_all(draft: &[Override], from: &[Override], mask: u64) -> Vec<Override> {
    let mut out: Vec<Override> = Vec::new();
    for o in draft.iter().chain(from.iter()) {
        if out.iter().any(|x| x.target_kind == o.target_kind && x.target_id == o.target_id) { continue; }
        let a = find(draft, &o.target_kind, &o.target_id);
        let b = find(from, &o.target_kind, &o.target_id);
        let allow = (a.map_or(0, |x| x.allow) & !mask) | (b.map_or(0, |x| x.allow) & mask);
        let deny = (a.map_or(0, |x| x.deny) & !mask) | (b.map_or(0, |x| x.deny) & mask);
        if a.is_some() || allow != 0 || deny != 0 { out.push(Override { target_kind: o.target_kind.clone(), target_id: o.target_id.clone(), allow, deny }); }
    }
    out
}

/// Number of targets that override anything in `mask` (the "3 overrides" label).
pub fn count_targets(draft: &[Override], mask: u64) -> u32 {
    draft.iter().filter(|o| (o.allow | o.deny) & mask != 0).count() as u32
}

fn upsert(draft: &[Override], o: Override) -> Vec<Override> {
    let mut out: Vec<Override> = draft.to_vec();
    match out.iter_mut().find(|x| x.target_kind == o.target_kind && x.target_id == o.target_id) {
        Some(x) => *x = o,
        None => out.push(o),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn o(k: &str, id: &str, a: u64, d: u64) -> Override { Override { target_kind: k.into(), target_id: id.into(), allow: a, deny: d } }

    #[test]
    fn set_mask_only_touches_masked_bits() {
        let d = vec![o("role", "r", 0b1000, 0b0001)];
        let out = set_mask(&d, "role", "r", 0b0110, 1);
        assert_eq!(out, vec![o("role", "r", 0b1110, 0b0001)]);
        let denied = set_mask(&out, "role", "r", 0b0110, -1);
        assert_eq!(denied, vec![o("role", "r", 0b1000, 0b0111)]);
        let cleared = set_mask(&denied, "role", "r", 0b0111, 0);
        assert_eq!(cleared, vec![o("role", "r", 0b1000, 0)], "inherit clears both sides; bits outside the mask survive");
    }

    #[test]
    fn clearing_everything_keeps_the_row_but_a_new_empty_target_is_not_invented() {
        let d = vec![o("role", "r", 1, 0)];
        assert_eq!(set_mask(&d, "role", "r", 1, 0), vec![o("role", "r", 0, 0)]);
        assert_eq!(replace_all(&[], &[o("role", "x", 0, 0)], u64::MAX), Vec::<Override>::new());
    }

    #[test]
    fn overlay_target_pastes_a_roles_bits() {
        let d = vec![o("role", "mod", 0b100, 0), o("role", "r", 0b001, 0b010)];
        let out = overlay_target(&d, "role", "r", 0b100, 0, 0b110);
        assert_eq!(out[1], o("role", "r", 0b101, 0));
        let fresh = overlay_target(&d, "member", "u", 0b10, 0b01, 0b11);
        assert_eq!(fresh.last().unwrap(), &o("member", "u", 0b10, 0b01));
    }

    #[test]
    fn replace_all_swaps_masked_bits_across_every_target() {
        let draft = vec![o("role", "a", 0b0011, 0b1000), o("role", "b", 0b0100, 0)];
        let from = vec![o("role", "a", 0b0100, 0), o("role", "c", 0, 0b0001)];
        let out = replace_all(&draft, &from, 0b0111);
        assert_eq!(out, vec![o("role", "a", 0b0100, 0b1000), o("role", "b", 0, 0), o("role", "c", 0, 0b0001)]);
    }

    #[test]
    fn counts_targets_with_overrides_in_the_mask() {
        let d = vec![o("role", "a", 0b10, 0), o("role", "b", 0b1000, 0), o("member", "u", 0, 0b10)];
        assert_eq!(count_targets(&d, 0b110), 2);
    }
}
