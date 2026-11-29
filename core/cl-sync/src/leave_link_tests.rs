//! The leaving-Cipherline port checked against vectors generated from the desktop TypeScript itself
//! (test-vectors/link-warning.gen.mjs over external-link-warning @ 67714422e).

use super::*;
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../../test-vectors/link-warning.json")).unwrap()
}

#[test]
fn host_display_matches_desktop() {
    let v = vectors();
    let list = v["display"].as_array().unwrap();
    assert!(list.len() > 60);
    for c in list {
        let h = c["host"].as_str().unwrap();
        assert_eq!(host_display(h).to_json(), c["out"], "host_display({h})");
    }
}

#[test]
fn registrable_domain_matches_desktop() {
    let v = vectors();
    for c in v["registrable"].as_array().unwrap() {
        let h = c["host"].as_str().unwrap();
        let r = registrable_domain(h);
        let got = serde_json::json!({ "domain": r.domain, "trustable": r.trustable, "exactOnly": r.exact_only });
        assert_eq!(got, c["out"], "registrable_domain({h})");
    }
}

#[test]
fn trusted_entries_cover_and_validate_like_desktop() {
    let v = vectors();
    for c in v["covers"].as_array().unwrap() {
        let (e, h) = (c["entry"].as_str().unwrap(), c["host"].as_str().unwrap());
        assert_eq!(entry_covers_host(e, h), c["out"].as_bool().unwrap(), "entry_covers_host({e}, {h})");
    }
    for c in v["valid_entries"].as_array().unwrap() {
        let e = c["entry"].as_str().unwrap();
        assert_eq!(is_valid_trusted_entry(e), c["out"].as_bool().unwrap(), "is_valid_trusted_entry({e:?})");
    }
}

#[test]
fn describe_external_link_matches_desktop() {
    let v = vectors();
    let list = v["describe"].as_array().unwrap();
    assert!(list.len() > 80);
    for c in list {
        let url = c["url"].as_str().unwrap();
        let label = c["label"].as_str();
        let trusted: Vec<String> = c["trusted"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_owned()).collect();
        let m = describe_external_link(url, label, &trusted).unwrap_or_else(|| panic!("no model for {url}"));
        assert_eq!(m.to_json(), c["out"], "describe({url}, {label:?}, {trusted:?})");
    }
}

#[test]
fn trusted_search_matches_desktop() {
    let v = vectors();
    let rows: Vec<String> = v["filter_rows"].as_array().unwrap().iter().map(|r| r["domain"].as_str().unwrap().to_owned()).collect();
    for c in v["filter"].as_array().unwrap() {
        let q = c["query"].as_str().unwrap();
        let want: Vec<String> = c["out"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_owned()).collect();
        assert_eq!(filter_trusted(&rows, q), want, "filter({q:?})");
    }
}

#[test]
fn only_http_s_and_mailto_ever_open() {
    for u in ["http://example.com/", "javascript:alert(1)", "file:///etc/passwd", "ftp://x.example/", "not a url", "data:text/html,hi"] {
        assert!(describe_external_link(u, None, &[]).is_none(), "{u}");
    }
}

#[test]
fn the_warning_toggles_decide_like_open_external_link() {
    let plain = describe_external_link("https://example.com/", None, &[]).unwrap();
    let phish = describe_external_link("https://paypa1.example/", Some("paypal.com"), &[]).unwrap();
    let trusted = describe_external_link("https://www.example.com/", None, &["example.com".into()]).unwrap();
    let masked_trusted = describe_external_link("https://www.example.com/", Some("paypal.com"), &["example.com".into()]).unwrap();
    let on = LinkWarningPrefs { warn: true, warn_suspicious: true };
    let sus_only = LinkWarningPrefs { warn: false, warn_suspicious: true };
    let never = LinkWarningPrefs { warn: false, warn_suspicious: false };
    assert!(needs_dialog(&plain, on) && needs_dialog(&phish, on));
    assert!(!needs_dialog(&trusted, on));
    // A trusted destination whose text names another site still asks.
    assert!(needs_dialog(&masked_trusted, on) && needs_dialog(&masked_trusted, sus_only));
    assert!(!needs_dialog(&plain, sus_only) && needs_dialog(&phish, sus_only));
    assert!(!needs_dialog(&plain, never) && !needs_dialog(&phish, never));
    // Stored prefs: anything but an explicit false keeps the safe default.
    assert_eq!(parse_prefs(None), on);
    assert_eq!(parse_prefs(Some("garbage")), on);
    assert_eq!(parse_prefs(Some(r#"{"warn":0,"warnSuspicious":"no"}"#)), on);
    assert_eq!(parse_prefs(Some(r#"{"v":1,"warn":false,"warnSuspicious":false}"#)), never);
}

#[test]
fn the_stored_list_is_cleaned() {
    let raw = r#"{"v":1,"domains":["b.com","a.com","a.com","BAD.com","-x.com",7,"192.168.1.1"]}"#;
    assert_eq!(parse_trusted(Some(raw)), vec!["192.168.1.1".to_owned(), "a.com".into(), "b.com".into()]);
    assert!(parse_trusted(Some("[1,2]")).is_empty());
    assert!(parse_trusted(None).is_empty());
}
