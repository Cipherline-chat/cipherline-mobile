//! The achievement catalog — a port of desktop `utils/achievements/catalog.ts` (ids / tiers / secret
//! flags are also mirrored by the server's `achievement-registry.ts`; ids are stable, never reused).
//!
//! TRUST MODEL (unchanged): progress is counted on the device from events it already sees and
//! unlocks are client-attested, so achievements drive COSMETICS ONLY (the profile level).
use super::state::Totals;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Bronze,
    Silver,
    Gold,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Bronze => "bronze",
            Tier::Silver => "silver",
            Tier::Gold => "gold",
        }
    }
    /// Points one unlocked achievement of this tier is worth (desktop `TIER_POINTS`).
    pub fn points(self) -> u64 {
        match self {
            Tier::Bronze => 1,
            Tier::Silver => 3,
            Tier::Gold => 6,
        }
    }
}

/// How a progress number is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Hours,
    Minutes,
    Count,
    Days,
    People,
}

impl Unit {
    pub fn as_str(self) -> &'static str {
        match self {
            Unit::Hours => "hours",
            Unit::Minutes => "minutes",
            Unit::Count => "count",
            Unit::Days => "days",
            Unit::People => "people",
        }
    }
}

pub struct AchievementDef {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub tier: Tier,
    pub secret: bool,
    /// A first-day achievement: the locked list puts these first.
    pub starter: bool,
    /// Icon key (desktop's lucide map in `AchievementsPanel`).
    pub icon: &'static str,
    pub unit: Unit,
    /// `Some(why)` when this phone can never advance the rule itself (it is earned on the desktop).
    pub desktop_only: Option<&'static str>,
    /// `(current, target)`.
    pub progress: fn(&Totals) -> (f64, f64),
}

const GAME_NOTE: &str = "Cipherline detects the games you play on the desktop app, so this is earned there. Progress from your desktop shows here once it syncs.";

macro_rules! a {
    ($id:literal, $name:literal, $tier:ident, $secret:literal, $starter:literal, $icon:literal, $unit:ident, $desc:literal, $only:expr, |$t:ident| ($cur:expr, $tgt:expr)) => {
        AchievementDef { id: $id, name: $name, description: $desc, tier: Tier::$tier, secret: $secret, starter: $starter, icon: $icon, unit: Unit::$unit, desktop_only: $only, progress: |$t: &Totals| ($cur, $tgt) }
    };
}

pub static ACHIEVEMENTS: &[AchievementDef] = &[
    // Starters: a new account's first day or two. All bronze.
    a!("msgs-10", "Message in a Bottle", Bronze, false, true, "message", Count, "Send 10 messages.", None, |t| (t.messages, 10.0)),
    a!("voice-10m", "Testing the Waters", Bronze, false, true, "mic", Minutes, "Spend 10 minutes in a call or voice channel.", None, |t| (t.voice_minutes, 10.0)),
    a!("profile-custom", "New Face", Bronze, false, true, "portrait", Count, "Customize your profile.", None, |t| (t.profile_custom, 1.0)),
    a!("verify-1", "Handshake", Bronze, false, true, "shield", Count, "Verify a safety number with a friend.", None, |t| (t.verified, 1.0)),
    a!("voice-100h", "Deep Listener", Bronze, false, false, "mic", Hours, "Spend 100 hours in calls and voice channels.", None, |t| (t.voice_hours, 100.0)),
    a!("voice-500h", "Abyssal Voice", Silver, false, false, "mic", Hours, "Spend 500 hours in calls and voice channels.", None, |t| (t.voice_hours, 500.0)),
    a!("voice-2000h", "Foghorn", Gold, false, false, "mic", Hours, "Spend 2,000 hours in calls and voice channels.", None, |t| (t.voice_hours, 2000.0)),
    a!("marathon-call", "Marathon", Silver, false, false, "timer", Hours, "Stay connected to a single call for 6 hours straight.", None, |t| (t.longest_call_hours, 6.0)),
    a!("host-8", "Full House", Silver, false, false, "users", People, "Start a call that reaches 8 or more people at once.", None, |t| (t.hosted_peak, 8.0)),
    a!("crowd-20", "Packed Hall", Gold, false, false, "users", People, "Be in a call with 20 or more people at once.", None, |t| (t.peak_call_people, 20.0)),
    a!("streak-30", "Regular", Bronze, false, false, "flame", Days, "Be active 30 days in a row (a message sent or time in a call).", None, |t| (t.best_streak, 30.0)),
    a!("streak-100", "Tide Keeper", Silver, false, false, "flame", Days, "Be active 100 days in a row.", None, |t| (t.best_streak, 100.0)),
    a!("streak-365", "Evergreen", Gold, false, false, "flame", Days, "Be active 365 days in a row.", None, |t| (t.best_streak, 365.0)),
    a!("verify-5", "Trust Anchor", Bronze, false, false, "shield", Count, "Verify safety numbers with 5 friends.", None, |t| (t.verified, 5.0)),
    a!("verify-15", "Chain of Trust", Silver, false, false, "shield", Count, "Verify safety numbers with 15 friends.", None, |t| (t.verified, 15.0)),
    a!("verify-30", "Web of Trust", Gold, false, false, "shield", Count, "Verify safety numbers with 30 friends.", None, |t| (t.verified, 30.0)),
    a!("servers-10", "Wanderer", Silver, false, false, "server", Count, "Send messages in 10 different servers.", None, |t| (t.servers, 10.0)),
    a!("msgs-5000", "Wordsmith", Bronze, false, false, "message", Count, "Send 5,000 messages.", None, |t| (t.messages, 5000.0)),
    a!("msgs-50000", "Chronicler", Gold, false, false, "message", Count, "Send 50,000 messages.", None, |t| (t.messages, 50000.0)),
    a!("eggs-30", "Egg Collector", Silver, false, false, "egg", Count, "Find 30 easter eggs.", None, |t| (t.eggs, 30.0)),
    a!("eggs-50", "Shell Shocked", Gold, false, false, "egg", Count, "Find 50 easter eggs.", None, |t| (t.eggs, 50.0)),
    a!("year-1", "Barnacle", Bronze, false, false, "calendar", Days, "Be a member for one year.", None, |t| (t.account_age_days, 365.0)),
    a!("year-2", "Old Salt", Gold, false, false, "calendar", Days, "Be a member for two years.", None, |t| (t.account_age_days, 730.0)),
    a!("game-200h", "Main Character", Silver, false, false, "gamepad", Hours, "Play a single game for 200 hours.", Some(GAME_NOTE), |t| (t.best_game_hours, 200.0)),
    a!("games-15", "Variety Pack", Bronze, false, false, "gamepad", Count, "Play 15 different games for at least an hour each.", Some(GAME_NOTE), |t| (t.games_played, 15.0)),
    // Secret: shown as "???" until unlocked.
    a!("night-shift", "Night Shift", Silver, true, false, "moon", Hours, "Spend 10 hours in calls between 2 and 5 in the morning.", None, |t| (t.late_night_hours, 10.0)),
    a!("echo-chamber", "Echo Chamber", Bronze, true, false, "ear", Hours, "Spend 3 hours alone in a call.", None, |t| (t.alone_hours, 3.0)),
    a!("fleet", "Fleet", Silver, true, false, "laptop", Count, "Be active on 3 different devices.", None, |t| (t.active_devices, 3.0)),
];

pub fn by_id(id: &str) -> Option<&'static AchievementDef> {
    ACHIEVEMENTS.iter().find(|a| a.id == id)
}

/// Every achievement whose rule is met by `t` (the caller diffs against what is already unlocked).
pub fn satisfied(t: &Totals) -> Vec<&'static str> {
    ACHIEVEMENTS.iter().filter(|a| { let (c, g) = (a.progress)(t); c >= g }).map(|a| a.id).collect()
}
