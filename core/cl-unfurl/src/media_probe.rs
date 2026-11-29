//! Reading a media link on the SENDER (desktop `electron/unfurl/media-probe.ts`, 2026-11-24 embeds-media-everywhere).
//!
//!   [`probe_media`]       a RANGED GET of the first [`PROBE_BYTES`] and [`crate::media_sniff`] on them: what the file really is (by its
//!                         bytes, whatever its extension or Content-Type says), its size, animation, duration, tracks, and its total length.
//!                         A server that ignores Range (Tenor sends a whole 9.5 MB GIF) is cut off at PROBE_BYTES.
//!   [`fetch_media_copy`]  the WHOLE file, for the copy a sender attaches when the link expires (a Discord CDN attachment): refused up
//!                         front when its declared length is over the cap, cut off the moment it passes it, and its bytes must sniff as the
//!                         media type the probe found.
//!
//! Same fetch rules as every unfurl request ([`crate::fetch`]): https only, every redirect hop re-checked, every DNS answer checked and
//! pinned, no cookies / auth / referrer, the generic UA.
use std::time::{Duration, Instant};

use crate::fetch::{Body, Net, OpenOpts, MAX_REDIRECTS, UA};
use crate::media_sniff::{sniff_media, MediaFacts};

/// The first bytes read to tell what a file is (an mp4's index, when it is at the front, is usually within this).
pub const PROBE_BYTES: usize = 256 * 1024;
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(4000);
/// A copy download may take this long in all (a 25 MB file at ~7 Mbit/s).
pub const COPY_TIMEOUT: Duration = Duration::from_millis(30_000);

#[derive(Debug, Clone)]
pub struct Probe {
    pub status: u16,
    pub final_url: String,
    /// The Content-Type the server declared (lower-case, no parameters).
    pub content_type: String,
    /// The file's whole length, when the server said.
    pub total: Option<u64>,
    /// What the bytes are; None when they are not media (an HTML page, a JSON error).
    pub facts: Option<MediaFacts>,
    /// The bytes read (at most PROBE_BYTES). `whole`: that is the entire file.
    pub head: Vec<u8>,
    pub whole: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeFail {
    /// The server answered with something other than 200 / 206 (an expired Discord link: 404).
    Http,
    /// Refused by the guard, unreachable, timed out.
    Network,
}

/// The first bytes of a link and what they are. Never panics.
pub async fn probe_media<N: Net>(net: &N, url: &str, max: usize, timeout: Duration) -> Result<Probe, ProbeFail> {
    let started = Instant::now();
    let opts = OpenOpts {
        accept: "image/avif,image/webp,image/*,video/*;q=0.9,*/*;q=0.5", max_redirects: MAX_REDIRECTS, headers_timeout: timeout,
        host_allowed: None, user_agent: UA, range_to: Some(max as u64 - 1), stop_before: None,
    };
    let opened = net.open(url, &opts);
    let mut o = match tokio::time::timeout(timeout, opened).await { Ok(Ok(o)) => o, _ => return Err(ProbeFail::Network) };
    if o.status != 200 && o.status != 206 { return Err(ProbeFail::Http); }
    let total = if o.status == 206 { o.range_total } else { o.content_length };
    let mut buf: Vec<u8> = Vec::new();
    let mut ended = false;
    let left = timeout.saturating_sub(started.elapsed());
    let deadline = tokio::time::Instant::now() + left;
    loop {
        // Cut off at the deadline or the cap: what is here is what we judge (desktop `readCapped(..., 'cut')`).
        let next = match tokio::time::timeout_at(deadline, o.body.next()).await { Ok(Ok(n)) => n, Ok(Err(_)) => if buf.is_empty() { return Err(ProbeFail::Network) } else { break }, Err(_) => break };
        let Some(chunk) = next else { ended = true; break };
        buf.extend_from_slice(&chunk);
        if buf.len() >= max { buf.truncate(max); break; }
    }
    let whole = total.is_some_and(|t| buf.len() as u64 >= t) || (ended && o.status == 200);
    let facts = sniff_media(&buf);
    Ok(Probe { status: o.status, final_url: o.final_url, content_type: o.content_type, total, facts, head: buf, whole })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFail { TooLarge, Http, NotMedia, Mismatch, Failed }

/// The whole file, at most `max_bytes`, whose bytes must sniff as `expect_mime` (a link that changed into something else is refused).
pub async fn fetch_media_copy<N: Net>(net: &N, url: &str, max_bytes: usize, expect_mime: &str, timeout: Duration) -> Result<(Vec<u8>, MediaFacts), CopyFail> {
    if max_bytes == 0 { return Err(CopyFail::TooLarge); }
    let started = Instant::now();
    let opts = OpenOpts {
        accept: "image/*,video/*;q=0.9,*/*;q=0.5", max_redirects: MAX_REDIRECTS, headers_timeout: timeout.min(PROBE_TIMEOUT * 2),
        host_allowed: None, user_agent: UA, range_to: None, stop_before: None,
    };
    let opened = net.open(url, &opts);
    let mut o = match tokio::time::timeout(timeout, opened).await { Ok(Ok(o)) => o, _ => return Err(CopyFail::Failed) };
    if o.status != 200 { return Err(CopyFail::Http); }
    if o.content_length.is_some_and(|n| n > max_bytes as u64) { return Err(CopyFail::TooLarge); }
    let deadline = tokio::time::Instant::now() + timeout.saturating_sub(started.elapsed());
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let next = match tokio::time::timeout_at(deadline, o.body.next()).await { Ok(Ok(n)) => n, _ => return Err(CopyFail::Failed) };
        let Some(chunk) = next else { break };
        if buf.len() + chunk.len() > max_bytes { return Err(CopyFail::TooLarge); }
        buf.extend_from_slice(&chunk);
    }
    let facts = sniff_media(&buf).ok_or(CopyFail::NotMedia)?;
    if facts.mime != expect_mime { return Err(CopyFail::Mismatch); }
    Ok((buf, facts))
}
