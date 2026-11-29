//! FFI for Discord claims (docs/specs/discord-claims-mobile.md): the link, the claim list, the notices, and the imported-author
//! view of a message row. Logic in `cl_sync::discord_claims` (pure rules + the API calls); this file maps types. Own file so it
//! merges cleanly with the other lanes' additions to `engine.rs`.
use cl_sync::discord_claims as dc;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record, Clone)]
pub struct DiscordStatusFfi {
    /// The server can do Discord sign-in at all (false = say so quietly).
    pub available: bool,
    pub linked: bool,
    /// "Show my imported Discord messages as me automatically".
    pub auto_claim: bool,
    pub verified_at: Option<String>,
    /// Your link was moved to another Cipherline account (ISO time; nothing about that account, ever).
    pub moved_away_at: Option<String>,
}

#[derive(uniffi::Record, Clone)]
pub struct ClaimAuthorFfi {
    pub author_id: String,
    pub server_id: String,
    /// "this server" when the name is unknown.
    pub server_name: String,
    pub claimed: bool,
    /// `manual` | `auto`
    pub claim_source: Option<String>,
    pub message_count: u32,
    /// "5 messages"
    pub count_label: String,
    /// "@admin" / "a former member"
    pub importer: String,
    /// ISO time of the newest import ("on <date>"), when known.
    pub imported_at: Option<String>,
    /// Current member: claiming needs it.
    pub member: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct ClaimsFfi {
    pub linked: bool,
    pub authors: Vec<ClaimAuthorFfi>,
}

#[derive(uniffi::Record, Clone)]
pub struct ClaimNoticeFfi {
    /// `auto` ("now show as you") | `claimable` ("you can claim")
    pub kind: String,
    pub author: ClaimAuthorFfi,
}

#[derive(uniffi::Record, Clone)]
pub struct ReviewChannelFfi {
    pub channel_id: String,
    pub count: u32,
    pub count_label: String,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    /// Newest first (at most 50): open the channel at the first.
    pub message_ids: Vec<String>,
}

fn author_ffi(a: dc::ClaimableAuthor) -> ClaimAuthorFfi {
    ClaimAuthorFfi {
        count_label: dc::message_count_label(a.message_count), server_name: a.server_name.unwrap_or_else(|| "this server".into()),
        author_id: a.author_id, server_id: a.server_id, claimed: a.claimed, claim_source: a.claim_source, message_count: a.message_count,
        importer: a.importer, imported_at: a.imported_at, member: a.member,
    }
}

/// The original author's picture: an ordinary end-to-end-encrypted attachment of the channel (key inside the message).
#[derive(uniffi::Record, Clone, PartialEq, Eq, Debug)]
pub struct ImportedAvatarFfi {
    pub attachment_id: String,
    pub file_key_b64: String,
    pub file_nonce_b64: String,
    pub mime: String,
}

/// How an imported row's author is shown (desktop `ImportedAuthorView`). Present only on a row the server marked whose decrypted
/// block matches the mark. There is NO "imported" label: this view is what changes the author line.
#[derive(uniffi::Record, Clone, PartialEq, Eq, Debug)]
pub struct ImportedAuthorFfi {
    pub author_ref: String,
    /// `user` | `webhook` | `app`
    pub kind: String,
    /// Set = claimed: the row is shown as this Cipherline user (`MessageFfi.author_user_id` / `author_name` already say so).
    pub claimed_user_id: Option<String>,
    pub name: String,
    /// "@handle" in muted text beside the name, only on a collision with a current member (unclaimed).
    pub suffix: Option<String>,
    pub username: Option<String>,
    pub avatar: Option<ImportedAvatarFfi>,
    /// When it was sent on the source app (ISO): what the row DISPLAYS.
    pub original_ts: String,
    pub edited: bool,
    /// Fallback avatar: the initial, on this hue (0-359; from the opaque ref, never the name).
    pub initial: String,
    pub hue: u32,
    /// The person who imported it (the row's real sender): Report goes to them, they may delete it.
    pub importer_user_id: Option<String>,
}

pub(super) fn imported_ffi(v: &dc::ImportedView, importer: Option<String>) -> ImportedAuthorFfi {
    ImportedAuthorFfi {
        author_ref: v.author_ref.clone(), kind: v.kind.clone(), claimed_user_id: v.claimed_user_id.clone(), name: v.name.clone(),
        suffix: v.suffix.clone(), username: v.username.clone(), original_ts: v.original_ts.clone(), edited: v.edited,
        avatar: v.avatar.as_ref().map(|a| ImportedAvatarFfi { attachment_id: a.attachment_id.clone(), file_key_b64: a.file_key_b64.clone(), file_nonce_b64: a.file_nonce_b64.clone(), mime: a.mime.clone() }),
        initial: dc::imported_initial(&v.name), hue: dc::imported_hue(&v.author_ref), importer_user_id: importer,
    }
}

#[uniffi::export]
impl ClEngine {
    /// `GET /discord/link`.
    pub async fn discord_status(&self) -> Result<DiscordStatusFfi, ClError> {
        let e = self.engine.clone();
        let s = self.rt.spawn(async move { e.discord_status().await }).await.map_err(join)??;
        Ok(DiscordStatusFfi { available: s.available, linked: s.linked, auto_claim: s.auto_claim, verified_at: s.verified_at, moved_away_at: s.moved_away_at })
    }

    /// `POST /discord/link`: the one-time URL for the SYSTEM BROWSER (already checked to be our own sign-in page). Open it with the
    /// platform's browser (Custom Tabs / Safari), never a web view; then poll `discord_status` (every 3 s and on resume, 10 min).
    pub async fn discord_start_link(&self) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_start_link().await }).await.map_err(join)??)
    }

    /// Unlink: every claim goes back to the Discord name. How many were released.
    pub async fn discord_unlink(&self) -> Result<u32, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_unlink().await }).await.map_err(join)??)
    }

    pub async fn discord_set_auto_claim(&self, on: bool) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_set_auto_claim(on).await }).await.map_err(join)??)
    }

    /// "OK" on "Your Discord link was moved": cleared for every device of yours.
    pub async fn discord_ack_moved(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_ack_moved().await }).await.map_err(join)??)
    }

    /// Your claims (any server) and what you can claim in servers you belong to.
    pub async fn discord_claims(&self) -> Result<ClaimsFfi, ClError> {
        let e = self.engine.clone();
        let (linked, a) = self.rt.spawn(async move { e.discord_claims().await }).await.map_err(join)??;
        Ok(ClaimsFfi { linked, authors: a.into_iter().map(author_ffi).collect() })
    }

    /// The author in THIS server that matches your linked Discord account (0 or 1; only ever your own).
    pub async fn discord_claimable(&self, server_id: String) -> Result<ClaimsFfi, ClError> {
        let e = self.engine.clone();
        let (linked, a) = self.rt.spawn(async move { e.discord_claimable(&server_id).await }).await.map_err(join)??;
        Ok(ClaimsFfi { linked, authors: a.into_iter().map(author_ffi).collect() })
    }

    pub async fn discord_claim(&self, server_id: String, author_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_claim(&server_id, &author_id).await }).await.map_err(join)??)
    }

    pub async fn discord_unclaim(&self, server_id: String, author_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_unclaim(&server_id, &author_id).await }).await.map_err(join)??)
    }

    /// "Review them": the channels (you can see) that hold this author's messages.
    pub async fn discord_review(&self, server_id: String, author_id: String) -> Result<Vec<ReviewChannelFfi>, ClError> {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move { e.discord_review(&server_id, &author_id).await }).await.map_err(join)??;
        Ok(r.into_iter().map(|c| ReviewChannelFfi { count_label: dc::message_count_label(c.count), channel_id: c.channel_id, count: c.count, first_at: c.first_at, last_at: c.last_at, message_ids: c.message_ids }).collect())
    }

    /// "Delete my messages": every imported message of this author in the server, for everyone. Cannot be undone. How many.
    pub async fn discord_delete_mine(&self, server_id: String, author_id: String) -> Result<u32, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_delete_mine(&server_id, &author_id).await }).await.map_err(join)??)
    }

    /// "Not mine": unclaims and reports the importer. False = there is no one to report (the importer left Cipherline).
    pub async fn discord_report(&self, server_id: String, author_id: String) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.discord_report(&server_id, &author_id, None).await }).await.map_err(join)??)
    }

    /// The notice to show now, oldest first: `auto` claims not yet acknowledged and `claimable` authors you were not told about.
    pub async fn discord_pending_notices(&self) -> Vec<ClaimNoticeFfi> {
        let e = self.engine.clone();
        let n = self.rt.spawn(async move { e.discord_pending_notices().await }).await.unwrap_or_default();
        n.into_iter().map(|(kind, a)| ClaimNoticeFfi { kind, author: author_ffi(a) }).collect()
    }

    /// The person answered a notice: do not show it again on this device.
    pub fn discord_ack_notice(&self, author_id: String) {
        self.engine.discord_ack_notice(&author_id);
    }

    /// An imported author's decrypted picture (None: gone / too big / not decryptable: draw the initial).
    pub async fn imported_avatar(&self, attachment_id: String, file_key_b64: String, file_nonce_b64: String) -> Option<Vec<u8>> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.imported_avatar(&attachment_id, &file_key_b64, &file_nonce_b64).await }).await.ok().flatten()
    }
}

/// The words of the "Not on Cipherline yet" card, shared by both phones. `kind` is the author's kind.
#[uniffi::export]
pub fn imported_card_text(kind: String) -> Vec<String> {
    if kind == "user" {
        vec!["Not on Cipherline yet".into(), "These messages were copied over when this server moved to Cipherline. This person has no Cipherline account linked to them, so they can't be messaged, mentioned or added here.".into()]
    } else {
        vec!["An app, not a person".into(), "These messages were posted by a bot or webhook on the old server and copied over when this server moved to Cipherline.".into()]
    }
}

/// "Delete your imported messages?" confirmation, as desktop words it: (title, message).
#[uniffi::export]
pub fn discord_delete_confirm_text(count_label: String, server_name: String) -> Vec<String> {
    vec!["Delete your imported messages?".into(), format!("{count_label} you wrote on Discord will be deleted from {server_name} for everyone. This cannot be undone.")]
}
