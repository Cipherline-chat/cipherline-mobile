//! Fixtures are built the way RN writes them: MMKV AES-256 instances under keys derived exactly
//! as `derive.ts` does, and an RN-schema SQLCipher database keyed by the 64-hex passphrase.
use cl_crypto::encoding::{b64, hex};
use cl_crypto::{identity, keys};
use cl_store::rusqlite::Connection;
use cl_store::Store;
use zeroize::Zeroizing;

use super::*;
use super::identity as rn_identity;

const UID: &str = "11111111-1111-4111-8111-111111111111";
const DEV: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
const MASTER: [u8; 32] = [7u8; 32];
const NKEY: [u8; 32] = [9u8; 32];

struct Fx {
    _dir: tempfile::TempDir,
    paths: RnPaths,
    native: PathBuf,
    identity_pub: String,
    spk_pub: String,
}

fn rn_schema(c: &Connection) {
    c.execute_batch(
        "CREATE TABLE users (user_id TEXT PRIMARY KEY, username TEXT, display_name TEXT, avatar_attachment_id TEXT);
         CREATE TABLE conversations (conversation_id TEXT PRIMARY KEY, type TEXT NOT NULL, title TEXT, other_user_id TEXT, created_at TEXT NOT NULL,
            last_message_at TEXT, last_read_at TEXT, hidden_at TEXT, left_at TEXT);
         CREATE TABLE messages (message_id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL, author_user_id TEXT, author_device_id TEXT, kind TEXT NOT NULL,
            content_json TEXT NOT NULL, body_text TEXT, reply_to_id TEXT, sent_at TEXT NOT NULL, order_at TEXT, received_at TEXT, edited_at TEXT, deleted_at TEXT,
            status TEXT NOT NULL DEFAULT 'sent', client_msg_id TEXT);
         CREATE TABLE channel_messages (message_id TEXT PRIMARY KEY, channel_id TEXT NOT NULL, author_user_id TEXT, sender_device_id TEXT, kind TEXT NOT NULL,
            content_json TEXT NOT NULL, body_text TEXT, reply_to_id TEXT, created_at TEXT NOT NULL, edited_at TEXT, deleted_at TEXT, status TEXT NOT NULL DEFAULT 'sent',
            client_msg_id TEXT, signature_ok INTEGER NOT NULL DEFAULT 1);
         CREATE TABLE reactions (reaction_id TEXT PRIMARY KEY, message_id TEXT NOT NULL, user_id TEXT NOT NULL, emoji TEXT NOT NULL);
         CREATE TABLE pins (pin_id TEXT PRIMARY KEY, kind TEXT NOT NULL, scope TEXT NOT NULL, target_id TEXT NOT NULL, message_id TEXT NOT NULL, pinned_at_ms INTEGER NOT NULL, removed INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE attachments (attachment_id TEXT PRIMARY KEY, conversation_id TEXT, channel_id TEXT, message_id TEXT, mime TEXT, byte_size INTEGER NOT NULL DEFAULT 0, removed_at TEXT);",
    )
    .unwrap();
}

fn fixture() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let paths = RnPaths { mmkv_dir: dir.path().join("mmkv"), db_dir: dir.path().join("databases") };
    std::fs::create_dir_all(&paths.db_dir).unwrap();
    let k = rn_keys(&MASTER, UID).unwrap();

    // ── identity MMKV ──
    let id = keys::generate_ed25519();
    let bundle = identity::generate_bundle(&id);
    let identity_pub = b64(id.verifying_key().as_bytes());
    let mut e: Vec<(String, String)> = vec![
        ("identity_priv".into(), hex(&id.to_bytes())),
        ("identity_pub".into(), identity_pub.clone()),
        ("registration_id".into(), bundle.registration_id.to_string()),
    ];
    // Two signed prekeys (ids 1 and 2, active 2), 100 OTPs of which the highest 3 were consumed.
    let spk1 = identity::new_signed_prekey(&id, 1);
    let spk2 = identity::new_signed_prekey(&id, 2);
    for sp in [&spk1, &spk2] {
        e.push((format!("signed_prekey_priv_{}", sp.id), hex(&sp.private[..])));
        e.push((format!("signed_prekey_pub_{}", sp.id), sp.pub_b64.clone()));
        e.push((format!("signed_prekey_sig_{}", sp.id), sp.sig_b64.clone()));
    }
    e.push(("signed_prekey_active_id".into(), "2".into()));
    for o in bundle.one_time_prekeys.iter().filter(|o| o.id <= 97) {
        e.push((format!("otp_priv_{}", o.id), hex(&o.private[..])));
        e.push((format!("otp_pub_{}", o.id), o.pub_b64.clone()));
    }
    e.push(("otp_max_id".into(), "100".into()));
    e.push(("channel_keys:chan1".into(), r#"{"3":{"keyHex":"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff","rotatesAt":"2026-12-01T00:00:00.000Z"}}"#.into()));
    let refs: Vec<(&str, &str)> = e.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    mmkv::fixture::write(&paths.mmkv_dir, &rn_identity::keys_instance(UID), &k.keys_mmkv, &refs);
    mmkv::fixture::write(&paths.mmkv_dir, &super::history::kv_instance(UID), &k.kv_mmkv, &[("settings.privacy", r#"{"screenCaptureProtection":true,"showReadReceipts":false}"#)]);

    // ── RN SQLCipher DB ──
    let c = Connection::open(paths.db_file(UID)).unwrap();
    c.execute_batch(&format!("PRAGMA key = '{}';", k.db_passphrase.as_str())).unwrap();
    rn_schema(&c);
    c.execute_batch(
        "INSERT INTO users VALUES ('u2','alice','Alice','att-av');
         INSERT INTO conversations VALUES ('c1','dm',NULL,'u2','2026-01-01T00:00:00.000Z','2026-01-03T00:00:00.000Z','2026-01-02T00:00:00.000Z',NULL,NULL);
         INSERT INTO conversations VALUES ('c2','group','Crew',NULL,'2026-01-01T00:00:00.000Z',NULL,NULL,NULL,'2026-02-01T00:00:00.000Z');
         INSERT INTO messages VALUES ('m1','c1','u2','d2','text','{\"type\":\"text\",\"text\":\"hi\"}','hi',NULL,'2026-01-01T10:00:00.000Z','2026-01-01T10:00:01.000Z',NULL,NULL,NULL,'sent','cm1');
         INSERT INTO messages VALUES ('m2','c1','11111111-1111-4111-8111-111111111111','dd','text','{\"type\":\"text\",\"text\":\"yo\"}','yo',NULL,'2026-01-02T10:00:00.000Z',NULL,'2026-01-02T10:00:02.000Z',NULL,NULL,'sent',NULL);
         INSERT INTO messages VALUES ('m3','c1','11111111-1111-4111-8111-111111111111','dd','text','{\"type\":\"text\",\"text\":\"later\"}','later',NULL,'2026-01-03T10:00:00.000Z',NULL,NULL,NULL,NULL,'pending','cm3');
         INSERT INTO messages VALUES ('m4','c1','u2','d2','__placeholder','{}',NULL,NULL,'2026-01-03T11:00:00.000Z',NULL,NULL,NULL,NULL,'sent','cm4');
         INSERT INTO messages VALUES ('mx','c2','u2','d2','text','{}','left group',NULL,'2026-01-03T11:00:00.000Z',NULL,NULL,NULL,NULL,'sent','cmx');
         INSERT INTO channel_messages VALUES ('s1','chan1','u2','d2','text','{\"type\":\"text\",\"text\":\"chan\"}','chan',NULL,'2026-01-04T00:00:00.000Z',NULL,NULL,'sent','cs1',1);
         INSERT INTO channel_messages VALUES ('s2','chan1','u2','d2','text','{}','forged',NULL,'2026-01-04T00:00:01.000Z',NULL,NULL,'sent',NULL,0);
         INSERT INTO reactions VALUES ('r1','m1','11111111-1111-4111-8111-111111111111','👍');
         INSERT INTO pins VALUES ('p1','personal','conversation','c1','m1',1700000000000,0);
         INSERT INTO pins VALUES ('p2','server_save','channel','chan1','s1',1700000000001,0);
         INSERT INTO attachments VALUES ('att1','c1',NULL,'m1','image/png',1234,NULL);",
    )
    .unwrap();
    drop(c);

    let native = dir.path().join("core.db");
    Fx { _dir: dir, paths, native, identity_pub, spk_pub: spk2.pub_b64 }
}

fn req(fx: &Fx, master: &[u8]) -> RunRequest<'static> {
    let master: &'static [u8] = Box::leak(master.to_vec().into_boxed_slice());
    RunRequest {
        master_key: master,
        session: RnSession { user_id: UID.into(), device_id: Some(DEV.into()), access_token: Zeroizing::new("acc".into()), refresh_token: Zeroizing::new("ref".into()) },
        paths: fx.paths.clone(),
        native_db: fx.native.clone(),
        native_key: NKEY,
    }
}

fn rn_files_hash(fx: &Fx) -> Vec<(String, u32)> {
    let mut v = vec![];
    for d in [&fx.paths.mmkv_dir, &fx.paths.db_dir] {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            v.push((p.file_name().unwrap().to_string_lossy().into_owned(), crc32fast::hash(&std::fs::read(&p).unwrap())));
        }
    }
    v.sort();
    v
}

#[test]
fn detects_by_file() {
    let fx = fixture();
    let d = detect(&fx.paths, UID).unwrap();
    assert!(d.has_db && d.db_bytes > 0);
    assert!(detect(&fx.paths, "someone-else").is_none());
    assert!(detect(&fx.paths, "../x").is_none());
}

#[test]
fn imports_identity_session_and_history() {
    let fx = fixture();
    let before = rn_files_hash(&fx);
    let r = run(req(&fx, &MASTER));
    assert_eq!(r.outcome, Outcome::Imported, "{:?}", r.warnings);
    assert!(r.identity_imported);
    assert_eq!((r.signed_prekeys, r.one_time_prekeys, r.channel_keyrings), (2, 97, 1));
    assert_eq!(r.history.messages, 4);
    assert_eq!(r.history.channel_messages, 1);
    assert_eq!(r.history.skipped_messages, 1, "the forged (signature_ok = 0) channel row");

    let s = Store::open(&fx.native, &NKEY).unwrap();
    let c = s.conn();
    let m = |k: &str| repo::meta_get(c, k).unwrap();
    assert_eq!(m("user_id").as_deref(), Some(UID));
    assert_eq!(m("device_id").as_deref(), Some(DEV));
    assert_eq!(m("access_token").as_deref(), Some("acc"));
    assert_eq!(m("bundle_uploaded").as_deref(), Some("1"));
    assert_eq!(m("rn_import").as_deref(), Some("done"));
    // The identity seed reproduces the public key the SERVER holds for this device.
    let seed = cl_crypto::encoding::from_hex(&m("identity_seed_hex").unwrap()).unwrap();
    let sk = keys::ed25519_signing_key(&seed).unwrap();
    assert_eq!(b64(sk.verifying_key().as_bytes()), fx.identity_pub);
    // Prekeys: newest SPK first, its signature verifies; OTP ids not reused.
    let spk = repo::signed_prekeys(c).unwrap();
    assert_eq!(spk[0].id, 2);
    assert_eq!(spk[0].pub_b64, fx.spk_pub);
    assert!(identity::verify_signed_prekey(&fx.identity_pub, &spk[0].pub_b64, spk[0].sig_b64.as_deref().unwrap()));
    assert_eq!(repo::prekey_count(c, "otp").unwrap(), 97);
    assert_eq!(repo::max_prekey_id(c, "otp").unwrap(), 100, "ids 98..100 were consumed by RN and must not be reissued");
    assert_eq!(m("channel_keys:chan1").unwrap().contains("keyHex"), true);
    assert_eq!(m("setting:privacy.screen_capture_protection").as_deref(), Some("true"));
    // History.
    let convs = repo::conversations(c).unwrap();
    assert_eq!(convs.len(), 1, "the conversation RN had left is not imported");
    let msgs = repo::messages(c, "c1", 50).unwrap();
    assert_eq!(msgs.len(), 4);
    assert!(repo::message(c, "cm1").unwrap().is_some(), "id = client_msg_id");
    assert_eq!(repo::message(c, "m2").unwrap().unwrap().status, "sent");
    assert_eq!(repo::message(c, "cm1").unwrap().unwrap().status, "received");
    assert_eq!(repo::message(c, "cm3").unwrap().unwrap().status, "pending");
    assert_eq!(repo::outbox_due(c, i64::MAX).unwrap().len(), 1);
    assert!(repo::message(c, "cm4").unwrap().unwrap().placeholder);
    assert_eq!(repo::message(c, "cs1").unwrap().unwrap().conversation_id, "chan1");
    assert_eq!(repo::server_id_of(c, "cs1").unwrap().as_deref(), Some("s1"));
    assert_eq!(repo::reactions(c, "cm1").unwrap().len(), 1);
    assert_eq!(repo::pinned_ids(c, "c1").unwrap(), vec!["cm1".to_string()]);
    assert_eq!(cl_store::own::channel_saved_ids(c, "chan1").unwrap(), vec!["cs1".to_string()]);
    assert_eq!(repo::media(c, "att1").unwrap().unwrap().message_id, "cm1");
    assert_eq!(repo::user_name(c, "u2").unwrap().as_deref(), Some("Alice"));
    // RN read up to 2026-01-02; everything newer is mine or a placeholder, which never count.
    assert_eq!(repo::unread_count(c, "c1", UID).unwrap(), 0);
    assert_eq!(c.query_row("SELECT read_at FROM conversations WHERE id = 'c1'", [], |r| r.get::<_, String>(0)).unwrap(), "2026-01-02T00:00:00.000Z");

    assert_eq!(rn_files_hash(&fx), before, "RN files are never modified");
}

#[test]
fn second_run_is_a_no_op_and_cleanup_waits_for_done() {
    let fx = fixture();
    assert_eq!(cleanup(&fx.paths, UID, &fx.native, &NKEY), 0, "nothing imported yet");
    assert_eq!(run(req(&fx, &MASTER)).outcome, Outcome::Imported);
    assert_eq!(run(req(&fx, &MASTER)).outcome, Outcome::AlreadyImported);
    let removed = cleanup(&fx.paths, UID, &fx.native, &NKEY);
    assert_eq!(removed, 5, "db + 2 mmkv instances (+ their .crc)");
    assert!(detect(&fx.paths, UID).is_none());
}

#[test]
fn wrong_master_key_writes_nothing() {
    let fx = fixture();
    let r = run(req(&fx, &[8u8; 32]));
    assert!(matches!(r.outcome, Outcome::IdentityFailed(_)), "{:?}", r.outcome);
    let s = Store::open(&fx.native, &NKEY).unwrap();
    assert!(repo::meta_get(s.conn(), "user_id").unwrap().is_none());
    assert!(repo::meta_get(s.conn(), "rn_import").unwrap().is_none());
    assert_eq!(repo::prekey_count(s.conn(), "otp").unwrap(), 0);
}

#[test]
fn tampered_identity_aborts() {
    let fx = fixture();
    let k = rn_keys(&MASTER, UID).unwrap();
    // identity_pub that does not belong to identity_priv
    let other = keys::generate_ed25519();
    mmkv::fixture::write(&fx.paths.mmkv_dir, &rn_identity::keys_instance(UID), &k.keys_mmkv, &[
        ("identity_priv", &hex(&keys::generate_ed25519().to_bytes())), ("identity_pub", &b64(other.verifying_key().as_bytes())), ("registration_id", "5"),
    ]);
    assert!(matches!(run(req(&fx, &MASTER)).outcome, Outcome::IdentityFailed(_)));
}

#[test]
fn another_native_account_is_left_alone() {
    let fx = fixture();
    {
        let mut s = Store::open(&fx.native, &NKEY).unwrap();
        s.tx(|c| repo::meta_set(c, "user_id", "someone-else")).unwrap();
    }
    assert_eq!(run(req(&fx, &MASTER)).outcome, Outcome::NativeHasOtherAccount);
    assert!(detect(&fx.paths, UID).is_some());
}

#[test]
fn history_failure_keeps_identity_and_is_resumable() {
    let fx = fixture();
    // Break the RN database (wrong key for the file): identity must still import.
    let good = std::fs::read(fx.paths.db_file(UID)).unwrap();
    let mut bad = good.clone();
    for b in bad.iter_mut().take(64) {
        *b ^= 0xff;
    }
    std::fs::write(fx.paths.db_file(UID), bad).unwrap();
    let r = run(req(&fx, &MASTER));
    assert!(matches!(r.outcome, Outcome::HistoryPartial(_)), "{:?}", r.outcome);
    assert!(r.identity_imported);
    {
        let s = Store::open(&fx.native, &NKEY).unwrap();
        assert_eq!(repo::meta_get(s.conn(), "rn_import").unwrap().as_deref(), Some("identity"));
        assert_eq!(repo::meta_get(s.conn(), "user_id").unwrap().as_deref(), Some(UID));
    }
    // Repair and resume: history arrives, identity is not redone.
    std::fs::write(fx.paths.db_file(UID), good).unwrap();
    let r2 = run(req(&fx, &MASTER));
    assert_eq!(r2.outcome, Outcome::Imported);
    assert_eq!(r2.history.messages, 4);
}

#[test]
fn history_gives_up_after_three_attempts() {
    let fx = fixture();
    std::fs::write(fx.paths.db_file(UID), vec![1u8; 8192]).unwrap();
    for _ in 0..3 {
        assert!(matches!(run(req(&fx, &MASTER)).outcome, Outcome::HistoryPartial(_)));
    }
    assert_eq!(run(req(&fx, &MASTER)).outcome, Outcome::AlreadyImported);
}
