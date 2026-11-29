//! The sender's COPY of an expiring link's media (desktop media-everywhere invariant, sender half): the copy is uploaded encrypted as
//! `media.file` (readers then need nothing from the linked host), within the caps and the account's limit, once; it is an improvement for the
//! late edit; a video copy's frame is grabbed from the bytes in memory with no request.
use std::sync::Arc;

use super::*;
use crate::embeds_send::copy::{self, MediaCopy};

const GIF_URL: &str = "https://cdn.discordapp.com/attachments/1/2/cat.gif?ex=6745d2a1&is=67448121&hm=9f3c2e1d";
const MP4_URL: &str = "https://cdn.discordapp.com/attachments/1/2/loop2s.mp4?ex=6745d2a1&is=67448121&hm=9f3c2e1d";

fn fixture(name: &str) -> Vec<u8> { std::fs::read(format!("{}/../cl-unfurl/fixtures/media/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }

fn image_with_copy(bytes: Vec<u8>) -> Prepared {
    Prepared {
        url: GIF_URL.into(),
        embed: crate::link_embeds::sanitize_link_embed(&json!({ "url": GIF_URL, "kind": "image", "site": "cdn.discordapp.com", "media": { "url": GIF_URL, "mime": "image/gif", "width": 128, "height": 128, "animated": true } })).unwrap(),
        copy: Some(Arc::new(MediaCopy::new(bytes, "image/gif".into()))),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_copy_is_uploaded_encrypted_as_media_file_and_opens_back_to_the_file() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    copy::set_upload_limit(0);
    let api = fake_api().await;
    let e = engine_on(api.port);
    let gif = fixture("discord-cdn-gif.bin");
    test_put_ready(GIF_URL, image_with_copy(gif.clone()));
    let text = GIF_URL.to_owned();
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 1);
    let id = e.send_text(CONV, &text).unwrap();
    let emb = stored(&e, &id)["embeds"][0].clone();
    assert_eq!(emb["kind"], "image");
    let f = emb["media"]["file"].clone();
    assert_eq!(f["byte_size"].as_u64(), Some(gif.len() as u64), "{emb}");
    let inits = api.initiates.lock().unwrap().clone();
    assert_eq!(inits.len(), 1, "one upload: the copy");
    assert_eq!(inits[0]["mime_type"].as_str(), Some("application/octet-stream"));
    let puts = api.puts.lock().unwrap().clone();
    assert!(!puts[0].1.windows(4).any(|w| w == b"GIF8"), "the server never sees the GIF");
    let key = cl_crypto::encoding::from_b64(f["file_key_b64"].as_str().unwrap()).unwrap();
    let iv = cl_crypto::encoding::from_b64(f["file_nonce_b64"].as_str().unwrap()).unwrap();
    assert_eq!(cl_crypto::blob::decrypt_blob(&key, &iv, &puts[0].1).unwrap().to_vec(), gif);
    // The reader's validator keeps it and counts it among the message's attachments.
    assert!(crate::link_embeds::attachment_ids(Some(&json!([emb]))).contains(&f["attachment_id"].as_str().unwrap().to_owned()));
    set_build_enabled(false);
}

#[tokio::test]
async fn a_copy_over_the_accounts_upload_limit_is_not_attached_and_the_embed_keeps_the_link() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let api = fake_api().await;
    let e = engine_on(api.port);
    let gif = fixture("discord-cdn-gif.bin"); // 95920 B
    // An account whose per-file limit leaves less than the file after the 64 KB margin.
    copy::set_upload_limit(100_000);
    assert_eq!(copy::max_bytes("image/gif"), 100_000 - 64 * 1024);
    test_put_ready(GIF_URL, image_with_copy(gif));
    assert_eq!(e.embeds_finalize(CONV, GIF_URL, &[], None).await.0, 1);
    let id = e.send_text(CONV, GIF_URL).unwrap();
    let emb = stored(&e, &id)["embeds"][0].clone();
    assert_eq!(emb["media"]["url"].as_str(), Some(GIF_URL));
    assert!(emb["media"].get("file").is_none());
    assert!(api.initiates.lock().unwrap().is_empty(), "nothing uploaded");
    copy::set_upload_limit(0);
    // The shared caps: 8 MB image, 25 MB video.
    assert_eq!((copy::max_bytes("image/png"), copy::max_bytes("video/mp4")), (8 * 1024 * 1024, 25 * 1024 * 1024));
    set_build_enabled(false);
}

#[test]
fn a_copy_that_arrives_after_the_send_is_an_improvement() {
    let sent = json!({ "url": GIF_URL, "kind": "image", "media": { "url": GIF_URL, "mime": "image/gif" } });
    assert!(improves_on(Some(&sent), &image_with_copy(vec![1, 2, 3])));
    let mut with_file = sent.clone();
    with_file["media"]["file"] = json!({ "attachment_id": "x" });
    let no_copy = Prepared { copy: None, ..image_with_copy(vec![]) };
    assert!(!improves_on(Some(&with_file), &no_copy));
}

#[tokio::test]
async fn the_copy_decides_size_and_picture_and_a_video_copys_frame_is_read_from_memory_with_no_request() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    // A video link whose copy is downloading (as `prepare` leaves it when the unfurler offered one).
    let offer = cl_unfurl::unfurl::CopyOffer { media_url: MP4_URL.into(), mime: "video/mp4".into(), bytes: Some(11509) };
    let p = Prepared {
        url: MP4_URL.into(),
        embed: crate::link_embeds::sanitize_link_embed(&json!({ "url": MP4_URL, "kind": "video", "site": "cdn.discordapp.com", "media": { "url": MP4_URL, "mime": "video/mp4" } })).unwrap(),
        snapshot_pending: true, copy_offer: Some(offer), ..Default::default()
    };
    test_put_ready(MP4_URL, p);
    assert!(crate::embeds_send::coming(MP4_URL), "a copy on its way is a better preview coming");
    let bytes = fixture("discord-cdn-mp4-loop.bin");
    let facts = cl_unfurl::media_sniff::sniff_media(&bytes).unwrap();
    copy::finish(MP4_URL, Some((bytes.clone(), facts)), None);
    let now = prepare(MP4_URL).await.unwrap();
    assert_eq!((now.embed["media"]["width"].as_u64(), now.embed["media"]["height"].as_u64(), now.embed["media"]["duration_s"].as_f64()), (Some(320), Some(240), Some(2.0)));
    assert!(now.copy.as_ref().is_some_and(|c| c.bytes == bytes));
    // No real picture yet: a frame is grabbed from the copy in memory.
    set_draft("conv", &[MP4_URL.to_owned()]);
    let t = grab_next().await.expect("a grab of the copy");
    assert_eq!((t.size, t.mime.as_str()), (bytes.len() as u64, "video/mp4"));
    assert_eq!(grab_read(&t.token, 0, 64).await.unwrap(), bytes[..64].to_vec());
    assert_eq!(grab_read(&t.token, bytes.len() as u64 - 10, 64).await.unwrap(), bytes[bytes.len() - 10..].to_vec());
    assert!(grab_read(&t.token, bytes.len() as u64, 64).await.unwrap().is_empty());
    grab_abort(&t.token, "test");
    set_draft("conv", &[]);
    set_build_enabled(false);
}

#[tokio::test]
async fn a_failed_copy_leaves_the_link_and_the_picture_chain_goes_on() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let offer = cl_unfurl::unfurl::CopyOffer { media_url: GIF_URL.into(), mime: "image/gif".into(), bytes: None };
    test_put_ready(GIF_URL, Prepared { copy_offer: Some(offer), snapshot_pending: true, ..image_with_copy(vec![]) });
    // (image_with_copy's own copy is replaced: the state machine starts from the offer)
    copy::finish(GIF_URL, None, None);
    let now = prepare(GIF_URL).await.unwrap();
    assert!(now.copy.is_none() && now.copy_offer.is_none());
    assert!(!crate::embeds_send::coming(GIF_URL), "nothing more to wait for");
    set_build_enabled(false);
}
