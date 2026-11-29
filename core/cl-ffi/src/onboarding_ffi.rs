//! FFI for the first-run setup, signup attribution, the "Finish setting up" checklist and
//! first-week nudges (core/cl-sync/src/onboarding.rs). Its own file so it merges cleanly.
use super::{join, ClEngine, ClError};
use cl_sync::onboarding as ob;

#[derive(uniffi::Record)]
pub struct AttributionFfi {
    /// `ref` or `invite`.
    pub kind: String,
    pub code: String,
}

/// A deep link / pasted text → a referral or server-invite code (desktop parseAttributionInput).
#[uniffi::export]
pub fn parse_attribution(text: String) -> Option<AttributionFfi> {
    ob::parse_attribution(&text).map(|a| AttributionFfi { kind: a.kind.as_str().into(), code: a.code })
}

#[uniffi::export]
pub fn normalize_referral_code(code: String) -> Option<String> {
    ob::normalize_referral_code(&code)
}

#[uniffi::export]
pub fn referral_link_for(code: String) -> String {
    ob::referral_link_for(&code)
}

/// (`cipherline.chat/ref/`, `CODE`).
#[uniffi::export]
pub fn split_referral_link(url: String) -> Vec<String> {
    let (a, b) = ob::split_referral_link(&url);
    vec![a, b]
}

#[uniffi::export]
pub fn join_tally(count: Option<u32>) -> String {
    ob::join_tally(count)
}

#[uniffi::export]
pub fn join_earned_bonus(count: Option<u32>) -> bool {
    ob::join_earned_bonus(count)
}

#[uniffi::export]
pub fn is_temp_username(name: String) -> bool {
    ob::is_temp_username(&name)
}

#[derive(uniffi::Record, Clone)]
pub struct RetentionLaneFfi {
    /// `dm` · `group` · `server`.
    pub lane: String,
    pub message: String,
    pub file: String,
}

fn lanes_ffi(r: &ob::Retention) -> Vec<RetentionLaneFfi> {
    ob::LANES.iter().zip(r.iter()).map(|(l, (m, f))| RetentionLaneFfi { lane: (*l).into(), message: m.clone(), file: f.clone() }).collect()
}

fn lanes_from(v: &[RetentionLaneFfi]) -> Option<ob::Retention> {
    let get = |l: &str| v.iter().find(|x| x.lane == l).map(|x| (x.message.clone(), x.file.clone()));
    Some([get("dm")?, get("group")?, get("server")?])
}

/// `rec` · `all` · `less`.
#[uniffi::export]
pub fn storage_preset(id: String) -> Vec<RetentionLaneFfi> {
    ob::preset_retention(&id).map(|r| lanes_ffi(&r)).unwrap_or_default()
}

/// `rec` · `all` · `less` · `custom`.
#[uniffi::export]
pub fn detect_storage_preset(lanes: Vec<RetentionLaneFfi>) -> String {
    lanes_from(&lanes).map(|r| ob::detect_preset(&r).to_owned()).unwrap_or_else(|| "custom".into())
}

#[derive(uniffi::Record)]
pub struct TrialBeatFfi {
    /// `started` or `withheld`.
    pub kind: String,
    pub days: Option<u32>,
    pub title: String,
    pub sub: String,
    pub voucher: bool,
    pub bonus: bool,
}

/// The ending's trial beat (desktop endingTrial.ts); None = say nothing about a trial.
#[uniffi::export]
pub fn decide_trial_beat(trial_granted: Option<bool>, referral_applied: Option<bool>, bonus_days: Option<u32>, referrer_name: Option<String>, subscription_status: Option<String>, trial_ends_at_ms: Option<i64>, now_ms: i64) -> Option<TrialBeatFfi> {
    let f = ob::TrialFacts { trial_granted, referral_applied, bonus_days, referrer_name, subscription_status, trial_ends_at_ms };
    ob::decide_trial_beat(&f, now_ms).map(|b| TrialBeatFfi { kind: b.kind, days: b.days, title: b.title, sub: b.sub, voucher: b.voucher, bonus: b.bonus })
}

#[derive(uniffi::Record)]
pub struct OnboardingMarkerFfi {
    pub step: String,
    pub started_at: i64,
    pub trial_granted: Option<bool>,
    pub referral_applied: Option<bool>,
    pub bonus_days: Option<u32>,
    pub referral_code: Option<String>,
}

#[derive(uniffi::Record)]
pub struct OnboardingMeFfi {
    pub username: String,
    pub discriminator: Option<u32>,
    pub username_pending: Option<bool>,
    pub created_at_ms: Option<i64>,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub bio: Option<String>,
}

#[derive(uniffi::Record)]
pub struct MyReferralFfi {
    pub code: String,
    pub url: String,
    pub count: u32,
    pub max_referrals: u32,
    pub days_per_referral: u32,
    pub recent: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct ReferrerFfi {
    pub username: String,
    pub discriminator: Option<u32>,
}

#[derive(uniffi::Record)]
pub struct NudgeSnapshotFfi {
    pub now_ms: i64,
    /// Local calendar day `YYYY-MM-DD`.
    pub today: String,
    pub account_created_at_ms: Option<i64>,
    pub session_started_at_ms: i64,
    pub shown_this_session: bool,
    pub active: bool,
    pub typing: bool,
    pub dnd: bool,
    pub in_call: bool,
    pub ui_busy: bool,
    pub friends_loaded: bool,
    pub friend_count: u32,
    pub servers_loaded: bool,
    pub server_count: u32,
    pub pending_friend_joined: Vec<String>,
    pub has_own_message: bool,
}

#[derive(uniffi::Record)]
pub struct NudgeFfi {
    pub kind: String,
    pub username: Option<String>,
    pub title: String,
    pub body: String,
    pub action: String,
}

fn kind(k: &str) -> Option<ob::AttributionKind> {
    ob::AttributionKind::parse(k)
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    // ── pending referral / invite (survives sign-up and restarts, 14-day TTL) ──
    /// `kind`: `ref` or `invite`.
    pub fn pending_attribution(&self, kind_name: String) -> Option<String> {
        kind(&kind_name).and_then(|k| self.engine.pending_attribution(k, cl_net::api::now_ms()))
    }
    pub fn set_pending_attribution(&self, kind_name: String, code: String) -> bool {
        kind(&kind_name).is_some_and(|k| self.engine.set_pending_attribution(k, &code, cl_net::api::now_ms()))
    }
    pub fn clear_pending_attribution(&self, kind_name: String) {
        if let Some(k) = kind(&kind_name) {
            self.engine.clear_pending_attribution(k)
        }
    }
    /// True exactly once per install: the first-launch clipboard offer may look now.
    pub fn take_clipboard_check(&self) -> bool {
        self.engine.take_clipboard_check()
    }

    // ── the setup ──
    pub fn onboarding_marker(&self) -> Option<OnboardingMarkerFfi> {
        self.engine.onboarding_marker().map(|m| OnboardingMarkerFfi { step: m.step, started_at: m.started_at, trial_granted: m.trial_granted, referral_applied: m.referral_applied, bonus_days: m.bonus_days, referral_code: m.referral_code })
    }
    pub fn set_onboarding_step(&self, step: String) {
        self.engine.set_onboarding_step(&step, cl_net::api::now_ms())
    }
    pub fn finish_onboarding(&self) {
        self.engine.finish_onboarding()
    }
    /// Where the setup opens: None = not needed. `username_pending` from `/auth/me` (None = unknown).
    pub fn onboarding_start_step(&self, username_pending: Option<bool>) -> Option<String> {
        let m = self.engine.onboarding_marker();
        ob::should_show_onboarding(m.as_ref(), username_pending).then(|| ob::resume_step(m.as_ref(), self.engine.storage_choice_made()))
    }
    pub fn storage_choice_made(&self) -> bool {
        self.engine.storage_choice_made()
    }
    pub fn current_storage_choice(&self) -> Vec<RetentionLaneFfi> {
        lanes_ffi(&self.engine.current_storage_choice())
    }
    pub fn apply_storage_choice(&self, lanes: Vec<RetentionLaneFfi>) -> Result<(), ClError> {
        let r = lanes_from(&lanes).ok_or_else(|| ClError::Failed { message: "Couldn\u{2019}t save your storage settings. Try again.".into() })?;
        Ok(self.engine.apply_storage_choice(&r)?)
    }
    pub fn referrer(&self) -> Option<ReferrerFfi> {
        self.engine.referrer().map(|(username, discriminator)| ReferrerFfi { username, discriminator })
    }
    pub fn clear_referrer(&self) {
        self.engine.clear_referrer()
    }
    pub async fn onboarding_me(&self) -> Result<OnboardingMeFfi, ClError> {
        let e = self.engine.clone();
        let m = self.rt.spawn(async move { e.onboarding_me().await }).await.map_err(join)??;
        Ok(OnboardingMeFfi { username: m.username, discriminator: m.discriminator, username_pending: m.username_pending, created_at_ms: m.created_at_ms, avatar_url: m.avatar_url, banner_url: m.banner_url, bio: m.bio })
    }
    pub async fn my_referral(&self) -> Option<MyReferralFfi> {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move { e.my_referral().await }).await.ok()??;
        Some(MyReferralFfi { code: r.code, url: r.url, count: r.count, max_referrals: r.max_referrals, days_per_referral: r.days_per_referral, recent: r.recent })
    }
    pub async fn official_server_invite(&self) -> String {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.official_server_invite().await }).await.unwrap_or_else(|_| ob::OFFICIAL_SERVER_INVITE_CODE.to_owned())
    }

    // ── checklist ──
    pub fn checklist_visible(&self) -> bool {
        self.engine.checklist_visible()
    }
    pub fn dismiss_checklist(&self) {
        self.engine.dismiss_checklist()
    }

    // ── first-week nudges ──
    /// The nudge to show now (None = nothing, or a gate is closed).
    pub fn evaluate_nudge(&self, s: NudgeSnapshotFfi) -> Option<NudgeFfi> {
        let snap = ob::NudgeSnapshot {
            now: s.now_ms, today: s.today, account_created_at: s.account_created_at_ms, off: self.engine.nudges_off(),
            session_started_at: s.session_started_at_ms, shown_this_session: s.shown_this_session, active: s.active, typing: s.typing,
            dnd: s.dnd, in_call: s.in_call, ui_busy: s.ui_busy, friends_loaded: s.friends_loaded, friend_count: s.friend_count,
            servers_loaded: s.servers_loaded, server_count: s.server_count, pending_friend_joined: s.pending_friend_joined, has_own_message: s.has_own_message,
        };
        ob::evaluate_nudge(&snap, &self.engine.nudge_state()).map(|n| NudgeFfi { kind: n.kind, username: n.username, title: n.title, body: n.body, action: n.action })
    }
    pub fn record_nudge_shown(&self, kind_name: String, today: String) {
        let mut s = self.engine.nudge_state();
        ob::record_shown(&mut s, &kind_name, cl_net::api::now_ms(), &today);
        self.engine.save_nudge_state(&s);
    }
    pub fn record_nudge_retired(&self, kind_name: String) {
        let mut s = self.engine.nudge_state();
        ob::record_retired(&mut s, &kind_name);
        self.engine.save_nudge_state(&s);
    }
    /// The user sent a real message of their own (retires "Message yourself").
    pub fn note_message_sent(&self) {
        let mut s = self.engine.nudge_state();
        if !s.sent_message {
            s.sent_message = true;
            self.engine.save_nudge_state(&s);
        }
    }
}
