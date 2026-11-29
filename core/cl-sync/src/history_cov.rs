//! Which stretches of a server channel's history this device has loaded COMPLETELY, and so
//! where the holes are. Port of desktop `utils/channelHistoryCoverage.ts` (same names, same
//! rules). Session state, deliberately NOT persisted: a cache loaded from disk starts
//! uncovered, the first newest-page fetch covers the top, and the rows below are re-proven a
//! page at a time. Bounds are rows (server id + created_at ms).

/// Server page size for channel history (the API caps `limit` at 100).
pub const HISTORY_PAGE_SIZE: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound { pub id: String, pub ts: i64 }

/// A run of server history known to be loaded completely, bound rows included. `lo: None`
/// reaches the first message of the channel; `hi: None` reaches the live top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment { pub lo: Option<Bound>, pub hi: Option<Bound> }

/// Oldest first, pairwise disjoint (non-touching).
pub type Coverage = Vec<Segment>;

/// A row as the gap logic sees it: its server id (local id for a pending row) and time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowRef { pub id: String, pub ts: i64 }

fn lo_ts(s: &Segment) -> i64 { s.lo.as_ref().map_or(i64::MIN, |b| b.ts) }
fn hi_ts(s: &Segment) -> i64 { s.hi.as_ref().map_or(i64::MAX, |b| b.ts) }

pub fn bound_of(r: &RowRef) -> Bound { Bound { id: r.id.clone(), ts: r.ts } }

/// How an `around` page of `limit` rows splits (mirrors the API's `aroundSplit`).
pub fn around_split(limit: usize) -> (usize, usize) {
    let older = (limit - 1) / 2;
    (older, limit - 1 - older)
}

#[derive(Clone, Debug)]
pub enum PageRequest {
    Newest { limit: usize },
    Before { limit: usize, cursor: Bound },
    After { limit: usize, cursor: Bound },
    Around { limit: usize, target_id: String },
}

/// The range of server history one response PROVES complete, or None when it proves nothing.
/// A side is open (None) when the response came back SHORT on that side.
pub fn range_for_page(req: &PageRequest, raw: &[RowRef]) -> Option<Segment> {
    let mut rows = raw.to_vec();
    rows.sort_by_key(|r| r.ts);
    let oldest = rows.first().map(bound_of);
    let newest = rows.last().map(bound_of);
    let limit = match req { PageRequest::Newest { limit } | PageRequest::Before { limit, .. } | PageRequest::After { limit, .. } | PageRequest::Around { limit, .. } => *limit };
    let short = rows.len() < limit;
    match req {
        PageRequest::Newest { .. } => Some(Segment { lo: if short { None } else { oldest }, hi: None }),
        PageRequest::Before { cursor, .. } => Some(Segment { lo: if short { None } else { oldest }, hi: Some(cursor.clone()) }),
        PageRequest::After { cursor, .. } => Some(Segment { lo: Some(cursor.clone()), hi: if short { None } else { newest } }),
        PageRequest::Around { limit, target_id } => {
            let idx = rows.iter().position(|r| &r.id == target_id)?;
            let (so, sn) = around_split(*limit);
            let newer = rows.len() - idx - 1;
            Some(Segment { lo: if idx < so { None } else { oldest }, hi: if newer < sn { None } else { newest } })
        }
    }
}

fn touches(a: &Segment, b: &Segment) -> bool { lo_ts(a) <= hi_ts(b) && lo_ts(b) <= hi_ts(a) }

/// Add a proven range, merging every segment it touches.
pub fn add_covered_range(cov: &Coverage, range: Option<Segment>) -> Coverage {
    let Some(range) = range else { return cov.clone() };
    let mut merged = range;
    let mut rest = Vec::new();
    for s in cov {
        if touches(s, &merged) {
            merged = Segment {
                lo: match (&s.lo, &merged.lo) { (Some(a), Some(b)) => Some(if a.ts <= b.ts { a.clone() } else { b.clone() }), _ => None },
                hi: match (&s.hi, &merged.hi) { (Some(a), Some(b)) => Some(if a.ts >= b.ts { a.clone() } else { b.clone() }), _ => None },
            };
        } else {
            rest.push(s.clone());
        }
    }
    rest.push(merged);
    rest.sort_by_key(lo_ts);
    rest
}

/// The socket dropped: "reaches the live top" can no longer be trusted. Pin the top segment's
/// open end to the newest cached row.
pub fn demote_live_top(cov: &Coverage, cached: &[RowRef]) -> Coverage {
    let Some(top) = cov.last() else { return cov.clone() };
    if top.hi.is_some() { return cov.clone(); }
    let newest = cached.iter().max_by_key(|r| r.ts).map(bound_of);
    let mut head = cov[..cov.len() - 1].to_vec();
    match newest {
        Some(n) if !top.lo.as_ref().is_some_and(|l| n.ts < l.ts) => { head.push(Segment { lo: top.lo.clone(), hi: Some(n) }); head }
        _ => head,
    }
}

pub fn reaches_history_start(cov: &Coverage) -> bool { cov.first().is_some_and(|s| s.lo.is_none()) }

/// One hole in the loaded history. `before_row_id` is the cached row the marker sits directly
/// ABOVE. `newer` set → fill with `before_id` (scrolling up into it); `older` set → `after_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap { pub key: String, pub before_row_id: String, pub older: Option<Bound>, pub newer: Option<Bound> }

/// Where the holes are, placed against the cached thread (chronological, oldest first).
pub fn history_gaps(cov: &Coverage, rows: &[RowRef]) -> Vec<Gap> {
    if cov.is_empty() || rows.is_empty() { return Vec::new(); }
    let first_at_or_after = |b: &Bound| -> Option<String> {
        if let Some(r) = rows.iter().find(|r| r.id == b.id) { return Some(r.id.clone()); }
        rows.iter().find(|r| r.ts >= b.ts).map(|r| r.id.clone())
    };
    let first_after = |b: &Bound| -> Option<String> { rows.iter().find(|r| r.ts > b.ts && r.id != b.id).map(|r| r.id.clone()) };
    let k = |b: &Option<Bound>| b.as_ref().map_or("∅".to_owned(), |b| b.id.clone());
    let mut out = Vec::new();
    for (i, seg) in cov.iter().enumerate() {
        let Some(lo) = &seg.lo else { continue };
        let older = if i > 0 { cov[i - 1].hi.clone() } else { None };
        if let Some(at) = first_at_or_after(lo) {
            out.push(Gap { key: format!("{}|{}", k(&older), lo.id), before_row_id: at, older, newer: Some(lo.clone()) });
        }
    }
    let top = cov.last().unwrap();
    if let Some(hi) = &top.hi {
        if let Some(at) = first_after(hi) {
            out.push(Gap { key: format!("{}|∅", hi.id), before_row_id: at, older: Some(hi.clone()), newer: None });
        }
    }
    out
}

// ── engine wiring ──

use crate::engine::Engine;
use crate::Result;

/// One hole as the apps draw it. `before_row_id` is the LOCAL id of the row it sits above.
/// `missing` = messages are known to be missing between two loaded stretches (older bound
/// known); otherwise it is the "load older messages" marker at the top.
#[derive(Clone, Debug)]
pub struct ChannelGap { pub key: String, pub before_row_id: String, pub missing: bool }

pub enum Page { Newest, Before(Bound), After(Bound) }

impl Engine {
    /// The cached thread of a channel as (server-or-local id, time), oldest first, with each row's local id.
    fn gap_rows(&self, channel_id: &str) -> Vec<(RowRef, String)> {
        self.with_store(|s| -> cl_store::Result<Vec<(RowRef, String)>> {
            let mut st = s.conn().prepare("SELECT COALESCE(server_id, id), id, order_at FROM messages WHERE conversation_id = ?1 ORDER BY order_at ASC, id ASC")?;
            let v = st.query_map([channel_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
                .filter_map(|r| r.ok())
                .filter_map(|(sid, id, at)| Some((RowRef { id: sid, ts: cl_crypto::time::parse_iso_ms(&at)? }, id)))
                .collect();
            Ok(v)
        }).unwrap_or_default()
    }

    pub(crate) fn coverage_of(&self, channel_id: &str) -> Coverage {
        self.channel_cov.lock().unwrap().get(channel_id).cloned().unwrap_or_default()
    }

    pub(crate) fn record_coverage(&self, channel_id: &str, req: &PageRequest, raw: &[RowRef]) {
        let mut m = self.channel_cov.lock().unwrap();
        let cur = m.get(channel_id).cloned().unwrap_or_default();
        m.insert(channel_id.to_owned(), add_covered_range(&cur, range_for_page(req, raw)));
    }

    /// The socket dropped: no channel's "reaches the live top" can be trusted any more.
    pub(crate) fn demote_live_tops(&self) {
        let ids: Vec<String> = self.channel_cov.lock().unwrap().keys().cloned().collect();
        for id in ids {
            let rows: Vec<RowRef> = self.gap_rows(&id).into_iter().map(|(r, _)| r).collect();
            let mut m = self.channel_cov.lock().unwrap();
            if let Some(c) = m.get(&id).cloned() { m.insert(id, demote_live_top(&c, &rows)); }
        }
    }

    /// The holes in a channel's loaded history (empty until this session has fetched its newest page).
    pub fn channel_gaps(&self, channel_id: &str) -> Vec<ChannelGap> {
        let cov = self.coverage_of(channel_id);
        if cov.is_empty() { return Vec::new(); }
        let rows = self.gap_rows(channel_id);
        let refs: Vec<RowRef> = rows.iter().map(|(r, _)| r.clone()).collect();
        history_gaps(&cov, &refs).into_iter().filter_map(|g| {
            let local = rows.iter().find(|(r, _)| r.id == g.before_row_id).map(|(_, l)| l.clone())?;
            Some(ChannelGap { key: g.key, before_row_id: local, missing: g.older.is_some() })
        }).collect()
    }

    /// The channel's first message is loaded (nothing older exists server-side).
    pub fn channel_reaches_start(&self, channel_id: &str) -> bool { reaches_history_start(&self.coverage_of(channel_id)) }

    /// Fill one gap from the side the reader is approaching (`from_above` = scrolling down into
    /// it: fetch NEWER rows after the stretch above). Returns whether it moved.
    pub async fn fill_channel_gap(&self, server_id: &str, channel_id: &str, key: &str, from_above: bool) -> Result<bool> {
        let cov = self.coverage_of(channel_id);
        let rows: Vec<RowRef> = self.gap_rows(channel_id).into_iter().map(|(r, _)| r).collect();
        let Some(gap) = history_gaps(&cov, &rows).into_iter().find(|g| g.key == key) else { return Ok(false) };
        let page = match (&gap.older, &gap.newer) {
            (Some(o), n) if n.is_none() || from_above => Page::After(o.clone()),
            (_, Some(n)) => Page::Before(n.clone()),
            _ => return Ok(false),
        };
        self.sync_channel_page(server_id, channel_id, page).await?;
        let after: Vec<String> = history_gaps(&self.coverage_of(channel_id), &self.gap_rows(channel_id).into_iter().map(|(r, _)| r).collect::<Vec<_>>()).into_iter().map(|g| g.key).collect();
        Ok(!after.iter().any(|k| k == key))
    }

    /// Server id -> (id, time) bound of a row this device holds.
    pub(crate) fn bound_of_server_id(&self, channel_id: &str, server_id: &str) -> Option<Bound> {
        let at: Option<String> = self.with_store(|s| s.conn().query_row(
            "SELECT order_at FROM messages WHERE conversation_id = ?1 AND server_id = ?2", [channel_id, server_id], |r| r.get(0)).ok());
        Some(Bound { id: server_id.to_owned(), ts: cl_crypto::time::parse_iso_ms(&at?)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_790_000_000_000;
    fn row(n: i64) -> RowRef { RowRef { id: format!("m{n:05}"), ts: T0 + n * 1000 } }
    fn b(n: i64) -> Bound { bound_of(&row(n)) }
    /// Rows a..=z, newest first like the API.
    fn rows(a: i64, z: i64) -> Vec<RowRef> { (a..=z).rev().map(row).collect() }
    fn seg(lo: Option<i64>, hi: Option<i64>) -> Segment { Segment { lo: lo.map(b), hi: hi.map(b) } }

    #[test]
    fn range_for_page_proves_what_it_should() {
        assert_eq!(range_for_page(&PageRequest::Newest { limit: 100 }, &rows(4900, 4999)), Some(seg(Some(4900), None)));
        assert_eq!(range_for_page(&PageRequest::Newest { limit: 100 }, &rows(0, 41)), Some(seg(None, None)));
        assert_eq!(range_for_page(&PageRequest::Newest { limit: 100 }, &[]), Some(seg(None, None)));
        assert_eq!(range_for_page(&PageRequest::Before { limit: 100, cursor: b(4900) }, &rows(4800, 4899)), Some(seg(Some(4800), Some(4900))));
        assert_eq!(range_for_page(&PageRequest::Before { limit: 100, cursor: b(30) }, &rows(0, 29)), Some(seg(None, Some(30))));
        // exactly `limit` rows is NOT proof of the start
        assert_eq!(range_for_page(&PageRequest::Before { limit: 100, cursor: b(100) }, &rows(0, 99)).unwrap().lo, Some(b(0)));
        assert_eq!(range_for_page(&PageRequest::After { limit: 100, cursor: b(10) }, &rows(11, 110)), Some(seg(Some(10), Some(110))));
        assert_eq!(range_for_page(&PageRequest::After { limit: 100, cursor: b(4950) }, &rows(4951, 4999)), Some(seg(Some(4950), None)));
        assert_eq!(around_split(HISTORY_PAGE_SIZE), (49, 50));
        let around = |t: i64| PageRequest::Around { limit: 100, target_id: row(t).id };
        assert_eq!(range_for_page(&around(2000), &rows(1951, 2050)), Some(seg(Some(1951), Some(2050))));
        assert_eq!(range_for_page(&around(3), &rows(0, 53)), Some(seg(None, Some(53))));
        assert_eq!(range_for_page(&around(4989), &rows(4940, 4999)), Some(seg(Some(4940), None)));
        assert_eq!(range_for_page(&around(5), &rows(4900, 4999)), None);
    }

    #[test]
    fn segments_merge_only_when_they_touch() {
        let mut cov = add_covered_range(&vec![], Some(seg(Some(4900), None)));
        cov = add_covered_range(&cov, Some(seg(Some(4800), Some(4900))));
        assert_eq!(cov, vec![seg(Some(4800), None)]);
        let mut cov = add_covered_range(&vec![], Some(seg(Some(4900), None)));
        cov = add_covered_range(&cov, Some(seg(Some(1951), Some(2050))));
        assert_eq!(cov, vec![seg(Some(1951), Some(2050)), seg(Some(4900), None)]);
        cov = add_covered_range(&cov, Some(seg(Some(2050), Some(4900))));
        assert_eq!(cov, vec![seg(Some(1951), None)]);
        let cov = add_covered_range(&vec![seg(Some(100), Some(200))], Some(seg(None, Some(150))));
        assert_eq!(cov, vec![seg(None, Some(200))]);
        assert!(reaches_history_start(&cov));
        assert!(!reaches_history_start(&vec![seg(Some(1), None)]));
        assert!(!reaches_history_start(&vec![]));
        let same = vec![seg(Some(1), None)];
        assert_eq!(add_covered_range(&same, None), same);
    }

    #[test]
    fn a_reconnect_demotes_the_live_top() {
        let c = vec![seg(Some(4900), None)];
        assert_eq!(demote_live_top(&c, &[row(4900), row(4999), row(4950)]), vec![seg(Some(4900), Some(4999))]);
        // more than a page missed: a visible gap
        let mut cov = demote_live_top(&c, &[row(4999)]);
        cov = add_covered_range(&cov, range_for_page(&PageRequest::Newest { limit: 100 }, &rows(5200, 5299)));
        assert_eq!(cov, vec![seg(Some(4900), Some(4999)), seg(Some(5200), None)]);
        // fewer than a page: merges (control)
        let mut cov = demote_live_top(&c, &[row(4999)]);
        cov = add_covered_range(&cov, range_for_page(&PageRequest::Newest { limit: 100 }, &rows(4950, 5049)));
        assert_eq!(cov, vec![seg(Some(4900), None)]);
        let closed = vec![seg(Some(1), Some(2))];
        assert_eq!(demote_live_top(&closed, &[row(2)]), closed);
    }

    fn thread(ns: &[i64]) -> Vec<RowRef> { ns.iter().map(|n| row(*n)).collect() }

    #[test]
    fn gaps_render_where_the_holes_are() {
        assert!(history_gaps(&vec![], &thread(&[1, 2, 3])).is_empty());
        // a newest page that stops short of the start: a gap above its oldest row ("load older")
        let g = history_gaps(&vec![seg(Some(4900), None)], &thread(&[4900, 4901, 4999]));
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].before_row_id.as_str(), g[0].older.is_none(), g[0].newer.clone()), ("m04900", true, Some(b(4900))));
        // reaches the start: no gap
        assert!(history_gaps(&vec![seg(None, None)], &thread(&[0, 1, 2])).is_empty());
        // rows cached from an earlier session below a newer page: the gap sits above the page's oldest row
        let g = history_gaps(&vec![seg(Some(5200), None)], &thread(&[10, 11, 4999, 5200, 5299]));
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].before_row_id, "m05200");
        // two stretches: a missing gap between them AND one below the older
        let g = history_gaps(&vec![seg(Some(1951), Some(2050)), seg(Some(4900), None)], &thread(&[1951, 2000, 2050, 4900, 4999]));
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].older.clone(), g[0].newer.clone()), (None, Some(b(1951))));
        assert_eq!((g[1].older.clone(), g[1].newer.clone(), g[1].before_row_id.as_str()), (Some(b(2050)), Some(b(4900)), "m04900"));
        // an open demoted top with newer rows cached: a gap ABOVE the hi bound
        let g = history_gaps(&vec![seg(None, Some(4999))], &thread(&[4998, 4999, 5300]));
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].before_row_id.as_str(), g[0].older.clone(), g[0].newer.clone()), ("m05300", Some(b(4999)), None));
    }
}
