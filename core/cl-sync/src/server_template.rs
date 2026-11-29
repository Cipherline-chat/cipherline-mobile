//! "Import from a Discord template" (desktop `DiscordTemplateImport.tsx` + `utils/discordTemplate.ts`
//! + `useServers.previewDiscordTemplate/importDiscordTemplate`). The API fetches and maps the
//! template — this device never contacts discord.com — and builds the whole server in one
//! transaction; the client only previews it, picks the name (and, afterwards, an icon) and then runs
//! the normal post-create path (layout, mint every text channel's first key in the background).
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::server_life::{api_message, check_server_name};
use crate::{Result, SyncError};

// ── link check (UX mirror of the API's parseTemplateLink) ─────────────────────────────

fn code_ok(s: &str) -> bool { (2..=32).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()) }

/// True when `input` looks like something the API will accept: a bare code, `discord.new/CODE`,
/// or `discord.com/template/CODE` (https only, no credentials or port). The API re-checks.
pub fn looks_like_template_link(input: &str) -> bool {
    let raw = input.trim();
    if raw.is_empty() || raw.len() > 200 { return false; }
    if code_ok(raw) { return true; }
    let rest = if let Some(i) = raw.find(':') {
        // A scheme: only https is allowed.
        if raw[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) && !raw[..i].is_empty() {
            match raw.get(..8) { Some(p) if p.eq_ignore_ascii_case("https://") => &raw[8..], _ => return false }
        } else { raw }
    } else { raw };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.contains(['@', ':']) { return false; }
    let host = host.to_ascii_lowercase();
    let seg: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if host == "discord.new" && seg.len() == 1 { return code_ok(seg[0]); }
    if (host == "discord.com" || host == "www.discord.com") && seg.len() == 2 && seg[0] == "template" { return code_ok(seg[1]); }
    false
}

/// A user-facing message for a failed preview / import (desktop `templateErrorMessage`).
pub fn template_error_message(status: Option<u16>, code: Option<&str>, message: &str) -> String {
    match code {
        Some("INVALID_TEMPLATE_LINK") => return "That doesn’t look like a Discord template link. It should look like discord.new/abc123.".into(),
        Some("TEMPLATE_NOT_FOUND") => return "That template doesn’t exist or was deleted. Check the link and try again.".into(),
        Some("DISCORD_UNREACHABLE") => return "Couldn’t reach Discord. Try again in a moment.".into(),
        Some("TEMPLATE_UNREADABLE") => return "Discord sent back a template we couldn’t read.".into(),
        Some("DISCORD_BUSY") => return "Discord is busy right now. Try again in a minute.".into(),
        _ => {}
    }
    match status {
        Some(429) => "Too many tries. Wait a minute, then try again.".into(),
        Some(400) => if message.is_empty() { "Something about that request wasn’t valid.".into() } else { message.to_owned() },
        None => "Couldn’t reach Cipherline. Check your connection and try again.".into(),
        Some(_) => "Something went wrong. Try again.".into(),
    }
}

fn net_copy(e: &cl_net::api::NetError) -> String {
    match e {
        cl_net::api::NetError::Api { status, message, code, .. } => template_error_message(Some(*status), code.as_deref(), message),
        _ => { let _ = api_message(e); template_error_message(None, None, "") }
    }
}

// ── the preview ───────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PreviewChannel { pub name: String, pub private: bool, pub system: bool, pub topic: String }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PreviewGroup {
    /// Empty = uncategorized.
    pub category: String,
    pub private: bool,
    pub channels: Vec<PreviewChannel>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PreviewRole { pub name: String, /// `#rrggbb`, empty = none
    pub color: String }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TemplatePreview {
    pub code: String,
    pub template_name: String,
    pub server_name: String,
    pub text: Vec<PreviewGroup>,
    pub calls: Vec<PreviewGroup>,
    pub roles: Vec<PreviewRole>,
    pub channel_count: u32,
    pub role_count: u32,
    pub warnings: Vec<String>,
    /// `(item, reason)` — what won't be imported.
    pub skipped: Vec<(String, String)>,
}

fn s(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned() }
fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] { v.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) }
fn pos(v: &Value) -> i64 { v.get("position").and_then(Value::as_i64).unwrap_or(0) }

/// `#rrggbb` for a role colour, or empty for "no colour" (-1 / 0).
pub fn role_color_css(color: i64) -> String {
    if color <= 0 || color > 0xff_ffff { String::new() } else { format!("#{color:06x}") }
}

/// Desktop `buildPreviewTree`: one list per panel (text sidebar / Calls), uncategorized first
/// (dropped when empty), then categories (empty ones kept), all by position.
fn tree(bp: &Value, kind: &str) -> Vec<PreviewGroup> {
    let sys = bp.get("server").and_then(|x| x.get("system_channel_ref")).and_then(Value::as_str).unwrap_or("");
    let chan = |c: &Value| PreviewChannel { name: s(c, "name"), private: c.get("private").and_then(Value::as_bool).unwrap_or(false), system: !sys.is_empty() && s(c, "ref") == sys, topic: s(c, "topic") };
    let mut out = Vec::new();
    let mut loose: Vec<&Value> = arr(bp, "channels").iter().filter(|c| s(c, "kind") == kind && c.get("category_ref").is_none_or(Value::is_null)).collect();
    loose.sort_by_key(|c| pos(c));
    if !loose.is_empty() { out.push(PreviewGroup { category: String::new(), private: false, channels: loose.into_iter().map(chan).collect() }); }
    let mut cats: Vec<&Value> = arr(bp, "categories").iter().filter(|c| s(c, "kind") == kind).collect();
    cats.sort_by_key(|c| pos(c));
    for cat in cats {
        let r = s(cat, "ref");
        let mut chans: Vec<&Value> = arr(bp, "channels").iter().filter(|c| s(c, "category_ref") == r).collect();
        chans.sort_by_key(|c| pos(c));
        out.push(PreviewGroup { category: s(cat, "name"), private: cat.get("private").and_then(Value::as_bool).unwrap_or(false), channels: chans.into_iter().map(chan).collect() });
    }
    out
}

pub fn parse_preview(v: &Value) -> Option<TemplatePreview> {
    let bp = v.get("blueprint")?;
    let mut roles: Vec<&Value> = arr(bp, "roles").iter().collect();
    roles.sort_by_key(|r| std::cmp::Reverse(pos(r)));
    Some(TemplatePreview {
        code: s(v, "code"),
        template_name: v.get("template").map(|t| s(t, "name")).unwrap_or_default(),
        server_name: bp.get("server").map(|x| s(x, "name")).unwrap_or_default().chars().take(50).collect(),
        text: tree(bp, "text"),
        calls: tree(bp, "huddle"),
        roles: roles.into_iter().map(|r| PreviewRole { name: s(r, "name"), color: role_color_css(r.get("color").and_then(Value::as_i64).unwrap_or(0)) }).collect(),
        channel_count: arr(bp, "channels").len() as u32,
        role_count: arr(bp, "roles").len() as u32,
        warnings: arr(bp, "warnings").iter().filter_map(|w| w.as_str().map(str::to_owned)).collect(),
        skipped: arr(bp, "skipped").iter().map(|x| (s(x, "item"), s(x, "reason"))).collect(),
    })
}

impl Engine {
    /// `POST /server-templates/discord/preview {link}`.
    pub async fn preview_discord_template(&self, link: &str) -> Result<TemplatePreview> {
        let link = link.trim();
        if !looks_like_template_link(link) { return Err(SyncError::State("Paste a Discord template link, like discord.new/abc123.".into())); }
        let v: Value = self.api.request(Method::POST, "/server-templates/discord/preview", Some(&json!({ "link": link })), true).await
            .map_err(|e| SyncError::State(net_copy(&e)))?;
        parse_preview(&v).ok_or_else(|| SyncError::State("Discord sent back a template we couldn’t read.".into()))
    }

    /// `POST /server-templates/discord/import {code, name}` — one server-side transaction builds the
    /// whole server — then the normal post-create path: refresh the list and layout, mint the FIRST
    /// text channel's key now (so the server opens ready) and every other one in the background
    /// (a template can carry dozens; each mint is idempotent and anything left is picked up by the
    /// normal open / repair paths). Returns the new server's id.
    pub async fn import_discord_template(&self, code: &str, name: &str) -> Result<String> {
        let name = check_server_name(name).map_err(SyncError::State)?;
        if !code_ok(code) { return Err(SyncError::State("That doesn’t look like a Discord template link. It should look like discord.new/abc123.".into())); }
        let v: Value = self.api.request(Method::POST, "/server-templates/discord/import", Some(&json!({ "code": code, "name": name })), true).await
            .map_err(|e| SyncError::State(net_copy(&e)))?;
        let sid = v.get("server_id").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| SyncError::State("Failed to create server".into()))?;
        let _ = self.refresh_servers().await;
        if let Ok(layout) = self.refresh_server_layout(&sid).await {
            if let Some(first) = layout.channels.iter().find(|c| c.kind == "text") { let _ = self.mint_first_channel_key(&sid, &first.channel_id).await; }
        }
        Ok(sid)
    }

    /// The background half of the post-import path: mint every still-unkeyed text channel's first key
    /// (idempotent; one at a time so a 100-channel template doesn't stampede the API), then ask for
    /// any key another member holds. Best effort, never an error.
    pub async fn mint_template_channel_keys(&self, server_id: &str) {
        let chans: Vec<String> = self.server_layout(server_id).map(|l| l.channels.into_iter().filter(|c| c.kind == "text").map(|c| c.channel_id).collect()).unwrap_or_default();
        for c in chans { let _ = self.mint_first_channel_key(server_id, &c).await; }
        let _ = self.pull_channel_keys(server_id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_check_accepts_the_three_shapes_and_rejects_the_rest() {
        for ok in ["abc123", "discord.new/abc123", "https://discord.new/abc123", "https://discord.new/abc123?x=1", "discord.com/template/AbC123", "https://www.discord.com/template/AbC123/"] {
            assert!(looks_like_template_link(ok), "{ok}");
        }
        for bad in ["", "a", "http://discord.new/abc123", "https://evil.example/abc123", "https://discord.new:8080/abc123", "https://user:pw@discord.new/abc123", "https://discord.new/abc/def", "ftp://discord.new/abc123", "discord.com/abc123", "has space", &"x".repeat(201)] {
            assert!(!looks_like_template_link(bad), "{bad}");
        }
    }

    #[test]
    fn error_copy_by_code_then_status() {
        assert!(template_error_message(Some(404), Some("TEMPLATE_NOT_FOUND"), "x").starts_with("That template doesn’t exist"));
        assert_eq!(template_error_message(Some(429), None, ""), "Too many tries. Wait a minute, then try again.");
        assert_eq!(template_error_message(Some(400), None, "name bad"), "name bad");
        assert_eq!(template_error_message(Some(500), None, ""), "Something went wrong. Try again.");
        assert!(template_error_message(None, None, "").starts_with("Couldn’t reach Cipherline"));
    }

    #[test]
    fn preview_tree_orders_by_position_and_marks_private_and_system() {
        let v = json!({"code": "abc", "template": {"name": "Gaming"}, "blueprint": {
            "server": {"name": "Gaming Hub", "system_channel_ref": "c:2"},
            "roles": [{"ref": "r:1", "name": "Mod", "color": 0xff0000, "position": 2}, {"ref": "r:2", "name": "Fan", "color": 0, "position": 1}],
            "categories": [{"ref": "k:1", "name": "Staff", "kind": "text", "position": 1, "private": true}, {"ref": "k:2", "name": "Voice", "kind": "huddle", "position": 0}],
            "channels": [
                {"ref": "c:1", "name": "rules", "kind": "text", "position": 1, "category_ref": null, "private": false},
                {"ref": "c:2", "name": "welcome", "kind": "text", "position": 0, "category_ref": null},
                {"ref": "c:3", "name": "mods", "kind": "text", "position": 0, "category_ref": "k:1", "private": true},
                {"ref": "c:4", "name": "General", "kind": "huddle", "position": 0, "category_ref": "k:2"}],
            "skipped": [{"item": "Stage channel", "reason": "Not supported"}], "warnings": ["w"]}});
        let p = parse_preview(&v).unwrap();
        assert_eq!((p.channel_count, p.role_count), (4, 2));
        assert_eq!(p.text[0].channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["welcome", "rules"]);
        assert!(p.text[0].channels[0].system);
        assert_eq!((p.text[1].category.as_str(), p.text[1].private), ("Staff", true));
        assert!(p.text[1].channels[0].private);
        assert_eq!(p.calls.len(), 1);
        assert_eq!(p.calls[0].category, "Voice");
        assert_eq!(p.roles[0], PreviewRole { name: "Mod".into(), color: "#ff0000".into() });
        assert_eq!(p.roles[1].color, "");
        assert_eq!(p.skipped, vec![("Stage channel".to_string(), "Not supported".to_string())]);
        assert_eq!(p.server_name, "Gaming Hub");
    }
}
