//! Composer personality touches (desktop `utils/composerFun.ts`, `utils/eggPools.ts`,
//! `hooks/useEasterEggs.ts`): the pure, clock-injected halves. Structural triggers only (clock,
//! length, click cadence): nothing here ever receives message text except `is_loud`, which only
//! looks at letter case. Ported: late-night placeholder, ALL CAPS "loud" box, disabled-send spam
//! escalation, once-per-session big-paste chip. Not ported (cosmetic ripples with a local ledger):
//! on-the-hour / first-of-day / rare send lines, the impact landing, the up-arrow line.
use std::sync::{Mutex, OnceLock};

pub const LATE_NIGHT_PLACEHOLDERS: [&str; 4] = [
    "Shouldn’t you be asleep?",
    "It’s the small hours. Message…",
    "Still up? Message…",
    "Sleep is also an option. Message…",
];

/// 03:00-04:59 local.
pub fn is_late_night(hour: u32) -> bool { (3..5).contains(&hour) }

/// Desktop `lateNightLine`: one line per night, rotating by the local day number.
pub fn late_night_line(hour: u32, day_number: i64) -> Option<&'static str> {
    is_late_night(hour).then(|| LATE_NIGHT_PLACEHOLDERS[day_number.rem_euclid(LATE_NIGHT_PLACEHOLDERS.len() as i64) as usize])
}

/// ALL CAPS detection: 6+ consecutive uppercase ASCII letters and not already all-lowercase.
pub fn is_loud(text: &str) -> bool {
    let mut run = 0;
    let mut loud = false;
    for c in text.chars() {
        if c.is_ascii_uppercase() { run += 1; if run >= 6 { loud = true; break; } } else { run = 0; }
    }
    loud && text != text.to_lowercase()
}

pub const BIG_PASTE_CHARS: usize = 2000;
pub const BIG_PASTE_LINES: [&str; 3] = ["That’s a lot of text.", "Big paste. Still encrypted, all of it.", "Hope they like reading."];

fn big_paste_shown() -> &'static Mutex<bool> {
    static S: OnceLock<Mutex<bool>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Once per app session, for a single long paste that fits under the cap.
pub fn claim_big_paste(pasted_len: usize, now_secs: i64) -> Option<&'static str> {
    if pasted_len < BIG_PASTE_CHARS { return None; }
    let mut shown = big_paste_shown().lock().unwrap();
    if *shown { return None; }
    *shown = true;
    Some(BIG_PASTE_LINES[now_secs.rem_euclid(BIG_PASTE_LINES.len() as i64) as usize])
}

// ── disabled-send spam ───────────────────────────────────────────────────────────────

pub const SPAM_FIRST_AT: usize = 5;
pub const SPAM_WINDOW_MS: i64 = 2000;
pub const SPAM_STEP: usize = 4;
pub const SPAM_STREAK_GAP_MS: i64 = 1500;
pub const SPAM_COOLDOWN_MS: i64 = 10_000;

pub const SPAM_STAGES: [&str; 3] = ["wobble", "sulk", "keys"];
const WOBBLE: [&str; 3] = ["Nothing to send.", "Still empty.", "Type first."];
const SULK: [&str; 3] = ["Tapping harder won’t help.", "It’s still empty.", "The button is not the problem."];
const KEYS: [&str; 3] = ["You have to write something first.", "Empty envelope. Try words.", "I’ll carry it once there’s something in it."];

#[derive(Default)]
pub struct SpamTracker {
    times: Vec<i64>,
    streak: usize,
    stage: Option<usize>,
    stage_at: usize,
    cool_until: i64,
    /// Which line of each pool this streak is on (a new streak = the next line).
    round: usize,
}

impl SpamTracker {
    pub fn reset(&mut self) { self.times.clear(); self.streak = 0; self.stage = None; self.stage_at = 0; }

    /// Record one click on the greyed-out send button; the stage that STARTS on this click and its
    /// line (desktop `createSendSpamTracker().click` + `onDisabledSendClick`).
    pub fn click(&mut self, now: i64) -> Option<(&'static str, &'static str)> {
        if now < self.cool_until { return None; }
        if let Some(&last) = self.times.last() { if now - last > SPAM_STREAK_GAP_MS { self.reset(); } }
        self.times.push(now);
        self.times.retain(|t| now - t <= SPAM_WINDOW_MS);
        self.streak += 1;
        let next = match self.stage {
            None => (self.times.len() >= SPAM_FIRST_AT).then_some(0),
            Some(s) if s < SPAM_STAGES.len() - 1 && self.streak - self.stage_at >= SPAM_STEP => Some(s + 1),
            _ => None,
        }?;
        self.stage = Some(next);
        self.stage_at = self.streak;
        if next == 0 { self.round += 1; }
        let pool: &[&'static str; 3] = [&WOBBLE, &SULK, &KEYS][next];
        let line = pool[self.round.saturating_sub(1) % pool.len()];
        let stage = SPAM_STAGES[next];
        if next == SPAM_STAGES.len() - 1 {
            self.cool_until = now + SPAM_COOLDOWN_MS;
            self.reset();
        }
        Some((stage, line))
    }
}

pub fn spam() -> &'static Mutex<SpamTracker> {
    static S: OnceLock<Mutex<SpamTracker>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// How long the bubble stays (desktop: keys 3400, sulk 2600, wobble 1800 ms).
pub fn spam_bubble_ms(stage: &str) -> u32 { match stage { "keys" => 3400, "sulk" => 2600, _ => 1800 } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_night_is_3_to_5_and_rotates_by_day() {
        assert_eq!(late_night_line(2, 0), None);
        assert_eq!(late_night_line(5, 0), None);
        assert_eq!(late_night_line(3, 0), Some("Shouldn’t you be asleep?"));
        assert_eq!(late_night_line(4, 1), Some("It’s the small hours. Message…"));
        assert_eq!(late_night_line(4, -1), Some("Sleep is also an option. Message…"));
    }

    #[test]
    fn loud_needs_six_capitals_in_a_row() {
        assert!(is_loud("WHY NOT HELLOO"));
        assert!(is_loud("abc ABCDEF"));
        assert!(!is_loud("ABCDE fghij"));
        assert!(!is_loud("hello"));
    }

    #[test]
    fn big_paste_is_once_per_session_and_length_gated() {
        assert_eq!(claim_big_paste(1999, 0), None);
        assert_eq!(claim_big_paste(2000, 1), Some("Big paste. Still encrypted, all of it."));
        assert_eq!(claim_big_paste(5000, 2), None);
    }

    #[test]
    fn spam_escalates_wobble_sulk_keys_then_cools_down() {
        let mut t = SpamTracker::default();
        for i in 0..4 { assert_eq!(t.click(i * 100), None); }
        assert_eq!(t.click(400), Some(("wobble", "Nothing to send.")));
        for i in 0..3 { assert_eq!(t.click(500 + i * 100), None); }
        assert_eq!(t.click(800).map(|s| s.0), Some("sulk"));
        for i in 0..3 { assert_eq!(t.click(900 + i * 100), None); }
        assert_eq!(t.click(1200), Some(("keys", "You have to write something first.")));
        // Cooling down: ignored for 10 s.
        assert_eq!(t.click(1300), None);
        for i in 0..6 { assert_eq!(t.click(5000 + i * 100), None); }
        // A pause longer than the streak gap restarts the streak.
        let mut t = SpamTracker::default();
        for i in 0..4 { t.click(i * 100); }
        assert_eq!(t.click(4000), None);
    }
}
