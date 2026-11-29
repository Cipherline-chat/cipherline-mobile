//! A scripted transport for tests: every URL is answered by a closure, redirects and the per-hop host policy behave as in
//! `PinnedNet`, and every request is recorded (host, path, query) so a test can assert exactly who was contacted.
use std::sync::Mutex;

use crate::fetch::{shape, Body, FetchError, Net, OpenOpts, Opened};

pub struct Resp { pub status: u16, pub ctype: String, pub body: Vec<u8>, pub location: Option<String>, pub declared_len: Option<u64>, pub honours_range: bool, pub total: Option<u64>,
    /// The request itself fails with this (a timeout, a reset) instead of answering.
    pub fail: Option<FetchError>,
    /// After its body the response never ends (a slow line: the reader gets what arrived, then waits).
    pub stall: bool }

impl Resp {
    pub fn ok(ctype: &str, body: impl Into<Vec<u8>>) -> Self { Self { status: 200, ctype: ctype.into(), body: body.into(), location: None, declared_len: None, honours_range: false, total: None, fail: None, stall: false } }
    pub fn html(body: &str) -> Self { Self::ok("text/html; charset=utf-8", body) }
    pub fn json(body: &str) -> Self { Self::ok("application/json", body) }
    pub fn status(code: u16) -> Self { Self { status: code, ctype: "text/html".into(), body: b"nope".to_vec(), location: None, declared_len: None, honours_range: false, total: None, fail: None, stall: false } }
    pub fn fail(e: FetchError) -> Self { Self { fail: Some(e), ..Self::status(0) } }
    pub fn redirect(to: &str) -> Self { Self { status: 302, ctype: "text/html".into(), body: vec![], location: Some(to.into()), declared_len: None, honours_range: false, total: None, fail: None, stall: false } }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit { pub host: String, pub path: String, pub ua: String }

pub struct FixtureNet { handler: Box<dyn Fn(&str, &str, &str, &str) -> Resp + Send + Sync>, pub hits: Mutex<Vec<Hit>> }

impl FixtureNet {
    /// `handler(host, path, query)`.
    pub fn new(handler: impl Fn(&str, &str, &str) -> Resp + Send + Sync + 'static) -> Self { Self { handler: Box::new(move |h, p, q, _| handler(h, p, q)), hits: Mutex::new(vec![]) } }
    /// `handler(host, path, query, user_agent)`.
    pub fn with_ua(handler: impl Fn(&str, &str, &str, &str) -> Resp + Send + Sync + 'static) -> Self { Self { handler: Box::new(handler), hits: Mutex::new(vec![]) } }
    pub fn hosts(&self) -> Vec<String> {
        let mut h: Vec<String> = self.hits.lock().unwrap().iter().map(|h| h.host.clone()).collect();
        h.sort();
        h.dedup();
        h
    }
    pub fn clear(&self) { self.hits.lock().unwrap().clear(); }
}

pub struct FixtureBody { chunks: std::vec::IntoIter<Vec<u8>>, stall: bool }
impl Body for FixtureBody {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        match self.chunks.next() {
            Some(c) => Ok(Some(c)),
            None if self.stall => std::future::pending().await,
            None => Ok(None),
        }
    }
}

impl Net for FixtureNet {
    type Body = FixtureBody;
    async fn open(&self, raw: &str, o: &OpenOpts<'_>) -> Result<Opened<FixtureBody>, FetchError> {
        let mut url = shape(raw, false)?;
        for hop in 0.. {
            let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
            if let Some(ok) = o.host_allowed { if !ok(&host) { return Err(FetchError::HostNotAllowed); } }
            self.hits.lock().unwrap().push(Hit { host: host.clone(), path: format!("{}{}", url.path(), url.query().map(|q| format!("?{q}")).unwrap_or_default()), ua: o.user_agent.to_owned() });
            let r = (self.handler)(&host, url.path(), url.query().unwrap_or(""), o.user_agent);
            if let Some(e) = r.fail.clone() { return Err(e); }
            if let Some(loc) = r.location.as_ref().filter(|_| (300..400).contains(&r.status)) {
                if hop >= o.max_redirects { return Err(FetchError::TooManyRedirects); }
                url = shape(url.join(loc).map_err(|_| FetchError::BadRedirect)?.as_str(), false).map_err(|_| FetchError::BadRedirect)?;
                // (as PinnedNet: the hop is named, not requested)
                if o.stop_before.is_some_and(|f| f(url.as_str())) {
                    return Ok(Opened { status: r.status, range_total: None, content_type: String::new(), content_length: None, final_url: url.to_string(), body: FixtureBody { chunks: Vec::new().into_iter(), stall: false } });
                }
                continue;
            }
            // A server that honours Range answers 206 with the slice and the whole length; most fixtures ignore it (like Tenor).
            let (status, body, total) = match (o.range_to, r.honours_range && r.status == 200) {
                (Some(n), true) => { let end = (n as usize + 1).min(r.body.len()); (206, r.body[..end].to_vec(), Some(r.total.unwrap_or(r.body.len() as u64))) }
                _ => (r.status, r.body, None),
            };
            let len = if total.is_some() { Some(body.len() as u64) } else { r.declared_len.or(Some(body.len() as u64)) };
            let chunks: Vec<Vec<u8>> = body.chunks(16 * 1024).map(<[u8]>::to_vec).collect();
            return Ok(Opened {
                status, range_total: total, content_type: r.ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase(), content_length: len,
                final_url: url.to_string(), body: FixtureBody { chunks: chunks.into_iter(), stall: r.stall },
            });
        }
        unreachable!()
    }
}
