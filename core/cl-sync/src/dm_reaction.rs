//! A received reaction, applied to its target and (when the owner rule says so) recorded as a DM alert.
//! The store half of `reaction_rule::decide`: everything `decide` needs is read from the store here, in the same transaction.
use cl_store::{repo, rusqlite::Connection};

use crate::reaction_rule::{conv_kind_of, decide, newer_than_read, ReactionInput, ReactionOp};

/// Apply one `reaction` effect from `author` in `conv` (an envelope that reached `order_at`, the server's arrival time).
/// The reaction always lands on its target (only a message of THIS conversation); it ALSO becomes an alert (unread +1, a
/// banner) exactly when `decide` says so: the other person ADDED it in a 1:1 DM, for the first time, newer than the last-read point.
pub(crate) fn apply(c: &Connection, me: &str, conv: &str, author: &str, target_id: &str, emoji: &str, add: bool, order_at: &str, now_ms: i64) -> cl_store::Result<()> {
    let Some(target) = repo::message(c, target_id)?.filter(|m| m.conversation_id == conv) else { return Ok(()) };
    let already = repo::reaction_exists(c, target_id, author, emoji)?;
    repo::set_reaction(c, target_id, author, emoji, add)?;
    if target.deleted { return Ok(()); }
    let Some((ty, read_at)) = repo::conversation_type_and_read_at(c, conv)? else { return Ok(()) };
    let verdict = decide(ReactionInput {
        op: if add { ReactionOp::Add } else { ReactionOp::Remove },
        conv: conv_kind_of(&ty),
        on_my_message: target.author_user_id.as_deref() == Some(me),
        // A muted chat still counts unread like a muted message; whether it rings is decided when the banner is built.
        muted: false,
        from_me: author == me,
        newer_than_read: newer_than_read(order_at, &read_at, cl_crypto::time::parse_iso_ms(order_at).unwrap_or(0), now_ms),
        duplicate: already,
    });
    if verdict.affects_unread {
        repo::add_reaction_alert(c, &repo::ReactionAlert { conversation_id: conv.to_owned(), reactor_user_id: author.to_owned(), target_id: target_id.to_owned(), emoji: emoji.to_owned(), order_at: order_at.to_owned() })?;
    }
    Ok(())
}
