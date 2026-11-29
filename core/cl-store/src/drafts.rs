//! Unsent composer drafts (migration 13). Plain rows in / out; the caps live in `cl-sync::drafts`.
use rusqlite::{params, Connection, OptionalExtension};

use crate::Result;

pub fn put(c: &Connection, conversation_id: &str, text: &str, at: i64) -> Result<()> {
    c.execute(
        "INSERT INTO drafts (conversation_id, text, at) VALUES (?1, ?2, ?3)
         ON CONFLICT(conversation_id) DO UPDATE SET text = excluded.text, at = excluded.at",
        params![conversation_id, text, at],
    )?;
    Ok(())
}

pub fn remove(c: &Connection, conversation_id: &str) -> Result<()> {
    c.execute("DELETE FROM drafts WHERE conversation_id = ?1", [conversation_id])?;
    Ok(())
}

pub fn get(c: &Connection, conversation_id: &str) -> Result<Option<(String, i64)>> {
    Ok(c.query_row("SELECT text, at FROM drafts WHERE conversation_id = ?1", [conversation_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// Every draft, newest first: (conversation id, text, at).
pub fn all(c: &Connection) -> Result<Vec<(String, String, i64)>> {
    let mut st = c.prepare("SELECT conversation_id, text, at FROM drafts ORDER BY at DESC")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn delete_ids(c: &Connection, ids: &[String]) -> Result<()> {
    for id in ids {
        remove(c, id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::migrate;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        c
    }

    #[test]
    fn put_get_replace_remove() {
        let c = db();
        assert_eq!(get(&c, "a").unwrap(), None);
        put(&c, "a", "hello", 10).unwrap();
        put(&c, "a", "hello again", 20).unwrap();
        assert_eq!(get(&c, "a").unwrap(), Some(("hello again".into(), 20)));
        remove(&c, "a").unwrap();
        assert_eq!(get(&c, "a").unwrap(), None);
    }

    #[test]
    fn all_is_newest_first() {
        let c = db();
        put(&c, "a", "1", 10).unwrap();
        put(&c, "b", "2", 30).unwrap();
        put(&c, "c", "3", 20).unwrap();
        let ids: Vec<String> = all(&c).unwrap().into_iter().map(|r| r.0).collect();
        assert_eq!(ids, ["b", "c", "a"]);
        delete_ids(&c, &["b".into(), "a".into()]).unwrap();
        assert_eq!(all(&c).unwrap().len(), 1);
    }
}
