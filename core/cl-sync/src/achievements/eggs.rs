//! Easter-egg registry and the "Egg hunter" tier ladder — a port of desktop `utils/eggProgress.ts`
//! (`EGG_IDS` / `EGG_TIERS`, mirrored by the server's `egg-registry.ts`). Ids are stable, never reused.
//!
//! The found set is the account's DISTINCT finds (ids only). It is NOT part of the achievements slot:
//! desktop keeps it in its own encrypted record, includes it in backups and POSTs the whole set to
//! `POST /v1/profile/eggs` (the server unions it; it only ever returns `{tier, tier_name, count}`).

pub static EGG_IDS: &[&str] = &[
    // The 2026-10 playful-touches pass
    "group-of-two", "konami", "alone-echo", "late-night", "dev-mode", "status-flap", "misnamed-keys", "abyss-search",
    // Older visual / owned-slot eggs
    "cuttlefish", "self-search", "plane-crash", "draft-erased", "paperclip-shrug", "send-spam", "on-the-hour", "rare-ringtone",
    "titlebar-lap", "shiny-keys", "keys-finale-offline", "keys-finale-call", "keys-finale-gaming", "keys-finale-dnd",
    "keys-finale-asleep", "keys-finale-camo", "keys-finale-box", "keys-finale-safe", "keys-finale-pile", "keys-finale-coffee",
    "keys-finale-lantern", "keys-finale-crown", "caps-inflate", "mute-dizzy", "first-friend", "ancient-chats",
    // Date-gated: counted once per holiday, ever
    "costume-halloween", "costume-new-year", "costume-birthday",
    // Full-screen moments
    "self-friend", "note-to-self", "echo-everyone", "self-ping", "wish", "volume-ceiling", "friends-100", "servers-10", "coffee",
    "new-year", "anniversary", "self-fan", "double-general", "revolving-door", "first-ban", "first-server", "call-100", "pi-day",
    "leap-day", "nye-call",
];

/// Removed 2026-11-12: may still sit in stored sets / be sent by older builds; never counted.
pub static RETIRED_EGG_IDS: &[&str] = &["first-message", "first-call", "empty-party"];

pub struct EggTier {
    pub tier: u8,
    pub min: u64,
    pub name: &'static str,
}

pub static EGG_TIERS: &[EggTier] = &[
    EggTier { tier: 1, min: 3, name: "Tide Pooler" },
    EggTier { tier: 2, min: 8, name: "Reef Explorer" },
    EggTier { tier: 3, min: 15, name: "Deep Diver" },
    EggTier { tier: 4, min: 25, name: "Abyss Legend" },
];

pub const MAX_EGG_IDS: usize = 64;

pub fn is_registry_egg(id: &str) -> bool {
    EGG_IDS.contains(&id)
}

pub fn tier_for(count: u64) -> Option<&'static EggTier> {
    EGG_TIERS.iter().rfind(|t| count >= t.min)
}

/// Same shape the DTO enforces server-side: `^[a-z0-9][a-z0-9-]{0,39}$`.
pub fn is_egg_id_shape(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=40).contains(&b.len()) && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Which holiday egg a LOCAL calendar date belongs to, if any (desktop `costumeEggFor`).
/// `year` is the full year; Cipherline's birthday is 30 April (launch year 2026).
pub fn costume_egg_for(year: i64, month: i64, day: i64) -> Option<&'static str> {
    if month == 10 && day == 31 {
        return Some("costume-halloween");
    }
    if (month == 12 && day == 31) || (month == 1 && day == 1) {
        return Some("costume-new-year");
    }
    if month == 4 && day == 30 && year > 2026 {
        return Some("costume-birthday");
    }
    None
}
