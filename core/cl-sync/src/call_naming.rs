//! Calls-channel "Call names" policy: port of `packages/shared/call-naming.ts` (validation,
//! normalisation, base-name rendering) plus the settings form's glue (`utils/callNaming.ts`).
//! The API is the authority for the stored name; this only powers the editor form + preview.
use serde_json::{json, Value};

pub const MAX_LEN: usize = 60;
const STYLES: [&str; 4] = ["host", "numbered", "fixed", "template"];

#[derive(Clone, Debug, PartialEq)]
pub struct CallNaming {
    pub style: String,
    pub fixed_name: Option<String>,
    pub template: Option<String>,
    /// `game: 'replace'` (true) or `'off'` (false).
    pub game_replace: bool,
    pub starter_can_rename: bool,
    pub locked: bool,
}

impl Default for CallNaming {
    fn default() -> Self { CallNaming { style: "host".into(), fixed_name: None, template: None, game_replace: true, starter_can_rename: true, locked: false } }
}

fn plain_chars(s: &str) -> bool { s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '_' | '.')) }

pub fn fixed_name_error(name: &str) -> Option<String> {
    let t = name.trim();
    let n = t.chars().count();
    if n < 1 { return Some("Enter a name, or leave it empty to use the channel name".into()); }
    if n > MAX_LEN { return Some(format!("Keep it to {MAX_LEN} characters")); }
    if !plain_chars(t) { return Some("Use letters, numbers, spaces and ' - _ . only".into()); }
    None
}

pub fn template_error(template: &str) -> Option<String> {
    let t = template.trim();
    let n = t.chars().count();
    if n < 1 { return Some("Enter a template".into()); }
    if n > MAX_LEN { return Some(format!("Keep it to {MAX_LEN} characters")); }
    let mut literal = String::new();
    let mut rest = t;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        // `{[^{}]*}` — the next `}` must come before any other `{`.
        match (after.find('}'), after.find('{')) {
            (Some(close), next) if next.map_or(true, |nx| close < nx) => {
                literal.push_str(&rest[..open]);
                let tok = &after[..close];
                if !matches!(tok, "host" | "channel" | "n") { return Some(format!("Unknown placeholder {{{tok}}} — use {{host}}, {{channel}} or {{n}}")); }
                rest = &after[close + 1..];
            }
            _ => { literal.push_str(&rest[..=open]); rest = after; }
        }
    }
    literal.push_str(rest);
    if literal.contains('{') || literal.contains('}') { return Some("Every { needs a matching } around {host}, {channel} or {n}".into()); }
    if !plain_chars(&literal) { return Some("Use letters, numbers, spaces and ' - _ . only (plus placeholders)".into()); }
    None
}

/// Lenient read of a stored/received value (never fails).
pub fn normalize(raw: Option<&Value>) -> CallNaming {
    let mut out = CallNaming::default();
    let Some(o) = raw.and_then(Value::as_object) else { return out };
    if let Some(s) = o.get("style").and_then(Value::as_str).filter(|s| STYLES.contains(s)) { out.style = s.into(); }
    if let Some(g) = o.get("game").and_then(Value::as_str) { match g { "replace" => out.game_replace = true, "off" => out.game_replace = false, _ => {} } }
    if let Some(b) = o.get("starter_can_rename").and_then(Value::as_bool) { out.starter_can_rename = b; }
    if let Some(b) = o.get("locked").and_then(Value::as_bool) { out.locked = b; }
    if let Some(s) = o.get("fixed_name").and_then(Value::as_str).filter(|s| fixed_name_error(s).is_none()) { out.fixed_name = Some(s.trim().into()); }
    if let Some(s) = o.get("template").and_then(Value::as_str).filter(|s| template_error(s).is_none()) { out.template = Some(s.trim().into()); }
    if out.style == "template" && out.template.is_none() { out.style = "host".into(); }
    out
}

/// Empty box = "not set"; a half-typed value for an unselected style is dropped, not blocking.
fn prune(d: &CallNaming) -> CallNaming {
    let mut w = d.clone();
    w.fixed_name = d.fixed_name.clone().filter(|s| !s.trim().is_empty());
    w.template = d.template.clone().filter(|s| !s.trim().is_empty());
    if d.style != "template" && w.template.as_deref().map_or(false, |t| template_error(t).is_some()) { w.template = None; }
    if d.style != "fixed" && w.fixed_name.as_deref().map_or(false, |t| fixed_name_error(t).is_some()) { w.fixed_name = None; }
    w
}

/// Error to show under the form, `None` = savable.
pub fn form_error(d: &CallNaming) -> Option<String> {
    let w = prune(d);
    if let Some(f) = w.fixed_name.as_deref() { if let Some(e) = fixed_name_error(f) { return Some(format!("Fixed name: {e}")); } }
    if let Some(t) = w.template.as_deref() { if let Some(e) = template_error(t) { return Some(format!("Template: {e}")); } }
    if w.style == "template" && w.template.is_none() { return Some("Template: Enter a template".into()); }
    None
}

/// The wire value a save sends (whole setting, trimmed).
pub fn payload(d: &CallNaming) -> Value {
    let w = prune(d);
    json!({
        "style": w.style,
        "fixed_name": w.fixed_name.map(|s| s.trim().to_owned()),
        "template": w.template.map(|s| s.trim().to_owned()),
        "game": if w.game_replace { "replace" } else { "off" },
        "starter_can_rename": w.starter_can_rename,
        "locked": w.locked,
    })
}

pub fn equal(a: &CallNaming, b: &CallNaming) -> bool {
    let (x, y) = (prune(a), prune(b));
    x.style == y.style && x.game_replace == y.game_replace && x.locked == y.locked && x.starter_can_rename == y.starter_can_rename
        && x.fixed_name.as_deref().unwrap_or("").trim() == y.fixed_name.as_deref().unwrap_or("").trim()
        && x.template.as_deref().unwrap_or("").trim() == y.template.as_deref().unwrap_or("").trim()
}

pub fn is_default(s: &CallNaming) -> bool { equal(s, &CallNaming::default()) && s.fixed_name.is_none() && s.template.is_none() }

fn clean(s: &str) -> String {
    let kept: String = s.chars().filter(|c| !c.is_control() && !matches!(*c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2028 | 0x2029 | 0xFEFF)).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn clip(s: &str) -> String {
    let n = s.chars().count();
    if n <= MAX_LEN { s.to_owned() } else { s.chars().take(MAX_LEN).collect::<String>().trim_end().to_owned() }
}
fn fill(template: &str, host: &str, channel: &str, n: usize) -> String {
    let s = template.replace("{host}", &clean(host)).replace("{channel}", &clean(channel)).replace("{n}", &n.to_string());
    clip(&clean(&s))
}

/// The name a new call starts with (`renderBaseCallName`).
pub fn render_base(s: &CallNaming, host: &str, channel: &str, taken: &[String]) -> String {
    let legacy = format!("{host}'s Call");
    let template = match s.style.as_str() {
        "fixed" => { let r = clip(&clean(s.fixed_name.as_deref().unwrap_or(channel))); return if r.is_empty() { legacy } else { r }; }
        "numbered" => "{channel} {n}".to_owned(),
        "template" => s.template.clone().unwrap_or_else(|| "{host}'s Call".into()),
        _ => return legacy,
    };
    let taken: std::collections::HashSet<String> = taken.iter().map(|n| n.to_lowercase()).collect();
    let mut name = fill(&template, host, channel, 1);
    if template.contains("{n}") {
        for n in 1..=taken.len() + 1 { name = fill(&template, host, channel, n); if !taken.contains(&name.to_lowercase()) { break; } }
    }
    if name.is_empty() { legacy } else { name }
}

/// "Example: Alex's Call → Elden Ring while playing Elden Ring" pieces: (start, while_playing).
pub fn preview(draft: &CallNaming, host: &str, channel: &str, game: &str) -> (String, Option<String>) {
    let s = normalize(Some(&payload(draft)));
    let channel = if channel.trim().is_empty() { "General" } else { channel.trim() };
    let start = render_base(&s, host, channel, &[]);
    let playing = if s.locked || !s.game_replace { start.clone() } else { game.to_owned() };
    let w = if playing == start { None } else { Some(playing) };
    (start, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_normalize() {
        assert_eq!(normalize(None), CallNaming::default());
        let n = normalize(Some(&json!({"style": "template", "template": "{bad}", "locked": true})));
        assert_eq!(n.style, "host"); assert!(n.locked);
        let n = normalize(Some(&json!({"style": "numbered", "game": "off", "starter_can_rename": false})));
        assert_eq!(n.style, "numbered"); assert!(!n.game_replace); assert!(!n.starter_can_rename);
    }

    #[test]
    fn template_validation() {
        assert!(template_error("{channel} {n}").is_none());
        assert_eq!(template_error("{nope}").unwrap(), "Unknown placeholder {nope} — use {host}, {channel} or {n}");
        assert!(template_error("a { b").unwrap().starts_with("Every {"));
        assert!(template_error("emoji 😀").unwrap().starts_with("Use letters"));
        assert_eq!(template_error("  ").unwrap(), "Enter a template");
        assert!(template_error(&"a".repeat(61)).unwrap().starts_with("Keep it"));
    }

    #[test]
    fn form_error_rules() {
        let mut d = CallNaming { style: "template".into(), ..Default::default() };
        assert_eq!(form_error(&d).unwrap(), "Template: Enter a template");
        d.template = Some("{host} room".into());
        assert!(form_error(&d).is_none());
        // a half-typed template in an unselected style does not block
        let d = CallNaming { style: "host".into(), template: Some("{bad".into()), ..Default::default() };
        assert!(form_error(&d).is_none());
        assert_eq!(payload(&d)["template"], Value::Null);
        let d = CallNaming { style: "fixed".into(), fixed_name: Some("bad!".into()), ..Default::default() };
        assert!(form_error(&d).unwrap().starts_with("Fixed name:"));
    }

    #[test]
    fn base_names_and_preview() {
        let host = CallNaming::default();
        assert_eq!(render_base(&host, "Alex", "Lounge", &[]), "Alex's Call");
        let num = CallNaming { style: "numbered".into(), ..Default::default() };
        assert_eq!(render_base(&num, "Alex", "Lounge", &["lounge 1".into()]), "Lounge 2");
        let fixed = CallNaming { style: "fixed".into(), ..Default::default() };
        assert_eq!(render_base(&fixed, "Alex", "Lounge", &[]), "Lounge");
        assert_eq!(preview(&host, "Alex", "Lounge", "Elden Ring"), ("Alex's Call".into(), Some("Elden Ring".into())));
        let locked = CallNaming { locked: true, ..Default::default() };
        assert_eq!(preview(&locked, "Alex", "", "Elden Ring").1, None);
        assert!(is_default(&CallNaming::default()));
        assert!(!is_default(&locked));
    }
}
