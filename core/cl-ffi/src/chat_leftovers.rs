//! FFI for the chat-leftovers lane (docs/handoff/chat-leftovers.md): caller trust badge, channel
//! key-wait state, composer personality touches, known-user gate. Logic lives in `cl_sync`.
use cl_sync::contact_trust as ct;

use super::ClEngine;

#[derive(uniffi::Record)]
pub struct ContactTrustFfi {
    /// `verified` | `partially_verified` | `unverified` | `unverifiable`
    pub level: String,
    pub label: String,
    pub explanation: String,
    pub verified_count: u32,
    pub device_count: u32,
}

#[uniffi::export]
impl ClEngine {
    /// Trust badge for a 1:1 caller (desktop shows none on a group call); local state only.
    pub fn contact_trust(&self, user_id: String, display_name: String) -> ContactTrustFfi {
        let t = self.engine.contact_trust(&user_id);
        ContactTrustFfi { level: t.level.into(), label: ct::label(&t), explanation: ct::explanation(&t, &display_name), verified_count: t.verified_count, device_count: t.device_count }
    }
}

#[derive(uniffi::Record)]
pub struct KeyWaitFfi {
    /// The composer is gated: no key for this channel has arrived yet.
    pub waiting: bool,
    /// `open` | `waiting_for_key` | `no_permission` (the permission message wins over the key wait).
    pub gate: String,
    pub placeholder: String,
    pub title: String,
    pub body: String,
    pub note: String,
}

#[uniffi::export]
impl ClEngine {
    /// Desktop's channel key-wait composer state (`keyMissing`) and its `?` popover copy.
    pub fn channel_key_wait(&self, conversation_id: String) -> KeyWaitFfi {
        use cl_sync::key_wait as kw;
        let g = self.engine.channel_composer_gate(&conversation_id);
        let gate = match g { kw::ComposerGate::Open => "open", kw::ComposerGate::WaitingForKey => "waiting_for_key", kw::ComposerGate::NoPermission => "no_permission" };
        KeyWaitFfi { waiting: g == kw::ComposerGate::WaitingForKey, gate: gate.into(), placeholder: kw::WAITING_PLACEHOLDER.into(), title: kw::WAITING_TITLE.into(), body: kw::WAITING_BODY.into(), note: kw::WAITING_NOTE.into() }
    }
}

#[derive(uniffi::Record)]
pub struct SpamReactionFfi {
    /// `wobble` | `sulk` | `keys`
    pub stage: String,
    pub line: String,
    pub ms: u32,
}

#[uniffi::export]
impl ClEngine {
    /// A04/A27 (desktop `composerFun`): the late-night composer placeholder, else None.
    pub fn composer_late_night_line(&self, local_hour: u32, local_day_number: i64) -> Option<String> {
        cl_sync::composer_fun::late_night_line(local_hour, local_day_number).map(str::to_owned)
    }
    /// ALL CAPS draft (6+ capitals in a row): the composer box glows and swells slightly.
    pub fn composer_is_loud(&self, draft: String) -> bool { cl_sync::composer_fun::is_loud(&draft) }
    /// A long paste's chip line: once per app session; None otherwise.
    pub fn composer_big_paste_line(&self, pasted_len: u32, now_secs: i64) -> Option<String> {
        cl_sync::composer_fun::claim_big_paste(pasted_len as usize, now_secs).map(str::to_owned)
    }
    /// A tap on the greyed-out Send button; Some only on the 5th-in-2 s tap and its escalations.
    pub fn composer_send_spam_tap(&self, now_ms: i64) -> Option<SpamReactionFfi> {
        cl_sync::composer_fun::spam().lock().unwrap().click(now_ms).map(|(s, l)| SpamReactionFfi { stage: s.into(), line: l.into(), ms: cl_sync::composer_fun::spam_bubble_ms(s) })
    }
    /// Something is typed now (or the conversation changed): forget the tap streak.
    pub fn composer_send_spam_reset(&self) { cl_sync::composer_fun::spam().lock().unwrap().reset(); }
}

#[uniffi::export]
impl ClEngine {
    /// M-01: a `<@u:id:label>` pill opens a profile only when the id is a known person.
    pub fn user_known(&self, user_id: String) -> bool { self.engine.user_known(&user_id) }
}
