//! Port of desktop `media-everywhere.invariant.test.ts` (2026-11-24), unfurler half: every link of the corpus saved LIVE by desktop
//! (`fixtures/media/corpus.json`: every hop's status + headers, the body whole when small, else its first 16-64 KB) goes through the REAL
//! unfurler and ends as media at its real size or a visible card. Never nothing. The sender half (copy download + encrypted upload as
//! `media.file`) is in cl-sync `embeds_media_tests`.
use std::time::Duration;

use serde_json::Value;

use crate::testnet::{FixtureNet, Resp};
use crate::unfurl::{unfurl_link, Refusal, Unfurled};

fn corpus() -> Value { serde_json::from_str(include_str!("../fixtures/media/corpus.json")).unwrap() }
fn url_of(id: &str) -> String { corpus()["entries"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap()["url"].as_str().unwrap().to_owned() }

/// Replays the corpus: Range is honoured exactly where the real server honoured it (desktop's replay rule), Tenor's GIF page is served
/// from the earlier live fixture.
pub(crate) fn corpus_net() -> FixtureNet {
    let c = corpus();
    let mut hops: Vec<(String, Value)> = Vec::new();
    for e in c["entries"].as_array().unwrap() { for h in e["hops"].as_array().unwrap() { hops.push((h["url"].as_str().unwrap().to_owned(), h.clone())); } }
    let tenor = include_str!("../fixtures/live/tenor-gif.html");
    FixtureNet::new(move |host, path, query| {
        if host == "tenor.com" { return Resp::html(tenor); }
        let full = format!("https://{host}{path}{}", if query.is_empty() { String::new() } else { format!("?{query}") });
        let Some((_, hop)) = hops.iter().find(|(u, _)| url::Url::parse(u).map(|u| u.to_string()) == url::Url::parse(&full).map(|u| u.to_string())) else { return Resp { status: 404, ctype: "text/plain".into(), ..Resp::ok("text/plain", "not in corpus") } };
        let hd = &hop["headers"];
        let status = hop["status"].as_u64().unwrap() as u16;
        if let Some(loc) = hd.get("location").and_then(Value::as_str) { return Resp::redirect(loc); }
        let body = hop.get("body").and_then(Value::as_str).map(|b| std::fs::read(format!("{}/fixtures/media/{b}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap_or_default();
        let whole = hop["whole"].as_bool() == Some(true);
        let total = if whole { body.len() as u64 } else { hop["total"].as_u64().unwrap_or(body.len() as u64) };
        let honours = status == 206 || hd.get("accept-ranges").and_then(Value::as_str) == Some("bytes") || hd.get("content-range").is_some();
        Resp {
            status: if status == 206 { 200 } else { status }, ctype: hd.get("content-type").and_then(Value::as_str).unwrap_or("").to_owned(),
            body, location: None, declared_len: None, honours_range: honours && status < 300, total: Some(total), fail: None, stall: false,
        }
    })
}

async fn run(net: &FixtureNet, url: &str) -> Result<Unfurled, Refusal> { unfurl_link(net, url, Duration::ZERO).await }

/// The invariant: media with a real size, or a visible card. Never nothing (a refusal = the reader's own local embed for the link).
fn renderable(r: &Result<Unfurled, Refusal>) -> Option<String> {
    let Ok(u) = r else { return Some(format!("{r:?}")) };
    let e = &u.embed;
    match e.get("kind").and_then(Value::as_str) {
        Some("card") => (e.get("site").is_none() && e.get("title").is_none()).then(|| "a card with nothing to show".into()),
        Some(k @ ("image" | "video")) => e.get("media").is_none().then(|| format!("{k} without media")),
        Some("player" | "post") => None,
        k => Some(format!("unknown kind {k:?}")),
    }
}

#[tokio::test]
async fn every_link_in_the_live_corpus_is_media_or_a_visible_card_never_nothing() {
    let net = corpus_net();
    for e in corpus()["entries"].as_array().unwrap() {
        let id = e["id"].as_str().unwrap();
        if id.starts_with("klipy-gif") || id.starts_with("klipy-mp4") { continue; }
        let r = run(&net, e["url"].as_str().unwrap()).await;
        assert_eq!(renderable(&r), None, "{id}: {:?}", r.as_ref().map(|u| &u.embed));
    }
    for u in ["https://tenor.com/view/morning-morning-coffee-morning-cat-coffee-cat-bad-hair-cat-gif-3162456205570563299", "https://giphy.com/gifs/cat-JIX9t2j0ZTN9S", "https://i.imgur.com/A61SaA1.gifv"] {
        let r = run(&net, u).await;
        assert_eq!(renderable(&r), None, "{u}");
    }
}

#[tokio::test]
async fn discord_cdn_media_is_media_at_its_real_size_with_a_copy_offer() {
    let net = corpus_net();
    let g = run(&net, &url_of("discord-cdn-gif")).await.unwrap();
    assert_eq!(Value::Object(g.embed.clone())["media"], serde_json::json!({ "url": url::Url::parse(&url_of("discord-cdn-gif")).unwrap().to_string(), "mime": "image/gif", "width": 128, "height": 128, "animated": true }));
    assert_eq!(g.embed["kind"], "image");
    let c = g.copy.expect("an expiring link offers a copy");
    assert_eq!((c.mime.as_str(), c.bytes), ("image/gif", Some(95920)));
    assert!(g.image.as_ref().is_some_and(|i| i.bytes.len() == 95920), "a small whole file is its own picture");
    let png = run(&net, &url_of("discord-cdn-png")).await.unwrap();
    assert_eq!((png.embed["kind"].as_str(), png.embed["media"]["width"].as_u64(), png.embed["media"]["height"].as_u64()), (Some("image"), Some(256), Some(256)));
    assert!(png.copy.is_some());
    let lp = run(&net, &url_of("discord-cdn-mp4-loop")).await.unwrap();
    assert_eq!(lp.embed["kind"], "video");
    assert_eq!((lp.embed["media"]["loop"].as_bool(), lp.embed["media"]["no_audio"].as_bool(), lp.embed["media"]["width"].as_u64(), lp.embed["media"]["height"].as_u64()), (Some(true), Some(true), Some(320), Some(240)));
    assert_eq!(lp.copy.unwrap().bytes, Some(11509));
    let clip = run(&net, &url_of("discord-cdn-mp4-audio")).await.unwrap();
    assert_eq!((clip.embed["kind"].as_str(), clip.embed["media"].get("loop")), (Some("video"), None));
    assert!(clip.copy.is_some());
    let tail = run(&net, &url_of("discord-cdn-mp4-tailmoov")).await.unwrap();
    assert_eq!(tail.embed["kind"], "video");
    assert!(tail.copy.is_some());
}

#[tokio::test]
async fn an_expired_discord_attachment_is_the_minimal_card() {
    let net = corpus_net();
    for id in ["discord-cdn-expired", "discord-media-expired"] {
        let r = run(&net, &url_of(id)).await.unwrap();
        assert_eq!(r.embed["kind"], "card", "{id}");
        assert!(r.embed["site"].as_str().unwrap().contains("discord"), "{id}");
        assert!(r.embed.get("media").is_none() && r.copy.is_none());
    }
}

#[tokio::test]
async fn a_klipy_page_is_klipys_gif_with_no_request_to_klipy_media_and_a_klipy_media_url_is_never_fetched() {
    let net = corpus_net();
    let r = run(&net, &url_of("klipy-page")).await.unwrap();
    assert_eq!((r.embed["kind"].as_str(), r.embed["site"].as_str()), (Some("image"), Some("KLIPY")));
    assert_eq!((r.embed["media"]["mime"].as_str(), r.embed["media"]["animated"].as_bool(), r.embed["media"]["width"].as_u64(), r.embed["media"]["height"].as_u64()), (Some("image/gif"), Some(true), Some(281), Some(374)));
    assert!(r.embed["media"]["url"].as_str().unwrap().starts_with("https://static2.klipy.com/"));
    assert!(r.copy.is_none() && r.image.is_none());
    assert!(net.hosts().iter().all(|h| !h.ends_with("klipy.com") || h == "klipy.com"), "{:?}", net.hosts());
    net.clear();
    assert_eq!(run(&net, &url_of("klipy-gif")).await.unwrap_err(), Refusal::Local);
    assert!(net.hits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn known_gif_hosts_and_direct_media_on_any_host_by_their_bytes_without_a_copy() {
    let net = corpus_net();
    let want = [("giphy-media", "image", "image/gif", Some((480, 480)), Some(true)), ("tenor-media-gif", "image", "image/gif", Some((298, 498)), Some(true)),
        ("wikimedia-gif", "image", "image/gif", Some((400, 400)), None), ("animated-webp", "image", "image/webp", Some((400, 400)), Some(true)),
        ("reddit-i", "image", "image/jpeg", Some((3000, 4000)), None), ("mdn-mp4", "video", "video/mp4", None, None)];
    for (id, kind, mime, size, animated) in want {
        let r = run(&net, &url_of(id)).await.unwrap();
        assert_eq!((r.embed["kind"].as_str(), r.embed["media"]["mime"].as_str()), (Some(kind), Some(mime)), "{id}");
        if let Some((w, h)) = size { assert_eq!((r.embed["media"]["width"].as_u64(), r.embed["media"]["height"].as_u64()), (Some(w), Some(h)), "{id}"); }
        if let Some(a) = animated { assert_eq!(r.embed["media"]["animated"].as_bool(), Some(a), "{id}"); }
        assert!(r.copy.is_none(), "{id}: a link that does not expire is not copied");
    }
    // Tenor ignores Range and streams 9.5 MB: the probe stopped at its cap (the fixture holds 16 KB, the declared total is 9.5 MB).
}

#[tokio::test]
async fn extensionless_images_are_images_and_an_imgur_id_that_is_a_page_is_a_card_and_a_404_is_the_minimal_card() {
    let net = corpus_net();
    let g = run(&net, &url_of("gravatar-extensionless")).await.unwrap();
    assert_eq!((g.embed["kind"].as_str(), g.embed["media"]["mime"].as_str(), g.embed["media"]["width"].as_u64()), (Some("image"), Some("image/png"), Some(128)));
    let p = run(&net, &url_of("picsum-extensionless")).await.unwrap();
    assert_eq!((p.embed["kind"].as_str(), p.embed["media"]["mime"].as_str(), p.embed["media"]["width"].as_u64(), p.embed["media"]["height"].as_u64()), (Some("image"), Some("image/jpeg"), Some(400), Some(300)));
    assert_eq!(run(&net, &url_of("imgur-direct-extensionless")).await.unwrap().embed["kind"], "card");
    let dead = run(&net, &url_of("wikimedia-404")).await.unwrap();
    assert_eq!((dead.embed["kind"].as_str(), dead.embed["site"].as_str()), (Some("card"), Some("mathiasbynens.be")));
}

#[tokio::test]
async fn positive_control_the_invariant_check_fails_nothing_and_an_empty_embed() {
    assert!(renderable(&Err(Refusal::Empty)).is_some());
    let mut u = Unfurled::default();
    u.embed.insert("kind".into(), "image".into());
    assert_eq!(renderable(&Ok(u)).as_deref(), Some("image without media"));
}
