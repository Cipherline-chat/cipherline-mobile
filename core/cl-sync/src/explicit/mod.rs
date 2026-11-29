//! Explicit images on phones: the desktop's design (owner decision D3a, 2026-11-28), one implementation for Android and iOS.
//!
//! ═══════════════════════════════════════════════════════════════════════════
//!  PRIVACY RULE (desktop `utils/explicitBlur/classifier.ts`, binding here too)
//! ═══════════════════════════════════════════════════════════════════════════
//!  Classification runs ONLY on the SENDER's own device, ONCE, when they send or upload a picture. Nothing about it is reported:
//!  no score, verdict or flag is logged, stored or sent on its own. Its only powers:
//!    (a) LABEL the sender's own chat picture / sticker / GIF before it is sent; the label (`explicit: 'explicit' | 'suggestive'`)
//!        travels INSIDE the end-to-end encrypted content (desktop `packages/shared/explicit-label.ts`), invisible to the server;
//!    (b) decline the sender's OWN upload of a picture everyone sees (avatar, banner, server icon / banner, group picture, role
//!        icon, emoji, sticker) when Porn + Hentai >= 0.6, and, in a server whose signed rule is Block, a chat picture labelled
//!        'explicit'. The refusal happens in the uploader's own app and tells nobody.
//!  Viewers NEVER classify. They read the label and apply their own setting (Off / Blur / Block, Standard / Strict, where) and the
//!  server's rule; the stricter wins. Unlabelled pictures (older apps) are shown normally. No viewer path loads the model
//!  (`model::load_count` stays 0; a test asserts it). A tampered client can skip the check: accepted by the owner.
//! ═══════════════════════════════════════════════════════════════════════════
pub mod engine_ext;
pub mod model;
pub mod prep;

use std::sync::Mutex;

use serde_json::{json, Value};

pub use prep::{pick_frames, Filter, MAX_FRAMES};

// ── Cut-offs (desktop `classifier.ts`, D3a) ─────────────────────────────────────────────────────────

/// Shared pictures are refused at upload when Porn + Hentai >= this.
pub const SHARED_ASSET_THRESHOLD: f32 = 0.6;
/// A chat picture is labelled 'explicit' when Porn + Hentai >= this.
pub const LABEL_EXPLICIT_THRESHOLD: f32 = 0.45;
/// ... else 'suggestive' when Porn + Hentai + Sexy >= this.
pub const LABEL_SUGGESTIVE_THRESHOLD: f32 = 0.7;

/// The five model probabilities.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Scores { pub drawing: f32, pub hentai: f32, pub neutral: f32, pub porn: f32, pub sexy: f32 }

impl Scores {
    /// Desktop `scoresFromArray`: exactly five finite values in [-0.001, 1.001], clamped to [0, 1]; anything else is no verdict.
    pub fn from_array(a: &[f32]) -> Option<Scores> {
        if a.len() != 5 || a.iter().any(|v| !v.is_finite() || *v < -1e-3 || *v > 1.0 + 1e-3) { return None; }
        let c = |v: f32| v.clamp(0.0, 1.0);
        Some(Scores { drawing: c(a[0]), hentai: c(a[1]), neutral: c(a[2]), porn: c(a[3]), sexy: c(a[4]) })
    }
    pub fn as_array(&self) -> [f32; 5] { [self.drawing, self.hentai, self.neutral, self.porn, self.sexy] }
    /// Porn + Hentai (desktop `explicitMass(s, 'standard')`).
    pub fn core_mass(&self) -> f32 { self.porn + self.hentai }
    /// Porn + Hentai + Sexy (desktop `explicitMass(s, 'strict')`).
    pub fn strict_mass(&self) -> f32 { self.porn + self.hentai + self.sexy }
}

/// Desktop `worstFrameScores`: the frame with the highest Porn + Hentai is kept as is; its Sexy is raised to the highest Sexy any
/// frame had (capped so the five sum to at most 1), so Strict never under-counts. None for no frames.
pub fn worst_frame(frames: &[Scores]) -> Option<Scores> {
    let mut worst = *frames.first()?;
    let mut max_sexy = 0f32;
    for f in frames {
        if f.core_mass() > worst.core_mass() { worst = *f; }
        if f.sexy > max_sexy { max_sexy = f.sexy; }
    }
    worst.sexy = worst.sexy.max(max_sexy.min((1.0 - worst.porn - worst.hentai).max(0.0)));
    Some(worst)
}

/// The label a sender puts on a picture it sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Label { Explicit, Suggestive }

impl Label {
    pub fn as_str(self) -> &'static str { match self { Label::Explicit => "explicit", Label::Suggestive => "suggestive" } }
    /// Desktop `isExplicitLabel`: only the two known strings; anything else (a newer value, a number) is no label.
    pub fn parse(v: &Value) -> Option<Label> {
        match v.as_str()? { "explicit" => Some(Label::Explicit), "suggestive" => Some(Label::Suggestive), _ => None }
    }
}

/// Desktop `labelFor`.
pub fn label_for(s: Option<Scores>) -> Option<Label> {
    let s = s?;
    if s.core_mass() >= LABEL_EXPLICIT_THRESHOLD { return Some(Label::Explicit); }
    if s.strict_mass() >= LABEL_SUGGESTIVE_THRESHOLD { return Some(Label::Suggestive); }
    None
}

/// Desktop `isSharedAssetExplicit`: Porn + Hentai >= 0.6, never the Sexy class.
pub fn shared_refused(s: Option<Scores>) -> bool { s.is_some_and(|s| s.core_mass() >= SHARED_ASSET_THRESHOLD) }

// ── The label on the wire (desktop `explicit-label.ts`) ──────────────────────────────────────────────

/// Content types that may carry the label: `attachment`, a sticker `text` message, `klipy_gif`.
pub fn may_carry_label(content: &Value) -> bool {
    match content.get("type").and_then(Value::as_str) {
        Some("attachment") | Some("klipy_gif") => true,
        Some("text") => content.get("sticker").is_some_and(Value::is_object),
        _ => false,
    }
}

/// Desktop `explicitLabelOf`: the label of a decrypted content object, or None (absent, unknown value, not an object). Pure, total.
pub fn label_of(content: &Value) -> Option<Label> {
    content.as_object()?.get("explicit").and_then(Label::parse)
}

/// The same from a content JSON string (what the UI holds).
pub fn label_of_json(content_json: &str) -> Option<Label> {
    serde_json::from_str::<Value>(content_json).ok().as_ref().and_then(label_of)
}

/// Set (or clear) the label on content that may carry one. Never adds it to other content.
pub fn set_label(content: &mut Value, label: Option<Label>) {
    if !may_carry_label(content) { return; }
    if let Value::Object(m) = content {
        match label { Some(l) => { m.insert("explicit".into(), l.as_str().into()); } None => { m.remove("explicit"); } }
    }
}

// ── Viewer settings (desktop `settings.ts`) ─────────────────────────────────────────────────────────

/// Stored under this setting key, as the desktop's JSON blob, ONLY when the person changes something (so "no record" means the
/// current baseline and anyone who chose keeps their choice). The same key and shape as desktop, so backups round-trip.
pub const SETTINGS_KEY: &str = "cipherline_explicit_blur_settings";
/// The one-time "isn't working on this device" notice flag (device-local, never backed up; desktop `UNAVAILABLE_NOTICE_KEY`).
pub const UNAVAILABLE_NOTICE_KEY: &str = "cipherline_explicit_blur_unavailable_notice";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode { Off, Servers, Everywhere }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level { Standard, Strict }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action { Blur, Block }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings { pub mode: Mode, pub level: Level, pub action: Action, pub blur_profile_images: bool }

/// D3a baseline: Strict + Everywhere + Blur.
pub const DEFAULT_SETTINGS: Settings = Settings { mode: Mode::Everywhere, level: Level::Strict, action: Action::Blur, blur_profile_images: true };

impl Mode {
    pub fn as_str(self) -> &'static str { match self { Mode::Off => "off", Mode::Servers => "servers", Mode::Everywhere => "everywhere" } }
    pub fn parse(s: &str) -> Option<Mode> { match s { "off" => Some(Mode::Off), "servers" => Some(Mode::Servers), "everywhere" => Some(Mode::Everywhere), _ => None } }
}
impl Level {
    pub fn as_str(self) -> &'static str { match self { Level::Standard => "standard", Level::Strict => "strict" } }
    pub fn parse(s: &str) -> Option<Level> { match s { "standard" => Some(Level::Standard), "strict" => Some(Level::Strict), _ => None } }
}
impl Action {
    pub fn as_str(self) -> &'static str { match self { Action::Blur => "blur", Action::Block => "block" } }
    pub fn parse(s: &str) -> Option<Action> { match s { "blur" => Some(Action::Blur), "block" => Some(Action::Block), _ => None } }
}

/// Desktop `parseExplicitBlurSettings`: every field validated on its own; a bad / missing field falls back to the baseline's.
pub fn parse_settings(raw: Option<&str>) -> Settings {
    let d = DEFAULT_SETTINGS;
    let Some(v) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return d };
    let Some(o) = v.as_object() else { return d };
    Settings {
        mode: o.get("mode").and_then(Value::as_str).and_then(Mode::parse).unwrap_or(d.mode),
        level: o.get("level").and_then(Value::as_str).and_then(Level::parse).unwrap_or(d.level),
        action: o.get("action").and_then(Value::as_str).and_then(Action::parse).unwrap_or(d.action),
        blur_profile_images: o.get("blurProfileImages").and_then(Value::as_bool).unwrap_or(d.blur_profile_images),
    }
}

/// The desktop JSON shape (the stored record and the backup value).
pub fn settings_json(s: &Settings) -> String {
    json!({ "mode": s.mode.as_str(), "blurProfileImages": s.blur_profile_images, "level": s.level.as_str(), "action": s.action.as_str() }).to_string()
}

// ── The server's rule (desktop `packages/shared/moderation/rules.ts`) ───────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerAction { Blur, Block }

/// Desktop `explicitBlurRequiredFor` + `explicitActionFor` over the `media` object of a VERIFIED rule set. Pure and total: an
/// unknown value or an unreadable scope is "no ask" (never a guess toward hiding); an unknown `explicit_action` reads as Blur.
pub fn server_action_for(media: Option<&Value>, channel_id: Option<&str>) -> Option<ServerAction> {
    let m = media?.as_object()?;
    if m.get("explicit_blur").and_then(Value::as_str) != Some("required") { return None; }
    let covered = match m.get("scope") {
        None | Some(Value::Null) => true,
        Some(Value::Object(s)) => match s.get("channels").and_then(Value::as_str) {
            Some("all") => true,
            Some(kind @ ("include" | "exclude")) => {
                let listed = channel_id.is_some_and(|c| {
                    let c = c.to_lowercase();
                    s.get("channel_ids").and_then(Value::as_array).is_some_and(|ids| ids.iter().filter_map(Value::as_str).any(|x| x.to_lowercase() == c))
                });
                if kind == "include" { listed } else { !listed }
            }
            _ => false,
        },
        Some(_) => false,
    };
    if !covered { return None; }
    Some(if m.get("explicit_action").and_then(Value::as_str) == Some("block") { ServerAction::Block } else { ServerAction::Blur })
}

/// Desktop `sendIsBlocked`: the pre-send refusal applies only in a server channel whose rule is Block.
pub fn send_blocked(server: Option<ServerAction>) -> bool { server == Some(ServerAction::Block) }

// ── What a viewer sees (desktop `useExplicitVerdict`) ───────────────────────────────────────────────

/// Where the picture is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope { Server, Dm }

/// The render decision for one labelled chat picture / sticker / GIF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Shown as it is (no label, or nothing covers it).
    Show,
    /// Blurred behind "Possibly explicit · Show"; tapping reveals it for this session.
    Blur,
    /// Opaque "Explicit image hidden" cover, no way to show it.
    Block,
}

/// Desktop `labelCounts`.
pub fn label_counts(label: Option<Label>, level: Level) -> bool {
    match label { None => false, Some(Label::Explicit) => true, Some(Label::Suggestive) => level == Level::Strict }
}

/// The viewer's decision. `server` is the server's ask for this channel (None outside a server or with no verified rule). Pure:
/// it reads the LABEL only and never touches the model.
pub fn view_for(label: Option<Label>, settings: &Settings, scope: Scope, server: Option<ServerAction>) -> View {
    if label.is_none() { return View::Show; }
    let forced = server.is_some() && scope == Scope::Server;
    let personal_applies = settings.mode != Mode::Off && (settings.mode == Mode::Everywhere || scope == Scope::Server);
    let personal_counts = personal_applies && label_counts(label, settings.level);
    let forced_counts = forced && label_counts(label, settings.level);
    let counts = personal_counts || forced_counts;
    if !counts { return View::Show; }
    let block = (personal_counts && settings.action == Action::Block) || (forced_counts && server == Some(ServerAction::Block));
    if block { View::Block } else { View::Blur }
}

// ── Copy (identical to desktop) ─────────────────────────────────────────────────────────────────────

pub mod copy {
    /// Overlay pill on a blurred picture (desktop `SHOW_LABEL` + " · Show").
    pub const SHOW_LABEL: &str = "Possibly explicit";
    pub const SHOW: &str = "Show";
    /// Block cover (desktop `BLOCKED_LABEL`).
    pub const BLOCKED_LABEL: &str = "Explicit image hidden";
    /// Desktop `UNAVAILABLE_NOTICE_TEXT`.
    pub const UNAVAILABLE_NOTICE: &str = "Explicit-image blur isn't working on this device";
    /// Desktop `EXPLICIT_IDENTITY_IMAGE_REFUSAL` (toast title "Picture not used").
    pub const IDENTITY_IMAGE_REFUSAL: &str = "This picture can't be used. Profile pictures and server images are seen by everyone, so explicit images aren't allowed.";
    pub const IDENTITY_IMAGE_REFUSAL_TITLE: &str = "Picture not used";
    /// Title of a refused send (desktop toast "Not sent").
    pub const NOT_SENT_TITLE: &str = "Not sent";
    /// Rules panel lines for members (desktop `EXPLICIT_BLUR_SUMMARY` / `EXPLICIT_BLOCK_SUMMARY`).
    pub const RULE_BLUR_SUMMARY: &str = "Images that look explicit are blurred on your device. You can tap Show.";
    pub const RULE_BLOCK_SUMMARY: &str = "Images that look explicit can\u{2019}t be sent here, and are hidden on your device if one gets through. There is no Show button.";

    // Settings > Explicit images (desktop `ExplicitBlurSettings.tsx`).
    pub const SETTINGS_TITLE: &str = "Explicit images";
    pub const SETTINGS_INTRO: &str = "Blurs or hides pictures, stickers and GIFs that the person who sent them labelled as explicit. The check happens once, on the sender\u{2019}s device, when they send it, and the label travels inside the encrypted message: your device never scans anything, and nothing about a picture is sent to anyone. It is a comfort filter, not a moderation tool, and it will sometimes get it wrong. Pictures from an older app carry no label and are shown normally.";
    pub const WHERE_TITLE: &str = "Where to check";
    pub const WHERE_DETAIL: &str = "In servers only covers images in server channels and server pictures. Everywhere adds direct messages and group chats.";
    pub const ACTION_TITLE: &str = "When an image looks explicit";
    pub const ACTION_DETAIL: &str = "Blur hides it behind a Show button. Block hides it completely, with a small \u{201c}Explicit image hidden\u{201d} note and no way to show it. A server can ask for Block too; the stricter choice wins.";
    pub const LEVEL_TITLE: &str = "Sensitivity";
    pub const LEVEL_DETAIL: &str = "Standard acts on pictures labelled explicit. Strict also acts on those labelled suggestive, and will catch more ordinary photos.";
    pub const MODE_OFF: &str = "Off";
    pub const MODE_SERVERS: &str = "In servers only";
    pub const MODE_EVERYWHERE: &str = "Everywhere";
    pub const ACTION_BLUR: &str = "Blur (tap to show)";
    pub const ACTION_BLOCK: &str = "Block (hide)";
    pub const LEVEL_STANDARD: &str = "Standard";
    pub const LEVEL_STRICT: &str = "Strict (also suggestive)";

    /// Desktop `explicitAssetRefusal`.
    pub fn asset_refusal(names: &[String], noun: &str) -> String {
        let list: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
        if list.len() <= 1 {
            let first = list.first().cloned().unwrap_or_else(|| "This picture".into());
            return format!("{first} looks explicit, so it was not added. A custom {noun} is shown to everyone who sees it.");
        }
        let shown = if list.len() > 4 { format!("{} and {} more", list[..4].join(", "), list.len() - 4) } else { list.join(", ") };
        format!("{shown} look explicit, so they were not added. A custom {noun} is shown to everyone who sees it.")
    }

    /// Desktop `blockedUploadMessage`.
    pub fn blocked_upload(names: &[String]) -> String {
        let list = if names.len() <= 2 { names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(" and ") } else { format!("{} pictures", names.len()) };
        format!("{list} can't be sent here: this server doesn't allow explicit images. Your message is still here.")
    }
}

// ── Sender-side classification ──────────────────────────────────────────────────────────────────────

/// MIME types the desktop checks (`isCheckableImage`). Videos and other files are never classified.
pub fn is_checkable_mime(mime: &str) -> bool {
    matches!(mime.to_ascii_lowercase().as_str(), "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif" | "image/avif" | "image/bmp")
}

/// The model, loaded on first use and kept for a short idle spell (desktop terminates its worker after 5 idle minutes; here the
/// float weights, ~10 MB, are dropped by [`release_model`] or by the next classify after the idle window).
static MODEL: Mutex<Option<(std::sync::Arc<model::Model>, std::time::Instant)>> = Mutex::new(None);
const IDLE: std::time::Duration = std::time::Duration::from_secs(5 * 60);

fn model() -> Option<std::sync::Arc<model::Model>> {
    let mut g = MODEL.lock().ok()?;
    if let Some((m, at)) = g.as_mut() {
        if at.elapsed() < IDLE { *at = std::time::Instant::now(); return Some(m.clone()); }
    }
    let m = std::sync::Arc::new(model::Model::load().ok()?);
    *g = Some((m.clone(), std::time::Instant::now()));
    Some(m)
}

/// Drop the loaded weights now (the app calls it when it goes to the background or memory is low).
pub fn release_model() { if let Ok(mut g) = MODEL.lock() { *g = None; } }

/// Score a picture: up to three frames, merged to the worst (desktop `classifyFrames`). None when it cannot be read or scored
/// (fail open). BLOCKING and CPU-heavy (~0.1-0.5 s): call it off the UI thread, and only on the sender's send / upload path.
pub fn classify(bytes: &[u8]) -> Option<Scores> {
    let inputs = prep::sample_inputs(bytes, Filter::DEFAULT)?;
    let m = model()?;
    let frames: Vec<Scores> = inputs.iter().filter_map(|x| m.predict(x).ok().and_then(|a| Scores::from_array(&a))).collect();
    worst_frame(&frames)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod engine_tests;
