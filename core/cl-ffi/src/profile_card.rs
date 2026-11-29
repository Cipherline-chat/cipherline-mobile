//! ui-4: a person's profile card, stale-while-revalidate. `profile_cached` paints the last card this device saw
//! (store, survives restarts) at once; `profile_with_card` fetches the profile and its raw card in ONE request
//! and stores it. Logic in `cl_sync::profile`.
use super::{join, ClEngine, ClError, ProfileLinkFfi, UserProfileFfi};

#[derive(uniffi::Record)]
pub struct ProfileCardFfi {
    pub profile: UserProfileFfi,
    /// The raw `GET /auth/users/:id` JSON (badges, high_fived_today, cosmetics), for the apps' card extras.
    pub raw_json: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The last stored card for this person, or None (never fetched on this device). Local read only.
    pub fn profile_cached(&self, user_id: String) -> Option<ProfileCardFfi> {
        let (p, v) = self.engine.profile_cached(&user_id)?;
        Some(ProfileCardFfi { profile: self.user_profile_ffi(p), raw_json: v.to_string() })
    }

    /// Fetch the profile and its card (one request) and store it for `profile_cached`.
    pub async fn profile_with_card(&self, user_id: String) -> Result<ProfileCardFfi, ClError> {
        let e = self.engine.clone();
        let (p, v) = self.rt.spawn(async move { e.profile_with_card(&user_id).await }).await.map_err(join)??;
        Ok(ProfileCardFfi { profile: self.user_profile_ffi(p), raw_json: v.to_string() })
    }
}

/// Plain (not exported) helpers.
impl ClEngine {
    /// (ui-4) Profile → its FFI record (shared by `profile` and the cached-card calls in profile_card.rs).
    pub(crate) fn user_profile_ffi(&self, p: cl_sync::profile::Profile) -> UserProfileFfi {
        UserProfileFfi {
            is_me: self.engine.user_id().as_deref() == Some(p.user_id.as_str()),
            is_friend: self.engine.friends().is_some_and(|f| f.accepted.iter().any(|x| x.user_id == p.user_id)),
            request_sent: self.engine.friends().is_some_and(|f| f.outgoing.iter().any(|x| x.user_id == p.user_id)),
            blocked: self.engine.friends().is_some_and(|f| f.blocked.iter().any(|x| x.user_id == p.user_id)),
            user_id: p.user_id, username: p.username, discriminator: p.discriminator, avatar_id: p.avatar_id, banner_id: p.banner_id,
            bio: p.bio, status: p.status, custom_status_text: p.custom_status_text, custom_status_emoji: p.custom_status_emoji,
            last_seen_at: p.last_seen_at, on_mobile: p.on_mobile, is_pro: p.is_pro, pro_since: p.pro_since, badges: p.badges,
            time_zone: p.time_zone, links: p.links.into_iter().map(|(platform, handle)| ProfileLinkFfi { platform, handle }).collect(),
            friends_since: p.friends_since, level: p.level, achievement_count: p.achievement_count, interests: p.interests,
            friends_only: p.friends_only, theme_primary: p.theme.as_ref().map(|t| t.0.clone()), theme_accent: p.theme.map(|t| t.1),
        }
    }
}
