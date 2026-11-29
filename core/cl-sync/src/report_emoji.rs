//! Custom emoji and stickers in a reported message, as report evidence (desktop `utils/reportEmoji.ts`).
//!
//! A sticker message reports as its text + `<:name:id>` (the franked body, `cl-crypto/franking.rs`), so a sticker and a custom emoji
//! ride the SAME evidence path:
//!   - a SERVER emoji / sticker (UUID id): the API copies its own image into the report, this client sends nothing extra;
//!   - a PERSONAL one (`p_` + 32 hex of SHA-256 of its bytes): only a device that received it has the bytes, so the REPORTER's
//!     device uploads the image after the report exists: `POST /reports/:id/emoji?emoji_id=..&emoji_name=..` with the bytes as the
//!     body. The API refuses an image whose hash is not the id, so a reporter cannot swap the picture.
//! Only tokens that are in the reported MESSAGE and still in the text being SENT are included, never anything else from the library.
//! The same limits as desktop and the API: 6 images per report, 512 KiB each, 1 MiB together; PNG / JPEG / WebP / GIF by magic bytes.
//! A picture this device does not hold, an over-size one, or an API that refuses the upload never undoes the report: the report
//! carries the name, and the caller says so quietly.
use serde_json::Value;

use crate::engine::Engine;
use crate::own_sync::emojis::{id_from_bytes, is_emoji_id, sniff_mime};

/// Personal images one report carries (desktop `REPORT_PERSONAL_EMOJI_MAX`, the API's constant).
pub const REPORT_PERSONAL_EMOJI_MAX: usize = 6;
/// Each image: the personal-STICKER cap (a sticker reports through this path).
pub const REPORT_PERSONAL_EMOJI_MAX_BYTES: usize = 512 * 1024;
/// All personal images of one report together.
pub const REPORT_PERSONAL_EMOJI_TOTAL_MAX_BYTES: usize = 1024 * 1024;

fn is_uuid(s: &str) -> bool { crate::stickers::is_uuid(s) }

/// One emoji / sticker of a report and what the team will see of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportEmojiItem {
    pub name: String,
    pub id: String,
    /// `server` | `personal`.
    pub source: String,
    /// `server` (the API copies it) | `included` (this image is sent) | `not_on_device` | `too_large` | `over_limit`.
    pub state: String,
}

struct Planned { item: ReportEmojiItem, image: Option<(Vec<u8>, &'static str)> }

/// Tokens (name, id) of `text`, personal and server, in order, de-duplicated by id.
fn report_tokens(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if !text.contains("<:") { return out; }
    for seg in crate::text::segments(text, None) {
        if let crate::text::Segment::Emoji { name, id } = seg {
            let id = id.to_lowercase();
            if (is_emoji_id(&id) || is_uuid(&id)) && !out.iter().any(|(_, i)| *i == id) { out.push((name, id)); }
        }
    }
    out
}

/// Desktop `reportableEmojiTokens` + `collectPersonalEmojiEvidence`: what a report may carry, from the reported message's body and the
/// text actually being sent. `lookup` reads a personal image from this device.
fn plan(message_body: &str, sent_text: &str, lookup: impl Fn(&str) -> Option<(Vec<u8>, String)>) -> Vec<Planned> {
    let in_message: Vec<String> = report_tokens(message_body).into_iter().map(|(_, i)| i).collect();
    let mut out = Vec::new();
    let (mut included, mut total) = (0usize, 0usize);
    for (name, id) in report_tokens(sent_text).into_iter().filter(|(_, i)| in_message.contains(i)) {
        let mk = |source: &str, state: &str, image| Planned { item: ReportEmojiItem { name: name.clone(), id: id.clone(), source: source.into(), state: state.into() }, image };
        if !is_emoji_id(&id) { out.push(mk("server", "server", None)); continue; }
        if included >= REPORT_PERSONAL_EMOJI_MAX { out.push(mk("personal", "over_limit", None)); continue; }
        // Re-checked against its id: a corrupt cache must not produce an upload the API would refuse anyway.
        let found = lookup(&id).and_then(|(b, _)| sniff_mime(&b).filter(|_| id_from_bytes(&b) == id).map(|m| (b, m)));
        let Some((bytes, mime)) = found else { out.push(mk("personal", "not_on_device", None)); continue };
        if bytes.len() > REPORT_PERSONAL_EMOJI_MAX_BYTES { out.push(mk("personal", "too_large", None)); continue; }
        if total + bytes.len() > REPORT_PERSONAL_EMOJI_TOTAL_MAX_BYTES { out.push(mk("personal", "over_limit", None)); continue; }
        total += bytes.len();
        included += 1;
        out.push(mk("personal", "included", Some((bytes, mime))));
    }
    out
}

/// The reportable text of a stored message: its franked body (a sticker's text + token), or None when it has none.
fn body_of(content_json: &str) -> Option<String> {
    let c: Value = serde_json::from_str(content_json).ok()?;
    match cl_crypto::franking::frank_body(&c)? { (cl_crypto::franking::Kind::Text, b) => Some(b), _ => None }
}

impl Engine {
    /// The emoji / stickers of the reported message that are in `sent_text`, and what will happen to each (the report sheet's
    /// "picture will be included" line). Local and fast: nothing leaves the device.
    pub fn report_emoji_items(&self, message_id: &str, sent_text: &str) -> Vec<ReportEmojiItem> {
        let Some(body) = self.reported_body(message_id) else { return vec![] };
        plan(&body, sent_text, |id| self.personal_sticker_image(id)).into_iter().map(|p| p.item).collect()
    }

    fn reported_body(&self, message_id: &str) -> Option<String> {
        let m = self.with_read(|s| cl_store::repo::message(s.conn(), message_id).ok().flatten())?;
        body_of(&m.content_json)
    }

    /// Upload the personal images of the reported message to a report just filed. Returns `(attached, failed)`; a failure (an
    /// API that has no such route or refuses the image) never undoes the report. Never for a child-safety report (the caller does
    /// not call this; the API refuses it too).
    pub async fn report_attach_emoji(&self, report_id: &str, message_id: &str, sent_text: &str) -> (u32, u32) {
        if !is_uuid(report_id) { return (0, 0); }
        let Some(body) = self.reported_body(message_id) else { return (0, 0) };
        let planned = plan(&body, sent_text, |id| self.personal_sticker_image(id));
        let (mut ok, mut failed) = (0u32, 0u32);
        for p in planned {
            let Some((bytes, mime)) = p.image else { continue };
            let path = format!("/reports/{report_id}/emoji?emoji_id={}&emoji_name={}", p.item.id, p.item.name);
            if self.api.post_bytes::<Value>(&path, mime, bytes).await.is_ok() { ok += 1 } else { failed += 1 }
        }
        (ok, failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn png(tag: &str) -> Vec<u8> { [vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], tag.as_bytes().to_vec()].concat() }
    const SRV: &str = "aaaaaaaa-1111-4222-8333-444455556661";
    const RID: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

    fn held(bytes: Vec<u8>) -> impl Fn(&str) -> Option<(Vec<u8>, String)> {
        let id = id_from_bytes(&bytes);
        move |i| (i == id).then(|| (bytes.clone(), "image/png".to_owned()))
    }

    #[test]
    fn a_personal_sticker_with_its_picture_is_included_and_a_server_one_is_left_to_the_api() {
        let b = png("wave");
        let id = id_from_bytes(&b);
        let body = format!("[Sticker: wave]\n<:wave:{id}>");
        let p = plan(&body, &body, held(b.clone()));
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].item.state.as_str(), p[0].item.source.as_str()), ("included", "personal"));
        assert_eq!(p[0].image.as_ref().unwrap().0, b);
        // A server sticker's token: the API copies its own image, nothing from the device.
        let body = format!("[Sticker: hi]\n<:hi:{SRV}>");
        let p = plan(&body, &body, |_| None);
        assert_eq!((p[0].item.state.as_str(), p[0].image.is_none()), ("server", true));
    }

    #[test]
    fn missing_corrupt_oversize_and_surplus_pictures_are_named_not_sent() {
        let b = png("wave");
        let id = id_from_bytes(&b);
        let body = format!("<:wave:{id}>");
        assert_eq!(plan(&body, &body, |_| None)[0].item.state, "not_on_device");
        // The cache holds different bytes than the id names: not sent.
        let wrong = png("other");
        assert_eq!(plan(&body, &body, move |_| Some((wrong.clone(), "image/png".into())))[0].item.state, "not_on_device");
        // Over 512 KiB.
        let big = [png("big"), vec![0u8; REPORT_PERSONAL_EMOJI_MAX_BYTES]].concat();
        let bid = id_from_bytes(&big);
        let bbody = format!("<:big:{bid}>");
        assert_eq!(plan(&bbody, &bbody, held(big))[0].item.state, "too_large");
        // Seven distinct pictures: six go, the seventh is over the limit.
        let imgs: Vec<Vec<u8>> = (0..7).map(|i| png(&format!("img{i}"))).collect();
        let text: String = imgs.iter().enumerate().map(|(i, b)| format!("<:e{i}:{}>", id_from_bytes(b))).collect();
        let all = imgs.clone();
        let p = plan(&text, &text, move |id| all.iter().find(|b| id_from_bytes(b) == id).map(|b| (b.clone(), "image/png".into())));
        assert_eq!(p.iter().filter(|x| x.item.state == "included").count(), 6);
        assert_eq!(p[6].item.state, "over_limit");
    }

    #[test]
    fn only_tokens_in_both_the_message_and_the_sent_text_count() {
        let (a, b) = (png("a"), png("b"));
        let (ia, ib) = (id_from_bytes(&a), id_from_bytes(&b));
        let msg = format!("hi <:a:{ia}>");
        let lookup = |id: &str| [&a, &b].iter().find(|x| id_from_bytes(x) == id).map(|x| ((*x).clone(), "image/png".to_owned()));
        // The reporter edited the emoji out of an unverified excerpt: it is not sent.
        assert!(plan(&msg, "hi", lookup).is_empty());
        // One typed into the excerpt that the message never had is not included either.
        let sent = format!("hi <:a:{ia}> <:b:{ib}>");
        let p = plan(&msg, &sent, lookup);
        assert_eq!(p.iter().map(|x| x.item.id.clone()).collect::<Vec<_>>(), vec![ia.clone()]);
        // A duplicate token is one picture.
        let dup = format!("<:a:{ia}> <:a:{ia}>");
        assert_eq!(plan(&dup, &dup, lookup).len(), 1);
    }

    #[test]
    fn the_body_of_a_sticker_message_carries_its_token_and_other_kinds_have_none() {
        let id = id_from_bytes(&png("wave"));
        let c = json!({ "type": "text", "text": "[Sticker: wave]", "sticker": { "source": "personal", "id": id, "name": "wave", "mime": "image/png", "animated": false } }).to_string();
        assert_eq!(body_of(&c).unwrap(), format!("[Sticker: wave]\n<:wave:{id}>"));
        assert!(body_of("{\"type\":\"reaction\",\"emoji\":\"x\"}").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_upload_goes_to_the_emoji_route_and_a_refusal_is_counted_not_raised() {
        let log = Arc::new(Mutex::new(vec![]));
        let refuse = Arc::new(Mutex::new(0u16));
        let r2 = refuse.clone();
        let port = crate::key_pacing::tests::serve(log.clone(), move |_, _, _| match *r2.lock().unwrap() { 0 => (201, "{}".into()), c => (c, json!({ "statusCode": c, "message": "Cannot POST /v1/reports/x/emoji" }).to_string()) }).await;
        let dir = std::env::temp_dir().join(format!("cl-report-emoji-test-{}-{port}", std::process::id()));
        let e = Engine::open(crate::engine::EngineConfig {
            db_path: None, db_key: [4; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: Some(dir.clone()),
        }).unwrap();
        e.ensure_identity().unwrap();
        e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
        e.api.set_device_id(Some("dev-1".into()));
        let b = png("wave");
        let id = id_from_bytes(&b);
        e.add_my_sticker("wave", &b).unwrap_or_else(|_| panic!("add"));
        let mine = e.my_stickers();
        assert_eq!(mine[0].id, id);
        let content = json!({ "type": "text", "text": "[Sticker: wave]", "sticker": { "source": "personal", "id": id, "name": "wave", "mime": "image/png", "animated": false } });
        let m = cl_store::repo::Message {
            id: "m1".into(), conversation_id: "c1".into(), author_user_id: Some("user-b".into()), author_device_id: None, kind: "text".into(), content_json: content.to_string(),
            body_text: Some("[Sticker: wave]".into()), sent_at: "t".into(), order_at: "t".into(), status: "received".into(), edited_at: None, deleted: false,
            placeholder: false, saved: false, reply_to_id: None,
        };
        e.with_store(|s| cl_store::repo::insert_message(s.conn(), &m)).unwrap();
        let sent = format!("[Sticker: wave]\n<:wave:{id}>");
        let items = e.report_emoji_items("m1", &sent);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].state, "included");
        assert_eq!(e.report_attach_emoji(RID, "m1", &sent).await, (1, 0));
        assert_eq!(log.lock().unwrap().clone(), vec![format!("POST /v1/reports/{RID}/emoji?emoji_id={id}&emoji_name=wave")]);
        // A server without the route (404) or one that refuses (413): the report stands, the failure is counted.
        for code in [404u16, 413] {
            *refuse.lock().unwrap() = code;
            assert_eq!(e.report_attach_emoji(RID, "m1", &sent).await, (0, 1));
        }
        // An excerpt that dropped the token sends nothing; a message that is not on this device sends nothing.
        let n = log.lock().unwrap().len();
        assert_eq!(e.report_attach_emoji(RID, "m1", "[Sticker: wave]").await, (0, 0));
        assert_eq!(e.report_attach_emoji(RID, "nope", &sent).await, (0, 0));
        assert_eq!(log.lock().unwrap().len(), n);
        let _ = std::fs::remove_dir_all(dir);
    }
}
