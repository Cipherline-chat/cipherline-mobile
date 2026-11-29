//! Developer probe (ignored; needs the internet): run the real unfurler over the links in `CL_PROBE_URLS` (space separated) and print
//! what a phone would put in the message, minus the picture bytes. `CL_PROBE_URLS="https://…" cargo test -p cl-unfurl live_probe -- --ignored --nocapture`
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_probe() {
    let net = crate::PinnedNet::new().expect("net");
    let urls = std::env::var("CL_PROBE_URLS").unwrap_or_default();
    for url in urls.split_whitespace() {
        let t = std::time::Instant::now();
        let r = crate::unfurl_link(&net, url, Duration::from_millis(500)).await;
        let ms = t.elapsed().as_millis();
        match r {
            Ok(u) => {
                let pic = |f: &Option<crate::Fetched>| f.as_ref().map(|f| format!("{} {} B", f.mime, f.bytes.len())).unwrap_or_else(|| "-".into());
                println!("PROBE {url} ({ms} ms)\n  embed {}\n  image {} icon {} images {} snapshot {} snapshotable {}",
                    serde_json::Value::Object(u.embed.clone()), pic(&u.image), pic(&u.icon), u.images.len(), u.snapshot, u.snapshotable);
            }
            Err(e) => println!("PROBE {url} ({ms} ms) refused {e:?}"),
        }
    }
}
