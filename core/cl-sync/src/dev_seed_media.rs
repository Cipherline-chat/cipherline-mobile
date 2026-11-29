//! DEV ONLY (perf measurement, iPhone speed lane F): the two things the demo database could not show.
//!
//! - `dev_seed_channel_rows`: local history in a server channel (a channel's messages carry the channel id as their conversation id and have no
//!   `conversations` row). `dev_seed_bulk` could not do this: its thread ids (`t0`, `t1`, ...) are global message ids that already belong to the
//!   demo thread, so seeding a channel with it wrote nothing there.
//! - `dev_seed_media`: real encrypted media, stored exactly the way a received picture is: pictures as attachment messages whose CIPHERTEXT is
//!   in the media cache (`<media_dir>/<attachment>.enc`, AES-256-GCM under a fresh per-file key that lives only in the message content in the
//!   encrypted database), profile pictures (`<media_dir>/avatars/<id>.enc` + `avatar_key:<id>`), and a server icon (key on the server row).
//!   The platform hands in the image bytes (the core has no image encoder). Nothing plaintext is written anywhere.
//!
//! Both refuse an account database exactly like `dev_seed_bulk` (the only user id accepted is none yet or `demo-me`), and are deterministic in
//! their ids, so a second launch re-seeding is a no-op for rows that exist.
use cl_crypto::blob;
use cl_crypto::encoding::b64;
use cl_crypto::time::to_iso;
use cl_store::repo::{self, Media};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::engine::{keys as k, Engine, EngineEvent};
use crate::servers::SERVERS_KEY;
use crate::{Result, SyncError};

/// Hard caps: a measuring aid, not a load generator.
pub const MAX_SEED_ROWS: u32 = 2_000;
pub const MAX_SEED_PICTURES: usize = 24;

fn refuse_account(e: &Engine) -> Result<()> {
    if e.user_id().as_deref().is_some_and(|u| u != "demo-me") {
        return Err(SyncError::State("refusing to seed an account database".into()));
    }
    Ok(())
}

/// A picture handed in by the platform: encoded image bytes (JPEG / PNG) and its mime type.
pub struct SeedPicture {
    pub bytes: Vec<u8>,
    pub mime: String,
}

impl Engine {
    /// `rows` text messages in channel `channel_id` (ids `<channel>-t<n>`, never another conversation's), newest `rows` minutes ago at most.
    /// Rows that already exist are left alone.
    pub fn dev_seed_channel_rows(&self, channel_id: &str, rows: u32, now_ms: i64) -> Result<()> {
        refuse_account(self)?;
        if channel_id.is_empty() || rows == 0 || rows > MAX_SEED_ROWS {
            return Err(SyncError::State("dev_seed_channel_rows: bad arguments".into()));
        }
        let iso = |m: i64| to_iso(now_ms - m * 60_000);
        let texts = ["shipping the build tonight", "who has the notes from the call?", "lol", "https://cipherline.chat/privacy is the page I meant",
                     "ok", "that is wild", "running 5 min late", "thanks!!", "the quick brown fox jumps over the lazy dog and keeps going so the row wraps"];
        {
            let mut s = self.store.lock().unwrap();
            s.tx(|c| {
                repo::meta_set(c, k::USER_ID, "demo-me")?;
                repo::meta_set(c, k::DEVICE_ID, "demo-device")?;
                repo::upsert_user(c, "demo-alice", Some("Tatakai"), None)?;
                for j in 0..rows as i64 {
                    let mine = j % 5 == 4;
                    let text = format!("{} ({j})", texts[(j as usize) % texts.len()]);
                    let ago = rows as i64 - j;
                    repo::insert_message(c, &repo::Message {
                        id: format!("{channel_id}-t{j}"), conversation_id: channel_id.into(),
                        author_user_id: Some(if mine { "demo-me" } else { "demo-alice" }.into()), author_device_id: None,
                        kind: "text".into(), content_json: json!({"type":"text","text":text}).to_string(), body_text: Some(text),
                        sent_at: iso(ago), order_at: iso(ago), status: if mine { "sent" } else { "received" }.into(),
                        edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
                    })?;
                }
                Ok(())
            })?;
        }
        self.emit(EngineEvent::MessagesChanged(vec![channel_id.to_owned()]));
        Ok(())
    }

    /// Real encrypted media in the demo database:
    /// - `pictures` as the NEWEST messages of `conversation_id` (from demo-alice, ids `<conversation>-img<n>`), ciphertext in the media cache,
    ///   media rows `cached` with NO dimensions (as a freshly received picture: the app measures it on first decode);
    /// - `avatars` as profile pictures, one per user in `avatar_users` (round robin);
    /// - `icon` (if any) as server `server_id`'s icon (when that server is in the cache).
    /// Ids are deterministic; an existing row / file is left as it is (so a second launch shows what the first one stored).
    pub fn dev_seed_media(&self, conversation_id: &str, pictures: Vec<SeedPicture>, avatar_users: Vec<String>, avatars: Vec<SeedPicture>,
                          server_id: &str, icon: Option<SeedPicture>, now_ms: i64) -> Result<()> {
        refuse_account(self)?;
        if conversation_id.is_empty() || pictures.len() > MAX_SEED_PICTURES || avatars.len() > MAX_SEED_PICTURES {
            return Err(SyncError::State("dev_seed_media: bad arguments".into()));
        }
        let Some(media_dir) = self.cfg.media_dir.clone() else { return Err(SyncError::State("dev_seed_media: no media dir".into())) };
        let safe_conv: String = conversation_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        // 1. Pictures: newest messages of the chat, seconds apart, a minute ago at most (newer than every seeded text row).
        let n = pictures.len() as i64;
        for (i, p) in pictures.into_iter().enumerate() {
            let att = format!("devimg-{safe_conv}-{i}");
            let id = format!("{conversation_id}-img{i}");
            let exists = self.with_read(|s| repo::message(s.conn(), &id)).ok().flatten().is_some();
            if exists { continue; }
            let key = blob::generate_file_key();
            let iv = blob::generate_iv();
            let ct = blob::seal(&key[..], &iv, &p.bytes).map_err(|e| SyncError::Crypto(e.to_string()))?;
            let path = media_dir.join(format!("{att}.enc"));
            std::fs::create_dir_all(&media_dir).map_err(|e| SyncError::State(e.to_string()))?;
            std::fs::write(&path, &ct).map_err(|e| SyncError::State(e.to_string()))?;
            let ext = if p.mime == "image/png" { "png" } else { "jpg" };
            let content = json!({
                "type": "attachment", "attachment_id": att, "filename": format!("photo-{i}.{ext}"), "byte_size": ct.len(), "mime": p.mime,
                "file_key_b64": b64(&key[..]), "file_nonce_b64": b64(&iv), "enc_alg": "aes256gcm", "chunk_size": 0,
                "content_sha256_b64": b64(&Sha256::digest(&p.bytes)),
            });
            let at = to_iso(now_ms - (n - i as i64) * 5_000);
            {
                let mut s = self.store.lock().unwrap();
                s.tx(|c| {
                    repo::insert_message(c, &repo::Message {
                        id: id.clone(), conversation_id: conversation_id.into(), author_user_id: Some("demo-alice".into()), author_device_id: None,
                        kind: "attachment".into(), content_json: content.to_string(), body_text: None,
                        sent_at: at.clone(), order_at: at.clone(), status: "received".into(),
                        edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
                    })?;
                    repo::ensure_media(c, &Media {
                        attachment_id: att.clone(), message_id: id.clone(), conversation_id: conversation_id.into(), mime: p.mime.clone(),
                        byte_size: ct.len() as i64, state: "cached".into(), width: None, height: None, error: None,
                    })
                })?;
            }
        }
        // 2. Profile pictures.
        if !avatars.is_empty() {
            for (i, uid) in avatar_users.iter().enumerate() {
                let a = &avatars[i % avatars.len()];
                let att = format!("devavatar-{}", i % avatars.len());
                let Some(path) = self.avatar_cache_path(&att) else { continue };
                if !path.exists() {
                    let key = blob::generate_file_key();
                    let iv = blob::generate_iv();
                    let ct = blob::seal(&key[..], &iv, &a.bytes).map_err(|e| SyncError::Crypto(e.to_string()))?;
                    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| SyncError::State(e.to_string()))?; }
                    std::fs::write(&path, &ct).map_err(|e| SyncError::State(e.to_string()))?;
                    let meta = format!("{}.{}", b64(&key[..]), b64(&iv));
                    self.with_store(|s| repo::meta_set(s.conn(), &crate::avatars::key_meta(&att), &meta))?;
                }
                self.with_store(|s| repo::set_user_avatar(s.conn(), uid, Some(&att)))?;
            }
            self.emit(EngineEvent::FriendsChanged);
        }
        // 3. Server icon.
        if let (Some(icon), Some(mut list)) = (icon, self.servers()) {
            if let Some(sv) = list.iter_mut().find(|s| s.server_id == server_id) {
                let att = format!("devicon-{}", server_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>());
                if let Some(path) = self.avatar_cache_path(&att) {
                    // The key is kept (meta) so a re-seed of the server row (dev_seed_server replaces it every launch) gets the SAME picture
                    // and key back: the encrypted icon thumbnail of the last launch stays readable, as it would for a real server.
                    let meta_key = format!("devicon_key:{att}");
                    let kept = self.with_read(|s| repo::meta_get(s.conn(), &meta_key)).ok().flatten().filter(|_| path.exists());
                    let (kb, nb) = match kept.as_deref().and_then(|v| v.split_once('.')) {
                        Some((kb, nb)) => (kb.to_owned(), nb.to_owned()),
                        None => {
                            let key = blob::generate_file_key();
                            let iv = blob::generate_iv();
                            let ct = blob::seal(&key[..], &iv, &icon.bytes).map_err(|e| SyncError::Crypto(e.to_string()))?;
                            if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| SyncError::State(e.to_string()))?; }
                            std::fs::write(&path, &ct).map_err(|e| SyncError::State(e.to_string()))?;
                            let (kb, nb) = (b64(&key[..]), b64(&iv));
                            self.with_store(|s| repo::meta_set(s.conn(), &meta_key, &format!("{kb}.{nb}")))?;
                            (kb, nb)
                        }
                    };
                    if sv.icon_attachment.as_deref() != Some(att.as_str()) || sv.icon_key_b64.as_deref() != Some(kb.as_str()) {
                        sv.icon_attachment = Some(att);
                        sv.icon_key_b64 = Some(kb);
                        sv.icon_nonce_b64 = Some(nb);
                        self.cache_put_pub(SERVERS_KEY, &list)?;
                        self.emit(EngineEvent::ServersChanged);
                    }
                }
            }
        }
        self.emit(EngineEvent::MessagesChanged(vec![conversation_id.to_owned()]));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;

    fn engine(dir: &std::path::Path) -> std::sync::Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [7; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "ios".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: Some(dir.to_path_buf()),
        }).unwrap()
    }
    fn tmp(tag: &str) -> std::path::PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("cl-devseed-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    const PIC: &[u8] = b"\xFF\xD8\xFF\xE0 not really a jpeg, but bytes the test can recognise: MARKER-PLAINTEXT-1234";

    #[test]
    fn channel_rows_do_not_collide_with_the_demo_thread() {
        let d = tmp("ch");
        let e = engine(&d);
        e.dev_seed_bulk("demo-dm", 0, 0, 30, 1_700_000_000_000).unwrap();
        e.dev_seed_channel_rows("srv-ch-2", 25, 1_700_000_000_000).unwrap();
        let n = |id: &str| e.with_read(|s| repo::messages(s.conn(), id, 1000)).unwrap().len();
        assert_eq!(n("srv-ch-2"), 25, "the channel has its own rows");
        assert_eq!(n("demo-dm"), 30, "the demo thread is untouched");
        // a channel never becomes a Home chat
        assert!(e.with_read(|s| repo::conversations(s.conn())).unwrap().iter().all(|c| c.id != "srv-ch-2"));
        e.dev_seed_channel_rows("srv-ch-2", 25, 1_700_000_000_000).unwrap();
        assert_eq!(n("srv-ch-2"), 25, "re-seeding adds nothing");
    }

    #[tokio::test]
    async fn media_is_stored_encrypted_and_decrypts_through_the_normal_path() {
        let d = tmp("media");
        let e = engine(&d);
        e.dev_seed_demo("demo-dm", 1_700_000_000_000).unwrap();
        e.dev_seed_media("demo-dm", vec![SeedPicture { bytes: PIC.to_vec(), mime: "image/jpeg".into() }], vec!["demo-alice".into()],
                         vec![SeedPicture { bytes: PIC.to_vec(), mime: "image/png".into() }], "none", None, 1_700_000_000_000).unwrap();
        // ciphertext only on disk
        let ct = std::fs::read(d.join("devimg-demo-dm-0.enc")).unwrap();
        assert!(!ct.windows(18).any(|w| w == b"MARKER-PLAINTEXT-1"));
        let av = std::fs::read(d.join("avatars").join("devavatar-0.enc")).unwrap();
        assert!(!av.windows(18).any(|w| w == b"MARKER-PLAINTEXT-1"));
        // and the normal read paths give the picture back
        assert_eq!(e.fetch_media("demo-dm-img0").await.unwrap(), PIC);
        assert_eq!(e.avatar("demo-alice", false).await.unwrap(), PIC);
        // the newest row is the picture
        let rows = e.with_read(|s| repo::messages(s.conn(), "demo-dm", 1000)).unwrap();
        let newest = rows.iter().max_by(|a, b| a.order_at.cmp(&b.order_at)).unwrap();
        assert_eq!(newest.id, "demo-dm-img0");
    }

    #[test]
    fn refuses_an_account_database() {
        let d = tmp("acct");
        let e = engine(&d);
        e.with_store(|s| repo::meta_set(s.conn(), k::USER_ID, "real-user-id").unwrap());
        assert!(e.dev_seed_channel_rows("c", 5, 0).is_err());
        assert!(e.dev_seed_media("c", vec![], vec![], vec![], "s", None, 0).is_err());
    }
}
