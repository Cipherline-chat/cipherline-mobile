//! FFI for share-into (core `cl_sync::share_into`): the share sheet's destinations, the multi-destination send, and the iOS Share
//! Extension's own-process transmit. A separate file so it merges cleanly with `engine.rs`; logic lives in the core.
use std::path::Path;

use cl_sync::share_into as si;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ShareTargetFfi {
    /// Conversation id (DM / group / notes-to-self) or channel id.
    pub id: String,
    /// `dm` | `group` | `self` | `channel`
    pub kind: String,
    /// The chat's name; a channel's name WITHOUT the `#`.
    pub title: String,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    /// A DM's other person (avatar).
    pub other_user_id: Option<String>,
    /// A channel's server icon (attachment id).
    pub server_icon: Option<String>,
    pub activity_ms: i64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ShareServerFfi {
    pub server_id: String,
    pub name: String,
    pub icon_attachment: Option<String>,
    pub channels: Vec<ShareTargetFfi>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ShareTargetsFfi {
    /// "Recent" (empty while searching).
    pub recent: Vec<ShareTargetFfi>,
    /// DMs and groups (newest first; best match first while searching).
    pub chats: Vec<ShareTargetFfi>,
    /// Servers with the text channels that can take the share, in the server's list order.
    pub servers: Vec<ShareServerFfi>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ShareFileFfi {
    /// A file this process owns; the core links / copies it once per destination, the caller deletes it afterwards.
    pub path: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ShareQueuedFfi {
    pub target_id: String,
    /// One per file, then the text, in send order.
    pub message_ids: Vec<String>,
    /// Why (part of) this destination was refused; the ids queued before it still go.
    pub error: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ShareStatusFfi {
    pub id: String,
    /// `pending` | `retrying` (offline / backing off; still queued) | `sent` | `failed`
    pub status: String,
    pub reason: Option<String>,
}

fn target_ffi(t: si::ShareTarget) -> ShareTargetFfi {
    ShareTargetFfi { id: t.id, kind: t.kind, title: t.title, server_id: t.server_id, server_name: t.server_name, other_user_id: t.other_user_id, server_icon: t.server_icon, activity_ms: t.activity_ms }
}

#[cfg(test)]
fn target_core(t: &ShareTargetFfi) -> si::ShareTarget {
    si::ShareTarget { id: t.id.clone(), kind: t.kind.clone(), title: t.title.clone(), server_id: t.server_id.clone(), server_name: t.server_name.clone(), other_user_id: t.other_user_id.clone(), server_icon: t.server_icon.clone(), activity_ms: t.activity_ms }
}

fn targets_ffi(t: si::ShareTargets) -> ShareTargetsFfi {
    ShareTargetsFfi {
        recent: t.recent.into_iter().map(target_ffi).collect(),
        chats: t.chats.into_iter().map(target_ffi).collect(),
        servers: t.servers.into_iter().map(|s| ShareServerFfi { server_id: s.server_id, name: s.name, icon_attachment: s.icon_attachment, channels: s.channels.into_iter().map(target_ffi).collect() }).collect(),
    }
}

fn status_ffi(s: si::ShareStatus) -> ShareStatusFfi { ShareStatusFfi { id: s.id, status: s.status, reason: s.reason } }

impl ClEngine {
    fn share_built(&self, query: &str, needs: si::ShareNeeds) -> si::ShareTargets {
        let frozen = self.engine.frozen_dm_ids();
        let chats: Vec<si::ChatIn> = self.conversations().into_iter().filter(|c| c.kind == "dm" || c.kind == "group").map(|c| {
            let title = c.title.clone().filter(|t| !t.trim().is_empty())
                .or_else(|| Some(c.display_name.clone()).filter(|n| !n.trim().is_empty()))
                .unwrap_or_else(|| if c.kind == "group" { "Group".into() } else { "Chat".into() });
            si::ChatIn {
                frozen: frozen.contains(&c.id),
                activity_ms: cl_crypto::time::parse_iso_ms(&c.activity_at).unwrap_or(0),
                id: c.id, kind: c.kind, title, other_user_id: c.other_user_id, is_self: c.is_self,
            }
        }).collect();
        si::build_targets(&chats, &self.engine.share_server_inputs(), needs, query)
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The share sheet's destinations: every DM and group, every server text channel that allows the share (SEND_MESSAGES, plus
    /// ATTACH_FILES when `has_files`, EMBED_LINKS when `has_link`), "Recent" first; `query` filters (names, `#channel`, server names).
    pub fn share_targets(&self, query: String, has_files: bool, has_link: bool) -> ShareTargetsFfi {
        targets_ffi(self.share_built(&query, si::ShareNeeds { files: has_files, link: has_link }))
    }

    /// One destination by id (a Direct Share / share-sheet suggestion to preselect), or None when it cannot take the share.
    pub fn share_target(&self, id: String, has_files: bool, has_link: bool) -> Option<ShareTargetFfi> {
        si::flatten(&self.share_built("", si::ShareNeeds { files: has_files, link: has_link })).into_iter().find(|t| t.id == id).map(target_ffi)
    }

    /// The newest places (Android Sharing Shortcuts / iOS share-sheet suggestions), at most `limit`.
    pub fn share_recent_targets(&self, limit: u32) -> Vec<ShareTargetFfi> {
        let mut v = si::flatten(&self.share_built("", si::ShareNeeds::default()));
        v.retain(|t| t.activity_ms > 0);
        v.sort_by(|a, b| b.activity_ms.cmp(&a.activity_ms));
        v.truncate(limit as usize);
        v.into_iter().map(target_ffi).collect()
    }

    /// Bring the destination list up to date: the server list, the layout of every server this device has none cached for (so its
    /// channels can be offered), and the upload tier. Bounded by `budget_ms`; whatever finished counts.
    pub async fn share_refresh_targets(&self, budget_ms: u64) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move {
            let work = async {
                let _ = e.refresh_entitlements().await;
                if let Ok(list) = e.refresh_servers().await {
                    for s in list.iter().filter(|s| e.server_layout(&s.server_id).is_none()) {
                        let _ = e.refresh_server_layout(&s.server_id).await;
                    }
                }
            };
            let _ = tokio::time::timeout(std::time::Duration::from_millis(budget_ms), work).await;
        }).await.map_err(join)?;
        Ok(())
    }

    /// Queue the share to each destination (one message per file, then the text; the normal E2EE send paths). Destinations the share
    /// sheet would not offer are refused per destination with the reason. A file over the tier limit refuses the whole share before
    /// anything is queued. `staging_dir` gets each destination's own copy of every file. `hold` = the iOS Share Extension (its process
    /// sends these items; the app's flush leaves them alone until released).
    pub fn share_queue(&self, target_ids: Vec<String>, files: Vec<ShareFileFfi>, text: Option<String>, staging_dir: String, hold: bool) -> Result<Vec<ShareQueuedFfi>, ClError> {
        let _g = self.rt.enter();
        let needs = si::ShareNeeds { files: !files.is_empty(), link: text.as_deref().is_some_and(cl_sync::chat_perms::has_url) };
        let known: Vec<si::ShareTarget> = si::flatten(&self.share_built("", needs));
        let files: Vec<si::ShareFile> = files.into_iter().map(|f| si::ShareFile { path: f.path, name: f.name, mime: f.mime, size: f.size }).collect();
        let out = self.engine.share_queue(&target_ids, &files, text.as_deref(), &known, Path::new(&staging_dir), hold)?;
        Ok(out.into_iter().map(|q| ShareQueuedFfi { target_id: q.target_id, message_ids: q.message_ids, error: q.error }).collect())
    }

    /// The share's messages: pending / retrying / sent / failed (+ why).
    pub fn share_status(&self, message_ids: Vec<String>) -> Vec<ShareStatusFfi> {
        self.engine.share_status(&message_ids).into_iter().map(status_ffi).collect()
    }

    /// Retry failed share messages; `hold` as in [`Self::share_queue`] (the extension then calls `share_transmit` again).
    pub fn share_retry(&self, message_ids: Vec<String>, hold: bool) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.share_retry(&message_ids, hold)?)
    }

    /// iOS Share Extension: transmit these (held) items from THIS process, in order, within `budget_ms`; whatever is not settled is
    /// released to the app. Works in lean mode.
    pub async fn share_transmit(&self, message_ids: Vec<String>, budget_ms: u64) -> Vec<ShareStatusFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.share_transmit(&message_ids, budget_ms).await }).await.unwrap_or_default().into_iter().map(status_ffi).collect()
    }

    /// Release these items to the app (the extension is going away, or the person chose "Finish in the background").
    pub fn share_release(&self, message_ids: Vec<String>) {
        self.engine.share_release(&message_ids)
    }
}

/// At most this many destinations per share (the sheet's counter).
#[uniffi::export]
pub fn share_max_destinations() -> u32 { si::MAX_DESTINATIONS as u32 }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_round_trip_through_the_ffi_shape() {
        let t = si::ShareTarget { id: "c".into(), kind: "channel".into(), title: "general".into(), server_id: Some("s".into()), server_name: Some("S".into()), other_user_id: None, server_icon: None, activity_ms: 5 };
        let f = target_ffi(t.clone());
        assert_eq!(target_core(&f), t);
        assert_eq!(share_max_destinations(), 5);
    }
}
