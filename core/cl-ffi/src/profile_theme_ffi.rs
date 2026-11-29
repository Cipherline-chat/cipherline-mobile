//! FFI for profile themes (docs/handoff/profile-polish.md): how a theme pair paints a profile.
//! The maths is `cl_sync::profile_theme` (desktop `utils/profileTheme.ts`). Own file so it merges cleanly.
use cl_sync::profile_theme as pt;

#[derive(uniffi::Record)]
pub struct ThemeSurfaceFfi {
    /// Tinted gradient stops behind the text (top, bottom), `#rrggbb`.
    pub from: String,
    pub to: String,
    /// The pair's true colours (frame, accents).
    pub primary: String,
    pub accent: String,
    /// Background next to the avatar (avatar / status-dot ring).
    pub ring: String,
    /// "Match theme" colour for decorations and effects.
    pub tint: String,
    /// Worst text contrast on the two stops for the dimmest text tone (always >= 4.5).
    pub min_contrast: f64,
}

/// The surface a profile theme paints, or None for a missing / malformed pair (the default look).
#[uniffi::export]
pub fn profile_theme_surface(primary: String, accent: String) -> Option<ThemeSurfaceFfi> {
    pt::theme_surface(&primary, &accent).map(|s| ThemeSurfaceFfi {
        from: s.from, to: s.to, primary: s.primary, accent: s.accent, ring: s.ring, tint: s.tint, min_contrast: s.min_contrast,
    })
}

// ── the user-editable #number (profile-polish A3; cl_sync::tag_field) ─────────────────────────

use cl_sync::tag_field as tf;

#[derive(uniffi::Record)]
pub struct TagFieldFfi {
    /// "locked" | "unchanged" | "invalid" | "ok"
    pub kind: String,
    /// Why locked / invalid (empty otherwise).
    pub message: String,
    /// The number to save when `kind == "ok"`.
    pub value: u32,
    pub trial: bool,
}

/// Digits only, at most 4.
#[uniffi::export]
pub fn tag_clean_draft(raw: String) -> String { tf::clean_draft(&raw) }

/// Mirror of the server's Pro gate from `GET /billing/status` (a trial is not enough).
#[uniffi::export]
pub fn tag_can_change(effective_status: Option<String>, subscription_status: Option<String>) -> bool {
    tf::can_change(effective_status.as_deref(), subscription_status.as_deref())
}

#[uniffi::export]
pub fn tag_field_state(draft: String, current: Option<u32>, can_change: bool, is_trial: bool) -> TagFieldFfi {
    match tf::field_state(&draft, current, can_change, is_trial) {
        tf::TagState::Locked { trial, message } => TagFieldFfi { kind: "locked".into(), message, value: 0, trial },
        tf::TagState::Unchanged => TagFieldFfi { kind: "unchanged".into(), message: String::new(), value: 0, trial: false },
        tf::TagState::Invalid { message } => TagFieldFfi { kind: "invalid".into(), message, value: 0, trial: false },
        tf::TagState::Ok { value } => TagFieldFfi { kind: "ok".into(), message: String::new(), value, trial: false },
    }
}

/// The words for a refused save (HTTP status + the server's message).
#[uniffi::export]
pub fn tag_save_error(status: u16, server_message: Option<String>) -> String { tf::save_error(status, server_message.as_deref()) }

/// The ONE gradient line every themed profile surface uses (desktop CSS 165deg, first colour on top):
/// `[x0, y0, x1, y1]` for a `w` x `h` box; `offset_y` = how far down a taller gradient this box sits.
#[uniffi::export]
pub fn profile_gradient_line(w: f64, h: f64, offset_y: f64) -> Vec<f64> {
    let (a, b, c, d) = pt::gradient_line(w, h, offset_y);
    vec![a, b, c, d]
}

// ── avatar decoration / profile effect unlock state (cl_sync::cosmetic_unlock) ────────────────
// The ONE place the phones decide whether a picker tile is selectable. Both UIs pass the server's unlock
// data; `None` / `loaded: false` is never read as unlocked.

use cl_sync::cosmetic_unlock as cu;

#[derive(uniffi::Record)]
pub struct CosmeticHolderFfi {
    /// False until the lookups finished (success or not): items needing them are `loading`, shown locked.
    pub loaded: bool,
    /// `/auth/me` `profile_level.level`; None = unknown.
    pub level: Option<u32>,
    /// The server's count of known eggs (public `egg-hunter` badge); None = unknown.
    pub egg_count: Option<u32>,
    /// Egg ids this device found (the engine's found set); None = unknown.
    pub found_eggs: Option<Vec<String>>,
    /// `GET /users/:id/achievements` ids; None = unknown.
    pub achievements: Option<Vec<String>>,
    /// `/auth/me` `cosmetic_claims`; None = unknown.
    pub claimed: Option<Vec<String>>,
}

#[derive(uniffi::Record)]
pub struct CosmeticItemStateFfi {
    pub id: String,
    /// The account holds it.
    pub unlocked: bool,
    /// Not held yet, its event is running: picking it claims it (the server still checks).
    pub claimable: bool,
    /// Needed data not here yet: show locked with "Checking…".
    pub loading: bool,
    /// `unlocked || claimable`: the tile may be picked.
    pub selectable: bool,
    /// Terse lock label ("Lv 8", "5/8 eggs"); empty when selectable.
    pub short_hint: String,
    /// Full sentence: how it is earned (never a purchase prompt).
    pub reason: String,
}

/// Every item of `kind` (`"decoration"` | `"effect"`) in picker order, for `today` (`YYYY-MM-DD`, device date).
#[uniffi::export]
pub fn cosmetic_item_states(kind: String, holder: CosmeticHolderFfi, today: String) -> Vec<CosmeticItemStateFfi> {
    let h = cu::Holder {
        loaded: holder.loaded, level: holder.level, egg_count: holder.egg_count, found_eggs: holder.found_eggs,
        achievements: holder.achievements, claimed: holder.claimed,
    };
    cu::kind_states(&kind, &h, &today).into_iter().map(|s| CosmeticItemStateFfi {
        selectable: s.selectable(), id: s.id, unlocked: s.unlocked, claimable: s.claimable, loading: s.loading, short_hint: s.short, reason: s.reason,
    }).collect()
}
