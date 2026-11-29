//! Desktop `utils/formatting/linkSafety.ts`: does a masked link's LABEL name a different site
//! than it opens? Hosts are compared after URL parsing (IDNA → punycode), so a Cyrillic look-alike
//! label no longer matches the Latin destination.

use std::sync::OnceLock;

const WORD_MAX: usize = 256;

fn word_host_re() -> &'static regex::Regex {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r#"^[("'<]*(?:[hH][tT][tT][pP][sS]?://)?((?:[\p{L}\p{N}][\p{L}\p{N}-]*\.)+\p{L}{2,63})(?:[/:?#](?s:.)*)?[)"'>.,!?]*$"#).unwrap())
}

fn normalise_host(host: &str) -> Option<String> {
    let u = url::Url::parse(&format!("https://{host}")).ok()?;
    let h = u.host_str()?.to_lowercase();
    Some(h.strip_prefix("www.").map(str::to_owned).unwrap_or(h))
}

/// The first host a label names, normalised, or None.
pub fn host_named_by(label: &str) -> Option<String> {
    for word in label.split(|c: char| (c as u32) <= 0xffff && super::markdown::js_space(c as u16)) {
        if word.is_empty() || word.encode_utf16().count() > WORD_MAX { continue; }
        if let Some(m) = word_host_re().captures(word) {
            return normalise_host(&m[1]);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedLinkCheck {
    /// Destination host as the browser will see it ('' when unparseable).
    pub target_host: String,
    pub label_host: Option<String>,
    pub deceptive: bool,
    pub punycode: bool,
}

pub fn masked_link_check(label: &str, url: &str) -> MaskedLinkCheck {
    let target_host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default();
    let target = target_host.strip_prefix("www.").unwrap_or(&target_host).to_owned();
    let label_host = host_named_by(label);
    let deceptive = label_host.as_ref().is_some_and(|l| !(target == *l || target.ends_with(&format!(".{l}"))));
    let punycode = target_host.split('.').any(|p| p.starts_with("xn--"));
    MaskedLinkCheck { deceptive: deceptive || target_host.is_empty(), target_host, label_host, punycode }
}
