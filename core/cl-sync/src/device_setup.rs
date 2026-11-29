//! First-run "Set up storage on this device" (desktop `utils/deviceStorageSetup.ts` +
//! `DeviceStorageSetupModal`). Retention is per device and never travels in a backup or sync, so a
//! device the account has never used has NO retention choice and must ask once.
//!
//! Rule (`decide`): marker present -> done; no marker but a retention choice already stored (an
//! install from before this prompt) -> adopt silently, no nag; no marker and a session that was NOT
//! signed in by a build that knows this prompt (no `FRESH_SESSION` mark — an existing install that
//! just took an app update) -> adopt silently; otherwise prompt.
//!
//! Why the extra rule (usability2 #8): desktop's "adopt an existing install" signal is a stored
//! policy, because old desktop builds always wrote the full policy. Old phone builds never wrote a
//! retention setting unless the person changed one, so an account that had been signed in for weeks
//! got the first-run question on top of everything else right after an update. Desktop asks only on
//! a device the account has never used; on a phone that is exactly "this install signed in itself".
use crate::engine::Engine;
use crate::Result;

const MARKER: &str = "storage.device_setup";
/// Meta key (never a setting: it must not travel in a backup) written by every sign-in on this install.
pub(crate) const FRESH_SESSION: &str = "device_setup_fresh_session";

/// Desktop `RECOMMENDED_RETENTION`: (dm, group, server) x (messages, attachments).
pub const RECOMMENDED: [(&str, &str, &str); 3] = [
    ("dm", "1y", "1mo"),
    ("group", "6mo", "1wk"),
    ("server", "6mo", "1wk"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum SetupDecision { Done, AdoptExisting, Prompt }

pub fn decide(marker: Option<&str>, has_retention_choice: bool, signed_in_here: bool) -> SetupDecision {
    if marker.is_some_and(|m| !m.is_empty()) { SetupDecision::Done }
    else if has_retention_choice || !signed_in_here { SetupDecision::AdoptExisting }
    else { SetupDecision::Prompt }
}

/// May the STANDALONE storage prompt be evaluated yet? Only once the first-run onboarding has answered
/// "am I needed?" (`onboarding_resolved`) and is not on screen (`onboarding_active`). Before it resolves, a
/// brand-new account looks exactly like a device that never chose (no marker yet — the marker is only written
/// once onboarding starts, and "server says username pending" is a network answer), so asking early made the
/// prompt flash up over the onboarding Storage step and then dismiss. Decide BEFORE first render, never by
/// dismissing afterwards. The caller must not even call `device_setup_needed` (it adopts) until this is true.
pub fn standalone_prompt_may_ask(onboarding_resolved: bool, onboarding_active: bool) -> bool {
    onboarding_resolved && !onboarding_active
}

impl Engine {
    fn has_retention_choice(&self) -> bool {
        ["dm", "group", "server"].iter().any(|t| ["message", "attachment"].iter().any(|w| self.setting(&format!("storage.{t}_{w}_retention")).is_some()))
            || self.setting("storage.message_retention").is_some() || self.setting("storage.attachment_retention").is_some()
    }

    /// Whether this device must ask. Adopting an existing install writes the marker and answers `false`.
    pub fn device_setup_needed(&self) -> bool {
        let signed_in_here = self.meta(FRESH_SESSION).ok().flatten().is_some();
        match decide(self.setting(MARKER).as_deref(), self.has_retention_choice(), signed_in_here) {
            SetupDecision::Done => false,
            SetupDecision::AdoptExisting => { let _ = self.set_setting(MARKER, Some("existing-install")); false }
            SetupDecision::Prompt => true,
        }
    }

    /// The prompt's Save / Use recommended: `choices` = (type, messages, attachments) for dm / group / server.
    pub fn save_device_setup(&self, choices: &[(String, String, String)], how: &str) -> Result<()> {
        for (t, m, a) in choices {
            self.set_retention_default(t, false, Some(m))?;
            self.set_retention_default(t, true, Some(a))?;
        }
        self.set_setting(MARKER, Some(how))?;
        self.sweep_retention(None);
        Ok(())
    }

    /// Signup (or a wizard) already asked: never prompt this device.
    pub fn mark_device_setup_done(&self, how: &str) { let _ = self.set_setting(MARKER, Some(how)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table() {
        assert_eq!(decide(Some("chosen"), false, true), SetupDecision::Done);
        assert_eq!(decide(Some("chosen"), true, true), SetupDecision::Done);
        assert_eq!(decide(None, true, true), SetupDecision::AdoptExisting);
        assert_eq!(decide(None, false, true), SetupDecision::Prompt);
        assert_eq!(decide(Some(""), false, true), SetupDecision::Prompt);
        // An install signed in before this build (no fresh-session mark): adopt, never re-prompt.
        assert_eq!(decide(None, false, false), SetupDecision::AdoptExisting);
        assert_eq!(decide(Some(""), false, false), SetupDecision::AdoptExisting);
        assert_eq!(decide(Some("chosen"), false, false), SetupDecision::Done);
    }

    #[test]
    fn standalone_prompt_waits_for_onboarding() {
        // New account, onboarding not yet resolved (marker/me still loading): no prompt.
        assert!(!standalone_prompt_may_ask(false, false));
        // Onboarding up (its Storage step asks the same question): no prompt.
        assert!(!standalone_prompt_may_ask(true, true));
        assert!(!standalone_prompt_may_ask(false, true));
        // Onboarding resolved as not needed / finished: the normal device-setup decision applies.
        assert!(standalone_prompt_may_ask(true, false));
    }

    #[test]
    fn new_account_that_chose_in_onboarding_is_never_prompted() {
        let e = engine();
        e.with_store(|s| { cl_store::repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "u1").unwrap(); cl_store::repo::meta_set(s.conn(), FRESH_SESSION, "1").unwrap(); });
        // Fresh sign-in, nothing chosen: the standalone prompt WOULD ask (this is why it must be gated).
        assert!(e.device_setup_needed());
        // The onboarding Storage step's Continue writes the six windows.
        let lanes: crate::onboarding::Retention = std::array::from_fn(|_| ("1y".to_string(), "1mo".to_string()));
        e.apply_storage_choice(&lanes).unwrap();
        assert!(!e.device_setup_needed(), "a choice made in onboarding must satisfy the device prompt");
    }

    #[test]
    fn recommended_values_are_valid_choices() {
        for (_, m, a) in RECOMMENDED {
            assert!(crate::retention::MESSAGE_CHOICES.contains(&m));
            assert!(crate::retention::ATTACHMENT_CHOICES.contains(&a));
        }
    }

    fn engine() -> std::sync::Arc<Engine> {
        Engine::open(crate::engine::EngineConfig {
            db_path: None,
            db_key: [7; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap()
    }

    #[test]
    fn an_install_signed_in_before_the_prompt_existed_is_adopted_after_an_update() {
        let e = engine();
        // Signed in by an older build: tokens in the store, no fresh-session mark, no retention setting.
        e.with_store(|s| { cl_store::repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "u1").unwrap(); });
        assert!(!e.device_setup_needed(), "an app update must not re-ask an account already on this phone");
        assert_eq!(e.setting(MARKER).as_deref(), Some("existing-install"));
        assert!(!e.device_setup_needed());
    }

    #[test]
    fn a_sign_in_on_this_install_asks_once() {
        let e = engine();
        e.persist_session("u1", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        assert!(e.device_setup_needed(), "first sign-in on this phone: ask");
        e.save_device_setup(&[("dm".into(), "1y".into(), "1mo".into())], "recommended").unwrap();
        assert!(!e.device_setup_needed());
    }

    #[test]
    fn signup_answers_the_storage_question_in_onboarding_not_twice() {
        let e = engine();
        e.persist_session("u2", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        let done = crate::signup::SignUpDone { trial_granted: true, referral_applied: false, bonus_days: 0, username_pending: false };
        e.begin_onboarding("u2", &done, None, None, 0);
        assert!(!e.device_setup_needed(), "the onboarding Storage step asks; the device prompt must not");
        assert_eq!(e.setting(MARKER).as_deref(), Some("signup"));
    }
}
