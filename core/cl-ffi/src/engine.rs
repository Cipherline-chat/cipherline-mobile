//! The message engine, as the apps see it.
//!
//! - Reads (conversations, a page of messages) are synchronous: they hit the local SQLCipher
//!   database only, which is what makes opening a chat instant. Call them off the main thread
//!   for large pages.
//! - Network work (sign-in, member refresh) is `async` (Kotlin `suspend`, Swift `async`).
//! - Everything the engine learns arrives on the [`EngineListener`] callback.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cl_net::ApiConfig;
use cl_store::repo;
use crate::{ReportEmojiItemFfi, ReportEmojiResultFfi, ReportProofFfi, ReportVerdictFfi};
use cl_sync::{Engine, EngineConfig, EngineEvent, SignInStep};

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum ClError {
    #[error("{message}")]
    Failed { message: String },
    #[error("{message}")]
    Network { message: String },
    /// A DIFFERENT account is signing in on a phone that still holds another account's data.
    /// Not a failure: the UI confirms (`confirm_account_switch`) or cancels (`cancel_account_switch`).
    #[error("{message}")]
    AccountSwitchRequired { message: String },
}

impl From<cl_sync::SyncError> for ClError {
    fn from(e: cl_sync::SyncError) -> Self {
        match e {
            // The server said no: its own words ("Invalid email or password.") are for the user.
            cl_sync::SyncError::Net(cl_net::NetError::Api { message, .. }) => ClError::Failed { message },
            // Transport: never show a URL or a library error to a person.
            cl_sync::SyncError::Net(_) => ClError::Network { message: "Can't reach Cipherline right now. Check your connection and try again.".into() },
            cl_sync::SyncError::AccountSwitchRequired => ClError::AccountSwitchRequired { message: cl_sync::SyncError::AccountSwitchRequired.to_string() },
            other => ClError::Failed { message: other.to_string() },
        }
    }
}

#[derive(uniffi::Record)]
pub struct EngineSettings {
    pub db_path: String,
    /// 32 raw bytes from the platform keystore.
    pub db_key: Vec<u8>,
    pub api_base_url: String,
    pub ws_url: String,
    pub app_version: String,
    pub platform: String,
    pub device_name: String,
    pub attest_secret: Option<String>,
    pub extra_roots_pem: Option<String>,
    /// App-private directory for the attachment CIPHERTEXT cache.
    pub media_dir: String,
    /// DEV only: host → "ip:port" overrides (the dev stack's media host).
    pub resolve_overrides: Vec<HostOverride>,
}

/// ios-nse: what the extension's pass found.
#[derive(uniffi::Record)]
pub struct NseWakeFfi {
    pub items: Vec<NotificationFfi>,
    pub completed: bool,
}

#[derive(uniffi::Record)]
pub struct HostOverride {
    pub host: String,
    pub addr: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct AttachmentFfi {
    pub attachment_id: String,
    pub filename: String,
    pub mime: String,
    pub byte_size: i64,
    /// `uploading` · `remote` · `cached` · `failed` · `gone`
    pub state: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub error: Option<String>,
    /// Which row desktop draws for it (`FileViewer.tsx` dispatch order).
    pub kind: FileKindFfi,
    /// Saving it asks first (mobile `fileSafety.ts`, security review F1).
    pub executable: bool,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum FileKindFfi {
    Image,
    Gif,
    Video,
    Audio,
    Pdf,
    Excel,
    Word,
    Csv,
    Text { lang: String },
    Generic,
}

impl From<cl_sync::preview::FileKind> for FileKindFfi {
    fn from(k: cl_sync::preview::FileKind) -> Self {
        use cl_sync::preview::FileKind as K;
        match k {
            K::Image => Self::Image,
            K::Gif => Self::Gif,
            K::Video => Self::Video,
            K::Audio => Self::Audio,
            K::Pdf => Self::Pdf,
            K::Excel => Self::Excel,
            K::Word => Self::Word,
            K::Csv { .. } => Self::Csv,
            K::Text { lang } => Self::Text { lang },
            K::Generic => Self::Generic,
        }
    }
}

/// An inline document preview (Excel / Word / CSV / text cards).
#[derive(uniffi::Enum)]
pub enum PreviewFfi {
    /// At most 6 rows × 7 cells; `partial` = only the head was read ("+" on the counts).
    Table { rows: Vec<Vec<String>>, total_rows: u64, total_cols: u64, partial: bool, sheet_names: Vec<String> },
    Text { text: String, cut: bool, empty: bool },
    /// 5–25 MiB Office file: "Large file — not previewed automatically." + "Preview anyway".
    NeedsConsent,
    Unavailable { reason: String },
}

#[derive(uniffi::Record)]
pub struct ServerFfi {
    pub server_id: String,
    pub name: String,
    pub description: Option<String>,
    pub owner_user_id: Option<String>,
    pub nickname: Option<String>,
    /// The rail tile's badge (desktop `resolveBadge` over the server's channels and its level):
    /// 0 = none. `badge_quiet`: grey (@mentions-only), not the alert colour.
    pub badge_count: u32,
    pub badge_quiet: bool,
    /// This device's notification level for the server: `all` | `mentions` | `none`.
    pub notif_mode: String,
    /// The icon / banner attachment ids (change = new image); fetch with `server_image`.
    pub icon_attachment: Option<String>,
    pub banner_attachment: Option<String>,
}

#[derive(uniffi::Record)]
pub struct CategoryFfi {
    pub category_id: String,
    pub name: String,
    pub icon_name: Option<String>,
    /// `text` | `huddle`
    pub kind: String,
    /// Sub-categories: the parent top-level category (None = top-level).
    pub parent_category_id: Option<String>,
    /// Emoji before a sub-category's name.
    pub icon_emoji: Option<String>,
    /// DIVIDER CATEGORY: the label style its header draws as (None = an ordinary category).
    pub header_style: Option<String>,
    /// The stored divider colour (None = default).
    pub header_color: Option<String>,
    /// The colour a divider-category header draws in (the default when none is stored).
    pub header_draw_color: String,
}

#[derive(uniffi::Record)]
pub struct ChannelFfi {
    pub channel_id: String,
    pub server_id: String,
    /// text · voice · huddle …
    pub kind: String,
    pub name: String,
    pub topic: Option<String>,
    pub category_id: Option<String>,
    pub icon_emoji: Option<String>,
    pub icon_name: Option<String>,
    pub latest_epoch: u32,
    pub unread: u32,
    pub mentions: u32,
    /// The row's badge (desktop `resolveBadge` with the channel's effective level); 0 = none.
    pub badge_count: u32,
    pub badge_quiet: bool,
    /// Your permission bits in this channel (packages/shared/permissions.ts), 0 = unknown.
    pub permissions: u64,
    /// Text channels: slowmode seconds (0 = off). Server-enforced; see `desktop_gaps_ffi.rs`.
    #[uniffi(default = 0)]
    pub slowmode_seconds: u32,
    /// Text channels: age-restricted (18+).
    #[uniffi(default = false)]
    pub age_restricted: bool,
    /// Age-restricted AND not yet confirmed by this account: show the gate, fetch nothing.
    #[uniffi(default = false)]
    pub age_gated: bool,
}

#[derive(uniffi::Record)]
pub struct ServerLayoutFfi {
    pub categories: Vec<CategoryFfi>,
    pub channels: Vec<ChannelFfi>,
}

/// The server channel list as drawn: text above, every voice / Calls channel in one block at the bottom.
#[derive(uniffi::Record)]
pub struct ChannelListFfi {
    pub loose: Vec<ChannelFfi>,
    pub categories: Vec<ChannelSectionFfi>,
    pub calls: Vec<ChannelFfi>,
}

#[derive(uniffi::Record)]
pub struct ChannelSectionFfi {
    pub category: CategoryFfi,
    pub channels: Vec<ChannelFfi>,
}

#[derive(uniffi::Record)]
pub struct DeviceFfi {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub created_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub last_active_on: Option<String>,
    pub current: bool,
}

#[derive(uniffi::Record)]
pub struct ProfileFfi {
    pub username: String,
    pub tag: Option<String>,
    pub bio: Option<String>,
}

/// Your own status choice (server truth): online · away · dnd · offline, plus the custom status.
#[derive(uniffi::Record)]
pub struct OwnStatusFfi {
    pub status: String,
    pub text: Option<String>,
    pub emoji: Option<String>,
    /// ISO instant the custom status clears; none = never.
    pub expires_at: Option<String>,
}

fn own_ffi(o: cl_sync::own_profile::OwnStatus) -> OwnStatusFfi {
    OwnStatusFfi { status: o.status, text: o.text, emoji: o.emoji, expires_at: o.expires_at }
}

#[derive(uniffi::Record)]
pub struct NotificationFfi {
    pub conversation_id: String,
    pub title: String,
    pub body: String,
    pub count: u32,
    pub is_group: bool,
    pub sender_user_id: Option<String>,
    /// The newest unread messages, oldest first.
    pub lines: Vec<NotificationLineFfi>,
    /// An alerting message pings the viewer (an @ping or a keyword): the "Mentions" channel, and
    /// it may pierce Do Not Disturb.
    pub is_mention: bool,
    /// The number for this notification by the badge rules (0 = none).
    pub badge: u32,
    /// A server channel's banner: the server's id and name and the channel's name (else none).
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    pub channel_name: Option<String>,
    /// Everything new in this banner is a DM reaction (hidden previews then say "Reacted to a message"). Added 2026-11-21.
    pub reaction_only: bool,
}

#[derive(uniffi::Record)]
pub struct NotificationLineFfi {
    pub author_user_id: Option<String>,
    pub author_name: String,
    pub text: String,
    pub at_ms: i64,
    /// The stored message (its picture can be fetched for an image attachment).
    pub message_id: String,
    /// `image` | `gif` | `video` | `audio` | `file` for an attachment line.
    pub media: Option<String>,
}

#[derive(uniffi::Record)]
pub struct MemberFfi {
    pub user_id: String,
    pub username: String,
}

/// A person on the Friends page (desktop FriendsPane rows).
#[derive(uniffi::Record)]
pub struct PersonFfi {
    pub user_id: String,
    pub username: String,
    /// `Name#0007` (or the bare name when the server sent no discriminator).
    pub tag: String,
    pub friend_table_id: String,
    /// requested_at / blocked_at / friends_since (ISO).
    pub at: Option<String>,
    /// online · away · dnd · offline
    pub status: String,
    pub custom_text: Option<String>,
    pub custom_emoji: Option<String>,
    pub game: Option<String>,
    pub on_mobile: bool,
    /// Their profile badges, icon-only on a Friends row (desktop `ProfileBadgeRow size="sm"`).
    pub badges: Vec<FriendBadgeFfi>,
}

#[derive(uniffi::Record)]
pub struct FriendBadgeFfi {
    pub id: String,
    pub icon: String,
    pub color: String,
    pub label: String,
}

#[derive(uniffi::Record)]
pub struct FriendsFfi {
    pub accepted: Vec<PersonFfi>,
    pub incoming: Vec<PersonFfi>,
    pub outgoing: Vec<PersonFfi>,
    pub blocked: Vec<PersonFfi>,
}

/// Whose data a signed-out phone still holds (`username` is None until it was ever learned).
#[derive(uniffi::Record)]
pub struct PreviousAccountFfi {
    pub user_id: String,
    pub username: Option<String>,
}

#[derive(uniffi::Enum)]
pub enum SignInOutcome {
    SignedIn,
    TwoFactorRequired { method: String, pending_token: String },
    VerificationRequired { email: String },
}

#[derive(uniffi::Enum)]
pub enum EngineEventFfi {
    Connection { state: String },
    MessagesChanged { conversation_ids: Vec<String> },
    ConversationsChanged,
    /// The friends list or someone's presence changed.
    FriendsChanged,
    /// A relayed gateway event: `user:cosmetics_updated`, `friend:listening`, `friend:watching`,
    /// `user:high_five`, `announcements:changed`, `app:suspended` (payload = the event's `data` as JSON).
    Live { name: String, data_json: String },
    /// The server list or a server's channels / unread changed.
    ServersChanged,
    /// New channel keys were installed — re-read these channels.
    ChannelKeysChanged { channel_ids: Vec<String> },
    Media { message_id: String, conversation_id: String, state: String, progress: f32 },
    SessionEnded { reason: String },
    UpgradeRequired,
    Diagnostic { text: String },
    /// Who is typing here changed: re-read `typing_label`.
    Typing { conversation_id: String },
    /// Data that syncs between this account's own devices changed (`personal_saves`, `gif_library`,
    /// `personal_emojis` or `profile_notes`): re-read it.
    OwnDataChanged { slot: String },
    /// A call is ringing (a verified `call_key` from someone else for a live call, via the socket
    /// or via the pull a `call` push triggered). Show the incoming-call UI + ringtone; answer with
    /// `call_accept`, decline with `call_dismiss`. It stops by itself: see `CallRingStopped`.
    IncomingCall { call: IncomingCallFfi },
    /// A ring stopped. `reason`: `timeout` (15 s) | `ended` | `answered_elsewhere` | `dismissed` |
    /// `answered`. Stop the ringtone and remove the incoming-call UI.
    CallRingStopped { call_id: String, reason: String },
    /// The call ended for everyone (`call:ended` / the `call_end` push). Hang up if you are in it.
    CallEnded { call_id: String },
    /// Another device of this account answered. (Shown as "Answered elsewhere" if it was ringing here.)
    CallAnsweredElsewhere { call_id: String },
    /// The server removed you from a call after 15 minutes alone: leave it and say "removed for
    /// inactivity".
    CallSoloKick { call_id: String },
    /// A DM / group call's key changed (a key handed to you, or a 10-minute rotation): re-read
    /// `call_key` and install it at the new epoch in the LiveKit key provider.
    CallKeyChanged { conversation_id: String, call_id: String, epoch: i64 },
    /// Someone's camera / screen share / mute / deafen changed in a voice channel (the roster in
    /// `voice_members` is already updated).
    CallMediaState { channel_id: String, call_id: Option<String>, user_id: String, camera: bool, screen_share: bool, muted: bool, deafened: bool, server_muted: bool, server_deafened: bool },
    /// Who is in which voice channel changed: re-read `voice_presence` / `voice_members`.
    /// `channel_id` None = a full re-seed.
    VoiceStateChanged { channel_id: Option<String> },
    /// You were kicked / banned from a server, or it was deleted (`reason`: kick | ban | deleted).
    ServerRemoved { server_id: String, server_name: String, reason: String },
    /// A moderator moved you into another Calls call (only the device in the source call gets
    /// this): leave the current room WITHOUT a leave request, then enter `call_id` with this token —
    /// still behind `voice_key_gate(huddle_id)`. Show `notice` when set.
    CallForceMove { mv: ForceMoveFfi },
    /// You were disconnected from a call (by a moderator, or its creator ended it): leave the room
    /// (no leave request) and show `notice_title` / `notice`.
    CallForceDisconnect { call_id: String, channel_id: String, notice_title: String, notice: String },
    /// Someone finished signup with this account's referral link (`Name`, discriminator).
    ReferralRedeemed { username: String, discriminator: Option<u32> },
}

/// A call nobody answered, to announce as a "Missed call" notification (see `cl_sync::calls::missed`).
#[derive(uniffi::Record)]
pub struct MissedCallFfi {
    pub call_id: String,
    pub conversation_id: String,
    pub at_ms: i64,
    /// The caller (DM) or the group's title (group), if known.
    pub caller_name: Option<String>,
    pub is_group: bool,
}

/// A call that is ringing.
#[derive(uniffi::Record)]
pub struct IncomingCallFfi {
    pub conversation_id: String,
    pub call_id: String,
    pub caller_user_id: String,
    /// The caller's name (DM) or the group's title (group), if known.
    pub caller_name: Option<String>,
    pub is_group: bool,
}

/// A call media key for the LiveKit key provider. `key_b64` = standard base64 of the 32 raw key
/// bytes. IMPORTANT (LiveKit native E2EE): give the provider the DECODED bytes and let it derive
/// with HKDF (salt `LKFrameEncryptionKey`) — i.e. the SDK's shared-key key provider in its default
/// (HKDF) mode, which is also what desktop's ExternalE2EEKeyProvider does. Install it at key index
/// `ring_index` AND at index 0 (desktop installs every epoch at both); send at index 0 unless every
/// remote participant advertises the participant attribute `cl.ekr = "1"` (then send at
/// `ring_index`). Never connect without a key: see `call_key_gate`.
#[derive(uniffi::Record)]
pub struct CallKeyFfi {
    pub key_b64: String,
    pub epoch: i64,
    pub ring_index: u32,
    pub rotates_at_ms: Option<i64>,
}

/// What the UI needs to build a call room.
#[derive(uniffi::Record)]
pub struct CallSessionFfi {
    pub call_id: String,
    pub conversation_id: String,
    pub livekit_url: String,
    pub livekit_token: String,
    /// The start merged into a call that already existed (nobody was rung again).
    pub joined: bool,
    /// This device started the call: a hang-up with nobody else present cancels the ring.
    pub is_initiator: bool,
    /// The key if this device already holds it. None = wait on `call_key_gate` /
    /// `call_wait_for_key`; NEVER connect without it.
    pub key: Option<CallKeyFfi>,
}

/// The fail-closed key gate. Connect LiveKit ONLY when `connect` is true. `stalled` (only while
/// not connected) means the key has been missing for 20 s: say "this is taking longer than usual"
/// and offer to leave — it never becomes a plaintext connect. `degraded` (voice channels only): the
/// channel key is unavailable and the last good key is still in use.
#[derive(uniffi::Record)]
pub struct CallKeyGateFfi {
    pub connect: bool,
    pub key: Option<CallKeyFfi>,
    pub stalled: bool,
    pub degraded: bool,
}

#[derive(uniffi::Record)]
pub struct CallStatusFfi {
    pub call_id: String,
    pub active: bool,
    pub created_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub participants: u32,
    pub participant_ids: Vec<String>,
    pub conversation_id: Option<String>,
    /// The status check itself failed: inconclusive, never "ended".
    pub error: bool,
}

/// A call bar in a thread (`MessageFfi.call`, kind `call_key`). `state`: `unknown` (no status yet:
/// "<author> started a call") | `active` ("<author> started a call · <duration>", ticking from
/// `started_at_ms`) | `ended` ("Call ended · <duration_label>"). Refresh with `call_rows_refresh`.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CallRowFfi {
    pub call_id: String,
    pub state: String,
    pub started_at_ms: Option<i64>,
    pub duration_secs: Option<u32>,
    /// `mm:ss` / `h:mm:ss`, or None while unknown.
    pub duration_label: Option<String>,
}

#[derive(uniffi::Record)]
pub struct VoiceMemberFfi {
    pub user_id: String,
    pub name: Option<String>,
    pub avatar_id: Option<String>,
    pub camera: bool,
    pub screen_share: bool,
    pub muted: bool,
    pub deafened: bool,
    pub server_muted: bool,
    pub server_deafened: bool,
}

#[derive(uniffi::Record)]
pub struct VoiceChannelPresenceFfi {
    pub server_id: Option<String>,
    pub channel_id: String,
    pub members: Vec<VoiceMemberFfi>,
}

#[derive(uniffi::Record)]
pub struct VoiceSessionFfi {
    pub channel_id: String,
    /// The channel's call session id (`call:media_state`'s `call_id`).
    pub session_id: String,
    pub livekit_url: String,
    pub livekit_token: String,
    /// Derived from the channel key (HKDF over the channel Sender Key). None = wait on `voice_key_gate`.
    pub key: Option<CallKeyFfi>,
}

/// A My Emoji (image bytes on request: `my_emoji_bytes`).
#[derive(uniffi::Record)]
pub struct MyEmojiFfi {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
}

/// A saved GIF FILE (KLIPY references are `KlipyGifFfi`; bytes on request: `saved_gif_bytes`).
#[derive(uniffi::Record)]
pub struct SavedGifFileFfi {
    pub id: String,
    pub mime: String,
    pub label: Option<String>,
    pub added_at: i64,
}

/// Decrypted image bytes with their type.
#[derive(uniffi::Record)]
pub struct ImageBytesFfi {
    pub bytes: Vec<u8>,
    pub mime: String,
}

#[uniffi::export(with_foreign)]
pub trait EngineListener: Send + Sync {
    fn on_event(&self, event: EngineEventFfi);
}

/// The platform's answer to "can this app use the network right now?", asked by the gateway right before a background redial. Must be
/// cheap and must not block. `Some(false)` = the OS blocks the app's network (skip the dial); `None` = cannot say (dial as usual).
#[uniffi::export(with_foreign)]
pub trait NetworkProbe: Send + Sync {
    fn usable(&self) -> Option<bool>;
}

#[derive(uniffi::Record)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct ConversationFfi {
    pub id: String,
    pub kind: String,
    pub title: Option<String>,
    pub other_user_id: Option<String>,
    pub last_order_at: Option<String>,
    /// Messages from others since the user last read this conversation (local marker).
    pub unread: u32,
    /// The list's second line (desktop wording: "You: …", "Sent an attachment", …), or None.
    pub preview: Option<String>,
    /// Last activity (the newest message's send time, else creation), ISO — the list sorts by it.
    pub activity_at: String,
    /// The "message yourself" DM (desktop `isSelfDm`): titled "<name> (You)", no status / mute / block.
    pub is_self: bool,
    /// Unread messages that ping you (desktop `mentionCounts`): the @ badge replaces the count.
    pub mention_count: u32,
    /// A contact's identity key changed under its pin (desktop `hasUnverifiedDeviceWarning`).
    pub unverified: bool,
    /// The newest message's delivery state when it is YOURS and not settled: `pending` | `failed` (else None).
    pub last_status: Option<String>,
    /// The name to show when `title` is empty (a DM: the other person's name), resolved with the list so rows never ask per row.
    pub display_name: String,
    /// This chat's notification level (`all` | `mentions` | `none`), so rows never ask per row while composing.
    pub notif_mode: String,
}

/// A new incoming friend request to announce.
#[derive(uniffi::Record)]
pub struct FriendNoticeFfi {
    pub user_id: String,
    pub username: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ReactionFfi {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
    /// Who reacted, in order (desktop's "Reacted" list): your own username for you, else the
    /// person's name, else "Unknown" — never a raw id.
    pub names: Vec<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct MessageFfi {
    pub id: String,
    pub conversation_id: String,
    pub author_user_id: Option<String>,
    pub author_name: Option<String>,
    pub kind: String,
    pub content_json: String,
    pub body_text: Option<String>,
    /// The text as sent, with mention / emoji tokens (`<@u:id:Name>`) — for pills and
    /// `mentions_me`. `body_text` is the display form.
    pub body_raw: Option<String>,
    pub sent_at: String,
    pub order_at: String,
    /// `pending` | `sent` | `failed` | `received`
    pub status: String,
    pub edited: bool,
    pub placeholder: bool,
    /// Kept by retention: explicitly saved, or the chat keeps everything and it was never
    /// unsaved (desktop isEffectiveMsgSaved). What Save / Remove from my saves toggles.
    pub saved: bool,
    /// The user saved this one (the row's save glyph).
    pub save_glyph: bool,
    /// Pinned by you (a personal pin, synced to your own devices).
    pub pinned: bool,
    /// Your newest message the other person has read (DMs only): desktop's "Seen".
    pub seen: bool,
    /// A `klipy_gif` message's validated reference; None on a klipy_gif row = "This GIF couldn’t be shown."
    pub klipy: Option<KlipyGifFfi>,
    /// A `safety_number` card (claimed fields; check it with `check_safety_code`).
    pub safety: Option<SafetyCardFfi>,
    /// A `server_invite` message's invite code (validated), for the invite card.
    pub invite_code: Option<String>,
    /// Link embeds under a text message (at most three).
    pub embeds: Vec<EmbedFfi>,
    /// The message is nothing but an image or invite link: show only the embed.
    pub hide_text: bool,
    /// When the retention sweep will remove it (ms since epoch), or None.
    pub expires_at_ms: Option<i64>,
    pub reply_to_id: Option<String>,
    pub reply_to_author: Option<String>,
    pub reply_to_snippet: Option<String>,
    /// The local row id the reply points at (the reply's `reply_to_id` can be an alias: a server
    /// row id, a client_msg_id). Scroll to THIS. None = the original is not on this device.
    pub reply_to_target_id: Option<String>,
    /// `ok` | `deleted` | `missing`; empty when the message is not a reply.
    pub reply_to_state: String,
    pub reactions: Vec<ReactionFfi>,
    pub is_mine: bool,
    pub attachment: Option<AttachmentFfi>,
    /// A `call_key` row's call bar (None for every other kind).
    pub call: Option<CallRowFfi>,
    /// A `system` row's line (member event / legacy text), names resolved now. None otherwise.
    pub system_text: Option<String>,
    /// `join` | `leave` | `none` — the system pill's icon tint.
    pub system_tint: String,
    /// A text message's validated card style (canonical JSON), whatever the reader's mode: for "Edit style"
    /// and an edit that keeps it. None = no style.
    pub card_style: Option<String>,
    /// The card to draw around the body in this reader's mode (None = plain: no style, or Plain mode, or the
    /// server's styles are off). The UI applies "Show plain" and reduced motion.
    pub card: Option<card_style_ffi::CardFfi>,
    /// Imported history (Discord): how the author is shown, ONLY on a row the server marked whose decrypted block matches the mark.
    /// For a CLAIMED author `author_user_id` / `author_name` already name the Cipherline user; for an unclaimed one `author_user_id` is
    /// None (never a profile link) and `author_name` is the imported name. None = an ordinary row.
    pub imported: Option<discord_ffi::ImportedAuthorFfi>,
    /// What consecutive rows group by: the author's user id (unchanged for ordinary rows), or `import:<ref>` for an imported author,
    /// so two imported people never group with each other or with the importer's own live message.
    pub author_key: String,
    /// The time the row DISPLAYS: the original time on the source app for an imported row, else `order_at`.
    pub shown_at: String,
    /// Desktop `isBareMediaLinkMessage` (2026-11-24): the text is just one link whose embed is a picture / GIF. Hide the text ONLY while that
    /// embed shows a picture that really rendered; a pending, blocked, failed or expired picture leaves the link visible.
    #[uniffi(default = false)]
    pub bare_media: bool,
}

#[derive(uniffi::Record)]
pub struct ProfileLinkFfi {
    pub platform: String,
    pub handle: String,
}

#[derive(uniffi::Record)]
pub struct UserProfileFfi {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub avatar_id: Option<String>,
    pub banner_id: Option<String>,
    pub bio: Option<String>,
    /// online · away · dnd · offline, or "" when hidden.
    pub status: String,
    pub custom_status_text: Option<String>,
    pub custom_status_emoji: Option<String>,
    pub last_seen_at: Option<String>,
    pub on_mobile: bool,
    pub is_pro: bool,
    pub pro_since: Option<String>,
    pub badges: Vec<String>,
    pub time_zone: Option<String>,
    pub links: Vec<ProfileLinkFfi>,
    pub friends_since: Option<String>,
    pub level: Option<u32>,
    pub achievement_count: Option<u32>,
    pub interests: Vec<String>,
    pub friends_only: Vec<String>,
    pub theme_primary: Option<String>,
    pub theme_accent: Option<String>,
    pub is_me: bool,
    pub is_friend: bool,
    pub request_sent: bool,
    pub blocked: bool,
}

#[derive(uniffi::Record)]
pub struct MutualFriendFfi {
    pub user_id: String,
    pub username: String,
    pub avatar_id: Option<String>,
    /// 0..=9999 (shown as `#0042`).
    pub discriminator: Option<u32>,
}

#[derive(uniffi::Record)]
pub struct MutualServerFfi {
    pub server_id: String,
    pub name: String,
}

#[derive(uniffi::Record)]
pub struct MutualsFfi {
    pub friends: Vec<MutualFriendFfi>,
    pub servers: Vec<MutualServerFfi>,
}

/// A `safety_number` card's claimed fields (display only — never trusted).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SafetyCardFfi {
    pub user_id: String,
    pub code: String,
    /// "ABCD EFGH …" for reading aloud / comparing.
    pub code_formatted: String,
    pub device_count: Option<u32>,
}

/// The verdict on a received safety code (cl_sync::safety).
#[derive(uniffi::Enum)]
pub enum SafetyVerdictFfi {
    Match { verified: bool },
    Mismatch,
    Malformed { reason: String },
    SenderMismatch,
    Unavailable { reason: String },
}

/// A link embed under a text message (cl_sync::embeds::row_embeds; desktop ChatPane's embed row, 2026-11-23).
#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum EmbedFfi {
    Invite { code: String },
    /// A YouTube link without a sender preview: the click-to-play card (poster + oEmbed title fetched only when
    /// "Load images from links" is not Never). `start` = `?t=` seconds; `short` = a vertical 9:16 Short.
    YouTube { id: String, url: String, start: u32, short: bool },
    Klipy { url: String },
    Image { url: String, auto_load: bool, gif: bool },
    Link { url: String, domain: String, path: String },
    /// A preview the SENDER built (validated against this reader's own links): see [`LinkEmbedFfi`].
    Sender { embed: LinkEmbedFfi },
    /// A direct video file or clip page without a sender preview: click to play (`gif_loop`: a Tenor / GIPHY / Imgur
    /// .gifv loop, muted and looping, loading like an image when `auto_load`).
    Video { url: String, site: String, host: String, gif_loop: bool, auto_load: bool },
    /// A Twitch / TikTok player the link names, without a sender preview: click to play.
    Frame { url: String, provider: String, id: String },
}

/// An opened `clmedia://` read (embed_media_open).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EmbedMediaOpenFfi {
    pub handle: u64,
    pub mime: String,
    /// Bytes this read returns, if the server said.
    pub length: Option<u64>,
    /// The whole file's size, if known.
    pub total: Option<u64>,
}

/// A sender's preview picture (validated EmbedImage): fetch with `ClEngine::embed_image(json)`.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EmbedImageFfi {
    pub mime: String,
    pub width: u32,
    pub height: u32,
    /// The validated EmbedImage JSON (what `embed_image` takes).
    pub json: String,
    /// Stable cache key (attachment id, or a hash of the inline bytes).
    pub key: String,
    /// The SENDER drew this picture (no picture of the page / video existed): not a picture of anything — never enlarged,
    /// and it says nothing about the media's shape.
    pub designed: bool,
}

/// Desktop `mediaBox` (size follows the media, embeds §11): [width, height] for media of `aspect` under the caps named
/// `expanded` | `compactThumb` | `compactPicture`, raised to `min_width` (TikTok) keeping the aspect.
#[uniffi::export]
pub fn embed_media_box(aspect: f64, caps: String, min_width: f64) -> Vec<f64> {
    let (w, h) = cl_sync::embed_sizing::media_box(aspect, cl_sync::embed_sizing::caps(&caps), min_width);
    vec![w, h]
}

/// Desktop `pickAspect`: [aspect, known (1/0)] from the provider's fixed shape, the media's size, the (non-designed) thumbnail's
/// size, the provider's usual shape, else 16:9. Pass 0 for an unknown value.
#[uniffi::export]
pub fn embed_pick_aspect(media_width: f64, media_height: f64, thumb_width: f64, thumb_height: f64, thumb_designed: bool, provider: f64, provider_default: f64) -> Vec<f64> {
    use cl_sync::embed_sizing as z;
    let nz = |v: f64| (v > 0.0).then_some(v);
    let (a, _, known) = z::pick_aspect(&z::AspectInputs {
        media: Some((nz(media_width), nz(media_height))),
        thumb: Some((nz(thumb_width), nz(thumb_height), thumb_designed)),
        provider: nz(provider),
        provider_default: nz(provider_default),
    });
    vec![a, if known { 1.0 } else { 0.0 }]
}

/// The designed picture (desktop designedThumb.ts): [accent, background (accent sunk 80 % into #101216), tile-letter ink]
/// as `#rrggbb`, and the letter.
#[uniffi::export]
pub fn embed_designed_colours(label: String, color: Option<String>) -> Vec<String> {
    use cl_sync::embed_sizing as z;
    let accent = z::design_accent(&label, color.as_deref());
    let bg = z::mix(&accent, "#101216", 0.8);
    let ink = if z::luminance(&accent) > 0.45 { "#15171c".to_owned() } else { "#ffffff".to_owned() };
    vec![accent, bg, ink, z::design_letter(&label)]
}

/// The "You're leaving Cipherline" dialog for one link (desktop LeavingCipherlineDialog). All text is plain text.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LeaveLinkFfi {
    /// Show the dialog before opening (false = open `href` now).
    pub ask: bool,
    /// `https` · `mailto`
    pub kind: String,
    /// The validated, normalised URL that opens (the ONLY thing Visit may open).
    pub href: String,
    /// https: the destination drawn as scheme + userinfo@ + subdomain + **site** + port + rest.
    pub scheme: String,
    pub userinfo: String,
    pub subdomain: String,
    pub site: String,
    pub port: String,
    pub rest: String,
    /// https: the raw (punycode) host when an international address is shown in Unicode ("International address. Raw form: …").
    pub idn_raw: Option<String>,
    /// The address is shown raw because it could imitate another site: `invalid` · `disallowed-character` · `mixed-script` ·
    /// `whole-script-confusable` (None = not spoofed).
    pub spoof: Option<String>,
    /// A masked link whose text names another site: what it says and where it goes.
    pub mismatch_says: Option<String>,
    pub mismatch_goes_to: Option<String>,
    /// mailto: the recipients as shown, and whether it pre-fills a subject / message.
    pub recipients: Vec<String>,
    pub prefills: bool,
    /// What "Always trust links to …" stores (`trust_domain`) and shows; None = not offered.
    pub trust_domain: Option<String>,
    pub trust_domain_shown: Option<String>,
    /// The trust covers only this exact address (an IP / single-label host), not subdomains.
    pub trust_exact_only: bool,
}

fn leave_link_ffi(m: cl_sync::leave_link::LinkModel, ask: bool) -> LeaveLinkFfi {
    use cl_sync::leave_link as l;
    let p = m.parts.clone();
    let spoof = if m.kind == "https" {
        m.host.as_ref().filter(|h| h.verdict.is_spoof()).map(|h| h.verdict.as_str().to_owned())
    } else if m.spoofed {
        Some(m.recipients.iter().find(|r| r.host.verdict.is_spoof()).map(|r| r.host.verdict.as_str()).unwrap_or("mixed-script").to_owned())
    } else { None };
    LeaveLinkFfi {
        ask, kind: m.kind.to_owned(), href: m.href.clone(),
        scheme: p.as_ref().map(|p| p.scheme.clone()).unwrap_or_default(), userinfo: p.as_ref().map(|p| p.userinfo.clone()).unwrap_or_default(),
        subdomain: p.as_ref().map(|p| p.subdomain.clone()).unwrap_or_default(), site: p.as_ref().map(|p| p.site.clone()).unwrap_or_default(),
        port: p.as_ref().map(|p| p.port.clone()).unwrap_or_default(), rest: p.as_ref().map(|p| p.rest.clone()).unwrap_or_default(),
        idn_raw: m.host.as_ref().filter(|h| h.verdict == l::IdnVerdict::Unicode).map(|h| h.ascii.clone()),
        spoof,
        mismatch_says: m.mismatch.as_ref().map(|x| x.says.clone()), mismatch_goes_to: m.mismatch.as_ref().map(|x| x.goes_to.clone()),
        recipients: m.recipients.iter().map(|r| r.address.clone()).collect(), prefills: m.prefills,
        trust_exact_only: m.trust_domain.as_deref().is_some_and(|d| l::registrable_domain(d).exact_only),
        trust_domain: m.trust_domain, trust_domain_shown: m.trust_domain_shown,
    }
}

/// One trusted website (Settings → Privacy → Trusted websites).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct TrustedDomainFfi {
    /// Stored form (lowercase ASCII / punycode): what Remove takes.
    pub domain: String,
    /// Shown form (Unicode when the IDN rule allows it).
    pub shown: String,
    /// The punycode form when `shown` is Unicode ("And its subdomains · xn--…").
    pub raw: Option<String>,
    /// "This exact address" (IP / single label) vs "And its subdomains".
    pub exact_only: bool,
}

/// One validated sender-built link embed (packages/shared LinkEmbed), shaped for drawing. Every text field is PLAIN
/// TEXT (cleaned and capped by the validator): draw it as text, never markup.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LinkEmbedFfi {
    pub url: String,
    /// card · image · video · player · post
    pub kind: String,
    /// How it is drawn: `web` (Tile / Island / Ambient), `youtube`, `video` (clip / file player), `frame` (Twitch /
    /// TikTok), `post` (X / Reddit) — from this reader's own parse of the link, never a field in the message.
    pub display: String,
    /// The link's host without `www.`.
    pub host: String,
    pub site: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    pub author_handle: Option<String>,
    pub tag: Option<String>,
    /// `#rrggbb` (validated): a faint corner glow only.
    pub color: Option<String>,
    pub published_at: Option<String>,
    pub thumb: Option<EmbedImageFfi>,
    pub author_icon: Option<EmbedImageFfi>,
    pub images: Vec<EmbedImageFfi>,
    /// The sender's media (https, validated): played only on the user's press, through `play_embed_media`.
    pub media_url: Option<String>,
    pub media_mime: Option<String>,
    pub media_width: Option<u32>,
    pub media_height: Option<u32>,
    pub duration_s: Option<f64>,
    pub media_loop: bool,
    pub media_no_audio: bool,
    /// youtube · twitch · tiktok (with `player_id`); the player URL is built by the app (`embed_player_url`).
    pub player_provider: Option<String>,
    pub player_id: Option<String>,
    pub start_s: u32,
    /// A YouTube Short (vertical 9:16), from the link itself.
    pub short: bool,
    pub nsfw: bool,
    pub spoiler: bool,
    pub score: Option<i64>,
    pub comments: Option<i64>,
    /// `x` · `reddit` for a post card.
    pub post_provider: Option<String>,
    /// Medal · Streamable · Imgur · Tenor · GIPHY for a clip page.
    pub clip_provider: Option<String>,
    /// A GIF-like loop (Tenor / GIPHY / Imgur .gifv, or `media.loop`): drawn and played like a GIF.
    pub gif_loop: bool,
    /// A GIF host's loop loads without a tap (desktop: images from that media host load automatically).
    pub gif_auto: bool,
    /// Built on THIS device from the link alone (desktop LocalLinkCard), not by the sender: no "Remove embed".
    pub local: bool,
    /// The MINIMAL card: no title or description of its own — the host is the title and `path_label` stands in.
    pub minimal: bool,
    /// Desktop `linkPathLabel`: decoded path + query, plain text, ≤ 90 characters ("" for the bare root).
    pub path_label: String,
    /// Desktop `siteLetter` of the site (or host): the letter badge when there is no site icon.
    pub site_letter: String,
    /// `media.animated` (2026-11-24): an animated picture (GIF, animated WebP / PNG), drawn under the GIF rules.
    #[uniffi(default = false)]
    pub media_animated: bool,
    /// `media.file` (2026-11-24): the sender's encrypted COPY of the media (validated JSON for `embed_media_copy` / `play_embed_copy`).
    /// When set, the copy is shown / played and NO request goes to `media_url`'s host.
    #[uniffi(default = None)]
    pub media_file: Option<String>,
}

#[derive(uniffi::Record)]
pub struct InvitePreviewFfi {
    pub server_id: String,
    pub name: String,
    pub description: Option<String>,
    pub member_count: u64,
    pub expiry_label: Option<String>,
    pub uses_label: Option<String>,
    pub joined: bool,
    /// Icon reference for `inline_image` (attachment id, key, nonce).
    pub icon_attachment: Option<String>,
    pub icon_key_b64: Option<String>,
    pub icon_nonce_b64: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KlipyMediaFfi {
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub mime: String,
}

/// A KLIPY GIF reference (what a `klipy_gif` message carries, and what a favourite stores).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KlipyGifFfi {
    pub slug: String,
    pub media: KlipyMediaFfi,
    pub title: Option<String>,
}

#[derive(uniffi::Record)]
pub struct KlipyItemFfi {
    pub gif: KlipyGifFfi,
    pub preview: KlipyMediaFfi,
    pub saved: bool,
}

#[derive(uniffi::Record)]
pub struct KlipyPageFfi {
    pub items: Vec<KlipyItemFfi>,
    pub has_next: bool,
}

#[derive(uniffi::Record)]
pub struct KlipyPeekFfi {
    pub items: Vec<KlipyItemFfi>,
    pub has_next: bool,
    pub fresh: bool,
}

#[derive(uniffi::Record)]
pub struct EmojiFfi {
    pub id: String,
    pub native: String,
    pub name: String,
}

#[derive(uniffi::Record)]
pub struct EmojiCategoryFfi {
    pub id: String,
    pub label: String,
    pub emojis: Vec<EmojiFfi>,
}

#[derive(uniffi::Record)]
pub struct EmojiSuggestionFfi {
    pub id: String,
    pub native: String,
    pub name: String,
    /// What it is typed as (`red_heart`).
    pub shortcode: String,
}

#[derive(uniffi::Record)]
pub struct EmojiQueryFfi {
    /// Where the `:` is, in UTF-16 units.
    pub start: u32,
    pub query: String,
}

#[derive(uniffi::Record)]
pub struct PinnedFfi {
    pub message_id: String,
    pub author_name: Option<String>,
    pub kind: String,
    /// The text (at most ~400 characters), or the file name.
    pub snippet: String,
    pub order_at: String,
    /// Attachments: the declared mime type and size in bytes (empty / 0 otherwise). Drives the pin's preview (image, video,
    /// voice, file).
    pub mime: String,
    pub byte_size: u64,
    /// The message is a reply (desktop shows its text; the pins list marks it with the reply glyph).
    pub is_reply: bool,
    /// `server_invite`: the invite code ("Server invite · CODE").
    pub invite_code: Option<String>,
    /// `klipy_gif`: the validated GIF reference (None on a gif row that does not validate).
    pub gif: Option<KlipyGifFfi>,
}

#[derive(uniffi::Record)]
pub struct SharedItemFfi {
    pub message_id: String,
    pub author_name: Option<String>,
    pub order_at: String,
    /// The link, or the attachment's file name.
    pub label: String,
    /// Attachments: declared size in bytes (0 = unknown) and mime type; empty for a link.
    pub byte_size: i64,
    pub mime: String,
    /// Attachments: this device already knows the file cannot be decrypted / fetched.
    pub failed: bool,
    /// Saving it asks first (mobile `fileSafety.ts`, security review F1).
    pub executable: bool,
}

#[derive(uniffi::Record)]
pub struct SharedFfi {
    pub media: Vec<SharedItemFfi>,
    pub files: Vec<SharedItemFfi>,
    pub links: Vec<SharedItemFfi>,
}

#[derive(uniffi::Record)]
pub struct ChatStorageFfi {
    pub message_count: u64,
    pub message_bytes: u64,
    pub attachment_count: u64,
    pub attachment_bytes: u64,
}

#[derive(uniffi::Record)]
pub struct ChatRetentionFfi {
    pub message: String,
    pub attachment: String,
    /// The chat (or, for a channel, its server) has its own windows.
    pub is_override: bool,
}

#[derive(uniffi::Object)]
pub struct ClEngine {
    rt: tokio::runtime::Runtime,
    engine: Arc<Engine>,
    listener: Arc<Mutex<Option<Arc<dyn EngineListener>>>>,
}

fn event_ffi(e: EngineEvent) -> EngineEventFfi {
    match e {
        EngineEvent::Connection(s) => EngineEventFfi::Connection { state: format!("{s:?}") },
        EngineEvent::MessagesChanged(ids) => EngineEventFfi::MessagesChanged { conversation_ids: ids },
        EngineEvent::ConversationsChanged => EngineEventFfi::ConversationsChanged,
        EngineEvent::FriendsChanged => EngineEventFfi::FriendsChanged,
        EngineEvent::Live { name, data_json } => EngineEventFfi::Live { name, data_json },
        EngineEvent::ServersChanged => EngineEventFfi::ServersChanged,
        EngineEvent::ChannelKeysChanged(ids) => EngineEventFfi::ChannelKeysChanged { channel_ids: ids },
        EngineEvent::Media { message_id, conversation_id, state, progress } => EngineEventFfi::Media { message_id, conversation_id, state, progress },
        EngineEvent::SessionEnded(r) => EngineEventFfi::SessionEnded { reason: r },
        EngineEvent::UpgradeRequired => EngineEventFfi::UpgradeRequired,
        EngineEvent::Diagnostic(t) => EngineEventFfi::Diagnostic { text: t },
        EngineEvent::Typing(c) => EngineEventFfi::Typing { conversation_id: c },
        EngineEvent::OwnDataChanged(s) => EngineEventFfi::OwnDataChanged { slot: s },
        EngineEvent::IncomingCall(i) => EngineEventFfi::IncomingCall { call: incoming_ffi(i) },
        EngineEvent::CallRingStopped { call_id, reason } => EngineEventFfi::CallRingStopped { call_id, reason: reason.as_str().into() },
        EngineEvent::CallEnded { call_id } => EngineEventFfi::CallEnded { call_id },
        EngineEvent::CallAnsweredElsewhere { call_id } => EngineEventFfi::CallAnsweredElsewhere { call_id },
        EngineEvent::CallSoloKick { call_id } => EngineEventFfi::CallSoloKick { call_id },
        EngineEvent::CallKeyChanged { conversation_id, call_id, epoch } => EngineEventFfi::CallKeyChanged { conversation_id, call_id, epoch },
        EngineEvent::CallMediaState { channel_id, call_id, user_id, camera, screen_share, muted, deafened, server_muted, server_deafened } =>
            EngineEventFfi::CallMediaState { channel_id, call_id, user_id, camera, screen_share, muted, deafened, server_muted, server_deafened },
        EngineEvent::VoiceStateChanged { channel_id } => EngineEventFfi::VoiceStateChanged { channel_id },
        EngineEvent::ServerRemoved { server_id, server_name, reason } => EngineEventFfi::ServerRemoved { server_id, server_name, reason },
        EngineEvent::CallForceMove(m) => EngineEventFfi::CallForceMove { mv: srv_calls::force_move_ffi(m) },
        EngineEvent::CallForceDisconnect { call_id, channel_id, notice_title, notice } => EngineEventFfi::CallForceDisconnect { call_id, channel_id, notice_title, notice },
        EngineEvent::ReferralRedeemed { username, discriminator } => EngineEventFfi::ReferralRedeemed { username, discriminator },
    }
}

#[uniffi::export]
impl ClEngine {
    /// Open the account database (no network).
    #[uniffi::constructor]
    pub fn open(settings: EngineSettings) -> Result<Arc<Self>, ClError> {
        Self::open_with(settings, 2, false)
    }

    /// ios-nse: open the account database for the iPhone's Notification Service Extension. LEAN: one worker thread, and the caller never
    /// starts the gateway; the core hands call content to the app instead of acting on it, never flushes the outbox and records what it
    /// changed for the app (`cl_sync::xproc`). Opens an EXISTING database only in spirit: the caller checks the file exists first.
    #[uniffi::constructor]
    pub fn open_lean(settings: EngineSettings) -> Result<Arc<Self>, ClError> {
        Self::open_with(settings, 1, true)
    }
}

impl ClEngine {
    fn open_with(settings: EngineSettings, workers: usize, lean: bool) -> Result<Arc<Self>, ClError> {
        let key: [u8; 32] = settings.db_key.as_slice().try_into().map_err(|_| ClError::Failed { message: "db key must be 32 bytes".into() })?;
        cl_sync::identity_watch::app_started();
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(workers).enable_all().thread_name("cl-core").build().map_err(|e| ClError::Failed { message: e.to_string() })?;
        let engine = Engine::open(EngineConfig {
            db_path: Some(PathBuf::from(settings.db_path)),
            db_key: key,
            api: ApiConfig {
                base_url: settings.api_base_url,
                ws_url: settings.ws_url,
                app_version: settings.app_version,
                platform: settings.platform,
                attest_secret: settings.attest_secret,
                extra_roots_pem: settings.extra_roots_pem,
                resolve_overrides: settings.resolve_overrides.into_iter().map(|o| (o.host, o.addr)).collect(),
            },
            device_name: settings.device_name,
            media_dir: Some(PathBuf::from(settings.media_dir)),
        })?;
        engine.set_lean(lean);
        // Own-device sync arms its debounce/retry timers from UI-thread calls that are not inside Tokio.
        engine.set_runtime_handle(rt.handle().clone());
        let listener: Arc<Mutex<Option<Arc<dyn EngineListener>>>> = Arc::new(Mutex::new(None));
        let mut rx = engine.subscribe();
        let l = listener.clone();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let target = l.lock().unwrap().clone();
                        if let Some(t) = target {
                            t.on_event(event_ffi(ev));
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
        Ok(Arc::new(Self { rt, engine, listener }))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    pub fn set_listener(&self, listener: Arc<dyn EngineListener>) {
        *self.listener.lock().unwrap() = Some(listener);
    }

    /// Provide the platform's network question (see [`NetworkProbe`]); `None` removes it. Not asked on the foreground, in a call, or after a
    /// push wake / nudge (those always dial).
    pub fn set_network_probe(&self, probe: Option<Arc<dyn NetworkProbe>>) {
        self.engine.set_net_probe(probe.map(|p| -> cl_net::gateway::NetProbe { Arc::new(move || p.usable()) }));
    }

    pub fn is_signed_in(&self) -> bool {
        self.engine.is_signed_in()
    }

    pub fn user_id(&self) -> Option<String> {
        self.engine.user_id()
    }

    // ── first-run history offer (history_offer.rs) ──
    // The server-relayed history sync is retired: the offer starts the own-device LAN transfer
    // (`near_own_request`), the only way history moves between this account's devices.

    /// Whether to offer "Bring your history over" after sign-in: this device has no history, the
    /// offer was not dismissed, and the account has another device.
    pub async fn history_prompt_needed(&self) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.history_prompt_needed().await }).await.unwrap_or(false)
    }

    /// "Start fresh": never offer history on this device again.
    pub fn dismiss_history_prompt(&self) {
        self.engine.dismiss_history_prompt();
    }

    pub async fn sign_in(&self, identifier: String, password: String) -> Result<SignInOutcome, ClError> {
        let e = self.engine.clone();
        let step = self.rt.spawn(async move { e.sign_in(&identifier, &password).await }).await.map_err(join)??;
        Ok(match step {
            SignInStep::SignedIn => SignInOutcome::SignedIn,
            SignInStep::TwoFactorRequired { method, pending_token } => SignInOutcome::TwoFactorRequired { method, pending_token },
            SignInStep::VerificationRequired { email } => SignInOutcome::VerificationRequired { email },
        })
    }

    /// The account whose local data this signed-out phone holds, if any. Sign-UP asks about it
    /// before submitting the form (a new account is always a different one).
    pub fn previous_account(&self) -> Option<PreviousAccountFfi> {
        self.engine.previous_account().map(|p| PreviousAccountFfi { user_id: p.user_id, username: p.username })
    }

    /// After `ClError::AccountSwitchRequired`: the person confirmed. Erases the previous account's
    /// local data, then finishes the held-back sign-in (returns where it now stands).
    pub async fn confirm_account_switch(&self) -> Result<SignInOutcome, ClError> {
        let e = self.engine.clone();
        let step = self.rt.spawn(async move { e.confirm_account_switch().await }).await.map_err(join)??;
        Ok(match step {
            SignInStep::SignedIn => SignInOutcome::SignedIn,
            SignInStep::TwoFactorRequired { method, pending_token } => SignInOutcome::TwoFactorRequired { method, pending_token },
            SignInStep::VerificationRequired { email } => SignInOutcome::VerificationRequired { email },
        })
    }

    /// After `ClError::AccountSwitchRequired`: the person cancelled. Nothing on the phone changes.
    pub async fn cancel_account_switch(&self) {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.cancel_account_switch().await }).await;
    }

    /// Sign-UP over another account's data, confirmed: erase that data now.
    pub async fn wipe_previous_account(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.wipe_previous_account().await }).await.map_err(join)??;
        Ok(())
    }

    pub async fn complete_two_factor(&self, pending_token: String, code: String, is_backup_code: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.complete_two_factor(&pending_token, &code, is_backup_code).await }).await.map_err(join)??;
        Ok(())
    }

    pub async fn resend_two_factor_email(&self, pending_token: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.resend_two_factor_email(&pending_token).await }).await.map_err(join)??;
        Ok(())
    }

    /// Connect realtime and keep the account in sync.
    pub fn start(&self) {
        let _g = self.rt.enter();
        self.engine.start();
        let e = self.engine.clone();
        self.rt.spawn(async move {
            let _ = e.sync_me().await;
            let _ = e.sync_conversations().await;
        });
    }

    /// App to the foreground / network back.
    pub fn nudge(&self) {
        let _g = self.rt.enter();
        self.engine.nudge();
    }

    /// The OS's verdict on the default network (validated / satisfied). With the gateway's own failures this decides whether the
    /// app may say "offline" at all (cl-sync `conn_judge`): a blip the phone rides through is never announced.
    pub fn os_network(&self, validated: bool) {
        let _g = self.rt.enter();
        self.engine.os_network(validated);
    }

    /// The gateway's real state (`Open`, `Connecting`, `Reconnecting { .. }`, `Paused`, `Stopped`): the UI is told the judged one.
    pub fn connection_raw(&self) -> String {
        self.engine.connection_raw()
    }

    pub fn set_attention(&self, active: bool) {
        self.engine.set_attention(Some(active));
    }

    pub fn pause(&self) {
        self.engine.pause();
    }

    pub fn resume(&self) {
        self.engine.resume();
    }

    pub fn conversations(&self) -> Vec<ConversationFfi> {
        let me = self.engine.user_id().unwrap_or_default();
        // One pass over what is shared by every row (not once per conversation).
        let warned: std::collections::HashSet<String> = self.engine.identity_warning_users().into_iter().collect();
        let own_devs = self.engine.with_read(|s| cl_sync::own_author::own_devices(s.conn()));
        let keywords = self.engine.notif_keywords();
        let modes = self.engine.chat_notif_modes_all();
        // The per-chat reads (last message, unread, mentions, key warnings, names) as a handful of set-based statements for ALL chats.
        // Every one is the per-chat statement with the chat id taken from `conversations` (see `repo::*_all`), and the rows are shaped by
        // the same `shape_row` as `conversation()`: the answer per chat is the per-chat one (parity-tested in `chat_list_parity_tests`).
        let (convs, mut last, counts, kw_mentions, key_warns, names) = self.engine.with_read(|s| {
            let c = s.conn();
            let convs = repo::conversations(c).unwrap_or_default();
            let last = repo::last_messages_all(c).unwrap_or_default();
            let counts = repo::list_counts_all(c, &me, keywords.is_empty()).unwrap_or_default();
            // With custom keywords the text itself decides, as `Engine::mention_count` does (same predicate, same count).
            let mut kw_mentions: std::collections::HashMap<String, u32> = Default::default();
            if !keywords.is_empty() {
                for (conv, t) in repo::unread_texts_all(c, &me).unwrap_or_default() {
                    if cl_sync::text::mentions_me(&t, &me) || cl_sync::notify_rules::matches_keyword(&t, &keywords).is_some() {
                        *kw_mentions.entry(conv).or_default() += 1;
                    }
                }
            }
            let key_warns = repo::meta_map_with_prefix(c, "key_warn:").unwrap_or_default();
            let mut ids: Vec<&str> = convs.iter().filter_map(|v| v.other_user_id.as_deref()).collect();
            ids.push(&me);
            let names = repo::user_names_for(c, &ids).unwrap_or_default();
            (convs, last, counts, kw_mentions, key_warns, names)
        });
        let unread = |id: &str| counts.get(id).map_or(0, |c| c.unread());
        let mention = |id: &str| if keywords.is_empty() { counts.get(id).map_or(0, |c| c.mentions) } else { kw_mentions.get(id).copied().unwrap_or(0) };
        let notif = |id: &str| modes.get(id).copied().unwrap_or(cl_sync::server_ext::NotifMode::All).as_str().to_owned();
        let key_warn = |u: &str| key_warns.contains_key(&format!("key_warn:{u}"));
        let name = |u: &str| names.get(u).cloned();
        let src = RowSrc { unread: &unread, mention: &mention, notif: &notif, key_warn: &key_warn, name: &name };
        convs.into_iter()
            .filter_map(|c| { let l = last.remove(&c.id); self.shape_row(c, l, &me, &warned, &own_devs, &src) })
            .collect::<Vec<_>>()
            .tap_sort()
    }

    /// The ids of the group chats, in one statement (perf-1). For "did a new group appear?" checks that run on every conversations event and
    /// need no row shape: the full [`conversations`] list costs ~8 statements per conversation.
    pub fn group_conversation_ids(&self) -> Vec<String> {
        self.engine.with_read(|s| repo::conversations(s.conn())).unwrap_or_default().into_iter().filter(|c| c.kind == "group").map(|c| c.id).collect()
    }

    /// One conversation, shaped exactly as its row in [`conversations`] (perf-1: a screen that needs ONE row — the open chat's own header —
    /// used to read the whole list, ~8 statements per conversation, on every message that arrived). None when it does not exist or is closed.
    pub fn conversation(&self, conversation_id: String) -> Option<ConversationFfi> {
        let me = self.engine.user_id().unwrap_or_default();
        let warned: std::collections::HashSet<String> = self.engine.identity_warning_users().into_iter().collect();
        let own_devs = self.engine.with_read(|s| cl_sync::own_author::own_devices(s.conn()));
        let c = self.engine.with_read(|s| repo::conversation(s.conn(), &conversation_id)).ok().flatten()?;
        self.conversation_row(c, &me, &warned, &own_devs)
    }

    /// The user has seen the newest message in this conversation (clears its unread count).
    pub fn mark_read(&self, conversation_id: String) {
        let _g = self.rt.enter();
        let _ = self.engine.mark_read(&conversation_id);
    }

    /// A page of a conversation, oldest first: the newest `limit`, or those before `before_order_at`.
    /// (perf-2: shaped by `message_page::shape_page`, the same code `messages_delta` uses; see that file.)
    pub fn messages(&self, conversation_id: String, before_order_at: Option<String>, limit: u32) -> Vec<MessageFfi> {
        self.shape_page(&conversation_id, before_order_at.as_deref(), limit, None).0.into_iter().filter_map(|r| r.row).collect()
    }

    pub fn user_name(&self, user_id: String) -> Option<String> {
        self.engine.user_name(&user_id)
    }

    pub async fn refresh_members(&self, conversation_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_members(&conversation_id).await }).await.map_err(join)??;
        Ok(())
    }

    pub fn send_text(&self, conversation_id: String, text: String, reply_to_id: Option<String>) -> Result<String, ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.send_reply(&conversation_id, &text, reply_to_id.as_deref())?)
    }

    /// Reply from a notification: queue the message AND wait for the send, so it is out before
    /// Android or iOS suspends the app again. Returns true once the server has it (false: it
    /// stays in the outbox and goes with the next flush).
    pub async fn send_text_now(&self, conversation_id: String, text: String) -> Result<bool, ClError> {
        let id = {
            let _g = self.rt.enter();
            self.engine.send_reply(&conversation_id, &text, None)?
        };
        let e = self.engine.clone();
        let sent = self.rt.spawn(async move {
            // A flush already running (the app's own, from the socket) coalesces this one and
            // returns at once, so wait on the message itself: sent, failed, or out of time.
            e.flush_outbox().await;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            loop {
                match e.message_status(&id).as_deref() {
                    Some("sent") => return true,
                    Some("failed") | None => return false,
                    _ if std::time::Instant::now() >= deadline => return false,
                    _ => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
                }
            }
        }).await.unwrap_or(false);
        Ok(sent)
    }

    pub fn edit_message(&self, id: String, text: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.edit_message(&id, &text)?)
    }

    pub fn delete_message(&self, id: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.delete_message(&id)?)
    }

    pub fn react(&self, id: String, emoji: String, add: bool) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.react(&id, &emoji, add)?)
    }

    pub fn set_saved(&self, id: String, saved: bool) -> Result<(), ClError> {
        Ok(self.engine.set_saved(&id, saved)?)
    }

    /// A DM with someone who is no longer your friend: show desktop's frozen banner instead of
    /// the composer, and no reacting.
    pub fn dm_frozen(&self, conversation_id: String) -> bool {
        self.engine.dm_frozen(&conversation_id)
    }

    /// Pin / Unpin (personal; DMs and groups).
    pub fn set_pinned(&self, id: String, pinned: bool) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.set_pinned(&id, pinned)?)
    }

    /// The Pinned Messages list, newest pin first.
    pub fn pinned_messages(&self, conversation_id: String) -> Vec<PinnedFfi> {
        self.engine.pinned_messages(&conversation_id).into_iter().map(|m| {
            let c: serde_json::Value = serde_json::from_str(&m.content_json).unwrap_or(serde_json::Value::Null);
            let is_att = m.kind == "attachment";
            PinnedFfi {
            mime: if is_att { c.get("mime").and_then(|v| v.as_str()).unwrap_or("").to_owned() } else { String::new() },
            byte_size: if is_att { c.get("byte_size").and_then(|v| v.as_u64()).unwrap_or(0) } else { 0 },
            is_reply: m.reply_to_id.is_some(),
            invite_code: (m.kind == "server_invite").then(|| c.get("code").and_then(|v| v.as_str()).map(str::to_owned)).flatten(),
            gif: if m.kind == "klipy_gif" { cl_sync::klipy::parse_ref(&c).map(gif_ffi) } else { None },
            author_name: self.engine.imported_author_name(&m).or_else(|| author_label(&self.engine, m.author_user_id.as_deref())),
            snippet: match m.kind.as_str() {
                "attachment" => serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                    .and_then(|v| v.get("filename").and_then(|f| f.as_str()).map(cl_sync::media::sanitize_filename)).unwrap_or_else(|| "Attachment".into()),
                _ => m.body_text.as_deref().map(cl_sync::format::plain::snippet).unwrap_or_default(),
            },
            message_id: m.id, kind: m.kind, order_at: m.order_at,
            }
        }).collect()
    }

    // ── chat info (cl_sync::chat_info; desktop's right panel) ──

    /// Shared · Media / Files / Links, newest first.
    pub fn shared(&self, conversation_id: String) -> SharedFfi {
        let sh = self.engine.shared(&conversation_id);
        let conv = |v: Vec<cl_sync::chat_info::SharedItem>| v.into_iter().map(|i| SharedItemFfi {
            author_name: author_label(&self.engine, i.author_user_id.as_deref()),
            executable: cl_sync::preview::is_executable(&i.label), message_id: i.message_id, order_at: i.order_at, label: i.label, byte_size: i.byte_size, mime: i.mime, failed: i.failed,
        }).collect();
        SharedFfi { media: conv(sh.media), files: conv(sh.files), links: conv(sh.links) }
    }

    /// Search in chat: matches newest first (author, time, the text as shown).
    pub fn search_messages(&self, conversation_id: String, query: String) -> Vec<PinnedFfi> {
        self.engine.search_messages(&conversation_id, &query, 200).into_iter().map(|m| PinnedFfi {
            author_name: self.engine.imported_author_name(&m).or_else(|| author_label(&self.engine, m.author_user_id.as_deref())),
            snippet: m.body_text.as_deref().map(cl_sync::format::plain::snippet).unwrap_or_default(),
            message_id: m.id, kind: m.kind, order_at: m.order_at,
            mime: String::new(), byte_size: 0, is_reply: m.reply_to_id.is_some(), invite_code: None, gif: None,
        }).collect()
    }

    /// The local row id a reply's `reply_to_id` points at in this conversation, whatever id the
    /// replier used (row id, channel server id, client_msg_id); None when it is not on this phone.
    /// A jump re-checks this after paging older channel history in.
    pub fn reply_target_id(&self, conversation_id: String, reference: String) -> Option<String> {
        self.engine.with_read(|s| cl_sync::reply::preview(s.conn(), &conversation_id, &reference).target_id)
    }

    /// Messages from the newest back to (and including) this one — how many to load to show it.
    pub fn message_depth(&self, conversation_id: String, message_id: String) -> Option<u32> {
        self.engine.message_depth(&conversation_id, &message_id)
    }

    /// The Local storage card's numbers.
    pub fn chat_storage(&self, conversation_id: String) -> ChatStorageFfi {
        let s = self.engine.chat_storage(&conversation_id);
        ChatStorageFfi { message_count: s.message_count, message_bytes: s.message_bytes, attachment_count: s.attachment_count, attachment_bytes: s.attachment_bytes }
    }

    // ── retention (cl_sync::retention; desktop useRetentionPolicy / ConvRetentionSection) ──

    /// `dm` | `group` | `server`.
    pub fn chat_type(&self, conversation_id: String) -> String {
        self.engine.chat_type(&conversation_id)
    }

    /// The windows in force for a chat, and whether they are its own (else the defaults).
    pub fn chat_retention(&self, conversation_id: String) -> ChatRetentionFfi {
        let own = self.engine.chat_retention_override(&conversation_id);
        let w = own.clone().unwrap_or_else(|| self.engine.chat_windows(&conversation_id));
        ChatRetentionFfi { message: w.message, attachment: w.attachment, is_override: own.is_some() }
    }

    /// Give a chat its own windows; both None = back to the defaults. Takes effect with the next
    /// sweep (within 5 minutes) — or now, with `sweep_retention`.
    pub fn set_chat_retention(&self, conversation_id: String, message: Option<String>, attachment: Option<String>) -> Result<(), ClError> {
        let _g = self.rt.enter();
        let w = match (message, attachment) {
            (Some(m), Some(a)) => Some(cl_sync::retention::ChatWindows { message: m, attachment: a }),
            _ => None,
        };
        Ok(self.engine.set_chat_retention(&conversation_id, w.as_ref())?)
    }

    /// Remove everything already outside its window now — one chat, or every chat (None).
    /// Returns how many rows went (desktop "Purge Now" / "Remove N Now").
    pub fn sweep_retention(&self, conversation_id: Option<String>) -> u32 {
        let _g = self.rt.enter();
        self.engine.sweep_retention(conversation_id.as_deref())
    }

    /// How many rows those windows would remove from the chat right now.
    pub fn retention_preview(&self, conversation_id: String, message: String, attachment: String) -> u32 {
        self.engine.retention_preview(&conversation_id, &cl_sync::retention::ChatWindows { message, attachment })
    }

    /// The default window for a chat type (`dm` | `group` | `server`).
    pub fn retention_default(&self, chat_type: String, attachment: bool) -> String {
        self.engine.retention_default(&chat_type, attachment)
    }

    pub fn set_retention_default(&self, chat_type: String, attachment: bool, choice: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.set_retention_default(&chat_type, attachment, Some(&choice))?)
    }

    /// How many rows a new default would remove now, across every chat that uses it.
    pub fn retention_default_preview(&self, chat_type: String, attachment: bool, choice: String) -> u32 {
        let ids: Vec<String> = self.engine.with_read(|s| s.conn().prepare("SELECT DISTINCT conversation_id FROM messages WHERE deleted = 0")
            .and_then(|mut st| st.query_map([], |r| r.get::<_, String>(0)).and_then(|r| r.collect()))).unwrap_or_default();
        ids.into_iter()
            .filter(|id| self.engine.chat_type(id) == chat_type && self.engine.chat_retention_override(id).is_none())
            .map(|id| {
                let mut w = self.engine.chat_windows(&id);
                if attachment { w.attachment = choice.clone() } else { w.message = choice.clone() }
                self.engine.retention_preview(&id, &w)
            })
            .sum()
    }

    pub fn retry_message(&self, id: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.retry_message(&id)?)
    }

    /// DEV ONLY (perf measurement): bulk demo chats + a long thread into the SEPARATE demo database (refuses an account DB).
    pub fn dev_seed_bulk(&self, conversation_id: String, dms: u32, groups: u32, thread_msgs: u32) -> Result<(), ClError> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        Ok(self.engine.dev_seed_bulk(&conversation_id, dms, groups, thread_msgs, now)?)
    }

    /// DEV ONLY: seed a demo conversation into a SEPARATE demo database (refuses an account DB).
    pub fn dev_seed_demo(&self, conversation_id: String) -> Result<(), ClError> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        Ok(self.engine.dev_seed_demo(&conversation_id, now)?)
    }

    /// Queue a file (an app-private copy the engine now owns and deletes after upload).
    pub fn queue_attachment(&self, conversation_id: String, local_path: String, filename: String, mime: String) -> Result<String, ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.queue_attachment(&conversation_id, &local_path, &filename, &mime)?)
    }

    /// Decrypted bytes of a message's attachment (downloads + caches the ciphertext if needed).
    pub async fn fetch_media(&self, message_id: String) -> Result<Vec<u8>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.fetch_media(&message_id).await }).await.map_err(join)??)
    }

    /// Decrypt a message's attachment into `dest_path` (save, share, playback).
    pub async fn export_media(&self, message_id: String, dest_path: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.export_media(&message_id, &dest_path).await }).await.map_err(join)??;
        Ok(())
    }

    pub fn set_media_dims(&self, message_id: String, width: i64, height: i64) {
        let _ = self.engine.set_media_dims(&message_id, width, height);
    }

    /// Desktop A1/A6: attachments under this size decrypt automatically.
    /// The inline preview desktop shows for a document attachment. Office files over 5 MiB
    /// answer `NeedsConsent` (or a refusal over 25 MiB) BEFORE anything is downloaded;
    /// `force` = the user tapped "Preview anyway". `sheet` picks the workbook tab.
    pub async fn preview_attachment(&self, message_id: String, sheet: u32, force: bool) -> Result<PreviewFfi, ClError> {
        use cl_sync::preview::{self as pv, FileKind, Preview};
        let e = self.engine.clone();
        let (mime, name, size) = e.media_identity(&message_id)?;
        let kind = pv::classify(&mime, &name);
        if matches!(kind, FileKind::Excel | FileKind::Word) {
            if size > pv::OFFICE_MAX_BYTES {
                return Ok(PreviewFfi::Unavailable { reason: format!("Too large to preview ({:.1} MB).", size as f64 / 1_048_576.0) });
            }
            if size > pv::OFFICE_AUTO_BYTES && !force {
                return Ok(PreviewFfi::NeedsConsent);
            }
        }
        let bytes = self.rt.spawn(async move { e.fetch_media(&message_id).await }).await.map_err(join)??;
        let p = tokio::task::spawn_blocking(move || pv::preview(&kind, &bytes, sheet as usize, force)).await.map_err(join)?;
        Ok(match p {
            Preview::Table(t) => PreviewFfi::Table { rows: t.rows, total_rows: t.total_rows as u64, total_cols: t.total_cols as u64, partial: t.partial, sheet_names: t.sheet_names },
            Preview::Text { text, cut, empty } => PreviewFfi::Text { text, cut, empty },
            Preview::NeedsConsent => PreviewFfi::NeedsConsent,
            Preview::Unavailable(reason) => PreviewFfi::Unavailable { reason },
        })
    }

    /// The cached friends list (None until the first fetch ever succeeded).
    pub fn friends(&self) -> Option<FriendsFfi> {
        self.engine.friends().map(|f| self.friends_ffi(f))
    }

    pub async fn refresh_friends(&self) -> Result<FriendsFfi, ClError> {
        let e = self.engine.clone();
        let f = self.rt.spawn(async move { e.refresh_friends().await }).await.map_err(join)??;
        Ok(self.friends_ffi(f))
    }

    pub async fn send_friend_request(&self, tag: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.send_friend_request(&tag).await }).await.map_err(join)??)
    }

    pub async fn accept_friend(&self, friend_table_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.accept_friend(&friend_table_id).await }).await.map_err(join)??)
    }

    /// Decline a request or remove a friend.
    pub async fn remove_friend(&self, user_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.remove_friend(&user_id).await }).await.map_err(join)??)
    }

    pub async fn set_blocked(&self, user_id: String, blocked: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.set_blocked(&user_id, blocked).await }).await.map_err(join)??)
    }

    /// Find or create the DM with a friend (desktop handleMessageFriend); returns it.
    pub async fn open_dm(&self, user_id: String) -> Result<ConversationFfi, ClError> {
        let e = self.engine.clone();
        let id = self.rt.spawn(async move { e.open_dm(&user_id).await }).await.map_err(join)??;
        self.conversations().into_iter().find(|c| c.id == id).ok_or_else(|| ClError::Failed { message: "Failed to start DM".into() })
    }

    pub async fn create_group(&self, title: String, user_ids: Vec<String>) -> Result<ConversationFfi, ClError> {
        let e = self.engine.clone();
        let id = self.rt.spawn(async move { e.create_group(&title, &user_ids).await }).await.map_err(join)??;
        self.conversations().into_iter().find(|c| c.id == id).ok_or_else(|| ClError::Failed { message: "Failed to create group".into() })
    }

    pub fn close_chat(&self, conversation_id: String, delete_history: bool) {
        let _ = self.engine.close_chat(&conversation_id, delete_history);
    }

    pub async fn group_members(&self, conversation_id: String) -> Result<Vec<MemberFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.group_members(&conversation_id).await }).await.map_err(join)??;
        Ok(v.into_iter().map(|(user_id, username)| MemberFfi { user_id, username }).collect())
    }

    pub async fn rename_group(&self, conversation_id: String, title: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.rename_group(&conversation_id, &title).await }).await.map_err(join)??)
    }

    pub async fn add_group_member(&self, conversation_id: String, user_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.add_group_member(&conversation_id, &user_id).await }).await.map_err(join)??)
    }

    pub async fn leave_group(&self, conversation_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.leave_group(&conversation_id).await }).await.map_err(join)??)
    }

    pub fn servers(&self) -> Option<Vec<ServerFfi>> {
        self.engine.servers().map(|v| v.into_iter().map(|s| server_ffi(&self.engine, s)).collect())
    }

    pub async fn refresh_servers(&self) -> Result<Vec<ServerFfi>, ClError> {
        let e = self.engine.clone();
        // The mapping runs on the runtime too: after an `await` the rest of a uniffi async fn is polled on the CALLER's
        // thread (the UI thread), and `server_ffi` reads the store (badge counts) — it waited out every sync there.
        Ok(self.rt.spawn(async move { let v = e.refresh_servers().await?; Ok::<_, cl_sync::SyncError>(v.into_iter().map(|s| server_ffi(&e, s)).collect::<Vec<_>>()) }).await.map_err(join)??)
    }

    /// Returns the joined server's id (may be empty on an older API).
    pub async fn join_server(&self, input: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.join_server(&input).await }).await.map_err(join)??)
    }

    /// A server channel presented as a thread (kind "channel"), for the shared thread UI.
    pub fn channel_thread(&self, server_id: String, channel_id: String) -> Option<ConversationFfi> {
        let ch = self.engine.server_layout(&server_id)?.channels.into_iter().find(|c| c.channel_id == channel_id)?;
        Some(ConversationFfi { id: ch.channel_id, kind: "channel".into(), title: Some(ch.name), other_user_id: None, last_order_at: None, unread: ch.unread, preview: None, activity_at: String::new(), is_self: false, mention_count: 0, unverified: false, last_status: None, display_name: String::new(), notif_mode: "all".into() })
    }

    /// Fetch + decrypt the newest page of a channel (or the page before `before_id`).
    pub async fn sync_channel(&self, server_id: String, channel_id: String, before_id: Option<String>) -> Result<u32, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sync_channel(&server_id, &channel_id, before_id.as_deref()).await }).await.map_err(join)??)
    }

    /// Pull this device's pending channel keys for a server.
    pub async fn pull_channel_keys(&self, server_id: String) -> Result<u32, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.pull_channel_keys(&server_id).await }).await.map_err(join)??.installed)
    }

    pub fn server_layout(&self, server_id: String) -> Option<ServerLayoutFfi> {
        self.engine.server_layout(&server_id).map(|l| layout_ffi(&self.engine, l))
    }

    /// The channel list order for the server page (cached layout): calls always at the bottom.
    pub fn server_channel_list(&self, server_id: String) -> Option<ChannelListFfi> {
        self.engine.server_layout(&server_id).map(|l| channel_list_ffi(&self.engine, &l))
    }

    pub async fn refresh_server_layout(&self, server_id: String) -> Result<ServerLayoutFfi, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move {
            let l = e.refresh_server_layout(&server_id).await?;
            // key-parity: the UI reads a server's layout when it is OPENED; that is also when desktop files the key asks for every
            // channel of the server (not only the one opened). Foreground only, coalesced (core).
            e.server_opened_for_keys(&server_id);
            Ok::<_, cl_sync::SyncError>(layout_ffi(&e, l))
        }).await.map_err(join)??)
    }

    pub async fn sign_out(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sign_out().await }).await.map_err(join)??)
    }

    /// How many devices the account has (this phone included); None when it cannot be asked.
    pub async fn device_count(&self) -> Option<u32> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.device_count().await }).await.ok().flatten()
    }

    pub async fn devices(&self) -> Result<Vec<DeviceFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.devices().await }).await.map_err(join)??;
        Ok(v.into_iter().map(|d| DeviceFfi { device_id: d.device_id, device_name: d.device_name, platform: d.platform, created_at: d.created_at,
            last_seen_at: d.last_seen_at, last_active_on: d.last_active_on, current: d.current }).collect())
    }

    pub async fn revoke_device(&self, device_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.revoke_device(&device_id).await }).await.map_err(join)??)
    }

    pub async fn revoke_other_devices(&self) -> Result<u32, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.revoke_other_devices().await }).await.map_err(join)??)
    }

    pub async fn my_profile(&self) -> Result<ProfileFfi, ClError> {
        let e = self.engine.clone();
        let (username, tag, bio) = self.rt.spawn(async move { e.my_profile().await }).await.map_err(join)??;
        Ok(ProfileFfi { username, tag, bio })
    }

    /// The account's own `/auth/me` as JSON, read patiently (cl_sync::own_me): transient failures — network, 5xx, a short 429, a
    /// session still being set up — are retried with back-off before an error comes back. For the Settings → Profile editor.
    pub async fn auth_me_json(&self) -> Result<String, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.auth_me_patient().await }).await.map_err(join)??;
        Ok(v.to_string())
    }

    pub async fn update_profile(&self, username: Option<String>, bio: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.update_profile(username.as_deref(), bio.as_deref()).await }).await.map_err(join)??)
    }

    // ── Own presence + pictures (cl_sync::own_profile) ──
    pub async fn own_status(&self) -> Result<OwnStatusFfi, ClError> {
        let e = self.engine.clone();
        Ok(own_ffi(self.rt.spawn(async move { e.own_status().await }).await.map_err(join)??))
    }

    pub fn own_status_cached(&self) -> OwnStatusFfi { own_ffi(self.engine.own_status_cached()) }

    /// `clear_mode`: 0 = leave the stored expiry, 1 = never clear, 2 = clear at `expires_at_ms`.
    pub async fn set_own_status(&self, status: String, text: Option<String>, emoji: Option<String>, clear_mode: u8, expires_at_ms: i64) -> Result<OwnStatusFfi, ClError> {
        let e = self.engine.clone();
        let exp = match clear_mode { 0 => None, 1 => Some(None), _ => Some(Some(expires_at_ms)) };
        Ok(own_ffi(self.rt.spawn(async move { e.set_own_status(&status, text.as_deref(), emoji.as_deref(), exp).await }).await.map_err(join)??))
    }

    /// The end of a "Clear after" choice (ms), or -1 for never. `end_of_today_ms` is local midnight.
    pub fn clear_after_ms(&self, option: String, now_ms: i64, end_of_today_ms: i64) -> i64 {
        cl_sync::own_profile::clear_after_ms(&option, now_ms, end_of_today_ms).unwrap_or(-1)
    }

    /// Why a status line is refused, or none when it is fine.
    pub fn status_text_error(&self, text: String) -> Option<String> { cl_sync::own_profile::validate_status_text(&text).err() }

    pub fn idle_minutes(&self) -> u32 { cl_sync::own_profile::idle_minutes(self.engine.setting("notif.idle_timeout_minutes").as_deref()) }

    /// This device is (no longer) idle — `presence:idle`.
    pub fn report_idle(&self, idle: bool) { self.engine.report_idle(idle) }

    /// Upload a cropped avatar (`banner = false`) or banner; returns the attachment id.
    pub async fn set_profile_image(&self, banner: bool, bytes: Vec<u8>) -> Result<String, ClError> {
        let e = self.engine.clone();
        let kind = if banner { cl_sync::own_profile::ImageKind::Banner } else { cl_sync::own_profile::ImageKind::Avatar };
        Ok(self.rt.spawn(async move { e.set_profile_image(kind, bytes).await }).await.map_err(join)??)
    }

    /// Upload a cropped group photo for a group you are in; returns the attachment id.
    pub async fn set_group_image(&self, conversation_id: String, bytes: Vec<u8>) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.set_group_image(&conversation_id, bytes).await }).await.map_err(join)??)
    }

    pub async fn remove_profile_image(&self, banner: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        let kind = if banner { cl_sync::own_profile::ImageKind::Banner } else { cl_sync::own_profile::ImageKind::Avatar };
        Ok(self.rt.spawn(async move { e.remove_profile_image(kind).await }).await.map_err(join)??)
    }

    /// Startup self-heal of the public avatar (desktop `syncPublicAvatar`): "none" | "upload" | "removed".
    /// On "upload" read your decrypted avatar, make a still, and call [`Self::publish_public_avatar`].
    pub async fn public_avatar_sync_action(&self, avatar_id: Option<String>) -> Result<String, ClError> {
        let e = self.engine.clone();
        let a = self.rt.spawn(async move { e.public_avatar_sync_action(avatar_id.as_deref()).await }).await.map_err(join)??;
        Ok(match a { cl_sync::public_avatar::Action::None => "none", cl_sync::public_avatar::Action::Upload => "upload", cl_sync::public_avatar::Action::Remove => "removed" }.into())
    }

    /// `PUT /users/me/public-avatar?source=<avatar id>` with a plaintext still (PNG / JPEG, at most 2 MB).
    pub async fn publish_public_avatar(&self, source_id: String, image: Vec<u8>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.publish_public_avatar(&source_id, image).await }).await.map_err(join)??)
    }

    // ── Screen Lock PIN verifier (desktop-compatible) ──
    pub fn pin_make_verifier(&self, pin: String) -> Result<String, ClError> {
        cl_sync::screen_lock::make_verifier(&pin).map_err(|e| ClError::Failed { message: e })
    }
    pub fn pin_check(&self, pin: String, verifier: String) -> bool { cl_sync::screen_lock::check_verifier(&pin, &verifier) }

    pub async fn totp_enabled(&self) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.totp_enabled().await }).await.map_err(join)??)
    }

    pub async fn send_deletion_code(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.send_deletion_code().await }).await.map_err(join)??)
    }

    pub async fn delete_account(&self, password: String, totp_code: Option<String>, email_code: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.delete_account(&password, totp_code.as_deref(), email_code.as_deref()).await }).await.map_err(join)??)
    }

    /// Privacy prefs: "read_receipts", "allow_friend_requests", "show_mobile_presence" (default on).
    pub fn pref(&self, key: String) -> bool {
        self.engine.pref(&key)
    }

    pub async fn set_pref(&self, key: String, on: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.set_pref(&key, on).await }).await.map_err(join)??)
    }

    /// This device's id (Settings → Advanced).
    pub fn device_id(&self) -> Option<String> {
        self.engine.device_id()
    }

    /// `provider`: "fcm" (Android) or "apns" (iOS).
    pub async fn register_push_token(&self, provider: String, token: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.register_push_token(&provider, &token).await }).await.map_err(join)??)
    }

    /// ios-nse: register with an APNs mode (`Some("nse")` only from a build that HAS the Notification Service Extension and a database it
    /// can open). An API that refuses the unknown field gets the plain registration instead (today's silent wakes). True = mode accepted.
    pub async fn register_push_token_mode(&self, provider: String, token: String, apns_mode: Option<String>) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.register_push_token_mode(&provider, &token, apns_mode.as_deref()).await }).await.map_err(join)??)
    }

    /// What the last token registration got: `nse` | `refused` (the server does not know the mode yet) | `silent`, or none.
    pub fn apns_mode_state(&self) -> Option<String> { self.engine.apns_mode_state() }

    /// ios-nse, the extension's pass (lean engine): the push-wake pass bounded by `budget_ms`, then what to announce (each message once
    /// across the app and the extension: the notified cursors are compare-and-set). `completed` = the pass read everything.
    pub async fn nse_wake(&self, budget_ms: u64) -> NseWakeFfi {
        let e = self.engine.clone();
        let completed = self.rt.spawn(async move { e.lean_wake(std::time::Duration::from_millis(budget_ms)).await }).await.unwrap_or(false);
        NseWakeFfi { items: self.take_notifications(), completed }
    }

    /// ios-nse, the extension's last call before it closes the database: records what it changed for the app and waits (at most
    /// `max_ms`) for a token refresh in flight, so a rotated refresh token is always persisted.
    pub async fn nse_finish(&self, max_ms: u64) {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.settle_refresh(std::time::Duration::from_millis(max_ms)).await; e.finish_lean_pass(); }).await;
    }

    /// ios-nse, app: re-read what the extension changed (emits the usual events) and replay call content it handed over. True = anything.
    pub fn adopt_external_changes(&self) -> bool {
        let _g = self.rt.enter();
        self.engine.adopt_external_changes()
    }

    /// 0xdead10cc: iOS kills a SUSPENDED process that holds a lock on a file in a shared container, and every open WAL connection (also
    /// one opened in the instant before suspension) holds one. Raise (`on`) or lower the DATABASE GATE: while raised, NOTHING opens a
    /// database connection and the engine starts no database-backed background work; every access FAILS FAST (a read returns what a
    /// failed read returns, never stale data) and is counted (`db_refusals`). Instant, no I/O, any thread. Lowering it is `resume_db`.
    pub fn db_refuse(&self, on: bool) {
        let _g = self.rt.enter();
        self.engine.db_refuse(on);
    }

    /// Raise the gate AND close every database connection, readers and writer, after waiting up to `wait_ms` in total for what is
    /// running (checkpoints the log first). True = nothing is open any more. Idempotent. Blocks up to `wait_ms`: call it off the main
    /// thread (except from a background-task expiration handler, with a small wait). The extensions use this form; the app raises the
    /// gate itself (`db_refuse`) and closes with `close_db`.
    pub fn suspend_db(&self, wait_ms: u64) -> bool { self.engine.suspend_db(wait_ms) }

    /// Close every connection WITHOUT touching the gate (see `Engine::close_db`). True = nothing is open any more.
    pub fn close_db(&self, wait_ms: u64) -> bool { self.engine.close_db(wait_ms) }

    /// The process may use the database again (foreground, a background wake window, a call): lower the gate. What the engine skipped
    /// while it was up (a socket trigger, a pull) is made up once.
    pub fn resume_db(&self) {
        let _g = self.rt.enter();
        self.engine.resume_db();
    }

    /// Accesses refused since launch because the gate was up (a debug build logs this to show what tried to touch the database).
    pub fn db_refusals(&self) -> u64 { self.engine.db_refusals() }

    /// Whether the gate is up.
    pub fn db_gate_up(&self) -> bool { self.engine.db_suspended() }

    /// Whether any database connection of this process is open right now (writer or a reader). False = no file lock is held.
    pub fn db_connections_open(&self) -> bool { self.engine.db_connections_open() }

    pub async fn clear_push_token(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.clear_push_token().await }).await.map_err(join)??)
    }

    /// A wake push arrived (app possibly in the background): pull + decrypt, then return what
    /// to show — one notification per conversation, each message notified once.
    pub async fn handle_wake(&self) -> Vec<NotificationFfi> {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.on_wake().await }).await;
        // late-notif: the pass could not read the other devices' read cursors (a radio that just woke, a late push). Ask once more before any
        // banner is built from the state we have; `take_notifications` itself withholds an old unread message while this stays unverified.
        if !self.engine.read_state_fresh() {
            let e = self.engine.clone();
            let _ = self.rt.spawn(async move { e.refresh_read_state().await }).await;
        }
        self.take_notifications()
    }

    /// late-notif: a `read_sync` push (something was read on another of this account's devices). Reports reads this phone could not, then
    /// refreshes every read cursor (DMs, groups, server channels) so the caller can withdraw banners and fix the badge. Builds no banner.
    /// True when the refresh completed.
    pub async fn handle_read_sync(&self) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.flush_pending_reads().await; e.refresh_read_state().await }).await.unwrap_or(false)
    }

    /// Missed calls this phone has not announced yet (each is returned once and acked on the server). Call after `handle_wake`.
    /// Empty on no network, no records or an API without the route.
    pub async fn take_missed_calls(&self) -> Vec<MissedCallFfi> {
        let e = self.engine.clone();
        let list = self.rt.spawn(async move { e.take_missed_calls().await }).await.unwrap_or_default();
        list.into_iter().map(|m| MissedCallFfi { call_id: m.call_id, conversation_id: m.conversation_id, at_ms: m.at_ms, caller_name: m.caller_name, is_group: m.is_group }).collect()
    }

    /// New incoming friend requests since the last call (each is announced once).
    pub fn take_friend_notices(&self) -> Vec<FriendNoticeFfi> {
        self.engine.take_friend_notices().into_iter().map(|p| FriendNoticeFfi { user_id: p.user_id, username: p.username }).collect()
    }

    /// Refresh what this account's OTHER devices have read (DM/group read cursors, server-counted channel unread),
    /// bounded to ~4 s. True when everything refreshed. Banners are only built after this ran (a wake does it first).
    pub async fn refresh_read_state(&self) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_read_state().await }).await.unwrap_or(false)
    }

    /// Whether the last read-state refresh fully succeeded (false: banners used the freshest state we had; re-check).
    pub fn read_state_fresh(&self) -> bool { self.engine.read_state_fresh() }

    /// Whether something unread still stands behind a banner (a chat or a channel by id). False once it
    /// was read here or on another device: the banner should be taken down.
    pub fn still_unread(&self, id: String) -> bool {
        self.engine.still_unread(&id)
    }

    /// Notifications for messages that arrived while the app was in the background.
    pub fn take_notifications(&self) -> Vec<NotificationFfi> {
        self.engine.take_notifications().into_iter()
            .map(|n| NotificationFfi {
                conversation_id: n.conversation_id,
                title: n.title,
                body: n.body,
                count: n.count,
                is_group: n.is_group,
                sender_user_id: n.sender_user_id,
                lines: n.lines.into_iter().map(|l| NotificationLineFfi { author_user_id: l.author_user_id, author_name: l.author_name, text: l.text, at_ms: l.at_ms, message_id: l.message_id, media: l.media }).collect(),
                is_mention: n.is_mention,
                badge: n.badge,
                server_id: n.server.as_ref().map(|s| s.server_id.clone()),
                server_name: n.server.as_ref().map(|s| s.server_name.clone()),
                channel_name: n.server.map(|s| s.channel_name),
                reaction_only: n.reaction_only,
            })
            .collect()
    }

    /// A user's decrypted profile picture, or None. `network = false`: from this device's
    /// cache only (notifications never wait on a request).
    pub async fn avatar(&self, user_id: String, network: bool) -> Option<Vec<u8>> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.avatar(&user_id, network).await }).await.ok().flatten()
    }

    /// Keep first-frame avatar stills in this directory (iOS app: the App Group cache the notification extension reads; empty = beside the
    /// picture cache again). Call once after opening.
    pub fn set_still_dir(&self, dir: String) {
        self.engine.set_still_dir(if dir.is_empty() { None } else { Some(std::path::PathBuf::from(dir)) });
    }

    /// [`Self::avatar`] for surfaces that cannot animate (notification banners): an animated picture arrives as a small PNG of its
    /// first frame (derived once, cached encrypted beside the ciphertext), anything else as the ordinary bytes.
    pub async fn avatar_still(&self, user_id: String, network: bool) -> Option<Vec<u8>> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.avatar_still(&user_id, network).await }).await.ok().flatten()
    }

    /// A profile image (picture or banner) by its attachment id, decrypted on this device.
    pub async fn profile_image(&self, attachment_id: String) -> Option<Vec<u8>> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.profile_image(&attachment_id, true).await }).await.ok().flatten()
    }

    /// Someone's profile (desktop's profile card).
    pub async fn profile(&self, user_id: String) -> Result<UserProfileFfi, ClError> {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.profile(&user_id).await }).await.map_err(join)??;
        Ok(self.user_profile_ffi(p))
    }

    /// Report someone (desktop ReportModal): reason value from `report_types()`.
    pub async fn report_user(&self, user_id: String, report_type: String, description: Option<String>, snippet: Option<String>) -> Result<ReportVerdictFfi, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.report_user(&user_id, &report_type, description.as_deref(), snippet.as_deref()).await }).await.map_err(join)??;
        Ok(ReportVerdictFfi { evidence: v.evidence, reason: v.reason, report_id: v.report_id })
    }

    /// Attach a picked screenshot's bytes to a report just filed (PNG/JPEG/WebP <= 8 MiB, max 4;
    /// never for a child-safety report). `false` = not attached; the report itself stands.
    pub async fn report_attach_screenshot(&self, report_id: String, bytes: Vec<u8>) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.report_attach_screenshot(&report_id, bytes).await }).await.unwrap_or(false)
    }

    /// Attach the decrypted image of a VERIFIED attachment message to a report just filed.
    pub async fn report_attach_message_file(&self, report_id: String, message_id: String) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.report_attach_message_file(&report_id, &message_id).await }).await.unwrap_or(false)
    }

    /// The emoji / stickers of the reported message that are in `sent_text` (the verified preview, or the excerpt as edited) and what
    /// the team will see of each. Local; nothing leaves the device. Empty for an ordinary text message.
    pub fn report_emoji_items(&self, message_id: String, sent_text: String) -> Vec<ReportEmojiItemFfi> {
        self.engine.report_emoji_items(&message_id, &sent_text).into_iter().map(|i| ReportEmojiItemFfi { name: i.name, id: i.id, source: i.source, state: i.state }).collect()
    }

    /// Upload the personal sticker / emoji pictures of the reported message to a report just filed (never for a child-safety report).
    /// A refusal or an API without the route is counted in `failed`; the report stands.
    pub async fn report_attach_emoji(&self, report_id: String, message_id: String, sent_text: String) -> ReportEmojiResultFfi {
        let e = self.engine.clone();
        let (attached, failed) = self.rt.spawn(async move { e.report_attach_emoji(&report_id, &message_id, &sent_text).await }).await.unwrap_or((0, 0));
        ReportEmojiResultFfi { attached, failed }
    }

    /// "" (no verified file), "ok" (the image can go with the report), "type" / "size" (it cannot).
    pub fn report_file_state(&self, message_id: String) -> String { self.engine.report_file_state(&message_id).to_owned() }

    /// Desktop `pickReportImages` for one picked file: the image kind from its first bytes
    /// ("" = not a PNG/JPEG/WebP), so the picker can refuse it before upload.
    pub fn report_image_kind(&self, head: Vec<u8>) -> String { cl_sync::profile::sniff_report_image(&head).unwrap_or("").to_owned() }

    /// Can this message be reported as VERIFIED (message franking)? `Ok(preview)` = yes, the text
    /// that will go; an error carries the desktop wording for why it will be unverified.
    pub fn report_proof(&self, message_id: String) -> ReportProofFfi {
        match self.engine.report_proof(&message_id) {
            Ok(preview) => ReportProofFfi { verified: true, preview, why: String::new() },
            Err(why) => ReportProofFfi { verified: false, preview: String::new(), why },
        }
    }

    /// Report one message: franked when it can be, else as the typed excerpt.
    pub async fn report_message(&self, user_id: String, report_type: String, description: Option<String>, message_id: String, snippet: Option<String>) -> Result<ReportVerdictFfi, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.report_message(&user_id, &report_type, description.as_deref(), &message_id, snippet.as_deref()).await }).await.map_err(join)??;
        Ok(ReportVerdictFfi { evidence: v.evidence, reason: v.reason, report_id: v.report_id })
    }

    /// Friends you share and servers you are both in.
    pub async fn mutuals(&self, user_id: String) -> Result<MutualsFfi, ClError> {
        let e = self.engine.clone();
        let m = self.rt.spawn(async move { e.mutuals(&user_id).await }).await.map_err(join)??;
        Ok(MutualsFfi {
            friends: m.friends.into_iter().map(|f| MutualFriendFfi { user_id: f.user_id, username: f.username, avatar_id: f.avatar_id, discriminator: f.discriminator }).collect(),
            servers: m.servers.into_iter().map(|(server_id, name)| MutualServerFfi { server_id, name }).collect(),
        })
    }

    // ── safety codes (cl_sync::safety; desktop SafetyNumberEmbed) ──

    /// Send your own safety code into this DM.
    pub async fn share_safety_code(&self, conversation_id: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.share_safety_code(&conversation_id).await }).await.map_err(join)??)
    }

    /// Check a received card against this device's own fetch of the SENDER's keys
    /// (`sender_user_id` = the envelope's sender, never the card's claim).
    pub async fn check_safety_code(&self, sender_user_id: Option<String>, claimed_user_id: Option<String>, code: String) -> SafetyVerdictFfi {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.check_safety_code(sender_user_id.as_deref(), claimed_user_id.as_deref(), &code).await }).await
            .unwrap_or(cl_sync::safety::Verdict::Unavailable("Could not compute the expected code.".into()));
        use cl_sync::safety::Verdict as V;
        match v {
            V::Match { verified } => SafetyVerdictFfi::Match { verified },
            V::Mismatch => SafetyVerdictFfi::Mismatch,
            V::Malformed(reason) => SafetyVerdictFfi::Malformed { reason },
            V::SenderMismatch => SafetyVerdictFfi::SenderMismatch,
            V::Unavailable(reason) => SafetyVerdictFfi::Unavailable { reason },
        }
    }

    /// "I compared this elsewhere" (only after a match).
    pub async fn attest_safety_code(&self, user_id: String, code: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.attest_safety_code(&user_id, &code).await }).await.map_err(join)??)
    }

    // ── link embeds (cl_sync::embeds) ──

    pub async fn invite_preview(&self, code: String) -> Result<InvitePreviewFfi, ClError> {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.invite_preview(&code).await }).await.map_err(join)??;
        Ok(InvitePreviewFfi { server_id: p.server_id, name: p.name, description: p.description, member_count: p.member_count, expiry_label: p.expiry_label, uses_label: p.uses_label, joined: p.joined, icon_attachment: p.icon.as_ref().map(|i| i.0.clone()), icon_key_b64: p.icon.as_ref().map(|i| i.1.clone()), icon_nonce_b64: p.icon.map(|i| i.2) })
    }

    /// An image link's bytes (memory only; no referrer, none of our headers).
    pub async fn remote_image(&self, url: String) -> Result<Vec<u8>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.remote_image(&url).await }).await.map_err(join)??)
    }

    /// A YouTube video's poster JPEG (320x180) by video id: guarded fetch of `img.youtube.com` only, memory only.
    pub async fn youtube_thumbnail(&self, id: String) -> Result<Vec<u8>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.youtube_thumbnail(&id).await }).await.map_err(join)??)
    }

    /// `always` · `known` · `never` (Privacy → Load images from links).
    pub fn image_auto_load(&self) -> String { self.engine.image_auto_load() }

    /// "Show embeds" (Settings → Privacy; `privacy.show_embeds`, default on, backed up).
    pub fn show_embeds(&self) -> bool { self.engine.show_embeds() }
    /// "Compact embeds" (Settings → Appearance → Link previews; `appearance.compact_embeds`, default off, this device only).
    pub fn compact_embeds(&self) -> bool { self.engine.compact_embeds() }

    /// "You're leaving Cipherline" (desktop openExternalLink): the dialog model for a CONTENT link (message text, masked link,
    /// embed, profile, presence) and whether it must show before opening (`ask`; false = open now). None = it never opens
    /// (unparseable, or not https / mailto). `label` = a masked link's visible text.
    pub fn leave_link_check(&self, url: String, label: Option<String>) -> Option<LeaveLinkFfi> {
        let (m, ask) = self.engine.leave_link_check(&url, label.as_deref())?;
        Some(leave_link_ffi(m, ask))
    }
    /// Settings → Privacy → Trusted websites, filtered by the search box (IDN-aware; empty = all), sorted.
    pub fn trusted_link_domains(&self, query: String) -> Vec<TrustedDomainFfi> {
        use cl_sync::leave_link as l;
        l::filter_trusted(&self.engine.trusted_link_domains(), &query).into_iter().map(|d| {
            let disp = l::host_display(&d);
            TrustedDomainFfi { exact_only: l::registrable_domain(&d).exact_only, shown: disp.shown.clone(), raw: (disp.verdict == l::IdnVerdict::Unicode).then(|| d.clone()), domain: d }
        }).collect()
    }
    /// How many trusted websites the account has (the count beside the search).
    pub fn trusted_link_domain_count(&self) -> u32 { self.engine.trusted_link_domains().len() as u32 }
    /// "Always trust links to …" (the dialog's `trust_domain`). User action only. False = not stored.
    pub fn trust_link_domain(&self, domain: String) -> bool { self.engine.trust_link_domain(&domain).unwrap_or(false) }
    pub fn untrust_link_domain(&self, domain: String) -> bool { self.engine.untrust_link_domain(&domain).unwrap_or(false) }
    pub fn untrust_all_link_domains(&self) -> bool { self.engine.untrust_all_link_domains().unwrap_or(false) }
    /// [warn before opening links, still warn about suspicious links] (both default on).
    pub fn link_warning_prefs(&self) -> Vec<bool> { let p = self.engine.link_warning_prefs(); vec![p.warn, p.warn_suspicious] }
    pub fn set_link_warning_prefs(&self, warn: bool, warn_suspicious: bool) {
        let _ = self.engine.set_link_warning_prefs(cl_sync::leave_link::LinkWarningPrefs { warn, warn_suspicious });
    }

    /// A sender's preview picture (`EmbedImageFfi.json`): inline bytes, or the encrypted attachment from Cipherline's own
    /// storage (never the linked site), decrypted and checked to be the declared image type. Error = draw no picture.
    pub async fn embed_image(&self, image_json: String) -> Result<Vec<u8>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move {
            let v: serde_json::Value = serde_json::from_str(&image_json).map_err(|_| cl_sync::SyncError::State("No picture".into()))?;
            e.embed_image(&v).await
        }).await.map_err(join)??)
    }

    /// The sender's COPY of an embed's media (`LinkEmbedFfi.media_file` + `media_mime`), decrypted from Cipherline's own storage and checked
    /// to be that type: a picture / GIF to show. No request goes to the linked host. Error = draw the sender's picture / the link card.
    pub async fn embed_media_copy(&self, file_json: String, mime: String) -> Result<Vec<u8>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move {
            let v: serde_json::Value = serde_json::from_str(&file_json).map_err(|_| cl_sync::SyncError::State("No copy".into()))?;
            e.embed_media_copy(&v, &mime).await
        }).await.map_err(join)??)
    }

    /// PLAY the sender's video COPY (only on the user's press): a `clmedia://` handle served from memory through the same
    /// `embed_media_open` / `embed_media_read` data source as a linked video. No request goes to the linked host.
    pub async fn play_embed_copy(&self, file_json: String, mime: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move {
            let v: serde_json::Value = serde_json::from_str(&file_json).map_err(|_| cl_sync::SyncError::State("No copy".into()))?;
            e.play_embed_copy(&v, &mime).await
        }).await.map_err(join)??)
    }

    /// "Remove embed" on your own sent message: an edit with the same text / font / size / links, minus that preview.
    pub fn remove_embed(&self, message_id: String, url: String) -> Result<(), ClError> {
        Ok(self.engine.remove_embed(&message_id, &url)?)
    }

    /// A local YouTube card's title + channel (YouTube's public oEmbed; call only when Load images from links ≠ Never).
    pub async fn youtube_meta(&self, id: String) -> Result<Vec<String>, ClError> {
        let e = self.engine.clone();
        let (t, a) = self.rt.spawn(async move { e.youtube_meta(&id).await }).await.map_err(join)??;
        Ok(vec![t, a])
    }

    /// PLAY (only on the user's press): a loopback URL the platform player streams the video of `link` from
    /// (`sender_media` = the sender's validated `media.url`, if any; `fresh` = it failed, read the clip page now).
    pub async fn play_embed_media(&self, link: String, sender_media: Option<String>, fresh: bool) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.play_embed_media(&link, sender_media.as_deref(), fresh).await }).await.map_err(join)??)
    }

    /// The platform player's data source for a `clmedia://` handle: ONE ranged read through the guarded client.
    pub async fn embed_media_open(&self, handle_url: String, offset: u64, length: Option<u64>) -> Result<EmbedMediaOpenFfi, ClError> {
        let o = self.rt.spawn(async move { cl_sync::embed_media_proxy::open(&handle_url, offset, length).await }).await.map_err(join)?
            .map_err(|_| cl_sync::SyncError::State("This video can't be played here.".into()))?;
        Ok(EmbedMediaOpenFfi { handle: o.handle, mime: o.mime, length: o.length, total: o.total })
    }

    /// The next bytes of an open media read (at most `max`); empty = the end.
    pub async fn embed_media_read(&self, handle: u64, max: u32) -> Result<Vec<u8>, ClError> {
        Ok(self.rt.spawn(async move { cl_sync::embed_media_proxy::read(handle, max as usize).await }).await.map_err(join)?
            .map_err(|_| cl_sync::SyncError::State("stream ended".into()))?)
    }

    pub fn embed_media_close(&self, handle: u64) { cl_sync::embed_media_proxy::close(handle) }

    /// The player page URL for a YouTube / Twitch / TikTok embed, built HERE from the validated id (never from the message);
    /// None when the id is not well formed. `parent_host` = the host the player page is served from (Twitch `parent`).
    pub fn embed_player_url(&self, provider: String, id: String, start_s: u32, parent_host: String) -> Option<String> {
        match provider.as_str() {
            "youtube" => cl_sync::link_embeds::is_player_id("youtube", &id).then(|| cl_sync::link_providers::youtube_player_url(&cl_sync::link_providers::YouTubeLink { id, start: start_s, short: false }, "https://cipherline.chat")),
            _ => cl_sync::link_providers::player_frame_src(&provider, &id, &parent_host),
        }
    }

    // ── Own-device sync (cl_sync::own_sync): data that follows the account between its devices ──

    /// Sync My Emojis, saved GIFs, notes and saves with the other devices now, and wait for it.
    /// Also runs by itself on connect, on return to the foreground, and shortly after any change.
    pub async fn sync_own_data_now(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sync_own_now().await }).await.map_err(join)??)
    }

    /// A screen that shows own-device data opened: `"saves"` (a channel opened / the Pinned panel expanded; at most every 30 s)
    /// or `"gifs"` (the GIF picker opened). Pulls that slot only; desktop's surface triggers, nothing else.
    pub fn own_sync_surface(&self, surface: String) {
        let _g = self.rt.enter();
        self.engine.own_sync_surface(&surface);
    }

    /// My Emojis in display order.
    pub fn my_emojis(&self) -> Vec<MyEmojiFfi> {
        self.engine.my_emojis().into_iter().map(|m| MyEmojiFfi { id: m.id, name: m.name, mime: m.mime, animated: m.animated, size: m.size }).collect()
    }

    /// Add an emoji from finished image bytes (PNG/JPEG/WebP/GIF, at most 256 KB, resized by the UI).
    pub fn add_my_emoji(&self, name: String, bytes: Vec<u8>) -> Result<MyEmojiFfi, ClError> {
        let _g = self.rt.enter();
        let m = self.engine.add_my_emoji(&name, &bytes)?;
        Ok(MyEmojiFfi { id: m.id, name: m.name, mime: m.mime, animated: m.animated, size: m.size })
    }

    pub fn rename_my_emoji(&self, id: String, name: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.rename_my_emoji(&id, &name)?)
    }

    pub fn move_my_emoji(&self, id: String, to_index: u32) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.move_my_emoji(&id, to_index)?)
    }

    pub fn remove_my_emoji(&self, id: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.remove_my_emoji(&id)?)
    }

    /// The decrypted image of a My Emoji.
    pub fn my_emoji_bytes(&self, id: String) -> Result<ImageBytesFfi, ClError> {
        let (bytes, mime) = self.engine.my_emoji_bytes(&id)?;
        Ok(ImageBytesFfi { bytes, mime })
    }

    /// Saved GIF files (not KLIPY references), newest first.
    pub fn saved_gif_files(&self) -> Vec<SavedGifFileFfi> {
        self.engine.saved_gif_files().into_iter().map(|g| SavedGifFileFfi { id: g.id, mime: g.mime, label: g.label, added_at: g.added_at }).collect()
    }

    /// Save an image/GIF file to the library (sealed on this device; same bytes twice = same entry).
    pub fn add_saved_gif_file(&self, bytes: Vec<u8>, label: Option<String>) -> Result<SavedGifFileFfi, ClError> {
        let _g = self.rt.enter();
        let g = self.engine.add_saved_gif_file(&bytes, label.as_deref())?;
        Ok(SavedGifFileFfi { id: g.id, mime: g.mime, label: g.label, added_at: g.added_at })
    }

    pub fn saved_gif_bytes(&self, id: String) -> Result<ImageBytesFfi, ClError> {
        let (bytes, mime) = self.engine.saved_gif_bytes(&id)?;
        Ok(ImageBytesFfi { bytes, mime })
    }

    /// Remove a saved GIF file (or a KLIPY reference by its entry id).
    pub fn remove_saved_gif(&self, id: String) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.remove_saved_gif(&id)?)
    }

    /// Your private note on someone ("" when none).
    pub fn note(&self, user_id: String) -> String { self.engine.note(&user_id) }

    /// Save (or, with empty text, delete) your private note. `false`: invalid (over 256 characters, or a control character).
    pub fn set_note(&self, user_id: String, text: String) -> Result<bool, ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.set_note(&user_id, &text)?)
    }

    /// Channel "Save for me": a private bookmark that syncs to your other devices.
    pub fn set_channel_saved(&self, channel_id: String, message_id: String, saved: bool) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.set_channel_saved(&channel_id, &message_id, saved)?)
    }

    /// Message ids you saved with "Save for me" in this channel, newest first.
    pub fn channel_saved_ids(&self, channel_id: String) -> Vec<String> { self.engine.channel_saved_ids(&channel_id) }

    // ── KLIPY GIFs (cl_sync::klipy; the desktop ⇄ mobile contract) ──

    /// The build has a valid key (else the KLIPY tab says it isn't available, and nothing is requested).
    pub fn klipy_available(&self) -> bool { self.engine.klipy_available() }
    /// The user opted in (off by default): one flag for search AND loading GIFs in chat.
    pub fn klipy_enabled(&self) -> bool { self.engine.klipy_enabled() }
    pub fn set_klipy_enabled(&self, on: bool) { self.engine.set_klipy_enabled(on) }
    pub fn klipy_notice_dismissed(&self) -> bool { self.engine.klipy_notice_dismissed() }
    pub fn dismiss_klipy_notice(&self) { self.engine.dismiss_klipy_notice() }

    /// Trending (empty query) or search, 24 per page.
    pub async fn klipy_search(&self, query: String, page: u32) -> Result<KlipyPageFfi, ClError> {
        let e = self.engine.clone();
        let (items, has_next) = self.rt.spawn(async move { e.klipy_search(&query, page).await }).await.map_err(join)??;
        Ok(KlipyPageFfi {
            items: items.into_iter().map(|i| KlipyItemFfi { saved: self.engine.is_gif_saved(&i.gif.slug), preview: media_ffi(i.preview), gif: gif_ffi(i.gif) }).collect(),
            has_next,
        })
    }

    /// The cached page for an instant first paint (no request is made): None when GIF search is off or nothing is cached.
    /// `fresh` false = older than its TTL; show it, then refresh with `klipy_search`.
    pub fn klipy_peek(&self, query: String, page: u32) -> Option<KlipyPeekFfi> {
        let (items, has_next, fresh) = self.engine.klipy_peek(&query, page)?;
        Some(KlipyPeekFfi {
            items: items.into_iter().map(|i| KlipyItemFfi { saved: self.engine.is_gif_saved(&i.gif.slug), preview: media_ffi(i.preview), gif: gif_ffi(i.gif) }).collect(),
            has_next, fresh,
        })
    }

    /// Pre-warm trending page 1 and its first previews. A no-op, with no network request, unless GIF search is on.
    pub async fn klipy_prefetch(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.klipy_prefetch().await }).await.map_err(join)??;
        Ok(())
    }

    /// How many requests this process has made to KLIPY (a bare counter: no URLs, no queries). Used by the picker trace.
    pub fn klipy_requests_made(&self) -> u64 { cl_sync::klipy::requests_made() }

    /// GIF bytes for display (memory only). `force` = tap-to-load one GIF without opting in.
    pub async fn klipy_media(&self, url: String, force: bool) -> Result<Vec<u8>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.klipy_media(&url, force).await }).await.map_err(join)??)
    }

    /// A saved GIF whose URL failed: the fresh reference (use in memory only).
    pub async fn klipy_resolve(&self, slug: String) -> Result<Option<KlipyGifFfi>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.klipy_resolve(&slug).await }).await.map_err(join)??.map(gif_ffi))
    }

    pub fn send_klipy_gif(&self, conversation_id: String, gif: KlipyGifFfi) -> Result<String, ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.send_klipy_gif(&conversation_id, &gif_ref(gif))?)
    }

    /// Saved GIFs (references only), newest first.
    pub fn saved_gifs(&self) -> Vec<KlipyGifFfi> {
        self.engine.saved_gifs().into_iter().map(|(_, g, _)| gif_ffi(g)).collect()
    }

    pub fn set_gif_saved(&self, gif: KlipyGifFfi, saved: bool) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.set_gif_saved(&gif_ref(gif), saved)?)
    }

    pub fn is_gif_saved(&self, slug: String) -> bool { self.engine.is_gif_saved(&slug) }

    // ── emoji (cl_sync::emoji; desktop's emoji-mart picker and composer shortcodes) ──

    /// The picker: Frequently Used (when any) then the eight standard categories.
    pub fn emoji_categories(&self) -> Vec<EmojiCategoryFfi> {
        let skin = self.engine.emoji_skin();
        let mut out = Vec::new();
        let recent: Vec<EmojiFfi> = self.engine.recent_emojis().iter()
            .filter_map(|id| cl_sync::emoji::by_id(id, skin).map(|g| EmojiFfi { id: id.clone(), native: g, name: cl_sync::emoji::name_of(id).unwrap_or_default() })).collect();
        if !recent.is_empty() {
            out.push(EmojiCategoryFfi { id: "frequent".into(), label: cl_sync::emoji::category_label("frequent").into(), emojis: recent });
        }
        // My Emojis (desktop emojiPickerTabs): always present, so an empty one can say how to add.
        // Its entries have no glyph: `native` is empty and `id` is the `p_…` id (image via
        // `personal_emoji_image`); picking one inserts `:name:`, which goes out as its token.
        out.push(EmojiCategoryFfi {
            id: "mine".into(), label: "My Emojis".into(),
            emojis: self.engine.my_emojis().into_iter().map(|m| EmojiFfi { id: m.id, native: String::new(), name: m.name }).collect(),
        });
        for (id, list) in cl_sync::emoji::categories(skin) {
            out.push(EmojiCategoryFfi {
                label: cl_sync::emoji::category_label(&id).into(), id,
                emojis: list.into_iter().map(|(id, native, name)| EmojiFfi { id, native, name }).collect(),
            });
        }
        out
    }

    /// Desktop's emoji search (picker search box and the `:` autocomplete).
    /// My Emojis come first (desktop's autocomplete lists them first); they have an empty
    /// `native` and a `p_…` id — insert `:shortcode:` for them.
    pub fn emoji_search(&self, query: String, limit: u32) -> Vec<EmojiSuggestionFfi> {
        let q = query.trim().to_lowercase().replace([' ', '-'], "_");
        let mut out: Vec<EmojiSuggestionFfi> = Vec::new();
        if q.chars().count() >= 2 {
            let mine = self.engine.my_emojis();
            let starts = mine.iter().filter(|m| m.name.starts_with(&q));
            let contains = mine.iter().filter(|m| !m.name.starts_with(&q) && m.name.contains(&q));
            for m in starts.chain(contains).take(limit as usize) {
                out.push(EmojiSuggestionFfi { id: m.id.clone(), native: String::new(), name: m.name.clone(), shortcode: m.name.clone() });
            }
        }
        let rest = (limit as usize).saturating_sub(out.len());
        out.extend(cl_sync::emoji::search(&query, rest, self.engine.emoji_skin()).into_iter()
            .map(|s| EmojiSuggestionFfi { id: s.id, native: s.native, name: s.name, shortcode: s.shortcode }));
        out
    }

    /// The image of a personal emoji on this device (My Emojis or one received in a message),
    /// for `<:name:p_…>` tokens and the My Emojis picker; None = never received here.
    pub fn personal_emoji_image(&self, id: String) -> Option<ImageBytesFfi> {
        self.engine.personal_emoji_image(&id).map(|(bytes, mime)| ImageBytesFfi { bytes, mime })
    }

    /// When the draft now ends with a complete `:name:` naming a standard emoji, the draft with it
    /// replaced by the glyph (desktop converts as the closing colon is typed).
    pub fn emoji_convert_typed(&self, draft: String) -> Option<String> {
        // A My Emoji of that name wins: the `:name:` stays and goes out as its token.
        if let Some(body) = draft.strip_suffix(':') {
            if let Some(open) = body.rfind(':') {
                let name = body[open + 1..].to_lowercase();
                if self.engine.my_emojis().iter().any(|m| m.name == name) { return None; }
            }
        }
        cl_sync::emoji::convert_typed(&draft, self.engine.emoji_skin())
    }

    /// The open `:query` at the end of the draft: its start (UTF-16) and text, or None.
    pub fn emoji_open_query(&self, draft: String) -> Option<EmojiQueryFfi> {
        cl_sync::emoji::open_query(&draft).map(|(b, q)| EmojiQueryFfi { start: draft[..b].encode_utf16().count() as u32, query: q })
    }

    /// A picked emoji moves to the front of Frequently Used.
    pub fn record_emoji_use(&self, id: String) {
        self.engine.record_emoji_use(&id);
    }

    /// 0 = default, 1–5 = light → dark.
    pub fn emoji_skin(&self) -> u32 { self.engine.emoji_skin() as u32 }
    pub fn set_emoji_skin(&self, skin: u32) { self.engine.set_emoji_skin(skin as usize) }

    /// The composer's text changed (`active`), or it went idle (3 s), sent, or closed.
    pub fn set_typing(&self, conversation_id: String, active: bool) {
        self.engine.set_typing(&conversation_id, active);
    }

    /// "Ada is typing…" (desktop wording), or None.
    pub fn typing_label(&self, conversation_id: String) -> Option<String> {
        self.engine.typing_label(&conversation_id)
    }

    /// The user's current avatar attachment id (cheap: lets the UI keep a decoded picture until
    /// it actually changes).
    pub fn avatar_id(&self, user_id: String) -> Option<String> {
        self.engine.avatar_id(&user_id)
    }

    /// Friend or the signed-in user (desktop's gate for showing a picture in a notification).
    pub fn is_friend_or_self(&self, user_id: String) -> bool {
        self.engine.is_friend_or_self(&user_id)
    }

    /// Local settings (Settings panes). `None` = unset: the app applies desktop's default.
    pub fn setting(&self, key: String) -> Option<String> {
        self.engine.setting(&key)
    }

    /// [`Self::setting`], but an unreadable store throws instead of reading as "unset" (the screen lock fails closed on it).
    pub fn setting_checked(&self, key: String) -> Result<Option<String>, ClError> {
        Ok(self.engine.setting_checked(&key)?)
    }

    /// Write (or, with `None`, clear) a local setting. The write error is RETURNED (A14): a lock that did not save must not read "on", a failure counter
    /// that did not save must not reset, a biometric mark that did not save must not be trusted. Cosmetic callers may ignore it (`try?` / `runCatching`).
    pub fn set_setting(&self, key: String, value: Option<String>) -> Result<(), ClError> {
        Ok(self.engine.set_setting(&key, value.as_deref())?)
    }

    /// Remove the Share Extension's plaintext copies nothing points at any more (A13); the core also does this on every `start`. Returns how many went.
    pub fn sweep_share_outbox(&self) -> u32 {
        self.engine.sweep_share_outbox() as u32
    }

    /// Authenticated JSON call to this account's API (settings flows: 2FA, password, profile…).
    /// `method`: GET / POST / PATCH / PUT / DELETE; `path` like "/auth/2fa/totp/status".
    /// Errors carry the server's message (desktop shows `err.response.data.message`).
    pub async fn api_json(&self, method: String, path: String, body_json: Option<String>) -> Result<String, ClError> {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move {
            let m = match method.to_ascii_uppercase().as_str() {
                "POST" => cl_net::reqwest::Method::POST,
                "PATCH" => cl_net::reqwest::Method::PATCH,
                "PUT" => cl_net::reqwest::Method::PUT,
                "DELETE" => cl_net::reqwest::Method::DELETE,
                _ => cl_net::reqwest::Method::GET,
            };
            let body: Option<serde_json::Value> = match body_json { Some(b) => Some(serde_json::from_str(&b).map_err(|e| cl_sync::SyncError::State(e.to_string()))?), None => None };
            let v: serde_json::Value = e.api_raw(m, &path, body.as_ref()).await?;
            Ok::<_, cl_sync::SyncError>(v.to_string())
        }).await.map_err(join)??;
        Ok(r)
    }

    pub async fn change_password(&self, change_token: String, current: String, new_password: String, logout_others: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.change_password(&change_token, &current, &new_password, logout_others).await }).await.map_err(join)??;
        Ok(())
    }

    pub fn my_tag(&self) -> Option<String> {
        self.engine.my_tag()
    }

    pub fn auto_decrypt_limit(&self) -> i64 {
        cl_sync::media::AUTO_DECRYPT_LIMIT
    }

    // ── calls (DM / group) ───────────────────────────────────────────────────────
    //
    // UI flow, outgoing:  call_start(conv) → build the room with `session.livekit_*` →
    //   `call_key_gate(...)` (or use `session.key`); connect ONLY when `connect` → set the key on the
    //   LiveKit key provider → after connecting `call_room_state(call_id, true, ids)` (and again whenever
    //   the roster changes) → on `CallKeyChanged` re-read `call_key` and install it → hang up with
    //   `call_hang_up(call_id, participant_count)`.
    // Incoming: `IncomingCall` event (or `handle_call_push`) → ring → `call_accept(call_id)` (same flow as
    //   above from the gate on) or `call_dismiss(call_id)`.

    /// Start a call in a DM / group. `session.joined` = the server merged you into a live call.
    pub async fn call_start(&self, conversation_id: String) -> Result<CallSessionFfi, ClError> {
        let e = self.engine.clone();
        Ok(session_ffi(self.rt.spawn(async move { e.start_call(&conversation_id).await }).await.map_err(join)??))
    }

    /// Answer a call that is ringing here. Errors: 409 → "This call was already answered on your
    /// other device." (show it as an info toast, not an error), 426 → the upgrade message.
    pub async fn call_accept(&self, call_id: String) -> Result<CallSessionFfi, ClError> {
        let e = self.engine.clone();
        Ok(session_ffi(self.rt.spawn(async move { e.accept_call(&call_id).await }).await.map_err(join)??))
    }

    /// Join a live call of a conversation you belong to (the "Join" button on an active call bar).
    pub async fn call_join(&self, conversation_id: String, call_id: String) -> Result<CallSessionFfi, ClError> {
        let e = self.engine.clone();
        Ok(session_ffi(self.rt.spawn(async move { e.join_call(&conversation_id, &call_id).await }).await.map_err(join)??))
    }

    /// Decline / dismiss a ring locally (desktop sends nothing to the server).
    pub fn call_dismiss(&self, call_id: String) {
        self.engine.dismiss_incoming(&call_id);
    }

    /// Decline on THIS device (`POST /calls/:id/decline`) and dismiss the ring. Never fails the caller's flow:
    /// the ring is dismissed even when the request does not go through; the error only says it did not.
    pub async fn call_decline(&self, call_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.decline_call(&call_id).await }).await.map_err(join)??)
    }

    /// iOS PushKit token (`POST /devices/voip-token`). `environment`: "production" | "sandbox".
    pub async fn register_voip_token(&self, token: String, environment: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.register_voip_token(&token, &environment).await }).await.map_err(join)??)
    }

    /// `DELETE /devices/voip-token`.
    pub async fn clear_voip_token(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.clear_voip_token().await }).await.map_err(join)??)
    }

    /// Hang up `call_id`. `participant_count` = people in the room including you. Like desktop, the server
    /// is told to END the call only when this device started it and nobody else is in it. A call this device
    /// is not in (stale UI, already torn down, taken over) does nothing and sends nothing.
    pub async fn call_hang_up(&self, call_id: String, participant_count: u32) {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.hang_up(&call_id, participant_count).await }).await;
    }

    /// End the call for everyone.
    pub async fn call_end(&self, call_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.end_call(&call_id).await }).await.map_err(join)??)
    }

    /// The calls ringing right now (on launch from a call push, before any event is delivered).
    pub fn incoming_calls(&self) -> Vec<IncomingCallFfi> {
        self.engine.incoming_calls().into_iter().map(incoming_ffi).collect()
    }

    /// `(conversation_id, call_id)` of the call this device is in, if any.
    pub fn active_call(&self) -> Option<Vec<String>> {
        self.engine.active_call().map(|(c, id, _)| vec![c, id])
    }

    pub async fn call_status(&self, call_id: String) -> Result<CallStatusFfi, ClError> {
        let e = self.engine.clone();
        Ok(status_ffi(self.rt.spawn(async move { e.call_status(&call_id).await }).await.map_err(join)??))
    }

    /// The live call of a conversation, if any (the "join" affordance in the thread header).
    pub async fn conversation_active_call(&self, conversation_id: String) -> Result<Option<CallStatusFfi>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.active_call_status(&conversation_id).await }).await.map_err(join)??.map(status_ffi))
    }

    /// The key this device holds for a call right now (None = none yet).
    pub fn call_key(&self, conversation_id: String, call_id: String) -> Option<CallKeyFfi> {
        // ios-nse: a key the Notification Service Extension pulled first is replayed into this process's key store here.
        { let _g = self.rt.enter(); self.engine.import_handoff_calls(); }
        self.engine.call_key(&conversation_id, &call_id).map(key_ffi)
    }

    /// The fail-closed gate (see `CallKeyGateFfi`). Poll it (e.g. on `CallKeyChanged`, or every
    /// second) while waiting. `waiting_since_ms` = when the UI started waiting, epoch ms.
    pub fn call_key_gate(&self, conversation_id: String, call_id: String, waiting_since_ms: Option<i64>) -> CallKeyGateFfi {
        { let _g = self.rt.enter(); self.engine.import_handoff_calls(); }
        gate_ffi(self.engine.call_key_gate(&conversation_id, &call_id, waiting_since_ms))
    }

    /// Suspend until a key for the call is held, up to `timeout_ms`. None = timed out: do NOT connect.
    pub async fn call_wait_for_key(&self, conversation_id: String, call_id: String, timeout_ms: u64) -> Option<CallKeyFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.wait_for_call_key(&conversation_id, &call_id, timeout_ms).await }).await.ok().flatten().map(key_ffi)
    }

    /// Tell the core about the room: `connected` once LiveKit is connected, and the user ids of the
    /// people in it (LiveKit identities ARE user ids). The core answers other devices' key
    /// requests only while connected, and rotates the key (every 10 min) from this call.
    pub fn call_room_state(&self, call_id: String, connected: bool, participant_user_ids: Vec<String>) {
        self.engine.call_room_state(&call_id, connected, participant_user_ids);
    }

    /// The room cannot decrypt someone's media: ask the key holders again (at most every 10 s).
    pub fn call_decrypt_failed(&self, call_id: String) {
        let _g = self.rt.enter();
        self.engine.call_decrypt_failed(&call_id);
    }

    /// Refresh the call bars in a thread (state + duration). Call when a thread opens and about every
    /// 30 s while an `active` call bar is visible; a `MessagesChanged` follows when something changed.
    pub async fn call_rows_refresh(&self, conversation_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.refresh_call_rows(&conversation_id).await }).await.map_err(join)??)
    }

    /// A `{t: call, call_id}` data push arrived (app asleep): pull + ring. Returns the ring if it is
    /// live (None = stale / answered elsewhere / not delivered yet: `IncomingCall` still fires if it lands).
    pub async fn handle_call_push(&self, call_id: String) -> Option<IncomingCallFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.on_push_call(&call_id).await }).await.ok().flatten().map(incoming_ffi)
    }

    /// A `{t: call_end, call_id}` data push arrived: stop ringing for it.
    pub fn handle_call_end_push(&self, call_id: String) {
        let _g = self.rt.enter();
        self.engine.on_push_call_end(&call_id);
    }

    // ── server voice channels ─────────────────────────────────────────────────────

    /// Join a voice channel. Build the room from `livekit_*`; connect only when `voice_key_gate(...)`
    /// says so (the channel key may still be on its way: re-check on `ChannelKeysChanged`).
    pub async fn voice_join(&self, channel_id: String) -> Result<VoiceSessionFfi, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.join_voice(&channel_id).await }).await.map_err(join)??;
        Ok(VoiceSessionFfi { channel_id: v.channel_id, session_id: v.session_id, livekit_url: v.livekit_url, livekit_token: v.livekit_token, key: v.key.map(key_ffi) })
    }

    pub async fn voice_leave(&self, channel_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.leave_voice(&channel_id).await }).await.map_err(join)??)
    }

    pub fn voice_joined_channel(&self) -> Option<String> {
        self.engine.joined_voice_channel()
    }

    /// The fail-closed gate for a voice channel room.
    pub fn voice_key_gate(&self, channel_id: String, waiting_since_ms: Option<i64>) -> CallKeyGateFfi {
        gate_ffi(self.engine.voice_key_gate(&channel_id, waiting_since_ms))
    }

    /// Report your own camera / screen-share / mute / deafen state (voice channel: pass `channel_id`)
    /// so everyone's roster shows it.
    pub fn call_report_media(&self, channel_id: Option<String>, call_id: Option<String>, camera: bool, screen_share: bool, muted: bool, deafened: bool) {
        self.engine.report_call_media(channel_id.as_deref(), call_id.as_deref(), camera, screen_share, muted, deafened);
    }

    /// Who is in each voice channel (all servers): seeded at connect, live afterwards.
    pub fn voice_presence(&self) -> Vec<VoiceChannelPresenceFfi> {
        self.engine.voice_presence().into_iter()
            .map(|p| VoiceChannelPresenceFfi { server_id: p.server_id, channel_id: p.channel_id, members: p.members.into_iter().map(voice_member_ffi).collect() })
            .collect()
    }

    pub fn voice_members(&self, channel_id: String) -> Vec<VoiceMemberFfi> {
        self.engine.voice_members(&channel_id).into_iter().map(voice_member_ffi).collect()
    }

    /// Re-seed the voice rosters (`GET /voice-participants`). The core already does this on every
    /// (re)connect; call it only to force a refresh.
    pub async fn voice_refresh(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.refresh_voice_participants().await }).await.map_err(join)??)
    }

    pub async fn voice_refresh_server(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.refresh_server_voice(&server_id).await }).await.map_err(join)??)
    }

    /// Why a failed send was refused, in plain words (None when not failed / no reason recorded).
    pub fn send_failure_reason(&self, id: String) -> Option<String> {
        self.engine.send_failure_reason(&id)
    }

    pub fn discard_message(&self, id: String) -> Result<(), ClError> {
        Ok(self.engine.discard_message(&id)?)
    }
}

#[path = "servers_ext.rs"]
mod servers_ext;

#[path = "srv_lifecycle.rs"]
mod srv_lifecycle;
pub use servers_ext::*;
#[path = "srv_members.rs"]
mod srv_members;
pub use srv_members::*;
#[path = "emoji_bulk_ffi.rs"]
mod emoji_bulk_ffi;
pub use emoji_bulk_ffi::*;
#[path = "chat_rows.rs"]
mod chat_rows;
pub use chat_rows::*;
#[path = "notif_ffi.rs"]
mod notif_ffi;
#[path = "mute_ffi.rs"]
mod mute_ffi;
pub use notif_ffi::*;
pub use mute_ffi::*;
#[path = "thumb_ffi.rs"]
mod thumb_ffi;
pub use thumb_ffi::*;
#[path = "chat_perms.rs"]
mod chat_perms_ffi;
pub use chat_perms_ffi::*;
#[path = "srv_admin.rs"]
mod srv_admin;
pub use srv_admin::*;
#[path = "chat_emoji_refs.rs"]
mod chat_emoji_refs;
pub use chat_emoji_refs::*;
#[path = "chat_leftovers.rs"]
mod chat_leftovers_ffi;
pub use chat_leftovers_ffi::*;
#[path = "backup_ffi.rs"]
mod backup_ffi;
pub use backup_ffi::*;
#[path = "srv_calls.rs"]
mod srv_calls;
#[path = "call_end_ffi.rs"]
mod call_end_ffi;
pub use call_end_ffi::*;
#[path = "call_os.rs"]
mod call_os;
pub use call_os::*;
#[path = "entrance_ffi.rs"]
mod entrance_ffi;
pub use entrance_ffi::*;
pub use srv_calls::*;
#[path = "srv_verify.rs"]
mod srv_verify;
pub use srv_verify::*;
#[path = "channel_create_ffi.rs"]
mod channel_create_ffi;
pub use channel_create_ffi::*;
#[path = "trust_safety.rs"]
mod trust_safety;
pub use trust_safety::*;
#[path = "device_trust.rs"]
mod device_trust;
pub use device_trust::*;
#[path = "srv_extras.rs"]
mod srv_extras;
pub use srv_extras::*;
#[path = "profile_tabs_ffi.rs"]
mod profile_tabs_ffi;
pub use profile_tabs_ffi::*;
#[path = "keys_chatinfo.rs"]
mod keys_chatinfo;
pub use keys_chatinfo::*;
#[path = "channel_layout_ffi.rs"]
mod channel_layout_ffi;
pub use channel_layout_ffi::*;
#[path = "friend_activity_ffi.rs"]
mod friend_activity_ffi;
pub use friend_activity_ffi::*;
#[path = "discord_ffi.rs"]
mod discord_ffi;
pub use discord_ffi::*;
#[path = "channel_flows_ffi.rs"]
mod channel_flows_ffi;
pub use channel_flows_ffi::*;
fn key_ffi(k: cl_sync::calls::CallKeyInfo) -> CallKeyFfi {
    CallKeyFfi { key_b64: k.key_b64, epoch: k.epoch, ring_index: k.ring_index, rotates_at_ms: k.rotates_at_ms }
}

fn incoming_ffi(i: cl_sync::calls::IncomingCall) -> IncomingCallFfi {
    IncomingCallFfi { conversation_id: i.conversation_id, call_id: i.call_id, caller_user_id: i.caller_user_id, caller_name: i.caller_name, is_group: i.is_group }
}

fn session_ffi(s: cl_sync::calls::CallSession) -> CallSessionFfi {
    CallSessionFfi { call_id: s.call_id, conversation_id: s.conversation_id, livekit_url: s.livekit_url, livekit_token: s.livekit_token, joined: s.joined, is_initiator: s.is_initiator, key: s.key.map(key_ffi) }
}

fn status_ffi(s: cl_sync::calls::CallStatus) -> CallStatusFfi {
    CallStatusFfi { call_id: s.call_id, active: s.active, created_at_ms: s.created_at_ms, ended_at_ms: s.ended_at_ms, participants: s.participants, participant_ids: s.participant_ids, conversation_id: s.conversation_id, error: s.error }
}

fn call_row_ffi(r: cl_sync::calls::CallRow) -> CallRowFfi {
    CallRowFfi { call_id: r.call_id, state: r.state.into(), started_at_ms: r.started_at_ms, duration_secs: r.duration_secs, duration_label: r.duration_secs.map(cl_sync::calls::format_call_duration) }
}

fn gate_ffi(g: cl_sync::calls::CallKeyGate) -> CallKeyGateFfi {
    match g {
        cl_sync::calls::CallKeyGate::Connect { key_b64, epoch, degraded } => CallKeyGateFfi {
            connect: true, stalled: false, degraded,
            key: Some(CallKeyFfi { ring_index: cl_sync::calls::gate::ring_index_for_epoch(epoch), key_b64, epoch, rotates_at_ms: None }),
        },
        cl_sync::calls::CallKeyGate::Blocked { stalled } => CallKeyGateFfi { connect: false, key: None, stalled, degraded: false },
    }
}

fn voice_member_ffi(m: cl_sync::calls::VoiceMember) -> VoiceMemberFfi {
    VoiceMemberFfi { user_id: m.user_id, name: m.name, avatar_id: m.avatar_id, camera: m.camera, screen_share: m.screen_share, muted: m.muted, deafened: m.deafened, server_muted: m.server_muted, server_deafened: m.server_deafened }
}

fn join(e: tokio::task::JoinError) -> ClError {
    ClError::Failed { message: e.to_string() }
}

/// Where `shape_row` gets the per-chat inputs that are not on the conversation row itself.
struct RowSrc<'a> {
    unread: &'a dyn Fn(&str) -> u32,
    mention: &'a dyn Fn(&str) -> u32,
    notif: &'a dyn Fn(&str) -> String,
    key_warn: &'a dyn Fn(&str) -> bool,
    name: &'a dyn Fn(&str) -> Option<String>,
}

trait TapSort { fn tap_sort(self) -> Self; }
impl TapSort for Vec<ConversationFfi> {
    /// Newest activity first (desktop pane 2 sorts by the last message, not by creation).
    fn tap_sort(mut self) -> Self { self.sort_by(|a, b| b.activity_at.cmp(&a.activity_at)); self }
}

impl ClEngine {
    /// One conversation's list row (shared by `conversations()` and `conversation()`); None when the chat is closed (hidden until a newer message).
    /// The pre-speed-lane list read, kept verbatim as the parity oracle: one `conversation_row` (per-chat statements) per chat.
    #[cfg(test)]
    pub(crate) fn conversations_reference(&self) -> Vec<ConversationFfi> {
        let me = self.engine.user_id().unwrap_or_default();
        let warned: std::collections::HashSet<String> = self.engine.identity_warning_users().into_iter().collect();
        let own_devs = self.engine.with_read(|s| cl_sync::own_author::own_devices(s.conn()));
        self.engine
            .with_read(|s| repo::conversations(s.conn()))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|c| self.conversation_row(c, &me, &warned, &own_devs))
            .collect::<Vec<_>>()
            .tap_sort()
    }

    fn conversation_row(&self, c: repo::Conversation, me: &str, warned: &std::collections::HashSet<String>, own_devs: &[String]) -> Option<ConversationFfi> {
        let last = self.engine.with_read(|s| repo::last_message(s.conn(), &c.id)).ok().flatten();
        let unread = |id: &str| self.engine.unread_count(id);
        let mention = |id: &str| self.engine.mention_count(id);
        let notif = |id: &str| self.engine.chat_notif_mode(id).as_str().to_owned();
        let key_warn = |u: &str| self.engine.key_warning(u);
        let name = |u: &str| self.engine.user_name(u);
        self.shape_row(c, last, me, warned, own_devs, &RowSrc { unread: &unread, mention: &mention, notif: &notif, key_warn: &key_warn, name: &name })
    }

    /// The row's shape, from its inputs. `conversation_row` reads the inputs one chat at a time, `conversations()` for all chats at once;
    /// this is the ONE place that turns them into a row, so the two cannot drift.
    fn shape_row(&self, c: repo::Conversation, last: Option<repo::Message>, me: &str, warned: &std::collections::HashSet<String>, own_devs: &[String], src: &RowSrc) -> Option<ConversationFfi> {
        let mine = last.as_ref().is_some_and(|m| cl_sync::own_author::is_mine(m.author_user_id.as_deref(), m.author_device_id.as_deref(), me, own_devs));
        let preview = last.as_ref().map(|m| match (m.kind == "text").then(|| cl_sync::stickers::preview_text(&m.content_json)).flatten() {
            // A sticker rides a text message: the list says what it is ("Sticker: wave"), like a reply quote, not its fallback text.
            Some(p) => format!("{}{p}", if mine { "You: " } else { "" }),
            None => cl_sync::text::conversation_preview(&m.kind, m.body_text.as_deref(), mine),
        });
        let last_status = last.as_ref().filter(|m| mine && matches!(m.status.as_str(), "pending" | "failed")).map(|m| m.status.clone());
        let raw = last.as_ref().map(|m| m.sent_at.clone()).unwrap_or_else(|| c.created_at.clone());
        // Clients format send times differently: normalise so the sort compares like with like.
        let activity_at = cl_crypto::time::parse_iso_ms(&raw).map(cl_crypto::time::to_iso).unwrap_or(raw);
        // Closed chats stay hidden until a newer message (desktop CloseChatDialog).
        let hidden = c.hidden_at.as_deref().is_some_and(|h| activity_at.as_str() <= h);
        let is_self = c.kind == "dm" && c.other_user_id.as_deref().is_some_and(|o| o == me);
        let title = if is_self {
            let base = c.title.clone().filter(|t| !t.trim().is_empty()).or_else(|| (src.name)(me)).unwrap_or_default();
            let base = base.trim_end_matches(" (You)").trim();
            Some(if base.is_empty() { "You".to_owned() } else { format!("{base} (You)") })
        } else { c.title };
        let unverified = c.kind == "dm" && !is_self && c.other_user_id.as_deref().is_some_and(|o| (src.key_warn)(o) || warned.contains(o));
        let display_name = if title.is_none() { c.other_user_id.as_deref().and_then(|o| (src.name)(o)).unwrap_or_default() } else { String::new() };
        (!hidden).then(|| ConversationFfi {
            display_name,
            unread: (src.unread)(&c.id), mention_count: (src.mention)(&c.id), is_self, unverified, preview, last_status,
            notif_mode: (src.notif)(&c.id),
            activity_at, id: c.id, kind: c.kind, title, other_user_id: c.other_user_id, last_order_at: c.last_order_at,
        })
    }

    fn friends_ffi(&self, f: cl_sync::friends::Friends) -> FriendsFfi {
        let map = |v: Vec<cl_sync::friends::Person>| -> Vec<PersonFfi> {
            v.into_iter()
                .map(|p| {
                    let pr = self.engine.presence(&p.user_id);
                    PersonFfi {
                        tag: match p.discriminator { Some(d) => format!("{}#{:04}", p.username, d), None => p.username.clone() },
                        user_id: p.user_id,
                        username: p.username,
                        friend_table_id: p.friend_table_id,
                        at: p.at,
                        status: pr.status,
                        custom_text: pr.custom_text,
                        custom_emoji: pr.custom_emoji,
                        game: pr.game,
                        on_mobile: pr.on_mobile,
                        badges: p.badges.into_iter().map(|b| FriendBadgeFfi { id: b.id, icon: b.icon, color: b.color, label: b.label }).collect(),
                    }
                })
                .collect()
        };
        FriendsFfi { accepted: map(f.accepted), incoming: map(f.incoming), outgoing: map(f.outgoing), blocked: map(f.blocked) }
    }
}

fn server_ffi(e: &Engine, s: cl_sync::servers::Server) -> ServerFfi {
    let (badge_count, badge_quiet) = e.server_badge(&s.server_id).unwrap_or((0, false));
    let notif_mode = e.server_notif_mode(&s.server_id).as_str().to_owned();
    ServerFfi { server_id: s.server_id, name: s.name, description: s.description, owner_user_id: s.owner_user_id, nickname: s.nickname, badge_count, badge_quiet, notif_mode, icon_attachment: s.icon_attachment, banner_attachment: s.banner_attachment }
}

fn channel_ffi(e: &Engine, c: cl_sync::servers::Channel) -> ChannelFfi {
    let (badge_count, badge_quiet) = cl_sync::server_ext::resolve_badge(c.unread, c.mentions, e.channel_notif_mode(&c.server_id, &c.channel_id)).unwrap_or((0, false));
    let age_gated = cl_sync::channel_moderation::is_age_gated(&c);
    let slowmode_seconds = if c.kind == "text" { c.slowmode_seconds } else { 0 };
    ChannelFfi {
        channel_id: c.channel_id, server_id: c.server_id, kind: c.kind, name: c.name, topic: c.topic, category_id: c.category_id,
        icon_emoji: c.icon_emoji, icon_name: c.icon_name, latest_epoch: c.latest_epoch, unread: c.unread, mentions: c.mentions,
        badge_count, badge_quiet, permissions: c.my_permissions.parse().unwrap_or(0),
        age_gated, slowmode_seconds, age_restricted: c.age_restricted,
    }
}

fn category_ffi(c: cl_sync::servers::Category) -> CategoryFfi {
    let look = cl_sync::channel_layout::category_divider_look(c.header_style.as_deref(), c.header_color.as_deref());
    CategoryFfi {
        category_id: c.category_id, name: c.name, icon_name: c.icon_name, kind: c.kind, parent_category_id: c.parent_category_id, icon_emoji: c.icon_emoji,
        header_color: look.as_ref().and(c.header_color.as_deref().and_then(cl_sync::channel_layout::normalize_divider_color)),
        header_draw_color: look.as_ref().map(|l| l.1.clone()).unwrap_or_else(|| cl_sync::channel_layout::DIVIDER_DEFAULT_COLOR.into()),
        header_style: look.map(|l| l.0),
    }
}

fn layout_ffi(e: &Engine, l: cl_sync::servers::ServerLayout) -> ServerLayoutFfi {
    ServerLayoutFfi {
        categories: l.categories.into_iter().map(category_ffi).collect(),
        channels: l.channels.into_iter().map(|c| channel_ffi(e, c)).collect(),
    }
}

/// `cl_sync::servers::channel_list_order` as records: text sections above, every call channel last.
fn channel_list_ffi(e: &Engine, l: &cl_sync::servers::ServerLayout) -> ChannelListFfi {
    let o = cl_sync::servers::channel_list_order(l);
    let pick = |v: &[usize]| v.iter().map(|&i| channel_ffi(e, l.channels[i].clone())).collect::<Vec<_>>();
    ChannelListFfi {
        loose: pick(&o.loose),
        categories: o.categories.iter().map(|(ci, v)| ChannelSectionFfi { category: category_ffi(l.categories[*ci].clone()), channels: pick(v) }).collect(),
        calls: pick(&o.calls),
    }
}

fn media_ffi(m: cl_sync::klipy::Media) -> KlipyMediaFfi {
    KlipyMediaFfi { url: m.url, width: m.width, height: m.height, mime: m.mime }
}

fn gif_ffi(g: cl_sync::klipy::GifRef) -> KlipyGifFfi {
    KlipyGifFfi { slug: g.slug, media: media_ffi(g.media), title: g.title }
}

fn gif_ref(g: KlipyGifFfi) -> cl_sync::klipy::GifRef {
    cl_sync::klipy::GifRef { slug: g.slug, title: g.title, media: cl_sync::klipy::Media { url: g.media.url, width: g.media.width, height: g.media.height, mime: g.media.mime } }
}

pub(crate) fn embed_ffi(e: cl_sync::embeds::Embed) -> EmbedFfi {
    use cl_sync::embeds::Embed as E;
    use cl_sync::link_providers as lp;
    match e {
        E::Invite { code } => EmbedFfi::Invite { code },
        E::YouTube { id, url } => {
            let l = lp::parse_youtube_link(&url);
            EmbedFfi::YouTube { start: l.as_ref().map(|l| l.start).unwrap_or(0), short: l.is_some_and(|l| l.short), id, url }
        }
        E::Klipy { url } => EmbedFfi::Klipy { url },
        E::Image { url, auto_load, gif } => EmbedFfi::Image { url, auto_load, gif },
        E::Link { url, domain, path } => EmbedFfi::Link { url, domain, path },
        E::Sender { embed, display, gif_auto } => EmbedFfi::Sender { embed: LinkEmbedFfi { gif_auto, ..link_embed_ffi(&embed, display) } },
        E::LocalCard { embed } => EmbedFfi::Sender { embed: LinkEmbedFfi { local: true, ..link_embed_ffi(&embed, "web") } },
        E::Video { url, gif_loop, auto_load } => {
            let site = lp::clip_link_of(&url).map(|c| lp::clip_provider_label(c.provider).to_owned()).unwrap_or_default();
            EmbedFfi::Video { site, host: host_of(&url), url, gif_loop, auto_load }
        }
        E::Frame { url, provider, id } => EmbedFfi::Frame { url, provider, id },
    }
}

fn host_of(u: &str) -> String { cl_sync::link_providers::host_of(u) }

fn embed_image_ffi(v: Option<&serde_json::Value>) -> Option<EmbedImageFfi> {
    let v = v?;
    let key = match v.get("attachment_id").and_then(|a| a.as_str()) {
        Some(a) => a.to_owned(),
        None => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            v.get("inline_b64").and_then(|b| b.as_str()).unwrap_or_default().hash(&mut h);
            format!("inline:{:x}", h.finish())
        }
    };
    Some(EmbedImageFfi { mime: v.get("mime")?.as_str()?.to_owned(), width: v.get("width")?.as_u64()? as u32, height: v.get("height")?.as_u64()? as u32, json: v.to_string(), key, designed: v.get("designed") == Some(&serde_json::Value::Bool(true)) })
}

pub(crate) fn link_embed_ffi(e: &serde_json::Value, display: &str) -> LinkEmbedFfi {
    use cl_sync::link_providers as lp;
    let s = |k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_owned);
    let url = s("url").unwrap_or_default();
    let media = e.get("media");
    let ms = |k: &str| media.and_then(|m| m.get(k));
    let player = e.get("player");
    let ps = |k: &str| player.and_then(|p| p.get(k)).and_then(|v| v.as_str()).map(str::to_owned);
    let clip = lp::clip_link_of(&url);
    let yt = lp::parse_youtube_link(&url);
    LinkEmbedFfi {
        kind: s("kind").unwrap_or_default(),
        display: display.to_owned(),
        host: host_of(&url),
        site: s("site"), title: s("title"), description: s("description"), author: s("author"), author_handle: s("author_handle"),
        tag: s("tag"), color: s("color"), published_at: s("published_at"),
        thumb: embed_image_ffi(e.get("thumb")),
        author_icon: embed_image_ffi(e.get("author_icon")),
        images: e.get("images").and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|i| embed_image_ffi(Some(i))).collect()).unwrap_or_default(),
        media_url: ms("url").and_then(|v| v.as_str()).map(str::to_owned),
        media_mime: ms("mime").and_then(|v| v.as_str()).map(str::to_owned),
        media_width: ms("width").and_then(|v| v.as_u64()).map(|v| v as u32),
        media_height: ms("height").and_then(|v| v.as_u64()).map(|v| v as u32),
        duration_s: ms("duration_s").and_then(|v| v.as_f64()),
        media_loop: ms("loop").and_then(|v| v.as_bool()).unwrap_or(false),
        media_no_audio: ms("no_audio").and_then(|v| v.as_bool()).unwrap_or(false),
        player_provider: ps("provider"),
        player_id: ps("id"),
        start_s: player.and_then(|p| p.get("start_s")).and_then(|v| v.as_u64()).map(|v| v as u32).or(yt.as_ref().map(|l| l.start)).unwrap_or(0),
        short: yt.is_some_and(|l| l.short) || e.get("tag").and_then(|t| t.as_str()) == Some("Short"),
        nsfw: e.get("nsfw").and_then(|v| v.as_bool()).unwrap_or(false),
        spoiler: e.get("spoiler").and_then(|v| v.as_bool()).unwrap_or(false),
        score: e.get("score").and_then(|v| v.as_i64()),
        comments: e.get("comments").and_then(|v| v.as_i64()),
        post_provider: lp::post_provider(&url).map(str::to_owned),
        clip_provider: clip.as_ref().map(|c| lp::clip_provider_label(c.provider).to_owned()),
        gif_loop: clip.as_ref().and_then(lp::gif_loop_media_host).is_some() || ms("loop").and_then(|v| v.as_bool()).unwrap_or(false),
        gif_auto: false,
        local: false,
        minimal: e.get("title").is_none() && e.get("description").is_none(),
        path_label: if e.get("title").is_none() && e.get("description").is_none() { cl_sync::link_embeds::link_path_label(&url) } else { String::new() },
        site_letter: cl_sync::link_embeds::site_letter(&s("site").unwrap_or_else(|| host_of(&url))),
        media_animated: ms("animated").and_then(|v| v.as_bool()).unwrap_or(false),
        media_file: ms("file").map(|v| v.to_string()),
        url,
    }
}

#[path = "signup_ffi.rs"]
mod signup_ffi;
pub use signup_ffi::*;
#[path = "client_gate.rs"]
mod client_gate;
pub use client_gate::*;
#[path = "beta_ffi.rs"]
mod beta_ffi;
pub use beta_ffi::*;
#[path = "bg_ffi.rs"]
mod bg_ffi;
pub use bg_ffi::*;
#[path = "review_ffi.rs"]
mod review_ffi;
pub use review_ffi::*;

#[path = "onboarding_ffi.rs"]
mod onboarding_ffi;
pub use onboarding_ffi::*;

#[path = "achievements_ffi.rs"]
mod achievements_ffi;
pub use achievements_ffi::*;

#[path = "anim_crop_ffi.rs"]
mod anim_crop_ffi;
pub use anim_crop_ffi::*;

#[path = "profile_theme_ffi.rs"]
mod profile_theme_ffi;
pub use profile_theme_ffi::*;

/// A name for an author id: their name, "You" for the signed-in user before their own profile row is cached, else None.
fn author_label(engine: &cl_sync::engine::Engine, id: Option<&str>) -> Option<String> {
    let id = id.filter(|i| !i.is_empty())?;
    engine.user_name(id).or_else(|| (engine.user_id().as_deref() == Some(id)).then(|| "You".to_owned()))
}
#[path = "conv_state_ffi.rs"]
mod conv_state_ffi;
pub use conv_state_ffi::*;

#[path = "format_ffi.rs"]
mod format_ffi;
pub use format_ffi::*;
#[path = "annotation_ffi.rs"]
mod annotation_ffi;
pub use annotation_ffi::*;

#[path = "profile_card.rs"]
mod profile_card;
pub use profile_card::*;

#[path = "message_page.rs"]
mod message_page;
pub use message_page::*;

#[cfg(test)]
#[path = "message_page_tests.rs"]
mod message_page_tests;
#[cfg(test)]
#[path = "chat_list_parity_tests.rs"]
mod chat_list_parity_tests;

#[path = "card_style_ffi.rs"]
mod card_style_ffi;
pub use card_style_ffi::*;
// App themes (docs/specs/app-themes.md): palettes, guard, links, library, the device choice.
#[path = "app_theme_ffi.rs"]
mod app_theme_ffi;
pub use app_theme_ffi::*;

#[path = "near_ffi.rs"]
mod near_ffi;
pub use near_ffi::*;

#[path = "passkey_ffi.rs"]
mod passkey_ffi;
pub use passkey_ffi::*;

#[path = "a11y_ffi.rs"]
mod a11y_ffi;
pub use a11y_ffi::*;

#[path = "stickers_ffi.rs"]
mod stickers_ffi;
pub use stickers_ffi::*;

// Slowmode, age-restricted channels, gradient role colours (lane desktop-gaps).
#[path = "desktop_gaps_ffi.rs"]
mod desktop_gaps_ffi;
pub use desktop_gaps_ffi::*;

// Sending link previews (core `cl_sync::embeds_send`): composer chips + the finalize step before a send / edit.
#[path = "embeds_send_ffi.rs"]
mod embeds_send_ffi;
pub use embeds_send_ffi::*;

// Share INTO Cipherline (core `cl_sync::share_into`): destinations, multi-destination send, the iOS extension's own-process transmit.
#[path = "share_into_ffi.rs"]
mod share_into_ffi;
pub use share_into_ffi::*;

// iPhone speed lane D: the server panel's first read as one call + the DEV-only big-server seeder.
#[path = "server_open_ffi.rs"]
mod server_open_ffi;
pub use server_open_ffi::*;
#[path = "dev_seed_ffi.rs"]
mod dev_seed_ffi;
pub use dev_seed_ffi::*;

// Explicit images (core `cl_sync::explicit`, owner decision D3a): viewer decision, settings, rule line, Block pre-check.
#[path = "explicit_ffi.rs"]
mod explicit_ffi;
pub use explicit_ffi::*;
