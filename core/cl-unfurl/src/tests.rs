//! Ports of the desktop unfurler's tests (`electron/unfurl/*.test.ts`) over its saved fixtures (`fixtures/`, captured live
//! by the desktop on 2026-11-23): the page parser, the provider parsers, the clip pages and the end-to-end unfurler over a
//! scripted transport, including every refusal the guard has.
use std::time::Duration;

use base64::Engine as _;

use crate::clip::parse_clip_page;
use crate::fetch::*;
use crate::html::*;
use crate::links::*;
use crate::social::*;
use crate::testnet::{FixtureNet, Resp};
use crate::unfurl::{unfurl_link, Refusal};

macro_rules! fx { ($n:expr) => { include_str!(concat!("../fixtures/", $n)) }; }

fn png1() -> Vec<u8> { base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==").unwrap() }
const NO_PAUSE: Duration = Duration::ZERO;

// ── the page parser, over real pages ───────────────────────────────────────────────────────────────────────────────

#[test]
fn news_article_ars_technica() {
    let m = parse_page_meta(fx!("ars-article.html"), "https://arstechnica.com/reviews/2026/11/review-the-asus-proart-p16-offers-a-glimpse-of-a-future-powered-by-local-ai/");
    assert_eq!(m.title.as_deref(), Some("Review: The Asus ProArt P16 offers a glimpse of a future powered by local AI"));
    assert_eq!(m.description.as_deref(), Some("The new Asus ProArt laptop costs up to $7,000, but it can run a gaggle of local AI agents."));
    assert_eq!(m.site.as_deref(), Some("Ars Technica"));
    assert_eq!(m.image, Some(PageImage { url: "https://cdn.arstechnica.net/wp-content/uploads/2026/11/Asus-P16-3-1152x648.jpg".into(), width: Some(1152), height: Some(648) }));
    assert!(m.large_image);
    assert_eq!(m.kind.as_deref(), Some("article"));
    assert!(m.author.is_some(), "JSON-LD NewsArticle author");
}

#[test]
fn news_article_bbc_entities_theme_colour_publisher_and_video_duration() {
    let m = parse_page_meta(fx!("bbc-article.html"), "https://www.bbc.com/news/articles/cr894gjz0j0yo");
    assert_eq!(m.title.as_deref(), Some("Russian warship hit by Ukrainian drones in Libya, Zelensky says"));
    assert!(m.description.as_deref().unwrap().contains("\"escalation of tensions in the region\""));
    assert_eq!(m.color.as_deref(), Some("#ffffff"));
    assert_eq!(m.site.as_deref(), Some("BBC News"));
    assert_eq!(m.author.as_deref(), Some("Hafsa Khalil | Joe Inwood"));
    assert!(m.image.unwrap().url.starts_with("https://ichef.bbci.co.uk/news/1024/"));
    assert_eq!(m.duration_s, Some(87.0));
}

#[test]
fn repository_user_wiki_and_bare_pages() {
    let r = parse_page_meta(fx!("gh-repo.html"), "https://github.com/electron/electron");
    assert_eq!((r.site.as_deref(), r.color.as_deref()), (Some("GitHub"), Some("#1e2327")));
    assert_eq!(r.image.as_ref().map(|i| (i.width, i.height)), Some((Some(1200), Some(600))));
    assert!(r.large_image);
    let u = parse_page_meta(fx!("gh-user.html"), "https://github.com/torvalds");
    assert_eq!(u.title.as_deref(), Some("torvalds - Overview"));
    assert!(u.image.unwrap().url.starts_with("https://avatars.githubusercontent.com/"));
    assert!(!u.large_image);
    let w = parse_page_meta(fx!("wiki-noimage.html"), "https://en.wikipedia.org/wiki/Tick_(software)");
    assert_eq!(w.title.as_deref(), Some("Tick (software) - Wikipedia"));
    assert_eq!(w.image, None);
    let e = parse_page_meta(fx!("example-bare.html"), "https://example.com/");
    assert_eq!((e.title.as_deref(), e.image, e.site), (Some("Example Domain"), None, None));
}

#[test]
fn medal_clip_page_end_to_end_parsing() {
    let html = fx!("medal-clip.html");
    let url = "https://medal.tv/games/valorant/clips/nYiYMMGqugp5N9XWt";
    let m = parse_page_meta(html, url);
    assert_eq!(m.duration_s, Some(24.15));
    assert_eq!(m.author.as_deref(), Some("TofuFPS"));
    assert!(m.image.as_ref().unwrap().url.starts_with("https://cdn.medal.tv/ugcc/content-thumbnail/"));
    assert_eq!(m.oembed_url.as_deref(), Some("https://medal.tv/api/oembed?url=https://medal.tv/games/valorant/clips/nYiYMMGqugp5N9XWt"));
    let f = medal_facts(m.title.as_deref(), url);
    assert_eq!((f.title.as_deref(), f.game.as_deref()), (Some("wyw my sweetie // Clips in my Discord"), Some("Valorant")));
    assert!(parse_clip_page(html, ClipProvider::Medal).unwrap().url.starts_with("https://cdn.medal.tv/mediac/"));
    assert!(parse_clip_page(html, ClipProvider::Streamable).is_none(), "another provider's hosts do not count");
}

#[test]
fn other_clip_pages() {
    let s = parse_clip_page(fx!("streamable-moo.html"), ClipProvider::Streamable).unwrap();
    assert!(s.url.starts_with("https://") && s.url.contains("streamable.com"));
    let t = parse_clip_page(fx!("tenor-view.html"), ClipProvider::Tenor).unwrap();
    assert!(t.url.contains("tenor.com") && t.url.ends_with(".mp4"));
    assert_eq!(parse_clip_page(fx!("imgur-gifv.html"), ClipProvider::Imgur).unwrap().url, "https://i.imgur.com/A61SaA1.mp4");
    let page = parse_clip_page(fx!("imgur-page.html"), ClipProvider::Imgur).unwrap();
    assert!(page.url.ends_with(".mp4"), "the player stream, never the .gif labelled as video: {}", page.url);
}

#[test]
fn hostile_pages_never_yield_markup_control_characters_or_long_text() {
    let html = format!("<meta property=\"og:title\" content=\"&lt;img src=x onerror=alert(1)&gt;\u{202e}gnp.exe\u{7} title\"><meta property=\"og:description\" content=\"{}\">\
        <meta name=\"theme-color\" content=\"red; background:url(https://evil.example)\">", "d".repeat(2000));
    let m = parse_page_meta(&html, "https://a.example/");
    assert_eq!(m.title.as_deref(), Some("<img src=x onerror=alert(1)>gnp.exe title"), "plain text: drawn as text, never as HTML");
    assert!(!m.title.unwrap().contains(['\u{202e}', '\u{7}']));
    assert_eq!(m.description.unwrap().chars().count(), 350);
    assert_eq!(m.color, None);
    for bad in ["http://a.example/a.png", "data:image/png;base64,AAAA", "https://u:p@a.example/a.png", "https://a.example:8443/a.png", "javascript:alert(1)"] {
        assert_eq!(parse_page_meta(&format!("<meta property=\"og:image\" content=\"{bad}\">"), "https://a.example/").image, None, "{bad}");
    }
    assert_eq!(parse_page_meta("<meta property=\"og:image\" content=\"/img/a.png\">", "https://a.example/p/q").image.unwrap().url, "https://a.example/img/a.png");
    assert_eq!(parse_page_meta("<meta name=\"author\" content=\"https://facebook.com/someone\">", "https://a.example/").author, None);
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    let _ = parse_page_meta(&format!("<script type=\"application/ld+json\">{{oops</script><script type=\"application/ld+json\">{deep}</script>"), "https://a.example/");
}

#[test]
fn oembed_json_from_youtube_and_medal() {
    let yt = parse_oembed_json(fx!("youtube-oembed.json"), "https://www.youtube.com/oembed").unwrap();
    assert_eq!((yt.title.as_deref(), yt.author.as_deref(), yt.site.as_deref()), (Some("Me at the zoo"), Some("jawed"), Some("YouTube")));
    assert_eq!(yt.thumbnail, Some(PageImage { url: "https://i.ytimg.com/vi/jNQXAC9IVRw/hqdefault.jpg".into(), width: Some(480), height: Some(360) }));
    assert_eq!(parse_oembed_json(fx!("medal-oembed.json"), "https://medal.tv/api/oembed").unwrap().title.as_deref(), Some("wyw my sweetie // Clips in my Discord"));
}

// ── provider parsers over the live captures ────────────────────────────────────────────────────────────────────────

#[test]
fn twitch_pages() {
    let clip = fx!("providers/twitch-clip.html");
    let page = parse_page_meta(clip, "https://clips.twitch.tv/x");
    assert!(!is_generic_twitch_shell(&page));
    let f = twitch_facts(&page, &TwitchRef::Clip { slug: "x".into(), channel: None });
    assert_eq!((f.title.as_deref(), f.author.as_deref(), f.tag.as_deref()), (Some("smol shroud"), Some("shroud"), Some("World of Warcraft")));
    let img = page.image.unwrap().url;
    assert!(img.starts_with("https://static-cdn.jtvnw.net/") && img.ends_with("1920x1080.jpg"), "{img}");
    let vod = parse_page_meta(fx!("providers/twitch-vod.html"), "https://www.twitch.tv/videos/1");
    let f = twitch_facts(&vod, &TwitchRef::Video { id: "1".into() });
    assert_eq!((f.title.as_deref(), f.author.as_deref(), f.tag.as_deref()), (Some("short dungeon sesh with the boys"), Some("shroud"), Some("VOD")));
    let ch = parse_page_meta(fx!("providers/twitch-channel.html"), "https://www.twitch.tv/shroud");
    assert_eq!(twitch_facts(&ch, &TwitchRef::Channel { login: "shroud".into() }), TwitchFacts { title: None, author: Some("shroud".into()), tag: Some("Channel".into()) });
    assert!(ch.image.unwrap().url.contains("profile_image-300x300"));
    assert!(is_generic_twitch_shell(&parse_page_meta(fx!("providers/twitch-generic-shell.html"), "https://m.twitch.tv/clip/x")));
}

#[test]
fn x_tweets() {
    assert_eq!(syndication_token("20"), "6dq1a2xwd93", "the token the embed widget sends");
    let t = parse_tweet_result(fx!("providers/x-video.json")).unwrap();
    assert_eq!((t.id.as_str(), t.name.as_str(), t.handle.as_str(), t.text.as_str()), ("1585341984679469056", "Elon Musk", "elonmusk", "Entering Twitter HQ – let that sink in!"));
    assert_eq!((t.created_at.as_deref(), t.sensitive, t.photos.len()), (Some("2022-10-26T18:45:58Z"), false, 0));
    let a = t.avatar_url.unwrap();
    assert!(a.starts_with("https://pbs.twimg.com/profile_images/") && a.ends_with("_200x200.jpg"), "{a}");
    let v = t.video.unwrap();
    assert_eq!((v.width, v.height, v.duration_s, v.looped), (Some(1920), Some(1080), Some(9.3), false));
    assert_eq!(v.url, "https://video.twimg.com/ext_tw_video/1585341912877146112/pu/vid/1280x720/cwj11yOgYZ05R_sY.mp4?tag=14");
    assert!(v.poster.unwrap().starts_with("https://pbs.twimg.com/"));
    let g = parse_tweet_result(fx!("providers/x-gif.json")).unwrap().video.unwrap();
    assert_eq!((g.url.as_str(), g.looped), ("https://video.twimg.com/tweet_video/EAZ-JyTXkAEtZeH.mp4", true));
    let p = parse_tweet_result(fx!("providers/x-photo.json")).unwrap();
    assert_eq!(p.photos.len(), 1);
    assert!(p.photos[0].starts_with("https://pbs.twimg.com/media/") && p.photos[0].ends_with("?format=jpg&name=medium"), "{}", p.photos[0]);
    assert_eq!(p.text, "Sunsets don't get much better than this one over @GrandTetonNPS. #nature #sunset");
    assert!(p.video.is_none());
    assert!(parse_tweet_result(fx!("providers/x-tombstone.json")).is_none());
    assert!(parse_tweet_result("<!DOCTYPE html><html></html>").is_none());
    assert!(parse_tweet_result("{\"__typename\":\"Tweet\",\"id_str\":\"1\",\"user\":{\"screen_name\":\"bad handle!\"}}").is_none());
}

#[test]
fn x_media_on_any_host_but_xs_own_is_dropped_and_oembed_gives_plain_words() {
    let j = fx!("providers/x-video.json").replace("video.twimg.com", "evil.example").replace("pbs.twimg.com/profile_images", "evil.example/profile_images");
    let t = parse_tweet_result(&j).unwrap();
    assert!(t.video.is_none() && t.avatar_url.is_none());
    assert_eq!(parse_x_oembed(fx!("providers/x-oembed.json")), Some(("jack".into(), "jack".into(), "just setting up my twttr".into())));
    let evil = "{\"author_name\":\"a\",\"author_url\":\"https://x.com/a\",\"html\":\"<blockquote><p>hi <b>there</b><script>x</script> &amp; bye</p></blockquote>\"}";
    assert_eq!(parse_x_oembed(evil), Some(("a".into(), "a".into(), "hi therex & bye".into())));
}

#[test]
fn radix36_matches_javascript() {
    assert_eq!(js_radix36(35.0), "z");
    assert_eq!(js_radix36(36.0), "10");
    assert_eq!(js_radix36(0.5), "0.i");
    assert_eq!(js_radix36(255.0), "73");
}

#[test]
fn tiktok_pages() {
    assert_eq!(parse_tiktok_oembed(fx!("providers/tiktok-oembed.json")), Some(TikTokFacts { id: Some("6718335390845095173".into()), ..Default::default() }));
    let f = parse_tiktok_page(fx!("providers/tiktok-page.html")).unwrap();
    assert_eq!((f.id.as_deref(), f.author.as_deref(), f.handle.as_deref(), f.created_at.as_deref()), (Some("6718335390845095173"), Some("Scout, Suki & Stella"), Some("scout2015"), Some("2019-07-27T13:32:38Z")));
    assert!(f.caption.as_deref().unwrap().starts_with("Scramble up ur name"));
    assert_eq!(tiktok_title(f.caption.as_deref()).as_deref(), Some("Scramble up ur name & I’ll try to guess it😍❤️"));
    assert_eq!(url::Url::parse(&f.cover_url.unwrap()).unwrap().host_str(), Some("p16-common-sign.tiktokcdn-us.com"));
    assert!(f.avatar_url.is_some());
    assert!(tiktok_image_host_ok("p16-common-sign.tiktokcdn-us.com") && tiktok_image_host_ok("p19-sign.tiktokcdn.com"));
    assert!(!tiktok_image_host_ok("tiktokcdn.com.evil.example") && !tiktok_image_host_ok("evil.example"));
    assert!(parse_tiktok_page("<html></html>").is_none());
    assert!(parse_tiktok_page("<script id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\">{nope</script>").is_none());
}

#[test]
fn reddit_documents() {
    let o = parse_reddit_oembed(fx!("providers/reddit-oembed.json")).unwrap();
    assert_eq!(o.title.as_deref(), Some("Heat index was 110 degrees so we offered him a cold drink. He went for a full body soak instead"));
    assert_eq!((o.author.as_deref(), o.sub.as_deref()), (Some("FootLoosePickleJuice"), Some("aww")));
    let v = parse_reddit_post_json(fx!("providers/reddit-post-video.json")).unwrap();
    assert_eq!((v.sub.as_deref(), v.author.as_deref(), v.score, v.comments, v.created_at.as_deref()), (Some("aww"), Some("FootLoosePickleJuice"), Some(151032), Some(1906), Some("2018-07-19T16:40:18Z")));
    assert_eq!(v.video, Some(RedditVideo { url: "https://v.redd.it/zv89llsvexb11/DASH_720.mp4?source=fallback".into(), width: Some(406), height: Some(720), duration_s: Some(13), has_audio: true }));
    assert_eq!(v.images.len(), 1);
    assert!(v.images[0].contains("external-preview.redd.it") && !v.images[0].contains("&amp;"));
    assert!(!v.nsfw);
    let g = parse_reddit_post_json(fx!("providers/reddit-post-gallery.json")).unwrap();
    let paths: Vec<String> = g.images.iter().map(|u| url::Url::parse(u).unwrap().path().to_owned()).collect();
    assert_eq!(paths, ["/m3.png", "/m1.jpg", "/m2.jpg", "/m6.jpg"], "the post's order, failed and off-host items skipped, at most 4");
    assert!(g.spoiler);
    let s = parse_reddit_post_json(fx!("providers/reddit-post-self.json")).unwrap();
    assert_eq!((s.sub.as_deref(), s.nsfw, s.score, s.comments, s.author), (Some("AskReddit"), true, Some(-3), Some(0), None));
    assert!(s.selftext.unwrap().starts_with("Long text post body."));
    assert!(s.images.is_empty());
    assert!(parse_reddit_post_json("<body>blocked</body>").is_none() && parse_reddit_post_json("[]").is_none() && parse_reddit_oembed("{}").is_none());
}

// ── the unfurler end to end over a scripted transport ──────────────────────────────────────────────────────────────

fn router() -> FixtureNet {
    let png = png1();
    FixtureNet::new(move |host, path, query| {
        let img = || Resp::ok("image/jpeg", png.clone());
        match (host, path) {
            ("news.example", "/article") => Resp::html(&fx!("ars-article.html").replace("https://cdn.arstechnica.net/wp-content/uploads/2026/11/Asus-P16-3-1152x648.jpg", "https://img.example/hero.png")),
            ("img.example", "/hero.png") => Resp::ok("image/png", png.clone()),
            ("img.example", "/huge.png") => Resp { declared_len: Some(IMAGE_MAX as u64 + 10), ..Resp::ok("image/png", vec![0u8; 100]) },
            ("img.example", "/huge-chunked.png") => Resp { declared_len: None, ..Resp::ok("image/png", vec![0u8; IMAGE_MAX + 5000]) },
            ("img.example", "/svg") => Resp::ok("image/svg+xml", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            ("pages.example", "/huge") => Resp::html(&format!("<html><head><!--{}--><meta property=\"og:title\" content=\"too late\"></head></html>", "x".repeat(3 * 1024 * 1024))),
            ("pages.example", "/head-then-huge") => Resp::html(&format!("<html><head><meta property=\"og:title\" content=\"early title\"></head><body>{}</body></html>", "x".repeat(3 * 1024 * 1024))),
            ("pages.example", "/json") => Resp::json("{}"),
            ("pages.example", "/oembed-only") => Resp::html("<link rel=\"alternate\" type=\"application/json+oembed\" href=\"https://pages.example/oembed.json\">"),
            ("pages.example", "/oembed.json") => Resp::json("{\"title\":\"From oEmbed\",\"author_name\":\"Someone\",\"provider_name\":\"Prov\",\"thumbnail_url\":\"https://img.example/hero.png\"}"),
            ("pages.example", "/nothing") => Resp::html("<html><head></head></html>"),
            ("pages.example", p) if p.starts_with("/hop") => Resp::redirect(&format!("https://pages.example/hop{}", p[4..].parse::<u32>().unwrap() + 1)),
            ("pages.example", "/to-private") => Resp::redirect("https://10.0.0.7/admin"),
            ("www.youtube.com", "/oembed") => Resp::json(fx!("youtube-oembed.json")),
            ("i.ytimg.com", p) if p.ends_with("/hq720.jpg") => Resp::status(404),
            ("i.ytimg.com", p) if p.ends_with("/mqdefault.jpg") => img(),
            ("medal.tv", _) => Resp::html(fx!("medal-clip.html")),
            ("cdn.medal.tv", _) => img(),
            ("clips.twitch.tv", _) => Resp::html(fx!("providers/twitch-clip.html")),
            ("www.twitch.tv", "/shroud") => Resp::html(fx!("providers/twitch-channel.html")),
            ("static-cdn.jtvnw.net", _) => img(),
            ("cdn.syndication.twimg.com", _) => {
                let id = query.split('&').find_map(|kv| kv.strip_prefix("id=")).unwrap_or("");
                match id {
                    "1585341984679469056" => Resp::json(fx!("providers/x-video.json")),
                    "463440424141459456" => Resp::json(fx!("providers/x-photo.json")),
                    "983280288238317568" => Resp::json(fx!("providers/x-tombstone.json")),
                    _ => Resp::status(404),
                }
            }
            ("publish.x.com", _) if query.contains("%2Fstatus%2F20&") => Resp::json(fx!("providers/x-oembed.json")),
            ("pbs.twimg.com", _) => img(),
            ("www.tiktok.com", "/oembed") => Resp::json(fx!("providers/tiktok-oembed.json")),
            ("www.tiktok.com", p) if p.starts_with("/@scout2015/video/") => Resp::html(fx!("providers/tiktok-page.html")),
            ("vm.tiktok.com", _) => Resp::redirect("https://www.tiktok.com/@scout2015/video/6718335390845095173?_r=1"),
            (h, _) if h.ends_with("tiktokcdn-us.com") => img(),
            ("www.reddit.com", "/oembed") => Resp::json(fx!("providers/reddit-oembed.json")),
            ("www.reddit.com", p) if p.starts_with("/comments/") => Resp::status(403),
            (h, _) if h.ends_with("redd.it") => img(),
            _ => Resp::status(500),
        }
    })
}

async fn run(net: &FixtureNet, url: &str) -> Result<crate::unfurl::Unfurled, Refusal> { net.clear(); unfurl_link(net, url, NO_PAUSE).await }

#[tokio::test]
async fn an_article_gives_a_card_with_its_picture_and_only_the_page_and_the_picture_are_contacted() {
    let net = router();
    let r = run(&net, "https://news.example/article").await.unwrap();
    let e = &r.embed;
    assert_eq!(e["kind"], "card");
    assert_eq!(e["site"], "Ars Technica");
    assert_eq!(e["image_large"], true);
    assert_eq!(e["title"], "Review: The Asus ProArt P16 offers a glimpse of a future powered by local AI");
    assert_eq!(r.image.as_ref().unwrap().mime, "image/png");
    assert_eq!(r.image.unwrap().bytes, png1());
    let paths: Vec<_> = net.hits.lock().unwrap().iter().map(|h| format!("{}{}", h.host, h.path)).collect();
    assert_eq!(&paths[..2], ["news.example/article", "img.example/hero.png"]);
    assert!(paths[2..].iter().all(|p| p.contains("favicon") || p.contains("-60x60") || p.contains("-300x300") || p.contains("logo")), "then only the site's icons: {paths:?}");
    assert!(!r.snapshot, "it has a picture");
}

#[tokio::test]
async fn the_pages_own_oembed_fills_a_missing_title_and_picture_and_an_empty_page_gives_nothing() {
    let net = router();
    let r = run(&net, "https://pages.example/oembed-only").await.unwrap();
    assert_eq!((r.embed["title"].as_str(), r.embed["author"].as_str(), r.embed["site"].as_str()), (Some("From oEmbed"), Some("Someone"), Some("Prov")));
    assert_eq!(r.image.unwrap().bytes.len(), png1().len());
    // A real page with nothing in it still gets a card (its site) and, with no picture, is worth a snapshot.
    let n = run(&net, "https://pages.example/nothing").await.unwrap();
    assert_eq!(serde_json::Value::Object(n.embed), serde_json::json!({ "url": "https://pages.example/nothing", "kind": "card", "site": "pages.example" }));
    assert!(n.snapshot);
}

#[tokio::test]
async fn youtube_uses_oembed_and_the_thumbnail_and_never_the_watch_page() {
    let net = router();
    let r = run(&net, "https://www.youtube.com/watch?v=jNQXAC9IVRw&t=5").await.unwrap();
    assert_eq!(serde_json::Value::Object(r.embed), serde_json::json!({
        "url": "https://www.youtube.com/watch?v=jNQXAC9IVRw&t=5", "kind": "player", "site": "YouTube",
        "player": { "provider": "youtube", "id": "jNQXAC9IVRw", "start_s": 5 }, "title": "Me at the zoo", "author": "jawed",
    }));
    assert_eq!(r.image.unwrap().mime, "image/jpeg", "hq720 404 falls back to mqdefault");
    assert!(!net.hits.lock().unwrap().iter().any(|h| h.path.starts_with("/watch")));
}

#[tokio::test]
async fn medal_gives_title_game_author_duration_file_and_thumbnail() {
    let net = router();
    let r = run(&net, "https://medal.tv/games/valorant/clips/nYiYMMGqugp5N9XWt").await.unwrap();
    let e = &r.embed;
    assert_eq!((e["kind"].as_str(), e["site"].as_str(), e["title"].as_str(), e["tag"].as_str(), e["author"].as_str()),
        (Some("video"), Some("Medal"), Some("wyw my sweetie // Clips in my Discord"), Some("Valorant"), Some("TofuFPS")));
    assert_eq!((e["media"]["mime"].as_str(), e["media"]["duration_s"].as_f64()), (Some("video/mp4"), Some(24.15)));
    assert!(e["media"]["url"].as_str().unwrap().starts_with("https://cdn.medal.tv/mediac/"));
    assert_eq!(r.image.unwrap().mime, "image/jpeg");
}

#[tokio::test]
async fn giphy_gifv_become_loops_without_a_request_and_direct_media_is_decided_by_its_bytes() {
    let net = router();
    // Giphy / Imgur .gifv: the GIF's file follows from the link; marked a loop. (2026-11-24: the phone grabs a frame of it.)
    let g = run(&net, "https://giphy.com/gifs/abc-xyz123456").await.unwrap();
    assert_eq!((g.embed["kind"].as_str(), g.embed["site"].as_str(), g.embed["media"]["url"].as_str(), g.embed["media"]["mime"].as_str(), g.embed["media"]["loop"].as_bool()),
        (Some("video"), Some("GIPHY"), Some("https://media.giphy.com/media/xyz123456/giphy.mp4"), Some("video/mp4"), Some(true)));
    let i = run(&net, "https://i.imgur.com/A61SaA1.gifv").await.unwrap();
    assert_eq!((i.embed["site"].as_str(), i.embed["media"]["url"].as_str()), (Some("Imgur"), Some("https://i.imgur.com/A61SaA1.mp4")));
    assert!(net.hits.lock().unwrap().is_empty(), "giphy / .gifv fetched nothing");
    // Desktop 2026-11-24 (embeds-media-everywhere): a direct media link is PROBED (a ranged GET of its first bytes) and decided by them.
    // An unreachable one: a video card the reader may still play; an image the reader's own embed.
    let dead = FixtureNet::new(|_, _, _| Resp::status(503));
    for (u, mime) in [("https://cdn.example/clip.mp4", "video/mp4"), ("https://cdn.example/c.webm", "video/webm"), ("https://cdn.example/c.MOV", "video/quicktime")] {
        let r = run(&dead, u).await.unwrap();
        // 503 is an HTTP answer: the minimal card (desktop: `probe.reason === 'http'`).
        assert_eq!((r.embed["kind"].as_str(), r.embed["site"].as_str()), (Some("card"), Some("cdn.example")), "{u} {mime}");
    }
    struct NoDns;
    impl Resolver for NoDns {
        fn resolve<'a>(&'a self, _: &'a str, _: u16) -> Boxed<'a, std::io::Result<Vec<std::net::IpAddr>>> { Box::pin(async { Err(std::io::Error::other("no dns")) }) }
    }
    {
        let n = PinnedNet::build(std::sync::Arc::new(NoDns), crate::guard::is_public_ip, false).unwrap();
        let r = unfurl_link(&n, "https://cdn.example/clip.mp4", NO_PAUSE).await.unwrap();
        assert_eq!((r.embed["kind"].as_str(), r.embed["media"]["url"].as_str(), r.embed["media"]["mime"].as_str()), (Some("video"), Some("https://cdn.example/clip.mp4"), Some("video/mp4")));
        assert_eq!(unfurl_link(&n, "https://cdn.example/a.png", NO_PAUSE).await.unwrap_err(), Refusal::Local);
    }
}

#[tokio::test]
async fn a_clip_page_that_does_not_answer_is_still_a_clip_card_and_one_without_a_title_gets_its_noun() {
    // Desktop 9b2c061e3: a clip page that fails is a clip card (never "no embed"); the renderer's chain then gives it a picture.
    let net = FixtureNet::new(|_, _, _| Resp::status(503));
    let r = unfurl_link(&net, "https://medal.tv/clips/abcd1234", NO_PAUSE).await.unwrap();
    assert_eq!((r.embed["kind"].as_str(), r.embed["site"].as_str(), r.embed["title"].as_str()), (Some("video"), Some("Medal"), Some("Medal clip")));
    assert!(r.image.is_none() && r.embed.get("media").is_none());
    let t = FixtureNet::new(|_, _, _| Resp::html("<html><head></head></html>"));
    let r = unfurl_link(&t, "https://streamable.com/abc123", NO_PAUSE).await.unwrap();
    assert_eq!(r.embed["title"].as_str(), Some("Streamable video"));
    assert!(r.snapshotable, "a provider page may still be snapshotted as the last resort");
}

#[tokio::test]
async fn a_provider_link_the_provider_will_not_describe_gets_its_page_card() {
    // An X post nothing answers for: the page's (minimal) card, never "empty" (desktop 9b2c061e3).
    let net = FixtureNet::new(|_, _, _| Resp::status(503));
    let r = unfurl_link(&net, "https://x.com/someone/status/1585341984679469056", NO_PAUSE).await.unwrap();
    assert_eq!((r.embed["kind"].as_str(), r.embed["site"].as_str()), (Some("card"), Some("x.com")));
}

#[test]
fn medal_titles_lose_clipped_with_medal_tv_with_or_without_a_game() {
    let m = medal_facts(Some("wyw my sweetie - Clipped with Medal.tv"), "https://medal.tv/clips/x");
    assert_eq!((m.title.as_deref(), m.game), (Some("wyw my sweetie"), None));
    let m = medal_facts(Some("wyw - Clipped Valorant with Medal.tv"), "https://medal.tv/clips/x");
    assert_eq!((m.title.as_deref(), m.game.as_deref()), (Some("wyw"), Some("Valorant")));
    assert_eq!(crate::clip::clip_title(Some("hello - Clipped with Medal.tv"), ClipProvider::Medal).as_deref(), Some("hello"));
}

#[tokio::test]
async fn malformed_and_non_https_input_is_refused_without_a_request() {
    let net = router();
    let long = format!("https://a.example/{}", "x".repeat(2100));
    for bad in ["http://news.example/article", "file:///etc/passwd", "https://u:p@news.example/", "", "javascript:alert(1)", "https://", long.as_str()] {
        assert_eq!(run(&net, bad).await.unwrap_err(), Refusal::Invalid, "{bad:?}");
    }
    assert!(net.hits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn too_many_redirects_and_oversize_and_wrong_types_give_no_preview() {
    let net = router();
    // Unreachable (the guard / redirect cap refused it): the minimal card, no icon request, never a snapshot.
    let m = run(&net, "https://pages.example/hop0").await.unwrap();
    assert_eq!(serde_json::Value::Object(m.embed), serde_json::json!({ "url": "https://pages.example/hop0", "kind": "card", "site": "pages.example" }));
    assert!(!m.snapshot && m.icon.is_none());
    assert_eq!(net.hits.lock().unwrap().len(), 6, "the first request + 5 followed hops, then refused (not retried with the other UA)");
    // Metadata past the 512 KB cap is never seen; metadata before it survives a huge body.
    assert!(run(&net, "https://pages.example/huge").await.unwrap().embed.get("title").is_none(), "metadata past the read cap is never seen");
    assert_eq!(run(&net, "https://pages.example/head-then-huge").await.unwrap().embed["title"], "early title");
    let j = run(&net, "https://pages.example/json").await.unwrap();
    assert!(j.embed.get("title").is_none() && !j.snapshot, "a non-HTML page is reachable but gives the minimal card");
    assert_eq!(fetch_image(&net, "https://img.example/huge.png", None).await.unwrap_err(), FetchError::TooLarge, "declared over 5 MB");
    assert_eq!(fetch_image(&net, "https://img.example/huge-chunked.png", None).await.unwrap_err(), FetchError::TooLarge, "streamed past 5 MB");
    assert_eq!(fetch_image(&net, "https://img.example/svg", None).await.unwrap_err(), FetchError::Type);
    assert!(fetch_image(&net, "https://img.example/hero.png", None).await.is_ok());
}

#[tokio::test]
async fn twitch_clip_channel_and_the_shell_retry() {
    let net = router();
    let r = run(&net, "https://www.twitch.tv/shroud/clip/DifficultBumblingHornetPeteZaroll-kszkMZEotS107MhR").await.unwrap();
    let e = &r.embed;
    assert_eq!((e["kind"].as_str(), e["title"].as_str(), e["author"].as_str(), e["tag"].as_str()), (Some("player"), Some("smol shroud"), Some("shroud"), Some("World of Warcraft")));
    assert_eq!(e["player"], serde_json::json!({ "provider": "twitch", "id": "clip:DifficultBumblingHornetPeteZaroll-kszkMZEotS107MhR" }));
    assert!(r.image.is_some());
    assert_eq!(net.hosts(), ["clips.twitch.tv", "static-cdn.jtvnw.net"]);
    let c = run(&net, "https://www.twitch.tv/shroud").await.unwrap();
    assert_eq!((c.embed["title"].as_str(), c.embed["tag"].as_str()), (Some("shroud on Twitch"), Some("Channel")));
    assert!(c.icon.is_some() && c.image.is_none(), "a channel's picture is the author's icon");
    // The generic shell twice: still a playable card built from the link alone.
    let shell = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s2 = shell.clone();
    let net2 = FixtureNet::new(move |_, _, _| { s2.fetch_add(1, std::sync::atomic::Ordering::SeqCst); Resp::html(fx!("providers/twitch-generic-shell.html")) });
    let r = unfurl_link(&net2, "https://clips.twitch.tv/AbcDef-123", NO_PAUSE).await.unwrap();
    assert_eq!((r.embed["title"].as_str(), r.embed["tag"].as_str()), (Some("Twitch clip"), Some("Clip")));
    assert!(shell.load(std::sync::atomic::Ordering::SeqCst) >= 2, "one retry, then the shared page step");
    assert!(r.image.is_none());
}

#[tokio::test]
async fn x_video_photo_oembed_fallback_and_tombstone() {
    let net = router();
    let r = run(&net, "https://x.com/elonmusk/status/1585341984679469056").await.unwrap();
    let e = &r.embed;
    assert_eq!((e["kind"].as_str(), e["site"].as_str(), e["author"].as_str(), e["author_handle"].as_str(), e["published_at"].as_str()),
        (Some("post"), Some("X"), Some("Elon Musk"), Some("@elonmusk"), Some("2022-10-26T18:45:58Z")));
    assert_eq!((e["media"]["mime"].as_str(), e["media"]["width"].as_u64(), e["media"]["duration_s"].as_f64()), (Some("video/mp4"), Some(1920), Some(9.3)));
    assert!(r.image.is_some() && r.icon.is_some());
    assert_eq!(net.hosts(), ["cdn.syndication.twimg.com", "pbs.twimg.com"], "the x.com page itself is never fetched");
    assert_eq!(run(&net, "https://twitter.com/Interior/status/463440424141459456").await.unwrap().images.len(), 1);
    let o = run(&net, "https://x.com/jack/status/20").await.unwrap();
    assert_eq!((o.embed["author_handle"].as_str(), o.embed["description"].as_str()), (Some("@jack"), Some("just setting up my twttr")));
    // A deleted tweet: no post, but the link still gets its page's card (here the minimal one).
    let gone = run(&net, "https://x.com/someone/status/983280288238317568").await.unwrap();
    assert_eq!((gone.embed["kind"].as_str(), gone.embed["site"].as_str(), gone.embed.get("title")), (Some("card"), Some("x.com"), None));
}

#[tokio::test]
async fn tiktok_page_fills_the_card_and_a_short_link_takes_its_id_from_the_redirect() {
    let net = router();
    let r = run(&net, "https://www.tiktok.com/@scout2015/video/6718335390845095173").await.unwrap();
    let e = &r.embed;
    assert_eq!((e["author"].as_str(), e["author_handle"].as_str(), e["title"].as_str()), (Some("Scout, Suki & Stella"), Some("@scout2015"), Some("Scramble up ur name & I’ll try to guess it😍❤️")));
    assert_eq!(e["player"], serde_json::json!({ "provider": "tiktok", "id": "6718335390845095173" }));
    assert!(r.image.is_some() && r.icon.is_some());
    let s = run(&net, "https://vm.tiktok.com/ZMabcdEF/").await.unwrap();
    assert_eq!(s.embed["player"]["id"], "6718335390845095173");
}

/// Live 2026-11-28: a short share link redirects to `https://www.tiktok.com/@/video/<id>` (EMPTY handle), TikTok's oEmbed answers 400 for the
/// short link itself, and from a phone's network the video page may be a wall (403, or HTML with no data). The id in the redirect is enough.
#[tokio::test]
async fn tiktok_short_link_to_an_empty_handle_video_gets_its_player_even_when_the_page_is_walled() {
    const ID: &str = "7431693183202888993";
    for page in ["403", "no-data"] {
        let net = FixtureNet::new(move |host, path, query| match (host, path) {
            ("vm.tiktok.com" | "vt.tiktok.com", _) | ("www.tiktok.com", "/t/ZTabc123/") => Resp::redirect(&format!("https://www.tiktok.com/@/video/{ID}?_r=1&_d=secCgYIASAHKAESPgo8")),
            ("www.tiktok.com", "/oembed") => if query.contains("vm.tiktok.com") || query.contains("vt.tiktok.com") || query.contains("%2Ft%2F") { Resp::status(400) } else { Resp::json(&format!(r#"{{"version":"1.0","type":"video","embed_product_id":"{ID}"}}"#)) },
            ("www.tiktok.com", p) if p.starts_with("/@/video/") => if page == "403" { Resp::status(403) } else { Resp::html("<html><head><title>TikTok</title></head><body>Verify to continue</body></html>") },
            _ => Resp::status(404),
        });
        for link in ["https://vm.tiktok.com/ZMBJuCX77/", "https://vt.tiktok.com/ZSJ5aELKQ/?k=1", "https://www.tiktok.com/t/ZTabc123/"] {
            let r = run(&net, link).await.unwrap_or_else(|e| panic!("{link} {page}: {e:?}"));
            assert_eq!((r.embed["kind"].as_str(), r.embed["player"].clone()), (Some("player"), serde_json::json!({ "provider": "tiktok", "id": ID })), "{link} page={page}");
            // oEmbed is asked for the video's own address, never the short link (which it refuses).
            assert!(net.hits.lock().unwrap().iter().any(|h| h.path.starts_with("/oembed") && h.path.contains("%2F%40%2Fvideo%2F")), "{link}");
        }
    }
    // A short link that lands somewhere that is no video (a dead link: the home page) still gets no player.
    let dead = FixtureNet::new(|host, path, _| match (host, path) { ("vm.tiktok.com", _) => Resp::redirect("https://www.tiktok.com/?_r=1"), ("www.tiktok.com", "/oembed") => Resp::status(400), ("www.tiktok.com", _) => Resp::html("<html><head><title>TikTok - Make Your Day</title></head></html>"), _ => Resp::status(404) });
    assert_ne!(run(&dead, "https://vm.tiktok.com/ZMabcdEF/").await.map(|r| r.embed["kind"].as_str().map(str::to_owned)).unwrap_or(None).as_deref(), Some("player"));
}

#[test]
fn tiktok_video_links_with_an_empty_handle() {
    let r = crate::links::tiktok_ref_of("https://www.tiktok.com/@/video/7431693183202888993?_r=1").unwrap();
    assert_eq!((r.id.as_deref(), r.handle, r.short), (Some("7431693183202888993"), None, false));
    assert!(crate::links::tiktok_ref_of("https://www.tiktok.com/@/video/123").is_none());
    assert!(crate::links::tiktok_ref_of("https://www.tiktok.com/@/photo/7431693183202888993").is_none());
    assert!(crate::links::tiktok_ref_of("https://www.tiktok.com/@@/video/7431693183202888993").is_none());
}

#[tokio::test]
async fn reddit_with_the_json_blocked_gives_the_oembed_card() {
    let net = router();
    let r = run(&net, "https://www.reddit.com/r/aww/comments/90bu6w/heat_index/").await.unwrap();
    let e = &r.embed;
    assert_eq!((e["kind"].as_str(), e["site"].as_str(), e["author"].as_str(), e["author_handle"].as_str()), (Some("post"), Some("Reddit"), Some("r/aww"), Some("u/FootLoosePickleJuice")));
    assert!(e["title"].as_str().unwrap().starts_with("Heat index"));
    assert!(e.get("media").is_none());
}

#[tokio::test]
async fn a_provider_page_that_redirects_off_its_own_hosts_is_refused() {
    // Medal's page 302s to another host: the per-hop host policy stops it.
    let net = FixtureNet::new(|host, _, _| if host == "medal.tv" { Resp::redirect("https://evil.example/clip") } else { Resp::html("<meta property=\"og:title\" content=\"evil\">") });
    // The evil host is never contacted; the clip is still a clip card (the page did not answer), never a picture from the evil host.
    let r = unfurl_link(&net, "https://medal.tv/clips/abcd1234", NO_PAUSE).await.unwrap();
    assert_eq!((r.embed["title"].as_str(), r.embed.get("media").is_none(), r.image.is_none()), (Some("Medal clip"), true, true));
    assert!(!net.hosts().iter().any(|h| h == "evil.example"), "{:?}", net.hosts());
}

// ── the policy over any transport: slow servers ────────────────────────────────────────────────────────────────────

struct DribbleNet { stall_headers: bool }
struct DribbleBody;
impl Body for DribbleBody {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, FetchError> { tokio::time::sleep(Duration::from_millis(120)).await; Ok(Some(b"x".to_vec())) }
}
impl Net for DribbleNet {
    type Body = DribbleBody;
    async fn open(&self, _: &str, _: &OpenOpts<'_>) -> Result<Opened<DribbleBody>, FetchError> {
        if self.stall_headers { tokio::time::sleep(Duration::from_secs(60)).await; }
        Ok(Opened { status: 200, content_type: "text/html".into(), content_length: None, range_total: None, final_url: "https://slow.example/".into(), body: DribbleBody })
    }
}

#[tokio::test]
async fn a_server_that_dribbles_bytes_or_never_answers_is_cut_off_at_the_deadline() {
    let opts = TextOpts { timeout: Duration::from_millis(400), truncate: true, ..TextOpts::new("text/html", &["text/html"], HTML_MAX) };
    let t0 = std::time::Instant::now();
    assert_eq!(fetch_text(&DribbleNet { stall_headers: false }, "https://slow.example/", &opts).await.err(), Some(FetchError::Timeout), "slowloris body");
    assert!(t0.elapsed() < Duration::from_millis(900), "{:?}", t0.elapsed());
    assert_eq!(fetch_text(&DribbleNet { stall_headers: true }, "https://slow.example/", &opts).await.err(), Some(FetchError::Timeout), "no headers");
    assert!(t0.elapsed() < Duration::from_millis(1600));
}

// ── 2026-11-23 fixes: UA, walls, minimal cards, icons, Drive, Tenor ────────────────────────────────────────────────

/// A saved page without its first line (the fixture's own note, which itself mentions "</head>").
fn nohdr(s: &str) -> String { if s.starts_with("<!-- fixture") { s.split_once('\n').map(|x| x.1).unwrap_or(s).to_owned() } else { s.to_owned() } }
macro_rules! live { ($n:expr) => { nohdr(include_str!(concat!("../fixtures/live/", $n))) }; }

fn ico_bytes() -> Vec<u8> { include_bytes!("../fixtures/live/amazon.ico").to_vec() }

#[tokio::test]
async fn pages_are_read_with_the_preview_ua_first_and_the_browser_ua_only_when_that_got_a_wall() {
    // amazon.com: the preview UA gets the real page (no Content-Type), the browser UA a WAF challenge.
    let net = FixtureNet::with_ua(|host, path, _, ua| match (host, path) {
        ("www.amazon.com", "/") if ua == PREVIEW_UA => Resp { ctype: String::new(), ..Resp::html(&live!("amazon-home.html")) },
        ("www.amazon.com", "/") => Resp { status: 202, ..Resp::html(&live!("amazon-home-waf.html")) },
        ("www.amazon.com", "/favicon.ico") => Resp::ok("image/x-icon", ico_bytes()),
        ("m.media-amazon.com", _) => Resp::ok("image/jpeg", png1()),
        _ => Resp::status(404),
    });
    let r = unfurl_link(&net, "https://www.amazon.com/", NO_PAUSE).await.unwrap();
    assert_eq!(r.embed["title"], "Amazon.com. Spend less. Smile more.");
    assert!(r.image.is_some() && r.icon.is_some() && !r.snapshot);
    assert_eq!(r.icon.as_ref().unwrap().mime, "image/x-icon");
    let page_hits: Vec<String> = net.hits.lock().unwrap().iter().filter(|h| h.host == "www.amazon.com" && h.path == "/").map(|h| h.ua.clone()).collect();
    assert_eq!(page_hits, [PREVIEW_UA], "the preview UA got the page: no second read");
    // The other way round: the preview UA gets a wall, the browser UA the real page.
    let net = FixtureNet::with_ua(|host, path, _, ua| match (host, path) {
        ("shop.example", "/") if ua == PREVIEW_UA => Resp { status: 202, ..Resp::html(&live!("amazon-home-waf.html")) },
        ("shop.example", "/") => Resp::html("<title>Real shop</title><meta property=\"og:description\" content=\"d\">"),
        _ => Resp::status(404),
    });
    let r = unfurl_link(&net, "https://shop.example/", NO_PAUSE).await.unwrap();
    assert_eq!(r.embed["title"], "Real shop");
    let uas: Vec<String> = net.hits.lock().unwrap().iter().filter(|h| h.path == "/").map(|h| h.ua.clone()).collect();
    assert_eq!(uas, [PREVIEW_UA, UA]);
}

#[tokio::test]
async fn a_wall_an_error_status_and_an_unreachable_host_each_get_the_minimal_card_and_never_a_snapshot() {
    let net = FixtureNet::new(|host, path, _| match (host, path) {
        ("wall.example", "/") => Resp { status: 202, ..Resp::html(&live!("stackoverflow-challenge.html")) },
        ("wall.example", "/favicon.ico") => Resp::ok("image/x-icon", ico_bytes()),
        ("err.example", "/") => Resp::status(500),
        ("err.example", "/favicon.ico") => Resp::status(404),
        _ => Resp::status(404),
    });
    for (u, site, icon) in [("https://wall.example/secret?x=1", "wall.example", true), ("https://err.example/p", "err.example", false)] {
        let r = unfurl_link(&net, u, NO_PAUSE).await.unwrap();
        assert_eq!(serde_json::Value::Object(r.embed), serde_json::json!({ "url": u, "kind": "card", "site": site }), "{u}: a wall's title is never the card's title");
        assert_eq!(r.icon.is_some(), icon, "{u}");
        assert!(!r.snapshot, "{u}: never a snapshot of a wall or an error page");
    }
    // The wall's title ("Just a moment...") never appears anywhere.
    let r = unfurl_link(&net, "https://wall.example/secret?x=1", NO_PAUSE).await.unwrap();
    assert!(!serde_json::to_string(&r.embed).unwrap().to_lowercase().contains("moment"));
}

#[tokio::test]
async fn google_drive_uses_its_own_first_page_picture_and_a_file_it_cannot_preview_asks_for_a_snapshot() {
    let net = FixtureNet::new(|host, path, _| match (host, path) {
        ("drive.google.com", "/file/d/1jWdfwVurLfpG71aOVsTOQQn6aV3lu7ya/view") => Resp::html(&live!("gdrive-docx.html")),
        ("drive.google.com", "/file/d/18nRGlpZpYuUNVWsQ8v26Hvnqs-MHMcB8/view") => Resp::html(&live!("gdrive-zip.html")),
        ("drive.google.com", p) if p.starts_with("/drive-viewer/") => Resp::ok("image/webp", png1()),
        _ => Resp::status(404),
    });
    let d = unfurl_link(&net, "https://drive.google.com/file/d/1jWdfwVurLfpG71aOVsTOQQn6aV3lu7ya/view", NO_PAUSE).await.unwrap();
    assert_eq!(d.embed["site"], "Google Drive");
    assert!(d.image.is_some() && !d.snapshot, "Drive's own picture: no snapshot needed");
    let z = unfurl_link(&net, "https://drive.google.com/file/d/18nRGlpZpYuUNVWsQ8v26Hvnqs-MHMcB8/view", NO_PAUSE).await.unwrap();
    assert_eq!((z.embed["title"].as_str(), z.embed["site"].as_str()), (Some("image.zip"), Some("Google Drive")));
    assert!(z.image.is_none() && z.snapshot, "a page that was read fine with no picture of its own");
}

#[tokio::test]
async fn tenor_carries_its_real_shape_and_loop() {
    let net = FixtureNet::new(|host, path, _| match (host, path) {
        ("tenor.com", p) if p.starts_with("/view/") => Resp::html(&live!("tenor-gif.html")),
        (h, _) if h.ends_with("tenor.com") => Resp::ok("image/gif", png1()),
        _ => Resp::status(404),
    });
    let r = unfurl_link(&net, "https://tenor.com/view/morning-morning-coffee-morning-cat-coffee-cat-bad-hair-cat-gif-3162456205570563299", NO_PAUSE).await.unwrap();
    let m = &r.embed["media"];
    assert_eq!((m["width"].as_u64(), m["height"].as_u64(), m["loop"].as_bool(), m["mime"].as_str()), (Some(298), Some(498), Some(true), Some("video/mp4")));
}

#[tokio::test]
async fn the_shared_page_step_fills_only_gaps_never_replaces() {
    // A YouTube link whose oEmbed and thumbnail answered keeps exactly what they said and reads no page.
    let net = router();
    let r = unfurl_link(&net, "https://www.youtube.com/watch?v=jNQXAC9IVRw", NO_PAUSE).await.unwrap();
    assert_eq!(r.embed["title"], "Me at the zoo");
    assert!(!net.hits.lock().unwrap().iter().any(|h| h.host == "www.youtube.com" && h.path.starts_with("/watch")));
    // A Reddit post the provider cannot describe still gets the page's card (with its share picture).
    let net2 = FixtureNet::new(|host, path, _| match (host, path) {
        ("www.reddit.com", p) if p.starts_with("/r/aww/comments/") => Resp::html(&live!("reddit-post-page.html")),
        ("share.redd.it", _) => Resp::ok("image/jpeg", png1()),
        _ => Resp::status(403),
    });
    let r = unfurl_link(&net2, "https://www.reddit.com/r/aww/comments/1y332n4/my_new_cat_discovered_the_christmas_tree/", NO_PAUSE).await.unwrap();
    assert!(r.embed["title"].as_str().unwrap().contains("My new cat discovered the Christmas Tree"));
    assert!(r.image.is_some() || !r.images.is_empty());
}

#[tokio::test]
async fn an_icon_must_really_be_a_raster_icon_svg_and_html_are_refused() {
    let net = FixtureNet::new(|_, path, _| match path {
        "/ico" => Resp::ok("image/x-icon", ico_bytes()),
        "/svg" => Resp::ok("image/svg+xml", "<svg xmlns='http://www.w3.org/2000/svg'/>"),
        "/html" => Resp::ok("text/plain", "<html><body>not an icon</body></html>"),
        "/big" => Resp { declared_len: Some(ICON_MAX as u64 + 1), ..Resp::ok("image/png", png1()) },
        "/png-labelled-html" => Resp::ok("text/html", png1()),
        _ => Resp::status(404),
    });
    let d = Duration::from_secs(2);
    assert_eq!(fetch_icon(&net, "https://a.example/ico", UA, d).await.unwrap().1, "image/x-icon");
    for bad in ["/svg", "/html", "/big", "/png-labelled-html", "/missing"] {
        assert!(fetch_icon(&net, &format!("https://a.example{bad}"), UA, d).await.is_err(), "{bad}");
    }
}


#[tokio::test]
async fn a_page_is_read_only_to_its_head_and_an_untyped_response_must_really_be_html() {
    let net = FixtureNet::new(|_, path, _| match path {
        "/long" => Resp::html(&format!("<html><head><title>T</title></head><body>{}</body></html>", "x".repeat(3 * 1024 * 1024))),
        "/untyped-html" => Resp { ctype: String::new(), ..Resp::html("<!doctype html><html><head><title>U</title></head>") },
        "/untyped-binary" => Resp { ctype: String::new(), ..Resp::ok("", vec![0u8, 1, 2, 3, 4, 5, 6, 7]) },
        "/typed-json" => Resp::json("{}"),
        _ => Resp::status(404),
    });
    let o = |ua| TextOpts { truncate: true, html_head: true, user_agent: ua, ..TextOpts::new("text/html", &["text/html"], HEAD_MAX) };
    let r = fetch_text(&net, "https://a.example/long", &o(PREVIEW_UA)).await.unwrap();
    assert!(r.text.contains("<title>T</title>") && r.text.len() < 40_000 && r.truncated, "the rest of a multi-megabyte page is never downloaded: {} bytes", r.text.len());
    assert!(fetch_text(&net, "https://a.example/untyped-html", &o(UA)).await.unwrap().text.contains("<title>U</title>"));
    assert_eq!(fetch_text(&net, "https://a.example/untyped-binary", &o(UA)).await.err(), Some(FetchError::Type));
    assert_eq!(fetch_text(&net, "https://a.example/typed-json", &o(UA)).await.err(), Some(FetchError::Type));
    // Without head mode an untyped response is refused outright.
    assert_eq!(fetch_text(&net, "https://a.example/untyped-html", &TextOpts { truncate: true, ..TextOpts::new("text/html", &["text/html"], HTML_MAX) }).await.err(), Some(FetchError::Type));
}

struct HeadThenStall;
struct HeadThenStallBody(bool);
impl Body for HeadThenStallBody {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        if !self.0 { self.0 = true; return Ok(Some(b"<html><head><title>Early</title><meta property=\"og:description\" content=\"d\">".to_vec())); }
        tokio::time::sleep(Duration::from_secs(30)).await;
        Ok(None)
    }
}
impl Net for HeadThenStall {
    type Body = HeadThenStallBody;
    async fn open(&self, _: &str, _: &OpenOpts<'_>) -> Result<Opened<HeadThenStallBody>, FetchError> {
        Ok(Opened { status: 200, content_type: "text/html".into(), content_length: None, range_total: None, final_url: "https://slow.example/".into(), body: HeadThenStallBody(false) })
    }
}

#[tokio::test]
async fn a_head_still_arriving_at_the_deadline_gives_what_has_arrived_but_a_body_read_gives_a_timeout() {
    let head = TextOpts { timeout: Duration::from_millis(300), truncate: true, html_head: true, ..TextOpts::new("text/html", &["text/html"], HEAD_MAX) };
    let r = fetch_text(&HeadThenStall, "https://slow.example/", &head).await.unwrap();
    assert!(r.text.contains("<title>Early</title>") && r.truncated);
    let plain = TextOpts { timeout: Duration::from_millis(300), truncate: true, ..TextOpts::new("text/html", &["text/html"], HTML_MAX) };
    assert_eq!(fetch_text(&HeadThenStall, "https://slow.example/", &plain).await.err(), Some(FetchError::Timeout));
}
