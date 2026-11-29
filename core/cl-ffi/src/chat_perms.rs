//! FFI for the channel-permission / composer-gating lane (docs/handoff/chat-channel-perms.md).
//! A separate file so it merges cleanly with `engine.rs`. All logic lives in
//! `cl_sync::chat_perms`; this only converts types.
use std::collections::HashMap;

use cl_sync::chat_perms as cp;

use super::{join, ClEngine, ClError, MentionableFfi};

#[derive(uniffi::Record)]
pub struct ComposerGatesFfi {
    pub can_send: bool,
    pub can_attach: bool,
    pub can_react: bool,
    pub can_embed: bool,
    pub can_mention_everyone: bool,
    pub can_manage_messages: bool,
}

#[derive(uniffi::Record)]
pub struct DeleteConfirmFfi {
    pub title: String,
    pub confirm: String,
}

#[derive(uniffi::Record)]
pub struct UploadVerdictFfi {
    /// Indices of the input files that may be attached.
    pub ok: Vec<u32>,
    pub message: Option<String>,
    /// Free tier: show it as an upgrade prompt.
    pub upgrade: bool,
}

#[derive(uniffi::Record)]
pub struct EveryoneAskFfi {
    /// `everyone` | `here`
    pub kind: String,
    pub count: u32,
    pub title: String,
    pub message: String,
    pub confirm: String,
}

#[derive(uniffi::Record)]
pub struct MentionTriggerFfi {
    /// UTF-16 offsets.
    pub start: u32,
    pub end: u32,
    pub query: String,
}

#[derive(uniffi::Record)]
pub struct MentionRowFfi {
    pub kind: String,
    pub id: String,
    /// The inserted / wire label (the username, role name, `everyone` or `here`).
    pub label: String,
    pub color: Option<String>,
    pub primary: String,
    pub secondary: Option<String>,
    pub hint: Option<String>,
}

#[derive(uniffi::Record)]
pub struct MentionInsertFfi {
    pub text: String,
    /// New caret, UTF-16.
    pub caret: u32,
}

#[derive(uniffi::Record)]
pub struct FailedReactionFfi {
    pub message_id: String,
    pub emoji: String,
    pub add: bool,
    /// "Reaction failed to send" / "Couldn't remove reaction".
    pub title: String,
    pub reason: String,
}

#[derive(uniffi::Record)]
pub struct ChannelMemberFfi {
    pub user_id: String,
    pub username: String,
    pub nickname: Option<String>,
    /// The top coloured role's `#rrggbb`.
    pub color: Option<String>,
    pub is_me: bool,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    pub fn composer_gates(&self, conversation_id: String) -> ComposerGatesFfi {
        let g = self.engine.composer_gates(&conversation_id);
        ComposerGatesFfi { can_send: g.can_send, can_attach: g.can_attach, can_react: g.can_react, can_embed: g.can_embed, can_mention_everyone: g.can_mention_everyone, can_manage_messages: g.can_manage_messages }
    }

    /// Seconds until another message may be sent (client 5 per 5 s, or the server's retry-after).
    pub fn send_cooldown_secs(&self) -> u32 {
        self.engine.send_cooldown_secs()
    }

    /// `GET /billing/status`: is this account paid (or on trial)? Cached for offline use.
    pub async fn refresh_entitlements(&self) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.refresh_entitlements().await }).await.map_err(join)??)
    }

    pub fn is_paid(&self) -> bool {
        self.engine.is_paid()
    }

    pub fn max_upload_bytes(&self) -> u64 {
        self.engine.max_upload_bytes()
    }

    /// The "Mention everyone?" question for a server channel, or None when no confirm is needed.
    /// `wire_text` is the encoded text (after `encode_mentionables`).
    pub fn everyone_ask(&self, conversation_id: String, wire_text: String) -> Option<EveryoneAskFfi> {
        let server_id = self.engine.server_of_channel(&conversation_id)?;
        let g = self.engine.composer_gates(&conversation_id);
        let mentions = cl_sync::server_ext::extract_mentions(&wire_text);
        let count = self.engine.server_member_count(&server_id);
        let kind = cp::needs_everyone_confirm(&mentions, count, true, g.can_mention_everyone, false, false)?;
        let n = count.unwrap_or(0);
        let (title, message, confirm) = cp::everyone_confirm_copy(kind, n);
        Some(EveryoneAskFfi { kind: kind.into(), count: n, title, message, confirm })
    }

    /// The @ list for the composer: the offered people / roles ranked for the typed query, with
    /// server nicknames, disambiguation and hints filled in (desktop rankMentionCandidates).
    pub fn mention_rows(&self, conversation_id: String, offered: Vec<MentionableFfi>, query: String) -> Vec<MentionRowFfi> {
        let cands: Vec<cp::MentionCand> = offered.into_iter().map(|m| cp::MentionCand { kind: m.kind, id: m.id, label: m.label, nickname: None, discriminator: None, color: m.color }).collect();
        let cands = self.engine.mention_candidates(&conversation_id, cands);
        let ranked = cp::rank_mentions(&cands, &query, 10);
        ranked.iter().map(|c| {
            let (primary, secondary) = if c.kind == "user" { cp::describe_user_row(c, &ranked) } else { (c.label.clone(), None) };
            MentionRowFfi { kind: c.kind.clone(), id: c.id.clone(), label: c.label.clone(), color: c.color.clone(), primary, secondary, hint: cp::mention_hint(c).map(str::to_owned) }
        }).collect()
    }

    pub fn failed_reactions(&self, conversation_id: String) -> Vec<FailedReactionFfi> {
        self.engine.failed_reactions(&conversation_id).into_iter().map(|f| FailedReactionFfi {
            title: if f.add { cp::REACTION_ADD_FAILED } else { cp::REACTION_REMOVE_FAILED }.into(),
            message_id: f.message_id, emoji: f.emoji, add: f.add, reason: f.reason,
        }).collect()
    }

    pub fn retry_failed_reaction(&self, message_id: String, emoji: String) -> Result<(), ClError> {
        Ok(self.engine.retry_failed_reaction(&message_id, &emoji)?)
    }

    pub fn discard_failed_reaction(&self, message_id: String, emoji: String) {
        self.engine.discard_failed_reaction(&message_id, &emoji)
    }

    /// Top-role colour by user id for a server (author names in channels).
    pub fn member_role_colors(&self, server_id: String) -> HashMap<String, String> {
        self.engine.member_role_colors(&server_id)
    }

    /// Role colour by role id (role mention pills).
    pub fn role_colors(&self, server_id: String) -> HashMap<String, String> {
        self.engine.role_colors(&server_id)
    }

    /// Server members for the channel info page (from the cached roster), names first.
    pub fn channel_members(&self, server_id: String) -> Vec<ChannelMemberFfi> {
        let me = self.engine.user_id().unwrap_or_default();
        let colors = self.engine.member_role_colors(&server_id);
        let Some(r) = self.engine.roster_cached(&server_id) else { return Vec::new() };
        let mut v: Vec<ChannelMemberFfi> = r.members.into_iter().map(|m| ChannelMemberFfi {
            color: colors.get(&m.user_id).cloned(), is_me: m.user_id == me, user_id: m.user_id, username: m.username, nickname: m.nickname.filter(|n| !n.trim().is_empty()),
        }).collect();
        v.sort_by_key(|m| m.nickname.clone().unwrap_or_else(|| m.username.clone()).to_lowercase());
        v
    }
}

#[uniffi::export]
pub fn composer_placeholder(can_send: bool, staged_files: bool, self_chat: bool) -> String {
    cp::placeholder(can_send, staged_files, self_chat).to_owned()
}

#[uniffi::export]
pub fn text_has_url(text: String) -> bool {
    cp::has_url(&text)
}

/// Copy of the "No link permission" strip: (title, body).
#[uniffi::export]
pub fn no_embed_strip() -> Vec<String> {
    vec![cp::NO_EMBED_TITLE.to_owned(), cp::NO_EMBED_STRIP.to_owned()]
}

#[uniffi::export]
pub fn delete_confirm(is_own: bool) -> DeleteConfirmFfi {
    let (title, confirm) = cp::delete_confirm_copy(is_own);
    DeleteConfirmFfi { title: title.into(), confirm: confirm.into() }
}

/// Upload size filter with desktop's copy. `sizes` are bytes, parallel to `names`.
#[uniffi::export]
pub fn filter_uploads(names: Vec<String>, sizes: Vec<u64>, paid: bool) -> UploadVerdictFfi {
    let files: Vec<(String, u64)> = names.into_iter().zip(sizes).collect();
    let v = cp::filter_uploads(&files, paid);
    UploadVerdictFfi { ok: v.ok.into_iter().map(|i| i as u32).collect(), message: v.message, upgrade: v.upgrade }
}

#[uniffi::export]
pub fn mention_trigger(text: String, caret: u32) -> Option<MentionTriggerFfi> {
    cp::mention_trigger(&text, caret as usize).map(|t| MentionTriggerFfi { start: t.start as u32, end: t.end as u32, query: t.query })
}

#[uniffi::export]
pub fn mention_insert(text: String, start: u32, end: u32, token: String) -> MentionInsertFfi {
    let (text, caret) = cp::mention_insert(&text, start as usize, end as usize, &token);
    MentionInsertFfi { text, caret: caret as u32 }
}

/// The text a report of a message carries.
#[uniffi::export]
pub fn report_snippet(kind: String, text: Option<String>, filename: Option<String>, sent_at: String) -> String {
    cl_sync::engine::Engine::report_snippet(&kind, text.as_deref(), filename.as_deref(), &sent_at)
}
