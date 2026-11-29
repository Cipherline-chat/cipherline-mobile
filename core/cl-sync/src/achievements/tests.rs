//! Tests for the achievements port: replays the vectors generated from desktop's own TypeScript
//! (`oracle/achievements-vectors.mjs` -> `test-vectors/achievements.json`) plus CRDT property tests.
use serde_json::{json, Value};

use super::catalog::{satisfied, ACHIEVEMENTS};
use super::levels::{level_for_points, points_from};
use super::state::*;

static VECTORS: &str = include_str!("../../../../test-vectors/achievements.json");

fn vectors() -> Value {
    serde_json::from_str(VECTORS).unwrap()
}

/// Numbers compare as f64 (JS has one number type; `1` and `1.0` are the same value).
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), norm(x))).collect()),
        o => o.clone(),
    }
}

fn st(v: &Value) -> AchievementsState {
    serde_json::from_value(v.clone()).expect("desktop state parses as a native state")
}
fn to_v(s: &AchievementsState) -> Value {
    serde_json::to_value(s).unwrap()
}
fn snake(k: &str) -> String {
    let mut o = String::new();
    for c in k.chars() {
        if c.is_ascii_uppercase() { o.push('_'); o.push(c.to_ascii_lowercase()); } else { o.push(c); }
    }
    o
}

#[test]
fn sanitize_matches_desktop() {
    for (i, c) in vectors()["sanitize"].as_array().unwrap().iter().enumerate() {
        let got = to_v(&sanitize_state(&c["raw"], None));
        assert_eq!(norm(&got), norm(&c["expected"]), "sanitize case {i}: {}", c["raw"]);
    }
}

#[test]
fn merge_matches_desktop_in_both_orders() {
    for (i, c) in vectors()["merge"].as_array().unwrap().iter().enumerate() {
        let (a, b) = (st(&c["a"]), st(&c["b"]));
        assert_eq!(norm(&to_v(&merge_state(&a, &b))), norm(&c["ab"]), "merge ab case {i}");
        assert_eq!(norm(&to_v(&merge_state(&b, &a))), norm(&c["ba"]), "merge ba case {i}");
    }
}

#[test]
fn totals_and_rules_match_desktop() {
    for (i, c) in vectors()["totals"].as_array().unwrap().iter().enumerate() {
        let s = st(&c["state"]);
        let ctx = TotalsContext {
            egg_count: c["ctx"]["eggCount"].as_u64().unwrap(),
            account_created_ms: c["ctx"]["accountCreatedMs"].as_i64(),
            profile_custom: c["ctx"]["profileCustom"].as_bool().unwrap(),
            now: c["ctx"]["now"].as_i64().unwrap(),
        };
        let t = compute_totals(&s, &ctx);
        let got = serde_json::to_value(&t).unwrap();
        for (k, want) in c["totals"].as_object().unwrap() {
            let g = got.get(snake(k)).unwrap_or_else(|| panic!("no total {k}"));
            let (g, w) = (g.as_f64().unwrap(), want.as_f64().unwrap());
            assert!((g - w).abs() < 1e-9, "totals case {i} {k}: {g} vs {w}");
        }
        let want_sat: Vec<&str> = c["satisfied"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(satisfied(&t), want_sat, "satisfied case {i}");
        for a in ACHIEVEMENTS {
            let (cur, tgt) = (a.progress)(&t);
            let w = &c["progress"][a.id];
            assert!((cur - w["current"].as_f64().unwrap()).abs() < 1e-9 && (tgt - w["target"].as_f64().unwrap()).abs() < 1e-9, "progress {} case {i}", a.id);
        }
    }
}

#[test]
fn mutations_match_desktop() {
    for (i, c) in vectors()["mutations"].as_array().unwrap().iter().enumerate() {
        let mut s = AchievementsState::default();
        for op in c["ops"].as_array().unwrap() {
            let dev = op["dev"].as_str().unwrap_or("");
            s = match op["op"].as_str().unwrap() {
                "addMessage" => add_message(s, dev, op["server"].as_str(), op["day"].as_str().unwrap()),
                "addCallTime" => {
                    let t = &op["t"];
                    add_call_time(s, dev, &CallTick { dt_ms: t["dtMs"].as_i64().unwrap(), people: t["people"].as_u64().unwrap(), is_host: t["isHost"].as_bool().unwrap(), session_ms: t["sessionMs"].as_u64().unwrap(), hour: t["hour"].as_u64().unwrap() as u32, day: t["day"].as_str().unwrap() })
                }
                "notePeople" => note_people(s, dev, op["people"].as_u64().unwrap(), op["isHost"].as_bool().unwrap()),
                "addVerified" => add_verified(s, op["peer"].as_str().unwrap()),
                "addGameTime" => add_game_time(s, dev, op["game"].as_str().unwrap(), op["dtMs"].as_i64().unwrap()),
                "markDay" => mark_day(s, op["day"].as_str().unwrap()),
                "setMostPlayed" => set_most_played_pref(s, op["on"].as_bool().unwrap(), op["now"].as_u64().unwrap()),
                "unlock" => unlock_ids(s, &op["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect::<Vec<_>>(), op["month"].as_str().unwrap()),
                other => panic!("unknown op {other}"),
            };
        }
        assert_eq!(norm(&to_v(&s)), norm(&c["expected"]), "mutation sequence {i}");
    }
}

#[test]
fn payload_is_byte_compatible_with_desktop() {
    for (i, c) in vectors()["payload"].as_array().unwrap().iter().enumerate() {
        let s = st(&c["state"]);
        // Reading desktop's payload gives the same state...
        assert_eq!(parse_payload(c["payload"].as_str().unwrap()).unwrap(), s, "parse payload {i}");
        // ...and what we write parses back (as JSON values) to what desktop wrote.
        let ours: Value = serde_json::from_str(&build_payload(&s, c["now"].as_i64().unwrap())).unwrap();
        let theirs: Value = serde_json::from_str(c["payload"].as_str().unwrap()).unwrap();
        assert_eq!(norm(&ours), norm(&theirs), "build payload {i}");
    }
}

#[test]
fn levels_match_desktop() {
    for c in vectors()["levels"].as_array().unwrap() {
        if let Some(p) = c["points"].as_u64() {
            if let Some(l) = c["level"].as_u64() {
                assert_eq!(level_for_points(p), l, "level for {p}");
            } else {
                let ids: Vec<&str> = c["unlocked"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
                assert_eq!(points_from(ids, c["eggs"].as_u64().unwrap()), p);
            }
        }
    }
}

#[test]
fn catalog_matches_desktop() {
    let v = vectors();
    let want = v["catalog"].as_array().unwrap();
    assert_eq!(ACHIEVEMENTS.len(), want.len());
    for (a, w) in ACHIEVEMENTS.iter().zip(want) {
        assert_eq!(a.id, w["id"].as_str().unwrap());
        assert_eq!(a.name, w["name"].as_str().unwrap());
        assert_eq!(a.description, w["description"].as_str().unwrap());
        assert_eq!(a.tier.as_str(), w["tier"].as_str().unwrap());
        assert_eq!(a.secret, w["secret"].as_bool().unwrap());
        assert_eq!(a.starter, w["starter"].as_bool().unwrap(), "{}", a.id);
        assert_eq!(a.icon, w["icon"].as_str().unwrap());
        assert_eq!(a.unit.as_str(), w["unit"].as_str().unwrap());
    }
}

// ── CRDT properties (seeded; no external crate) ─────────────────────────────────────────────

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 { self.next() % n }
}

fn random_state(r: &mut Lcg) -> AchievementsState {
    let mut s = AchievementsState::default();
    for _ in 0..r.below(4) {
        let dev = ["d1", "d2", "d3"][r.below(3) as usize];
        let c = s.devices.entry(dev.into()).or_default();
        c.voice_ms = r.below(1_000_000);
        c.messages = r.below(5000);
        c.peak_call_people = r.below(25);
        c.longest_call_ms = r.below(10_000_000);
        if r.below(2) == 0 { c.game_ms.insert(format!("g{}", r.below(3)), r.below(9_000_000)); }
    }
    for _ in 0..r.below(20) { s = mark_day(s, &day_key(1_767_225_600_000 + r.below(90) as i64 * DAY_MS, 0)); }
    for _ in 0..r.below(5) { s = add_verified(s, &format!("u{}", r.below(8))); }
    for _ in 0..r.below(4) { s = add_message(s, "d1", Some(&format!("s{}", r.below(8))), "2026-01-01"); s.devices.get_mut("d1").unwrap().messages = r.below(100); }
    for _ in 0..r.below(4) { s.unlocked.insert(["msgs-10", "verify-1", "fleet"][r.below(3) as usize].into(), ["2026-01", "2026-05", "2026-11"][r.below(3) as usize].into()); }
    s.prefs = Prefs { most_played: r.below(2) == 0, at: r.below(3) };
    s
}

#[test]
fn merge_is_commutative_associative_idempotent() {
    let mut r = Lcg(42);
    for i in 0..300 {
        let (a, b, c) = (random_state(&mut r), random_state(&mut r), random_state(&mut r));
        assert_eq!(merge_state(&a, &b), merge_state(&b, &a), "commutative {i}");
        assert_eq!(merge_state(&merge_state(&a, &b), &c), merge_state(&a, &merge_state(&b, &c)), "associative {i}");
        assert_eq!(merge_state(&a, &a), a, "idempotent {i}");
        let m = merge_state(&a, &b);
        assert_eq!(merge_state(&m, &a), m, "absorbs a {i}");
        assert_eq!(merge_state(&m, &b), m, "absorbs b {i}");
    }
}

#[test]
fn two_devices_never_double_count() {
    // Phone and desktop each count their own messages; merging in any order and any number of times
    // gives the SUM, once.
    let mut phone = AchievementsState::default();
    let mut desktop = AchievementsState::default();
    for _ in 0..7 { phone = add_message(phone, "phone", None, "2026-11-14"); }
    for _ in 0..5 { desktop = add_message(desktop, "desktop", Some("srv"), "2026-11-13"); }
    let once = merge_state(&phone, &desktop);
    let many = merge_state(&merge_state(&once, &phone), &merge_state(&desktop, &once));
    let ctx = TotalsContext { egg_count: 0, account_created_ms: None, profile_custom: false, now: 0 };
    assert_eq!(compute_totals(&many, &ctx).messages, 12.0);
    assert_eq!(compute_totals(&many, &ctx).servers, 1.0);
    assert_eq!(compute_totals(&many, &ctx).best_streak, 2.0);
    assert_eq!(once, many);
    // The same device id on both sides is one device, not two (a restore from a backup).
    let restored = merge_state(&phone, &phone.clone());
    assert_eq!(compute_totals(&restored, &ctx).messages, 7.0);
}

#[test]
fn a_late_night_call_alone_counts_in_the_right_buckets() {
    let s = add_call_time(AchievementsState::default(), "d", &CallTick { dt_ms: 60_000, people: 1, is_host: true, session_ms: 60_000, hour: 3, day: "2026-11-14" });
    let c = &s.devices["d"];
    assert_eq!((c.voice_ms, c.alone_ms, c.late_night_ms, c.hosted_peak), (60_000, 60_000, 60_000, 1));
    let s = add_call_time(s, "d", &CallTick { dt_ms: 60_000, people: 3, is_host: false, session_ms: 120_000, hour: 5, day: "2026-11-14" });
    let c = &s.devices["d"];
    assert_eq!((c.voice_ms, c.alone_ms, c.late_night_ms, c.peak_call_people, c.longest_call_ms), (120_000, 60_000, 60_000, 3, 120_000));
}

#[test]
fn local_day_keys_follow_the_offset() {
    // 2026-11-14 23:30 UTC is already the 15th in UTC+2 and still the 14th in UTC-5.
    let t = days_from_civil(2026, 11, 14) * DAY_MS + 23 * 3_600_000 + 30 * 60_000;
    assert_eq!(day_key(t, 0), "2026-11-14");
    assert_eq!(day_key(t, 120), "2026-11-15");
    assert_eq!(day_key(t, -300), "2026-11-14");
    assert_eq!(month_key(t), "2026-11");
    assert_eq!(day_number("1970-01-02"), 1);
}

/// REVERSE direction: with `ACH_REVERSE_OUT=<file>` set, writes Rust-made merges and payloads for
/// `oracle/verify-achievements-vectors.mjs`, which feeds them through desktop's own TypeScript.
#[test]
fn emit_reverse_vectors_for_the_desktop_oracle() {
    let Ok(path) = std::env::var("ACH_REVERSE_OUT") else { return };
    let mut r = Lcg(7);
    let mut cases = vec![];
    for _ in 0..40 {
        let (a, b) = (random_state(&mut r), random_state(&mut r));
        let m = merge_state(&a, &b);
        cases.push(json!({ "a": a, "b": b, "merged": m, "payload": build_payload(&m, 1_700_000_000_000) }));
    }
    std::fs::write(path, serde_json::to_string(&json!({ "cases": cases })).unwrap()).unwrap();
}
