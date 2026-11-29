//! Sending link previews across the FFI (core `cl_sync::embeds_send`): the composer's chips (a preview being built for
//! each link of the draft, with an × per link) and the finalize step a send / edit runs first. Release gating: a build
//! turns previews on with [`link_previews_set_build_enabled`]; until it does, nothing is fetched and nothing is sent.
use super::*;

/// One link of the draft as the composer shows it above the input.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EmbedChipFfi {
    pub url: String,
    /// `ready` (a preview was built), `failed` (nothing came because of a passing failure: a timeout, a reset, a 5xx, a verify page; show "Preview didn't
    /// load" with Retry) or `none` (the site has nothing worth showing: show no chip).
    pub status: String,
    pub title: Option<String>,
    pub site: Option<String>,
    /// A small WebP of the preview picture (the thumbnail, else a post's first picture, else the author's).
    pub picture: Option<Vec<u8>>,
    /// A page snapshot of this link is still waiting / running (show "capturing…"; ask [`ClEngine::link_preview_chip_final`] for the result).
    pub snapshotting: bool,
    /// A `ready` preview that a passing failure spoiled (the card without its picture): show "<site> · didn't fully load" with Retry
    /// ([`ClEngine::link_preview_retry`]). It is built again by itself after 15 s; the app never sends it as "the" preview of the link.
    pub transient: bool,
}

/// The result of finalizing a message's previews.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LinkFinalizeFfi {
    /// How many previews the message will carry.
    pub count: u32,
    /// The links whose better preview is still coming: after the send, attach it with `link_previews_attach_late`.
    pub late_urls: Vec<String>,
}

/// One page snapshot to take: render `url` in a hidden web view routed through 127.0.0.1:`proxy_port` (and nothing else), under the guards in
/// `docs/handoff/embeds-send.md`, then answer with `link_snapshot_submit` (or `link_snapshot_abort`).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SnapshotTicketFfi {
    pub token: String,
    pub url: String,
    pub proxy_port: u16,
    /// Run in the page (an isolated world where the platform has one) after it loaded; its JSON result goes back to `link_snapshot_submit`.
    pub facts_script: String,
}

/// One frame grab to do: open the platform decoder (MediaMetadataRetriever / AVAssetImageGenerator) over a random-access data source of `size`
/// bytes whose reads are answered ONLY by `link_grab_read(token, offset, len)` (never give a decoder a URL), take a frame at each of
/// `link_grab_sample_times(duration)` and offer it with `link_grab_offer`, then `link_grab_finish` (or `link_grab_abort`).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct GrabTicketFfi {
    pub token: String,
    pub url: String,
    pub size: u64,
    pub mime: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct GrabLimitsFfi { pub max_frame_edge: u32, pub max_read: u32, pub timeout_ms: u32, pub byte_budget: u64 }

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SnapshotLimitsFfi { pub viewport_width: u32, pub viewport_height: u32, pub hard_cap_ms: u32, pub settle_ms: u32, pub watchdog_ms: u32, pub max_redirects: u32, pub user_agent: String }

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Build gate (release gating): call once at start. Off by default; the app passes its build flag.
    pub fn link_previews_set_build_enabled(&self, on: bool) { cl_sync::embeds_send::set_build_enabled(on) }

    /// Is this build allowed to build previews at all (the Settings row is hidden when not).
    pub fn link_previews_available(&self) -> bool { cl_sync::embeds_send::build_enabled() }

    /// The "Generate link previews" setting AND the build gate (Settings → Privacy; default on).
    pub fn link_previews_enabled(&self) -> bool { self.engine.link_previews_enabled() }

    /// Turn "Generate link previews" on or off (Settings → Privacy).
    pub fn set_link_previews(&self, on: bool) -> Result<(), ClError> {
        let _g = self.rt.enter();
        self.engine.set_setting("privacy.generate_link_previews", Some(if on { "true" } else { "false" }))?;
        // Off stops every fetch at once (desktop: nothing is fetched while it is off): pending snapshots and frame grabs are dropped
        // (their tokens stop answering) and no draft wants anything any more.
        if !on { cl_sync::embeds_send::reset(); }
        Ok(())
    }

    /// The links of a draft that get a preview, in order (the readers' own rules; at most five).
    pub fn previewable_links(&self, text: String) -> Vec<String> { cl_sync::embeds_send::previewable_urls(&text) }

    /// Build (or fetch from this session's cache) the preview of one link. Takes as long as the site takes (at most a
    /// few seconds); the composer shows "Building preview…" meanwhile.
    pub async fn link_preview_chip(&self, url: String) -> EmbedChipFfi { self.chip(url, false).await }

    /// The chip's Retry: build this link's preview again NOW (what a passing failure left; a good preview is never thrown away by it).
    pub async fn link_preview_retry(&self, url: String) -> EmbedChipFfi { self.chip(url, true).await }

    /// The chip of a link once its snapshot has landed (or failed): waits at most 12 s. Call after `link_preview_chip` returned `snapshotting`.
    pub async fn link_preview_chip_final(&self, url: String) -> EmbedChipFfi {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.embed_chip_final(&url, std::time::Duration::from_secs(12)).await.map(|p| (url, p)) }).await.ok().flatten();
        match p {
            Some((url, p)) => chip_ready(url, &p, false),
            None => chip_nothing("none"),
        }
    }

    /// The composer's draft (`holder` = e.g. the conversation id) now has these links (minus the ones dismissed with the ×). A link that left
    /// every draft loses its snapshot (a running one is cancelled).
    pub fn link_previews_set_draft(&self, holder: String, urls: Vec<String>) { cl_sync::embeds_send::set_draft(&holder, &urls) }

    /// The next page waiting for a snapshot that someone still wants, or None (nothing waiting, one already running, previews off). One at a time.
    pub async fn link_snapshot_next(&self) -> Option<SnapshotTicketFfi> {
        let e = self.engine.clone();
        if !e.link_previews_enabled() { return None; }
        self.rt.spawn(async { cl_sync::embeds_send::snapshot_next().await }).await.ok().flatten()
            .map(|t| SnapshotTicketFfi { token: t.token, url: t.url, proxy_port: t.proxy_port, facts_script: t.facts_script })
    }

    /// Has the snapshot been cancelled (its link left every draft)? Poll while rendering and stop early.
    pub fn link_snapshot_cancelled(&self, token: String) -> bool { cl_sync::embeds_send::snapshot_cancelled(&token) }

    /// What to do with one request of the snapshot page: `allow`, `scheme` (not https / wss / data / blob / about), `private` (a private /
    /// loopback / local host or a port other than 443) or `cap` (too many requests). `so_far` = requests allowed so far.
    pub fn link_snapshot_request_decision(&self, url: String, so_far: u32) -> String {
        use cl_unfurl::snapshot::{request_decision, Decision};
        match request_decision(&url, so_far as usize) { Decision::Allow => "allow", Decision::Scheme => "scheme", Decision::Private => "private", Decision::Cap => "cap" }.into()
    }

    /// The registrable-ish site of a URL (a navigation to another site is refused).
    pub fn link_snapshot_site_of(&self, url: String) -> String { cl_unfurl::snapshot::site_of(&url) }

    /// Is this a sign-in URL (a login host or path)? A page that goes there is a login page: never shown.
    pub fn link_snapshot_is_login_url(&self, url: String) -> bool { cl_unfurl::snapshot::is_login_url(&url) }

    pub fn link_snapshot_limits(&self) -> SnapshotLimitsFfi {
        use cl_unfurl::snapshot as s;
        SnapshotLimitsFfi { viewport_width: s::VIEWPORT.0, viewport_height: s::VIEWPORT.1, hard_cap_ms: s::HARD_CAP.as_millis() as u32, settle_ms: s::SETTLE.as_millis() as u32, watchdog_ms: s::WATCHDOG.as_millis() as u32, max_redirects: s::MAX_REDIRECTS as u32, user_agent: cl_unfurl::fetch::UA.to_owned() }
    }

    /// End a snapshot without a picture (a failure, a timeout, a cancel).
    pub async fn link_snapshot_abort(&self, token: String, reason: String) { self.rt.spawn(async move { cl_sync::embeds_send::snapshot_abort(&token, &reason).await }).await.ok(); }

    /// The captured viewport (32-bit pixels, RGBA or BGRA, `width` x `height`), the facts script's JSON answer, the main document's HTTP status
    /// and whether the page tried to go to a sign-in host. Judged and re-encoded here. Returns `ok` (the snapshot is now the card's picture) or why
    /// not: `login`, `bot-wall`, `error`, `blank`, `failed`, `encode`, `cancelled` (the card goes without a picture, never the screenshot).
    pub async fn link_snapshot_submit(&self, token: String, facts_json: Option<String>, http_status: u32, login_seen: bool, width: u32, height: u32, bgra: bool, pixels: Vec<u8>) -> String {
        let facts = facts_json.and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok()).and_then(|v| cl_unfurl::snapshot::clean_facts(&v));
        self.rt.spawn(async move { match cl_sync::embeds_send::snapshot_submit(&token, facts, http_status, login_seen, width, height, bgra, pixels).await { Ok(()) => "ok".to_owned(), Err(w) => w.to_owned() } }).await.unwrap_or_else(|_| "failed".into())
    }

    /// The next video waiting for a frame grab that someone still wants, or None (nothing waiting, one already running, previews off). One at a time.
    pub async fn link_grab_next(&self) -> Option<GrabTicketFfi> {
        let e = self.engine.clone();
        if !e.link_previews_enabled() { return None; }
        self.rt.spawn(async { cl_sync::embeds_send::grab_next().await }).await.ok().flatten()
            .map(|t| GrabTicketFfi { token: t.token, url: t.url, size: t.size, mime: t.mime })
    }

    /// Has the grab been cancelled (its link left every draft) or run out of time? Poll between frames and stop early.
    pub fn link_grab_cancelled(&self, token: String) -> bool { cl_sync::embeds_send::grab_cancelled(&token) }

    /// The moments (seconds) to sample, from the video's own duration (0 = unknown). The third is for `link_grab_offer` saying "more".
    pub fn link_grab_sample_times(&self, duration_s: f64) -> Vec<f64> { cl_unfurl::frame::sample_times(Some(duration_s).filter(|d| *d > 0.0)) }

    pub fn link_grab_limits(&self) -> GrabLimitsFfi {
        use cl_unfurl::frame as f;
        GrabLimitsFfi { max_frame_edge: f::MAX_FRAME_EDGE, max_read: f::GRAB_READ_MAX as u32, timeout_ms: (f::GRAB_TIMEOUT_SECS * 1000) as u32, byte_budget: f::GRAB_BYTE_BUDGET }
    }

    /// Bytes `[offset, offset + len)` of the grab's video for the decoder's data source, through the guarded client and the grab's byte budget.
    /// Empty = the end of the file; an error (budget, time, cancelled, upstream) = the decoder must see an I/O error.
    pub async fn link_grab_read(&self, token: String, offset: u64, len: u32) -> Result<Vec<u8>, ClError> {
        self.rt.spawn(async move { cl_sync::embeds_send::grab_read(&token, offset, len as usize).await }).await
            .map_err(|_| ClError::Failed { message: "failed".into() })?
            .map_err(|w| ClError::Failed { message: w.into() })
    }

    /// One decoded frame (RGBA, at most `max_frame_edge` per side) at `at_s` seconds. Returns whether another moment should be sampled.
    pub fn link_grab_offer(&self, token: String, at_s: f64, width: u32, height: u32, rgba: Vec<u8>) -> bool { cl_sync::embeds_send::grab_offer(&token, at_s, rgba, width, height) }

    /// Done sampling: the video's own size and length (0 = unknown). Returns `ok` (the best frame is now the preview's picture and `media` has the
    /// real size) or why not: `flat`, `none`, `size`, `encode`, `cancelled`, `failed` (the designed picture stays; never a bad frame).
    pub async fn link_grab_finish(&self, token: String, video_width: u32, video_height: u32, duration_s: f64) -> String {
        self.rt.spawn(async move { match cl_sync::embeds_send::grab_finish(&token, video_width, video_height, duration_s).await { Ok(()) => "ok".to_owned(), Err(w) => w.to_owned() } }).await.unwrap_or_else(|_| "failed".into())
    }

    /// End a grab without a picture (a failure, a timeout, a cancel).
    pub fn link_grab_abort(&self, token: String, reason: String) { cl_sync::embeds_send::grab_abort(&token, &reason) }

    /// After the send: attach the better previews that were not ready (an embeds-only edit that readers do not mark "(edited)"): waits at most
    /// 10 s from now. Returns `attached`, `nothing-better`, `changed`, `undelivered`, `moved-on` or `failed`. Never throws.
    pub async fn link_previews_attach_late(&self, conversation_id: String, message_id: String, text: String, late_urls: Vec<String>) -> String {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.embeds_attach_late(&conversation_id, &message_id, &text, &late_urls).await.to_owned() }).await.unwrap_or_else(|_| "failed".into())
    }

    /// Before a send or an edit of `text`: wait (at most 1.5 s) for the previews still building, attach the pictures and
    /// stage the list for the send / edit that follows. `dismissed` = links whose chip was removed with the ×;
    /// `edit_message_id` for an edit. Returns how many previews the message carries. Never fails.
    pub async fn link_previews_finalize(&self, conversation_id: String, text: String, dismissed: Vec<String>, edit_message_id: Option<String>) -> LinkFinalizeFfi {
        let e = self.engine.clone();
        self.rt.spawn(async move { let (n, late) = e.embeds_finalize(&conversation_id, &text, &dismissed, edit_message_id.as_deref()).await; LinkFinalizeFfi { count: n as u32, late_urls: late } }).await.unwrap_or(LinkFinalizeFfi { count: 0, late_urls: vec![] })
    }
}

fn chip_nothing(status: &str) -> EmbedChipFfi { EmbedChipFfi { url: String::new(), status: status.into(), title: None, site: None, picture: None, snapshotting: false, transient: false } }

fn chip_ready(url: String, p: &cl_sync::embeds_send::Prepared, snapshotting: bool) -> EmbedChipFfi {
    let title = p.embed.get("title").and_then(|v| v.as_str()).map(str::to_owned).or_else(|| {
        // A post has no title of its own: its author and words stand in.
        let a = p.embed.get("author").and_then(|v| v.as_str())?;
        Some(match p.embed.get("description").and_then(|v| v.as_str()) { Some(d) => format!("{a}: {d}"), None => a.to_owned() })
    });
    EmbedChipFfi { url, status: "ready".into(), title, site: p.embed.get("site").and_then(|v| v.as_str()).map(str::to_owned), picture: p.chip_picture().map(|e| e.bytes.clone()), snapshotting, transient: p.transient }
}

impl ClEngine {
    /// One link's chip. `retry` builds what a passing failure left again at once. A failed chip carries the link's URL so the platform can key it.
    async fn chip(&self, url: String, retry: bool) -> EmbedChipFfi {
        use cl_sync::embeds_send::Outcome;
        let e = self.engine.clone();
        let u = url.clone();
        let out = self.rt.spawn(async move { e.embed_chip_outcome(&u, retry).await }).await.ok();
        match out {
            Some(Outcome::Ready(p)) => { let snapshotting = self.engine.embed_snapshotting(&url); chip_ready(url, &p, snapshotting) }
            Some(Outcome::Failed) => EmbedChipFfi { url, ..chip_nothing("failed") },
            _ => chip_nothing("none"),
        }
    }
}
