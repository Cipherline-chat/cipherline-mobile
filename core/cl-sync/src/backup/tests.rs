use std::path::PathBuf;

use cl_crypto::encoding::from_b64;
use cl_store::Store;
use serde_json::{json, Value};

use super::plan::plan_from_vault;
use super::restore::{apply_backup, open_backup, Format, NoBlobs};
use super::run::run_backup;
use super::BackupError;
use crate::history_vault::{export_vault, import_vault};

const ME: &str = "u-me";
const NOW: i64 = 1_800_000_000_000;
const PW: &str = "correct horse battery staple 7!";

fn store() -> Store {
    Store::open_in_memory(&[5; 32]).unwrap()
}

fn rows(s: &Store) -> i64 {
    s.conn().query_row("SELECT count(*) FROM messages", [], |r| r.get(0)).unwrap()
}

fn vault(extra_msgs: usize) -> Value {
    let mut msgs = vec![
        json!({"id": "m1", "content": {"type": "text", "text": "hi", "client_msg_id": "m1"}, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": "2026-09-30T23:59:59.000Z"}),
        json!({"id": "old", "content": {"type": "text", "text": "x".repeat(30_000), "client_msg_id": "old"}, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": "2026-08-15T10:00:00.000Z"}),
        json!({"id": "m2", "content": {"type": "text", "text": "yo", "client_msg_id": "m2"}, "sender_device_id": "d-me", "sender_user_id": ME, "timestamp": "2026-10-01T00:00:01.000Z"}),
    ];
    for i in 0..extra_msgs {
        let id = format!("x{i}");
        msgs.push(json!({"id": id, "content": {"type": "text", "text": format!("extra {i}"), "client_msg_id": id}, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": format!("2026-10-{:02}T10:00:00.000Z", 2 + i)}));
    }
    json!({
        "version": 4, "userId": ME, "deviceId": "d-me",
        "topics": [{"conversation_id": "c1", "type": "dm", "title": null, "other_user_id": "u-bob", "created_at": "2026-09-01T00:00:00.000Z"}],
        "history": {"c1": msgs},
    })
}

fn seeded(extra: usize) -> Store {
    let mut s = store();
    import_vault(&mut s, vault(extra).to_string().as_bytes(), ME, "d-me", NOW).unwrap();
    s
}

fn plan_of(s: &Store) -> super::plan::Plan {
    let ex = export_vault(s.conn(), ME, "d-me", None, NOW).unwrap();
    plan_from_vault(&ex.plaintext, ME, None).unwrap()
}

fn tmp() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Cipherline backup.enc");
    (d, p)
}

#[test]
fn phone_backup_restores_on_a_fresh_device() {
    let a = seeded(3);
    let plan = plan_of(&a);
    let (_d, path) = tmp();
    let out = run_backup(&path, PW, &plan, "2026-11-14T00:00:00.000Z").unwrap();
    assert!(!out.skipped);
    assert_eq!(out.generation, 1);

    let mut b = store();
    let opened = open_backup(&path, PW).unwrap();
    assert_eq!(opened.format, Format::V4);
    let r = apply_backup(&mut b, &opened, ME, "d-new", NOW, &mut NoBlobs).unwrap();
    assert_eq!(r.messages as i64, rows(&a));
    assert_eq!(rows(&b), rows(&a));
    // Restoring again changes nothing (merge, not replace).
    let again = apply_backup(&mut b, &opened, ME, "d-new", NOW, &mut NoBlobs).unwrap();
    assert_eq!(again.messages, 0);
    assert_eq!(rows(&b), rows(&a));
}

#[test]
fn unchanged_vault_skips_and_a_new_message_updates_in_place() {
    let a = seeded(3);
    let (_d, path) = tmp();
    let p1 = plan_of(&a);
    run_backup(&path, PW, &p1, "2026-11-14T00:00:00.000Z").unwrap();
    let before = std::fs::read(&path).unwrap();

    let skipped = run_backup(&path, PW, &plan_of(&a), "2026-11-14T00:05:00.000Z").unwrap();
    assert!(skipped.skipped);
    assert_eq!(std::fs::read(&path).unwrap(), before, "a skipped run writes nothing");

    // One more message in October: one dm bucket changes, meta and September are carried.
    let mut a2 = seeded(3);
    let newer = json!({"version": 4, "userId": ME, "deviceId": "d-me", "topics": [], "history": {"c1": [
        {"id": "late", "content": {"type": "text", "text": "late", "client_msg_id": "late"}, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": "2026-10-20T10:00:00.000Z"}]}});
    import_vault(&mut a2, newer.to_string().as_bytes(), ME, "d-me", NOW).unwrap();
    let out = run_backup(&path, PW, &plan_of(&a2), "2026-11-14T01:00:00.000Z").unwrap();
    assert!(!out.skipped && !out.compacted);
    assert_eq!(out.generation, 2);
    assert_eq!(out.updated, 1, "only the changed month is rewritten");
    assert_eq!(out.carried, out.records - 1);
    let after = std::fs::read(&path).unwrap();
    assert_eq!(&after[..24], &before[..24], "header prefix (magic, salt, iterations) is untouched");
    assert!(after.len() > before.len());

    let mut b = store();
    let r = apply_backup(&mut b, &open_backup(&path, PW).unwrap(), ME, "d-new", NOW, &mut NoBlobs).unwrap();
    assert_eq!(r.messages as i64, rows(&a2));
}

#[test]
fn wrong_passphrase_wrong_account_and_non_backups_never_touch_the_file() {
    let a = seeded(1);
    let (_d, path) = tmp();
    run_backup(&path, PW, &plan_of(&a), "2026-11-14T00:00:00.000Z").unwrap();
    let before = std::fs::read(&path).unwrap();
    let plan = plan_of(&seeded(2));
    assert_eq!(run_backup(&path, "nope", &plan, "t").unwrap_err(), BackupError::FolderHoldsOtherBackup);
    let mut other = plan_from_vault(&export_vault(a.conn(), ME, "d-me", None, NOW).unwrap().plaintext, "someone-else", None).unwrap();
    other.user_id = "someone-else".into();
    assert_eq!(run_backup(&path, PW, &other, "t").unwrap_err(), BackupError::FolderHoldsOtherBackup);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let junk = path.with_file_name("junk.enc");
    std::fs::write(&junk, b"this is not a backup file at all, just text.").unwrap();
    assert_eq!(run_backup(&junk, PW, &plan, "t").unwrap_err(), BackupError::NotABackup);

    // Restoring into a different account is refused and writes nothing.
    let mut b = store();
    let opened = open_backup(&path, PW).unwrap();
    assert_eq!(apply_backup(&mut b, &opened, "u-someone-else", "d", NOW, &mut NoBlobs).unwrap_err(), BackupError::WrongAccount);
    assert_eq!(rows(&b), 0);
    assert_eq!(open_backup(&path, "nope").err(), Some(BackupError::WrongPassphrase));
}

#[test]
fn corrupted_record_is_a_clean_error_and_the_previous_generation_survives() {
    let a = seeded(2);
    let (_d, path) = tmp();
    let p1 = plan_of(&a);
    run_backup(&path, PW, &p1, "2026-11-14T00:00:00.000Z").unwrap();
    let gen1 = std::fs::read(&path).unwrap();

    // Corrupt a message record's ciphertext: the index still opens, the restore stops cleanly, nothing is written.
    let o = open_backup(&path, PW).unwrap();
    assert_eq!(o.records, 4);
    let mut bad = gen1.clone();
    bad[112 + 20] ^= 1; // inside the first record (meta)
    let bad_path = path.with_file_name("bad.enc");
    std::fs::write(&bad_path, &bad).unwrap();
    let mut b = store();
    let err = apply_backup(&mut b, &open_backup(&bad_path, PW).unwrap(), ME, "d", NOW, &mut NoBlobs).unwrap_err();
    assert!(matches!(err, BackupError::Damaged(_)), "{err:?}");
    assert_eq!(rows(&b), 0);

    // A run that dies mid-way (appended bytes, no commit) leaves the previous generation readable.
    let mut torn = gen1.clone();
    torn.extend_from_slice(&[7u8; 300]);
    let torn_path = path.with_file_name("torn.enc");
    std::fs::write(&torn_path, &torn).unwrap();
    let mut c = store();
    let r = apply_backup(&mut c, &open_backup(&torn_path, PW).unwrap(), ME, "d", NOW, &mut NoBlobs).unwrap();
    assert_eq!(r.messages as i64, rows(&a));
}

#[test]
fn dead_space_over_30_percent_compacts() {
    let a = seeded(0);
    let (_d, path) = tmp();
    run_backup(&path, PW, &plan_of(&a), "t0").unwrap();
    let mut compacted = false;
    for i in 0..12 {
        // Each run changes the meta record (a status) and nothing else, so dead space grows.
        let ex = export_vault(a.conn(), ME, "d-me", None, NOW).unwrap();
        let plan = plan_from_vault(&ex.plaintext, ME, Some(&json!({"userStatus": {"text": format!("status {i} {}", "z".repeat(3000))}}).to_string())).unwrap();
        let out = run_backup(&path, PW, &plan, &format!("t{i}")).unwrap();
        compacted |= out.compacted;
        if out.compacted {
            assert_eq!(out.generation, 1, "a compaction is a fresh write");
            assert_eq!(out.dead_bytes, 0);
        }
    }
    assert!(compacted, "dead space never triggered a compaction");
    let o = open_backup(&path, PW).unwrap();
    assert!(o.generation >= 1);
}

#[test]
fn desktop_written_v4_backup_restores_on_the_phone() {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-vectors/backup-container-v4.json")).unwrap()).unwrap();
    let user = v["userId"].as_str().unwrap();
    let pw = v["password"].as_str().unwrap();
    let (_d, path) = tmp();
    std::fs::write(&path, from_b64(v["gen2"]["container_b64"].as_str().unwrap()).unwrap()).unwrap();
    let mut s = store();
    let opened = open_backup(&path, pw).unwrap();
    assert_eq!((opened.format, opened.generation), (Format::V4, 2));
    let r = apply_backup(&mut s, &opened, user, "phone", NOW, &mut NoBlobs).unwrap();
    assert_eq!(r.messages, 4, "3 DM rows + 1 channel row from the desktop vault: {r:?}");
    assert_eq!(rows(&s), 4);
    assert!(r.settings_json.contains("dnd"), "desktop settings come back for the platform: {}", r.settings_json);
    let mut s2 = store();
    assert_eq!(apply_backup(&mut s2, &opened, "11111111-1111-4111-8111-999999999999", "p", NOW, &mut NoBlobs).unwrap_err(), BackupError::WrongAccount);
    assert_eq!(rows(&s2), 0);
}

#[test]
fn legacy_v2_full_vault_restores_and_chunk_manifests_are_explained() {
    let (_d, path) = tmp();
    let v = vault(1);
    std::fs::write(&path, cl_crypto::blob::encrypt_backup_v2(PW, v.to_string().as_bytes()).unwrap()).unwrap();
    let mut s = store();
    let opened = open_backup(&path, PW).unwrap();
    assert_eq!(opened.format, Format::V2);
    let r = apply_backup(&mut s, &opened, ME, "d", NOW, &mut NoBlobs).unwrap();
    assert_eq!(r.messages, 4);
    assert_eq!(open_backup(&path, "wrong").err(), Some(BackupError::WrongPassphrase));
    // chunked manifest
    let manifest = json!({"v": 1, "userId": ME, "chunks": [{"id": "x"}]});
    std::fs::write(&path, cl_crypto::blob::encrypt_backup_v2(PW, manifest.to_string().as_bytes()).unwrap()).unwrap();
    assert_eq!(open_backup(&path, PW).err(), Some(BackupError::ChunkedManifest));
}

#[test]
fn passphrase_policy_matches_desktop() {
    use super::judge_passphrase;
    assert!(judge_passphrase("", None, &[]).is_err());
    assert!(judge_passphrase("password123", None, &[]).unwrap_err().starts_with("Choose a stronger passphrase"));
    assert!(judge_passphrase("cipherline", None, &[]).is_err(), "the product's own name is guessable");
    assert!(judge_passphrase("correct horse battery staple 7!", None, &[]).is_ok());
    // A weak passphrase the device already has saved keeps working.
    assert!(judge_passphrase("password123", Some("password123"), &[]).is_ok());
}

/// Cross-compat fixture for the desktop-reader oracle (`oracle/backup-v4.mjs read`): when
/// `CL_BACKUP_ORACLE_OUT` names a directory, write a phone-made generation 1 and the in-place
/// generation 2 there. The oracle then opens them with the REAL desktop `openContainer`.
#[test]
fn writes_phone_backups_for_the_desktop_oracle() {
    let Ok(dir) = std::env::var("CL_BACKUP_ORACLE_OUT") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("phone.enc");
    let _ = std::fs::remove_file(&path);
    let a = seeded(3);
    run_backup(&path, PW, &plan_of(&a), "2026-11-14T00:00:00.000Z").unwrap();
    std::fs::copy(&path, dir.join("phone-gen1.enc")).unwrap();
    let mut a2 = seeded(3);
    let newer = json!({"version": 4, "userId": ME, "deviceId": "d-me", "topics": [], "history": {"c1": [
        {"id": "late", "content": {"type": "text", "text": "late", "client_msg_id": "late"}, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": "2026-10-20T10:00:00.000Z"}]}});
    import_vault(&mut a2, newer.to_string().as_bytes(), ME, "d-me", NOW).unwrap();
    let out = run_backup(&path, PW, &plan_of(&a2), "2026-11-14T01:00:00.000Z").unwrap();
    assert_eq!(out.generation, 2);
    std::fs::copy(&path, dir.join("phone-gen2.enc")).unwrap();
    std::fs::write(dir.join("phone.json"), json!({"password": PW, "userId": ME, "messages_gen1": rows(&a), "messages_gen2": rows(&a2)}).to_string()).unwrap();
}

#[test]
fn blob_records_round_trip_carry_and_reach_the_sink() {
    use super::restore::BlobSink;
    struct Rec(Vec<(String, String, Vec<u8>)>);
    impl BlobSink for Rec {
        fn blob(&mut self, kind: &str, key: &str, bytes: &[u8], _: &serde_json::Map<String, Value>) -> bool {
            self.0.push((kind.into(), key.into(), bytes.to_vec()));
            kind != "sound"
        }
    }
    let a = seeded(1);
    let d = tempfile::tempdir().unwrap();
    let att = d.path().join("att1.enc");
    let gif = d.path().join("g1.enc");
    std::fs::write(&att, vec![7u8; 50_000]).unwrap();
    std::fs::write(&gif, b"sealed-gif-bytes").unwrap();
    let blobs = || vec![("att:att1".to_owned(), att.clone()), ("gif:g1".to_owned(), gif.clone()), ("sound:ding.wav".to_owned(), gif.clone()), ("att:gone".to_owned(), d.path().join("missing.enc"))];
    let mut plan = plan_of(&a);
    plan.add_blobs(blobs());
    let (_d2, path) = tmp();
    let out = run_backup(&path, PW, &plan, "t0").unwrap();
    assert_eq!(out.records, 4 + 3, "meta + 3 history buckets + 3 readable blobs; the missing file is left out");

    // Unchanged blobs are carried by reference on the next change, never re-read.
    std::fs::remove_file(&att).unwrap();
    let mut plan2 = plan_of(&seeded(2));
    plan2.add_blobs(blobs());
    let out2 = run_backup(&path, PW, &plan2, "t1").unwrap();
    assert!(!out2.skipped);
    assert_eq!(out2.updated, 1, "only the changed history bucket is rewritten");

    let mut s = store();
    let mut sink = Rec(vec![]);
    let r = apply_backup(&mut s, &open_backup(&path, PW).unwrap(), ME, "d", NOW, &mut sink).unwrap();
    assert_eq!((r.blobs_applied, r.blob_records_not_applied), (2, 1), "the sink declined the sound");
    assert_eq!(sink.0[0].0, "sound", "sounds are applied first");
    assert!(sink.0.iter().any(|(k, id, b)| k == "att" && id == "att1" && b.len() == 50_000), "the att file was gone at the 2nd run but the earlier copy was carried");
    assert!(sink.0.iter().any(|(k, id, b)| k == "gif" && id == "g1" && b == b"sealed-gif-bytes"));
}
