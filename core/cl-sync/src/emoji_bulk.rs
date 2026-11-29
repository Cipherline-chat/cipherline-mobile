//! Bulk emoji upload (server emojis and My Emojis): the decisions both phones share, so Android and iOS cannot drift.
//! Desktop has single-file pickers only, so the per-item rules are exactly the single-upload ones (`server_mod::validate_emoji_upload`,
//! `own_sync::emojis`); this module only adds what a batch needs: default names from file names that never collide, a plan against
//! the remaining slots, and how to react to a failed item (wait out a throttle, stop on a full server, otherwise carry on).
use crate::server_mod::emoji_name_from_file;

const NAME_MAX: usize = 32;

/// A valid, unused emoji name for a picked file: desktop's `nameFromFile` (lowercase, `[a-z0-9_]`, <= 32), at least 2
/// characters, and when taken (by the server/library or by an earlier item of the same batch) `_2`, `_3`... appended inside the 32.
pub fn unique_name(file_name: &str, taken: &[String]) -> String {
    let mut base = emoji_name_from_file(file_name);
    if base.len() < 2 { base.push_str("_emoji"); base.truncate(NAME_MAX); }
    if !taken.iter().any(|t| *t == base) { return base; }
    for n in 2u32.. {
        let suffix = format!("_{n}");
        let stem: String = base.chars().take(NAME_MAX - suffix.len()).collect();
        let cand = format!("{stem}{suffix}");
        if !taken.iter().any(|t| *t == cand) { return cand; }
    }
    unreachable!()
}

/// What to do with `picked` files when only `remaining` slots are left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchPlan {
    /// The first `accept` files are kept, in picked order.
    pub accept: u32,
    pub dropped: u32,
    /// Plain-words notice to show when something was left out (or nothing fits at all).
    pub message: Option<String>,
}

/// `noun` is "server" ("This server has ...") or "library" ("Your library ...").
pub fn plan_batch(picked: u32, remaining: u32, server: bool) -> BatchPlan {
    if picked <= remaining { return BatchPlan { accept: picked, dropped: 0, message: None }; }
    let accept = remaining;
    let dropped = picked - remaining;
    let message = if remaining == 0 {
        if server { "This server has reached its maximum number of custom emojis. Remove one you no longer use to add another.".to_owned() }
        else { "Your emoji library is full. Remove an emoji to add another.".to_owned() }
    } else {
        let room = format!("room for {remaining} more emoji{}", if remaining == 1 { "" } else { "s" });
        let left_out = format!("{dropped} picture{} left out", if dropped == 1 { " was" } else { "s were" });
        if server { format!("This server has {room}. The first {remaining} will be added; {left_out}.") }
        else { format!("Your library has {room}. The first {remaining} will be added; {left_out}.") }
    };
    BatchPlan { accept, dropped, message: Some(message) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The server throttled us (429): wait and retry the same item.
    RateLimited,
    /// Storage or the emoji count is used up: every later item would fail the same way, so stop.
    ServerFull,
    /// This item is bad (type, size, name taken, ...): record it and carry on.
    Item,
}

/// Classify an upload error by its message (the core already turned the server's codes into plain copy).
pub fn classify_failure(message: &str) -> FailureKind {
    let m = message.to_lowercase();
    if m.contains("too many") || m.contains("throttl") || m.contains("429") || m.contains("rate limit") { FailureKind::RateLimited }
    else if m.contains("doesn't fit in the server's storage") || m.contains("reached its maximum of") { FailureKind::ServerFull }
    else { FailureKind::Item }
}

/// Wait before retry number `attempt` (0-based) of a throttled item; `None` = give up on it. The server allows 20 emoji
/// uploads a minute per route (a fixed window), so the first wait is long enough to be past most of the window.
pub fn retry_delay_ms(attempt: u32) -> Option<u64> {
    [8_000, 20_000, 30_000].get(attempt as usize).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn names_come_from_the_file_and_never_collide() {
        assert_eq!(unique_name("My Cool-Pic.png", &[]), "my_cool_pic");
        assert_eq!(unique_name("wave.png", &t(&["wave"])), "wave_2");
        assert_eq!(unique_name("wave.png", &t(&["wave", "wave_2", "wave_3"])), "wave_4");
        assert_eq!(unique_name("a.png", &[]), "a_emoji", "one character is below the 2-character minimum");
        assert_eq!(unique_name("***.png", &[]), "___");
        // The suffix still fits inside 32.
        let long = format!("{}.png", "x".repeat(40));
        let first = unique_name(&long, &[]);
        assert_eq!(first.len(), 32);
        let second = unique_name(&long, &[first.clone()]);
        assert_eq!(second.len(), 32);
        assert!(second.ends_with("_2") && second != first);
        // Two files with the same name in one batch: the caller feeds the earlier pick back as taken.
        let mut taken = t(&["party"]);
        let a = unique_name("Party.gif", &taken); taken.push(a.clone());
        let b = unique_name("party.PNG", &taken);
        assert_eq!((a.as_str(), b.as_str()), ("party_2", "party_3"));
    }

    #[test]
    fn a_batch_larger_than_the_room_keeps_the_first_ones_and_says_so() {
        assert_eq!(plan_batch(3, 10, true), BatchPlan { accept: 3, dropped: 0, message: None });
        assert_eq!(plan_batch(10, 10, false).message, None, "exactly the room left fits");
        let p = plan_batch(12, 10, false);
        assert_eq!((p.accept, p.dropped), (10, 2));
        assert_eq!(p.message.as_deref(), Some("Your library has room for 10 more emojis. The first 10 will be added; 2 pictures were left out."));
        let p = plan_batch(2, 1, true);
        assert_eq!((p.accept, p.dropped), (1, 1));
        assert_eq!(p.message.as_deref(), Some("This server has room for 1 more emoji. The first 1 will be added; 1 picture was left out."));
        let p = plan_batch(4, 0, true);
        assert_eq!(p.accept, 0);
        assert!(p.message.unwrap().contains("maximum"));
    }

    #[test]
    fn failures_are_told_apart_by_what_to_do_next() {
        // The two server-full copies the core produces (server_mod::emoji_quota_message / emoji_count_message).
        assert_eq!(classify_failure(&crate::server_mod::emoji_quota_message(1 << 20, Some(1 << 20), false)), FailureKind::ServerFull);
        assert_eq!(classify_failure(&crate::server_mod::emoji_count_message(None)), FailureKind::ServerFull);
        assert_eq!(classify_failure("ThrottlerException: Too Many Requests"), FailureKind::RateLimited);
        assert_eq!(classify_failure("HTTP 429"), FailureKind::RateLimited);
        // A bad picture is that picture's problem only: the rest of the batch goes on.
        for m in ["Unsupported file type. Use JPG, PNG, WEBP, or GIF.", "File is 6.0 MB. Maximum is 5 MB.", "An emoji named \"wave\" already exists on this server.", "Upload failed"] {
            assert_eq!(classify_failure(m), FailureKind::Item, "{m}");
        }
    }

    #[test]
    fn throttled_items_back_off_then_give_up() {
        assert_eq!(retry_delay_ms(0), Some(8_000));
        assert!(retry_delay_ms(1) > retry_delay_ms(0));
        assert_eq!(retry_delay_ms(3), None);
    }
}
