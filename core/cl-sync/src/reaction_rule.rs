//! The ONE decision for a received reaction: may it light an unread indicator or ring a notification?
//!
//! Owner rule (2026-11-21, final): a reaction alerts ONLY in a 1:1 direct message, and only when the OTHER person ADDS one.
//! In a group chat, a server channel, a thread or anywhere else it produces NOTHING: no unread dot or count, no bump of the
//! conversation, no server-rail dot, no channel marker, no mention entry, no app-icon badge, no banner, no sound, no wake
//! notification, and it never re-marks a read conversation unread. Removing a reaction never alerts anywhere; neither does my own
//! reaction (from this or another of my devices), a duplicate of the same (reactor, message, emoji), or a reaction that is not
//! newer than the conversation's last-read point (history sync / backfill / restore / first load of a conversation).
//!
//! Pure on purpose (no store, no engine): every place that can see a reaction asks here, so the rule lives in one spot and is
//! tested over its whole input space.
//!
//! How an alerting DM reaction travels: it is never a message row (the thread must not show it). The pipeline records a
//! `reaction_alerts` row (`repo::add_reaction_alert`); `repo::unread_count` counts it as one new message, `notify_candidates` and
//! `take_notifications` see it, and `mark_read` / the synced read cursor clear it with the messages.

/// Whether a reaction in a 1:1 DM raises an indicator / banner. `true` since 2026-11-21 (owner: "yes build it").
pub const DM_REACTIONS_ALERT: bool = true;

/// A reaction that arrives with a server time within this of now counts as live even when the chat has no read marker yet.
pub const LIVE_WINDOW_MS: i64 = 120_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReactionOp { Add, Remove }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvKind {
    /// A 1:1 direct message.
    Dm,
    /// A group chat (NOT a DM for this rule).
    Group,
    /// A server text channel (and a call's chat).
    Channel,
    Thread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReactionInput {
    pub op: ReactionOp,
    pub conv: ConvKind,
    /// The reacted-to message is mine (an alert fires for a reaction on either person's message; kept for the callers' tests).
    pub on_my_message: bool,
    /// The conversation is muted / mentions-only (a notification level other than All).
    pub muted: bool,
    /// The reactor is me (this device or another of my devices).
    pub from_me: bool,
    /// Newer than the conversation's last-read point: a live or wake arrival, not history sync / backfill / restore / first load.
    pub newer_than_read: bool,
    /// This (reactor, message, emoji) was already on the message or already alerted once.
    pub duplicate: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReactionAlert {
    /// Counts toward unread (a dot / count, list order bump, app badge). A muted chat counts too, as a muted message does.
    pub affects_unread: bool,
    /// Banner, sound or wake notification (never in a muted chat).
    pub notify: bool,
}

pub fn decide(i: ReactionInput) -> ReactionAlert {
    let alert = DM_REACTIONS_ALERT && i.op == ReactionOp::Add && i.conv == ConvKind::Dm && !i.from_me && i.newer_than_read && !i.duplicate;
    ReactionAlert { affects_unread: alert, notify: alert && !i.muted }
}

/// Is a reaction that arrived at `order_at_ms` newer than the conversation's last-read point (`read_at`, ISO, empty = never read)?
/// With no read marker at all the only evidence of "live" is the clock: within [`LIVE_WINDOW_MS`] of `now_ms`.
pub fn newer_than_read(order_at: &str, read_at: &str, order_at_ms: i64, now_ms: i64) -> bool {
    if read_at.is_empty() { return now_ms - order_at_ms <= LIVE_WINDOW_MS; }
    order_at > read_at
}

/// A reaction envelope's conversation kind from the stored conversation `type` (`dm`, `direct`, `group`, ...). Unknown = Group:
/// the quiet side, so a conversation not yet filed never alerts.
pub fn conv_kind_of(stored_type: &str) -> ConvKind {
    match stored_type { "dm" | "direct" => ConvKind::Dm, "thread" => ConvKind::Thread, "channel" => ConvKind::Channel, _ => ConvKind::Group }
}

/// How a reaction's emoji reads in a banner: a unicode emoji as it is; a custom / server emoji (`:name:`, `<:name:id>`, `name:id`)
/// by name as `:name:` (it cannot be drawn in a notification).
pub fn emoji_for_banner(emoji: &str) -> String {
    // Stored rows from before the receive-side check may hold anything: bound and clean what a banner shows (I-04).
    let clean = crate::invisible::strip_labels(emoji);
    let t = clean.trim();
    let t = match t.char_indices().nth(32) { Some((i, _)) => &t[..i], None => t };
    let inner = t.strip_prefix('<').and_then(|x| x.strip_suffix('>')).unwrap_or(t);
    let inner = inner.strip_prefix('a').filter(|x| x.starts_with(':')).unwrap_or(inner);
    let is_name = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if let Some(rest) = inner.strip_prefix(':') {
        let name = rest.split(':').next().unwrap_or("");
        if is_name(name) { return format!(":{name}:"); }
    }
    if t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !t.is_empty() && t.chars().any(|c| c.is_ascii_alphabetic()) {
        // A bare shortcode name (`+1` style ids are mapped by the picker; a word is a custom emoji's name).
        return format!(":{t}:");
    }
    t.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [ConvKind; 4] = [ConvKind::Dm, ConvKind::Group, ConvKind::Channel, ConvKind::Thread];

    fn input(op: ReactionOp, conv: ConvKind) -> ReactionInput {
        ReactionInput { op, conv, on_my_message: false, muted: false, from_me: false, newer_than_read: true, duplicate: false }
    }

    #[test]
    fn nothing_alerts_outside_a_one_to_one_dm_in_any_combination() {
        for conv in KINDS.into_iter().filter(|c| *c != ConvKind::Dm) {
            for op in [ReactionOp::Add, ReactionOp::Remove] {
                for on_my_message in [true, false] {
                    for muted in [true, false] {
                        assert_eq!(decide(ReactionInput { on_my_message, muted, ..input(op, conv) }), ReactionAlert::default(), "{conv:?} {op:?} mine={on_my_message} muted={muted}");
                    }
                }
            }
        }
    }

    #[test]
    fn removing_a_reaction_never_alerts_even_in_a_dm() {
        for on_my_message in [true, false] {
            for muted in [true, false] {
                assert_eq!(decide(ReactionInput { on_my_message, muted, ..input(ReactionOp::Remove, ConvKind::Dm) }), ReactionAlert::default());
            }
        }
    }

    #[test]
    fn the_other_persons_add_in_a_dm_alerts_on_either_persons_message() {
        for on_my_message in [true, false] {
            assert_eq!(decide(ReactionInput { on_my_message, ..input(ReactionOp::Add, ConvKind::Dm) }), ReactionAlert { affects_unread: true, notify: true });
        }
    }

    #[test]
    fn a_muted_dm_still_counts_unread_like_a_muted_message_but_never_notifies() {
        assert_eq!(decide(ReactionInput { muted: true, ..input(ReactionOp::Add, ConvKind::Dm) }), ReactionAlert { affects_unread: true, notify: false });
    }

    #[test]
    fn my_own_history_old_and_duplicate_reactions_never_alert() {
        let base = input(ReactionOp::Add, ConvKind::Dm);
        assert_eq!(decide(ReactionInput { from_me: true, ..base }), ReactionAlert::default(), "mine (any of my devices)");
        assert_eq!(decide(ReactionInput { newer_than_read: false, ..base }), ReactionAlert::default(), "history / backfill / not newer than last read");
        assert_eq!(decide(ReactionInput { duplicate: true, ..base }), ReactionAlert::default(), "duplicate");
    }

    #[test]
    fn the_live_gate_uses_the_read_marker_or_failing_that_the_clock() {
        let now = 1_700_000_000_000;
        assert!(newer_than_read("2026-01-01T00:00:02.000Z", "2026-01-01T00:00:01.000Z", 0, now));
        assert!(!newer_than_read("2026-01-01T00:00:01.000Z", "2026-01-01T00:00:01.000Z", 0, now), "exactly at the read point is read");
        assert!(!newer_than_read("2026-01-01T00:00:00.000Z", "2026-01-01T00:00:01.000Z", 0, now));
        assert!(newer_than_read("x", "", now - 1_000, now), "no marker: a fresh arrival is live");
        assert!(!newer_than_read("x", "", now - LIVE_WINDOW_MS - 1, now), "no marker: an old one is a backlog");
    }

    #[test]
    fn stored_types_map_to_the_quiet_side_when_unknown() {
        assert_eq!(conv_kind_of("dm"), ConvKind::Dm);
        assert_eq!(conv_kind_of("direct"), ConvKind::Dm);
        assert_eq!(conv_kind_of("group"), ConvKind::Group);
        assert_eq!(conv_kind_of("unknown"), ConvKind::Group);
        assert_eq!(conv_kind_of("channel"), ConvKind::Channel);
    }

    #[test]
    fn a_banner_names_a_custom_emoji_and_shows_a_unicode_one() {
        assert_eq!(emoji_for_banner("👍"), "👍");
        assert_eq!(emoji_for_banner("❤️"), "❤️");
        assert_eq!(emoji_for_banner(":party_blob:"), ":party_blob:");
        assert_eq!(emoji_for_banner("<:party_blob:123456>"), ":party_blob:");
        assert_eq!(emoji_for_banner("<a:dance:99>"), ":dance:");
        assert_eq!(emoji_for_banner("party_blob"), ":party_blob:");
    }

    /// Audit I-04: whatever a stored reaction holds, the banner shows a bounded, bidi-free string.
    #[test]
    fn the_banner_emoji_is_bounded_and_cleaned() {
        let out = emoji_for_banner(&format!("\u{202e}{}", "ab c".repeat(10_000)));
        assert!(out.chars().count() <= 32 && !out.contains('\u{202e}'), "{out:?}");
        assert_eq!(emoji_for_banner("👍"), "👍");
    }
}
