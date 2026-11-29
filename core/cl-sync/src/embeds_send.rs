//! Sending link previews (desktop `ChatPane` `outgoingLinkEmbeds`, `hooks/useComposerEmbeds.ts`,
//! `utils/linkEmbeds/{prepare,uploadThumb}.ts`; plan `docs/plans/embeds.md` §5).
//!
//! The SENDER's phone visits the link and puts a small preview INSIDE the end-to-end encrypted message; receivers
//! never contact the site and the server never sees a link. The fetching, parsing and picture re-encoding live in
//! `cl-unfurl`; this module is the part that needs the engine:
//!
//!   * the build-time gate and the "Generate link previews" setting (`privacy.generate_link_previews`, default on);
//!   * [`previewable_urls`]: which links of a draft get a preview (the reader's own rules: no `<url>`, none in a spoiler
//!     or code, https only, never a Cipherline invite / theme link or a direct image file, at most five);
//!   * a per-session cache of built previews (32, shared by every composer), at most 3 builds at once, and one build
//!     per URL however many callers ask;
//!   * [`Engine::embeds_finalize`] at send: wait at most [`SEND_DEADLINE`] for previews still building (a slow site is
//!     sent without its preview), put each picture inline (<= 12 KB) or upload it as an ordinary encrypted attachment
//!     (MIME `application/octet-stream`, no file name, the key only inside the message), run the list through the
//!     readers' own validator, and STAGE it for the send / edit that follows;
//!   * `send_reply_carded` / `edit_message_carded` take the staged list (a send the user cancels leaves it to expire).
//!
//! Nothing here logs a URL, a title or a host (the app's log policy); failures are silent: a preview that cannot be
//! built is simply not sent.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cl_crypto::blob;
use cl_crypto::encoding::b64;
use cl_unfurl::snapshot as snap;
use cl_unfurl::thumb::{self, Encoded};
use cl_unfurl::{unfurl_link, PinnedNet, Refusal, Unfurled};
use serde_json::{json, Value};
use tokio::sync::{watch, Semaphore};

use crate::engine::Engine;
use crate::link_embeds::{sanitize_link_embed, sanitize_link_embeds, MAX_PER_MESSAGE};

/// How long a send waits for previews still building (desktop `SEND_DEADLINE_MS`).
pub const SEND_DEADLINE: Duration = Duration::from_millis(1500);
/// Builds at once (a pasted list of links must not open dozens of connections).
const CONCURRENCY: usize = 3;
/// Built previews kept for the session.
const CACHE_MAX: usize = 32;
/// A DEFINITIVE "this link has no preview" (a 403 wall, a 404, an unknown host, a page with no metadata) is remembered this long (desktop `NONE_TTL_MS`).
/// It was 120 s for EVERY failure, which also remembered a passing one (a timeout, a TikTok verify page) as the answer.
const NONE_TTL: Duration = Duration::from_secs(600);
/// What a TRANSIENT failure left (nothing, or a card without its picture: a timeout, a reset, a 5xx / 429, a challenge page) is not an answer. It is
/// built again on its next use once this has passed (the throttle that keeps typing around a failed link from hammering the site; a send and the
/// chip's Retry rebuild at once; desktop `RETRY_AFTER_MS`).
pub const RETRY_AFTER: Duration = Duration::from_secs(15);
/// A staged list that no send consumed is dropped after this long.
const STAGE_TTL: Duration = Duration::from_secs(90);
/// The pause before Twitch's one retry.
const TWITCH_RETRY: Duration = Duration::from_millis(700);

static BUILD_ENABLED: AtomicBool = AtomicBool::new(false);

/// The BUILD gate: off by default in the core; the app sets it once at start from its build flag, which is ON in every phone
/// build (dev, staging, prod) since the owner approved link previews on the phones on 2026-11-27 (only `CL_LINK_PREVIEWS=0`
/// builds them out). While it is off nothing is
/// fetched and nothing is sent, whatever the setting says (a setting restored from a desktop backup cannot override it).
pub fn set_build_enabled(on: bool) { BUILD_ENABLED.store(on, Ordering::SeqCst); }
pub fn build_enabled() -> bool { BUILD_ENABLED.load(Ordering::SeqCst) }

/// The video file a frame of which may be grabbed for a preview's picture (already validated by [`Engine::grab_target`]).
#[derive(Clone, Debug)]
pub struct FrameTarget { pub url: String, pub hosts: crate::link_embed_media::MediaHosts }

/// A preview built on this device, not yet attached to a message.
#[derive(Default)]
pub struct Prepared {
    pub url: String,
    /// The cleaned embed (validator output) WITHOUT its pictures.
    pub embed: Value,
    pub thumb: Option<Encoded>,
    pub icon: Option<Encoded>,
    pub images: Vec<Encoded>,
    /// A real page with no picture of its own: a snapshot of it may still come (the platform renders it; see [`snapshot_next`]).
    pub snapshot_pending: bool,
    /// "Always a thumbnail": the video file the platform may grab a frame of (via [`grab_next`]) when `thumb` is only the designed picture.
    pub frame: Option<FrameTarget>,
    /// A page snapshot may still be asked as the last resort (the unfurler flagged the link).
    pub snapshot_ok: bool,
    /// The unfurler offered a COPY of the media (an expiring link, desktop `copyOffer`): [`copy`] downloads it. Never sent.
    pub copy_offer: Option<cl_unfurl::unfurl::CopyOffer>,
    /// The downloaded copy of the media, uploaded encrypted at send as `media.file` (desktop `copy`). Never sent as such.
    pub copy: Option<Arc<copy::MediaCopy>>,
    /// A request failed TRANSIENTLY even on its retry and the card has no picture: the best that could be made right now, not the answer. Never sent;
    /// built again after [`RETRY_AFTER`] (or by Retry), and the chip says "didn't fully load". A real picture arriving later (a frame, a snapshot) clears it.
    pub transient: bool,
}

/// Desktop embeds-media-everywhere (2026-11-24): the sender's copy of an expiring link's media.
#[path = "embeds_copy.rs"]
pub mod copy;

impl Prepared {
    /// The picture the composer chip shows: the thumbnail, else a post's first picture, else the author's.
    pub fn chip_picture(&self) -> Option<&Encoded> { self.thumb.as_ref().or(self.images.first()).or(self.icon.as_ref()) }
    fn is_minimal(&self) -> bool { self.embed.get("kind").and_then(Value::as_str) == Some("card") && self.embed.get("title").is_none() && self.embed.get("description").is_none() }
    /// The picture is the sender-drawn designed one (readers may draw their own; a real one that arrives later replaces it).
    pub fn designed(&self) -> bool { self.thumb.as_ref().is_some_and(|t| t.designed) }
    pub(crate) fn has_picture(&self) -> bool { self.thumb.as_ref().is_some_and(|t| !t.designed) || !self.images.is_empty() || (self.embed.get("kind").and_then(Value::as_str) != Some("card") && self.icon.is_some()) }
}

type Result1 = Option<Arc<Prepared>>;

/// Where a ready card's snapshot stands.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Snap { None, Pending, Grabbing(String), Running(String), Done, /** the copy of the media is downloading ([`copy`]) */ Copying }

struct Ready { p: Arc<Prepared>, snap: Snap, done: watch::Sender<bool>, at: Instant }

/// `Nothing`: no preview; `transient` = because of a passing failure (worth asking again after [`RETRY_AFTER`]), else the link has none ([`NONE_TTL`]).
enum Slot { Loading(watch::Receiver<Option<Result1>>), Ready(Ready), Nothing { at: Instant, transient: bool } }

#[derive(Default)]
struct Cache { slots: HashMap<String, Slot>, order: VecDeque<String> }

fn cache() -> &'static Mutex<Cache> { static C: OnceLock<Mutex<Cache>> = OnceLock::new(); C.get_or_init(Default::default) }
fn gate() -> &'static Semaphore { static S: OnceLock<Semaphore> = OnceLock::new(); S.get_or_init(|| Semaphore::new(CONCURRENCY)) }
fn net() -> Option<Arc<PinnedNet>> {
    static N: OnceLock<Option<Arc<PinnedNet>>> = OnceLock::new();
    N.get_or_init(|| PinnedNet::new().ok().map(Arc::new)).clone()
}

/// Forget every built preview and staged list (sign-out / account switch).
pub fn reset() {
    let mut c = cache().lock().unwrap();
    // Builds in flight finish into a cache that no longer lists them; their waiters still get their answer.
    c.slots.clear();
    c.order.clear();
    drop(c);
    staged().lock().unwrap().clear();
    drafts().lock().unwrap().clear();
    late_holds().lock().unwrap().clear();
    sessions().lock().unwrap().clear();
    grabs().lock().unwrap().clear();
}

fn remember(c: &mut Cache, url: &str, slot: Slot) {
    c.order.retain(|u| u != url);
    c.order.push_back(url.to_owned());
    c.slots.insert(url.to_owned(), slot);
    while c.order.len() > CACHE_MAX {
        // Never evict a build in flight.
        let Some(pos) = c.order.iter().position(|u| !matches!(c.slots.get(u), Some(Slot::Loading(_)) | Some(Slot::Ready(Ready { snap: Snap::Running(_) | Snap::Grabbing(_) | Snap::Copying, .. })))) else { break };
        if let Some(old) = c.order.remove(pos) { c.slots.remove(&old); }
    }
}

// ── which links get a preview ──────────────────────────────────────────────────────────────────────────────────────

/// Desktop `previewableUrls`: the links of `text` that may get a sender-built preview, in order. Never a Cipherline
/// theme or invite link (drawn locally; visiting one would tell our own server about it), nor a direct image / video file
/// (the reader's local embed plays it from the URL).
pub fn previewable_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for u in crate::format::plain::embed_urls_of(text) {
        let lower = u.to_ascii_lowercase();
        // http links are never fetched; they get the minimal card (`minimal_prepared`).
        if !lower.starts_with("https://") && !lower.starts_with("http://") { continue; }
        if lower.starts_with("https://cipherline.chat/theme") || crate::embeds::invite_code(&u).is_some() { continue; }
        // A direct VIDEO file gets one (a frame of it is its picture). So does a direct IMAGE / GIF now (desktop embeds-media-everywhere,
        // 2026-11-24): its real size and type from its bytes, and a copy of an expiring link. Never KLIPY's media files (KLIPY's rules: readers
        // load them).
        if crate::klipy::is_media_url(&u) || cl_unfurl::page_media::is_klipy_media_host(&u) { continue; }
        if !out.contains(&u) { out.push(u); }
        if out.len() >= MAX_PER_MESSAGE { break; }
    }
    out
}

fn host_label(u: &str) -> String { url::Url::parse(u).ok().and_then(|p| p.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned())).unwrap_or_default() }

// ── building one preview ───────────────────────────────────────────────────────────────────────────────────────────

/// The minimal card for a link that got no real preview in time (a slow or unreachable site, an http link, which is never fetched): its site (the
/// host) only, so readers draw the card layout instead of a bare link. None for links the reader draws better from the link alone (YouTube, clips,
/// direct media, Twitch / TikTok players) and anything that is not a web link (desktop `minimalPrepared`).
pub fn minimal_prepared(url: &str) -> Option<Prepared> {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") { return None; }
    if crate::embeds::invite_code(url).is_some() || lower.starts_with("https://cipherline.chat/theme") { return None; }
    let path = url::Url::parse(url).map(|p| p.path().to_ascii_lowercase()).unwrap_or_default();
    let direct = [".mp4", ".m4v", ".webm", ".mov"].iter().any(|e| path.ends_with(e)) || crate::embeds::is_image_url(url);
    if cl_unfurl::links::youtube_ref_of(url).is_some() || cl_unfurl::links::clip_link_of(url).is_some() || direct
        || cl_unfurl::links::twitch_ref_of(url).is_some() || cl_unfurl::links::tiktok_ref_of(url).is_some() { return None; }
    let site = host_label(url);
    if site.is_empty() { return None; }
    let embed = sanitize_link_embed(&json!({ "url": url, "kind": "card", "site": site }))?;
    (embed.get("url").and_then(Value::as_str) == Some(url)).then(|| Prepared { url: url.to_owned(), embed, ..Default::default() })
}

/// The designed card picture (desktop `designedFor`) for an embed: its site, colour and (on a card) the site's icon. None only if it cannot be drawn.
fn designed_for(embed: &Value, url: &str, icon: Option<&Encoded>) -> Option<Encoded> {
    let kind = embed.get("kind").and_then(Value::as_str).unwrap_or("");
    let label = embed.get("site").and_then(Value::as_str).map(str::to_owned).filter(|s| !s.is_empty()).unwrap_or_else(|| { let h = host_label(url); if h.is_empty() { url.to_owned() } else { h } });
    let icon_bytes = if kind == "card" { icon.map(|i| i.bytes.as_slice()) } else { None };
    thumb_designed(&label, embed.get("color").and_then(Value::as_str), icon_bytes, kind != "card" && kind != "post")
}

fn thumb_designed(label: &str, color: Option<&str>, icon: Option<&[u8]>, play: bool) -> Option<Encoded> {
    cl_unfurl::designed::designed_thumb(&cl_unfurl::designed::DesignSpec { label, color, icon, play })
}

/// A minimal card (a failed / http link) with its designed picture (step 5), when one can be drawn.
fn minimal_with_picture(url: &str) -> Option<Prepared> {
    let mut m = minimal_prepared(url)?;
    m.thumb = designed_for(&m.embed, url, None);
    Some(m)
}

/// The minimal card with its designed picture (drawn off the async threads), flagged `transient` when the nothing-better came from a passing failure.
/// Err = there is no minimal card for this link either; the flag is whether that was because of a passing failure.
async fn minimal_for(url: &str, transient: bool) -> Result<Prepared, bool> {
    let u = url.to_owned();
    match tokio::task::spawn_blocking(move || minimal_with_picture(&u)).await.ok().flatten() {
        Some(mut m) => { m.transient = transient; Ok(m) }
        None => Err(transient),
    }
}

/// Desktop `prepareLinkEmbed`: unfurl, re-encode the pictures, clean the draft with the readers' validator.
/// Err(transient): no preview, and whether that was a PASSING failure (a timeout, a reset, a 5xx / 429, a challenge page: asked again later) or the
/// answer (a wall, a deleted post, no metadata: remembered for [`NONE_TTL`]).
async fn build(net: &PinnedNet, url: &str) -> Result<Prepared, bool> {
    // An http link is never fetched: the minimal card.
    if url.to_ascii_lowercase().starts_with("http://") { return minimal_for(url, false).await; }
    let unfurled = match unfurl_link(net, url, TWITCH_RETRY).await {
        Ok(u) => u,
        Err(why) => return minimal_for(url, why == Refusal::Transient).await,
    };
    let Unfurled { embed, image, icon, images, snapshot, snapshotable, copy: offer, transient } = unfurled;
    let is_card = embed.get("kind").and_then(Value::as_str) == Some("card");
    // A card's icon is the site's favicon (maybe an .ico), drawn small; an author's picture a little bigger.
    let icon_edge = if is_card { thumb::SITE_ICON_MAX_EDGE } else { thumb::AVATAR_MAX_EDGE };
    let Ok((thumb, icon, images)) = tokio::task::spawn_blocking(move || {
        (
            image.and_then(|f| thumb::reencode(&f.bytes, thumb::THUMB_MAX_EDGE)),
            icon.and_then(|f| thumb::reencode(&f.bytes, icon_edge)),
            images.iter().take(crate::link_embeds::MAX_IMAGES).filter_map(|f| thumb::reencode(&f.bytes, thumb::THUMB_MAX_EDGE)).collect::<Vec<_>>(),
        )
    }).await else { return Err(false) };
    let mut draft = embed;
    draft.insert("url".into(), url.into());
    for k in ["thumb", "author_icon", "images"] { draft.shift_remove(k); } // pictures are only ever ours
    let draft = Value::Object(draft);
    let is_post = draft.get("kind").and_then(Value::as_str) == Some("post");
    let cleaned = sanitize_link_embed(&draft)
        // A post with only pictures is a post: they are attached at send (validated here with a stand-in picture).
        .or_else(|| {
            if !(is_post && !images.is_empty()) { return None; }
            let mut with = draft.clone();
            with["images"] = json!([{ "mime": "image/webp", "width": 1, "height": 1, "inline_b64": "A".repeat(24) }]);
            let mut e = sanitize_link_embed(&with)?;
            e.as_object_mut()?.shift_remove("images");
            Some(e)
        })
        // A page that gave only a picture still gets a card: its host is the title.
        .or_else(|| {
            if thumb.is_none() { return None; }
            let mut with = draft.clone();
            with["title"] = host_label(url).into();
            sanitize_link_embed(&with)
        });
    let Some(cleaned) = cleaned.filter(|c| c.get("url").and_then(Value::as_str) == Some(url)) else { return minimal_for(url, transient).await };
    // ── Always a thumbnail ──
    // The chain, in order: 1 the provider's picture and 2 the page's (the unfurler), 3 a real frame of the video the platform grabs
    // ([`grab_next`]), 4 a page snapshot ([`snapshot_next`]), 5 the designed card picture (drawn here, at once, so even a total failure has a picture).
    // A provider picture that is one flat colour / near-black (Medal's og:image is the clip's FIRST frame) counts as none.
    let kind = cleaned.get("kind").and_then(Value::as_str).unwrap_or("").to_owned();
    let usable = thumb.filter(|t| !t.flat);
    let media_url = cleaned.get("media").and_then(|m| m.get("url")).and_then(Value::as_str).filter(|_| cleaned["media"].get("mime").and_then(Value::as_str).is_some_and(|m| m.starts_with("video/"))).map(str::to_owned);
    let frame = media_url.and_then(|m| Engine::grab_target(url, &m)).map(|(u, hosts)| FrameTarget { url: u, hosts });
    let snapshot_ok = snapshot || snapshotable;
    // A post's pictures are its photos / its author; a picture of the post is needed only for its video (the poster). Everything else needs `thumb`.
    let needs = if kind == "post" { cleaned.get("media").is_some() && usable.is_none() } else { usable.is_none() };
    let (cleaned2, icon2, url2) = (cleaned.clone(), icon.clone(), url.to_owned());
    let picture = if needs { tokio::task::spawn_blocking(move || designed_for(&cleaned2, &url2, icon2.as_ref())).await.ok().flatten() } else { usable };
    // An expiring link: the unfurler offers a copy of the file, fetched next ([`copy::run`]); within the cap for its type only.
    let copy_offer = offer.filter(|o| cleaned.get("media").is_some() && o.bytes.is_none_or(|b| b <= cl_unfurl::unfurl::copy_cap_for(&o.mime)));
    let snapshot_pending = (needs && (frame.is_some() || snapshot_ok)) || copy_offer.is_some();
    Ok(Prepared { url: url.to_owned(), embed: cleaned, thumb: picture, icon, images, snapshot_pending, frame, snapshot_ok, copy_offer, copy: None, transient })
}

fn ready_slot(p: Arc<Prepared>) -> Slot {
    let (done, _) = watch::channel(!p.snapshot_pending);
    // The copy of an expiring link's media comes first (its own bytes may make the picture).
    let snap = if p.copy_offer.is_some() { Snap::Copying } else if p.snapshot_pending { Snap::Pending } else { Snap::None };
    Slot::Ready(Ready { snap, p, done, at: Instant::now() })
}

/// What asking for a link's preview came to.
#[derive(Clone)]
pub enum Outcome {
    /// A preview (maybe a degraded one: [`Prepared::transient`]).
    Ready(Arc<Prepared>),
    /// Nothing, because of a PASSING failure (a timeout, a reset, a 5xx / 429, a challenge page): the chip says so and offers Retry.
    Failed,
    /// The link has no preview (the answer: a wall, a deleted post, no metadata); remembered for [`NONE_TTL`].
    None,
}

/// When a cached passing failure is built again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rebuild {
    /// Only what has aged out ([`RETRY_AFTER`] for a transient one, [`NONE_TTL`] for a definitive "none").
    Aged,
    /// Anything a passing failure left, now (the chip's Retry; a send, which then goes out with whatever there is and attaches the rest late).
    Transient,
}

/// Does the cache still answer for a build that found NOTHING, `age` after it was found? A definitive "none" for [`NONE_TTL`]; a passing failure only
/// as the throttle [`RETRY_AFTER`] (and never when a rebuild was asked for). Pure.
pub(crate) fn none_is_fresh(transient: bool, age: Duration, rebuild: Rebuild) -> bool {
    if transient { rebuild == Rebuild::Aged && age < RETRY_AFTER } else { age < NONE_TTL }
}

/// Does the cache still answer for a READY card, `age` after it was built? One a passing failure spoiled (`degraded`) is built again once it is old
/// enough (or at once when asked), unless a frame / snapshot / copy for it is still being made (`idle` = none is); any other card stays. Pure.
pub(crate) fn ready_is_fresh(degraded: bool, idle: bool, age: Duration, rebuild: Rebuild) -> bool {
    !(degraded && idle && (rebuild == Rebuild::Transient || age >= RETRY_AFTER))
}

/// Does the cache still answer for this slot, or must the link be built again? (the cache policy)
fn slot_is_fresh(slot: &Slot, rebuild: Rebuild) -> bool {
    match slot {
        Slot::Loading(_) => true,
        Slot::Nothing { at, transient } => none_is_fresh(*transient, at.elapsed(), rebuild),
        Slot::Ready(r) => ready_is_fresh(r.p.transient, matches!(r.snap, Snap::None | Snap::Done), r.at.elapsed(), rebuild),
    }
}

/// The built preview for `url` (built once per URL per session; callers share one run). None = nothing worth sending.
pub async fn prepare(url: &str) -> Option<Arc<Prepared>> {
    match prepare_with(url, Rebuild::Aged).await { Outcome::Ready(p) => Some(p), _ => None }
}

/// [`prepare`], saying WHY there is nothing, and with a say in when a passing failure is built again.
pub async fn prepare_with(url: &str, rebuild: Rebuild) -> Outcome {
    if !build_enabled() { return Outcome::None; }
    let rx = match start_or_join(url, rebuild) { Ok(done) => return done, Err(rx) => rx };
    wait_for(url, rx).await
}

/// The synchronous half of [`prepare_with`] (the cache lock is never held across an await): Ok = the cache already answers, Err = the build to wait for
/// (joined if one is in flight, else started here).
fn start_or_join(url: &str, rebuild: Rebuild) -> Result<Outcome, watch::Receiver<Option<Result1>>> {
    let mut c = cache().lock().unwrap();
    let mut prior: Option<Arc<Prepared>> = None;
    match c.slots.get(url) {
        Some(slot) if slot_is_fresh(slot, rebuild) => match slot {
            Slot::Ready(r) => return Ok(Outcome::Ready(r.p.clone())),
            Slot::Nothing { transient, .. } => return Ok(if *transient { Outcome::Failed } else { Outcome::None }),
            Slot::Loading(rx) => return Err(rx.clone()),
        },
        // The degraded card this build replaces: kept if the new build fails again too (never worse off for asking).
        Some(Slot::Ready(r)) => prior = Some(r.p.clone()),
        _ => {}
    }
    let (tx, rx) = watch::channel::<Option<Result1>>(None);
    remember(&mut c, url, Slot::Loading(rx.clone()));
    let u = url.to_owned();
    tokio::spawn(async move {
        let built: Result<Arc<Prepared>, bool> = match (gate().acquire().await, net()) {
            (Ok(_permit), Some(n)) => build(&n, &u).await.map(Arc::new),
            _ => Err(false),
        };
        let shown: Result1 = match &built { Ok(p) => Some(p.clone()), Err(true) => prior.clone(), Err(false) => None };
        {
            let mut c = cache().lock().unwrap();
            // (a `reset()` while this ran dropped the slot: do not resurrect it)
            if matches!(c.slots.get(&u), Some(Slot::Loading(_))) {
                let slot = match (&built, &prior) {
                    (Ok(p), _) => ready_slot(p.clone()),
                    // A passing failure again: the earlier degraded card stays (its clock restarts), else nothing, but not as the answer.
                    (Err(true), Some(old)) => ready_slot(old.clone()),
                    (Err(transient), _) => Slot::Nothing { at: Instant::now(), transient: *transient },
                };
                remember(&mut c, &u, slot);
            }
        }
        if built.as_ref().is_ok_and(|p| p.copy_offer.is_some()) { tokio::spawn(copy::run(u.clone())); }
        let _ = tx.send(Some(shown));
    });
    Err(rx)
}

/// Wait for a build in flight, then say what the cache holds for the link.
async fn wait_for(url: &str, mut rx: watch::Receiver<Option<Result1>>) -> Outcome {
    let done = loop {
        if let Some(done) = rx.borrow().clone() { break done; }
        if rx.changed().await.is_err() { break rx.borrow().clone().flatten(); }
    };
    match done {
        Some(p) => Outcome::Ready(p),
        None => match cache().lock().unwrap().slots.get(url) {
            Some(Slot::Nothing { transient: true, .. }) => Outcome::Failed,
            _ => Outcome::None,
        },
    }
}

// ── snapshots (the platform renders; the core guards and judges) ───────────────────────────────────────────────────

/// Who still wants a link's snapshot: the composers that have it in their draft (per holder) and sent messages waiting to attach it.
fn drafts() -> &'static Mutex<HashMap<String, HashSet<String>>> { static D: OnceLock<Mutex<HashMap<String, HashSet<String>>>> = OnceLock::new(); D.get_or_init(Default::default) }
pub(crate) fn late_holds() -> &'static Mutex<HashMap<String, Instant>> { static L: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new(); L.get_or_init(Default::default) }
/// A late preview is held (not cancelled) this long after the send that wanted it.
const LATE_HOLD: Duration = Duration::from_secs(15);
/// After this long from the send, a late preview is given up on. 15 s (was 10, 2026-11-28; desktop `LATE_EMBED_WAIT_MS` = `LATE_HOLD_MS`): a provider
/// unfurl that needed its one retry (350 ms pause + a second 4-6 s request) must still land.
pub const LATE_WAIT: Duration = Duration::from_secs(15);
/// Uploading the late picture (encrypted, like any thumbnail) may take this much on top.
pub const LATE_UPLOAD: Duration = Duration::from_secs(5);

fn is_wanted(url: &str) -> bool {
    if late_holds().lock().unwrap().get(url).is_some_and(|t| *t > Instant::now()) { return true; }
    drafts().lock().unwrap().values().any(|s| s.contains(url))
}

/// The composer's draft (per holder, e.g. the conversation) now has these links (minus the ones dismissed with the ×). A link that left every
/// draft (and no sent message waits for it) loses its snapshot: queued ones are dropped, a running one is cancelled.
pub fn set_draft(holder: &str, urls: &[String]) {
    drafts().lock().unwrap().insert(holder.to_owned(), urls.iter().cloned().collect());
    cancel_unwanted();
}

fn cancel_unwanted() {
    let mut sessions = sessions().lock().unwrap();
    for s in sessions.values_mut() { if !is_wanted(&s.url) { s.cancelled = true; } }
    drop(sessions);
    for g in grabs().lock().unwrap().values_mut() { if !is_wanted(&g.url) { g.cancelled = true; } }
}

/// One running snapshot: its guarded proxy and what the platform needs.
struct Session { url: String, proxy: Option<snap::SnapshotProxy>, cancelled: bool, started: Instant }
fn sessions() -> &'static Mutex<HashMap<String, Session>> { static S: OnceLock<Mutex<HashMap<String, Session>>> = OnceLock::new(); S.get_or_init(Default::default) }

/// What the platform needs to take one snapshot.
pub struct SnapshotTicket {
    pub token: String,
    pub url: String,
    /// The guarded loopback proxy the web view MUST be routed through (and never anything else).
    pub proxy_port: u16,
    pub facts_script: String,
}

/// The next link waiting for a snapshot that someone still wants (one at a time: None while one runs). The caller then renders it in a hidden
/// web view under the guards of `docs/handoff/embeds-send.md` and answers with [`snapshot_submit`] or [`snapshot_abort`].
pub async fn snapshot_next() -> Option<SnapshotTicket> {
    if !build_enabled() { return None; }
    let url = {
        let mut c = cache().lock().unwrap();
        if sessions().lock().unwrap().len() > 0 { return None; }
        let order: Vec<String> = c.order.iter().cloned().collect();
        // A link with a video to grab a frame of is served by [`grab_next`] first; a snapshot only after it failed.
        let url = order.into_iter().find(|u| matches!(c.slots.get(u), Some(Slot::Ready(Ready { snap: Snap::Pending, p, .. })) if p.frame.is_none()) && is_wanted(u))?;
        let token = format!("snap{:016x}", rand_u64());
        if let Some(Slot::Ready(r)) = c.slots.get_mut(&url) { r.snap = Snap::Running(token); }
        url
    };
    let token = match cache().lock().unwrap().slots.get(&url) { Some(Slot::Ready(Ready { snap: Snap::Running(t), .. })) => t.clone(), _ => return None };
    let proxy = match snap::start_proxy(snap::ProxyOptions::production()).await {
        Ok(p) => p,
        Err(_) => { finish_snapshot_state(&url, &token, None); return None; }
    };
    let port = proxy.port;
    sessions().lock().unwrap().insert(token.clone(), Session { url: url.clone(), proxy: Some(proxy), cancelled: false, started: Instant::now() });
    // The watchdog: a page that hangs its renderer cannot hold the queue.
    let t2 = token.clone();
    tokio::spawn(async move { tokio::time::sleep(snap::WATCHDOG + Duration::from_secs(1)).await; snapshot_abort(&t2, "timeout").await; });
    Some(SnapshotTicket { token, url, proxy_port: port, facts_script: snap::PAGE_FACTS_SCRIPT.to_owned() })
}

fn rand_u64() -> u64 { let mut b = [0u8; 8]; let _ = getrandom_fill(&mut b); u64::from_le_bytes(b) }
fn getrandom_fill(b: &mut [u8]) -> Result<(), ()> {
    use rand_core::RngCore;
    rand_core::OsRng.fill_bytes(b);
    Ok(())
}

/// Has the snapshot been cancelled (its link left every draft)? The platform polls this and stops early.
pub fn snapshot_cancelled(token: &str) -> bool { sessions().lock().unwrap().get(token).is_none_or(|s| s.cancelled) }

/// Leave the snapshot state of `url` (token must match) and, with a picture, replace the cached card with the one carrying it.
fn finish_snapshot_state(url: &str, token: &str, picture: Option<Encoded>) {
    let mut c = cache().lock().unwrap();
    let Some(Slot::Ready(r)) = c.slots.get_mut(url) else { return };
    if r.snap != Snap::Running(token.to_owned()) { return; }
    if let Some(enc) = picture {
        let mut e = r.p.embed.clone();
        if r.p.embed.get("kind").and_then(Value::as_str) == Some("card") { if let Some(o) = e.as_object_mut() { o.insert("image_large".into(), true.into()); } }
        let embed = sanitize_link_embed(&e).filter(|x| x.get("url").and_then(Value::as_str) == Some(url)).unwrap_or_else(|| r.p.embed.clone());
        r.p = Arc::new(Prepared { url: r.p.url.clone(), embed, thumb: Some(enc), icon: r.p.icon.clone(), images: r.p.images.clone(), snapshot_pending: false, frame: None, snapshot_ok: r.p.snapshot_ok, copy_offer: None, copy: r.p.copy.clone(),
            // a real picture arrived: what a passing failure left is now a good preview
            transient: false });
    }
    r.snap = Snap::Done;
    let _ = r.done.send(true);
}

/// End a snapshot without a picture (a failure, a timeout, a cancel): the card stays as it is.
pub async fn snapshot_abort(token: &str, _reason: &str) {
    let s = sessions().lock().unwrap().remove(token);
    if let Some(s) = s {
        finish_snapshot_state(&s.url, token, None);
        if let Some(p) = s.proxy { p.close().await; }
    }
}

/// The platform's answer: the captured viewport (32-bit pixels, RGBA or BGRA), the page facts its script returned, the main document's HTTP
/// status and whether the page tried to go to a sign-in host. Judged and re-encoded by the core: Ok = the snapshot is now the card's picture;
/// Err = why not (`login`, `bot-wall`, `error`, `blank`, `failed`, `encode`, `cancelled`): the card goes without a picture, never the screenshot.
pub async fn snapshot_submit(token: &str, facts: Option<snap::PageFacts>, http_status: u32, login_seen: bool, width: u32, height: u32, bgra: bool, pixels: Vec<u8>) -> Result<(), &'static str> {
    let s = sessions().lock().unwrap().remove(token);
    let Some(s) = s else { return Err("failed") };
    let cancelled = s.cancelled || !is_wanted(&s.url);
    let url = s.url.clone();
    if let Some(p) = s.proxy { p.close().await; }
    if cancelled { finish_snapshot_state(&url, token, None); return Err("cancelled"); }
    let r = tokio::task::spawn_blocking(move || snap::finish_snapshot(pixels, width, height, bgra, facts.as_ref(), http_status, login_seen)).await.unwrap_or(Err("failed"));
    match r {
        Ok(enc) => { finish_snapshot_state(&url, token, Some(enc)); Ok(()) }
        Err(why) => { finish_snapshot_state(&url, token, None); Err(why) }
    }
}

// ── frame grabs (the platform decodes; the core fetches, bounds, scores and judges) ─────────────────────────────────

/// One running frame grab: the registered media handle, its budget and the best frame so far.
struct GrabSession { url: String, handle: String, started: Instant, cancelled: bool, used: u64, requests: u32, total: u64, grabber: cl_unfurl::frame::Grabber,
    /// The sender's own downloaded copy of the video (an expiring link): served from memory, no request at all (desktop: a local blob: URL).
    local: Option<Arc<copy::MediaCopy>> }
fn grabs() -> &'static Mutex<HashMap<String, GrabSession>> { static G: OnceLock<Mutex<HashMap<String, GrabSession>>> = OnceLock::new(); G.get_or_init(Default::default) }

/// What the platform needs to grab a frame: the size of the file (to serve a random-access data source over [`grab_read`]) and its type.
pub struct GrabTicket { pub token: String, pub url: String, pub size: u64, pub mime: String }

/// The next link waiting for a frame grab that someone still wants (one at a time). The caller opens its platform decoder over a data source
/// that answers ONLY through [`grab_read`] (never a URL), samples frames at [`cl_unfurl::frame::sample_times`], hands each to [`grab_offer`] and
/// finishes with [`grab_finish`] (or [`grab_abort`]). Pulls at most [`cl_unfurl::frame::GRAB_BYTE_BUDGET`] bytes of the video.
pub async fn grab_next() -> Option<GrabTicket> {
    if !build_enabled() { return None; }
    if !grabs().lock().unwrap().is_empty() { return None; }
    let (url, target) = {
        let mut c = cache().lock().unwrap();
        let order: Vec<String> = c.order.iter().cloned().collect();
        let url = order.into_iter().find(|u| matches!(c.slots.get(u), Some(Slot::Ready(Ready { snap: Snap::Pending, p, .. })) if p.frame.is_some()) && is_wanted(u))?;
        let Some(Slot::Ready(r)) = c.slots.get_mut(&url) else { return None };
        let target = r.p.frame.clone()?;
        r.snap = Snap::Grabbing(String::new());
        (url, target)
    };
    let token = format!("grab{:016x}", rand_u64());
    if let Some(Slot::Ready(r)) = cache().lock().unwrap().slots.get_mut(&url) { r.snap = Snap::Grabbing(token.clone()); }
    // The sender's own copy of the video: frames from those bytes, nothing fetched.
    let local = match cache().lock().unwrap().slots.get(&url) { Some(Slot::Ready(r)) => r.p.copy.clone().filter(|c| c.mime.starts_with("video/")), _ => None };
    if let Some(l) = local {
        let total = l.bytes.len() as u64;
        let mime = l.mime.clone();
        grabs().lock().unwrap().insert(token.clone(), GrabSession { url: url.clone(), handle: String::new(), started: Instant::now(), cancelled: false, used: 0, requests: 0, total, grabber: Default::default(), local: Some(l) });
        let t2 = token.clone();
        tokio::spawn(async move { tokio::time::sleep(Duration::from_secs(cl_unfurl::frame::GRAB_TIMEOUT_SECS + 2)).await; grab_abort(&t2, "timeout"); });
        return Some(GrabTicket { token, url, size: total, mime });
    }
    // A FRESH registered handle (host rules of playing the same file) and the file's size from one ranged request.
    let opened = async {
        let handle = crate::embed_media_proxy::register_async(&target.url, target.hosts).await.ok()?;
        let o = tokio::time::timeout(Duration::from_secs(10), crate::embed_media_proxy::open(&handle, 0, Some(1))).await.ok()?.ok()?;
        crate::embed_media_proxy::close(o.handle);
        let total = o.total?;
        (total > 0).then_some((handle, total, o.mime))
    }.await;
    let Some((handle, total, mime)) = opened else { finish_grab_state(&url, &token, None); return None };
    grabs().lock().unwrap().insert(token.clone(), GrabSession { url: url.clone(), handle, started: Instant::now(), cancelled: false, used: 0, requests: 1, total, grabber: Default::default(), local: None });
    // The watchdog: a decoder that hangs cannot hold the queue.
    let t2 = token.clone();
    tokio::spawn(async move { tokio::time::sleep(Duration::from_secs(cl_unfurl::frame::GRAB_TIMEOUT_SECS + 2)).await; grab_abort(&t2, "timeout"); });
    Some(GrabTicket { token, url, size: total, mime })
}

/// Has the grab been cancelled (its link left every draft) or run out of time? The platform polls this and stops early.
pub fn grab_cancelled(token: &str) -> bool {
    grabs().lock().unwrap().get(token).is_none_or(|g| g.cancelled || g.started.elapsed() > Duration::from_secs(cl_unfurl::frame::GRAB_TIMEOUT_SECS))
}

/// Bytes `[offset, offset + len)` of the grab's video, for the platform decoder's data source. Through the guarded, address-pinned client only,
/// ONE ranged request per call, counted against the grab's byte and request budgets. Fewer bytes (or none) at the end of the file; Err = refused
/// (budget, time, cancelled, unknown token) or the upstream failed: the decoder must treat that as an I/O error.
pub async fn grab_read(token: &str, offset: u64, len: usize) -> Result<Vec<u8>, &'static str> {
    let len = len.clamp(1, cl_unfurl::frame::GRAB_READ_MAX);
    let handle = {
        let mut g = grabs().lock().unwrap();
        let s = g.get_mut(token).ok_or("closed")?;
        if s.cancelled { return Err("cancelled"); }
        if s.started.elapsed() > Duration::from_secs(cl_unfurl::frame::GRAB_TIMEOUT_SECS) { return Err("timeout"); }
        if offset >= s.total { return Ok(Vec::new()); }
        if let Some(l) = &s.local {
            // From the copy in memory (bounded by the copy cap already; no request, nothing charged against the network budget).
            let end = (offset + len as u64).min(s.total) as usize;
            return Ok(l.bytes[offset as usize..end].to_vec());
        }
        if s.requests >= cl_unfurl::frame::GRAB_MAX_REQUESTS { return Err("budget"); }
        // Never ask for more than the budget has left, nor past the end.
        let left = cl_unfurl::frame::GRAB_BYTE_BUDGET.saturating_sub(s.used);
        if left == 0 { return Err("budget"); }
        s.requests += 1;
        // Reserve now (a failed read still cost the request); the bytes actually returned are charged below.
        (s.handle.clone(), (len as u64).min(left).min(s.total - offset))
    };
    let (handle, want) = handle;
    let o = crate::embed_media_proxy::open(&handle, offset, Some(want)).await.map_err(|_| "upstream")?;
    let mut out: Vec<u8> = Vec::with_capacity(want as usize);
    let res = loop {
        if out.len() as u64 >= want { break Ok(()); }
        match crate::embed_media_proxy::read(o.handle, (want as usize - out.len()).min(256 * 1024)).await {
            Ok(c) if c.is_empty() => break Ok(()),
            Ok(c) => out.extend_from_slice(&c),
            Err(_) => break Err("upstream"),
        }
    };
    crate::embed_media_proxy::close(o.handle);
    out.truncate(want as usize);
    if let Some(s) = grabs().lock().unwrap().get_mut(token) { s.used += out.len() as u64; }
    res.map(|_| out)
}

/// One decoded frame of the grab's video (RGBA, at most [`cl_unfurl::frame::MAX_FRAME_EDGE`] a side) at `at` seconds. Returns whether another
/// moment should be sampled.
pub fn grab_offer(token: &str, at: f64, rgba: Vec<u8>, width: u32, height: u32) -> bool {
    let mut g = grabs().lock().unwrap();
    let Some(s) = g.get_mut(token) else { return false };
    if s.cancelled { return false; }
    s.grabber.offer(at, rgba, width, height)
}

fn finish_grab_state(url: &str, token: &str, grabbed: Option<cl_unfurl::frame::Grabbed>) {
    let mut c = cache().lock().unwrap();
    let Some(Slot::Ready(r)) = c.slots.get_mut(url) else { return };
    if r.snap != Snap::Grabbing(token.to_owned()) { return; }
    let mut p = Prepared { url: r.p.url.clone(), embed: r.p.embed.clone(), thumb: r.p.thumb.clone(), icon: r.p.icon.clone(), images: r.p.images.clone(), snapshot_pending: false, frame: None, snapshot_ok: r.p.snapshot_ok, copy_offer: None, copy: r.p.copy.clone(), transient: r.p.transient };
    match grabbed {
        Some(g) => {
            // The frame is the picture; the video's own size and length go into `media` so readers can size the card to the real shape.
            let mut e = p.embed.clone();
            if let Some(m) = e.get_mut("media").and_then(Value::as_object_mut) {
                m.insert("width".into(), g.video_width.into());
                m.insert("height".into(), g.video_height.into());
                if let Some(d) = g.duration_s { m.insert("duration_s".into(), json!(d)); }
            }
            if let Some(clean) = sanitize_link_embed(&e).filter(|x| x.get("url").and_then(Value::as_str) == Some(url)) { p.embed = clean; }
            p.thumb = Some(g.thumb);
            p.transient = false; // a real frame is a real picture
            r.p = Arc::new(p);
            r.snap = Snap::Done;
            let _ = r.done.send(true);
        }
        None => {
            // No frame: the designed picture stays; a page snapshot is the next resort when the unfurler allowed one.
            let more = p.snapshot_ok;
            p.snapshot_pending = more;
            r.p = Arc::new(p);
            if more { r.snap = Snap::Pending; } else { r.snap = Snap::Done; let _ = r.done.send(true); }
        }
    }
}

/// End a grab without a picture (a failure, a timeout, a cancel): the preview keeps its designed picture (and goes on to a snapshot where allowed).
pub fn grab_abort(token: &str, _reason: &str) {
    let s = grabs().lock().unwrap().remove(token);
    if let Some(s) = s {
        if s.local.is_none() { crate::embed_media_proxy::reset_handle(&s.handle); }
        finish_grab_state(&s.url, token, None);
    }
}

/// The platform is done sampling: the video's own size and length (from its metadata). Ok = the best frame is now the preview's picture, and
/// `media` carries the real size / length; Err = why not (`flat`, `none`, `size`, `encode`, `cancelled`): the designed picture stays, never a bad frame.
pub async fn grab_finish(token: &str, video_width: u32, video_height: u32, duration_s: f64) -> Result<(), &'static str> {
    let s = grabs().lock().unwrap().remove(token);
    let Some(s) = s else { return Err("failed") };
    if s.local.is_none() { crate::embed_media_proxy::reset_handle(&s.handle); }
    if s.cancelled || !is_wanted(&s.url) { finish_grab_state(&s.url, token, None); return Err("cancelled"); }
    let url = s.url.clone();
    let r = tokio::task::spawn_blocking(move || s.grabber.finish(video_width, video_height, Some(duration_s).filter(|d| *d > 0.0))).await.unwrap_or(Err("failed"));
    match r {
        Ok(g) => { finish_grab_state(&url, token, Some(g)); Ok(()) }
        Err(why) => { finish_grab_state(&url, token, None); Err(why) }
    }
}

/// Wait (at most until `deadline`) for the best preview of `url` this device will have: the page read, then its snapshot. None = no preview.
pub async fn await_final(url: &str, deadline: Instant) -> Option<Arc<Prepared>> {
    let left = |d: Instant| d.saturating_duration_since(Instant::now());
    let loading = match cache().lock().unwrap().slots.get(url) { Some(Slot::Loading(rx)) => Some(rx.clone()), _ => None };
    if let Some(mut rx) = loading {
        let _ = tokio::time::timeout(left(deadline), async { loop { if rx.borrow().is_some() { break; } if rx.changed().await.is_err() { break; } } }).await;
    }
    let pending = match cache().lock().unwrap().slots.get(url) { Some(Slot::Ready(r)) if !*r.done.borrow() => Some(r.done.subscribe()), _ => None };
    if let Some(mut rx) = pending {
        let _ = tokio::time::timeout(left(deadline), async { while !*rx.borrow() { if rx.changed().await.is_err() { break; } } }).await;
    }
    late_holds().lock().unwrap().remove(url);
    cancel_unwanted();
    match cache().lock().unwrap().slots.get(url) { Some(Slot::Ready(r)) => Some(r.p.clone()), _ => None }
}

/// Is a better preview of `url` still coming (the page is loading, or its snapshot is waiting / running)?
pub(crate) fn coming(url: &str) -> bool {
    match cache().lock().unwrap().slots.get(url) {
        Some(Slot::Loading(_)) => true,
        Some(Slot::Ready(r)) => matches!(r.snap, Snap::Pending | Snap::Grabbing(_) | Snap::Running(_) | Snap::Copying),
        _ => false,
    }
}

// ── at send ────────────────────────────────────────────────────────────────────────────────────────────────────────

type StageKey = (String, Option<String>);
fn staged() -> &'static Mutex<HashMap<StageKey, (Instant, Vec<Value>)>> { static S: OnceLock<Mutex<HashMap<StageKey, (Instant, Vec<Value>)>>> = OnceLock::new(); S.get_or_init(Default::default) }

fn stage(conversation_id: &str, edit_id: Option<&str>, list: Vec<Value>) {
    let mut s = staged().lock().unwrap();
    s.retain(|_, (at, _)| at.elapsed() < STAGE_TTL);
    s.insert((conversation_id.to_owned(), edit_id.map(str::to_owned)), (Instant::now(), list));
}

/// What a content with these embeds may carry for `text`: the list re-validated against the links of the FINAL wire text.
fn valid_for(list: &[Value], text: &str) -> Vec<Value> {
    sanitize_link_embeds(Some(&Value::Array(list.to_vec())), &crate::format::plain::embed_urls_of(text))
}

impl Engine {
    /// Is the "Generate link previews" setting on (default on)? Always false while the build gate is off.
    pub fn link_previews_enabled(&self) -> bool {
        build_enabled() && self.setting("privacy.generate_link_previews").is_none_or(|v| v != "false")
    }

    /// The previews staged for the send / edit that is about to be queued, re-validated against its final text.
    /// Some(list) = the content carries exactly this list (an edit with an empty list removes its embeds); None = untouched.
    pub(crate) fn take_staged_embeds(&self, conversation_id: &str, edit_id: Option<&str>, text: &str) -> Option<Vec<Value>> {
        let (at, list) = staged().lock().unwrap().remove(&(conversation_id.to_owned(), edit_id.map(str::to_owned)))?;
        if at.elapsed() >= STAGE_TTL { return None; }
        Some(valid_for(&list, text))
    }

    /// One picture of a built preview as the wire shape: inline when tiny, else an encrypted attachment.
    async fn picture_ref(&self, conversation_id: &str, p: &Encoded) -> Option<Value> {
        let mut base = json!({ "mime": p.mime, "width": p.width, "height": p.height });
        if p.designed { base["designed"] = true.into(); }
        if p.bytes.len() <= thumb::INLINE_MAX_BYTES {
            let mut v = base;
            v["inline_b64"] = b64(&p.bytes).into();
            return Some(v);
        }
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let plain = p.bytes.clone();
        let plain_len = plain.len();
        let (ct, key, iv) = tokio::task::spawn_blocking(move || blob::seal(&key[..], &iv, &plain).map(|c| (c, key, iv))).await.ok()?.ok()?;
        // What the server learns is what it learns for any attachment: an opaque blob of about this size in this
        // conversation, under its normal retention. It is not even told the blob is an image, and no file name is sent.
        let init = self.api.initiate_attachment(ct.len() as u64, "application/octet-stream", conversation_id, self.server_of_channel(conversation_id).is_some()).await.ok()?;
        self.api.put_blob(&init.upload_url, "application/octet-stream", ct, |_| {}).await.ok()?;
        let mut v = base;
        v["attachment_id"] = init.attachment_id.into();
        v["file_key_b64"] = b64(&key[..]).into();
        v["file_nonce_b64"] = b64(&iv).into();
        v["byte_size"] = plain_len.into();
        Some(v)
    }

    /// One preview with its pictures put inline or uploaded (within `budget`): the wire embed.
    async fn embed_with_pictures(&self, conversation_id: &str, p: &Prepared, budget: Duration) -> Value {
        let me = self.arc();
        let one = |e: Option<Encoded>| { let me = me.clone(); let cid = conversation_id.to_owned(); async move {
            match e { Some(e) => tokio::time::timeout(budget, me.picture_ref(&cid, &e)).await.ok().flatten(), None => None }
        } };
        let (thumb, icon) = tokio::join!(one(p.thumb.clone()), one(p.icon.clone()));
        let mut pics: Vec<Value> = Vec::new();
        for im in &p.images { if let Some(v) = one(Some(im.clone())).await { pics.push(v); } }
        let mut e = p.embed.clone();
        // The copy of the media (an expiring link): uploaded once, within this budget (an upload past it keeps going for the late edit).
        if let Some(file) = copy::file_ref(self, conversation_id, p, budget).await {
            if let Some(m) = e.get_mut("media").and_then(Value::as_object_mut) { m.insert("file".into(), file); }
        }
        if let Some(o) = e.as_object_mut() {
            if let Some(t) = thumb { o.insert("thumb".into(), t); }
            if let Some(i) = icon { o.insert("author_icon".into(), i); }
            if !pics.is_empty() { o.insert("images".into(), Value::Array(pics)); }
        }
        e
    }

    /// Desktop `finalizeEmbeds` + `useComposerEmbeds.take`: the previews of `text` (waiting at most `deadline` for ones still building), their
    /// pictures inline or uploaded, validated with the readers' own validator. A preview not ready in time is sent as the MINIMAL card (its site)
    /// and listed as `late`; so is a card whose snapshot is still coming. Late ones are held for [`LATE_HOLD`] so a send does not cancel them.
    pub(crate) async fn finalize_embeds(&self, conversation_id: &str, text: &str, dismissed: &[String], deadline: Duration) -> (Vec<Value>, Vec<String>) {
        let t0 = Instant::now();
        let wanted: Vec<String> = previewable_urls(text).into_iter().filter(|u| !dismissed.contains(u)).collect();
        if wanted.is_empty() || !self.link_previews_enabled() { return (vec![], vec![]); }
        // A degraded card (a passing failure spoiled it) is built again for this send; if that does not make the deadline the degraded one goes
        // out and the better one is attached late, so asking again never leaves the message with less than it had.
        let prior: HashMap<String, Arc<Prepared>> = {
            let c = cache().lock().unwrap();
            wanted.iter().filter_map(|u| match c.slots.get(u) { Some(Slot::Ready(r)) if r.p.transient => Some((u.clone(), r.p.clone())), _ => None }).collect()
        };
        let mut waits = tokio::task::JoinSet::new();
        for (i, u) in wanted.iter().cloned().enumerate() {
            waits.spawn(async move {
                // The send itself retries what a passing failure left (the chip's Retry does the same on demand).
                let p = match tokio::time::timeout(deadline, prepare_with(&u, Rebuild::Transient)).await { Ok(Outcome::Ready(p)) => Some(p), _ => None };
                (i, u, p)
            });
        }
        let mut got: Vec<(usize, String, Option<Arc<Prepared>>)> = Vec::new();
        while let Some(Ok(x)) = waits.join_next().await { got.push(x); }
        got.sort_by_key(|(i, _, _)| *i);
        // The pictures are put inline or uploaded within what is left of the same budget (at least 300 ms).
        let budget = deadline.saturating_sub(t0.elapsed()).max(Duration::from_millis(300));
        let mut built: Vec<Value> = Vec::new();
        let mut late: Vec<String> = Vec::new();
        for (_, u, p) in got {
            // What is here NOW (a snapshot may have landed while waiting); nothing = the minimal card.
            let now = match cache().lock().unwrap().slots.get(&u) { Some(Slot::Ready(r)) => Some(r.p.clone()), _ => p.or_else(|| prior.get(&u).cloned()) };
            let still = coming(&u);
            let out: Option<Arc<Prepared>> = now.or_else(|| minimal_prepared(&u).map(Arc::new));
            // A preview still building is LATE whether or not there is anything to send for it now (2026-11-28, embed-reliability; owner: "TikToks
            // won't load but if I send it again it works"). This used to `continue` on `out == None` BEFORE this, so a TikTok / Twitch / YouTube / clip
            // link (no minimal card: `minimal_prepared` is None for them) still building at the 1.5 s cut went out with no embed and was never listed
            // late: the unfurl then finished into the cache, and only sending the same link AGAIN found it.
            if still { late.push(u.clone()); late_holds().lock().unwrap().insert(u.clone(), Instant::now() + LATE_HOLD); }
            let Some(out) = out else { continue };
            let e = self.embed_with_pictures(conversation_id, &out, budget).await;
            // A copy whose upload missed the deadline goes out with the link; its upload keeps going and the late edit attaches it.
            if out.copy.is_some() && e.get("media").and_then(|m| m.get("file")).is_none() && !late.contains(&u) {
                late.push(u.clone());
                late_holds().lock().unwrap().insert(u.clone(), Instant::now() + copy::LATE_COPY_WAIT + LATE_HOLD);
            }
            built.push(e);
        }
        (sanitize_link_embeds(Some(&Value::Array(built)), &crate::format::plain::embed_urls_of(text)), late)
    }

    /// Before a send or an edit of `text`: build the list of previews it carries and STAGE it for the send that follows.
    /// `dismissed` = the links whose chip the person removed with the ×. For an edit (`edit_message_id`) the original's
    /// preview is kept for a link whose new one is not ready (or when previews are off), unless it was removed with the ×.
    /// Returns how many previews the message will carry and the links whose better preview is still coming (attach it after the send with
    /// [`Engine::embeds_attach_late`]). Never fails: a failure sends no preview.
    pub async fn embeds_finalize(&self, conversation_id: &str, text: &str, dismissed: &[String], edit_message_id: Option<&str>) -> (usize, Vec<String>) {
        let urls = crate::format::plain::embed_urls_of(text);
        let (built, late) = if urls.is_empty() { (vec![], vec![]) } else { self.finalize_embeds(conversation_id, text, dismissed, SEND_DEADLINE).await };
        let Some(edit_id) = edit_message_id else {
            let n = built.len();
            if n > 0 { stage(conversation_id, None, built); }
            return (n, late);
        };
        let original: Vec<Value> = self.with_store(|s| cl_store::repo::message(s.conn(), edit_id)).ok().flatten()
            .and_then(|m| serde_json::from_str::<Value>(&m.content_json).ok())
            .map(|c| sanitize_link_embeds(c.get("embeds"), &urls)).unwrap_or_default();
        let url_of = |e: &Value| e.get("url").and_then(Value::as_str).unwrap_or_default().to_owned();
        let merged: Vec<Value> = urls.iter().filter_map(|u| {
            built.iter().find(|e| url_of(e) == *u).cloned().or_else(|| if dismissed.contains(u) { None } else { original.iter().find(|e| url_of(e) == *u).cloned() })
        }).collect();
        let merged = sanitize_link_embeds(Some(&Value::Array(merged)), &urls);
        // An edit that changes nothing about the previews carries no `embeds` field (every reader keeps the original's).
        // (A late preview is attached to SENT messages only, as on desktop.)
        if merged == original { return (merged.len(), vec![]); }
        let n = merged.len();
        stage(conversation_id, Some(edit_id), merged);
        (n, vec![])
    }

    /// For the composer chip: the built preview of one link, building it if need be. None while previews are off or when
    /// the site gave nothing worth showing.
    pub async fn embed_chip(&self, url: &str) -> Option<Arc<Prepared>> {
        match self.embed_chip_outcome(url, false).await { Outcome::Ready(p) => Some(p), _ => None }
    }

    /// [`Engine::embed_chip`] saying WHY there is nothing (`Failed` = a passing failure: show "Preview didn't load" with Retry). `retry` builds again
    /// at once what a passing failure left (the chip's Retry); a good preview and a definitive "none" are never thrown away by it.
    pub async fn embed_chip_outcome(&self, url: &str, retry: bool) -> Outcome {
        if !self.link_previews_enabled() { return Outcome::None; }
        // A copy of an expiring link's media never exceeds the account's own upload limit (desktop setMediaCopyUploadLimit).
        copy::set_upload_limit(self.max_upload_bytes());
        prepare_with(url, if retry { Rebuild::Transient } else { Rebuild::Aged }).await
    }

    /// A card waiting for its snapshot, once the snapshot has landed (or failed): the chip's final preview. Waits at most `max`.
    pub async fn embed_chip_final(&self, url: &str, max: Duration) -> Option<Arc<Prepared>> {
        if !self.link_previews_enabled() { return None; }
        await_final(url, Instant::now() + max).await
    }

    /// Is the preview of `url` still waiting for a snapshot (for the chip's "capturing" hint)?
    pub fn embed_snapshotting(&self, url: &str) -> bool { coming(url) }

    /// A preview not ready at send is ATTACHED to the sent message when it arrives, within [`LATE_WAIT`] of the send: an embeds-only edit
    /// (same text, refs, font and size, the improved `embeds`, `embeds_only: true`) that readers do not mark "(edited)". Given up when the
    /// message was never delivered, was edited / had a preview removed meanwhile (a real edit always wins), or nothing better came.
    pub async fn embeds_attach_late(&self, conversation_id: &str, message_id: &str, text: &str, late: &[String]) -> &'static str {
        // A copy of media still downloading gets longer (desktop LATE_EMBED_COPY_WAIT_MS).
        let copying = late.iter().any(|u| copy::pending(u));
        let deadline = Instant::now() + if copying { copy::LATE_COPY_WAIT } else { LATE_WAIT };
        let finals: Vec<(String, Option<Arc<Prepared>>)> = {
            let mut set = tokio::task::JoinSet::new();
            for u in late.iter().cloned() { set.spawn(async move { let p = await_final(&u, deadline).await; (u, p) }); }
            let mut v = Vec::new();
            while let Some(Ok(x)) = set.join_next().await { v.push(x); }
            v
        };
        let urls = crate::format::plain::embed_urls_of(text);
        let sent_of = |m: &Value| sanitize_link_embeds(m.get("embeds"), &urls);
        let Some(sent_msg) = self.message_content(message_id) else { return "moved-on" };
        let sent = sent_of(&sent_msg);
        let better: Vec<Arc<Prepared>> = finals.into_iter().filter_map(|(_, p)| p).filter(|p| improves_on(sent.iter().find(|e| e.get("url").and_then(Value::as_str) == Some(p.url.as_str())), p)).collect();
        if better.is_empty() { return "nothing-better"; }
        let with_copy = better.iter().any(|p| p.copy.is_some());
        let upload_budget = if with_copy { copy::LATE_COPY_UPLOAD } else { LATE_UPLOAD };
        let mut late_built: Vec<Value> = Vec::new();
        for p in &better { late_built.push(self.embed_with_pictures(conversation_id, p, upload_budget).await); }
        // A copy that still did not make it is no improvement on its own.
        if with_copy && !better.iter().any(|p| p.copy.is_none() || late_built.iter().find(|e| e.get("url").and_then(Value::as_str) == Some(p.url.as_str())).and_then(|e| e.get("media")).and_then(|m| m.get("file")).is_some()) { return "nothing-better"; }
        let late_built = sanitize_link_embeds(Some(&Value::Array(late_built)), &urls);
        if late_built.is_empty() { return "nothing-better"; }
        // The message's embeds once the late ones are in: link order, a late one replacing what went out for its link.
        let merged: Vec<Value> = urls.iter().filter_map(|u| {
            let is = |e: &&Value| e.get("url").and_then(Value::as_str) == Some(u.as_str());
            late_built.iter().find(is).or_else(|| sent.iter().find(is)).cloned()
        }).collect();
        let merged = sanitize_link_embeds(Some(&Value::Array(merged)), &urls);
        // Wait for the delivery to land (a channel edit names the server's id for the row).
        let until = deadline + upload_budget;
        loop {
            match self.message_status(message_id).as_deref() {
                Some("pending") | Some("sending") if Instant::now() < until => tokio::time::sleep(Duration::from_millis(250)).await,
                Some("pending") | Some("sending") | Some("failed") => return "undelivered",
                None => return "moved-on",
                _ => break,
            }
        }
        // The message as sent is still the message on screen: same text, same previews.
        let Some(now) = self.message_content(message_id) else { return "moved-on" };
        if now.get("type").and_then(Value::as_str) != Some("text") || now.get("text").and_then(Value::as_str) != Some(text) || sent_of(&now) != sent { return "changed"; }
        match self.edit_with_embeds_flagged(message_id, text, Some(&merged), true) { Ok(()) => "attached", Err(_) => "failed" }
    }

    fn message_content(&self, message_id: &str) -> Option<Value> {
        let m = self.with_store(|s| cl_store::repo::message(s.conn(), message_id)).ok().flatten()?;
        serde_json::from_str(&m.content_json).ok()
    }
}

/// Is the late `next` worth an edit over what went out for its link (`sent`, maybe nothing)? (desktop lateAttach `improvesOn`)
pub fn improves_on(sent: Option<&Value>, next: &Prepared) -> bool {
    let Some(sent) = sent else { return true };
    // The copy of an expiring link's media arrived (or finished uploading) after the send.
    if next.copy.is_some() && sent.get("media").and_then(|m| m.get("file")).is_none() { return true; }
    let kind = sent.get("kind").and_then(Value::as_str).unwrap_or("");
    // A DESIGNED picture is no picture of the page: a real one that arrives later is an improvement.
    let sent_has_picture = sent.get("thumb").is_some_and(|t| t.get("designed").is_none()) || sent.get("images").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) || (kind != "card" && sent.get("author_icon").is_some());
    if next.has_picture() && !sent_has_picture { return true; }
    let sent_minimal = kind == "card" && sent.get("title").is_none() && sent.get("description").is_none();
    sent_minimal && !next.is_minimal()
}

/// Test seam.
#[cfg(test)]
pub(crate) fn test_put_ready(url: &str, p: Prepared) {
    let mut c = cache().lock().unwrap();
    remember(&mut c, url, ready_slot(Arc::new(p)));
}

/// Test seam: a grab in flight for `url` (as if [`grab_next`] had registered its media and read its size), with `total` bytes in the file.
#[cfg(test)]
pub(crate) fn test_start_grab(url: &str, total: u64) -> String {
    let token = format!("grab{:016x}", rand_u64());
    if let Some(Slot::Ready(r)) = cache().lock().unwrap().slots.get_mut(url) { r.snap = Snap::Grabbing(token.clone()); }
    grabs().lock().unwrap().insert(token.clone(), GrabSession { url: url.to_owned(), handle: "clmedia://00000000000000000000000000000000.mp4".into(), started: Instant::now(), cancelled: false, used: 0, requests: 1, total, grabber: Default::default(), local: None });
    token
}

/// Test seam: how much of the grab's budget is used.
#[cfg(test)]
pub(crate) fn test_grab_used(token: &str) -> Option<u64> { grabs().lock().unwrap().get(token).map(|g| g.used) }
#[cfg(test)]
pub(crate) fn test_grab_charge(token: &str, bytes: u64) { if let Some(g) = grabs().lock().unwrap().get_mut(token) { g.used += bytes; } }

/// Test seam: a build that never finishes.
#[cfg(test)]
pub(crate) fn test_put_loading(url: &str) {
    let (tx, rx) = watch::channel::<Option<Result1>>(None);
    std::mem::forget(tx); // never resolves and never closes
    let mut c = cache().lock().unwrap();
    remember(&mut c, url, Slot::Loading(rx));
}

/// Test seam: a build that found nothing (`transient` = a passing failure).
#[cfg(test)]
pub(crate) fn test_put_nothing(url: &str, transient: bool) {
    let mut c = cache().lock().unwrap();
    remember(&mut c, url, Slot::Nothing { at: Instant::now(), transient });
}

/// Policy tests that need the private cache rules (the rest are in `embeds_send_tests`).
#[cfg(test)]
mod policy_tests {
    use super::*;
    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn a_definitive_none_is_remembered_ten_minutes_not_two() {
        for rebuild in [Rebuild::Aged, Rebuild::Transient] {
            assert!(none_is_fresh(false, S(0), rebuild));
            assert!(none_is_fresh(false, S(121), rebuild), "the old 120 s forgot it too soon, and (worse) remembered every failure that long");
            assert!(none_is_fresh(false, S(599), rebuild));
            assert!(!none_is_fresh(false, S(600), rebuild));
        }
        assert_eq!(NONE_TTL, S(600));
    }

    #[test]
    fn a_passing_failure_is_never_the_answer_only_a_throttle() {
        // Aged: held back for RETRY_AFTER so typing around a failed link does not hammer the site; then built again.
        assert!(none_is_fresh(true, S(0), Rebuild::Aged));
        assert!(none_is_fresh(true, S(14), Rebuild::Aged));
        assert!(!none_is_fresh(true, S(15), Rebuild::Aged));
        assert!(!none_is_fresh(true, S(3600), Rebuild::Aged), "not remembered for an hour, nor 10 minutes, nor the session");
        // Retry / a send: at once.
        assert!(!none_is_fresh(true, S(0), Rebuild::Transient));
        assert_eq!(RETRY_AFTER, S(15));
    }

    #[test]
    fn a_degraded_card_is_rebuilt_but_a_good_one_and_one_with_work_in_flight_never_are() {
        // degraded + idle: rebuilt after RETRY_AFTER, or at once when asked
        assert!(ready_is_fresh(true, true, S(14), Rebuild::Aged));
        assert!(!ready_is_fresh(true, true, S(15), Rebuild::Aged));
        assert!(!ready_is_fresh(true, true, S(0), Rebuild::Transient));
        // a frame / snapshot / copy is still being made for it: leave it alone
        assert!(ready_is_fresh(true, false, S(3600), Rebuild::Aged));
        assert!(ready_is_fresh(true, false, S(0), Rebuild::Transient));
        // a good card: never thrown away, however old, however asked
        for age in [0, 15, 600, 86_400] { for rebuild in [Rebuild::Aged, Rebuild::Transient] { assert!(ready_is_fresh(false, true, S(age), rebuild)); } }
    }

    #[test]
    fn the_late_window_outlasts_a_provider_unfurl_that_needed_its_one_retry() {
        // the retry's pause (350 ms) + a second 4 s request (a TikTok page gets 6 s) + the pictures: more than the old 10 s allowed for a slow line
        assert_eq!(LATE_WAIT, S(15));
        assert_eq!(LATE_HOLD, LATE_WAIT, "held exactly as long as it is waited for");
    }
}
