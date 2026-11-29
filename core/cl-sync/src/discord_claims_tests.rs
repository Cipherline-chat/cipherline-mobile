//! Discord claims: the pure rules with desktop's vectors, then the engine against a FAKE of the server built from the controller and
//! service behaviour (`apps/api/src/discord/discord.controller.ts`, `discord-link.service.ts`, `servers/imports/import-claims.*`,
//! `mock-discord.test-helpers.ts` semantics: the browser round trip is the fake completing the link, exactly as the server's callback
//! does once Discord proved the account). No real Discord, no production, no staging.
use super::*;
use cl_store::repo;
use serde_json::json;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const AREF: &str = "11111111-2222-4333-8444-555555555555";
const IMPORT: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const STATE: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ"; // 43 chars

fn block() -> Value {
    json!({ "v": 1, "source": "discord", "author_ref": AREF, "kind": "user", "name": "Nelly", "username": "nelly_92", "original_ts": "2024-03-01T10:00:00Z" })
}
fn mark(claimed: Option<&str>) -> ImportMark {
    ImportMark { import_id: IMPORT.into(), import_author_id: AREF.into(), claimed_user_id: claimed.map(str::to_owned) }
}
fn text(b: Value) -> Value { json!({ "type": "text", "text": "hello", "imported_from": b }) }

// ── the block and the rules ────────────────────────────────────────────────────────

#[test]
fn a_valid_block_parses_and_is_normalised() {
    let b = parse_imported_from(&block()).unwrap();
    assert_eq!((b.name.as_str(), b.kind.as_str(), b.username.as_deref()), ("Nelly", "user", Some("nelly_92")));
    assert_eq!(b.original_ts, "2024-03-01T10:00:00.000Z");
    let mut up = block(); up["author_ref"] = AREF.to_uppercase().into();
    assert_eq!(parse_imported_from(&up).unwrap().author_ref, AREF, "refs are lower-cased");
}

#[test]
fn parsing_rejects_never_coerces() {
    for (k, v) in [("v", json!(2)), ("source", json!("slack")), ("author_ref", json!("nope")), ("kind", json!("bot")), ("name", json!("\u{200b}\u{200e}")),
                   ("original_ts", json!("not a time")), ("username", json!("Bad Name")), ("edited", json!(false)), ("avatar", json!({ "attachment_id": "x" }))] {
        let mut b = block(); b[k] = v;
        assert!(parse_imported_from(&b).is_none(), "{k} must reject the whole block");
    }
    let mut extra = block(); extra["profile_url"] = "https://evil.example".into();
    assert!(parse_imported_from(&extra).is_none(), "an unknown key invalidates the block");
    assert!(parse_imported_from(&json!("Nelly")).is_none());
    let mut av = block(); av["avatar"] = json!({ "attachment_id": AREF, "file_key_b64": "AAAA", "file_nonce_b64": "BBBB", "mime": "image/svg+xml" });
    assert!(parse_imported_from(&av).is_none(), "an svg avatar is refused");
    av["avatar"]["mime"] = "image/png".into();
    assert!(parse_imported_from(&av).unwrap().avatar.is_some());
}

#[test]
fn names_are_cleaned_for_display() {
    assert_eq!(clean_imported_name("  A\u{200b}l\u{202e}ex \n  Doe\t"), "Alex Doe", "hidden and bidi characters go, spaces collapse");
    assert_eq!(clean_imported_name(&"x".repeat(200)).chars().count(), IMPORTED_NAME_MAX_GRAPHEMES);
    assert_eq!(clean_imported_name(&"👍🏽".repeat(100)).graphemes(true).count(), 80, "clipped by grapheme, never mid-emoji");
}

#[test]
fn the_alternate_author_needs_the_server_mark_and_a_matching_ref() {
    let c = text(block());
    assert!(verified_imported_from(&c, Some(&mark(None))).is_some());
    assert!(verified_imported_from(&c, None).is_none(), "rule 1: no server mark, no alternate author");
    let other = ImportMark { import_author_id: "99999999-2222-4333-8444-555555555555".into(), ..mark(None) };
    assert!(verified_imported_from(&c, Some(&other)).is_none(), "rule 2: the ref must equal the mark");
    assert!(verified_imported_from(&json!({ "type": "reaction", "imported_from": block() }), Some(&mark(None))).is_none(), "only text and attachment rows");
}

#[test]
fn the_ingest_gate_drops_what_cannot_be_verified() {
    let mut forged = text(block());
    assert!(gate_imported_from(&mut forged, None));
    assert!(forged.get("imported_from").is_none(), "a normal message that claims an author renders as its real sender");
    let mut ok = text(block());
    let mut padded = block(); padded["name"] = "  Nelly \u{200b}".into();
    ok["imported_from"] = padded;
    assert!(gate_imported_from(&mut ok, Some(&mark(None))));
    assert_eq!(ok["imported_from"]["name"], "Nelly", "a kept block is the parsed, cleaned form");
    let mut plain = json!({ "type": "text", "text": "x" });
    assert!(!gate_imported_from(&mut plain, None), "nothing to do");
}

#[test]
fn a_mark_is_read_strictly_off_the_row() {
    let row = json!({ "import_id": IMPORT, "import_author_id": AREF, "import_claimed_user_id": null });
    assert_eq!(import_mark_of(&row).unwrap(), mark(None));
    let claimed = json!({ "import_id": IMPORT, "import_author_id": AREF, "import_claimed_user_id": "99999999-2222-4333-8444-555555555555" });
    assert_eq!(import_mark_of(&claimed).unwrap().claimed_user_id.as_deref(), Some("99999999-2222-4333-8444-555555555555"));
    assert!(import_mark_of(&json!({ "import_id": "x", "import_author_id": AREF })).is_none());
    assert!(import_mark_of(&json!({ "id": "m" })).is_none());
}

#[test]
fn look_alikes_of_a_current_member_get_a_handle_and_nothing_else_does() {
    assert!(imported_name_collides("Аlex", ["Alex"]), "Cyrillic A");
    assert!(imported_name_collides("al3x", ["Alex"]), "digit swap");
    assert!(imported_name_collides("A.l.e.x", ["alex"]));
    assert!(imported_name_collides("Ålex", ["alex"]), "marks are stripped");
    assert!(!imported_name_collides("Alexa", ["Alex"]));
    assert!(!imported_name_collides("", [""]));
    let c = text(block());
    let v = imported_view(&c.to_string(), Some(&mark(None)), &["nelly".into()]).unwrap();
    assert_eq!((v.name.as_str(), v.suffix.as_deref()), ("Nelly", Some("@nelly_92")), "a collision appends the source handle");
    let v = imported_view(&c.to_string(), Some(&mark(None)), &["Bob".into()]).unwrap();
    assert_eq!(v.suffix, None);
    let claimed = imported_view(&c.to_string(), Some(&mark(Some("99999999-2222-4333-8444-555555555555"))), &["nelly".into()]).unwrap();
    assert_eq!((claimed.suffix, claimed.avatar, claimed.claimed_user_id.is_some()), (None, None, true), "a claimed author shows as the user: no imported name or picture is carried");
}

#[test]
fn the_fallback_avatar_never_depends_on_the_name() {
    assert_eq!(imported_initial("  nelly"), "N");
    assert_eq!(imported_initial("!!!"), "?");
    assert_eq!(imported_hue(AREF), imported_hue(AREF));
    assert!(imported_hue(AREF) < 360);
}

// ── the sign-in URL ────────────────────────────────────────────────────────────────

#[test]
fn only_our_sign_in_start_page_is_ever_opened() {
    let api = "https://api.cipherline.chat/v1";
    let ok = format!("https://api.cipherline.chat/v1/discord/oauth/start?state={STATE}");
    assert!(is_our_discord_start_url(&ok, api));
    for bad in [
        format!("http://api.cipherline.chat/v1/discord/oauth/start?state={STATE}"),
        format!("https://evil.example/v1/discord/oauth/start?state={STATE}"),
        format!("https://api.cipherline.chat.evil.example/v1/discord/oauth/start?state={STATE}"),
        format!("https://user:pw@api.cipherline.chat/v1/discord/oauth/start?state={STATE}"),
        format!("https://api.cipherline.chat/v1/discord/oauth/start?state={STATE}#x"),
        format!("https://api.cipherline.chat/v1/discord/oauth/start?state={STATE}&next=https://evil.example"),
        format!("https://api.cipherline.chat/v1/discord/oauth/callback?state={STATE}"),
        "https://api.cipherline.chat/v1/discord/oauth/start?state=short".to_owned(),
        "https://discord.com/oauth2/authorize?state=x".to_owned(),
        "javascript:alert(1)".to_owned(),
        String::new(),
    ] { assert!(!is_our_discord_start_url(&bad, api), "{bad}"); }
    // A dev build (API over plain http) accepts http on the API host or a loopback host; production never does.
    let dev = "http://10.0.2.2:3005/v1";
    assert!(is_our_discord_start_url(&format!("http://localhost:3005/v1/discord/oauth/start?state={STATE}"), dev));
    assert!(is_our_discord_start_url(&format!("http://10.0.2.2:3005/v1/discord/oauth/start?state={STATE}"), dev));
    assert!(!is_our_discord_start_url(&format!("http://evil.example/v1/discord/oauth/start?state={STATE}"), dev));
    assert!(!is_our_discord_start_url(&format!("http://localhost:3005/v1/discord/oauth/start?state={STATE}"), api));
}

// ── labels, notices, errors ──────────────────────────────────────────────────────────

#[test]
fn labels_read_as_desktop_writes_them() {
    assert_eq!(message_count_label(1), "1 message");
    assert_eq!(message_count_label(0), "0 messages");
    assert_eq!(message_count_label(5), "5 messages");
    assert_eq!(message_count_label(1234567), "1,234,567 messages");
    assert_eq!(importer_label(Some(("admin", Some(7)))), "@admin#0007");
    assert_eq!(importer_label(Some(("admin", None))), "@admin");
    assert_eq!(importer_label(None), "a former member");
}

fn author(id: &str, claimed: bool, src: Option<&str>, member: bool, n: u32) -> ClaimableAuthor {
    ClaimableAuthor { author_id: id.into(), server_id: "s".into(), server_name: Some("Srv".into()), claimed, claim_source: src.map(str::to_owned), claimed_at: None, message_count: n, importer: "@admin".into(), imported_at: None, member }
}

#[test]
fn notices_are_the_unacknowledged_auto_claims_and_claimables() {
    let a = [author("auto", true, Some("auto"), true, 3), author("manual", true, Some("manual"), true, 3), author("open", false, None, true, 3),
             author("left", false, None, false, 3), author("empty", true, Some("auto"), true, 0), author("seen", true, Some("auto"), true, 3)];
    let seen: HashSet<String> = ["seen".to_owned()].into();
    let got: Vec<_> = pending_claim_notices(&a, &seen).into_iter().map(|(k, a)| (k, a.author_id)).collect();
    assert_eq!(got, vec![("auto".to_owned(), "auto".to_owned()), ("claimable".to_owned(), "open".to_owned())]);
}

#[test]
fn the_status_hides_a_moved_notice_while_linked_and_a_junk_time() {
    let s = parse_status(&json!({ "available": true, "linked": false, "auto_claim": true, "verified_at": null, "moved_away_at": "2026-11-21T10:00:00.000Z" }));
    assert_eq!(s.moved_away_at.as_deref(), Some("2026-11-21T10:00:00.000Z"));
    assert!(parse_status(&json!({ "available": true, "linked": true, "moved_away_at": "2026-11-21T10:00:00.000Z" })).moved_away_at.is_none());
    assert!(parse_status(&json!({ "available": true, "linked": false, "moved_away_at": "soon" })).moved_away_at.is_none());
    assert!(!parse_status(&json!({})).available, "an API without the feature says nothing: not available");
    assert!(parse_status(&json!({ "linked": true })).auto_claim, "auto-claim is on unless the server says false");
}

#[test]
fn authors_parse_with_the_newest_importer_and_string_counts() {
    let v = json!({ "linked": true, "authors": [
        { "author_id": "a1", "server_id": "s1", "server_name": "Guild", "claimed": false, "claim_source": null, "claimed_at": null, "message_count": "12", "member": true,
          "imports": [{ "import_id": "i2", "imported_at": "2026-11-21T10:00:00Z", "importer": { "user_id": "u", "username": "admin", "discriminator": 42 } }, { "import_id": "i1", "imported_at": "2026-11-20T10:00:00Z", "importer": null }] },
        { "author_id": "a2", "server_id": "s1", "claimed": true, "claim_source": "weird", "message_count": 2, "member": false, "imports": [] },
        { "server_id": "s1" } ] });
    let a = parse_authors(&v);
    assert_eq!(a.len(), 2, "a row without an author id is dropped");
    assert_eq!((a[0].message_count, a[0].importer.as_str(), a[0].imported_at.as_deref()), (12, "@admin#0042", Some("2026-11-21T10:00:00Z")));
    assert_eq!((a[1].claim_source.clone(), a[1].importer.as_str()), (None, "a former member"));
}

// ── the engine against a fake of the server ──────────────────────────────────────────

#[derive(Default)]
struct Fake {
    available: bool,
    linked: bool,
    auto_claim: bool,
    moved_away: Option<String>,
    /// (author id, server id, claimed by me, claimed by someone else, member, messages)
    authors: Vec<(String, String, bool, bool, bool, u32)>,
    bodies: Vec<(String, String, String)>,
    page: Option<Value>,
    /// A server that has no `/v1/discord/*` or `/imports/*` routes at all (the framework's own 404).
    absent: bool,
    /// Every feature route answers 500 with a raw message the user must never see.
    broken: bool,
}

async fn serve_fake(f: Arc<std::sync::Mutex<Fake>>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let f = f.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let mut n = 0;
                loop {
                    let k = sock.read(&mut buf[n..]).await.unwrap_or(0);
                    n += k;
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    if k == 0 || head.find("\r\n\r\n").is_some_and(|h| { let cl = head.to_lowercase().split("content-length:").nth(1).and_then(|x| x.split("\r\n").next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0); n >= h + 4 + cl }) { break; }
                }
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let body = head.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                let (code, out) = route(&f, port, &m, &p, &body);
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes()).await;
            });
        }
    });
    port
}

fn err(code: u16, c: &str, msg: &str) -> (u16, String) { (code, json!({ "statusCode": code, "code": c, "message": msg }).to_string()) }

fn route(f: &Arc<std::sync::Mutex<Fake>>, port: u16, m: &str, p: &str, body: &str) -> (u16, String) {
    let mut f = f.lock().unwrap();
    f.bodies.push((m.into(), p.into(), body.into()));
    let sid_aid = |p: &str| { let seg: Vec<&str> = p.split('?').next().unwrap().split('/').collect(); (seg[3].to_owned(), seg.get(6).map(|s| s.to_string())) };
    let feature = p.starts_with("/v1/discord/") || p.contains("/imports/");
    if feature && f.absent { return (404, json!({ "message": format!("Cannot {m} {p}"), "error": "Not Found", "statusCode": 404 }).to_string()); }
    if feature && f.broken { return (500, json!({ "statusCode": 500, "message": "QueryFailedError: relation discord_links does not exist" }).to_string()); }
    if p.contains("/messages") && p.starts_with("/v1/channels/") { return (200, f.page.clone().unwrap_or(json!([])).to_string()); }
    match (m, p) {
        ("GET", "/v1/discord/link") => {
            let moved = (!f.linked).then(|| f.moved_away.clone()).flatten();
            (200, json!({ "available": f.available, "linked": f.linked, "auto_claim": f.auto_claim, "verified_at": f.linked.then_some("2026-11-21T10:00:00.000Z"), "moved_away_at": moved }).to_string())
        }
        ("POST", "/v1/discord/link") => if f.available { (200, json!({ "url": format!("http://127.0.0.1:{port}/v1/discord/oauth/start?state={STATE}"), "expires_in": 600 }).to_string()) }
            else { err(503, "DISCORD_LINK_UNAVAILABLE", "Discord sign-in is not set up on this server yet, so imported messages cannot be claimed right now.") },
        ("DELETE", "/v1/discord/link") => {
            let n = f.authors.iter().filter(|a| a.2).count();
            f.linked = false;
            for a in f.authors.iter_mut() { a.2 = false; }
            (200, json!({ "ok": true, "unclaimed": n }).to_string())
        }
        ("DELETE", "/v1/discord/link/moved-notice") => { f.moved_away = None; (200, json!({ "ok": true }).to_string()) }
        ("PUT", "/v1/discord/auto-claim") => if !f.linked { err(404, "", "Link a Discord account first.") } else {
            let on = serde_json::from_str::<Value>(body).ok().and_then(|v| v["on"].as_bool());
            match on { Some(on) => { f.auto_claim = on; (200, json!({ "auto_claim": on }).to_string()) } None => err(400, "", "on must be a boolean value") }
        },
        ("GET", "/v1/discord/claims") => {
            if !f.available { return err(503, "DISCORD_CLAIMS_UNAVAILABLE", "Claiming imported messages is not available on this server yet."); }
            if !f.linked { return (200, json!({ "linked": false, "authors": [] }).to_string()); }
            let list: Vec<Value> = f.authors.iter().filter(|a| a.2 || a.4).filter(|a| !a.3).map(|a| json!({
                "author_id": a.0, "server_id": a.1, "server_name": "Guild", "claimed": a.2, "claim_source": a.2.then_some("manual"), "claimed_at": null,
                "message_count": a.5, "member": a.4, "imports": [{ "import_id": "i", "imported_at": "2026-11-21T10:00:00Z", "importer": { "user_id": "u9", "username": "admin", "discriminator": null } }] })).collect();
            (200, json!({ "linked": true, "authors": list }).to_string())
        }
        _ if p.starts_with("/v1/servers/") && p.contains("/imports/") => {
            let (sid, aid) = sid_aid(p);
            if p.ends_with("/imports/claimable") { return (200, json!({ "linked": f.linked, "authors": [] }).to_string()); }
            let aid = aid.unwrap_or_default();
            let linked = f.linked;
            let Some(a) = f.authors.iter_mut().find(|a| a.0 == aid && a.1 == sid) else { return err(403, "NOT_YOUR_DISCORD_ACCOUNT", "These messages do not belong to your linked Discord account.") };
            match (m, p.rsplit('/').next().unwrap_or("")) {
                ("POST", "claim") => {
                    if !linked { return err(403, "DISCORD_NOT_LINKED", "Link your Discord account first."); }
                    // (a.3 = an author whose hash is NOT mine: the server answers it exactly like "no such author", never "exists but not yours")
                    if a.3 { return err(403, "NOT_YOUR_DISCORD_ACCOUNT", "These messages do not belong to your linked Discord account."); }
                    a.2 = true; (200, json!({ "claimed": true, "author_id": aid }).to_string())
                }
                ("DELETE", "claim") => if a.2 { a.2 = false; (200, json!({ "claimed": false, "author_id": aid }).to_string()) } else { err(404, "", "You have no claim on these messages.") },
                ("GET", "messages") => (200, json!({ "channels": [{ "channel_id": "ch1", "count": a.5, "first_at": "2024-01-01T00:00:00Z", "last_at": "2024-02-01T00:00:00Z", "message_ids": ["m2", "m1"] }] }).to_string()),
                ("DELETE", "messages") => if a.2 { let n = a.5; a.5 = 0; (200, json!({ "deleted": n }).to_string()) } else { (403, json!({ "statusCode": 403, "message": "Only the person who claimed these messages can delete them." }).to_string()) },
                ("POST", "report") => { let was = a.2; a.2 = false; (200, json!({ "reported": true, "unclaimed": was }).to_string()) }
                _ => err(404, "", "no"),
            }
        }
        _ => err(404, "", "not found"),
    }
}

async fn engine_with(f: Fake) -> (Arc<Engine>, Arc<std::sync::Mutex<Fake>>) {
    let f = Arc::new(std::sync::Mutex::new(f));
    let port = serve_fake(f.clone()).await;
    (crate::key_pacing::tests::engine_on(port), f)
}

fn setup() -> Fake {
    Fake { available: true, auto_claim: true, authors: vec![("a1".into(), "s1".into(), false, false, true, 12), ("a2".into(), "s1".into(), false, true, true, 4)], ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_link_round_trip_through_the_system_browser() {
    let (e, f) = engine_with(setup()).await;
    let st = e.discord_status().await.unwrap();
    assert!(st.available && !st.linked && st.auto_claim);
    // Not linked yet: nothing to claim, and a claim is refused by the server with its own words.
    assert_eq!(e.discord_claims().await.unwrap(), (false, vec![]));
    assert!(e.discord_claim("s1", "a1").await.unwrap_err().to_string().contains("Link your Discord account first"));
    // 1. ask for the one-time URL: it is OUR start page (dev build: http on a loopback host)
    let url = e.discord_start_link().await.unwrap();
    assert!(url.contains("/v1/discord/oauth/start?state="), "{url}");
    // 2. the system browser does the OAuth dance; the server's callback writes the link. Phones only poll.
    assert!(!e.discord_status().await.unwrap().linked, "nothing changed until the browser finishes");
    f.lock().unwrap().linked = true;
    let st = e.discord_status().await.unwrap();
    assert!(st.linked && st.verified_at.is_some());
    // 3. claimable in the claims list; the other person's author never shows (no probing)
    let (linked, authors) = e.discord_claims().await.unwrap();
    assert!(linked);
    assert_eq!(authors.iter().map(|a| a.author_id.as_str()).collect::<Vec<_>>(), vec!["a1"]);
    assert_eq!((authors[0].importer.as_str(), authors[0].message_count, authors[0].claimed), ("@admin", 12, false));
    // 4. claim, review, then it reads as yours
    e.discord_claim("s1", "a1").await.unwrap();
    let r = e.discord_review("s1", "a1").await.unwrap();
    assert_eq!((r[0].channel_id.as_str(), r[0].count, r[0].message_ids.len()), ("ch1", 12, 2));
    assert!(e.discord_claims().await.unwrap().1[0].claimed);
    // 5. someone else's author: refused, and the refusal is the server's (never "this exists but is not yours")
    assert!(e.discord_claim("s1", "a2").await.unwrap_err().to_string().contains("do not belong to your linked Discord account"));
    assert!(e.discord_claim("s1", "nope").await.unwrap_err().to_string().contains("do not belong to your linked Discord account"));
    // 6. unclaim, then claim again, then delete my messages (only the claimant), twice
    e.discord_unclaim("s1", "a1").await.unwrap();
    assert!(e.discord_unclaim("s1", "a1").await.unwrap_err().to_string() == "That did not work. Try again.");
    assert!(e.discord_delete_mine("s1", "a1").await.is_err(), "only the claimant may delete");
    e.discord_claim("s1", "a1").await.unwrap();
    assert_eq!(e.discord_delete_mine("s1", "a1").await.unwrap(), 12);
    assert_eq!(e.discord_delete_mine("s1", "a1").await.unwrap(), 0);
    // 7. the switch, then unlink (claims released)
    assert!(!e.discord_set_auto_claim(false).await.unwrap());
    assert!(!f.lock().unwrap().auto_claim);
    assert_eq!(e.discord_unlink().await.unwrap(), 1);
    assert!(!e.discord_status().await.unwrap().linked);
    assert!(e.discord_set_auto_claim(true).await.unwrap_err().to_string() == "Could not save. Try again.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_the_feature_says_so_quietly() {
    let (e, _) = engine_with(Fake::default()).await;
    assert!(!e.discord_status().await.unwrap().available);
    // (desktop claimErrorMessage: a 503 is always the one quiet "not available yet" line)
    assert_eq!(e.discord_start_link().await.unwrap_err().to_string(), CLAIMS_UNAVAILABLE_MESSAGE);
    assert_eq!(e.discord_claims().await.unwrap_err().to_string(), CLAIMS_UNAVAILABLE_MESSAGE);
    assert!(e.discord_pending_notices().await.is_empty(), "unavailable means no notice, not an error");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_start_url_is_never_returned() {
    // A server whose start URL points at a stranger: the engine refuses it, so the UI can never open an arbitrary link.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { while let Ok((mut s, _)) = l.accept().await { let mut b = [0u8; 2048]; let _ = s.read(&mut b).await;
        let body = json!({ "url": format!("https://evil.example/v1/discord/oauth/start?state={STATE}") }).to_string();
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await; } });
    let e = crate::key_pacing::tests::engine_on(port);
    assert!(e.discord_start_link().await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn notices_are_shown_once_per_device() {
    let mut s = setup();
    s.linked = true;
    s.authors[0].2 = true; // claimed (the fake serves it as manual: no notice)
    s.authors.push(("a3".into(), "s2".into(), false, false, true, 7));
    let (e, _) = engine_with(s).await;
    let n = e.discord_pending_notices().await;
    assert_eq!(n.iter().map(|(k, a)| (k.as_str(), a.author_id.as_str())).collect::<Vec<_>>(), vec![("claimable", "a3")]);
    e.discord_ack_notice("a3");
    assert!(e.discord_pending_notices().await.is_empty(), "acknowledged: not shown again");
    e.discord_ack_notice("bad id with spaces");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_moved_away_notice_comes_from_the_status_and_ok_clears_it() {
    let mut s = setup();
    s.moved_away = Some("2026-11-21T10:00:00.000Z".into());
    let (e, _) = engine_with(s).await;
    assert!(e.discord_status().await.unwrap().moved_away_at.is_some());
    e.discord_ack_moved().await.unwrap();
    assert!(e.discord_status().await.unwrap().moved_away_at.is_none());
}

// ── rows: the mark, the gate, claims arriving, removals ──────────────────────────────

const CH: &str = "ch-import";

fn enc_row(k: &[u8; 32], id: &str, at: &str, content: &Value, extra: Value) -> Value {
    use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
    let identity = cl_crypto::keys::generate_ed25519();
    let w = encrypt_channel_message(k, CH, 1, &content.to_string(), ChannelSender { user_id: Some("u9"), device_id: Some("d9") }, &identity).unwrap();
    let mut r = json!({ "id": id, "kind": "message", "sender_device_id": "d9", "sender_user_id": "u9",
        "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()),
        "epoch": 1, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64, "signature_b64": w.signature_b64, "created_at": at, "deleted": false });
    for (k, v) in extra.as_object().unwrap() { r[k] = v.clone(); }
    r
}

async fn with_page_fake(rows: Vec<Value>, k: &[u8; 32]) -> (Arc<Engine>, Arc<std::sync::Mutex<Fake>>) {
    let (e, f) = engine_with(setup()).await;
    f.lock().unwrap().page = Some(Value::Array(rows));
    e.update_keyring(CH, |kr| kr.set(CH, 1, &cl_crypto::encoding::b64(k), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
    e.sync_channel("s", CH, None).await.unwrap();
    (e, f)
}

async fn with_page(rows: Vec<Value>, k: &[u8; 32]) -> Arc<Engine> { with_page_fake(rows, k).await.0 }

fn rows_of(e: &Engine) -> Vec<repo::Message> { e.with_store(|s| repo::messages_before(s.conn(), CH, None, 50)).unwrap() }

fn marks(e: &Engine) -> std::collections::HashMap<String, repo::ImportMarkRow> {
    let rows = rows_of(e);
    let ids: Vec<&str> = rows.iter().map(|m| m.id.as_str()).collect();
    e.with_store(|s| repo::import_marks_for(s.conn(), &ids)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn imported_rows_keep_their_mark_and_only_a_verified_block_survives() {
    let k = *cl_crypto::blob::generate_file_key();
    let marked = json!({ "import_id": IMPORT, "import_author_id": AREF, "import_claimed_user_id": null });
    let other = "99999999-2222-4333-8444-555555555555";
    let rows = vec![
        enc_row(&k, "s-ok", "2026-11-21T10:00:01.000Z", &json!({ "type": "text", "text": "imported", "client_msg_id": "c1", "imported_from": block() }), marked.clone()),
        // a forged block on an ordinary message: dropped
        enc_row(&k, "s-forged", "2026-11-21T10:00:02.000Z", &json!({ "type": "text", "text": "i am nelly", "client_msg_id": "c2", "imported_from": block() }), json!({})),
        // a marked row whose block names ANOTHER author: dropped, mark kept
        enc_row(&k, "s-mismatch", "2026-11-21T10:00:03.000Z", &json!({ "type": "text", "text": "wrong ref", "client_msg_id": "c3", "imported_from": block() }),
            json!({ "import_id": IMPORT, "import_author_id": other, "import_claimed_user_id": null })),
    ];
    let e = with_page(rows, &k).await;
    let stored = rows_of(&e);
    assert_eq!(stored.len(), 3);
    let by = |t: &str| stored.iter().find(|m| m.body_text.as_deref() == Some(t)).unwrap().clone();
    assert!(by("imported").content_json.contains("imported_from"), "the verified block is kept");
    assert!(!by("i am nelly").content_json.contains("imported_from"), "rule 3: an unmarked row cannot claim an author");
    assert!(!by("wrong ref").content_json.contains("imported_from"), "rule 2: a mismatching ref is dropped");
    let m = marks(&e);
    assert_eq!(m.len(), 2, "only the two marked rows carry a mark");
    assert_eq!(m[&by("imported").id].author_id, AREF);
    assert!(!m.contains_key(&by("i am nelly").id));
    // the view the UI gets: unclaimed = the imported name
    let row = by("imported");
    let v = imported_view(&row.content_json, m.get(&row.id).map(|r| ImportMark::from(r.clone())).as_ref(), &[]).unwrap();
    assert_eq!((v.name.as_str(), v.claimed_user_id), ("Nelly", None));
    assert!(imported_view(&by("wrong ref").content_json, None, &[]).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claim_event_re_attributes_every_cached_row_and_a_new_page_keeps_it_current() {
    let k = *cl_crypto::blob::generate_file_key();
    let marked = json!({ "import_id": IMPORT, "import_author_id": AREF, "import_claimed_user_id": null });
    let rows = vec![
        enc_row(&k, "s1", "2026-11-21T10:00:01.000Z", &json!({ "type": "text", "text": "one", "client_msg_id": "c1", "imported_from": block() }), marked.clone()),
        enc_row(&k, "s2", "2026-11-21T10:00:02.000Z", &json!({ "type": "text", "text": "two", "client_msg_id": "c2", "imported_from": block() }), marked.clone()),
    ];
    let (e, fake) = with_page_fake(rows.clone(), &k).await;
    let mut rx = e.subscribe();
    let user = "99999999-2222-4333-8444-555555555555";
    assert!(e.on_server_event("import:author_claim", &json!({ "server_id": "s", "author_id": AREF, "claimed_user_id": user })));
    assert!(marks(&e).values().all(|m| m.claimed_user_id.as_deref() == Some(user)), "every row of the author follows the claim");
    assert!(matches!(rx.try_recv(), Ok(EngineEvent::MessagesChanged(c)) if c == vec![CH.to_owned()]), "the open thread re-reads");
    e.on_server_event("import:author_claim", &json!({ "server_id": "s", "author_id": AREF, "claimed_user_id": null }));
    assert!(marks(&e).values().all(|m| m.claimed_user_id.is_none()), "unclaim restores the Discord name");
    // The event was missed: the next page read serves the current claim and the ledger-skipped rows still follow it.
    let claimed = json!({ "import_id": IMPORT, "import_author_id": AREF, "import_claimed_user_id": user });
    let mut again = rows;
    for r in again.iter_mut() { for (k2, v) in claimed.as_object().unwrap() { r[k2] = v.clone(); } }
    fake.lock().unwrap().page = Some(Value::Array(again));
    e.sync_channel("s", CH, None).await.unwrap();
    assert!(marks(&e).values().all(|m| m.claimed_user_id.as_deref() == Some(user)), "a page read serves the current claim even for rows the ledger skips");
    assert_eq!(rows_of(&e).len(), 2, "and stores nothing twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn removals_drop_the_rows_of_an_import_or_of_one_author() {
    let k = *cl_crypto::blob::generate_file_key();
    let other_ref = "99999999-2222-4333-8444-555555555555";
    let rows = vec![
        enc_row(&k, "s1", "2026-11-21T10:00:01.000Z", &json!({ "type": "text", "text": "a-one", "client_msg_id": "c1", "imported_from": block() }), json!({ "import_id": IMPORT, "import_author_id": AREF })),
        enc_row(&k, "s2", "2026-11-21T10:00:02.000Z", &json!({ "type": "text", "text": "b-one", "client_msg_id": "c2",
            "imported_from": { "v": 1, "source": "discord", "author_ref": other_ref, "kind": "user", "name": "Bob", "original_ts": "2024-03-01T10:00:00Z" } }),
            json!({ "import_id": IMPORT, "import_author_id": other_ref })),
        enc_row(&k, "s3", "2026-11-21T10:00:03.000Z", &json!({ "type": "text", "text": "live message", "client_msg_id": "c3" }), json!({})),
    ];
    let e = with_page(rows, &k).await;
    assert_eq!(rows_of(&e).len(), 3);
    // the claimant deleted their rows
    assert!(e.on_server_event("channel:import_removed", &json!({ "server_id": "s", "channel_id": CH, "import_author_id": AREF })));
    assert_eq!(rows_of(&e).iter().map(|m| m.body_text.clone().unwrap()).collect::<Vec<_>>(), vec!["b-one", "live message"]);
    // the whole import was cancelled and deleted; an ordinary message of the channel is never touched
    assert!(e.on_server_event("channel:import_removed", &json!({ "server_id": "s", "channel_id": CH, "import_id": IMPORT })));
    assert_eq!(rows_of(&e).iter().map(|m| m.body_text.clone().unwrap()).collect::<Vec<_>>(), vec!["live message"]);
    assert!(marks(&e).is_empty(), "marks go with their rows");
    // junk ids change nothing
    assert!(e.on_server_event("channel:import_removed", &json!({ "channel_id": CH, "import_id": "not-a-uuid" })));
    assert_eq!(rows_of(&e).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_discord_events_for_you_reach_the_ui_as_live_events() {
    let (e, _) = engine_with(setup()).await;
    let mut rx = e.subscribe();
    assert!(e.on_server_event("discord:link_changed", &json!({ "moved_away": true })));
    assert!(e.on_server_event("discord:claims_changed", &json!({ "server_id": "s1" })));
    let mut names = vec![];
    while let Ok(ev) = rx.try_recv() { if let EngineEvent::Live { name, .. } = ev { names.push(name); } }
    assert_eq!(names, vec!["discord:link_changed", "discord:claims_changed"]);
}

// ── a server that lacks the feature, and every other failure, in the feature's own words ─────────────

const RAW: [&str; 3] = ["Cannot", "HTTP", "QueryFailedError"];
fn no_raw(m: &str) { for r in RAW { assert!(!m.contains(r), "raw server text reached the user: {m}"); } }
fn hits(f: &Arc<std::sync::Mutex<Fake>>) -> usize { f.lock().unwrap().bodies.len() }

#[tokio::test(flavor = "multi_thread")]
async fn a_404_on_any_discord_call_is_not_available_never_raw_text() {
    // One fresh server per call: the first call is the one that learns it (what follows is the next test).
    macro_rules! gone { ($e:ident => $call:expr) => {{
        let ($e, f) = engine_with(Fake { absent: true, ..Default::default() }).await;
        let r = $call.await;
        assert_eq!(r.unwrap_err().to_string(), CLAIMS_UNAVAILABLE_MESSAGE);
        assert_eq!(hits(&f), 1);
    }}; }
    gone!(e => e.discord_start_link());
    gone!(e => e.discord_unlink());
    gone!(e => e.discord_set_auto_claim(true));
    gone!(e => e.discord_ack_moved());
    gone!(e => e.discord_claims());
    gone!(e => e.discord_claimable("s1"));
    gone!(e => e.discord_claim("s1", "a1"));
    gone!(e => e.discord_unclaim("s1", "a1"));
    gone!(e => e.discord_review("s1", "a1"));
    gone!(e => e.discord_delete_mine("s1", "a1"));
    gone!(e => e.discord_report("s1", "a1", None));
    // The status is not an error at all: it is the same quiet state as `available: false`.
    let (e, _) = engine_with(Fake { absent: true, ..Default::default() }).await;
    let st = e.discord_status().await.unwrap();
    assert!(!st.available && !st.linked && st.moved_away_at.is_none());
    assert!(e.discord_pending_notices().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_the_routes_is_asked_once_not_on_every_poll() {
    let (e, f) = engine_with(Fake { absent: true, ..Default::default() }).await;
    assert!(!e.discord_status().await.unwrap().available);
    assert_eq!(hits(&f), 1);
    // The notice host, the claim slot, a polling card, the connect button: all answered from memory.
    for _ in 0..5 {
        assert!(!e.discord_status().await.unwrap().available);
        assert!(e.discord_pending_notices().await.is_empty());
        assert!(e.discord_claimable("s1").await.is_err());
        assert!(e.discord_start_link().await.is_err());
    }
    assert_eq!(hits(&f), 1, "no request after the first 404");
    // The memory expires: a card opened after a while asks once more.
    unavailable_memory().lock().unwrap().insert(e.api.config().base_url.clone(), std::time::Instant::now() - UNAVAILABLE_TTL - std::time::Duration::from_secs(1));
    assert!(!e.discord_status().await.unwrap().available);
    assert_eq!(hits(&f), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_error_or_no_network_is_retryable_in_our_words_and_not_remembered() {
    let (e, f) = engine_with(Fake { broken: true, ..Default::default() }).await;
    let m = e.discord_status().await.unwrap_err().to_string();
    assert_eq!(m, "Could not check your Discord link.");
    no_raw(&m);
    no_raw(&e.discord_claims().await.unwrap_err().to_string());
    no_raw(&e.discord_claim("s1", "a1").await.unwrap_err().to_string());
    assert_eq!(hits(&f), 3, "a 5xx is retried on the next ask: it never marks the feature unavailable");
    assert!(e.discord_pending_notices().await.is_empty());
    // No network at all: the offline line.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let off = crate::key_pacing::tests::engine_on(port);
    let m = off.discord_status().await.unwrap_err().to_string();
    assert_eq!(m, "You're offline. Check your connection and try again.");
    off.discord_status().await.unwrap_err();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feature_404_is_an_ordinary_refusal_not_a_missing_feature() {
    let (e, f) = engine_with(setup()).await;
    // "You have no claim on these messages." is the feature answering: its own fallback line, and the feature stays available.
    let m = e.discord_unclaim("s1", "a1").await.unwrap_err().to_string();
    assert_eq!(m, "That did not work. Try again.");
    assert!(e.discord_status().await.unwrap().available);
    assert_eq!(hits(&f), 2);
}
