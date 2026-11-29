//! Ports of desktop `parse-page.live.test.ts`: page heads saved LIVE on 2026-11-23 (`fixtures/live/`, the first line of each says the URL, UA and
//! status). The parser must give every real page a sensible card, never take a bot wall for a page, and find each site's icon.
use crate::clip::parse_clip_page;
use crate::html::*;
use crate::links::ClipProvider;
use crate::social::{parse_reddit_post_json, parse_reddit_oembed};

macro_rules! fx { ($n:expr) => { include_str!(concat!("../fixtures/live/", $n)) }; }

struct P { html: &'static str, meta: PageMeta, wall: bool, icons: Vec<String> }

fn page(html: &'static str, url: &str) -> P {
    let mut meta = parse_page_meta(html, url);
    if meta.image.is_none() { meta.image = body_picture(html, url); }
    P { html, wall: is_bot_wall(html, &meta), icons: icon_candidates(html, url).into_iter().map(|c| c.url).collect(), meta }
}

#[test]
fn amazon_home_and_a_product_page() {
    let p = page(fx!("amazon-home.html"), "https://www.amazon.com/");
    assert!(!p.wall);
    assert_eq!(p.meta.title.as_deref(), Some("Amazon.com. Spend less. Smile more."));
    assert!(p.meta.description.as_deref().unwrap().starts_with("Free shipping on millions of items"));
    assert!(p.meta.image.as_ref().unwrap().url.starts_with("https://m.media-amazon.com/images/"));
    assert_eq!(p.icons, ["https://www.amazon.com/favicon.ico"]);
    let url = "https://www.amazon.com/dp/B0D1XD1ZV3";
    assert!(body_picture_stop(url).is_some() && body_picture_stop("https://www.amazon.com/").is_none());
    let pp = page(fx!("amazon-product.html"), url);
    assert!(!pp.wall);
    assert!(pp.meta.title.as_deref().unwrap().starts_with("Amazon.com: Apple AirPods Pro 2"));
    assert_eq!(pp.meta.image.unwrap().url, "https://m.media-amazon.com/images/I/61SUj2aKoEL._AC_SL1500_.jpg");
    assert!(body_picture(fx!("amazon-product.html"), "https://www.amazon.com.evil.example/dp/B0D1XD1ZV3").is_none(), "a lookalike host is not Amazon");
}

#[test]
fn nytimes_wikipedia_github_bbc_icons_best_first() {
    let n = page(fx!("nytimes-home.html"), "https://www.nytimes.com/");
    assert!(!n.wall);
    assert_eq!((n.meta.site.as_deref(), n.meta.title.as_deref()), (Some("The New York Times"), Some("The New York Times - Breaking News, US News, World News and Videos")));
    assert!(!n.icons.iter().any(|u| u.ends_with(".svg")), "the SVG icon is skipped");
    assert!(n.icons[0].starts_with("https://static01.nyt.com/") && n.icons[0].ends_with(".png"), "{}", n.icons[0]);
    assert!(n.icons.contains(&"https://static01.nyt.com/vi-assets/static-assets/assets/favicon-NXM0N6-N.ico".to_owned()));
    let w = page(fx!("wikipedia-cat.html"), "https://en.wikipedia.org/wiki/Cat");
    assert_eq!(w.meta.title.as_deref(), Some("Cat - Wikipedia"));
    assert_eq!(w.icons[0], "https://en.wikipedia.org/static/apple-touch/wikipedia.png");
    assert!(w.icons.contains(&"https://en.wikipedia.org/static/favicon/wikipedia.ico".to_owned()));
    let g = page(fx!("github-repo-wa.html"), "https://github.com/electron/electron");
    assert!(g.meta.title.as_deref().unwrap().contains("electron/electron"));
    assert_eq!(g.icons[0], "https://github.githubassets.com/favicons/favicon.png");
    assert!(!g.icons.iter().any(|u| u.ends_with(".svg")));
    let b = page(fx!("bbc-news.html"), "https://www.bbc.com/news");
    assert!(b.meta.title.as_deref().unwrap().starts_with("BBC News"));
    assert!(b.icons[0].ends_with("apple-touch-icon.png"), "180 px");
    assert!(b.icons[1].ends_with("favicon-32x32.png"));
}

#[test]
fn reddit_post_page_example_and_a_missing_doc() {
    let r = page(fx!("reddit-post-page.html"), "https://www.reddit.com/r/aww/comments/1y332n4/my_new_cat_discovered_the_christmas_tree/");
    assert!(!r.wall);
    assert_eq!(r.meta.title.as_deref(), Some("From the aww community on Reddit: My new cat discovered the Christmas Tree"));
    assert_eq!(r.meta.image.unwrap().url, "https://share.redd.it/preview/post/1y332n4");
    let e = page(fx!("example-nofavicon.html"), "https://example.com/");
    assert!(!e.wall);
    assert_eq!((e.meta.title.as_deref(), e.meta.image.is_none()), (Some("Example Domain"), true));
    assert_eq!(e.icons, ["https://example.com/favicon.ico"]);
    let m = page(fx!("gdocs-missing.html"), "https://docs.google.com/document/d/x/edit");
    assert_eq!(m.icons[0], "https://docs.google.com/favicon.ico", "protocol-relative resolved to https");
}

#[test]
fn google_docs_and_drive() {
    let p = page(fx!("gdocs-public.html"), "https://docs.google.com/document/d/1MPjVwL-oB8RT476yEPP47JEVqk6iVty5WpylrqsGESg/edit");
    assert!(!p.wall);
    assert_eq!(p.meta.title.as_deref(), Some("(SAMPLE DOCUMENT) - How To Download Google Docs"));
    let i = p.meta.image.unwrap();
    assert_eq!((i.width, i.height), (Some(1200), Some(630)));
    assert!(i.url.starts_with("https://lh7-us.googleusercontent.com/docs/"));
    // A Drive FILE page has no og:image (the root cause of "Drive gets no preview"): the viewer's own preloaded first-page picture is used.
    let url = "https://drive.google.com/file/d/1jWdfwVurLfpG71aOVsTOQQn6aV3lu7ya/view";
    let html = fx!("gdrive-docx.html");
    assert!(parse_page_meta(html, url).image.is_none());
    let d = page(html, url);
    assert!(!d.wall);
    assert_eq!(d.meta.title.as_deref(), Some("2021R_Updated curriculum and syllabus_04-04-2025.docx"));
    assert!(d.meta.image.unwrap().url.starts_with("https://drive.google.com/drive-viewer/AKGpih"));
    // Positive controls: the same tag on another host, path or picture host is not Drive's picture.
    assert!(drive_picture(html, "https://drive.google.com.evil.example/file/d/1jWdfwVurLfpG71aOVsTOQQn6aV3lu7ya/view").is_none());
    assert!(drive_picture(html, "https://drive.google.com/drive/folders/1jWdfwVurLfpG71aOVsTOQQn6aV3lu7ya").is_none());
    assert!(drive_picture(&html.replace("https://drive.google.com/drive-viewer/", "https://evil.example/drive-viewer/"), url).is_none());
    // A file Drive cannot preview (.zip) has no picture at all: the snapshot step takes over.
    let z = page(fx!("gdrive-zip.html"), "https://drive.google.com/file/d/18nRGlpZpYuUNVWsQ8v26Hvnqs-MHMcB8/view");
    assert_eq!((z.meta.title.as_deref(), z.meta.image.is_none()), (Some("image.zip"), true));
    // A PRIVATE doc answers with a sign-in shell: no title, no picture.
    let pr = page(fx!("gdocs-private.html"), "https://docs.google.com/document/d/16fWhE5jynZrw2nzDVrDq0TCnqo9vvt6_Ec2ni_gRKu0/edit");
    assert!(pr.meta.title.is_none() && pr.meta.image.is_none());
    let _ = pr.html;
}

#[test]
fn bot_walls_are_never_a_card_and_real_pages_are_not_walls() {
    for (f, u) in [(fx!("amazon-home-waf.html"), "https://www.amazon.com/"), (fx!("amazon-product-captcha.html"), "https://www.amazon.com/dp/B0D1XD1ZV3"), (fx!("stackoverflow-challenge.html"), "https://stackoverflow.com/questions/1")] {
        assert!(page(f, u).wall, "{u}");
    }
    let titled = |t: &str, d: Option<&str>| PageMeta { title: Some(t.into()), description: d.map(Into::into), ..Default::default() };
    assert!(is_bot_wall("<title>Just a moment...</title>", &titled("Just a moment...", None)));
    assert!(is_bot_wall("<title>Just a moment...</title>", &titled("Just a moment...", Some("Real description"))), "a wall title is a wall even with a description");
    assert!(!is_bot_wall("<script src=\"https://geo.captcha-delivery.com/x.js\"></script>", &titled("Shop", Some("Real page"))));
    assert!(is_bot_wall("<script src=\"https://geo.captcha-delivery.com/x.js\"></script>", &titled("Shop", None)));
    assert!(!is_bot_wall("<p>hello</p>", &titled("Hello", None)));
}

#[test]
fn tenor_is_a_gif_with_its_real_shape() {
    let html = fx!("tenor-gif.html");
    let m = parse_clip_page(html, ClipProvider::Tenor).unwrap();
    assert_eq!((m.width, m.height), (Some(298), Some(498)));
    assert!(m.url.starts_with("https://media.tenor.com/") && m.url.ends_with(".mp4"));
    let meta = parse_page_meta(html, "https://tenor.com/view/x-3162456205570563299");
    let i = meta.image.unwrap();
    assert_eq!((i.width, i.height), (Some(165), Some(276)));
}

#[test]
fn reddit_post_json_captured_live_from_old_reddit() {
    let f = parse_reddit_post_json(fx!("reddit-live-image.json")).unwrap();
    assert_eq!((f.title.as_deref(), f.sub.as_deref(), f.author.as_deref()), (Some("My new cat discovered the Christmas Tree"), Some("aww"), Some("cubsfan1384")));
    assert!(f.score.unwrap() > 1000);
    assert_eq!(f.images.len(), 1);
    assert!(f.images[0].starts_with("https://i.redd.it/") || f.images[0].starts_with("https://preview.redd.it/"));
    let s = parse_reddit_post_json(fx!("reddit-live-self.json")).unwrap();
    assert_eq!(s.sub.as_deref(), Some("AskReddit"));
    assert!(s.images.is_empty() && s.video.is_none());
    let v = parse_reddit_post_json(fx!("reddit-live-video.json")).unwrap();
    assert!(v.video.unwrap().url.starts_with("https://v.redd.it/"));
    assert_eq!(v.images.len(), 1);
    let _ = parse_reddit_oembed;
}
