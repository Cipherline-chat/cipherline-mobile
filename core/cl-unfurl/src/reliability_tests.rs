//! Link-preview reliability (2026-11-28, embed-reliability; owner: "TikToks won't load but if I do it again it works"). Ports of the desktop's
//! `retry.test.ts`, the TikTok cases of `social.test.ts` / `unfurl.test.ts` and `provider-shapes.test.ts` over a scripted transport.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::fetch::*;
use crate::links::*;
use crate::social::{tiktok_page_verdict, unfurl_social, Ctx, PageVerdict, RETRY_DELAY, TIKTOK_PAGE_TIMEOUT};
use crate::testnet::{FixtureNet, Resp};
use crate::unfurl::{unfurl_link, Refusal};

macro_rules! fx { ($n:expr) => { include_str!(concat!("../fixtures/", $n)) }; }

const NO_PAUSE: Duration = Duration::ZERO;
const ID: &str = "6718335390845095173";
const VIDEO: &str = "https://www.tiktok.com/@scout2015/video/6718335390845095173";

fn jpeg_ish() -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==").unwrap()
}
/// oEmbed as TikTok answers it today: bare (the video's id and player only), so the page is always needed.
const BARE_OEMBED: &str = r#"{"version":"1.0","type":"video","provider_name":"TikTok","embed_product_id":"6718335390845095173"}"#;

// ── what counts as transient ───────────────────────────────────────────────────────────────────────────────────────

#[test]
fn transient_failures_are_exactly_the_ones_a_second_try_can_fix() {
    use FetchError::*;
    // Transient: a timeout, a reset / any I/O failure, and the status codes that mean "busy / not now".
    for e in [Timeout, Io, Http(408), Http(425), Http(429), Http(500), Http(502), Http(503), Http(504)] { assert!(e.is_transient(), "{e:?}"); }
    // An answer: a wall, a deleted post, a name that does not exist, the guard, the allow-list, a wrong type, loops, caps, a bad URL.
    for e in [Http(400), Http(401), Http(403), Http(404), Http(410), Http(451), Http(501), Dns, Refused, HostNotAllowed, Type, MediaType, TooLarge, TooManyRedirects, BadRedirect, Invalid] {
        assert!(!e.is_transient(), "{e:?}");
    }
}

#[test]
fn a_resolver_that_says_the_name_is_unknown_is_an_answer_but_one_that_merely_failed_is_worth_another_try() {
    for m in ["failed to lookup address information: Name or service not known", "nodename nor servname provided, or not known", "No address associated with hostname", "nxdomain"] {
        assert_eq!(dns_error(&std::io::Error::other(m)), FetchError::Dns, "{m}");
    }
    for m in ["failed to lookup address information: Temporary failure in name resolution", "Network is unreachable", "connection reset"] {
        assert_eq!(dns_error(&std::io::Error::other(m)), FetchError::Io, "{m}");
    }
}

#[test]
fn the_retry_pause_and_the_tiktok_page_deadline_are_the_desktops() {
    assert_eq!(RETRY_DELAY, Duration::from_millis(350));
    assert_eq!(TIKTOK_PAGE_TIMEOUT, Duration::from_millis(6000));
    assert!(TIKTOK_PAGE_TIMEOUT > TIMEOUT, "the ~400 KB page is allowed longer than a small document");
    let net = FixtureNet::new(|_, _, _| Resp::status(404));
    assert_eq!(Ctx::new(&net, Duration::ZERO).page_timeout, TIKTOK_PAGE_TIMEOUT);
}

// ── the TikTok page: what it is ────────────────────────────────────────────────────────────────────────────────────

#[test]
fn a_video_page_is_ok_gone_or_a_challenge() {
    assert_eq!(tiktok_page_verdict(fx!("providers/tiktok-page.html")), PageVerdict::Ok);
    // TikTok's verify page / an interstitial: no data script at all.
    assert_eq!(tiktok_page_verdict("<html><head><title>TikTok</title></head><body>Verify to continue</body></html>"), PageVerdict::Challenge);
    // A page cut short mid-script: no closing tag, so no complete data.
    let page = fx!("providers/tiktok-page.html");
    assert_eq!(tiktok_page_verdict(&page[..page.find("</script>").unwrap() - 40]), PageVerdict::Challenge);
    // The data is there and says there is no video (deleted, private, a region block, a /photo/ post): an answer.
    assert_eq!(tiktok_page_verdict(r#"<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__" type="application/json">{"__DEFAULT_SCOPE__":{"webapp.video-detail":{"statusCode":10204}}}</script>"#), PageVerdict::Gone);
}

// ── the link shapes people paste ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn tiktok_shapes() {
    let some = |u: &str| tiktok_ref_of(u).map(|r| (r.id, r.handle, r.short));
    let (id, scout) = (Some(ID.to_owned()), Some("scout2015".to_owned()));
    // the web share button (tracking parameters)
    assert_eq!(some("https://www.tiktok.com/@scout2015/video/6718335390845095173?is_from_webapp=1&sender_device=pc&web_id=7300000000000000000"), Some((id.clone(), scout.clone(), false)));
    // the app's share sheet: short links (the id only after the redirect)
    for u in ["https://vm.tiktok.com/ZMBJuCX77/", "https://vt.tiktok.com/ZSabc1234/", "https://www.tiktok.com/t/ZTabc123/"] { assert_eq!(some(u), Some((None, None, true)), "{u}"); }
    // where a short link lands (measured live 2026-11-28: an EMPTY handle, tracking parameters)
    assert_eq!(some("https://www.tiktok.com/@/video/7465319814823759110?_r=1&_d=secCgYIASAHKAE&u_code=e9i1lia56fmgj3&share_item_id=7465319814823759110&utm_source=short_fallback"), Some((Some("7465319814823759110".into()), None, false)));
    assert_eq!(some("https://m.tiktok.com/v/6718335390845095173.html"), Some((id.clone(), None, false)));
    assert_eq!(some("https://tiktok.com/@scout2015/video/6718335390845095173"), Some((id.clone(), scout, false)));
    assert_eq!(some("https://www.tiktok.com/embed/v2/6718335390845095173"), Some((id, None, false)));
    // A photo post: TikTok's player and oEmbed take only videos (oEmbed answers 400 for /photo/), so no player; a LIVE, a profile, a sound, a tag: the
    // page card. Look-alike hosts and plain http are other sites.
    for u in ["https://www.tiktok.com/@scout2015/photo/6718335390845095173", "https://www.tiktok.com/@scout2015/live", "https://www.tiktok.com/@scout2015",
              "https://www.tiktok.com/music/original-sound-6718335390845095173", "https://www.tiktok.com/tag/cats",
              "https://www.tiktok.com.evil.example/@a/video/6718335390845095173", "http://www.tiktok.com/@a/video/6718335390845095173"] {
        assert!(tiktok_ref_of(u).is_none(), "{u} is a page card");
    }
}

#[tokio::test]
async fn a_tiktok_photo_post_is_a_card_with_no_player_and_never_asks_oembed() {
    let net = FixtureNet::new(|host, path, _| match (host, path) {
        ("www.tiktok.com", p) if p.contains("/photo/") => Resp::html(r#"<html><head><meta property="og:title" content="Photo dump | scout"><meta property="og:image" content="https://img.example/p.jpg"><meta property="og:site_name" content="TikTok"></head></html>"#),
        ("img.example", _) => Resp::ok("image/png", jpeg_ish()),
        _ => Resp::status(404),
    });
    let r = unfurl_link(&net, "https://www.tiktok.com/@scout2015/photo/6718335390845095173", NO_PAUSE).await.unwrap();
    assert_eq!((r.embed["kind"].as_str(), r.embed["title"].as_str(), r.embed["site"].as_str()), (Some("card"), Some("Photo dump | scout"), Some("TikTok")));
    assert!(r.embed.get("player").is_none() && r.image.is_some() && !r.transient);
    assert!(net.hits.lock().unwrap().iter().all(|h| !h.path.starts_with("/oembed")), "oEmbed refuses /photo/: never asked");
}

// ── TikTok: one retry, challenge pages, the deadline, the short link ───────────────────────────────────────────────

/// A TikTok that answers oEmbed bare and the video page via `page(n)` (n = the request's number, from 0).
fn tiktok_net(page: impl Fn(usize) -> Resp + Send + Sync + 'static) -> (FixtureNet, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let net = FixtureNet::new(move |host, path, _| match (host, path) {
        ("www.tiktok.com", "/oembed") => Resp::json(BARE_OEMBED),
        ("www.tiktok.com", p) if p.starts_with("/@scout2015/video/") => page(n2.fetch_add(1, Ordering::SeqCst)),
        (h, _) if h.ends_with("tiktokcdn-us.com") => Resp::ok("image/jpeg", jpeg_ish()),
        _ => Resp::status(404),
    });
    (net, n)
}

fn full_card(r: &crate::unfurl::Unfurled) {
    assert_eq!(r.embed["title"].as_str(), Some("Scramble up ur name & I’ll try to guess it😍❤️"));
    assert_eq!(r.embed["player"], serde_json::json!({ "provider": "tiktok", "id": ID }));
    assert!(r.image.is_some(), "the cover");
    assert!(!r.transient, "a complete card is the answer");
}

#[tokio::test]
async fn a_tiktok_page_that_fails_once_is_asked_again_and_gives_the_full_card() {
    for first in [Resp::status(503), Resp::status(429), Resp::fail(FetchError::Timeout), Resp::fail(FetchError::Io)] {
        let first = std::sync::Mutex::new(Some(first));
        let (net, n) = tiktok_net(move |i| if i == 0 { first.lock().unwrap().take().unwrap() } else { Resp::html(fx!("providers/tiktok-page.html")) });
        let r = unfurl_link(&net, VIDEO, NO_PAUSE).await.unwrap();
        full_card(&r);
        assert_eq!(n.load(Ordering::SeqCst), 2, "one retry, no more");
    }
}

#[tokio::test]
async fn a_tiktok_verify_page_is_asked_once_more() {
    let (net, n) = tiktok_net(|i| if i == 0 { Resp::html("<html><head><title>TikTok</title></head><body>Verify to continue</body></html>") } else { Resp::html(fx!("providers/tiktok-page.html")) });
    full_card(&unfurl_link(&net, VIDEO, NO_PAUSE).await.unwrap());
    assert_eq!(n.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_tiktok_that_stays_down_still_gets_its_player_but_is_marked_transient() {
    type Fail = fn() -> Resp;
    // (what it answers, requests in all). The adapter asks twice (the first try and its one retry); the shared page step then reads the page again
    // (two user agents, or one when the first is a network failure): 2 + 2 / 2 + 1.
    let cases: [(Fail, usize); 3] = [
        (|| Resp::status(503), 4),
        (|| Resp::fail(FetchError::Timeout), 3),
        (|| Resp::html("<html><head><title>TikTok</title></head><body>Verify to continue</body></html>"), 3),
    ];
    for (failing, total) in cases {
        let (net, n) = tiktok_net(move |_| failing());
        let r = unfurl_link(&net, VIDEO, NO_PAUSE).await.unwrap();
        assert_eq!(r.embed["player"], serde_json::json!({ "provider": "tiktok", "id": ID }), "a player is built from the link alone");
        assert!(r.image.is_none() && r.transient, "no cover and a failure even on the retry: not the answer");
        assert_eq!(n.load(Ordering::SeqCst), total, "asked twice by the adapter, not forever");
    }
}

#[tokio::test]
async fn a_tiktok_wall_or_a_gone_video_is_an_answer_never_retried_never_transient() {
    // a 403 wall
    let (net, n) = tiktok_net(|_| Resp::status(403));
    let r = unfurl_link(&net, VIDEO, NO_PAUSE).await.unwrap();
    // the adapter asks ONCE (a 403 is not retried); the shared page step then reads the page with its two user agents: 1 + 2.
    assert_eq!((n.load(Ordering::SeqCst), r.transient), (3, false), "a 403 is asked once by the adapter and is not transient");
    // a 404, and a page whose data says the video is gone
    let (net, n) = tiktok_net(|_| Resp::status(404));
    assert!(!unfurl_link(&net, VIDEO, NO_PAUSE).await.unwrap().transient);
    assert_eq!(n.load(Ordering::SeqCst), 3, "1 + the page step's 2");
    let gone = r#"<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__" type="application/json">{"__DEFAULT_SCOPE__":{"webapp.video-detail":{"statusCode":10204}}}</script>"#;
    let (net, n) = tiktok_net(move |_| Resp::html(gone));
    assert!(!unfurl_link(&net, VIDEO, NO_PAUSE).await.unwrap().transient);
    assert!(n.load(Ordering::SeqCst) <= 3, "a page that says 'gone' is an answer: the adapter does not ask twice");
}

/// Measured live 2026-11-28 on a 100 KB/s line: the whole data script had arrived by 4 s, but the whole-request deadline threw the page away (a bare
/// "TikTok video" card with no cover). What arrived by the deadline is used.
#[tokio::test]
async fn a_tiktok_page_still_arriving_at_the_deadline_is_used_as_far_as_it_got() {
    let net = FixtureNet::new(|host, path, _| match (host, path) {
        ("www.tiktok.com", "/oembed") => Resp::json(BARE_OEMBED),
        // the data script is in, the rest of the ~400 KB page never finishes
        ("www.tiktok.com", p) if p.starts_with("/@scout2015/video/") => Resp { stall: true, ..Resp::html(fx!("providers/tiktok-page.html")) },
        (h, _) if h.ends_with("tiktokcdn-us.com") => Resp::ok("image/jpeg", jpeg_ish()),
        _ => Resp::status(404),
    });
    let mut ctx = Ctx::new(&net, NO_PAUSE);
    ctx.page_timeout = Duration::from_millis(300);
    let started = std::time::Instant::now();
    let r = unfurl_social(&ctx, VIDEO).await.unwrap().unwrap();
    assert_eq!(r.embed["title"].as_str(), Some("Scramble up ur name & I’ll try to guess it😍❤️"), "the caption that had arrived");
    assert!(r.image.is_some(), "and the cover");
    assert!(!ctx.transient(), "a complete data script is the answer even though the page never ended");
    assert!(started.elapsed() < Duration::from_secs(3), "cut at the page's own deadline, not stuck");
}

#[tokio::test]
async fn a_tiktok_page_cut_short_before_its_data_ends_is_asked_once_more() {
    let page = fx!("providers/tiktok-page.html");
    let cut = page[..page.find("</script>").unwrap() - 40].to_owned();
    let (net, n) = tiktok_net(move |i| if i == 0 { Resp { stall: true, ..Resp::html(&cut) } } else { Resp::html(fx!("providers/tiktok-page.html")) });
    let mut ctx = Ctx::new(&net, NO_PAUSE);
    ctx.page_timeout = Duration::from_millis(200);
    let r = unfurl_social(&ctx, VIDEO).await.unwrap().unwrap();
    assert_eq!(r.embed["title"].as_str(), Some("Scramble up ur name & I’ll try to guess it😍❤️"));
    assert_eq!(n.load(Ordering::SeqCst), 2);
}

/// A short share link redirects to the video's own address. The chain stops there: the landing page is requested ONCE (to read it), not twice (once
/// to learn its address and again to read it).
#[tokio::test]
async fn a_tiktok_short_link_stops_at_the_redirect_that_names_the_video() {
    let landing = Arc::new(AtomicUsize::new(0));
    let l2 = landing.clone();
    let net = FixtureNet::new(move |host, path, _| match (host, path) {
        ("vm.tiktok.com", _) => Resp::redirect(&format!("https://www.tiktok.com/@scout2015/video/{ID}?_r=1&utm_source=short_fallback")),
        ("www.tiktok.com", "/oembed") => Resp::json(BARE_OEMBED),
        ("www.tiktok.com", p) if p.starts_with("/@scout2015/video/") => { l2.fetch_add(1, Ordering::SeqCst); Resp::html(fx!("providers/tiktok-page.html")) }
        (h, _) if h.ends_with("tiktokcdn-us.com") => Resp::ok("image/jpeg", jpeg_ish()),
        _ => Resp::status(404),
    });
    let r = unfurl_link(&net, "https://vm.tiktok.com/ZMBJuCX77/", NO_PAUSE).await.unwrap();
    full_card(&r);
    assert_eq!(landing.load(Ordering::SeqCst), 1, "the landing page is read once");
}

#[tokio::test]
async fn a_short_link_whose_redirect_fails_once_is_asked_again() {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let net = FixtureNet::new(move |host, path, _| match (host, path) {
        ("vm.tiktok.com", _) => if n2.fetch_add(1, Ordering::SeqCst) == 0 { Resp::status(503) } else { Resp::redirect(&format!("https://www.tiktok.com/@scout2015/video/{ID}")) },
        ("www.tiktok.com", "/oembed") => Resp::json(BARE_OEMBED),
        ("www.tiktok.com", _) => Resp::html(fx!("providers/tiktok-page.html")),
        (h, _) if h.ends_with("tiktokcdn-us.com") => Resp::ok("image/jpeg", jpeg_ish()),
        _ => Resp::status(404),
    });
    full_card(&unfurl_link(&net, "https://vm.tiktok.com/ZMBJuCX77/", NO_PAUSE).await.unwrap());
    assert_eq!(n.load(Ordering::SeqCst), 2);
}

// ── the other providers and plain pages: the same classification ───────────────────────────────────────────────────

#[tokio::test]
async fn a_plain_page_that_times_out_gets_its_minimal_card_marked_transient_but_a_404_or_a_wall_does_not() {
    let net = FixtureNet::new(|host, _, _| match host {
        "slow.example" => Resp::fail(FetchError::Timeout),
        "busy.example" => Resp::status(503),
        "gone.example" => Resp::status(404),
        "wall.example" => Resp::status(403),
        "empty.example" => Resp::html("<html><head></head></html>"),
        _ => Resp::status(404),
    });
    for (host, transient) in [("slow.example", true), ("busy.example", true), ("gone.example", false), ("wall.example", false), ("empty.example", false)] {
        let u = format!("https://{host}/x");
        let r = unfurl_link(&net, &u, NO_PAUSE).await.unwrap();
        assert_eq!(r.embed["kind"].as_str(), Some("card"), "{host}: still a card");
        assert_eq!(r.transient, transient, "{host}");
    }
}

#[tokio::test]
async fn a_provider_json_that_fails_once_is_asked_again_and_youtube_says_whether_nothing_came_by_accident() {
    // X: the syndication JSON answers 503 once, then the tweet.
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let net = FixtureNet::new(move |host, _, _| match host {
        "cdn.syndication.twimg.com" => if n2.fetch_add(1, Ordering::SeqCst) == 0 { Resp::status(503) } else { Resp::json(fx!("providers/x-photo.json")) },
        "pbs.twimg.com" => Resp::ok("image/jpeg", jpeg_ish()),
        _ => Resp::status(404),
    });
    let r = unfurl_link(&net, "https://x.com/jack/status/463440424141459456", NO_PAUSE).await.unwrap();
    assert_eq!(r.embed["kind"].as_str(), Some("post"));
    assert_eq!(n.load(Ordering::SeqCst), 2);
    assert!(!r.transient);

    // YouTube: everything fails transiently (oEmbed and thumbnails) -> a transient refusal; a deleted video (404s) is an answer.
    let down = FixtureNet::new(|_, _, _| Resp::fail(FetchError::Timeout));
    assert_eq!(unfurl_link(&down, "https://youtu.be/jNQXAC9IVRw", NO_PAUSE).await.err(), Some(Refusal::Transient));
    let gone = FixtureNet::new(|_, _, _| Resp::status(404));
    assert_eq!(unfurl_link(&gone, "https://youtu.be/jNQXAC9IVRw", NO_PAUSE).await.err(), Some(Refusal::Failed));
}
