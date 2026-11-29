//! Whose message is it? Desktop answers "mine" by `sender_user_id`, and, for a row that carries
//! no user id (history vaults, older rows), by whether its `sender_device_id` is one of the
//! account's own devices (`ChatPane.isOwnRow`). The phone used to look at the user id alone, so an
//! own message imported without one read as a stranger's ("Unknown User" above your own text).
//!
//! The account's device ids are cached in `meta` (`own_device_ids`, a JSON array) whenever they
//! are listed (settings, own-device sync) and from every history import; [`attribute`] then
//! re-files any author-less row from one of those devices under the account's user id.

use cl_store::repo;
use cl_store::rusqlite::{params_from_iter, Connection};

const KEY: &str = "own_device_ids";
/// More than any real account has; bounds what a hostile list can make us store.
const MAX_DEVICES: usize = 64;

fn plausible(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The cached own device ids (empty when never listed).
pub fn own_devices(c: &Connection) -> Vec<String> {
    repo::meta_get(c, KEY).ok().flatten().and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()).unwrap_or_default()
}

/// Union `ids` into the cache. Returns the full set.
pub fn remember(c: &Connection, ids: &[String]) -> Vec<String> {
    let mut all = own_devices(c);
    for id in ids.iter().filter(|i| plausible(i)) {
        if all.len() < MAX_DEVICES && !all.contains(id) { all.push(id.clone()); }
    }
    let _ = repo::meta_set(c, KEY, &serde_json::to_string(&all).unwrap_or_else(|_| "[]".into()));
    all
}

/// Is a row with this author / device ours? A row WITH a user id is decided by it alone.
pub fn is_mine(author_user_id: Option<&str>, author_device_id: Option<&str>, me: &str, own_devices: &[String]) -> bool {
    if me.is_empty() { return false; }
    match author_user_id.filter(|a| !a.is_empty()) {
        Some(a) => a == me,
        None => author_device_id.is_some_and(|d| own_devices.iter().any(|o| o == d)),
    }
}

/// Re-file every author-less row sent from one of `devices` under `me` (and mark it sent).
/// Returns how many rows changed.
pub fn attribute(c: &Connection, me: &str, devices: &[String]) -> usize {
    let devices: Vec<&String> = devices.iter().filter(|d| plausible(d)).collect();
    if me.is_empty() || devices.is_empty() { return 0; }
    let marks = std::iter::repeat("?").take(devices.len()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "UPDATE messages SET author_user_id = ?1, status = CASE WHEN status = 'received' THEN 'sent' ELSE status END
         WHERE (author_user_id IS NULL OR author_user_id = '') AND placeholder = 0 AND author_device_id IN ({marks})"
    );
    let args = std::iter::once(me).chain(devices.iter().map(|d| d.as_str()));
    c.execute(&sql, params_from_iter(args)).unwrap_or(0)
}

fn unattributed_conversations(c: &Connection) -> Vec<String> {
    let Ok(mut q) = c.prepare("SELECT DISTINCT conversation_id FROM messages WHERE (author_user_id IS NULL OR author_user_id = '') AND placeholder = 0 AND author_device_id IS NOT NULL") else { return vec![] };
    let rows = q.query_map([], |r| r.get::<_, String>(0));
    let out = match rows { Ok(it) => it.filter_map(|r| r.ok()).collect(), Err(_) => vec![] };
    out
}

impl crate::engine::Engine {
    /// The account's device ids were just listed: cache them and re-file author-less rows from
    /// those devices under this account (see the module docs). Cheap when nothing changes.
    pub fn note_own_devices(&self, ids: &[String]) {
        let Some(me) = self.user_id() else { return };
        let touched = self.with_store(|s| {
            let all = remember(s.conn(), ids);
            let convs = unattributed_conversations(s.conn());
            if convs.is_empty() || attribute(s.conn(), &me, &all) == 0 { vec![] } else { convs }
        });
        if !touched.is_empty() { self.emit(crate::engine::EngineEvent::MessagesChanged(touched.into_iter().collect())); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_store::repo::Message;
    use cl_store::Store;

    fn row(id: &str, author: Option<&str>, device: Option<&str>, placeholder: bool) -> Message {
        Message {
            id: id.into(), conversation_id: "c1".into(), author_user_id: author.map(str::to_owned), author_device_id: device.map(str::to_owned),
            kind: "text".into(), content_json: r#"{"type":"text","text":"hi"}"#.into(), body_text: Some("hi".into()),
            sent_at: "2026-11-01T00:00:00.000Z".into(), order_at: "2026-11-01T00:00:00.000Z".into(), status: "received".into(),
            edited_at: None, deleted: false, placeholder, saved: false, reply_to_id: None,
        }
    }

    fn store() -> Store {
        let s = Store::open_in_memory(&[7; 32]).unwrap();
        repo::ensure_conversation(s.conn(), "c1", "2026-11-01T00:00:00.000Z").unwrap();
        s
    }

    #[test]
    fn a_user_id_decides_alone_and_a_device_only_decides_when_there_is_no_user_id() {
        let own = vec!["dev-desktop".to_owned()];
        assert!(is_mine(Some("me"), None, "me", &own));
        assert!(!is_mine(Some("bob"), Some("dev-desktop"), "me", &own), "a user id that is someone else's is never overridden by a device");
        assert!(is_mine(None, Some("dev-desktop"), "me", &own));
        assert!(is_mine(Some(""), Some("dev-desktop"), "me", &own), "an empty id is no id");
        assert!(!is_mine(None, Some("dev-other"), "me", &own));
        assert!(!is_mine(None, None, "me", &own), "nothing identifies it: not guessed");
        assert!(!is_mine(None, Some("dev-desktop"), "", &own), "signed out: nothing is mine");
    }

    #[test]
    fn the_cache_unions_dedupes_and_drops_junk() {
        let s = store();
        assert!(own_devices(s.conn()).is_empty());
        remember(s.conn(), &["a".into(), "b".into()]);
        let all = remember(s.conn(), &["b".into(), "c".into(), "bad id!".into(), "".into()]);
        assert_eq!(all, vec!["a", "b", "c"]);
        assert_eq!(own_devices(s.conn()), all);
    }

    #[test]
    fn attribute_files_own_device_rows_under_me_and_touches_nothing_else() {
        let s = store();
        for m in [
            row("own-desktop", None, Some("dev-desktop"), false),
            row("own-empty", Some(""), Some("dev-desktop"), false),
            row("theirs", Some("bob"), Some("dev-desktop"), false),
            row("stranger-device", None, Some("dev-x"), false),
            row("no-device", None, None, false),
            row("placeholder", None, Some("dev-desktop"), true),
        ] { repo::insert_message(s.conn(), &m).unwrap(); }
        assert_eq!(attribute(s.conn(), "me", &["dev-desktop".into()]), 2);
        let get = |id: &str| repo::message(s.conn(), id).unwrap().unwrap();
        assert_eq!((get("own-desktop").author_user_id.as_deref(), get("own-desktop").status.as_str()), (Some("me"), "sent"));
        assert_eq!(get("own-empty").author_user_id.as_deref(), Some("me"));
        assert_eq!(get("theirs").author_user_id.as_deref(), Some("bob"));
        assert_eq!(get("stranger-device").author_user_id, None);
        assert_eq!(get("no-device").author_user_id, None);
        assert_eq!(get("placeholder").author_user_id, None);
        assert_eq!(attribute(s.conn(), "me", &["dev-desktop".into()]), 0, "idempotent");
        assert_eq!(attribute(s.conn(), "me", &[]), 0);
    }
}
