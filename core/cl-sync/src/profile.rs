//! Someone's profile — desktop `profileCache.ts` (GET /auth/users/:id) and
//! `useProfileRelations.ts` (GET /users/:id/mutuals). The wire is untrusted: every field is
//! type-checked and bounded here, so the apps only ever see well-formed values.
use serde_json::Value;

use cl_store::repo;
use crate::engine::Engine;
use crate::Result;

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub avatar_id: Option<String>,
    pub banner_id: Option<String>,
    pub bio: Option<String>,
    /// online · away · dnd · offline (or "" when hidden from you).
    pub status: String,
    pub custom_status_text: Option<String>,
    pub custom_status_emoji: Option<String>,
    pub last_seen_at: Option<String>,
    pub on_mobile: bool,
    pub is_pro: bool,
    pub pro_since: Option<String>,
    pub badges: Vec<String>,
    pub time_zone: Option<String>,
    pub links: Vec<(String, String)>,
    /// "YYYY-MM", friends only.
    pub friends_since: Option<String>,
    pub level: Option<u32>,
    pub achievement_count: Option<u32>,
    pub interests: Vec<String>,
    /// Fields the owner limited to friends (you can see them because you are one).
    pub friends_only: Vec<String>,
    /// Profile theme colours (#rrggbb), when set.
    pub theme: Option<(String, String)>,
}

/// Someone who is friends with BOTH of you (the server decides; it never sends anyone who is only
/// their friend).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MutualFriend {
    pub user_id: String,
    pub username: String,
    /// 0..=9999, shown as `#0042`.
    pub discriminator: Option<u32>,
    pub avatar_id: Option<String>,
}

/// The API's cap per list (`MUTUALS_CAP` in apps/api/src/mutuals/mutuals.service.ts).
pub const MUTUALS_CAP: usize = 100;

#[derive(Clone, Debug, Default)]
pub struct Mutuals {
    pub friends: Vec<MutualFriend>,
    /// (server_id, name)
    pub servers: Vec<(String, String)>,
}

fn st(v: &Value, k: &str, max: usize) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(max).collect())
}

fn hex(v: &Value, k: &str) -> Option<String> {
    st(v, k, 7).filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit()))
}

pub fn parse_profile(v: &Value) -> Option<Profile> {
    let user_id = st(v, "user_id", 64)?;
    Some(Profile {
        username: st(v, "username", 64).unwrap_or_else(|| "Unknown".into()),
        discriminator: v.get("discriminator").and_then(Value::as_u64).filter(|d| *d <= 9999).map(|d| d as u32),
        avatar_id: st(v, "avatar_url", 64),
        banner_id: st(v, "banner_url", 64),
        bio: st(v, "bio", 1_000),
        status: st(v, "status", 16).filter(|s| matches!(s.as_str(), "online" | "away" | "dnd" | "offline")).unwrap_or_default(),
        custom_status_text: st(v, "custom_status_text", 128),
        custom_status_emoji: st(v, "custom_status_emoji", 64),
        last_seen_at: st(v, "last_seen_at", 40),
        on_mobile: v.get("on_mobile").and_then(Value::as_bool).unwrap_or(false),
        is_pro: v.get("is_pro").and_then(Value::as_bool).unwrap_or(false),
        pro_since: st(v, "pro_since", 7),
        badges: v.get("badges").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|b| st(b, "label", 48)).take(12).collect(),
        time_zone: st(v, "time_zone", 64),
        links: v.get("links").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|l| Some((st(l, "platform", 24)?, st(l, "handle", 64)?))).take(10).collect(),
        friends_since: st(v, "friends_since", 7),
        level: v.get("level").and_then(Value::as_u64).map(|n| n.min(9_999) as u32),
        achievement_count: v.get("achievement_count").and_then(Value::as_u64).map(|n| n.min(99_999) as u32),
        interests: v.get("interests").and_then(Value::as_array).into_iter().flatten()
            .filter_map(Value::as_str).map(|s| s.chars().take(32).collect()).take(12).collect(),
        friends_only: v.get("friends_only_fields").and_then(Value::as_array).into_iter().flatten()
            .filter_map(Value::as_str).map(str::to_owned).take(16).collect(),
        theme: v.get("profile_theme").and_then(|t| Some((hex(t, "primary")?, hex(t, "accent")?))),
        user_id,
    })
}

pub fn parse_mutuals(v: &Value) -> Mutuals {
    Mutuals {
        friends: v.get("friends").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|f| Some(MutualFriend {
                user_id: st(f, "user_id", 64)?,
                username: st(f, "username", 64)?,
                discriminator: f.get("discriminator").and_then(Value::as_u64).filter(|d| *d <= 9999).map(|d| d as u32),
                avatar_id: st(f, "avatar_url", 64),
            })).take(MUTUALS_CAP).collect(),
        servers: v.get("servers").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|s| Some((st(s, "server_id", 64)?, st(s, "name", 100)?))).take(MUTUALS_CAP).collect(),
    }
}

fn valid_user_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// ui-4: the store key of a person's last-seen profile card (`GET /auth/users/:id`, raw JSON): the member card
/// and the full profile paint from it at once (badges, level, Pro, banner id) and revalidate underneath.
pub fn profile_cache_key(user_id: &str) -> String { format!("profile_card:{user_id}") }

/// What never goes to disk from someone's card: bio and presence (desktop `profileCache.ts`: "bios and presence have
/// no business on disk"), and the volatile per-viewer flags. What stays is what paints the card's chrome at once:
/// name, discriminator, picture / banner ids, Pro, level, badges, theme and cosmetics.
const CARD_NOT_ON_DISK: [&str; 16] = [
    "bio", "status", "custom_status_text", "custom_status_emoji", "last_seen_at", "on_mobile", "time_zone", "links",
    "friends_since", "interests", "current_game", "high_fived_today", "high_five_again_at", "high_five_count", "chosen_status", "activity",
];

/// The card as stored: [`CARD_NOT_ON_DISK`] removed.
pub fn card_for_disk(v: &Value) -> Value {
    let mut out = v.clone();
    if let Some(o) = out.as_object_mut() { for k in CARD_NOT_ON_DISK { o.remove(k); } }
    out
}

/// A stored card is at most this big (a profile is ~1-3 KB; anything larger is not cached).
const PROFILE_CACHE_MAX: usize = 64 * 1024;

/// Parse a stored card; `None` for a missing, corrupt or mismatched one (never trusted over the server's).
pub fn parse_cached_card(user_id: &str, raw: &str) -> Option<(Profile, Value)> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let p = parse_profile(&v)?;
    (p.user_id == user_id).then_some((p, v))
}

impl Engine {
    pub async fn profile(&self, user_id: &str) -> Result<Profile> {
        Ok(self.profile_with_card(user_id).await?.0)
    }

    /// The profile AND its raw card in ONE request (the apps used to fetch `/auth/users/:id` twice per open: once
    /// here, once for the badges / high-five flags), stored for [`Engine::profile_cached`].
    pub async fn profile_with_card(&self, user_id: &str) -> Result<(Profile, Value)> {
        if !valid_user_id(user_id) {
            return Err(crate::SyncError::State("no such user".into()));
        }
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/auth/users/{user_id}"), None::<&()>, true).await?;
        let p = parse_profile(&v).ok_or_else(|| crate::SyncError::State("That profile couldn't be read.".into()))?;
        // The avatar id doubles as the picture cache key everywhere else.
        self.note_avatar(&p.user_id, &v);
        let raw = card_for_disk(&v).to_string();
        let _ = self.with_store(|s| {
            cl_store::repo::upsert_user(s.conn(), &p.user_id, Some(&p.username), None)?;
            if raw.len() <= PROFILE_CACHE_MAX { cl_store::repo::meta_set(s.conn(), &profile_cache_key(&p.user_id), &raw)?; }
            Ok::<_, cl_store::StoreError>(())
        });
        Ok((p, v))
    }

    /// The last card stored for [`user_id`] (stale-while-revalidate: show it, then call `profile_with_card`).
    pub fn profile_cached(&self, user_id: &str) -> Option<(Profile, Value)> {
        if !valid_user_id(user_id) { return None; }
        let raw = self.with_read(|s| cl_store::repo::meta_get(s.conn(), &profile_cache_key(user_id))).ok().flatten()?;
        parse_cached_card(user_id, &raw)
    }

    /// Friends you share and servers you are both in (never asked for your own profile).
    pub async fn mutuals(&self, user_id: &str) -> Result<Mutuals> {
        if !valid_user_id(user_id) || self.user_id().as_deref() == Some(user_id) {
            return Ok(Mutuals::default());
        }
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/users/{user_id}/mutuals"), None::<&()>, true).await?;
        Ok(parse_mutuals(&v))
    }
}

/// Desktop ReportModal's reasons (value, label).
pub const REPORT_TYPES: [(&str, &str); 6] = [
    ("csam", "Child sexual abuse material (CSAM)"),
    ("harassment", "Harassment or bullying"),
    ("violence", "Threats or incitement to violence"),
    ("spam", "Spam or unsolicited messages"),
    ("impersonation", "Impersonation"),
    ("other", "Other violation"),
];

impl Engine {
    /// File a report (POST /reports). Only what the reporter includes is sent: the reason, an
    /// optional description, and an optional excerpt the reporter pasted or chose from their
    /// own device (unverified text: this client does not frank messages yet).
    pub async fn report_user(&self, user_id: &str, report_type: &str, description: Option<&str>, snippet: Option<&str>) -> Result<ReportVerdict> {
        if !valid_user_id(user_id) || !REPORT_TYPES.iter().any(|(v, _)| *v == report_type) {
            return Err(crate::SyncError::State("Please select a reason for the report.".into()));
        }
        let mut body = serde_json::json!({ "reported_user_id": user_id, "report_type": report_type });
        if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
            body["description"] = d.chars().take(2_000).collect::<String>().into();
        }
        if let Some(t) = snippet.map(str::trim).filter(|t| !t.is_empty()) {
            body["content_snippet"] = t.chars().take(4_000).collect::<String>().into();
        }
        let res: Value = self.api.request(cl_net::reqwest::Method::POST, "/reports", Some(&body), true).await?;
        Ok(verdict_of(&res))
    }

    /// Desktop `uploadReportEvidence` for a picked screenshot: the image bytes ARE the body of
    /// `POST /reports/:id/evidence?kind=screenshot`. Only PNG / JPEG / WebP up to 8 MiB (checked
    /// by magic bytes, never by the declared type; the server re-checks and strips metadata).
    /// Never for a child-safety report (the caller does not offer it; the API refuses it too).
    /// A failure never undoes the report: it is just `false`.
    pub async fn report_attach_screenshot(&self, report_id: &str, bytes: Vec<u8>) -> bool {
        self.upload_evidence(report_id, "screenshot", bytes).await
    }

    /// The decrypted file of a VERIFIED attachment message, sent as `kind=attachment` (the API
    /// checks it against the hash the sender committed to).
    pub async fn report_attach_message_file(&self, report_id: &str, message_id: &str) -> bool {
        if self.report_file_state(message_id) != "ok" { return false; }
        match self.fetch_media(message_id).await {
            Ok(b) => self.upload_evidence(report_id, "attachment", b).await,
            Err(_) => false,
        }
    }

    async fn upload_evidence(&self, report_id: &str, kind: &str, bytes: Vec<u8>) -> bool {
        if !valid_user_id(report_id) || bytes.is_empty() || bytes.len() > REPORT_IMAGE_MAX_BYTES { return false; }
        let Some(mime) = sniff_report_image(&bytes) else { return false };
        let path = format!("/reports/{report_id}/evidence?kind={kind}");
        self.api.post_bytes::<Value>(&path, mime, bytes).await.is_ok()
    }

    /// What the reported message's file can do (desktop `reportedFileProblem`): "" = not an
    /// attachment message (or not verifiable), "ok" = the image can go with the report,
    /// "type" / "size" = it cannot (only name, type and size reach the team).
    pub fn report_file_state(&self, message_id: &str) -> &'static str {
        match self.franked_for(message_id) {
            Ok(f) if f["kind"].as_str() == Some("attachment") => file_problem(&f["attachment"]),
            _ => "",
        }
    }

    /// Desktop `buildFrankedReport`: check LOCALLY whether this message can go as a VERIFIED
    /// report. `Ok(preview)` = it will; `Err(why)` = it will be reported as unverified text
    /// (desktop `WHY_UNVERIFIED` wording).
    pub fn report_proof(&self, message_id: &str) -> std::result::Result<String, String> {
        match self.franked_for(message_id) {
            Ok(f) => Ok(match f["kind"].as_str() {
                Some("attachment") => format!("[Attachment: {}]", f["attachment"]["filename"].as_str().unwrap_or("file")),
                Some("klipy_gif") => "[GIF]".to_owned(),
                _ => f["text"].as_str().unwrap_or("").to_owned(),
            }),
            Err(r) => Err(why_unverified(&r).to_owned()),
        }
    }

    fn franked_for(&self, message_id: &str) -> std::result::Result<Value, cl_crypto::franking::ReportFailure> {
        use cl_crypto::franking::{build_franked_report, ReportFailure};
        let (m, stored) = self.with_read(|s| (repo::message(s.conn(), message_id).ok().flatten(), repo::franking(s.conn(), message_id).ok().flatten()));
        let m = m.ok_or(ReportFailure::NoContent)?;
        let content: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
        let stored: Option<Value> = stored.and_then(|j| serde_json::from_str(&j).ok());
        build_franked_report(&content, stored.as_ref(), m.author_user_id.as_deref())
    }

    /// File a report about one message (desktop ReportModal with `message`). A verifiable
    /// message goes as `franked_message` and the typed excerpt is dropped (not trusted); an API
    /// that predates franking answers 400 and the plain excerpt report is filed instead.
    /// Returns the API's verdict: `verified` / `unverified` / `none`, plus its reason.
    pub async fn report_message(&self, user_id: &str, report_type: &str, description: Option<&str>, message_id: &str, snippet: Option<&str>) -> Result<ReportVerdict> {
        if !valid_user_id(user_id) || !REPORT_TYPES.iter().any(|(v, _)| *v == report_type) {
            return Err(crate::SyncError::State("Please select a reason for the report.".into()));
        }
        let franked = self.franked_for(message_id).ok();
        let mut body = serde_json::json!({ "reported_user_id": user_id, "report_type": report_type });
        if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
            body["description"] = d.chars().take(2_000).collect::<String>().into();
        }
        let plain_snippet = snippet.map(str::trim).filter(|t| !t.is_empty()).map(|t| t.chars().take(4_000).collect::<String>());
        let post = |b: &Value| {
            let b = b.clone();
            async move { self.api.request::<Value>(cl_net::reqwest::Method::POST, "/reports", Some(&b), true).await }
        };
        let res = if let Some(f) = franked {
            let mut with = body.clone();
            with["franked_message"] = f;
            match post(&with).await {
                Ok(r) => r,
                Err(e) if e.status() == Some(400) => {
                    if let Some(t) = &plain_snippet { body["content_snippet"] = t.clone().into(); }
                    post(&body).await?
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            if let Some(t) = &plain_snippet { body["content_snippet"] = t.clone().into(); }
            post(&body).await?
        };
        Ok(verdict_of(&res))
    }
}

fn verdict_of(res: &Value) -> ReportVerdict {
    ReportVerdict {
        evidence: res.get("evidence").and_then(Value::as_str).unwrap_or("none").to_owned(),
        reason: res.get("evidence_reason").and_then(Value::as_str).map(str::to_owned),
        report_id: res.get("id").and_then(Value::as_str).filter(|i| valid_user_id(i)).map(str::to_owned),
    }
}

#[derive(Debug, Clone)]
pub struct ReportVerdict {
    pub evidence: String,
    pub reason: Option<String>,
    /// The filed report's id (evidence uploads go to it afterwards).
    pub report_id: Option<String>,
}

/// Desktop `reportEvidenceFiles`: at most 4 images per report, each up to 8 MiB, PNG/JPEG/WebP.
pub const REPORT_IMAGE_MAX_COUNT: usize = 4;
pub const REPORT_IMAGE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// The image type from the file's first bytes (desktop `sniffReportImageType`), or None.
pub fn sniff_report_image(head: &[u8]) -> Option<&'static str> {
    if head.len() >= 8 && head[..8] == [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] { return Some("image/png"); }
    if head.len() >= 3 && head[..3] == [0xff, 0xd8, 0xff] { return Some("image/jpeg"); }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" { return Some("image/webp"); }
    None
}

/// Desktop `reportedFileProblem`, decided from the details the sender committed to.
fn file_problem(file: &Value) -> &'static str {
    let mime = file["mime"].as_str().unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
    if !["image/png", "image/jpeg", "image/webp"].contains(&mime.as_str()) { return "type"; }
    if file["byte_size"].as_u64().is_some_and(|n| n as usize > REPORT_IMAGE_MAX_BYTES) { return "size"; }
    "ok"
}

/// Desktop ReportModal `WHY_UNVERIFIED`.
fn why_unverified(r: &cl_crypto::franking::ReportFailure) -> &'static str {
    use cl_crypto::franking::ReportFailure::*;
    match r {
        NoFranking => "This message was sent before messages could be verified (or from an older version of the app), so it will be reported as text you provide, marked unverified.",
        ContentChanged => "This message was edited after it was received without a verifiable copy of the edit, so it will be reported as text you provide, marked unverified.",
        NoContent => "This message has no text to verify, so it will be reported as text you provide, marked unverified.",
        SenderMismatch => "This message could not be tied to the account you are reporting, so it will be reported as unverified.",
        Malformed => "This message could not be verified, so it will be reported as text you provide, marked unverified.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cached_card_round_trips_and_rejects_mismatch() {
        let v = json!({"user_id": "u-1", "username": "bee", "is_pro": true, "level": 7, "badges": [{"id": "bug", "label": "Bug hunter"}]});
        let raw = v.to_string();
        let (p, back) = parse_cached_card("u-1", &raw).expect("parses");
        assert_eq!(p.username, "bee");
        assert_eq!(back, v);
        // Another person's card under this key, a corrupt or an id-less blob: never trusted.
        assert!(parse_cached_card("u-2", &raw).is_none());
        assert!(parse_cached_card("u-1", "{not json").is_none());
        assert!(parse_cached_card("u-1", "{\"username\":\"x\"}").is_none());
        assert_eq!(profile_cache_key("u-1"), "profile_card:u-1");
        // Bio and presence never reach the disk; the badge chrome does.
        let full = json!({"user_id": "u-1", "username": "bee", "bio": "hi", "status": "online", "last_seen_at": "x", "custom_status_text": "afk", "level": 7, "badges": [{"label": "Bug hunter"}]});
        let disk = card_for_disk(&full);
        for k in ["bio", "status", "last_seen_at", "custom_status_text"] { assert!(disk.get(k).is_none(), "{k} stored"); }
        let (p, _) = parse_cached_card("u-1", &disk.to_string()).unwrap();
        assert_eq!((p.level, p.badges.clone(), p.bio.clone()), (Some(7), vec!["Bug hunter".to_string()], None));
    }

    #[test]
    fn evidence_images_are_sniffed_by_magic_bytes() {
        assert_eq!(sniff_report_image(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0]), Some("image/png"));
        assert_eq!(sniff_report_image(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(sniff_report_image(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_report_image(b"GIF89a......"), None); // a GIF is not accepted
        assert_eq!(sniff_report_image(b"RIFF\x10\0\0\0WAVEfmt "), None);
        assert_eq!(sniff_report_image(&[0x89, 0x50]), None);
        assert_eq!(sniff_report_image(&[]), None);
    }

    #[test]
    fn a_reported_file_is_sendable_only_when_an_image_within_8_mib() {
        assert_eq!(file_problem(&json!({ "mime": "image/png", "byte_size": 10 })), "ok");
        assert_eq!(file_problem(&json!({ "mime": "IMAGE/JPEG; charset=x", "byte_size": 8 * 1024 * 1024 })), "ok");
        assert_eq!(file_problem(&json!({ "mime": "image/webp", "byte_size": 8 * 1024 * 1024 + 1 })), "size");
        assert_eq!(file_problem(&json!({ "mime": "video/mp4", "byte_size": 1 })), "type");
        assert_eq!(file_problem(&json!({ "mime": "image/gif" })), "type");
        assert_eq!(file_problem(&json!({})), "type");
    }

    #[test]
    fn the_verdict_carries_the_report_id_only_when_it_is_an_id() {
        let v = verdict_of(&json!({ "id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", "evidence": "verified" }));
        assert_eq!(v.report_id.as_deref(), Some("0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"));
        assert_eq!(v.evidence, "verified");
        assert_eq!(verdict_of(&json!({ "id": "../../x?kind=y" })).report_id, None);
        assert_eq!(verdict_of(&json!({})).evidence, "none");
    }

    #[test]
    fn hostile_fields_are_dropped() {
        let p = parse_profile(&json!({
            "user_id": "u1", "username": "ada", "discriminator": 12345, "status": "hacked",
            "badges": [{"label": "Founder"}, {"nope": 1}], "links": [{"platform": "github", "handle": "ada"}, {"platform": "x"}],
            "profile_theme": {"primary": "#112233", "accent": "javascript:"}, "bio": "  hi  "
        })).unwrap();
        assert_eq!(p.discriminator, None);
        assert_eq!(p.status, "");
        assert_eq!(p.badges, vec!["Founder"]);
        assert_eq!(p.links, vec![("github".to_owned(), "ada".to_owned())]);
        assert_eq!(p.theme, None);
        assert_eq!(p.bio.as_deref(), Some("hi"));
        assert!(parse_profile(&json!({"username": "no id"})).is_none());
        let m = parse_mutuals(&json!({"friends": [{"user_id": "a", "username": "A"}, {"user_id": 3}], "servers": [{"server_id": "s", "name": "S"}]}));
        assert_eq!(m.friends.len(), 1);
        assert_eq!(m.servers.len(), 1);
    }

    #[test]
    fn mutual_friends_carry_a_bounded_tag_and_the_api_cap() {
        let m = parse_mutuals(&json!({"friends": [
            {"user_id": "a", "username": "Ada", "discriminator": 42, "avatar_url": "att1"},
            {"user_id": "b", "username": "Bo", "discriminator": 10000},
            {"user_id": "c", "username": "Cy", "discriminator": "7"},
        ]}));
        assert_eq!(m.friends[0], MutualFriend { user_id: "a".into(), username: "Ada".into(), discriminator: Some(42), avatar_id: Some("att1".into()) });
        assert_eq!(m.friends[1].discriminator, None);
        assert_eq!(m.friends[2].discriminator, None);
        let many: Vec<Value> = (0..150).map(|i| json!({"server_id": format!("s{i}"), "name": format!("S{i}")})).collect();
        assert_eq!(parse_mutuals(&json!({"servers": many})).servers.len(), MUTUALS_CAP);
        // Garbage at the top level is "nothing in common", never an error.
        let e = parse_mutuals(&json!("nope"));
        assert!(e.friends.is_empty() && e.servers.is_empty());
    }
}
