//! Passkeys and recovery: every state transition and every refusal code, with real engines over real HTTP against the in-process fake of the
//! server (`near/fake/auth.rs`, derived from the monorepo branch `near-api-v11`) and a software authenticator (`near/fake/soft.rs`) standing in for the
//! platform. The fake VERIFIES the WebAuthn objects (EdDSA signature, origin, rpIdHash, UV flag, counter); what it does not mirror is listed in its header.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::{keys as k, Engine, EngineConfig};
use crate::near::fake::soft::SoftAuthenticator;
use crate::near::fake::{Account, FakeServer, EMAIL_CODE};
use crate::passkeys::{check_response, classify, classify_login_failure, codes, factor_status_of, AuthError, StepUp};
use crate::recovery::{recovery_signin_json, RecoveryPhase as P};

const USER: &str = "uuuuuuuu-0000-0000-0000-0000000000a1";
const PW: &str = "Correct-Horse-Battery-9";
const TOTP: &str = "123456";
const BACKUP: &str = "bkup-bkup-bkup-bk";

fn engine(fake: &FakeServer, dir: &std::path::Path, db: Option<PathBuf>) -> Arc<Engine> {
    Engine::open(EngineConfig {
        db_path: db, db_key: [8; 32],
        api: cl_net::ApiConfig { base_url: fake.base_url(), ws_url: fake.ws_url(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "Test phone".into(), media_dir: Some(dir.join("media")),
    }).unwrap()
}

struct Rig { fake: FakeServer, a: Arc<Engine>, _dir: tempfile::TempDir }

/// An account with one approved device (`dev-A`, the approver) and, when `totp`, an authenticator app and a backup code.
async fn rig(totp: bool) -> Rig {
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    fake.auth(|s| s.add_account(Account {
        user_id: USER.into(), username: "pat".into(), email: "pat@example.test".into(), password: PW.into(),
        totp_code: totp.then(|| TOTP.into()), backup_code: totp.then(|| BACKUP.into()), email_verified: true,
    }));
    let dir = tempfile::tempdir().unwrap();
    let a = engine(&fake, dir.path(), None);
    a.ensure_identity().unwrap();
    a.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, USER).unwrap(); repo::meta_set(s.conn(), k::DEVICE_ID, "dev-A").unwrap(); });
    a.api.set_device_id(Some("dev-A".into()));
    let tok = fake.add_device(USER, "dev-A", &a.identity_pub_b64().unwrap(), "Approver phone");
    a.api.set_tokens(Some(cl_net::TokenPair { access: tok, refresh: "r".into() }));
    Rig { fake, a, _dir: dir }
}

impl Rig {
    /// A brand-new phone (its own database file, so a restart can be simulated).
    fn new_phone(&self) -> (Arc<Engine>, tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("cl.db");
        (engine(&self.fake, d.path(), Some(db.clone())), d, db)
    }
    fn step(&self) -> StepUp { StepUp { code: Some(TOTP.into()), password: None } }
    async fn add_passkey(&self, soft: &mut SoftAuthenticator, label: &str) -> crate::passkeys::PasskeyView {
        let c = self.a.passkey_register_begin(&self.step()).await.unwrap();
        let r = soft.create(&c.options_json).unwrap();
        self.a.passkey_register_finish(&r, Some(label)).await.unwrap()
    }
}

fn refused(e: AuthError) -> String { e.code().unwrap_or_else(|| panic!("not a refusal: {e:?}")).to_owned() }

// ═══ the codes ═══════════════════════════════════════════════════════════════════════════════

#[test]
fn every_code_is_unique_snake_case_and_listed() {
    let mut seen = std::collections::HashSet::new();
    for c in codes::ALL {
        assert!(seen.insert(*c), "duplicate code {c}");
        assert!(!c.is_empty() && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'), "{c} is not snake_case");
    }
    assert_eq!(codes::ALL.len(), 41, "adding a code means adding it to ALL, to the hand-off and to a test");
}

#[test]
fn a_status_code_without_a_server_code_maps_to_a_generic_one_and_a_listed_server_code_passes_through() {
    let api = |status: u16, code: Option<&str>| cl_net::NetError::Api { status, message: "m".into(), code: code.map(str::to_owned), retry_after: Some(3) };
    for (status, code, want) in [
        (400, Some("Bad Request"), codes::INVALID_REQUEST), (401, Some("Unauthorized"), codes::NOT_SIGNED_IN), (403, None, codes::FORBIDDEN), (404, None, codes::NOT_FOUND),
        (429, None, codes::RATE_LIMITED), (503, None, codes::SERVER_ERROR), (418, None, codes::REQUEST_FAILED),
        // Nest's own reason phrase is not a code even when it is in the `error` field
        (403, Some("Forbidden"), codes::FORBIDDEN),
        (409, Some("passkey_limit"), codes::PASSKEY_LIMIT), (409, Some("passkey_exists"), codes::PASSKEY_EXISTS), (409, Some("last_recovery_factor"), codes::LAST_RECOVERY_FACTOR),
        (403, Some("device_not_approved"), codes::DEVICE_NOT_APPROVED), (400, Some("passkey_challenge_invalid"), codes::PASSKEY_CHALLENGE_INVALID),
        (400, Some("passkey_verification_failed"), codes::PASSKEY_VERIFICATION_FAILED), (403, Some("recovery_factor_required"), codes::RECOVERY_FACTOR_REQUIRED),
        (403, Some("recovery_denied"), codes::RECOVERY_DENIED), (403, Some("recovery_limit"), codes::RECOVERY_LIMIT),
        // v14: a session that is still not bound after the core's own re-registration reads as "not an approved device"
        (403, Some("device_session_required"), codes::DEVICE_NOT_APPROVED), (404, Some("device_approval_expired"), codes::DEVICE_APPROVAL_EXPIRED),
        (403, Some("device_approval_required"), codes::DEVICE_APPROVAL_REQUIRED), (403, Some("device_approval_bad_signature"), codes::DEVICE_APPROVAL_BAD_SIGNATURE),
        // an unknown "code" never leaks through
        (409, Some("something_new"), codes::REQUEST_FAILED),
    ] {
        let e = classify(&api(status, code));
        assert_eq!(e.code(), Some(want), "{status} {code:?}");
        if let AuthError::Refused { retry_after_s, .. } = e { assert_eq!(retry_after_s, Some(3), "Retry-After rides along"); }
    }
    assert!(matches!(classify(&cl_net::NetError::Timeout), AuthError::Network(_)));
    assert_eq!(classify(&cl_net::NetError::NotSignedIn).code(), Some(codes::NOT_SIGNED_IN));
}

use cl_net::NetError as Ne;

#[test]
fn login_refusals_are_told_apart_by_route_and_by_the_servers_fixed_prefixes() {
    let e = |status, msg: &str| Ne::Api { status, message: msg.into(), code: Some("Unauthorized".into()), retry_after: None };
    for (second, msg, want) in [
        (false, "Invalid credentials", codes::INVALID_CREDENTIALS), (false, "Account locked. Try again in 5 minutes.", codes::ACCOUNT_LOCKED),
        (false, "Account disabled", codes::ACCOUNT_DISABLED), (true, "Invalid or expired code.", codes::CODE_INVALID),
        (true, "Too many attempts. Try again in 3 minutes.", codes::TOO_MANY_ATTEMPTS), (true, "Login session expired. Sign in again.", codes::LOGIN_SESSION_EXPIRED),
    ] {
        assert_eq!(classify_login_failure(&e(401, msg), second).code(), Some(want), "{msg}");
    }
    assert_eq!(classify_login_failure(&e(429, "slow down"), false).code(), Some(codes::RATE_LIMITED));
}

// ═══ the response check ═════════════════════════════════════════════════════════════════════════

fn cdata(kind: &str, challenge: &str) -> String { crate::near::fake::soft::b64u(json!({ "type": kind, "challenge": challenge, "origin": "https://cipherline.chat" }).to_string().as_bytes()) }
fn cred(kind: &str, challenge: &str) -> String { json!({ "id": "abc", "rawId": "abc", "type": "public-key", "response": { "clientDataJSON": cdata(kind, challenge) } }).to_string() }

#[test]
fn a_platform_response_is_checked_against_the_challenge_the_core_handed_out() {
    assert!(check_response(&cred("webauthn.create", "Chal-1_x"), "Chal-1_x", false).is_ok());
    assert!(check_response(&cred("webauthn.get", "Chal-1_x"), "Chal-1_x", true).is_ok());
    // padding / alphabet differences of the same challenge are not a mismatch
    assert!(check_response(&cred("webauthn.get", "ab+/=="), "ab-_", true).is_ok());
    assert_eq!(check_response(&cred("webauthn.create", "other"), "Chal-1_x", false).unwrap_err().code(), Some(codes::PASSKEY_CHALLENGE_MISMATCH));
    // a sign-in answer to a registration ceremony, and the reverse
    assert_eq!(check_response(&cred("webauthn.get", "Chal-1_x"), "Chal-1_x", false).unwrap_err().code(), Some(codes::PASSKEY_RESPONSE_INVALID));
    assert_eq!(check_response(&cred("webauthn.create", "Chal-1_x"), "Chal-1_x", true).unwrap_err().code(), Some(codes::PASSKEY_RESPONSE_INVALID));
    for junk in ["", "not json", "{}", r#"{"id":"","type":"public-key","response":{"clientDataJSON":"e30"}}"#, r#"{"id":"a","type":"other","response":{"clientDataJSON":"e30"}}"#,
                 r#"{"id":"a","type":"public-key","response":{}}"#, r#"{"id":"a","type":"public-key","response":{"clientDataJSON":"!!!"}}"#] {
        assert_eq!(check_response(junk, "c", false).unwrap_err().code(), Some(codes::PASSKEY_RESPONSE_INVALID), "{junk:?}");
    }
}

#[test]
fn the_recovery_alert_notice_keeps_only_clean_capped_fields_and_known_methods() {
    let ok = recovery_signin_json(&json!({ "device_id": "d1", "device_name": "Pa\u{7}t's phone", "platform": "android", "method": "authenticator", "at": "2026-11-20T10:00:00Z", "x": 1 })).unwrap();
    let v: Value = serde_json::from_str(&ok).unwrap();
    assert_eq!(v["device_name"], "Pat's phone");
    assert!(v.get("x").is_none());
    assert!(recovery_signin_json(&json!({ "device_id": "d", "device_name": "n", "method": "email", "at": "t" })).is_none(), "an unknown method is dropped");
    assert!(recovery_signin_json(&json!({ "device_id": "d", "device_name": 5, "method": "passkey", "at": "t" })).is_none());
    for m in ["passkey", "authenticator", "authenticator_idle"] { assert!(recovery_signin_json(&json!({ "device_id": "d", "device_name": "n", "method": m, "at": "t" })).is_some()); }
}

#[test]
fn the_set_up_prompt_follows_the_factor_status_and_its_snooze() {
    let me = |has: Option<bool>, required: bool| {
        let mut v = json!({ "passkeys_enabled": true, "recovery_factor_required": required });
        if let Some(h) = has { v["has_recovery_factor"] = json!(h); v["recovery_factors"] = if h { json!(["authenticator"]) } else { json!([]) }; }
        v
    };
    let now = 1_000_000;
    // an older server sends nothing: nothing is known and nobody is nagged
    let old = factor_status_of(&json!({ "username": "x" }), None, now);
    assert!(!old.known && !old.needs_factor && !old.prompt_due);
    let none = factor_status_of(&me(Some(false), false), None, now);
    assert!((none.known, none.needs_factor, none.prompt_due, none.dismissible) == (true, true, true, true) && none.step_up == "password");
    let have = factor_status_of(&me(Some(true), false), None, now);
    assert!(have.has_factor && !have.needs_factor && !have.prompt_due && have.step_up == "code" && have.factors == ["authenticator"]);
    // dismissed: quiet until the snooze ends
    let snoozed = factor_status_of(&me(Some(false), false), Some(now + 5), now);
    assert!(snoozed.needs_factor && !snoozed.prompt_due && snoozed.snoozed_until_ms == Some(now + 5));
    assert!(factor_status_of(&me(Some(false), false), Some(now - 1), now).prompt_due, "an old snooze is over");
    // required by the server: always asked for, never dismissible
    let req = factor_status_of(&me(Some(false), true), Some(now + 5), now);
    assert!(req.prompt_due && !req.dismissible);
}

// ═══ passkey management ═════════════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passkey_is_added_listed_renamed_and_removed() {
    let r = rig(true).await;
    assert!(r.a.passkeys_list().await.unwrap().is_empty());
    let mut soft = SoftAuthenticator::default();
    let c = r.a.passkey_register_begin(&r.step()).await.unwrap();
    assert_eq!(c.expires_in_s, 120);
    let opts: Value = serde_json::from_str(&c.options_json).unwrap();
    assert_eq!(opts["rp"]["id"], "cipherline.chat", "the platform gets the server's options unchanged");
    assert_eq!(opts["authenticatorSelection"]["residentKey"], "required");
    let v = r.a.passkey_register_finish(&soft.create(&c.options_json).unwrap(), Some("  My phone  ")).await.unwrap();
    assert_eq!((v.label.as_str(), v.flagged), ("My phone", false));
    assert_eq!(r.a.passkeys_list().await.unwrap().len(), 1);
    let renamed = r.a.passkey_rename(&v.id, "Work laptop").await.unwrap();
    assert_eq!(renamed.label, "Work laptop");
    // the factor status now lists both
    let st = r.a.recovery_factor_status().await.unwrap();
    assert!(st.known && st.has_factor && st.factors == ["authenticator", "passkey"] && !st.prompt_due, "{st:?}");
    r.a.passkey_remove(&v.id, &r.step()).await.unwrap();
    assert!(r.a.passkeys_list().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wrong_proof_is_step_up_failed_and_is_sent_exactly_once() {
    let r = rig(true).await;
    let e = r.a.passkey_register_begin(&StepUp { code: Some("000000".into()), password: None }).await.unwrap_err();
    assert_eq!(refused(e), codes::STEP_UP_FAILED);
    assert_eq!(r.fake.auth(|a| a.step_up_failures), 1, "no refresh-and-resend: one wrong code spends one attempt, not two");
    // nothing typed at all is the same refusal
    assert_eq!(refused(r.a.passkey_register_begin(&StepUp::default()).await.unwrap_err()), codes::STEP_UP_FAILED);
    // and removing a passkey needs the proof too
    let mut soft = SoftAuthenticator::default();
    let v = r.add_passkey(&mut soft, "p").await;
    assert_eq!(refused(r.a.passkey_remove(&v.id, &StepUp { code: Some("999999".into()), password: None }).await.unwrap_err()), codes::STEP_UP_FAILED);
    assert_eq!(r.a.passkeys_list().await.unwrap().len(), 1, "still there");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_account_without_an_authenticator_steps_up_with_its_password() {
    let r = rig(false).await;
    assert_eq!(r.a.recovery_factor_status().await.unwrap().step_up, "password");
    let c = r.a.passkey_register_begin(&StepUp { code: None, password: Some(PW.into()) }).await.unwrap();
    let mut soft = SoftAuthenticator::default();
    r.a.passkey_register_finish(&soft.create(&c.options_json).unwrap(), None).await.unwrap();
    assert_eq!(r.a.passkeys_list().await.unwrap()[0].label, "Passkey", "the server's default label");
    assert_eq!(refused(r.a.passkey_register_begin(&StepUp { code: None, password: Some("nope".into()) }).await.unwrap_err()), codes::STEP_UP_FAILED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_to_a_different_challenge_or_no_challenge_is_refused_without_sending() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    let first = r.a.passkey_register_begin(&r.step()).await.unwrap();
    let stale = soft.create(&first.options_json).unwrap();
    let _second = r.a.passkey_register_begin(&r.step()).await.unwrap(); // supersedes the first ceremony
    let hits = r.fake.hits("passkeys");
    assert_eq!(refused(r.a.passkey_register_finish(&stale, None).await.unwrap_err()), codes::PASSKEY_CHALLENGE_MISMATCH);
    assert_eq!(r.fake.hits("passkeys"), hits, "the mismatch was caught locally: nothing reached the server");
    // the ceremony was consumed by that attempt
    assert_eq!(refused(r.a.passkey_register_finish(&stale, None).await.unwrap_err()), codes::PASSKEY_CHALLENGE_EXPIRED);
    // junk
    let _ = r.a.passkey_register_begin(&r.step()).await.unwrap();
    assert_eq!(refused(r.a.passkey_register_finish("{}", None).await.unwrap_err()), codes::PASSKEY_RESPONSE_INVALID);
    // cancelled sheet: nothing to finish
    let _ = r.a.passkey_register_begin(&r.step()).await.unwrap();
    r.a.passkey_ceremony_cancel();
    assert_eq!(refused(r.a.passkey_register_finish(&stale, None).await.unwrap_err()), codes::PASSKEY_CHALLENGE_EXPIRED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ceremony_that_ran_out_is_expired_locally() {
    let r = rig(true).await;
    *r.a.passkeys.ttl.lock().unwrap() = Duration::from_millis(80);
    let mut soft = SoftAuthenticator::default();
    let c = r.a.passkey_register_begin(&r.step()).await.unwrap();
    let resp = soft.create(&c.options_json).unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let hits = r.fake.hits("passkeys");
    assert_eq!(refused(r.a.passkey_register_finish(&resp, None).await.unwrap_err()), codes::PASSKEY_CHALLENGE_EXPIRED);
    assert_eq!(r.fake.hits("passkeys"), hits);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_server_side_challenge_rules_surface_as_their_own_codes() {
    let r = rig(true).await;
    // a server that already forgot the challenge (120 s passed there, or it was replayed)
    let mut soft = SoftAuthenticator::default();
    let c = r.a.passkey_register_begin(&r.step()).await.unwrap();
    let resp = soft.create(&c.options_json).unwrap();
    r.fake.auth(|a| a.passkey_ttl_ms = -1);
    // (the fake's challenge was minted with the old ttl; mint a short one for this check instead)
    r.fake.auth(|a| a.passkey_ttl_ms = 120_000);
    let c2 = r.a.passkey_register_begin(&r.step()).await.unwrap();
    let resp2 = SoftAuthenticator::default().create(&c2.options_json).unwrap();
    r.fake.auth(|a| a.drop_challenges());
    assert_eq!(refused(r.a.passkey_register_finish(&resp2, None).await.unwrap_err()), codes::PASSKEY_CHALLENGE_INVALID);
    let _ = (c, resp);
    // origin / UV / signature trouble is passkey_verification_failed
    let c3 = r.a.passkey_register_begin(&r.step()).await.unwrap();
    let mut bad_origin = SoftAuthenticator::new("https://evil.example");
    assert_eq!(refused(r.a.passkey_register_finish(&bad_origin.create(&c3.options_json).unwrap(), None).await.unwrap_err()), codes::PASSKEY_VERIFICATION_FAILED);
    let c4 = r.a.passkey_register_begin(&r.step()).await.unwrap();
    let mut no_uv = SoftAuthenticator::default();
    no_uv.uv = false;
    assert_eq!(refused(r.a.passkey_register_finish(&no_uv.create(&c4.options_json).unwrap(), None).await.unwrap_err()), codes::PASSKEY_VERIFICATION_FAILED, "user verification is required");
    assert!(r.a.passkeys_list().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_credential_twice_and_the_tenth_passkey_limit() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "one").await;
    // a second authenticator forced to reuse the credential id (the platform's exclude list would normally stop it first)
    let mut twin = SoftAuthenticator::default();
    twin.force_next_credential_id(soft.credential_ids()[0].as_str());
    twin.ignore_exclude_list();
    let c = r.a.passkey_register_begin(&r.step()).await.unwrap();
    assert_eq!(refused(r.a.passkey_register_finish(&twin.create(&c.options_json).unwrap(), None).await.unwrap_err()), codes::PASSKEY_EXISTS);
    for i in 1..10 { let mut s = SoftAuthenticator::default(); r.add_passkey(&mut s, &format!("p{i}")).await; }
    assert_eq!(r.a.passkeys_list().await.unwrap().len(), 10);
    assert_eq!(refused(r.a.passkey_register_begin(&r.step()).await.unwrap_err()), codes::PASSKEY_LIMIT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rename_and_remove_report_a_missing_passkey_and_a_bad_name() {
    let r = rig(true).await;
    let ghost = "00000000-0000-4000-8000-00000000ffff";
    assert_eq!(refused(r.a.passkey_rename(ghost, "x").await.unwrap_err()), codes::PASSKEY_NOT_FOUND);
    assert_eq!(refused(r.a.passkey_remove(ghost, &r.step()).await.unwrap_err()), codes::PASSKEY_NOT_FOUND);
    let hits = r.fake.hits("passkeys");
    assert_eq!(refused(r.a.passkey_rename(ghost, "   ").await.unwrap_err()), codes::INVALID_REQUEST);
    assert_eq!(r.fake.hits("passkeys"), hits, "an empty name never leaves the phone");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_last_recovery_factor_cannot_be_removed_when_the_server_requires_one() {
    let r = rig(false).await; // no authenticator: the only factor would be the passkey
    r.fake.auth(|a| a.factor_required = true);
    let mut soft = SoftAuthenticator::default();
    let c = r.a.passkey_register_begin(&StepUp { code: None, password: Some(PW.into()) }).await.unwrap();
    let v = r.a.passkey_register_finish(&soft.create(&c.options_json).unwrap(), None).await.unwrap();
    let e = r.a.passkey_remove(&v.id, &StepUp { code: None, password: Some(PW.into()) }).await.unwrap_err();
    assert_eq!(refused(e), codes::LAST_RECOVERY_FACTOR);
    assert_eq!(r.a.passkeys_list().await.unwrap().len(), 1);
    // and the set-up prompt cannot be dismissed while the server requires a factor and there is none
    r.fake.auth(|a| a.flag_passkeys(USER));
    let st = r.a.recovery_factor_status().await.unwrap();
    assert!(st.prompt_due && !st.dismissible, "a flagged passkey is no factor: {st:?}");
    assert_eq!(refused(r.a.recovery_factor_prompt_dismiss().await.unwrap_err()), codes::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn passkeys_switched_off_on_the_server_is_passkeys_unavailable() {
    let r = rig(true).await;
    r.fake.auth(|a| a.passkeys_enabled = false);
    assert_eq!(refused(r.a.passkeys_list().await.unwrap_err()), codes::PASSKEYS_UNAVAILABLE);
    assert_eq!(refused(r.a.passkey_register_begin(&r.step()).await.unwrap_err()), codes::PASSKEYS_UNAVAILABLE);
    assert_eq!(refused(r.a.passkey_login_begin(None).await.unwrap_err()), codes::PASSKEYS_UNAVAILABLE);
    assert_eq!(refused(r.a.passkey_rename("00000000-0000-4000-8000-000000000001", "x").await.unwrap_err()), codes::PASSKEYS_UNAVAILABLE, "a bare 404 is the flag, not a missing passkey");
    let st = r.a.recovery_factor_status().await.unwrap();
    assert!(!st.passkeys_enabled && st.factors == ["authenticator"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_an_approved_device_can_add_a_passkey() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "p").await;
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    n.recovery_submit_code(TOTP, false).await.unwrap();
    assert_eq!(n.recovery_state().phase, P::Waiting);
    assert_eq!(refused(n.passkey_register_begin(&StepUp { code: Some(TOTP.into()), password: None }).await.unwrap_err()), codes::DEVICE_NOT_APPROVED, "a waiting device cannot add a passkey");
}

// ═══ recovery by passkey ═══════════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passkey_recovers_the_account_at_once_and_the_other_devices_are_told() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "p").await;
    let (n, _d, _) = r.new_phone();
    assert_eq!(n.recovery_state().phase, P::Idle);
    n.recovery_begin_passkey(None).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.route.as_deref()), (P::NeedsPasskey, Some("passkey")));
    let opts: Value = serde_json::from_str(s.passkey_options_json.as_deref().unwrap()).unwrap();
    assert_eq!(opts["rpId"], "cipherline.chat");
    assert!(opts.get("allowCredentials").is_none(), "the server never lists credentials: a known and an unknown account look the same");
    n.recovery_passkey_finish(&soft.get(s.passkey_options_json.as_deref().unwrap()).unwrap()).await.unwrap();
    let s = n.recovery_state();
    assert_eq!(s.phase, P::Completed, "{s:#?}");
    assert_eq!(s.completed_by.as_deref(), Some("passkey"));
    assert!(s.offer_sign_out_others, "a recovery leaves the other devices signed in: offer to sign them out");
    assert!(!n.device_awaits_approval());
    assert_eq!(r.fake.auth(|a| a.approval_method(&n.device_id().unwrap())).as_deref(), Some("passkey"));
    assert!(r.fake.auth(|a| a.event_names()).contains(&"device:recovery_signin".to_string()), "the existing devices were told");
    assert_eq!(r.fake.hits("upload_bundle"), 1, "the new device published its keys: it is a full device now");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passkey_for_a_named_account_works_and_one_for_another_account_does_not() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "p").await;
    r.fake.auth(|s| s.add_account(Account { user_id: "u2".into(), username: "sam".into(), email: "sam@example.test".into(), password: PW.into(), totp_code: None, backup_code: None, email_verified: true }));
    let (n, _d, _) = r.new_phone();
    // named: the ceremony is bound to "sam", and pat's passkey is not sam's
    n.recovery_begin_passkey(Some("sam")).await.unwrap();
    let opts = n.recovery_state().passkey_options_json.unwrap();
    let e = n.recovery_passkey_finish(&soft.get(&opts).unwrap()).await.unwrap_err();
    assert_eq!(refused(e), codes::PASSKEY_SIGN_IN_FAILED);
    let s = n.recovery_state();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::Idle, Some(codes::PASSKEY_SIGN_IN_FAILED)), "back where the person can begin again");
    // an identifier nobody has fails the same way
    n.recovery_begin_passkey(Some("nobody@example.test")).await.unwrap();
    let opts = n.recovery_state().passkey_options_json.unwrap();
    assert_eq!(refused(n.recovery_passkey_finish(&soft.get(&opts).unwrap()).await.unwrap_err()), codes::PASSKEY_SIGN_IN_FAILED);
    // pat's own name works
    n.recovery_begin_passkey(Some("pat")).await.unwrap();
    let opts = n.recovery_state().passkey_options_json.unwrap();
    n.recovery_passkey_finish(&soft.get(&opts).unwrap()).await.unwrap();
    assert_eq!(n.recovery_state().phase, P::Completed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passkey_without_user_verification_or_with_a_cloned_counter_is_refused() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    let v = r.add_passkey(&mut soft, "p").await;
    let (n, _d, _) = r.new_phone();
    soft.uv = false;
    n.recovery_begin_passkey(None).await.unwrap();
    let o = n.recovery_state().passkey_options_json.unwrap();
    assert_eq!(refused(n.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap_err()), codes::PASSKEY_SIGN_IN_FAILED);
    soft.uv = true;
    // one good sign-in, then the authenticator reports an old counter: the server flags the credential
    n.recovery_begin_passkey(None).await.unwrap();
    let o = n.recovery_state().passkey_options_json.unwrap();
    n.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap();
    assert_eq!(n.recovery_state().phase, P::Completed);
    soft.rewind_counter(&soft.credential_ids()[0].clone());
    let (n2, _d2, _) = r.new_phone();
    n2.recovery_begin_passkey(None).await.unwrap();
    let o = n2.recovery_state().passkey_options_json.unwrap();
    assert_eq!(refused(n2.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap_err()), codes::PASSKEY_SIGN_IN_FAILED);
    let listed = r.a.passkeys_list().await.unwrap();
    assert!(listed.iter().find(|p| p.id == v.id).unwrap().flagged, "the owner sees it flagged and can remove it");
    assert!(!r.a.recovery_factor_status().await.unwrap().factors.contains(&"passkey".to_string()), "a flagged passkey is no recovery factor");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finishing_a_passkey_sign_in_with_no_ceremony_is_expired_and_a_wrong_one_is_a_mismatch() {
    let r = rig(true).await;
    let (n, _d, _) = r.new_phone();
    assert_eq!(refused(n.recovery_passkey_finish("{}").await.unwrap_err()), codes::PASSKEY_CHALLENGE_EXPIRED);
    assert_eq!(n.recovery_state().phase, P::Idle);
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "p").await;
    n.recovery_begin_passkey(None).await.unwrap();
    let o = n.recovery_state().passkey_options_json.unwrap();
    let good = soft.get(&o).unwrap();
    n.recovery_begin_passkey(None).await.unwrap(); // a newer ceremony: the old answer is for a different challenge
    assert_eq!(refused(n.recovery_passkey_finish(&good).await.unwrap_err()), codes::PASSKEY_CHALLENGE_MISMATCH);
}

// ═══ recovery by authenticator: the wait ═════════════════════════════════════════════════════════

async fn waiting_phone(r: &Rig) -> (Arc<Engine>, tempfile::TempDir, PathBuf) {
    let (n, d, db) = r.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    n.recovery_submit_code(TOTP, false).await.unwrap();
    (n, d, db)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_authenticator_route_asks_for_a_code_then_waits() {
    let r = rig(true).await;
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.code_kind.as_deref()), (P::NeedsCode, Some("totp")));
    // a wrong code stays on the code screen with its reason
    let e = n.recovery_submit_code("000000", false).await.unwrap_err();
    assert_eq!(refused(e), codes::CODE_INVALID);
    let s = n.recovery_state();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::NeedsCode, Some(codes::CODE_INVALID)));
    n.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n.recovery_state();
    assert_eq!(s.phase, P::Waiting, "{s:#?}");
    assert!(s.is_recovery && s.error_code.is_none() && s.route.as_deref() == Some("authenticator"));
    let due = s.due_at_ms.unwrap();
    assert!(due > cl_net::api::now_ms() + 23 * 3_600_000, "24 hours");
    assert!(s.remaining_s.unwrap() > 23 * 3600 && !s.ready);
    assert!(s.expires_at_ms.unwrap() > due, "claimable for a while after it is due");
    assert!(n.device_awaits_approval());
    assert!(r.fake.auth(|a| a.event_names()).contains(&"device:recovery_pending".to_string()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backup_code_is_the_same_route() {
    let r = rig(true).await;
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    assert_eq!(refused(n.recovery_submit_code("wrong-wrong-wrong", true).await.unwrap_err()), codes::CODE_INVALID);
    n.recovery_submit_code(BACKUP, true).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.route.as_deref(), s.is_recovery), (P::Waiting, Some("backup"), true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_wait_survives_an_app_restart_and_completes_when_due() {
    let r = rig(true).await;
    r.fake.auth(|a| a.recovery_wait_ms = 1500);
    let (n, d, db) = waiting_phone(&r).await;
    let before = n.recovery_state();
    assert_eq!(before.phase, P::Waiting);
    drop(n);
    // the app is killed and started again over the same encrypted database
    let n = engine(&r.fake, d.path(), Some(db));
    let s = n.recovery_state();
    assert_eq!(s.phase, P::Waiting, "rebuilt from what was stored, before any network: {s:#?}");
    assert_eq!((s.is_recovery, s.due_at_ms, s.started_ms), (true, before.due_at_ms, before.started_ms));
    assert_eq!(s.device_id, before.device_id);
    // not due yet: the server still says pending, the state says how long
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!(s.phase, P::Waiting);
    assert!(s.remaining_s.unwrap() >= 1 && !s.ready);
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let s = n.recovery_state();
    assert!((s.ready, s.remaining_s) == (true, Some(0)), "due: the next refresh completes it: {s:#?}");
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!(s.phase, P::Completed, "{s:#?}");
    assert_eq!(s.completed_by.as_deref(), Some("recovery_wait"));
    assert!(s.offer_sign_out_others);
    assert!(!n.device_awaits_approval());
    assert!(r.fake.auth(|a| a.event_names()).contains(&"device:recovery_signin".to_string()));
    // and nothing is left to rebuild
    drop(n);
    let n = engine(&r.fake, d.path(), Some(d.path().join("cl.db")));
    assert_eq!(n.recovery_state().phase, P::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sign_of_life_on_an_approved_device_cancels_a_due_recovery() {
    let r = rig(true).await;
    r.fake.auth(|a| a.recovery_wait_ms = 1200);
    let (n, _d, _) = waiting_phone(&r).await;
    r.fake.auth(|a| a.touch("dev-A"));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!(s.phase, P::Waiting, "the owner's device was active: the recovery does not complete by itself: {s:#?}");
    assert!(s.due_at_ms.is_none(), "no completion time any more: an approved device has to decide");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_account_recovers_at_once() {
    let r = rig(true).await;
    r.fake.auth(|a| a.idle = true);
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    n.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.completed_by.as_deref(), s.offer_sign_out_others), (P::Completed, Some("recovery_idle"), true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_existing_device_sees_the_alert_and_deny_ends_it_with_a_cooldown() {
    let r = rig(true).await;
    let (n, _d, _) = waiting_phone(&r).await;
    let alerts = r.a.recovery_alerts().await.unwrap();
    assert_eq!(alerts.len(), 1);
    let al = &alerts[0];
    assert_eq!((al.device_name.as_str(), al.platform.as_str()), ("Test phone", "android"));
    assert!(al.remaining_s > 23 * 3600 && al.due_at_ms.is_some() && al.requested_at_ms.is_some(), "{al:?}");
    assert_eq!(al.device_id, n.device_id().unwrap());
    assert!(!al.due_soon, "24 hours out: the first wake, not the second");
    // Deny
    r.a.recovery_deny(&al.device_id).await.unwrap();
    assert!(r.a.recovery_alerts().await.unwrap().is_empty());
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!(s.phase, P::Denied, "{s:#?}");
    assert_eq!(s.error_code.as_deref(), Some(codes::RECOVERY_DENIED));
    // the account takes no new AUTHENTICATOR recovery for a while: the same sign-in is now an ordinary request that another device must approve
    let (n2, _d2, _) = r.new_phone();
    n2.recovery_begin_password("pat", PW).await.unwrap();
    n2.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n2.recovery_state();
    assert_eq!((s.phase, s.is_recovery), (P::Waiting, false), "cooldown: no recovery wait, only ordinary approval: {s:#?}");
    assert!(s.approval_code.is_some(), "the six digits to read on the approving device");
    assert_eq!(refused(n2.recovery_open_wait().await.unwrap_err()), codes::RECOVERY_DENIED);
    assert_eq!(n2.recovery_state().error_code.as_deref(), Some(codes::RECOVERY_DENIED));
    // but a passkey still works
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "p").await;
    let (n3, _d3, _) = r.new_phone();
    n3.recovery_begin_passkey(None).await.unwrap();
    let o = n3.recovery_state().passkey_options_json.unwrap();
    n3.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap();
    assert_eq!(n3.recovery_state().phase, P::Completed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deny_refuses_what_is_not_a_recovery_in_progress() {
    let r = rig(true).await;
    assert_eq!(refused(r.a.recovery_deny("dev-nope").await.unwrap_err()), codes::REQUEST_NO_LONGER_PENDING);
    // an ordinary pending request (no recovery wait scheduled) cannot be "cancelled": the server says so
    let r2 = rig(false).await;
    let (n, _d, _) = r2.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    assert_eq!(n.recovery_state().code_kind.as_deref(), Some("email"));
    n.recovery_submit_code(EMAIL_CODE, false).await.unwrap();
    let id = n.device_id().unwrap();
    assert_eq!(refused(r2.a.recovery_deny(&id).await.unwrap_err()), codes::NO_RECOVERY_SCHEDULED);
    assert!(r2.a.recovery_alerts().await.unwrap().is_empty(), "an ordinary request is not a recovery alert");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn email_and_password_alone_cannot_open_a_recovery() {
    let r = rig(false).await;
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_password("pat@example.test", PW).await.unwrap();
    assert_eq!(refused(n.recovery_submit_code("000000", false).await.unwrap_err()), codes::CODE_INVALID);
    n.recovery_resend_email_code().await.unwrap();
    n.recovery_submit_code(EMAIL_CODE, false).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.is_recovery, s.route.as_deref()), (P::Waiting, false, Some("email")), "{s:#?}");
    assert_eq!(refused(n.recovery_open_wait().await.unwrap_err()), codes::RECOVERY_FACTOR_REQUIRED);
    assert_eq!(n.recovery_state().phase, P::Waiting, "still waiting for approval from another device");
    // the set-up prompt on the approver is what would have prevented this
    assert!(r.a.recovery_factor_status().await.unwrap().prompt_due);
    let after = r.a.recovery_factor_prompt_dismiss().await.unwrap();
    assert!(after.needs_factor && !after.prompt_due && after.snoozed_until_ms.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_password_step_reports_each_refusal_as_a_code() {
    let r = rig(true).await;
    let (n, _d, _) = r.new_phone();
    assert_eq!(refused(n.recovery_begin_password("pat", "wrong").await.unwrap_err()), codes::INVALID_CREDENTIALS);
    assert_eq!((n.recovery_state().phase, n.recovery_state().error_code.as_deref()), (P::Idle, Some(codes::INVALID_CREDENTIALS)));
    assert_eq!(refused(n.recovery_begin_password("nobody", PW).await.unwrap_err()), codes::INVALID_CREDENTIALS);
    // a code before any password, or after the login session lapsed
    assert_eq!(refused(n.recovery_submit_code(TOTP, false).await.unwrap_err()), codes::WRONG_STATE);
    assert_eq!(refused(n.recovery_resend_email_code().await.unwrap_err()), codes::WRONG_STATE);
    n.recovery_begin_password("pat", PW).await.unwrap();
    r.fake.auth(|a| a.forget_login_sessions());
    assert_eq!(refused(n.recovery_submit_code(TOTP, false).await.unwrap_err()), codes::LOGIN_SESSION_EXPIRED);
    assert_eq!(n.recovery_state().phase, P::Idle, "back to the password");
    // an account whose e-mail address was never verified
    r.fake.auth(|a| a.accounts.get_mut(USER).unwrap().email_verified = false);
    assert_eq!(refused(n.recovery_begin_password("pat", PW).await.unwrap_err()), codes::EMAIL_VERIFICATION_REQUIRED);
    let s = n.recovery_state();
    assert_eq!((s.phase, s.email.as_deref()), (P::Failed, Some("pat@example.test")));
    n.recovery_reset();
    assert_eq!(n.recovery_state().phase, P::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_denial_event_on_the_waiting_device_ends_the_wait_before_its_next_poll() {
    let r = rig(true).await;
    let (n, _d, _) = waiting_phone(&r).await;
    let me = n.device_id().unwrap();
    n.recovery_on_resolved(&json!({ "device_id": "someone-else", "status": "denied" }));
    assert_eq!(n.recovery_state().phase, P::Waiting, "another device's event is not ours");
    n.recovery_on_resolved(&json!({ "device_id": me, "status": "denied" }));
    let s = n.recovery_state();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::Denied, Some(codes::RECOVERY_DENIED)));
    // expiry
    let (n2, _d2, _) = waiting_phone(&r).await;
    n2.recovery_on_resolved(&json!({ "device_id": n2.device_id().unwrap(), "status": "expired" }));
    let s = n2.recovery_state();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::Failed, Some(codes::REQUEST_EXPIRED)));
    // a recovery that lapsed on the server is also an expired state on the next poll
    let (n3, _d3, _) = waiting_phone(&r).await;
    r.fake.auth(|a| a.expire_pending());
    let s = n3.recovery_refresh().await.unwrap();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::Failed, Some(codes::REQUEST_EXPIRED)), "{s:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn giving_up_a_recovery_signs_this_device_out_and_forgets_the_wait() {
    let r = rig(true).await;
    let (n, d, db) = waiting_phone(&r).await;
    assert_eq!(r.a.recovery_alerts().await.unwrap().len(), 1);
    n.recovery_cancel().await;
    assert_eq!(n.recovery_state().phase, P::Idle);
    assert!(n.api.tokens().is_none());
    assert!(r.a.recovery_alerts().await.unwrap().is_empty(), "the request is withdrawn on the server too (sign-out revokes this device), so the other devices stop being alerted");
    assert_eq!(r.fake.auth(|a| a.pending_count()), 0);
    drop(n);
    let n = engine(&r.fake, d.path(), Some(db));
    assert_eq!(n.recovery_state().phase, P::Idle, "nothing to rebuild after a restart");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recovery_signin_that_is_not_ours_to_hydrate_is_dropped() {
    // a stored wait with no session or device behind it (the session ended) is forgotten, not shown
    let r = rig(true).await;
    let (n, d, db) = waiting_phone(&r).await;
    n.with_store(|s| repo::meta_delete(s.conn(), k::ACCESS).unwrap());
    drop(n);
    let n = engine(&r.fake, d.path(), Some(db));
    assert_eq!(n.recovery_state().phase, P::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_alert_two_hours_from_due_is_marked_for_the_second_wake() {
    let r = rig(true).await;
    r.fake.auth(|a| a.recovery_wait_ms = 90 * 60 * 1000);
    let (_n, _d, _) = waiting_phone(&r).await;
    let al = r.a.recovery_alerts().await.unwrap().remove(0);
    assert!(al.due_soon && al.remaining_s <= 90 * 60, "{al:?}");
}

// ═══ server v12 additions (near-api-v12): outcome after the session is gone, self-cancel, stopped / early refusal notices, /auth/me fields ═══

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v12_a_deny_that_kills_the_session_is_read_from_the_outcome_route() {
    let r = rig(true).await;
    r.fake.auth(|a| a.deny_kills_session = true);
    let (n, _d, _) = waiting_phone(&r).await;
    let id = n.device_id().unwrap();
    r.a.recovery_deny(&id).await.unwrap();
    // the poll now answers 401 (the session died with the request): the core asks how it ended, with the nonce, unauthenticated
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::Denied, Some(codes::RECOVERY_DENIED)), "{s:#?}");
    assert!(s.denied_until_ms.unwrap() > cl_net::api::now_ms() + 23 * 3_600_000, "the cooldown end is carried: {s:#?}");
    assert_eq!(r.fake.hits("outcome"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v12_the_outcome_survives_a_restart_and_an_unknown_one_still_ends_the_wait() {
    let r = rig(true).await;
    r.fake.auth(|a| a.deny_kills_session = true);
    let (n, d, db) = waiting_phone(&r).await;
    let id = n.device_id().unwrap();
    drop(n);
    r.fake.auth(|a| a.expire_pending());
    // the request lapses while the app is closed; on the next start the stored nonce still proves the outcome
    let n = engine(&r.fake, d.path(), Some(db));
    assert_eq!(n.recovery_state().phase, P::Waiting);
    let s = n.recovery_refresh().await.unwrap();
    assert!(matches!(s.phase, P::Failed), "{s:#?}");
    assert_eq!(s.error_code.as_deref(), Some(codes::REQUEST_EXPIRED), "{s:#?} ({id})");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v12_cancel_withdraws_the_request_without_a_cooldown() {
    let r = rig(true).await;
    let (n, _d, _) = waiting_phone(&r).await;
    let id = n.device_id().unwrap();
    n.recovery_cancel().await;
    assert_eq!(n.recovery_state().phase, P::Idle);
    assert_eq!(r.fake.hits("cancel_pending"), 1);
    assert!(r.a.recovery_alerts().await.unwrap().iter().all(|a| a.device_id != id), "the other devices stop being alerted");
    // no cooldown: the next authenticator sign-in is a recovery again
    let (n2, _d2, _) = waiting_phone(&r).await;
    assert!(n2.recovery_state().is_recovery);
    // and THE SAME phone can start again: a fresh device, not the withdrawn row (with the real server's dead-session 401 on the old row)
    r.fake.auth(|a| a.deny_kills_session = true);
    n.recovery_begin_password("pat", PW).await.unwrap();
    n.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.is_recovery), (P::Waiting, true), "{s:#?}");
    assert_ne!(s.device_id.as_deref(), Some(id.as_str()), "a new device row");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v12_after_a_deny_the_same_phone_can_try_again() {
    let r = rig(true).await;
    r.fake.auth(|a| { a.deny_kills_session = true; a.deny_cooldown_ms = 1; });
    let (n, _d, _) = waiting_phone(&r).await;
    let id = n.device_id().unwrap();
    r.a.recovery_deny(&id).await.unwrap();
    assert_eq!(n.recovery_refresh().await.unwrap().phase, P::Denied);
    n.recovery_cancel().await;   // "Back to sign in"
    n.recovery_reset();
    tokio::time::sleep(Duration::from_millis(20)).await;
    n.recovery_begin_password("pat", PW).await.unwrap();
    n.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n.recovery_state();
    assert_eq!(s.phase, P::Waiting, "{s:#?}");
    assert_ne!(s.device_id.as_deref(), Some(id.as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v12_a_stopped_recovery_and_an_early_refusal_arrive_as_notices() {
    // a sign of life during the wait stops it: `stopped_device_active`, and opening it again works
    let r = rig(true).await;
    r.fake.auth(|a| a.recovery_wait_ms = 1200);
    let (n, _d, _) = waiting_phone(&r).await;
    r.fake.auth(|a| a.touch("dev-A"));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!((s.phase, s.is_recovery, s.notice.as_deref()), (P::Waiting, false, Some("stopped_device_active")), "{s:#?}");
    n.recovery_open_wait().await.unwrap();
    let s = n.recovery_state();
    assert!(s.is_recovery && s.notice.is_none(), "{s:#?}");
    // an emailed-code session: the first waiting state already says a recovery cannot be opened
    let r2 = rig(false).await;
    let (m, _d2, _) = r2.new_phone();
    m.recovery_begin_password("pat", PW).await.unwrap();
    m.recovery_submit_code(EMAIL_CODE, false).await.unwrap();
    let s = m.recovery_state();
    assert_eq!((s.phase, s.notice.as_deref()), (P::Waiting, Some(codes::RECOVERY_FACTOR_REQUIRED)), "{s:#?}");
    // a denied account: `recovery_denied` with the cooldown end, before anyone presses anything
    let r3 = rig(true).await;
    let (w, _d3, _) = waiting_phone(&r3).await;
    r3.a.recovery_deny(&w.device_id().unwrap()).await.unwrap();
    let (n3, _d4, _) = r3.new_phone();
    n3.recovery_begin_password("pat", PW).await.unwrap();
    n3.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n3.recovery_state();
    assert_eq!((s.is_recovery, s.notice.as_deref()), (false, Some(codes::RECOVERY_DENIED)), "{s:#?}");
    assert!(s.denied_until_ms.is_some());
}

#[test]
fn v12_factor_status_reads_the_enforcement_date_and_the_split_flags() {
    let now = 1_800_000_000_000;
    let me = json!({ "has_recovery_factor": false, "recovery_factors": [], "passkeys_enabled": true, "recovery_factor_required": false,
        "recovery_factor_required_from": "2027-03-01T00:00:00.000Z", "has_passkey": false, "has_authenticator": false });
    let f = factor_status_of(&me, None, now);
    assert!(f.required_from_ms.is_some() && f.prompt_due && f.dismissible && !f.factor_required, "a future date: shown, still dismissible: {f:?}");
    let past = f.required_from_ms.unwrap() + 1;
    let f = factor_status_of(&me, Some(past + 1_000_000), past);
    assert!(f.factor_required && !f.dismissible && f.prompt_due, "the date passed: required, a snooze no longer hides it: {f:?}");
    // older server: the split flags fall back to the factor list
    let f = factor_status_of(&json!({ "has_recovery_factor": true, "recovery_factors": ["passkey"] }), None, now);
    assert!(f.has_passkey && !f.has_authenticator && f.required_from_ms.is_none());
}


// ═══ server v14 (`near-api-v14`) ═══════════════════════════════════════════════════════

/// The rig's approver, near-flag on (so its device session is bound and re-bound), and the fake enforcing the binding.
fn near_on(r: &Rig) {
    let p = crate::near::tests::TPlatform::new(9, Arc::new(crate::near::tests::Radio::default()), crate::near::BleAdapter::Usable);
    *p.engine.lock().unwrap() = Some(Arc::downgrade(&r.a));
    let mut cfg = crate::near::NearConfig::new(crate::near::tests::phone(false, false));
    cfg.finish_sign_in = false;
    r.a.near_configure(p, cfg);
    r.fake.set_bind_enforce(true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_passkey_sends_the_device_id_and_survives_a_rebind_and_a_device_that_is_not_approved_is_told_so() {
    let r = rig(true).await;
    near_on(&r);
    let mut soft = SoftAuthenticator::default();
    let pk = r.add_passkey(&mut soft, "Passkey on iPhone").await;
    // the server forgets the session binding: the DELETE answers device_session_required, the core re-registers, retries once, and the step-up
    // proof is not spent twice (it was never looked at)
    r.fake.unbind_sessions();
    let before = r.fake.device_session_refusals();
    r.a.passkey_remove(&pk.id, &r.step()).await.unwrap();
    assert_eq!(r.fake.device_session_refusals(), before + 1);
    assert_eq!(r.fake.auth(|a| a.step_up_failures), 0);
    assert_eq!(r.fake.auth(|a| a.passkey_count(USER)), 0);
    // a device the server does not list as approved cannot remove one: `device_not_approved`
    r.add_passkey(&mut soft, "Again").await;
    let id = r.a.passkeys_list().await.unwrap()[0].id.clone();
    r.a.api.set_device_id(Some("dev-unknown".into()));
    assert_eq!(refused(r.a.passkey_remove(&id, &r.step()).await.unwrap_err()), codes::DEVICE_NOT_APPROVED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adding_and_removing_a_passkey_raises_account_passkey_changed_and_the_core_sanitises_it() {
    let r = rig(true).await;
    let mut soft = SoftAuthenticator::default();
    let pk = r.add_passkey(&mut soft, "Passkey on iPhone").await;
    r.a.passkey_remove(&pk.id, &r.step()).await.unwrap();
    let names = r.fake.auth(|a| a.event_names());
    assert_eq!(names.iter().filter(|n| *n == "account:passkey_changed").count(), 2, "{names:?}");
    let (added, removed) = r.fake.auth(|a| {
        let ev: Vec<Value> = a.events.iter().filter(|(n, _)| n == "account:passkey_changed").map(|(_, d)| d.clone()).collect();
        (ev[0].clone(), ev[1].clone())
    });
    assert_eq!((added["action"].as_str(), removed["action"].as_str()), (Some("added"), Some("removed")));
    assert_eq!(added["by_device_id"], "dev-A");
    let ok = crate::recovery::passkey_changed_json(&added).unwrap();
    let v: Value = serde_json::from_str(&ok).unwrap();
    assert_eq!((v["action"].as_str(), v["label"].as_str(), v["by_device_id"].as_str()), (Some("added"), Some("Passkey on iPhone"), Some("dev-A")));
    // untrusted text: control and bidi characters are stripped, the label is capped, an empty one becomes "Passkey"
    let dirty = crate::recovery::passkey_changed_json(&json!({ "action": "added", "label": format!("\u{7}Pa\u{202e}ss{}", "x".repeat(200)), "by_device_id": "d", "at": "2026-11-20T10:00:00Z", "extra": 1 })).unwrap();
    let v: Value = serde_json::from_str(&dirty).unwrap();
    let label = v["label"].as_str().unwrap();
    assert!(label.starts_with("Pass") && label.chars().count() == 64 && !label.chars().any(|c| c.is_control() || c == '\u{202e}'), "{label:?}");
    assert_eq!(v.get("extra"), None);
    let empty = crate::recovery::passkey_changed_json(&json!({ "action": "removed", "label": "  ", "at": "t" })).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&empty).unwrap()["label"], "Passkey");
    for bad in [json!({ "action": "renamed", "at": "t" }), json!({ "action": "added" }), json!({ "label": "x", "at": "t" }), json!({ "action": "added", "at": "" })] {
        assert!(crate::recovery::passkey_changed_json(&bad).is_none(), "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passkey_younger_than_the_wait_signs_in_a_new_device_into_the_recovery_wait_not_at_once() {
    let r = rig(true).await;
    r.fake.auth(|a| { a.new_passkey_ms = 3_600_000; a.recovery_wait_ms = 1500; });
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "new").await;
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_passkey(None).await.unwrap();
    let o = n.recovery_state().passkey_options_json.unwrap();
    n.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap();
    let s = n.recovery_state();
    assert_eq!((s.phase, s.is_recovery, s.route.as_deref()), (P::Waiting, true, Some("passkey")), "a WAIT, not an instant sign-in: {s:#?}");
    assert!(s.due_at_ms.is_some(), "{s:#?}");
    assert!(r.fake.auth(|a| a.event_names()).contains(&"device:recovery_pending".to_string()), "the devices you already use are told");
    // any existing device can still stop it
    let id = n.device_id().unwrap();
    // ... and left alone it completes as `recovery_passkey`
    tokio::time::sleep(Duration::from_millis(1700)).await;
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!(s.phase, P::Completed, "{s:#?}");
    assert_eq!(s.completed_by.as_deref(), Some("recovery_passkey"));
    assert!(s.offer_sign_out_others, "a recovery-like completion offers to sign the others out");
    assert_eq!(r.fake.auth(|a| a.approval_method(&id)).as_deref(), Some("recovery_passkey"));
    // an OLD passkey (older than the wait) still approves at once
    r.fake.auth(|a| a.new_passkey_ms = 0);
    let (n2, _d2, _) = r.new_phone();
    n2.recovery_begin_passkey(None).await.unwrap();
    let o = n2.recovery_state().passkey_options_json.unwrap();
    n2.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap();
    assert_eq!(n2.recovery_state().completed_by.as_deref(), Some("passkey"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_passkeys_wait_can_be_denied_from_an_existing_device() {
    let r = rig(true).await;
    r.fake.auth(|a| { a.new_passkey_ms = 3_600_000; a.recovery_wait_ms = 60_000; });
    let mut soft = SoftAuthenticator::default();
    r.add_passkey(&mut soft, "new").await;
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_passkey(None).await.unwrap();
    let o = n.recovery_state().passkey_options_json.unwrap();
    n.recovery_passkey_finish(&soft.get(&o).unwrap()).await.unwrap();
    assert_eq!(n.recovery_state().phase, P::Waiting);
    r.a.recovery_deny(&n.device_id().unwrap()).await.unwrap();
    let s = n.recovery_refresh().await.unwrap();
    assert_eq!((s.phase, s.error_code.as_deref()), (P::Denied, Some(codes::RECOVERY_DENIED)), "{s:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_fourth_recovery_of_the_day_is_refused_with_recovery_limit_and_nothing_waits() {
    let r = rig(true).await;
    r.fake.auth(|a| { a.recovery_wait_ms = 60_000; a.max_opens = 2; });
    // two recoveries by authenticator open (each completes or is cancelled by the person: the budget counts OPENS)
    for _ in 0..2 {
        let (n, _d, _) = r.new_phone();
        n.recovery_begin_password("pat", PW).await.unwrap();
        n.recovery_submit_code(TOTP, false).await.unwrap();
        let s = n.recovery_state();
        assert_eq!((s.phase, s.is_recovery), (P::Waiting, true), "{s:#?}");
        n.recovery_cancel().await;
    }
    let (n, _d, _) = r.new_phone();
    n.recovery_begin_password("pat", PW).await.unwrap();
    n.recovery_submit_code(TOTP, false).await.unwrap();
    let s = n.recovery_state();
    // the sign-in registered the device as an ORDINARY request; the poll says why no recovery opens (early refusal), and opening it is refused
    assert_eq!((s.phase, s.is_recovery), (P::Waiting, false), "{s:#?}");
    assert_eq!(s.notice.as_deref(), Some(codes::RECOVERY_LIMIT), "{s:#?}");
    assert_eq!(refused(n.recovery_open_wait().await.unwrap_err()), codes::RECOVERY_LIMIT);
    assert_eq!(n.recovery_state().error_code.as_deref(), Some(codes::RECOVERY_LIMIT));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gateway_frame_account_passkey_changed_becomes_one_sanitised_live_event() {
    let r = rig(true).await;
    let mut rx = r.a.subscribe();
    let frame = |data: Value| r.a.on_gateway_event(cl_net::GatewayEvent::Event { name: "account:passkey_changed".into(), data });
    frame(json!({ "action": "added", "label": "Passkey\u{7} on iPhone", "by_device_id": "dev-B", "at": "2026-11-20T10:00:00Z", "junk": 1 }));
    frame(json!({ "action": "nonsense", "at": "2026-11-20T10:00:00Z" }));   // malformed: dropped
    let mut live = vec![];
    while let Ok(e) = rx.try_recv() { if let crate::engine::EngineEvent::Live { name, data_json } = e { live.push((name, data_json)); } }
    assert_eq!(live.len(), 1, "{live:?}");
    assert_eq!(live[0].0, "account:passkey_changed");
    let v: Value = serde_json::from_str(&live[0].1).unwrap();
    assert_eq!((v["action"].as_str(), v["label"].as_str(), v["by_device_id"].as_str()), (Some("added"), Some("Passkey on iPhone"), Some("dev-B")));
    assert_eq!(v.get("junk"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stopped_recovery_that_cannot_be_opened_again_today_says_recovery_limit_not_start_again() {
    let r = rig(true).await;
    r.fake.auth(|a| { a.recovery_wait_ms = 1200; a.max_opens = 1; });
    let (n, _d, _) = waiting_phone(&r).await;   // open #1 of 1
    r.fake.auth(|a| a.touch("dev-A"));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let s = n.recovery_refresh().await.unwrap();
    // stopped AND the budget is spent: the notice is the limit (the screen must not offer "Start a new recovery")
    assert_eq!((s.phase, s.is_recovery, s.notice.as_deref()), (P::Waiting, false, Some(codes::RECOVERY_LIMIT)), "{s:#?}");
    assert_eq!(refused(n.recovery_open_wait().await.unwrap_err()), codes::RECOVERY_LIMIT);
}
