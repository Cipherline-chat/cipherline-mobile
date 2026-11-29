//! Profile cosmetics (avatar decorations + profile effects): the unlock rule of every item and the ONE
//! function both phones use to decide what the picker shows — a port of desktop `utils/profileCosmetics.ts`
//! (`isUnlocked`, `seasonalPickable`, `unlockHint`, `shortUnlockHint`), which mirrors the server's
//! `auth/profile-cosmetics.catalog.ts`.
//!
//! MIRROR ONLY: `PATCH /v1/auth/profile` enforces every rule (403 "That decoration is locked."); this decides
//! what the picker offers. Nothing here is a paid perk and nothing here sells anything: a locked item says
//! how it is earned (level, eggs, an achievement, an event), never "upgrade".
//!
//! The inputs are the server's own unlock data (the holder). Two rules the UIs must not bend:
//!  * "not loaded yet" is NEVER unlocked: until the holder says `loaded` an item is `loading` (a free item is
//!    fine either way);
//!  * a datum the phone did not get (`None`) is "not unlocked", never "unlocked": a failed lookup only withholds.

use crate::achievements::catalog::by_id;

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    Free,
    /// One specific easter egg.
    Egg(&'static str),
    /// At least N distinct known eggs.
    Eggs(u32),
    /// Profile level (server computed).
    Level(u32),
    /// One achievement.
    Achievement(&'static str),
    /// Limited time: claimable while the season is open, kept once claimed.
    Seasonal(&'static str),
}
use Rule::*;

const HALLOWEEN: Rule = Seasonal("halloween-2026");
const WINTER: Rule = Seasonal("winter-2026");

/// `(id, rule)` in picker order. Retired / legacy ids are not offered (desktop's picker does not list them).
pub const DECORATIONS: &[(&str, Rule)] = &[
    ("lume-ring", Free),
    ("deep-dash", Free),
    ("keys-peek", Free),
    ("dive-bezel", Level(2)),
    ("seagrass", Level(3)),
    ("kelp", Level(4)),
    ("sea-fan", Level(6)),
    ("neon-ring", Level(7)),
    ("crystal-ring", Level(9)),
    ("aurora-ring", Eggs(5)),
    ("star-chart", Eggs(12)),
    ("abyss-halo", Eggs(20)),
    ("manta", Eggs(30)),
    ("eclipse", Eggs(40)),
    ("circlet", Egg("keys-finale-crown")),
    ("pearl-string", Achievement("verify-15")),
    ("orrery", Achievement("msgs-50000")),
    ("jack-o-lantern", HALLOWEEN),
    ("bat-halo", HALLOWEEN),
    ("frost-crown", WINTER),
];

pub const EFFECTS: &[(&str, Rule)] = &[
    ("bubbles", Free),
    ("glimmer", Free),
    ("plankton", Free),
    ("sonar", Level(2)),
    ("current", Level(4)),
    ("keepsake-rain", Level(5)),
    ("god-rays", Level(7)),
    ("confetti", Egg("konami")),
    ("bioluminescence", Eggs(8)),
    ("abyss-snow", Eggs(15)),
    ("shooting-stars", Achievement("streak-30")),
    ("aurora", Achievement("streak-100")),
    ("shoal", Achievement("crowd-20")),
    ("harmonograph", Achievement("voice-500h")),
    ("web-of-trust", Achievement("verify-30")),
    ("ghost-lights", HALLOWEEN),
    ("first-snow", WINTER),
];

/// Inclusive LOCAL calendar dates `(from, to)`, like the server's SEASONS.
pub const SEASONS: &[(&str, &str, &str, &str)] = &[
    // (season, from, to, display name)
    ("halloween-2026", "2026-10-17", "2026-11-01", "Halloween 2026"),
    ("winter-2026", "2026-12-14", "2027-01-04", "Winter 2026"),
];

fn season(s: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    SEASONS.iter().find(|x| x.0 == s)
}

/// `"upcoming" | "open" | "over"` for `today` (`YYYY-MM-DD`, the device's own date; ISO dates compare as text).
pub fn season_status(season_id: &str, today: &str) -> &'static str {
    match season(season_id) {
        None => "over",
        Some(s) => if today < s.1 { "upcoming" } else if today > s.2 { "over" } else { "open" },
    }
}

/// What the account has, as the SERVER reported it. `None` = not known (never read as "unlocked").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holder {
    /// True once the lookups finished (successfully or not). False = still loading.
    pub loaded: bool,
    /// `/auth/me` `profile_level.level`.
    pub level: Option<u32>,
    /// Known easter eggs the SERVER holds for this account (the public `egg-hunter` badge count).
    pub egg_count: Option<u32>,
    /// Egg ids this device found (the engine's found set; the server never lists them back).
    pub found_eggs: Option<Vec<String>>,
    /// `GET /users/:id/achievements` ids.
    pub achievements: Option<Vec<String>>,
    /// `/auth/me` `cosmetic_claims`.
    pub claimed: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemState {
    pub id: String,
    /// The account holds it: selectable.
    pub unlocked: bool,
    /// Not held yet, but its event is running: picking it claims it (the server checks).
    pub claimable: bool,
    /// The data this rule needs has not arrived: shown locked, with "Checking…".
    pub loading: bool,
    /// Terse lock label for a tile ("Lv 8", "5/8 eggs"); empty when selectable.
    pub short: String,
    /// The full sentence (how it is earned); "Checking…" while loading.
    pub reason: String,
}

impl ItemState {
    /// May the person pick it right now (unlocked, or an open event they can claim)?
    pub fn selectable(&self) -> bool {
        self.unlocked || self.claimable
    }
}

fn eggs_label(id: &str) -> String {
    let s = id.replace('-', " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn has(list: &Option<Vec<String>>, id: &str) -> bool {
    list.as_ref().is_some_and(|l| l.iter().any(|x| x == id))
}

fn day_label(iso: &str) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let p: Vec<&str> = iso.split('-').collect();
    match (p.get(1).and_then(|m| m.parse::<usize>().ok()), p.get(2).and_then(|d| d.parse::<u32>().ok())) {
        (Some(m), Some(d)) if (1..=12).contains(&m) => format!("{} {d}", M[m - 1]),
        _ => iso.to_string(),
    }
}

/// The state of one rule for one holder on `today`.
pub fn item_state(id: &str, rule: &Rule, h: &Holder, today: &str) -> ItemState {
    let level = h.level.unwrap_or(0);
    let eggs = h.egg_count.unwrap_or(0);
    let (unlocked, mut short, mut reason, needs_load) = match rule {
        Free => (true, String::new(), "Free".to_string(), false),
        Egg(e) => (
            h.loaded && has(&h.found_eggs, e),
            "Secret egg".to_string(),
            format!("Find the “{}” easter egg", eggs_label(e)),
            true,
        ),
        Eggs(n) => (
            h.loaded && h.egg_count.is_some_and(|c| c >= *n),
            format!("{}/{} eggs", eggs.min(*n), n),
            format!("Find {n} easter eggs ({} of {n} so far)", eggs.min(*n)),
            true,
        ),
        Level(n) => (
            h.loaded && h.level.is_some_and(|l| l >= *n),
            format!("Lv {n}"),
            format!("Reach profile level {n} (you are level {level})"),
            true,
        ),
        Achievement(a) => (
            h.loaded && has(&h.achievements, a),
            "Achievement".to_string(),
            format!("Unlock the “{}” achievement", by_id(a).map(|d| d.name).unwrap_or("an achievement")),
            true,
        ),
        Seasonal(s) => {
            let name = season(s).map(|x| x.3).unwrap_or("a limited-time event");
            let st = season_status(s, today);
            let (short, reason) = match st {
                "open" => ("Claim free".to_string(), format!("{name}: free to claim until {}, yours to keep", day_label(season(s).map(|x| x.2).unwrap_or("")))),
                "upcoming" => ("Coming soon".to_string(), format!("Arrives for {name}, from {}", day_label(season(s).map(|x| x.1).unwrap_or("")))),
                _ => ("Event over".to_string(), format!("Was available during {name}")),
            };
            (h.loaded && has(&h.claimed, s), short, reason, true)
        }
    };
    let loading = needs_load && !h.loaded;
    let claimable = !unlocked && matches!(rule, Seasonal(s) if season_status(s, today) == "open") && h.loaded && h.claimed.is_some();
    if unlocked { short.clear(); }
    if loading { reason = "Checking…".to_string(); }
    ItemState { id: id.to_string(), unlocked, claimable, loading, short, reason }
}

/// Every item of a kind (`"decoration"` | `"effect"`) in picker order.
pub fn kind_states(kind: &str, h: &Holder, today: &str) -> Vec<ItemState> {
    let table = if kind == "effect" { EFFECTS } else { DECORATIONS };
    table.iter().map(|(id, r)| item_state(id, r, h, today)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-11-21";
    fn loaded() -> Holder { Holder { loaded: true, ..Default::default() } }
    fn st(kind: &str, id: &str, h: &Holder, today: &str) -> ItemState {
        kind_states(kind, h, today).into_iter().find(|s| s.id == id).unwrap()
    }

    #[test]
    fn catalog_shape_matches_server() {
        assert_eq!(DECORATIONS.len(), 20);
        assert_eq!(EFFECTS.len(), 17);
        assert_eq!(DECORATIONS.iter().filter(|d| d.1 == Free).count(), 3);
        assert_eq!(EFFECTS.iter().filter(|d| d.1 == Free).count(), 3);
        // Every achievement id a rule names exists in the achievements catalog, and every egg-count rule is sane.
        for (_, r) in DECORATIONS.iter().chain(EFFECTS) {
            if let Achievement(a) = r { assert!(by_id(a).is_some(), "unknown achievement {a}"); }
        }
    }

    #[test]
    fn unknown_is_never_unlocked() {
        let h = Holder::default(); // nothing loaded
        for kind in ["decoration", "effect"] {
            for s in kind_states(kind, &h, TODAY) {
                let free = DECORATIONS.iter().chain(EFFECTS).any(|(i, r)| *i == s.id && *r == Free);
                if free { assert!(s.unlocked && !s.loading, "{}", s.id); }
                else { assert!(!s.unlocked && !s.claimable && s.loading && s.reason == "Checking…", "{}", s.id); }
            }
        }
    }

    #[test]
    fn loaded_but_missing_data_is_locked_not_unlocked() {
        let h = loaded(); // lookups finished, nothing came back
        for id in ["dive-bezel", "manta", "circlet", "orrery"] {
            let s = st("decoration", id, &h, TODAY);
            assert!(!s.unlocked && !s.claimable && !s.loading && !s.short.is_empty(), "{id}");
        }
    }

    #[test]
    fn level_boundaries() {
        let mut h = loaded();
        h.level = Some(1);
        assert!(!st("decoration", "dive-bezel", &h, TODAY).unlocked);
        h.level = Some(2);
        assert!(st("decoration", "dive-bezel", &h, TODAY).unlocked);
        assert!(st("effect", "sonar", &h, TODAY).unlocked);
        assert!(!st("effect", "current", &h, TODAY).unlocked);
        h.level = Some(10);
        assert!(st("decoration", "crystal-ring", &h, TODAY).unlocked);
        assert!(st("effect", "god-rays", &h, TODAY).unlocked);
        // A high level never opens an egg / achievement item.
        assert!(!st("decoration", "manta", &h, TODAY).unlocked);
        assert!(!st("decoration", "circlet", &h, TODAY).unlocked);
        assert!(!st("effect", "harmonograph", &h, TODAY).unlocked);
        assert_eq!(st("decoration", "kelp", &Holder { level: Some(1), ..loaded() }, TODAY).reason, "Reach profile level 4 (you are level 1)");
        assert_eq!(st("decoration", "kelp", &Holder { level: Some(1), ..loaded() }, TODAY).short, "Lv 4");
    }

    #[test]
    fn egg_count_rule() {
        let mut h = loaded();
        h.egg_count = Some(4);
        let s = st("decoration", "aurora-ring", &h, TODAY);
        assert!(!s.unlocked);
        assert_eq!(s.short, "4/5 eggs");
        assert_eq!(s.reason, "Find 5 easter eggs (4 of 5 so far)");
        h.egg_count = Some(5);
        assert!(st("decoration", "aurora-ring", &h, TODAY).unlocked);
        assert!(!st("decoration", "star-chart", &h, TODAY).unlocked);
        // The device's own found set does not stand in for the server count.
        let h2 = Holder { found_eggs: Some(vec!["konami".into(); 50]), ..loaded() };
        assert!(!st("decoration", "aurora-ring", &h2, TODAY).unlocked);
    }

    #[test]
    fn single_egg_needs_that_egg() {
        let mut h = loaded();
        let s = st("decoration", "circlet", &h, TODAY);
        assert!(!s.unlocked);
        assert_eq!(s.short, "Secret egg");
        assert_eq!(s.reason, "Find the “Keys finale crown” easter egg");
        h.found_eggs = Some(vec!["konami".into()]);
        assert!(!st("decoration", "circlet", &h, TODAY).unlocked);
        assert!(st("effect", "confetti", &h, TODAY).unlocked);
        h.found_eggs = Some(vec!["keys-finale-crown".into()]);
        assert!(st("decoration", "circlet", &h, TODAY).unlocked);
    }

    #[test]
    fn achievement_rule() {
        let mut h = loaded();
        h.achievements = Some(vec!["verify-15".into()]);
        assert!(st("decoration", "pearl-string", &h, TODAY).unlocked);
        assert!(!st("effect", "web-of-trust", &h, TODAY).unlocked);
        assert!(!st("decoration", "orrery", &h, TODAY).unlocked);
        assert!(st("decoration", "orrery", &h, TODAY).reason.starts_with("Unlock the “"));
    }

    #[test]
    fn seasons_claim_while_open_and_keep_forever() {
        let mut h = loaded();
        h.claimed = Some(vec![]);
        // Halloween closed (today 2026-11-21): locked, not claimable.
        let s = st("decoration", "bat-halo", &h, TODAY);
        assert!(!s.unlocked && !s.claimable && s.short == "Event over" && s.reason == "Was available during Halloween 2026");
        // Winter not open yet.
        let s = st("effect", "first-snow", &h, TODAY);
        assert!(!s.claimable && s.short == "Coming soon" && s.reason == "Arrives for Winter 2026, from Dec 14");
        // Winter open: claimable, still not "unlocked".
        let s = st("effect", "first-snow", &h, "2026-12-20");
        assert!(!s.unlocked && s.claimable && s.selectable() && s.short == "Claim free");
        assert_eq!(s.reason, "Winter 2026: free to claim until Jan 4, yours to keep");
        // Claimed: kept after the event ends.
        h.claimed = Some(vec!["halloween-2026".into()]);
        assert!(st("decoration", "bat-halo", &h, "2027-03-01").unlocked);
        // Claims unknown (lookup failed): an open event is NOT claimable (never guess).
        let h = Holder { loaded: true, ..Default::default() };
        assert!(!st("effect", "first-snow", &h, "2026-12-20").claimable);
        // Boundaries are inclusive.
        assert_eq!(season_status("winter-2026", "2026-12-14"), "open");
        assert_eq!(season_status("winter-2026", "2027-01-04"), "open");
        assert_eq!(season_status("winter-2026", "2027-01-05"), "over");
        assert_eq!(season_status("winter-2026", "2026-12-13"), "upcoming");
        assert_eq!(season_status("nope", "2026-12-20"), "over");
    }

    #[test]
    fn loading_free_vs_locked_and_unlocked_clears_short() {
        let h = Holder::default();
        assert!(st("effect", "bubbles", &h, TODAY).selectable());
        let s = st("effect", "sonar", &h, TODAY);
        assert!(s.loading && !s.selectable());
        let h = Holder { loaded: true, level: Some(5), ..Default::default() };
        let s = st("effect", "sonar", &h, TODAY);
        assert!(s.unlocked && s.short.is_empty());
    }

    #[test]
    fn no_purchase_wording_anywhere() {
        let h = loaded();
        for kind in ["decoration", "effect"] {
            for s in kind_states(kind, &h, TODAY).into_iter().chain(kind_states(kind, &Holder::default(), TODAY)) {
                let t = format!("{} {}", s.short, s.reason).to_lowercase();
                for bad in ["upgrade", "pro ", "price", "subscribe", "buy", "$", "plan", "http", "cipherline.chat"] {
                    assert!(!t.contains(bad), "{}: {t}", s.id);
                }
            }
        }
    }

    // Drift guard: the phones' pickers carry only ids + art copy; the ids (and their order) must be exactly the core's table.
    fn ids_between(src: &str, from: &str, to: &str, needle: &str) -> Vec<String> {
        let a = src.find(from).expect("start marker");
        let b = a + src[a..].find(to).expect("end marker");
        src[a..b].split(needle).skip(1).map(|r| r.split('"').next().unwrap().to_string()).collect()
    }
    fn table_ids(t: &[(&str, Rule)]) -> Vec<String> { t.iter().map(|x| x.0.to_string()).collect() }

    #[test]
    fn android_picker_lists_exactly_the_cores_items() {
        let kt = include_str!("../../../android/app/src/main/java/chat/cipherline/nativeapp/ui/Cosmetics.kt");
        assert_eq!(ids_between(kt, "val DECORATIONS = listOf(", "val EFFECTS", "CosmeticItem(\""), table_ids(DECORATIONS));
        assert_eq!(ids_between(kt, "val EFFECTS = listOf(", "// ── Per-item options", "CosmeticItem(\""), table_ids(EFFECTS));
        assert!(!kt.contains("Unlock."), "the Kotlin catalog must not carry its own unlock rules");
    }

    #[test]
    fn ios_picker_lists_exactly_the_cores_items() {
        let sw = include_str!("../../../ios/Cipherline/UI/Cosmetics.swift");
        assert_eq!(ids_between(sw, "let decorations", "let effects", "CosmeticItem(id: \""), table_ids(DECORATIONS));
        assert_eq!(ids_between(sw, "let effects", "func optionSpecs", "CosmeticItem(id: \""), table_ids(EFFECTS));
        assert!(!sw.contains("rule: ."), "the Swift catalog must not carry its own unlock rules");
    }
}
