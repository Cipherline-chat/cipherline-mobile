//! FFI for the keys-chatinfo lane (docs/handoff/keys-chatinfo.md): the channel key-wait pane
//! (SRV-089). Own file so it merges cleanly.
use super::ClEngine;
use cl_sync::key_wait_pane as kw;

/// Where a server channel's whole-pane "Getting this channel's keys" lifecycle stands.
#[derive(uniffi::Record)]
pub struct KeyWaitPaneFfi {
    /// `hidden` | `pending` | `shown` | `exiting`
    pub phase: String,
    /// `asking` | `asked` | `stalled` | `received` | `building`
    pub stage: String,
    pub title: String,
    pub detail: String,
    /// The message list must not render (pending, or the layer is up).
    pub hold_list: bool,
    /// The exit: the list fades in underneath.
    pub handoff: bool,
    /// The ONE "waiting for someone with the keys" banner over the feed.
    pub banner: bool,
    pub banner_title: String,
    pub banner_detail: String,
    pub banner_retry: String,
    pub banner_retried: String,
    /// Rows of the newest page still waiting on a key.
    pub waiting_count: u32,
    /// Look again this soon (milliseconds); None = nothing time-driven is pending.
    pub poll_ms: Option<u32>,
}

#[uniffi::export]
impl ClEngine {
    /// A channel pane is mounting: start its key-wait lifecycle afresh.
    pub fn key_wait_pane_open(&self, channel_id: String) { self.engine.key_wait_pane_open(&channel_id); }

    /// The pane's state now. `loading`: its first history fetch is still running.
    pub fn key_wait_pane_view(&self, channel_id: String, loading: bool, reduced_motion: bool) -> KeyWaitPaneFfi {
        let v = self.engine.key_wait_pane_view(&channel_id, loading, reduced_motion);
        let (title, detail) = v.stage.copy();
        KeyWaitPaneFfi {
            phase: v.phase.name().into(), stage: v.stage.name().into(), title: title.into(), detail: detail.into(),
            hold_list: v.hold_list, handoff: v.handoff, banner: v.banner,
            banner_title: kw::BANNER_TITLE.into(), banner_detail: kw::BANNER_DETAIL.into(), banner_retry: kw::BANNER_RETRY.into(), banner_retried: kw::BANNER_RETRIED.into(),
            waiting_count: v.waiting_count, poll_ms: v.poll_ms,
        }
    }

    /// "Ask again": file a fresh key request for every epoch this device lacks and pull what is waiting.
    pub async fn retry_channel_keys(&self, server_id: String, channel_id: String) {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.retry_channel_keys(&server_id, &channel_id).await }).await;
    }
}

// ── SRV-047 / 048: the channel / category permission editor's guard and live preview ─────────────────

use super::{join, ClError, OverrideFfi};
use cl_sync::server_admin as sa;

fn ov_in(v: Vec<OverrideFfi>) -> Vec<sa::Override> { v.into_iter().map(|o| sa::Override { target_kind: o.target_kind, target_id: o.target_id, allow: o.allow, deny: o.deny }).collect() }

/// A target the caller may not edit, and why.
#[derive(uniffi::Record)]
pub struct OverrideLockFfi {
    /// `role:<id>` | `member:<id>`
    pub key: String,
    pub reason: String,
}

/// One permission's result for the selected target under the UNSAVED draft.
#[derive(uniffi::Record)]
pub struct OverrideBitFfi {
    pub bit: u64,
    pub allowed: bool,
    pub why: String,
    /// The target is on Inherit for this bit, so `why` describes what it inherits.
    pub inherits: bool,
    /// An explicit Allow / Deny that changes nothing ("Same as inherited").
    pub redundant: bool,
    /// The caller does not hold this bit here, so they cannot change it either way.
    pub cant_change: bool,
}

#[derive(uniffi::Record)]
pub struct OverrideEditorViewFfi {
    pub privileged: bool,
    /// False when the caller lacks VIEW_CHANNEL / MANAGE_CHANNELS in the target: nothing is editable.
    pub can_manage_here: bool,
    pub editable: u64,
    pub locked: Vec<OverrideLockFfi>,
    /// "With these settings you won't be able to see this channel yourself."
    pub self_lockout: bool,
    pub rows: Vec<OverrideBitFfi>,
}

#[uniffi::export]
impl ClEngine {
    /// Open the editor's guard / preview context: roles, roster, owner, my server bits and the parent
    /// category's overrides. Returns the parent category's name (for "Sync with ‘…’").
    pub async fn override_editor_open(&self, server_id: String, scope: String, id: Option<String>, category_id: Option<String>) -> Result<Option<String>, ClError> {
        let e = self.engine.clone();
        let open = self.rt.spawn(async move { e.override_editor_open(&server_id, &scope, id.as_deref(), category_id.as_deref()).await }).await.map_err(join)??;
        Ok(open.category_name)
    }

    /// What the caller may change, why targets are locked, and every permission's result under the draft.
    /// `selected_kind` is `role` | `member` (empty = none); `preview_user` previews as that member.
    #[allow(clippy::too_many_arguments)]
    pub fn override_editor_view(&self, server_id: String, scope: String, id: Option<String>, kind: String, baseline: Vec<OverrideFfi>, draft: Vec<OverrideFfi>, selected_kind: String, selected_id: String, preview_user: Option<String>) -> OverrideEditorViewFfi {
        let sel = (!selected_kind.is_empty() && !selected_id.is_empty()).then_some((selected_kind.as_str(), selected_id.as_str()));
        let v = self.engine.override_editor_view(&server_id, &scope, id.as_deref(), &kind, &ov_in(baseline), &ov_in(draft), sel, preview_user.as_deref());
        OverrideEditorViewFfi {
            privileged: v.privileged, can_manage_here: v.can_manage_here, editable: v.editable, self_lockout: v.self_lockout,
            locked: v.locked.into_iter().map(|(key, reason)| OverrideLockFfi { key, reason }).collect(),
            rows: v.rows.into_iter().map(|b| OverrideBitFfi { bit: b.bit, allowed: b.allowed, why: b.why, inherits: b.inherits, redundant: b.redundant, cant_change: b.cant_change }).collect(),
        }
    }
}
