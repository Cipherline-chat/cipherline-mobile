//! `cl-cli` — drive the native core from a terminal against a real API. Dev tool only.
//!
//!   cl-cli --home DIR login <email|username> <password>     (asks for the 2FA code on stdin)
//!   cl-cli --home DIR convs
//!   cl-cli --home DIR dm <other_user_id>
//!   cl-cli --home DIR send <conversation_id> <text…>
//!   cl-cli --home DIR seed <conversation_id> <count> [image file…]   (a long mixed history: text, long text, links, replies, reactions, images)
//!   cl-cli --home DIR messages <conversation_id> [limit]
//!   cl-cli --home DIR listen [seconds]                       (prints new messages as JSON lines)
//!   cl-cli --home DIR typing <conversation> [seconds]         (shows as typing, then stops)
//!   cl-cli --home DIR whoami
//!   cl-cli --home DIR call-start <conversation> [seconds]    (starts a DM/group call, stays in it N s, hangs up)
//!   cl-cli --home DIR call-join <call_id> [seconds]          (answers a live call, stays in it N s)
//!   cl-cli --home DIR call-end <call_id>                     (ends a call for everyone)
//!   cl-cli --home DIR call-listen [seconds]                  (prints incoming calls / call events as JSON lines)
//!
//! Env: CL_API (default http://127.0.0.1:3005/v1), CL_WS (default ws://127.0.0.1:3005/v1/ws),
//! CL_VERSION (default 0.2.0). DIR holds `core.db` and its key (`db.key`, dev only — on a
//! phone the key lives in the Keystore/Keychain).
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cl_net::ApiConfig;
use cl_store::repo;
use cl_sync::{Engine, EngineConfig, EngineEvent, SignInStep};
use tokio::io::AsyncBufReadExt;

fn usage() -> ! {
    eprintln!("usage: cl-cli --home DIR <login|convs|dm|send|messages|listen|whoami|call-start|call-join|call-end|call-listen> …");
    std::process::exit(2)
}

fn db_key(home: &std::path::Path) -> [u8; 32] {
    let path = home.join("db.key");
    if let Ok(hex) = std::fs::read_to_string(&path) {
        let v = cl_crypto::encoding::from_hex(hex.trim()).expect("db.key is hex");
        return v.try_into().expect("db.key is 32 bytes");
    }
    let key: [u8; 32] = rand::random();
    std::fs::write(&path, cl_crypto::encoding::hex(&key)).unwrap();
    key
}

fn print_message(m: &repo::Message) {
    print_message_with(m, &[]);
}

fn print_message_with(m: &repo::Message, reactions: &[(String, String)]) {
    // CL_CONTENT=1: the decrypted content as stored (msg-styles: what a peer's client actually sent).
    if std::env::var("CL_CONTENT").is_ok() {
        println!("{}", serde_json::json!({ "id": m.id, "author": m.author_user_id, "content": serde_json::from_str::<serde_json::Value>(&m.content_json).unwrap_or_default() }));
        return;
    }
    println!(
        "{}",
        serde_json::json!({
            "id": m.id, "conversation_id": m.conversation_id, "author": m.author_user_id, "kind": m.kind,
            "text": m.body_text, "status": m.status, "order_at": m.order_at, "placeholder": m.placeholder,
            "deleted": m.deleted, "edited": m.edited_at.is_some(),
            "reactions": reactions.iter().map(|(u, e)| serde_json::json!({ "user": u, "emoji": e })).collect::<Vec<_>>(),
        })
    );
}

#[tokio::main]
async fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 || args[0] != "--home" {
        usage();
    }
    let home = PathBuf::from(args.remove(1));
    args.remove(0);
    std::fs::create_dir_all(&home).unwrap();
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_owned());
    let dev_api = { let u = env("CL_API", "http://127.0.0.1:3005/v1"); u.contains("127.0.0.1") || u.contains("localhost") || u.contains("10.0.2.2") };
    let engine: Arc<Engine> = Engine::open(EngineConfig {
        db_path: Some(home.join("core.db")),
        db_key: db_key(&home),
        api: ApiConfig {
            base_url: env("CL_API", "http://127.0.0.1:3005/v1"),
            ws_url: env("CL_WS", "ws://127.0.0.1:3005/v1/ws"),
            app_version: env("CL_VERSION", "0.2.0"),
            platform: env("CL_PLATFORM", "android"),
            attest_secret: std::env::var("CL_ATTEST").ok(),
            // SAFETY: against a local dev API this tool must never reach production. The dev API signs
            // media URLs for `media.cipherline.chat`, which real DNS resolves to PROD; so with a
            // loopback API the default is the dev box's Caddy (and its local CA), no env needed.
            extra_roots_pem: std::env::var("CL_EXTRA_ROOTS").ok()
                .or_else(|| dev_api.then(|| format!("{}/caddy-root.crt", std::env::var("HOME").unwrap_or_default())))
                .and_then(|p| std::fs::read_to_string(p).ok()),
            resolve_overrides: std::env::var("CL_MEDIA_HOST").ok()
                .or_else(|| dev_api.then(|| "127.0.0.1:443".to_owned()))
                .map(|a| vec![("media.cipherline.chat".to_owned(), a)]).unwrap_or_default(),
        },
        device_name: env("CL_DEVICE_NAME", "Native core (cl-cli)"),
        media_dir: Some(home.join("media")),
    })
    .unwrap_or_else(|e| {
        eprintln!("open failed: {e}");
        std::process::exit(1)
    });

    let cmd = args.remove(0);
    let result: Result<(), String> = async {
        match cmd.as_str() {
            "login" => {
                let (id, pw) = (args.first().ok_or("identifier")?, args.get(1).ok_or("password")?);
                match engine.sign_in(id, pw).await.map_err(|e| e.to_string())? {
                    SignInStep::SignedIn => {}
                    SignInStep::VerificationRequired { email } => return Err(format!("verify the email first: {email}")),
                    SignInStep::TwoFactorRequired { method, pending_token } => {
                        eprintln!("2FA ({method}) — enter the code:");
                        let mut line = String::new();
                        tokio::io::BufReader::new(tokio::io::stdin()).read_line(&mut line).await.map_err(|e| e.to_string())?;
                        engine.complete_two_factor(&pending_token, line.trim(), false).await.map_err(|e| e.to_string())?;
                    }
                }
                println!("{}", serde_json::json!({ "user_id": engine.user_id(), "device_id": engine.device_id(), "identity": engine.identity_pub_b64().ok() }));
            }
            // Test fixtures for live call checks (calls-ui lane): a server this CLI owns, so its
            // channel keys exist on a device we control and get served to members who join.
            "srv-create" => {
                let name = args.first().ok_or("name")?.clone();
                let sid = engine.create_server(&name).await.map_err(|e| e.to_string())?;
                let limit: Option<u32> = args.get(1).and_then(|v| v.parse().ok());
                let huddle = engine.create_channel(&sid, "Lab Call", "huddle", None, None, limit, None, args.iter().any(|a| a == "ends")).await.map_err(|e| e.to_string())?;
                let inv = engine.create_invite_with(&sid, None, None).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "server_id": sid, "huddle_id": huddle, "invite": inv.code }));
            }
            // Server icon / banner exactly like desktop's settings modal: an encrypted attachment + key/nonce PATCHed onto the server.
            "srv-image" => {
                let (sid, kind, file, mime) = (args.first().ok_or("server id")?, args.get(1).ok_or("icon|banner")?, args.get(2).ok_or("file")?, args.get(3).ok_or("mime")?);
                let _ = engine.refresh_servers().await;
                let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
                engine.set_server_image(sid, kind, bytes, mime).await.map_err(|e| e.to_string())?;
                println!("ok");
            }
            // Fetch (and decrypt) another account's view of a server icon / banner, or a user's avatar / banner, to a file.
            "srv-image-get" => {
                let (sid, kind, out) = (args.first().ok_or("server id")?, args.get(1).ok_or("icon|banner")?, args.get(2).ok_or("out file")?);
                let _ = engine.refresh_servers().await;
                let b = engine.server_image(sid, kind == "banner", true).await.ok_or("no image")?;
                std::fs::write(out, &b).map_err(|e| e.to_string())?;
                println!("{} bytes", b.len());
            }
            "profile-image-get" => {
                let (uid, kind, out) = (args.first().ok_or("user id")?, args.get(1).ok_or("avatar|banner")?, args.get(2).ok_or("out file")?);
                let p = engine.profile(uid).await.map_err(|e| e.to_string())?;
                let id = (if kind == "banner" { p.banner_id } else { p.avatar_id }).ok_or("none set")?;
                let b = engine.profile_image(&id, true).await.ok_or("no image")?;
                std::fs::write(out, &b).map_err(|e| e.to_string())?;
                println!("{} bytes", b.len());
            }
            "srv-channel" => {
                // A fresh Calls channel in a server (its key is minted by the first call spawned there).
                let (sid, name) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("name")?.clone());
                let _ = engine.refresh_servers().await;
                let id = engine.create_channel(&sid, &name, "huddle", None, None, None, None, false).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "huddle_id": id }));
            }
            // THROWAWAY perf fixture (channel-list-scroll): srv-bulk <name> <categories> <text channels per category> [voice per category]
            "srv-bulk" => {
                let name = args.first().ok_or("name")?.clone();
                let ncat: usize = args.get(1).and_then(|v| v.parse().ok()).ok_or("ncat")?;
                let nch: usize = args.get(2).and_then(|v| v.parse().ok()).ok_or("nch")?;
                let nvoice: usize = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
                let sid = engine.create_server(&name).await.map_err(|e| e.to_string())?;
                for c in 0..ncat {
                    let cid = engine.create_category(&sid, &format!("Category {c:02}"), "text").await.map_err(|e| e.to_string())?;
                    for i in 0..nch { engine.create_channel(&sid, &format!("chan-{c:02}-{i:02}"), "text", Some(&cid), None, None, None, false).await.map_err(|e| e.to_string())?; tokio::time::sleep(Duration::from_millis(750)).await; }
                    for i in 0..nvoice { engine.create_channel(&sid, &format!("call-{c:02}-{i:02}"), "huddle", Some(&cid), None, None, None, false).await.map_err(|e| e.to_string())?; tokio::time::sleep(Duration::from_millis(750)).await; }
                }
                let inv = engine.create_invite_with(&sid, None, None).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "server_id": sid, "invite": inv.code }));
            }
            "srv-join" => {
                let code = args.first().ok_or("invite")?.clone();
                let sid = engine.join_server(&code).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "server_id": sid }));
            }
            // rotate-sweep <days ahead> [wait secs]: one PERIODIC channel-key rotation sweep (SRV-093) as if
            // that many days had passed (the keyring is stamped +7 days), then wait for the rotations to finish.
            "rotate-sweep" => {
                let days: i64 = args.first().and_then(|v| v.parse().ok()).ok_or("days ahead")?;
                let wait: u64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(14);
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                for sv in engine.servers().unwrap_or_default() {
                    let _ = engine.refresh_server_layout(&sv.server_id).await;
                    let _ = engine.pull_channel_keys(&sv.server_id).await;
                }
                let n = engine.sweep_periodic_rotation_at(cl_net::api::now_ms() + days * 86_400_000).await;
                println!("{}", serde_json::json!({ "started": n }));
                tokio::time::sleep(Duration::from_secs(wait)).await;
                for sv in engine.servers().unwrap_or_default() { for c in engine.server_layout(&sv.server_id).map(|l| l.channels).unwrap_or_default() { println!("{} #{} epochs {:?}", sv.server_id, c.name, engine.held_epochs(&c.channel_id)); if std::env::var("CL_FP").is_ok() { for (e, f) in engine.channel_key_fingerprints(&c.channel_id) { println!("    {} epoch {e} fp {}", c.channel_id, &f[..8]); } } } }
            }
            // srv-wait <server id> <channel id> [secs]: hold NO key for the channel, ask for it once and stay online with the
            // engine's timers running (the fast re-ask schedule), printing when keys arrive.
            "srv-wait" => {
                let (sid, cid) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("channel id")?.clone());
                let secs: u64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(120);
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                let _ = engine.refresh_server_layout(&sid).await;
                engine.start();
                let t0 = std::time::Instant::now();
                println!("[{:.1}s] asking; holding {:?}", t0.elapsed().as_secs_f32(), engine.held_epochs(&cid));
                engine.request_channel_keys(&sid, &cid, &[]).await.map_err(|e| e.to_string())?;
                let mut last: Vec<u32> = engine.held_epochs(&cid);
                while t0.elapsed() < Duration::from_secs(secs) {
                    let h = engine.held_epochs(&cid);
                    if h != last { println!("[{:.1}s] held {:?}", t0.elapsed().as_secs_f32(), h); last = h; }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                println!("[{:.1}s] done; holding {:?}", t0.elapsed().as_secs_f32(), last);
            }
            // srv-wait-all <server id> [secs] [fg|bg]: a FRESH member (holds no key) as the app does it: server list, engine start, the foreground key sweep;
            // prints when each count of the server's text channels is held, until all are (channel-keys-slow measurement tool).
            "srv-wait-all" => {
                let sid = args.first().ok_or("server id")?.clone();
                let secs: u64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(180);
                let mode = args.get(2).cloned().unwrap_or_else(|| "fg".into());
                engine.set_attention(Some(mode == "fg"));
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                let _ = engine.refresh_server_layout(&sid).await;
                engine.start();
                // bgfg: the process was started by a push (backgrounded: the socket opens lean), the person opens the app 8 s later.
                if mode == "bgfg" { tokio::time::sleep(Duration::from_secs(8)).await; println!("-- app comes to the foreground"); engine.set_attention(Some(true)); }
                let t0 = std::time::Instant::now();
                let chans: Vec<String> = engine.server_layout(&sid).map(|l| l.channels.into_iter().filter(|c| c.kind == "text").map(|c| c.channel_id).collect()).unwrap_or_default();
                println!("[{:.1}s] {} text channels", t0.elapsed().as_secs_f32(), chans.len());
                let mut last = usize::MAX;
                while t0.elapsed() < Duration::from_secs(secs) {
                    let n = chans.iter().filter(|c| !engine.held_epochs(c).is_empty()).count();
                    if n != last { println!("[{:.1}s] holding {n}/{}", t0.elapsed().as_secs_f32(), chans.len()); last = n; }
                    if n == chans.len() { break; }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                println!("[{:.1}s] done", t0.elapsed().as_secs_f32());
            }
            // owed-show: the key deliveries this device still owes (persisted; ids and epoch numbers only).
            "owed-show" => {
                for o in engine.owed_load() { println!("{}", serde_json::to_string(&o).unwrap_or_default()); }
                println!("{{\"signed_in\":{}}}", engine.is_signed_in());
            }
            "srv-serve" => {
                // Stay online answering channel key requests (refresh = serve; WS key_requested too).
                let secs: u64 = args.first().and_then(|v| v.parse().ok()).unwrap_or(600);
                let _ = engine.refresh_servers().await;
                engine.start();
                let end = std::time::Instant::now() + Duration::from_secs(secs);
                while std::time::Instant::now() < end {
                    for sv in engine.servers().unwrap_or_default() { let n = engine.serve_key_requests(&sv.server_id).await.unwrap_or(0); if n > 0 { eprintln!("[serve] {} served {n}", sv.server_id); } }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
            // Device trust (docs/handoff/device-trust.md). New device: `link-show` prints the QR text and
            // waits; `link-join <invite qr>` joins an invite. Approver: `link-scan <qr>` then `link-approve <id> <code>`.
            "link-show" | "link-join" => {
                let shown = if cmd == "link-show" { engine.link_begin_show_qr().await } else { engine.link_join_invite(args.first().ok_or("invite qr")?).await }.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "link_id": shown.link_id, "qr": shown.qr_text, "fingerprint": shown.fingerprint, "code": shown.code }));
                let auto_confirm = args.iter().any(|a| a == "--confirm");
                for _ in 0..90 {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let p = engine.link_poll().await.map_err(|e| e.to_string())?;
                    println!("{}", serde_json::json!({ "phase": p.phase, "code": p.code, "message": p.message, "identity": p.identity.as_ref().map(|i| format!("{}#{:?} via {}", i.username, i.discriminator, i.approved_by_device_name)) }));
                    match p.phase.as_str() {
                        "confirm" if auto_confirm => { engine.link_confirm().await.map_err(|e| e.to_string())?; println!("{}", serde_json::json!({ "signed_in": engine.is_signed_in(), "user_id": engine.user_id(), "device_id": engine.device_id() })); return Ok(()); }
                        "confirm" | "denied" | "expired" | "error" => return Ok(()),
                        _ => {}
                    }
                }
            }
            "link-scan" => {
                let p = engine.link_scan(args.first().ok_or("qr")?).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "link_id": p.link_id, "device": p.device_label, "platform": p.platform, "fingerprint": p.fingerprint, "requires_code": p.requires_code, "requires_2fa": p.requires_2fa }));
            }
            "link-approve" => {
                // Re-scans first so a one-shot CLI has the key (the app keeps it between screens).
                let qr = args.first().ok_or("qr")?;
                let p = engine.link_scan(qr).await.map_err(|e| e.to_string())?;
                let o = engine.link_approve(&p.link_id, args.get(1).cloned(), None, None).await.map_err(|e| e.to_string())?;
                println!("{o:?}");
            }
            "invite-create" => {
                let i = engine.invite_create().await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "invite_id": i.invite_id, "qr": i.qr_text }));
                for _ in 0..60 {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let p = engine.invite_poll(&i.invite_id).await.map_err(|e| e.to_string())?;
                    println!("{}", serde_json::json!({ "state": p.state, "device": p.device_label }));
                    if p.state == "joined" {
                        let code = std::env::var("CL_LINK_CODE").map_err(|_| "set CL_LINK_CODE to the six digits (or a file holding them)".to_string())?;
                        let code = if code.starts_with('/') { match std::fs::read_to_string(&code) { Ok(c) => c.trim().to_owned(), Err(_) => continue } } else { code };
                        println!("{:?}", engine.link_approve(&i.invite_id, Some(code), None, None).await.map_err(|e| e.to_string())?);
                    }
                    if matches!(p.state.as_str(), "claimed" | "denied" | "expired") { break; }
                }
            }
            "pending" => {
                for d in engine.pending_devices().await.map_err(|e| e.to_string())? {
                    println!("{}", serde_json::json!({ "device_id": d.device_id, "name": d.device_name, "code": d.code, "reset_due_at": d.reset_due_at }));
                }
            }
            "approve-device" => println!("{:?}", engine.approve_pending_device(args.first().ok_or("device id")?, args.get(1).ok_or("code")?).await.map_err(|e| e.to_string())?),
            "safety" => {
                let o = engine.safety_overview(args.first().ok_or("peer user id")?).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "my_code": o.my_code, "devices": o.devices.iter().map(|d| serde_json::json!({ "device": d.device_id, "number": d.number, "verified": d.verified })).collect::<Vec<_>>() }));
            }
            "own-check" => {
                let r = engine.own_device_check().await.map_err(|e| e.to_string())?;
                println!("{r:#?}");
            }
            // Achievements lane: inspect / sync / drive the tracker from a second device of the account.
            "ach" => {
                let v = engine.ach_snapshot();
                let unlocked: Vec<_> = v["items"].as_array().into_iter().flatten().filter(|i| !i["unlocked_month"].is_null()).map(|i| i["id"].clone()).collect();
                let msgs = v["items"].as_array().into_iter().flatten().find(|i| i["id"] == "msgs-50000").map(|i| i["current"].clone());
                println!("{}", serde_json::json!({ "unlocked": unlocked, "messages": msgs, "points": v["points"], "level": v["level"], "eggs": v["eggs"]["count"], "state_devices": engine.ach_state().devices.keys().collect::<Vec<_>>() }));
            }
            "ach-sync" => { engine.sync_own_now().await.map_err(|e| e.to_string())?; println!("synced"); }
            "ach-push" => println!("{}", engine.ach_push_now().await),
            "ach-egg" => println!("{}", engine.ach_record_egg(args.first().ok_or("egg id")?)),
            "ach-msg" => { for _ in 0..args.first().and_then(|n| n.parse::<u32>().ok()).unwrap_or(1) { engine.ach_note_message(None); } println!("ok"); }
            "stale" => println!("{:?}", engine.stale_devices_due().await.map_err(|e| e.to_string())?),
            "near" | "near-fake-enroll" | "near-fake-server" => near_cmd(&engine, &cmd, &args).await?,
            "passkey" | "recover" | "near-fake-ctl" => auth_cmd(&engine, &home, &cmd, &args).await?,
            "whoami" => println!("{}", serde_json::json!({ "user_id": engine.user_id(), "device_id": engine.device_id(), "signed_in": engine.is_signed_in() })),
            "convs" => {
                engine.sync_conversations().await.map_err(|e| e.to_string())?;
                for c in engine.with_store(|s| repo::conversations(s.conn())).map_err(|e| e.to_string())? {
                    println!("{}", serde_json::json!({ "id": c.id, "type": c.kind, "title": c.title, "other_user_id": c.other_user_id, "last": c.last_order_at }));
                }
            }
            // Server channels: `cservers` lists them; `csend` / `csend-file` post; `cread` syncs + prints.
            "cservers" => {
                for sv in engine.refresh_servers().await.map_err(|e| e.to_string())? {
                    let l = engine.refresh_server_layout(&sv.server_id).await.map_err(|e| e.to_string())?;
                    println!("{}", serde_json::json!({ "server_id": sv.server_id, "name": sv.name,
                        "channels": l.channels.iter().map(|c| serde_json::json!({ "id": c.channel_id, "name": c.name, "kind": c.kind, "unread": c.unread, "perms": c.my_permissions })).collect::<Vec<_>>() }));
                }
            }
            // Server admin (docs/handoff/srv-admin.md): `api METHOD /path [json]` prints the response;
            // `sperms <sid>` = your server-level bits; `roles <sid>` = the admin role list.
            "api" => {
                let m = cl_net::reqwest::Method::from_bytes(args.first().ok_or("METHOD")?.to_uppercase().as_bytes()).map_err(|e| e.to_string())?;
                let body: Option<serde_json::Value> = args.get(2).map(|j| serde_json::from_str(j)).transpose().map_err(|e| e.to_string())?;
                let r = engine.api_raw(m, args.get(1).ok_or("path")?, body.as_ref()).await.map_err(|e| e.to_string())?;
                println!("{r}");
            }
            // burn <path> <n>: n quick GETs of `path` as this account (scroll-fix-2: use the per-route rate limit up, e.g. `burn /attachments/<any uuid>/download 330`,
            // so a phone's downloads meet a real 429 + Retry-After). Prints how many were answered and how many were throttled.
            "burn" => {
                let path = args.first().ok_or("path")?.clone();
                let n: usize = args.get(1).and_then(|v| v.parse().ok()).ok_or("n")?;
                let (mut ok, mut throttled, mut other) = (0, 0, 0);
                for _ in 0..n {
                    match engine.api_raw_no_429_wait(&path).await {
                        Ok(_) => ok += 1,
                        Err(cl_sync::SyncError::Net(cl_net::NetError::Api { status: 429, .. })) => throttled += 1,
                        Err(_) => other += 1, // a 404 for an unknown id still counts against the limit
                    }
                }
                println!("burn {path} x{n}: answered={ok} throttled(429)={throttled} other={other}");
            }
            "sperms" => {
                let sid = args.first().ok_or("server id")?;
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                println!("{}", engine.refresh_server_perms(sid).await.map_err(|e| e.to_string())?);
            }
            "roles" => {
                let sid = args.first().ok_or("server id")?;
                for r in engine.refresh_admin_roles(sid).await.map_err(|e| e.to_string())? { println!("{}", serde_json::to_string(&r).unwrap_or_default()); }
            }
            // Add a custom emoji to a server: `cemoji-add <server id> <name> <image file> [mime]`.
            "cemoji-add" => {
                let (sid, name) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("name")?.clone());
                let bytes = std::fs::read(args.get(2).ok_or("image file")?).map_err(|e| e.to_string())?;
                let mime = args.get(3).cloned().unwrap_or_else(|| "image/png".into());
                let r = engine.create_server_emoji(&sid, &name, &bytes, &mime).await.map_err(|e| e.to_string())?;
                println!("{r}");
            }
            // Channel permission override for one member: `cperm <server> <channel> <user id> <allow bits> <deny bits>`.
            "cperm" => {
                let g = |i: usize, w: &str| args.get(i).cloned().ok_or(w.to_string());
                let body = serde_json::json!({ "target_kind": "member", "target_id": g(2, "user id")?, "allow_bits": g(3, "allow")?, "deny_bits": g(4, "deny")? });
                let r = engine.api_raw(cl_net::reqwest::Method::PATCH, &format!("/servers/{}/channels/{}/overrides", g(0, "server id")?, g(1, "channel id")?), Some(&body)).await.map_err(|e| e.to_string())?;
                println!("{r}");
            }
            // Delete a message in a channel (a moderator delete when it is not yours): `cdelete <server> <channel> <message id>`.
            // csysdel <sid> <cid> <system row id>: delete a member-event row (MANAGE_MESSAGES), printing the outbox diagnostics.
            "csysdel" => {
                let (sid, cid, mid) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("channel id")?.clone(), args.get(2).ok_or("row id")?.clone());
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(&sid).await.map_err(|e| e.to_string())?;
                let _ = engine.pull_channel_keys(&sid).await;
                engine.sync_channel(&sid, &cid, None).await.map_err(|e| e.to_string())?;
                eprintln!("row={:?} mode={}", engine.with_store(|s| repo::message(s.conn(), &mid)).ok().flatten().map(|m| (m.kind, m.conversation_id)), engine.system_row_delete_mode(&mid));
                let mut rx = engine.subscribe();
                engine.delete_system_row(&mid).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                while let Ok(ev) = rx.try_recv() { if let EngineEvent::Diagnostic(d) = ev { eprintln!("[diag] {d}"); } }
                println!("deleted {mid}");
            }
            "cdelete" => {
                let (sid, cid, mid) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("channel id")?.clone(), args.get(2).ok_or("message id")?.clone());
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(&sid).await.map_err(|e| e.to_string())?;
                let _ = engine.pull_channel_keys(&sid).await;
                engine.sync_channel(&sid, &cid, None).await.map_err(|e| e.to_string())?;
                engine.delete_message(&mid).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                println!("deleted {mid}");
            }
            // snew <name>: create a server the way the app does (seeds #general and mints its first key).
            "snew" => println!("{}", engine.create_server(args.first().ok_or("name")?).await.map_err(|e| e.to_string())?),
            // sjoin <invite code or link>: join a server (hands the joiner the keys when a holder is online).
            "sjoin" => println!("{}", engine.join_server(args.first().ok_or("invite")?).await.map_err(|e| e.to_string())?),
            "cnew" => {
                let (sid, name) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("name")?.clone());
                let r = engine.api_raw(cl_net::reqwest::Method::POST, &format!("/servers/{sid}/channels"), Some(&serde_json::json!({ "name": name, "kind": args.get(2).map(String::as_str).unwrap_or("text") }))).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "channel_id": r.get("channel_id") }));
            }
            "csend" | "csend-file" => {
                let (sid, cid) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("channel id")?.clone());
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(&sid).await.map_err(|e| e.to_string())?;
                // CL_NO_PULL=1: do NOT fetch waiting channel keys first (a device that was offline across a
                // rotation); the send then hits 409 STALE_EPOCH and must fetch the key itself and retry.
                if std::env::var("CL_NO_PULL").is_err() { let _ = engine.pull_channel_keys(&sid).await; }
                let _ = engine.refresh_roster(&sid, true).await;
                // CL_CHANNEL_REFS=name=id,name=id: `#name` links as if picked from the `#` list (desktop
                // sends `channel_refs` only for picked names).
                for pair in std::env::var("CL_CHANNEL_REFS").unwrap_or_default().split(',').filter(|p| !p.is_empty()) {
                    if let Some((n, i)) = pair.split_once('=') { cl_sync::channel_refs::note_pick(&cid, n, i); }
                }
                let id = if let Ok(raw) = std::env::var("CL_CONTENT_JSON") {
                    // CL_CONTENT_JSON=<content>: queue this content verbatim in the channel (msg-styles: a desktop-shaped or
                    // hostile `card_style`); the outbox sets the `styled` flag exactly as the app does.
                    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                    engine.send_content(&cid, v).map_err(|e| e.to_string())?
                } else if cmd == "csend" {
                    // CL_REPLY_TO=<id>: send as a reply carrying exactly that reference (a desktop client
                    // replies to a channel message by its SERVER row id).
                    match std::env::var("CL_REPLY_TO").ok().filter(|v| !v.is_empty()) {
                        Some(to) => engine.send_reply(&cid, &args[2..].join(" "), Some(&to)).map_err(|e| e.to_string())?,
                        None => engine.send_text(&cid, &args[2..].join(" ")).map_err(|e| e.to_string())?,
                    }
                } else {
                    let src = PathBuf::from(args.get(2).ok_or("file")?);
                    let copy = home.join(format!("outgoing-{}", rand::random::<u64>()));
                    std::fs::copy(&src, &copy).map_err(|e| e.to_string())?;
                    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
                    let mime = args.get(3).cloned().unwrap_or_else(|| "application/octet-stream".into());
                    engine.queue_attachment(&cid, copy.to_str().unwrap(), &name, &mime).map_err(|e| e.to_string())?
                };
                let mut rx = engine.subscribe();
                engine.flush_outbox().await;
                if std::env::var("CL_NO_PULL").is_ok() {
                    // The outbox retries a held-back send with a back-off; a one-shot CLI nudges it.
                    for _ in 0..8 {
                        let st = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.map(|m| m.status).unwrap_or_default();
                        if st == "sent" || st == "failed" { break; }
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        let _ = engine.with_store(|s| repo::outbox_retry_now(s.conn(), cl_net::api::now_ms()));
                        engine.flush_outbox().await;
                    }
                }
                while let Ok(ev) = rx.try_recv() { if let EngineEvent::Diagnostic(d) = ev { eprintln!("[diag] {d}"); } }
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                print_message(&m);
                if m.status != "sent" { return Err(format!("status {}", m.status)); }
            }
            "cread" => {
                let (sid, cid) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("channel id")?.clone());
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(&sid).await.map_err(|e| e.to_string())?;
                if std::env::var("CL_NO_PULL").is_err() { let _ = engine.pull_channel_keys(&sid).await; }
                engine.sync_channel(&sid, &cid, None).await.map_err(|e| e.to_string())?;
                if std::env::var("CL_RAW").is_ok() { for m in engine.with_store(|s| repo::messages(s.conn(), &cid, 20)).map_err(|e| e.to_string())? { eprintln!("raw {} placeholder={} kind={}", m.id, m.placeholder, m.kind); } }
                for m in engine.with_store(|s| repo::messages(s.conn(), &cid, args.get(2).and_then(|v| v.parse().ok()).unwrap_or(10))).map_err(|e| e.to_string())? { print_message(&m); }
            }
            // pinned-epochs <server id>: fetch GET pinned-epochs, remember it, ask holders for any pinned epoch we lack.
            "pinned-epochs" => {
                let sid = args.first().ok_or("server id")?.clone();
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(&sid).await.map_err(|e| e.to_string())?;
                let missing = engine.refresh_protected_epochs(&sid, true).await;
                println!("{}", serde_json::json!({ "protected": engine.protected_epochs(&sid), "asked_for_missing": missing }));
            }
            // cpin <server id> <channel id> <local message id> pins|saves [add|remove]
            "cpin" => {
                let (sid, cid, mid) = (args.first().ok_or("server id")?.clone(), args.get(1).ok_or("channel id")?.clone(), args.get(2).ok_or("message id")?.clone());
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(&sid).await.map_err(|e| e.to_string())?;
                let _ = engine.pull_channel_keys(&sid).await;
                engine.sync_channel(&sid, &cid, None).await.map_err(|e| e.to_string())?;
                engine.channel_pin_action(&cid, &mid, args.get(3).map(String::as_str).unwrap_or("pins"), args.get(4).map(String::as_str) != Some("remove")).await.map_err(|e| e.to_string())?;
                println!("ok");
            }
            "raw" => {
                // raw METHOD PATH [json body]: an authenticated REST call (dev: servers, roles, invites…).
                let m = cl_net::reqwest::Method::from_bytes(args.first().ok_or("method")?.as_bytes()).map_err(|e| e.to_string())?;
                let body: Option<serde_json::Value> = args.get(2).map(|b| serde_json::from_str(b)).transpose().map_err(|e| e.to_string())?;
                let r = engine.api_raw(m, args.get(1).ok_or("path")?, body.as_ref()).await.map_err(|e| e.to_string())?;
                println!("{r}");
            }
            "mod" => {
                // mod <op> <server id> [args]: kick|ban|unban <uid> · mute <uid> <min> · nick <uid> <text> · role <uid> <rid> <1|0>
                //   · invite [expiry_s|-] [max|-] · invites · bans · audit · emoji-add <name> <file> · emoji-rename <id> <name> · emoji-del <id> · access
                let op = args.first().ok_or("op")?.clone();
                let sid = args.get(1).ok_or("server id")?.clone();
                let a = |i: usize| args.get(i).cloned().ok_or(format!("arg {i}"));
                let num = |i: usize| args.get(i).filter(|v| v.as_str() != "-").and_then(|v| v.parse::<i64>().ok());
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                let e = |x: cl_sync::SyncError| x.to_string();
                match op.as_str() {
                    "kick" => engine.member_kick(&sid, &a(2)?).await.map_err(e)?,
                    "ban" => engine.member_ban(&sid, &a(2)?).await.map_err(e)?,
                    "unban" => engine.member_unban(&sid, &a(2)?).await.map_err(e)?,
                    "mute" => engine.member_mute(&sid, &a(2)?, a(3)?.parse().map_err(|_| "minutes")?).await.map_err(e)?,
                    "nick" => engine.member_set_nickname(&sid, &a(2)?, &args[3..].join(" ")).await.map_err(e)?,
                    "role" => engine.member_set_role(&sid, &a(2)?, &a(3)?, a(4)? == "1").await.map_err(e)?,
                    "invite" => { let i = engine.invite_create_with(&sid, num(2), num(3)).await.map_err(e)?; println!("{i:?}"); }
                    "invites" => { let now = cl_net::api::now_ms(); for i in engine.invites_list(&sid).await.map_err(e)? { println!("{} {} {}", i.code, cl_sync::server_mod::invite_state(&i, now).as_str(), cl_sync::server_mod::describe_invite(&i, now)); } }
                    "bans" => for b in engine.bans_list(&sid).await.map_err(e)? { println!("{b:?}"); },
                    "audit" => for r in engine.audit_log(&sid, args.get(2).map(String::as_str)).await.map_err(e)? { println!("{} {} {:?} -> {:?}", r.created_at, r.action, r.actor_username, r.target_username); },
                    "access" => println!("{:?}", engine.refresh_server_access(&sid).await.map_err(e)?),
                    "emoji-add" => { let bytes = std::fs::read(a(3)?).map_err(|x| x.to_string())?; engine.emoji_upload(&sid, &a(2)?, bytes).await.map_err(e)?; println!("{:?}", engine.server_emojis(&sid)); }
                    "emoji-rename" => engine.emoji_rename(&sid, &a(2)?, &a(3)?).await.map_err(e)?,
                    "emoji-del" => engine.emoji_delete(&sid, &a(2)?).await.map_err(e)?,
                    _ => return Err("unknown op".into()),
                }
                println!("ok");
            }
            "mod-members" => {
                // mod-members <server id>: the grouped member list as the app draws it.
                let sid = args.first().ok_or("server id")?;
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                engine.refresh_server_layout(sid).await.map_err(|e| e.to_string())?;
                engine.members_refresh(sid).await.map_err(|e| e.to_string())?;
                let _ = engine.refresh_server_access(sid).await;
                let (groups, _, _) = engine.member_list(sid, None, "");
                for g in groups { println!("{}: {}", g.title, g.members.iter().map(|m| format!("{}[{}{}]", m.display_name(), m.status, m.color.as_deref().map(|c| format!(" {c}")).unwrap_or_default())).collect::<Vec<_>>().join(", ")); }
            }
            // srv-new <name…>: create a server (default channels) the way the app does; prints its id.
            "srv-new" => println!("{}", engine.create_server(&args.join(" ")).await.map_err(|e| e.to_string())?),
            // sticker-add <name> <file>: put a picture in My stickers · sticker-send <conv> <my sticker name> [reply-to id]: send it · sticker-list.
            // (A dev tool for live checks: the dev API has no server-sticker routes, personal stickers travel inside the message.)
            "sticker-add" => {
                let bytes = std::fs::read(args.get(1).ok_or("file")?).map_err(|x| x.to_string())?;
                let m = engine.add_my_sticker(args.first().ok_or("name")?, &bytes).map_err(|e| e.to_string())?;
                println!("{} {} {} animated={}", m.id, m.name, m.mime, m.animated);
            }
            "sticker-list" => for m in engine.my_stickers() { println!("{} {} {} animated={}", m.id, m.name, m.mime, m.animated); },
            "sticker-send" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                let name = args.get(1).ok_or("sticker name")?;
                let mine = engine.my_stickers().into_iter().find(|m| &m.name == name).ok_or("no such sticker in My stickers")?;
                let mut rx = engine.subscribe();
                let id = engine.send_sticker(&conv, "personal", &mine.id, None, &mine.name, args.get(2).map(String::as_str)).await.map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                while let Ok(ev) = rx.try_recv() { if let EngineEvent::Diagnostic(d) = ev { eprintln!("[diag] {d}"); } }
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                print_message(&m);
                if let Some(why) = engine.send_failure_reason(&id) { eprintln!("not sent yet: {why}"); }
            }
            "dm" => println!("{}", engine.open_dm(args.first().ok_or("user id")?).await.map_err(|e| e.to_string())?),
            "send" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                let text = args[1..].join(" ");
                let t0 = std::time::Instant::now();
                let id = engine.send_text(&conv, &text).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                eprintln!("send took {} ms", t0.elapsed().as_millis());
                print_message(&m);
                if m.status != "sent" {
                    return Err(format!("status {}", m.status));
                }
            }
            // send-previewed <conv> <text…>: the PHONE's own sender pipeline headless (lane embeds-parity): build every previewable link's preview
            // exactly as the composer does (cl-unfurl, copy of an expiring link's media), wait for the final ones (no platform frame grab / page
            // snapshot here: the designed picture stays), then send through embeds_finalize. Prints the content as sent (CL_CONTENT=1 shape).
            "send-previewed" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                let text = args[1..].join(" ");
                cl_sync::embeds_send::set_build_enabled(true);
                let urls = cl_sync::embeds_send::previewable_urls(&text);
                cl_sync::embeds_send::set_draft(&conv, &urls);
                for u in &urls { let _ = engine.embed_chip(u).await; let _ = engine.embed_chip_final(u, Duration::from_secs(12)).await; }
                let (n, late) = engine.embeds_finalize(&conv, &text, &[], None).await;
                eprintln!("previews {n}, late {late:?}");
                let id = engine.send_text(&conv, &text).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                println!("{}", serde_json::json!({ "id": m.id, "status": m.status, "content": serde_json::from_str::<serde_json::Value>(&m.content_json).unwrap_or_default() }));
            }
            // DEV fixtures for link embeds (lane embeds-render): send-embeds <conv> <fixture.json> sends `{type:text, text, embeds}`
            // AS GIVEN (forged / invalid embeds included: readers must drop them). Any picture written `{"file": path, "mime",
            // "width", "height"}` (thumb, author_icon, images[]) is uploaded first (≤ 12 KiB inline, else an encrypted attachment).
            // edit-embeds <message id> <fixture.json> edits your message to `{text, embeds}` (`embeds: null` leaves the field out).
            "send-embeds" | "edit-embeds" => {
                let target = args.first().ok_or("conversation / message id")?.clone();
                let raw = std::fs::read_to_string(args.get(1).ok_or("fixture.json")?).map_err(|e| e.to_string())?;
                let mut fx: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                let conv = if cmd == "send-embeds" { target.clone() } else { engine.with_store(|s| repo::message(s.conn(), &target)).map_err(|e| e.to_string())?.ok_or("no such message")?.conversation_id };
                async fn pics(engine: &Engine, conv: &str, v: &mut serde_json::Value) -> Result<(), String> {
                    if let Some(o) = v.as_object() {
                        if let Some(f) = o.get("file").and_then(|f| f.as_str()) {
                            let bytes = std::fs::read(f).map_err(|e| e.to_string())?;
                            let designed = o.get("designed").and_then(|d| d.as_bool()) == Some(true);
                            let mut img = engine.upload_embed_image(conv, &bytes, o["mime"].as_str().unwrap_or("image/webp"), o["width"].as_u64().unwrap_or(1) as u32, o["height"].as_u64().unwrap_or(1) as u32).await.map_err(|e| e.to_string())?;
                            // A designed picture (the sender drew it): the flag rides on the EmbedImage (desktop 249ebd9ff).
                            if designed { img["designed"] = serde_json::Value::Bool(true); }
                            *v = img;
                            return Ok(());
                        }
                    }
                    match v {
                        serde_json::Value::Object(o) => { for (_, x) in o.iter_mut() { Box::pin(pics(engine, conv, x)).await?; } }
                        serde_json::Value::Array(a) => { for x in a.iter_mut() { Box::pin(pics(engine, conv, x)).await?; } }
                        _ => {}
                    }
                    Ok(())
                }
                pics(&engine, &conv, &mut fx).await?;
                let text = fx["text"].as_str().ok_or("fixture.text")?.to_owned();
                if cmd == "send-embeds" {
                    let mut content = serde_json::json!({ "type": "text", "text": text });
                    if let Some(e) = fx.get("embeds").filter(|e| !e.is_null()) { content["embeds"] = e.clone(); }
                    let id = engine.send_content(&conv, content).map_err(|e| e.to_string())?;
                    engine.flush_outbox().await;
                    let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                    print_message(&m);
                } else {
                    let list = fx.get("embeds").and_then(|e| e.as_array()).cloned();
                    // `"embeds_only": true` in the fixture = a late preview (desktop lateAttach): readers leave it unmarked.
                    let only = fx.get("embeds_only") == Some(&serde_json::Value::Bool(true));
                    engine.edit_with_embeds_flagged(&target, &text, list.as_deref(), only).map_err(|e| e.to_string())?;
                    engine.flush_outbox().await;
                    println!("edited {target}");
                }
            }
            // reply <conv> <reply_to_message_id> <text…> · edit <message id> <text…> · del <message id> · safety <conv>
            "reply" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                let to = args.get(1).ok_or("reply-to id")?.clone();
                let id = engine.send_reply(&conv, &args[2..].join(" "), Some(&to)).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                print_message(&m);
            }
            "edit" => {
                let id = args.first().ok_or("message id")?.clone();
                engine.edit_message(&id, &args[1..].join(" ")).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                println!("edited {id}");
            }
            "del" => {
                let id = args.first().ok_or("message id")?.clone();
                engine.delete_message(&id).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                println!("deleted {id}");
            }
            "safety" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                println!("{}", engine.share_safety_code(&conv).await.map_err(|e| e.to_string())?);
                engine.flush_outbox().await;
            }
            // content <conv> <json>: queue any timeline content verbatim (group_update, profile_update, forged safety_number…).
            "content" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                let v: serde_json::Value = serde_json::from_str(args.get(1).ok_or("json")?).map_err(|e| e.to_string())?;
                let id = engine.send_content(&conv, v).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                println!("{id}");
            }
            "send-long" => {
                // send-long <conv> <chars>: a long message (desktop's collapse starts past 5 000).
                let conv = args.first().ok_or("conversation id")?.clone();
                let n: usize = args.get(1).and_then(|v| v.parse().ok()).ok_or("chars")?;
                let mut text = String::from("A long one. Here is a link https://cipherline.chat/privacy in the first lines.\n\n");
                let mut i = 1;
                while text.len() < n { text.push_str(&format!("Paragraph {i}: the quick brown fox jumps over the lazy dog. ")); if i % 6 == 0 { text.push('\n'); } i += 1; }
                text.truncate(n);
                let id = engine.send_text(&conv, &text).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                print_message(&m);
            }
            "seed" => {
                // seed <conv> <count> [file…]: one process, a messy mixed history (text, long, code, links,
                // replies, reactions, edits, deletes, pins, and any files given — mime guessed by extension).
                let conv = args.first().ok_or("conversation id")?.clone();
                let n: usize = args.get(1).and_then(|v| v.parse().ok()).ok_or("count")?;
                let files: Vec<PathBuf> = args[2..].iter().map(PathBuf::from).collect();
                let mut ids: Vec<String> = Vec::new();
                let mime_of = |p: &PathBuf| match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
                    "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp",
                    "mp4" => "video/mp4", "webm" => "video/webm", "mp3" => "audio/mpeg", "ogg" => "audio/ogg", "wav" => "audio/wav", "m4a" => "audio/mp4",
                    "pdf" => "application/pdf", "zip" => "application/zip", "tar" => "application/x-tar", "gz" => "application/gzip",
                    "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                    "txt" => "text/plain", _ => "application/octet-stream" }.to_owned();
                for i in 0..n {
                    while engine.send_cooldown_secs() > 0 { tokio::time::sleep(Duration::from_millis(300)).await; }
                    let id = match i % 12 {
                        3 => {
                            let mut t = format!("Long message {i}. ");
                            for k in 0..40 { t.push_str(&format!("Sentence {k} of a deliberately long paragraph so the row wraps over many lines. ")); }
                            engine.send_text(&conv, &t)
                        }
                        4 => engine.send_text(&conv, &format!("here is a snippet {i}:\n```rust\nfn main() {{\n    println!(\"hello {i}\");\n}}\n```\nand `inline code` too")),
                        5 => engine.send_text(&conv, &format!("link {i}: https://cipherline.chat/privacy and https://example.com/page/{i}")),
                        6 if !ids.is_empty() => engine.send_reply(&conv, &format!("reply {i} to an earlier message"), Some(&ids[ids.len() / 2])),
                        8 if !files.is_empty() => {
                            let src = &files[(i / 12) % files.len()];
                            let copy = home.join(format!("outgoing-{}", rand::random::<u64>()));
                            std::fs::copy(src, &copy).map_err(|e| e.to_string())?;
                            let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
                            engine.queue_attachment(&conv, copy.to_str().unwrap(), &name, &mime_of(src))
                        }
                        10 => engine.send_text(&conv, &format!("quick one {i} 😀🔥 @everyone ok?")),
                        _ => engine.send_text(&conv, &format!("message {i}: {}", "ok ".repeat(i % 7 + 1))),
                    }.map_err(|e| e.to_string())?;
                    if i % 12 == 9 { let _ = engine.react(&id, "👍", true); }
                    if i % 12 == 11 { let _ = engine.react(&id, "🎉", true); }
                    ids.push(id);
                    if i % 5 == 4 { engine.flush_outbox().await; }
                }
                engine.flush_outbox().await;
                // Churn: edit every 17th, delete every 23rd, pin every 41st (of what was just sent).
                for (i, id) in ids.iter().enumerate() {
                    while engine.send_cooldown_secs() > 0 { tokio::time::sleep(Duration::from_millis(300)).await; }
                    if i % 17 == 16 { let _ = engine.edit_message(id, &format!("message {i} (edited)")); }
                    else if i % 23 == 22 { let _ = engine.delete_message(id); }
                    else if i % 41 == 40 { let _ = engine.set_pinned(id, true); }
                }
                engine.flush_outbox().await;
                println!("seeded {} messages", ids.len());
            }
            "seed2" => {
                // seed2 <conv> <count> [start-index]: scroll-perf heavy history. A deterministic mix of everything a busy chat holds
                // (short / long / >3000-char text, replies, mentions, custom emoji, markdown + code, link previews, images of several
                // sizes in runs of 4 ("albums"), GIFs, files, voice messages, reactions, then edits / deletes / pins).
                // Env: SEED_DIR (media files: *.png *.jpg *.gif *.ogg *.pdf *.zip *.txt), SEED_MENTIONS ("id:Name,id:Name"), SEED_EMOJI ("<:n:p_id>,..").
                let conv = args.first().ok_or("conversation id")?.clone();
                let n: usize = args.get(1).and_then(|v| v.parse().ok()).ok_or("count")?;
                let start: usize = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let dir = PathBuf::from(std::env::var("SEED_DIR").map_err(|_| "SEED_DIR")?);
                let mentions: Vec<(String, String)> = std::env::var("SEED_MENTIONS").unwrap_or_default().split(',').filter_map(|p| p.split_once(':').map(|(a, b)| (a.to_owned(), b.to_owned()))).collect();
                let emoji: Vec<String> = std::env::var("SEED_EMOJI").unwrap_or_default().split(',').filter(|e| !e.is_empty()).map(|e| e.to_owned()).collect();
                let by_ext = |exts: &[&str]| -> Vec<PathBuf> {
                    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().and_then(|e| e.to_str()).map(|e| exts.contains(&e.to_lowercase().as_str())).unwrap_or(false)).collect()).unwrap_or_default();
                    v.sort(); v
                };
                let imgs = by_ext(&["png", "jpg", "jpeg"]); let gifs = by_ext(&["gif"]); let voices = by_ext(&["ogg", "m4a", "mp3"]); let docs = by_ext(&["pdf", "zip", "txt"]);
                let mime_of = |p: &PathBuf| match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
                    "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "ogg" => "audio/ogg", "m4a" => "audio/mp4", "mp3" => "audio/mpeg",
                    "pdf" => "application/pdf", "zip" => "application/zip", "txt" => "text/plain", _ => "application/octet-stream" }.to_owned();
                let mut rng: u64 = 0x9E3779B97F4A7C15 ^ (start as u64).wrapping_mul(0xBF58476D1CE4E5B9) ^ (conv.len() as u64);
                let mut next = move || { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; rng };
                let words = ["ok", "yeah", "so", "anyway", "lunch", "deploy", "the", "build", "is", "green", "again", "maybe", "tomorrow", "ship", "it", "later", "nice", "thanks", "wait", "really", "map", "pin", "cache", "fine"];
                engine.start(); let _ = engine.refresh_servers().await;   // online while seeding: a channel owner also answers key requests
                let mut ids: Vec<String> = Vec::new();
                let mut sent_files = 0usize;
                let mut i = 0usize;
                macro_rules! sentence { ($w:expr) => {{ let w = $w as usize; (0..w).map(|_| words[(next() % words.len() as u64) as usize]).collect::<Vec<_>>().join(" ") }}; }
                macro_rules! file_msg { ($src:expr) => {{ let src: &PathBuf = $src; let copy = home.join(format!("outgoing-{}", rand::random::<u64>())); std::fs::copy(src, &copy).map_err(|e| e.to_string())?; engine.queue_attachment(&conv, copy.to_str().unwrap(), src.file_name().and_then(|n| n.to_str()).unwrap_or("file"), &mime_of(src)) }}; }
                while i < n {
                    while engine.send_cooldown_secs() > 0 { tokio::time::sleep(Duration::from_millis(300)).await; }
                    let r = next() % 1000; let k = start + i;
                    let res = match r {
                        0..=359 => { let w = next() % 7 + 1; engine.send_text(&conv, &format!("{} {}", k, sentence!(w))) }
                        360..=429 => { let mut t = format!("#{k} "); for _ in 0..(8 + next() % 30) { t.push_str(&sentence!(9)); t.push_str(". "); } engine.send_text(&conv, &t) }
                        430..=444 => { let mut t = format!("Long message {k}. "); let want = 3300 + (next() % 800) as usize; while t.len() < want { t.push_str(&format!("{}. ", sentence!(12))); } engine.send_text(&conv, &t) }
                        445..=504 if !ids.is_empty() => { let to = ids[(next() % ids.len() as u64) as usize].clone(); let s = sentence!(6); engine.send_reply(&conv, &format!("reply {k}: {s}"), Some(&to)) }
                        505..=544 => { let s = sentence!(3); engine.send_text(&conv, &format!("**bold {k}** and _italic_ with a list:\n- one {s}\n- two\n- three\n> a quote line\n### heading {k}")) }
                        545..=574 => engine.send_text(&conv, &format!("snippet {k}:\n```rust\nfn main() {{\n    let x = {k};\n    println!(\"{{}}\", x * 2);\n}}\n```\nand `inline {k}`")),
                        575..=624 if !mentions.is_empty() => { let (id, name) = mentions[(next() % mentions.len() as u64) as usize].clone(); let s = sentence!(5); engine.send_text(&conv, &format!("hey <@u:{id}:{name}> {k} {s}")) }
                        625..=654 => { let e = ["😀", "🔥🔥", "😂😂😂", "👍", "🎉🎉", "🙏"][(next() % 6) as usize]; engine.send_text(&conv, e) }
                        655..=684 if !emoji.is_empty() => { let a = emoji[(next() % emoji.len() as u64) as usize].clone(); let b = emoji[(next() % emoji.len() as u64) as usize].clone(); let s = sentence!(3); engine.send_text(&conv, &format!("{a} {k} {s} {b}")) }
                        685..=724 => engine.send_text(&conv, &format!("link {k}: https://cipherline.chat/privacy and https://example.com/page/{k}")),
                        725..=794 if !imgs.is_empty() => {
                            // an "album": a run of 4 images (every third one), the sizes cycling
                            let run = if r % 3 == 0 { 4 } else { 1 };
                            let mut last = file_msg!(&imgs[sent_files % imgs.len()]);
                            for j in 1..run {
                                if let Ok(id) = &last { ids.push(id.clone()); }
                                while engine.send_cooldown_secs() > 0 { tokio::time::sleep(Duration::from_millis(300)).await; }
                                last = file_msg!(&imgs[(sent_files + j) % imgs.len()]);
                            }
                            sent_files += run; last
                        }
                        795..=809 if !gifs.is_empty() => { sent_files += 1; file_msg!(&gifs[sent_files % gifs.len()]) }
                        810..=829 if !docs.is_empty() => { sent_files += 1; file_msg!(&docs[sent_files % docs.len()]) }
                        830..=849 if !voices.is_empty() => { sent_files += 1; file_msg!(&voices[sent_files % voices.len()]) }
                        _ => { let w = next() % 14 + 2; engine.send_text(&conv, &format!("{k} {}", sentence!(w))) }
                    };
                    // The server's 5-per-3-seconds send limit can still refuse one right after the local cooldown cleared: wait it out and redo this one.
                    let id = match res { Ok(id) => id, Err(e) if e.to_string().contains("Slow down") => { tokio::time::sleep(Duration::from_millis(3500)).await; continue; } Err(e) => return Err(e.to_string()) };
                    if next() % 100 < 22 { let e = ["👍", "🎉", "❤️", "😂", "🔥"][(next() % 5) as usize]; let _ = engine.react(&id, e, true); }
                    if next() % 100 < 6 { let _ = engine.react(&id, "👀", true); }
                    ids.push(id);
                    i += 1;
                    if i % 5 == 0 { engine.flush_outbox().await; }
                    if i % 200 == 0 { eprintln!("seed2: {i}/{n}"); }
                    if i % 25 == 0 { for sv in engine.servers().unwrap_or_default() { let _ = engine.serve_key_requests(&sv.server_id).await; } }
                }
                engine.flush_outbox().await;
                for (j, id) in ids.iter().enumerate() {
                    while engine.send_cooldown_secs() > 0 { tokio::time::sleep(Duration::from_millis(300)).await; }
                    if j % 29 == 28 { let _ = engine.edit_message(id, &format!("{} (edited)", j)); }
                    else if j % 37 == 36 { let _ = engine.delete_message(id); }
                    else if j % 211 == 210 { let _ = engine.set_pinned(id, true); }
                }
                engine.flush_outbox().await;
                println!("seeded {} messages", ids.len());
            }
            "popsrv" => {
                // popsrv <name> <text channels> <huddle channels> <categories> <roles> [existing server id]: a populated
                // server (429-patient); prints id + invite code. With an id, tops up that server instead of creating one.
                macro_rules! patient { ($e:expr) => {{ let mut tries = 0; loop { match $e { Ok(v) => break v, Err(e) if e.to_string().contains("429") && tries < 40 => { tries += 1; tokio::time::sleep(Duration::from_secs(8)).await; } Err(e) => return Err(e.to_string()) } } }}; }
                let name = args.first().ok_or("name")?.clone();
                let nums: Vec<usize> = (1..5).map(|i| args.get(i).and_then(|v| v.parse().ok()).unwrap_or(2)).collect();
                let sid = match args.get(5) { Some(s) => s.clone(), None => patient!(engine.create_server(&name).await) };
                let _ = engine.refresh_server_layout(&sid).await;
                let lay = engine.server_layout(&sid);
                let have_text = lay.as_ref().map(|l| l.channels.iter().filter(|c| c.kind == "text").count()).unwrap_or(0).saturating_sub(1);
                let have_huddle = lay.as_ref().map(|l| l.channels.iter().filter(|c| c.kind == "huddle").count()).unwrap_or(0).saturating_sub(1);
                let have_cats = lay.as_ref().map(|l| l.categories.len()).unwrap_or(0);
                let mut cats: Vec<String> = Vec::new();
                for i in have_cats.saturating_sub(2)..nums[2] { cats.push(patient!(engine.create_category(&sid, &format!("Category {}", i + 1), "text").await)); }
                let hcat = if nums[1] > have_huddle { Some(patient!(engine.create_category(&sid, "Voice Rooms", "huddle").await)) } else { None };
                for i in have_text..nums[0] {
                    let cat = if cats.is_empty() { None } else { Some(cats[i % cats.len()].as_str()) };
                    let id = patient!(engine.create_channel(&sid, &format!("channel-{:02}", i + 1), "text", cat, Some("a topic for this channel"), None, None, false).await);
                    engine.mint_channel_key(&sid, &id).await;
                }
                for i in have_huddle..nums[1] { patient!(engine.create_channel(&sid, &format!("Voice {}", i + 1), "huddle", hcat.as_deref(), None, Some(8), None, false).await); }
                for i in 0..nums[3] { patient!(engine.create_role(&sid, &format!("Role {}", i + 1)).await); }
                let inv = patient!(engine.invite_create_with(&sid, None, None).await);
                println!("{}", serde_json::json!({ "server_id": sid, "invite": inv.code }));
            }
            "mkgroup" => { let ids: Vec<String> = args[1..].to_vec(); let id = engine.create_group(args.first().ok_or("title")?, &ids).await.map_err(|e| e.to_string())?; println!("{id}"); }
            "read" => { engine.start(); engine.sync_conversations().await.ok(); tokio::time::sleep(Duration::from_secs(3)).await; engine.mark_read(args.first().ok_or("conv")?).map_err(|e| e.to_string())?; engine.flush_outbox().await; tokio::time::sleep(Duration::from_secs(2)).await; println!("marked read"); }
            "chatter" => {
                // chatter <conv> <seconds> <every-ms> <label>: keep sending short messages (live arrivals while the app is in use).
                let conv = args.first().ok_or("conv")?.clone();
                let secs: u64 = args.get(1).and_then(|v| v.parse().ok()).ok_or("seconds")?;
                let every: u64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(4000);
                let label = args.get(3).cloned().unwrap_or_else(|| "live".into());
                let t0 = std::time::Instant::now(); let mut i = 0;
                engine.start();
                while t0.elapsed().as_secs() < secs {
                    i += 1;
                    let _ = engine.send_text(&conv, &format!("{label} #{i}: {}", ["are you there?", "look at this", "quick question", "ping", "lunch?", "check the doc when you can", "😂", "ok so about yesterday"][i % 8]));
                    engine.flush_outbox().await;
                    tokio::time::sleep(Duration::from_millis(every)).await;
                }
                println!("sent {i}");
            }
            // The server rail as desktop stores it (v2 JSON, `cipherline_server_rail_layout_{uid}`).
            "rail-show" => {
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                println!("{}", cl_sync::rail::serialize(&engine.rail_layout()));
            }
            // rail-set '<desktop v2 json>': write the layout exactly as a desktop would have it saved.
            "rail-set" => {
                let raw = args.join(" ");
                serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| format!("not JSON: {e}"))?;
                engine.set_setting("rail.layout", Some(&raw)).map_err(|e| e.to_string())?;
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                println!("{}", cl_sync::rail::serialize(&engine.rail_layout()));
            }
            // backup-make <file.enc> <passphrase>: write this device's encrypted backup (desktop format).
            "backup-make" => {
                let (path, pass) = (args.first().ok_or("file")?, args.get(1).ok_or("passphrase")?);
                let out = engine.backup_run(PathBuf::from(path), pass.clone(), false, 0).await.map_err(|e| e.to_string())?;
                println!("{out:?}");
            }
            // card-lib-set <library json>: write a "My styles" library exactly as desktop's secureLocalStore holds it
            // (`{"v":1,"items":[…]}`), as desktop would after the user saved styles (msg-styles test fixture: the phone
            // has no editor). card-lib-show: the library as this device reads it (re-validated).
            "card-lib-set" => {
                let raw = args.first().ok_or("json")?.clone();
                engine.with_store(|s| repo::meta_set(s.conn(), cl_sync::card_style::LIBRARY_META, &raw)).map_err(|e| e.to_string())?;
                println!("{}", engine.card_library().len());
            }
            "card-lib-show" => {
                for i in engine.card_library() { println!("{}", serde_json::json!({ "id": i.id, "name": i.name, "style": i.style })); }
            }
            // backup-restore <file.enc> <passphrase>: restore one (desktop- or phone-written); prints the rail.
            "backup-restore" => {
                let (path, pass) = (args.first().ok_or("file")?, args.get(1).ok_or("passphrase")?);
                let r = engine.backup_restore(PathBuf::from(path), pass.clone()).await.map_err(|e| e.to_string())?;
                eprintln!("restored {} messages, {} settings", r.messages, r.settings_applied);
                engine.refresh_servers().await.map_err(|e| e.to_string())?;
                println!("{}", cl_sync::rail::serialize(&engine.rail_layout()));
            }
            // srv-image <server> icon|banner <file>: set a server's icon / banner (owner).
            "srv-image" => {
                let (sid, kind, file) = (args.first().ok_or("server")?, args.get(1).ok_or("icon|banner")?, args.get(2).ok_or("file")?);
                let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
                let mime = if file.ends_with(".png") { "image/png" } else if file.ends_with(".gif") { "image/gif" } else if file.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
                engine.set_server_image(sid, kind, bytes, mime).await.map_err(|e| e.to_string())?;
                println!("ok");
            }
            // avatar-update <file> <conv...>: set this account's avatar, then announce it to each conversation the way
            // desktop does (a `profile_update` carrying the attachment id + key inside the E2EE envelope).
            "avatar-update" => {
                let bytes = std::fs::read(args.first().ok_or("file")?).map_err(|e| e.to_string())?;
                let att = engine.set_profile_image(cl_sync::own_profile::ImageKind::Avatar, bytes).await.map_err(|e| e.to_string())?;
                let kn = engine.with_store(|s| repo::meta_get(s.conn(), &format!("avatar_key:{att}"))).map_err(|e| e.to_string())?.ok_or("no key")?;
                let (k, n) = kn.split_once('.').ok_or("bad key")?;
                for conv in &args[1..] {
                    let id = engine.send_content(conv, serde_json::json!({ "type": "profile_update", "avatar_attachment_id": att, "avatar_file_key_b64": k, "avatar_file_nonce_b64": n })).map_err(|e| e.to_string())?;
                    println!("{id}");
                }
                engine.flush_outbox().await;
            }
            // banner-update <file>: set this account's profile banner (static or animated GIF / WebP; the app's cropper is skipped).
            "banner-update" => {
                let bytes = std::fs::read(args.first().ok_or("file")?).map_err(|e| e.to_string())?;
                println!("{}", engine.set_profile_image(cl_sync::own_profile::ImageKind::Banner, bytes).await.map_err(|e| e.to_string())?);
            }
            "friend-req" => { engine.send_friend_request(args.first().ok_or("tag")?).await.map_err(|e| e.to_string())?; println!("requested"); }
            "react" => {
                // react <message_id> <emoji>: add a reaction (the message must be in this home's store).
                let id = args.first().ok_or("message id")?.clone();
                let emoji = args.get(1).ok_or("emoji")?.clone();
                engine.react(&id, &emoji, true).map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                println!("reacted {emoji} to {id}");
            }
            "add-emoji" => {
                // add-emoji <name> <image file>: add a My Emoji (≤ 256 KB PNG/JPEG/WebP/GIF); prints its token.
                let name = args.first().ok_or("name")?.clone();
                let bytes = std::fs::read(args.get(1).ok_or("file")?).map_err(|e| e.to_string())?;
                let m = engine.add_my_emoji(&name, &bytes).map_err(|e| e.to_string())?;
                println!("<:{}:{}>", m.name, m.id);
            }
            // emoji-share <p_id>: the keepsake / status emoji share (hidden profile_update to friends). Prints
            // how many were queued, the outbox result after one flush and the 30-day ledger (recipient-roster lane).
            "emoji-share" => {
                let id = args.first().ok_or("emoji id")?.clone();
                engine.refresh_friends().await.map_err(|e| e.to_string())?;
                engine.sync_conversations().await.map_err(|e| e.to_string())?;
                let mut rx = engine.subscribe();
                let n = engine.share_personal_emoji_with_friends(&id);
                println!("queued {n}");
                engine.flush_outbox().await;
                // queue_control already spawned a flush; ours coalesces into it and returns at once, so give it time to finish.
                tokio::time::sleep(Duration::from_secs(4)).await;
                engine.flush_outbox().await;
                while let Ok(ev) = rx.try_recv() { if let EngineEvent::Diagnostic(d) = ev { println!("diag: {d}"); } }
                let led = engine.with_store(|s| repo::meta_get(s.conn(), "emoji_share:ledger")).map_err(|e| e.to_string())?;
                let pend = engine.with_store(|s| repo::meta_get(s.conn(), "emoji_share:pending")).map_err(|e| e.to_string())?;
                println!("ledger {}", led.unwrap_or_default());
                println!("pending {}", pend.unwrap_or_default());
            }
            // share-after <conv> <p_id> <secs>: ONE long-lived process — send a text (warms the recipient list), wait
            // (the friend registers a new device meanwhile), then share the emoji. Shows what a stale list does to
            // the share and to the 30-day ledger.
            "share-after" => {
                let conv = args.first().ok_or("conv")?.clone();
                let id = args.get(1).ok_or("emoji id")?.clone();
                let secs: u64 = args.get(2).and_then(|v| v.parse().ok()).ok_or("secs")?;
                engine.refresh_friends().await.map_err(|e| e.to_string())?;
                engine.sync_conversations().await.map_err(|e| e.to_string())?;
                engine.send_text(&conv, "share-after: warm-up text").map_err(|e| e.to_string())?;
                engine.flush_outbox().await;
                eprintln!("warm; waiting {secs}s");
                tokio::time::sleep(Duration::from_secs(secs)).await;
                let mut rx = engine.subscribe();
                println!("queued {}", engine.share_personal_emoji_with_friends(&id));
                let led = engine.with_store(|s| repo::meta_get(s.conn(), "emoji_share:ledger")).map_err(|e| e.to_string())?;
                println!("ledger right after queueing: {}", led.unwrap_or_default());
                engine.flush_outbox().await;
                // queue_control already spawned a flush; ours coalesces into it and returns at once, so give it time to finish.
                tokio::time::sleep(Duration::from_secs(4)).await;
                engine.flush_outbox().await;
                while let Ok(ev) = rx.try_recv() { if let EngineEvent::Diagnostic(d) = ev { println!("diag: {d}"); } }
                let led = engine.with_store(|s| repo::meta_get(s.conn(), "emoji_share:ledger")).map_err(|e| e.to_string())?;
                println!("ledger after the flush: {}", led.unwrap_or_default());
            }
            // otp-pool: this device's one-time-prekey pool, local (privates held) and as the server counts it.
            "otp-pool" => {
                let local = engine.with_store(|s| repo::prekey_count(s.conn(), "otp")).map_err(|e| e.to_string())?;
                let max = engine.with_store(|s| repo::max_prekey_id(s.conn(), "otp")).map_err(|e| e.to_string())?;
                let dev = engine.device_id().ok_or("not signed in")?;
                let st = engine.api_raw(cl_net::reqwest::Method::GET, &format!("/keys/status?device_id={dev}"), None::<&serde_json::Value>).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "device_id": dev, "local_otp_privates": local, "max_id": max, "server_otp_remaining": st["otp_remaining"], "server_unclaimed": st["unclaimed_prekey_ids"].as_array().map(|a| a.len()) }));
            }
            // keys-maintain: run the pool top-up now (forced).
            "keys-maintain" => println!("uploaded={}", engine.maintain_keys(true).await.map_err(|e| e.to_string())?),
            // id-watch <conv>: a fresh read of the DM's device roster + the identity verdict (a warning stands: true/false).
            "id-watch" => {
                let conv = args.first().ok_or("conv")?;
                let warned = engine.identity_watch(conv).await;
                println!("warning_standing={warned} users={:?}", engine.identity_warning_users());
            }
            // id-devices <peer user id>: the peer's devices the directory lists now (device id, identity key).
            "id-devices" => {
                for (d, p) in engine.identity_devices(args.first().ok_or("peer")?).await.map_err(|e| e.to_string())? { println!("{d} {p}"); }
            }
            // id-verify <peer> <device> <pub>: mark that device's key verified (as after comparing safety numbers).
            "id-verify" => {
                engine.mark_device_verified(args.first().ok_or("peer")?, args.get(1).ok_or("device")?, args.get(2).ok_or("pub")?).await.map_err(|e| e.to_string())?;
                println!("verified");
            }
            "emoji-image" => {
                // emoji-image <p_id>: is this personal emoji's image on this device (mine or received)?
                let id = args.first().ok_or("id")?;
                match engine.personal_emoji_image(id) {
                    Some((b, mime)) => println!("{{\"id\":\"{id}\",\"bytes\":{},\"mime\":\"{mime}\"}}", b.len()),
                    None => println!("{{\"id\":\"{id}\",\"missing\":true}}"),
                }
            }
            "send-file" => {
                let conv = args.first().ok_or("conversation id")?.clone();
                let src = PathBuf::from(args.get(1).ok_or("file")?);
                // The engine owns (and deletes) its upload copy, exactly as the apps hand it one.
                let copy = home.join(format!("outgoing-{}", rand::random::<u64>()));
                std::fs::copy(&src, &copy).map_err(|e| e.to_string())?;
                let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
                let mime = args.get(2).cloned().unwrap_or_else(|| "application/octet-stream".into());
                let mut rx = engine.subscribe();
                let id = engine.queue_attachment(&conv, copy.to_str().unwrap(), &name, &mime).map_err(|e| e.to_string())?;
                let t0 = std::time::Instant::now();
                engine.flush_outbox().await;
                while let Ok(ev) = rx.try_recv() {
                    if let EngineEvent::Media { state, progress, .. } = ev { eprintln!("[media] {state} {:.0}%", progress * 100.0); }
                }
                let m = engine.with_store(|s| repo::message(s.conn(), &id)).map_err(|e| e.to_string())?.ok_or("row vanished")?;
                eprintln!("send-file took {} ms; upload copy deleted: {}", t0.elapsed().as_millis(), !copy.exists());
                println!("{}", serde_json::json!({ "id": m.id, "status": m.status, "content": serde_json::from_str::<serde_json::Value>(&m.content_json).unwrap_or_default() }));
                if m.status != "sent" { return Err(format!("status {}", m.status)); }
            }
            "get-file" => {
                let id = args.first().ok_or("message id")?;
                let out = args.get(1).ok_or("output path")?;
                engine.sync_conversations().await.ok();
                let t0 = std::time::Instant::now();
                engine.export_media(id, out).await.map_err(|e| e.to_string())?;
                eprintln!("get-file took {} ms", t0.elapsed().as_millis());
            }
            "messages" => {
                let conv = args.first().ok_or("conversation id")?;
                let limit = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(20);
                for m in engine.with_store(|s| repo::messages(s.conn(), conv, limit)).map_err(|e| e.to_string())? {
                    let r = engine.with_store(|s| repo::reactions(s.conn(), &m.id)).unwrap_or_default();
                    print_message_with(&m, &r);
                }
            }
            "typing" => {
                // Composes for N seconds (a start every second, as a typing user would), then stops.
                let conv = args.first().ok_or("conversation id")?.clone();
                let secs: u64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(6);
                let mut rx = engine.subscribe();
                engine.start();
                while let Ok(ev) = rx.recv().await {
                    if let EngineEvent::Connection(cl_net::gateway::ConnState::Open) = ev { break; }
                }
                for _ in 0..secs {
                    engine.set_typing(&conv, true);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                engine.set_typing(&conv, false);
                tokio::time::sleep(Duration::from_millis(500)).await;
                engine.stop();
            }
            "listen" => {
                let secs: u64 = args.first().and_then(|v| v.parse().ok()).unwrap_or(60);
                let mut rx = engine.subscribe();
                // CL_ATTENTION=1: report the app as in the foreground (a phone-platform peer then shows "online on mobile").
                if std::env::var("CL_ATTENTION").as_deref() == Ok("1") { engine.set_attention(Some(true)); }
                engine.start();
                let mut printed: HashSet<String> = HashSet::new();
                let deadline = tokio::time::sleep(Duration::from_secs(secs));
                tokio::pin!(deadline);
                loop {
                    tokio::select! {
                        _ = &mut deadline => break,
                        ev = rx.recv() => match ev {
                            Ok(EngineEvent::MessagesChanged(convs)) => {
                                for conv in convs {
                                    for m in engine.with_store(|s| repo::messages(s.conn(), &conv, 50)).unwrap_or_default() {
                                        let key = format!("{}|{}|{}|{}", m.id, m.status, m.deleted, m.edited_at.as_deref().unwrap_or(""));
                                        if printed.insert(key) {
                                            print_message(&m);
                                        }
                                    }
                                }
                            }
                            Ok(EngineEvent::Typing(c)) => eprintln!("[typing] {c}: {}", engine.typing_label(&c).unwrap_or_else(|| "(nobody)".into())),
                            Ok(EngineEvent::Connection(s)) => eprintln!("[conn] {s:?}"),
                            Ok(EngineEvent::Diagnostic(d)) => eprintln!("[diag] {d}"),
                            Ok(other) => eprintln!("[event] {other:?}"),
                            Err(_) => {}
                        }
                    }
                }
                engine.stop();
            }
            "call-start" | "call-join" => {
                // The call key lives in memory, so these stay in the call (answering key requests,
                // rotating) for N seconds instead of exiting at once.
                let secs: u64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(30);
                let mut rx = engine.subscribe();
                engine.start();
                while let Ok(ev) = rx.recv().await {
                    if let EngineEvent::Connection(cl_net::gateway::ConnState::Open) = ev { break; }
                }
                let session = if cmd == "call-start" {
                    engine.start_call(args.first().ok_or("conversation id")?).await.map_err(|e| e.to_string())?
                } else {
                    // Pull first: the caller's `call_key` may be waiting in the mailbox.
                    let _ = engine.drain().await;
                    engine.accept_call(args.first().ok_or("call id")?).await.map_err(|e| e.to_string())?
                };
                println!("{}", serde_json::json!({
                    "call_id": session.call_id, "conversation_id": session.conversation_id, "livekit_url": session.livekit_url,
                    "livekit_token_len": session.livekit_token.len(), "joined": session.joined, "is_initiator": session.is_initiator,
                    "key_epoch": session.key.as_ref().map(|k| k.epoch), "key_b64": session.key.as_ref().map(|k| k.key_b64.clone()),
                }));
                // A real client reports its room once LiveKit connects; this stands in for it.
                let me = engine.user_id().unwrap_or_default();
                engine.call_room_state(&session.call_id, true, vec![me]);
                let gate = engine.call_key_gate(&session.conversation_id, &session.call_id, None);
                eprintln!("[gate] {gate:?}");
                let deadline = tokio::time::sleep(Duration::from_secs(secs));
                tokio::pin!(deadline);
                loop {
                    tokio::select! {
                        _ = &mut deadline => break,
                        ev = rx.recv() => match ev {
                            Ok(EngineEvent::CallKeyChanged { call_id, epoch, .. }) => eprintln!("[key] call {call_id} now at epoch {epoch}"),
                            Ok(EngineEvent::CallEnded { call_id }) => { eprintln!("[ended] {call_id}"); break; }
                            Ok(EngineEvent::CallSoloKick { call_id }) => eprintln!("[solo_kick] {call_id}"),
                            Ok(EngineEvent::Diagnostic(d)) => eprintln!("[diag] {d}"),
                            Ok(_) | Err(_) => {}
                        }
                    }
                }
                engine.hang_up(&session.call_id, 2).await; // never cancels from the CLI: 2 = "someone else is here"
                engine.stop();
            }
            // Server calls: `srv-calls` prints every live call you can see (seed); `srv-call spawn <huddle>`
            // / `srv-call join <call>` / `srv-call voice <channel>` [secs] [muted] [deafened] [camera]
            // stays in the call (reporting its media state) and prints roster events, then leaves.
            "srv-calls" => {
                let _ = engine.refresh_servers().await;
                for sv in engine.servers().unwrap_or_default() { let _ = engine.refresh_server_layout(&sv.server_id).await; }
                engine.refresh_voice_participants().await.map_err(|e| e.to_string())?;
                for c in engine.all_huddle_calls() {
                    println!("{}", serde_json::json!({ "kind": "huddle", "huddle_id": c.huddle_id, "call_id": c.call_id, "name": c.name, "server_id": c.server_id,
                        "members": c.members.iter().map(|m| serde_json::json!({ "user_id": m.user_id, "name": m.name, "muted": m.muted, "deafened": m.deafened, "camera": m.camera })).collect::<Vec<_>>() }));
                }
                for p in engine.voice_presence() {
                    println!("{}", serde_json::json!({ "kind": "voice", "channel_id": p.channel_id, "server_id": p.server_id, "members": p.members.iter().map(|m| serde_json::json!({ "user_id": m.user_id, "name": m.name, "muted": m.muted, "deafened": m.deafened })).collect::<Vec<_>>() }));
                }
                for b in engine.server_call_presence() { println!("{}", serde_json::json!({ "badge": b.server_id, "users": b.user_ids })); }
            }
            "srv-call" => {
                let mode = args.first().ok_or("spawn|join|voice")?.clone();
                let id = args.get(1).ok_or("id")?.clone();
                let secs: u64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(60);
                let flag = |f: &str| args.iter().any(|a| a == f);
                let mut rx = engine.subscribe();
                let _ = engine.refresh_servers().await;
                for sv in engine.servers().unwrap_or_default() { let _ = engine.refresh_server_layout(&sv.server_id).await; }
                engine.start();
                while let Ok(ev) = rx.recv().await {
                    if let EngineEvent::Connection(cl_net::gateway::ConnState::Open) = ev { break; }
                }
                let (channel, call, room) = match mode.as_str() {
                    "spawn" | "join" => {
                        let s = if mode == "spawn" { engine.spawn_huddle_call(&id).await } else { engine.join_huddle_call(&id).await }.map_err(|e| e.to_string())?;
                        println!("{}", serde_json::json!({ "call_id": s.call_id, "huddle_id": s.huddle_id, "name": s.name, "livekit_url": s.livekit_url, "livekit_token": s.livekit_token }));
                        (s.huddle_id.clone(), Some(s.call_id.clone()), s.call_id)
                    }
                    "voice" => {
                        let s = engine.join_voice(&id).await.map_err(|e| e.to_string())?;
                        println!("{}", serde_json::json!({ "session_id": s.session_id, "channel_id": s.channel_id, "livekit_url": s.livekit_url, "livekit_token": s.livekit_token }));
                        (id.clone(), None, s.session_id)
                    }
                    _ => return Err("spawn|join|voice".into()),
                };
                // The room key: the same fail-closed gate the apps use (channel key, HKDF).
                let since = cl_net::api::now_ms();
                let key = loop {
                    match engine.voice_key_gate(&channel, Some(since)) {
                        cl_sync::calls::CallKeyGate::Connect { key_b64, epoch, .. } => break Some((key_b64, epoch)),
                        cl_sync::calls::CallKeyGate::Blocked { .. } if cl_net::api::now_ms() - since > 20_000 => break None,
                        _ => tokio::time::sleep(Duration::from_millis(500)).await,
                    }
                };
                println!("{}", serde_json::json!({ "room": room, "key_epoch": key.as_ref().map(|k| k.1), "key_b64": key.as_ref().map(|k| k.0.clone()) }));
                let report = |m: bool, d: bool| engine.report_call_media(if call.is_none() { Some(&channel) } else { None }, call.as_deref(), flag("camera"), false, m, d);
                report(flag("muted"), flag("deafened"));
                let deadline = tokio::time::sleep(Duration::from_secs(secs));
                tokio::pin!(deadline);
                // After a move into another call, report the key gate of the destination every second until it connects.
                let mut moved_to: Option<(String, bool)> = None;
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        _ = &mut deadline => break,
                        _ = tick.tick() => {
                            if let Some((h, announced)) = moved_to.as_mut() {
                                if let cl_sync::calls::CallKeyGate::Connect { key_b64, epoch, .. } = engine.voice_key_gate(h, Some(cl_net::api::now_ms())) {
                                    if !*announced { *announced = true; println!("{}", serde_json::json!({ "event": "moved_key_ready", "huddle_id": h, "epoch": epoch, "key_b64": key_b64 })); }
                                }
                            }
                        }
                        ev = rx.recv() => match ev {
                            Ok(EngineEvent::VoiceStateChanged { channel_id }) => {
                                let who: Vec<String> = match &call { Some(c) => engine.huddle_calls(&channel).into_iter().find(|x| &x.call_id == c).map(|x| x.members.into_iter().map(|m| m.name.unwrap_or(m.user_id)).collect()).unwrap_or_default(),
                                    None => engine.voice_members(&channel).into_iter().map(|m| m.name.unwrap_or(m.user_id)).collect() };
                                println!("{}", serde_json::json!({ "event": "roster", "channel_id": channel_id, "in_my_call": who }));
                            }
                            Ok(EngineEvent::CallMediaState { user_id, muted, deafened, camera, server_muted, .. }) => println!("{}", serde_json::json!({ "event": "media", "user_id": user_id, "muted": muted, "deafened": deafened, "camera": camera, "server_muted": server_muted })),
                            Ok(EngineEvent::CallForceDisconnect { notice, .. }) => { println!("{}", serde_json::json!({ "event": "force_disconnect", "notice": notice })); break; }
                            Ok(EngineEvent::CallForceMove(m)) => { println!("{}", serde_json::json!({ "event": "force_move", "to": m.call_id, "huddle_id": m.huddle_id, "guest": m.guest, "notice": m.notice })); moved_to = Some((m.huddle_id.clone(), false)); }
                            Ok(EngineEvent::Diagnostic(d)) => eprintln!("[diag] {d}"),
                            Ok(_) | Err(_) => {}
                        }
                    }
                }
                match &call { Some(_) => { let c = engine.joined_huddle_call().map(|x| x.1).unwrap_or(room); let _ = engine.leave_huddle_call(&c, true).await; }
                    None => { let _ = engine.leave_voice(&channel).await; } }
                println!("{}", serde_json::json!({ "left": true }));
                engine.stop();
            }
            // `srv-move <call:ID|huddle:ID> <user_id> [secs]`: a moderator moves a member into a call (and stays online to
            // answer a guest's key request).
            "srv-move" => {
                let dest = args.first().ok_or("call:ID|huddle:ID")?.clone();
                let user = args.get(1).ok_or("user id")?.clone();
                let secs: u64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(40);
                let mut rx = engine.subscribe();
                let _ = engine.refresh_servers().await;
                for sv in engine.servers().unwrap_or_default() { let _ = engine.refresh_server_layout(&sv.server_id).await; }
                let _ = engine.refresh_voice_participants().await;
                engine.start();
                while let Ok(ev) = rx.recv().await {
                    if let EngineEvent::Connection(cl_net::gateway::ConnState::Open) = ev { break; }
                }
                let r = match dest.split_once(':') {
                    Some(("call", id)) => engine.move_call_member(id, &user).await,
                    Some(("huddle", id)) => engine.move_call_member_new(id, &user).await,
                    _ => return Err("call:ID|huddle:ID".into()),
                };
                println!("{}", serde_json::json!({ "moved": r.is_ok(), "err": r.err().map(|e| e.to_string()) }));
                tokio::time::sleep(Duration::from_secs(secs)).await;
                engine.stop();
            }
            "call-end" => {
                engine.end_call(args.first().ok_or("call id")?).await.map_err(|e| e.to_string())?;
                println!("{}", serde_json::json!({ "ended": args[0] }));
            }
            "call-listen" => {
                let secs: u64 = args.first().and_then(|v| v.parse().ok()).unwrap_or(60);
                let mut rx = engine.subscribe();
                engine.start();
                let deadline = tokio::time::sleep(Duration::from_secs(secs));
                tokio::pin!(deadline);
                loop {
                    tokio::select! {
                        _ = &mut deadline => break,
                        ev = rx.recv() => match ev {
                            Ok(EngineEvent::IncomingCall(c)) => println!("{}", serde_json::json!({
                                "event": "incoming_call", "call_id": c.call_id, "conversation_id": c.conversation_id,
                                "caller_user_id": c.caller_user_id, "caller_name": c.caller_name, "is_group": c.is_group,
                                "has_key": engine.call_key(&c.conversation_id, &c.call_id).is_some(),
                            })),
                            Ok(EngineEvent::CallRingStopped { call_id, reason }) => println!("{}", serde_json::json!({ "event": "ring_stopped", "call_id": call_id, "reason": reason.as_str() })),
                            Ok(EngineEvent::CallEnded { call_id }) => println!("{}", serde_json::json!({ "event": "call_ended", "call_id": call_id })),
                            Ok(EngineEvent::CallAnsweredElsewhere { call_id }) => println!("{}", serde_json::json!({ "event": "answered_elsewhere", "call_id": call_id })),
                            Ok(EngineEvent::CallSoloKick { call_id }) => println!("{}", serde_json::json!({ "event": "solo_kick", "call_id": call_id })),
                            Ok(EngineEvent::CallKeyChanged { call_id, epoch, .. }) => println!("{}", serde_json::json!({ "event": "key", "call_id": call_id, "epoch": epoch })),
                            Ok(EngineEvent::VoiceStateChanged { channel_id }) => println!("{}", serde_json::json!({ "event": "voice_state", "channel_id": channel_id })),
                            Ok(EngineEvent::Connection(s)) => eprintln!("[conn] {s:?}"),
                            Ok(EngineEvent::Diagnostic(d)) => eprintln!("[diag] {d}"),
                            Ok(_) | Err(_) => {}
                        }
                    }
                }
                engine.stop();
            }
            _ => usage(),
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}


// ── proximity sign-in (`near`) ────────────────────────────────────────────────────────────

/// Test-only Bluetooth: two cl-cli processes "hear" each other through a directory (`--ble-shim DIR`): an advertiser writes
/// `<pid>.adv` holding its UUID, a scanner reads every other `*.adv`. Not a radio; cl-cli is never part of a mobile build.
struct CliPlatform {
    shim: Option<PathBuf>,
    ble_off: bool,
    /// `--ble-state denied|denied-permanently|off`: report that adapter state instead (until `--grant-after-ms` flips it to usable).
    ble_state: std::sync::Mutex<Option<cl_sync::near::BleAdapter>>,
    bio_yes: bool,
    engine: std::sync::Mutex<Option<std::sync::Weak<Engine>>>,
    scanning: Arc<std::sync::atomic::AtomicBool>,
}

impl CliPlatform {
    fn adv_file(&self) -> Option<PathBuf> { self.shim.as_ref().map(|d| d.join(format!("{}.adv", std::process::id()))) }
}

impl cl_sync::near::NearPlatform for CliPlatform {
    fn ble_adapter(&self) -> cl_sync::near::BleAdapter {
        if let Some(a) = *self.ble_state.lock().unwrap() { return a; }
        if self.ble_off { cl_sync::near::BleAdapter::Off } else if self.shim.is_some() { cl_sync::near::BleAdapter::Usable } else { cl_sync::near::BleAdapter::Unsupported }
    }
    fn ble_advertise_start(&self, uuid: &str) { if let Some(f) = self.adv_file() { let _ = std::fs::create_dir_all(f.parent().unwrap()); let _ = std::fs::write(f, uuid); } }
    fn ble_advertise_stop(&self) { if let Some(f) = self.adv_file() { let _ = std::fs::remove_file(f); } }
    fn ble_scan_start(&self) {
        let (Some(dir), Some(me)) = (self.shim.clone(), self.engine.lock().unwrap().clone()) else { return };
        self.scanning.store(true, std::sync::atomic::Ordering::SeqCst);
        let flag = self.scanning.clone();
        let own = format!("{}.adv", std::process::id());
        std::thread::spawn(move || {
            while flag.load(std::sync::atomic::Ordering::SeqCst) {
                if let (Ok(rd), Some(e)) = (std::fs::read_dir(&dir), me.upgrade()) {
                    for f in rd.flatten() {
                        if f.file_name().to_string_lossy() != own { if let Ok(u) = std::fs::read_to_string(f.path()) { e.near_ble_seen(u.trim()); } }
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
    fn ble_scan_stop(&self) { self.scanning.store(false, std::sync::atomic::Ordering::SeqCst); }
    fn interfaces(&self) -> Vec<cl_sync::near::NetIface> {
        use cl_near::onlink::InterfaceProvider;
        cl_near::onlink::SystemInterfaces.interfaces().into_iter().map(|i| cl_sync::near::NetIface { index: i.index, name: i.name, addr: i.addr, prefix_len: i.prefix_len }).collect()
    }
    fn request_biometric(&self, id: &str, reason: &str) {
        eprintln!("[biometric] {reason}: simulated {}", if self.bio_yes { "yes" } else { "no" });
        if let Some(e) = self.engine.lock().unwrap().as_ref().and_then(|w| w.upgrade()) {
            e.near_biometric_result(id, if self.bio_yes { cl_sync::near::BioOutcome::Passed } else { cl_sync::near::BioOutcome::Cancelled });
        }
    }
}

/// `near <role> [options]` — every role headless; prints one JSON line per state change and exits on a final state.
///   near show-code [--typed]            new device shows a code (the `qr_text` / `typed_code` fields are the "screen")
///   near scan-invite <qr text>          new device "scans" an approver's invite by pasting its text
///   near approve-scan <qr text>         approver "scans" a new device's code by pasting its text
///   near approve-typed <XXXX-XXXX>      approver types the code
///   near show-invite                    approver shows an invite
///   near own-request <device id>        settings transfer: ask another of this account's devices for its history
/// Options: --transfer (approve and transfer) --approve-after-ms N (approve N ms after the sheet is up) --deny (own-hold: answer "not now") --no-attachments --biometric yes|no --confirm (new device: Continue on the account)
///   --ble-shim DIR (test-only Bluetooth through a directory) --no-ble --no-lan --phone --desktop --os NAME --no-finish
///   Permission pop-up states: --ble-state denied|denied-permanently|off  --local-network denied|denied-permanently|firewall  --permission-grace-secs N  --grant-after-ms N
/// Local-network loopback (two processes on one machine) needs a build with `--features near-loopback` and `--loopback`.
/// `near-fake-server ADDR` runs the in-process fake of the server's near routes (needs `--features near-loopback`);
/// `near-fake-enroll USER DEVICE [--new]` gives this home an identity and registers it with the fake (`--new`: provision only).
async fn near_cmd(engine: &Arc<Engine>, cmd: &str, args: &[String]) -> Result<(), String> {
    #[cfg(feature = "near-loopback")]
    {
        if cmd == "near-fake-server" {
            let addr = args.first().cloned().unwrap_or_else(|| "127.0.0.1:3777".into());
            let f = cl_sync::near::fake::FakeServer::start_on(&addr, true, Duration::from_secs(120)).await.map_err(|e| e.to_string())?;
            // Passkey / recovery side (fake/auth.rs): `--account NAME PASSWORD USER_ID` adds a sign-in account (an authenticator app accepting 123456 and the
            // backup code `bkup-bkup-bkup-bk`; `--no-authenticator` makes it an e-mail-code account, code 424242). Server switches: `--wait-secs N` (the
            // recovery wait, default 86400), `--idle` (no approved device seen lately), `--no-passkeys`, `--require-factor`, `--no-enforce`, `--revoke-others`.
            // Server v14: `--bind-enforce` (device routes need the session that registered the device: `403 device_session_required` otherwise),
            // `--pin-window-ms N` (the scan's provisional pin, default 10000), `--new-passkey-secs N` (a passkey younger than this WAITS on a new
            // device, `recovery_passkey`; default 0 = off), `--max-opens N` (recoveries per day, default 3; the 4th is `recovery_limit`).
            let a: Vec<&String> = args.iter().collect();
            if let Some(i) = a.iter().position(|x| x.as_str() == "--account") {
                let (name, pw, uid) = (a.get(i + 1).ok_or("--account NAME PASSWORD USER_ID")?, a.get(i + 2).ok_or("--account NAME PASSWORD USER_ID")?, a.get(i + 3).ok_or("--account NAME PASSWORD USER_ID")?);
                let totp = !args.iter().any(|x| x == "--no-authenticator");
                f.auth(|s| s.add_account(cl_sync::near::fake::Account { user_id: (*uid).clone(), username: (*name).clone(), email: format!("{name}@example.test"), password: (*pw).clone(),
                    totp_code: totp.then(|| "123456".into()), backup_code: totp.then(|| "bkup-bkup-bkup-bk".into()), email_verified: true }));
            }
            let secs = args.iter().position(|x| x == "--wait-secs").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<i64>().ok());
            f.auth(|s| {
                if let Some(n) = secs { s.recovery_wait_ms = n * 1000; }
                s.idle = args.iter().any(|x| x == "--idle");
                s.passkeys_enabled = !args.iter().any(|x| x == "--no-passkeys");
                s.factor_required = args.iter().any(|x| x == "--require-factor");
                s.enforce = !args.iter().any(|x| x == "--no-enforce");
                s.revokes_others = args.iter().any(|x| x == "--revoke-others");
                let num = |f: &str| args.iter().position(|x| x == f).and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<i64>().ok());
                if let Some(n) = num("--new-passkey-secs") { s.new_passkey_ms = n * 1000; }
                if let Some(n) = num("--max-opens") { s.max_opens = n.max(0) as u32; }
            });
            f.set_bind_enforce(args.iter().any(|x| x == "--bind-enforce"));
            if let Some(n) = args.iter().position(|x| x == "--pin-window-ms").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u64>().ok()) { f.set_pin_window(Duration::from_millis(n)); }
            println!("{}", serde_json::json!({ "fake_near_server": format!("http://{}:{}/v1", addr.rsplit_once(':').map(|(h, _)| h).unwrap_or("127.0.0.1"), f.port),
                "control": "cl-cli near-fake-ctl <url> '{\"touch\":\"dev-A\"}' (see tools/cl-cli: near-fake-ctl)" }));
            std::future::pending::<()>().await;
        }
        if cmd == "near-fake-enroll" {
            let (u, d) = (args.first().ok_or("user")?, args.get(1).ok_or("device")?);
            cl_sync::near::fake::enrol(engine, u, d, args.iter().any(|a| a == "--new")).await.map_err(|e| e.to_string())?;
            println!("{}", serde_json::json!({ "enrolled": d, "identity": engine.identity_pub_b64().ok() }));
            return Ok(());
        }
    }
    #[cfg(not(feature = "near-loopback"))]
    if cmd != "near" { return Err("rebuild with --features near-loopback".into()); }
    let flag = |f: &str| args.iter().any(|a| a == f);
    let opt = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let positional: Vec<&String> = { let mut v = vec![]; let mut skip = false; for a in args { if skip { skip = false; continue } if matches!(a.as_str(), "--ble-shim" | "--biometric" | "--os" | "--ble-state" | "--local-network" | "--grant-after-ms" | "--permission-grace-secs" | "--approve-after-ms") { skip = true; continue } if !a.starts_with("--") { v.push(a) } } v };
    let role = positional.first().map(|s| s.as_str()).ok_or("role: show-code | scan-invite | approve-scan | approve-typed | show-invite | own-request | own-hold")?;
    let phone = flag("--phone") || !flag("--desktop");
    let ble_on = !flag("--no-ble");
    let lan_on = !flag("--no-lan");
    let platform = Arc::new(CliPlatform {
        shim: opt("--ble-shim").map(PathBuf::from), ble_off: !ble_on,
        ble_state: std::sync::Mutex::new(opt("--ble-state").map(|v| match v.as_str() {
            "denied" => cl_sync::near::BleAdapter::Denied, "denied-permanently" => cl_sync::near::BleAdapter::DeniedPermanently, _ => cl_sync::near::BleAdapter::Off })),
        bio_yes: opt("--biometric").as_deref() != Some("no"),
        engine: std::sync::Mutex::new(Some(Arc::downgrade(engine))), scanning: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    let caps = cl_sync::near::NearCaps {
        phone, os: cl_sync::near::NearOs::parse(&opt("--os").unwrap_or_else(|| if phone { "android".into() } else { "linux".into() })),
        ble_adv: phone && ble_on, ble_scan: ble_on, lan_listen: lan_on, lan_dial: lan_on, concurrent: false,
    };
    let mut cfg = cl_sync::near::NearConfig::new(caps);
    cfg.finish_sign_in = !flag("--no-finish");
    cfg.work_dir = Some(engine_home_work());
    #[cfg(feature = "near-loopback")]
    if flag("--loopback") { cfg.tune = cfg.tune.allow_loopback(); }
    if let Some(g) = opt("--permission-grace-secs").and_then(|v| v.parse::<u64>().ok()) { cfg.tune.permission_grace = Duration::from_secs(g); }
    // Permission states for the pop-up, no real permission needed: `--local-network denied|denied-permanently|firewall`; `--grant-after-ms N` fixes everything N ms
    // after the session starts (Bluetooth becomes usable, the local network granted), as a person allowing it in the system dialog would.
    if let Some(l) = opt("--local-network") { engine.near_set_local_network(cl_sync::near::LocalNetwork::parse(&l.replace('-', "_"))); }
    let grant_after: Option<u64> = opt("--grant-after-ms").and_then(|v| v.parse().ok());
    let platform2 = platform.clone();
    engine.near_configure(platform, cfg);
    // The own-device transfer rides the message pipeline (near_offer / near_answer / near_msg): without the sync loop a cl-cli RECEIVER never hears the sender's answer
    // and sits in awaiting_approval for ever (found live against the real server, near-e2e).
    if matches!(role, "own-request" | "own-hold") { engine.start(); }
    let tail = |i: usize| positional.get(i).map(|s| s.as_str()).ok_or("missing argument");
    match role {
        "show-code" => engine.near_show_code(flag("--typed")),
        "scan-invite" => engine.near_scan_invite(tail(1)?),
        "approve-scan" => engine.near_approve_scan(tail(1)?),
        "approve-typed" => engine.near_approve_typed(tail(1)?),
        "show-invite" => engine.near_show_invite(),
        "own-request" => engine.near_own_request(tail(1)?),
        // the holder side: wait for another device of this account to ask (needs --approve --transfer to answer), then the loop below follows the session
        "own-hold" => Ok(()),
        other => return Err(format!("unknown near role {other}")),
    }.map_err(|e| e.to_string())?;
    if let Some(ms) = grant_after {
        let e2 = engine.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            *platform2.ble_state.lock().unwrap() = None;
            e2.near_set_local_network(cl_sync::near::LocalNetwork::Granted);
            e2.near_permissions_changed();
        });
    }
    let mut rx = engine.near_subscribe();
    let (mut last_rev, mut approved, mut confirmed) = (u64::MAX, false, false);
    // `--pause-after BYTES [--pause-ms MS]`: pause this side once that many bytes moved, resume after MS (default 800) — contract 11.9.
    let pause_after: Option<u64> = opt("--pause-after").and_then(|v| v.parse().ok());
    let pause_ms: u64 = opt("--pause-ms").and_then(|v| v.parse().ok()).unwrap_or(800);
    let mut paused_once = false;
    loop {
        let st = rx.borrow_and_update().clone();
        if st.rev != last_rev {
            last_rev = st.rev;
            println!("{}", serde_json::json!({
                "phase": st.phase.as_str(), "role": format!("{:?}", st.role), "code": st.code.as_ref().map(|c| serde_json::json!({ "qr_text": c.qr_text, "typed_code": c.typed_code })),
                "peer": st.peer.as_ref().map(|p| &p.label), "checking": st.checking.map(|p| p.as_str()), "proven": st.proven.map(|p| p.as_str()), "hint": st.hint.map(|h| h.as_str()),
                "offer": st.offer.as_ref().map(|o| serde_json::json!({ "history_allowed": o.history_allowed, "available": o.available, "total_bytes": o.total_bytes, "text_bytes": o.text_bytes })),
                "transfer": st.transfer.map(|t| serde_json::json!({ "sending": t.sending, "bytes_done": t.bytes_done, "bytes_total": t.bytes_total, "paused": t.paused, "reconnecting": t.reconnecting })),
                "paused": st.paused.map(|p| p.as_str()),
                "identity": st.identity.as_ref().map(|i| &i.username), "refusal": st.refusal.map(|r| r.as_str()), "failure": st.failure, "message": st.message,
                "ble": st.ble_cause, "lan": st.lan_cause,
                "needs": st.needs.iter().map(|n| serde_json::json!({ "what": n.what, "code": n.code, "action": n.action })).collect::<Vec<_>>(), "done": st.done.as_ref().map(|d| serde_json::json!({ "messages": d.messages, "no_history": d.no_history })),
            }));
        }
        use cl_sync::near::Phase as P;
        match st.phase {
            P::AwaitingApproval if !approved && matches!(st.role, cl_sync::near::Role::Approver | cl_sync::near::Role::OwnSender) && (flag("--approve") || flag("--transfer")) && st.offer.as_ref().is_some_and(|o| !o.estimating) => {
                approved = true;
                // `--approve-after-ms N` (xfer-bg): approve N ms after the sheet is up, as a person typing the authenticator code the desktop's gate asks for.
                let cmd = cl_sync::near::NearCommand::Approve { transfer: flag("--transfer"), include_attachments: !flag("--no-attachments") };
                match opt("--approve-after-ms").and_then(|v| v.parse::<u64>().ok()) {
                    Some(ms) => { let e2 = engine.clone(); eprintln!("[cl-cli] approving in {ms} ms"); tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(ms)).await; eprintln!("[cl-cli] approving now"); e2.near_command(cmd); }); }
                    None => { engine.near_command(cmd); }
                }
            }
            // `--deny`: the holder says "Not now" (the requester's "said not now" screen).
            P::AwaitingApproval if !approved && matches!(st.role, cl_sync::near::Role::OwnSender) && flag("--deny") => {
                approved = true;
                engine.near_command(cl_sync::near::NearCommand::Deny);
            }
            P::Approved if !confirmed && st.identity.is_some() && flag("--confirm") => { confirmed = true; engine.near_command(cl_sync::near::NearCommand::ConfirmIdentity); }
            P::Done | P::Refused | P::Expired | P::Failed | P::Cancelled => {
                // The last control message (e.g. a holder's "not now" answer) rides the outbox: deliver it before the process exits.
                engine.flush_outbox().await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                return if st.phase == P::Done { Ok(()) } else { Err(format!("ended: {}", st.phase.as_str())) };
            }
            _ if !paused_once && pause_after.is_some_and(|n| st.transfer.is_some_and(|t| t.bytes_done >= n && t.bytes_done < t.bytes_total)) => {
                paused_once = true;
                engine.near_command(cl_sync::near::NearCommand::Pause);
                let e2 = engine.clone();
                tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(pause_ms)).await; e2.near_command(cl_sync::near::NearCommand::Resume); });
            }
            _ => {}
        }
        if tokio::time::timeout(Duration::from_secs(300), rx.changed()).await.is_err() { return Err("timed out".into()); }
    }
}

fn engine_home_work() -> PathBuf { std::env::temp_dir().join(format!("cl-near-work-{}", std::process::id())) }


// ── passkeys and recovery (`passkey`, `recover`, `near-fake-ctl`) ─────────────────────────────────

fn print_json(v: serde_json::Value) { println!("{v}"); }

fn recovery_json(s: &cl_sync::recovery::RecoveryState) -> serde_json::Value {
    serde_json::json!({
        "phase": s.phase.as_str(), "route": s.route, "code_kind": s.code_kind, "has_passkey_options": s.passkey_options_json.is_some(), "device_id": s.device_id,
        "is_recovery": s.is_recovery, "due_at_ms": s.due_at_ms, "remaining_s": s.remaining_s, "ready": s.ready, "approval_code": s.approval_code, "completed_by": s.completed_by,
        "offer_sign_out_others": s.offer_sign_out_others, "email": s.email, "error_code": s.error_code, "error_message": s.error_message, "notice": s.notice, "denied_until_ms": s.denied_until_ms,
    })
}

fn err_json(e: &cl_sync::passkeys::AuthError) -> serde_json::Value {
    match e {
        cl_sync::passkeys::AuthError::Refused { code, message, retry_after_s } => serde_json::json!({ "error": { "kind": "refused", "code": code, "message": message, "retry_after_s": retry_after_s } }),
        cl_sync::passkeys::AuthError::Network(m) => serde_json::json!({ "error": { "kind": "network", "message": m } }),
        cl_sync::passkeys::AuthError::Internal(m) => serde_json::json!({ "error": { "kind": "internal", "message": m } }),
    }
}

/// The software authenticator that plays the platform for `passkey add` and `recover passkey`: its credentials live in `<home>/soft-authenticator.json`,
/// or in the file `CL_SOFT_AUTHENTICATOR` names (use one file for the approver home and the new-device home: it is "the person's phone passkey store").
/// A dev tool: plaintext seeds. Needs a build with `--features near-loopback`.
#[cfg(feature = "near-loopback")]
fn soft_path(home: &std::path::Path) -> PathBuf { std::env::var_os("CL_SOFT_AUTHENTICATOR").map(PathBuf::from).unwrap_or_else(|| home.join("soft-authenticator.json")) }
#[cfg(feature = "near-loopback")]
fn soft_load(home: &std::path::Path) -> cl_sync::near::fake::soft::SoftAuthenticator {
    std::fs::read_to_string(soft_path(home)).ok().and_then(|j| cl_sync::near::fake::soft::SoftAuthenticator::from_json(&j)).unwrap_or_default()
}

/// `passkey <list|status|dismiss|add|rename|remove|codes>` (signed in, on an approved device) and
/// `recover <passkey|password|state|refresh|open-wait|cancel|reset|alerts|deny>`; one JSON object per result, `{"error":{"code":...}}` on a refusal.
///
///   passkey add [--code C | --password PW] [--label L] [--uv no] [--origin O]   software authenticator creates a passkey
///   passkey remove ID [--code C | --password PW]       passkey rename ID LABEL       passkey list | status | dismiss | codes
///   recover passkey [IDENTIFIER] [--uv no] [--rewind]  new device: passkey sign-in with the software authenticator
///   recover password IDENT PASSWORD [--code C | --backup C | --email-code] [--wait]   new device: password, then the code, then (--wait) polls the wait
///   recover state | refresh | open-wait | cancel | reset     recover alerts | deny DEVICE_ID    (existing device)
///   near-fake-ctl URL JSON    drive the fake server from outside: {"touch":"dev-A"} {"expire_pending":true} {"drop_challenges":true} {"set":{"recovery_wait_ms":5000,"idle":true,"bind_enforce":true,"pin_window_ms":2000,"new_passkey_ms":3600000,"max_opens":3,...}} {"unbind_sessions":true} {"events":true}
async fn auth_cmd(engine: &Arc<Engine>, home: &std::path::Path, cmd: &str, args: &[String]) -> Result<(), String> {
    let _ = home;
    let flag = |f: &str| args.iter().any(|a| a == f);
    let opt = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let positional: Vec<&String> = { let mut v = vec![]; let mut skip = false; for a in args { if skip { skip = false; continue } if matches!(a.as_str(), "--code" | "--password" | "--label" | "--uv" | "--origin" | "--backup") { skip = true; continue } if !a.starts_with("--") { v.push(a) } } v };
    let sub = positional.first().map(|s| s.as_str()).unwrap_or("");
    let at = |i: usize| positional.get(i).map(|s| s.as_str()).ok_or_else(|| "missing argument".to_owned());
    let step = || cl_sync::passkeys::StepUp { code: opt("--code"), password: opt("--password") };
    if cmd == "near-fake-ctl" {
        let (url, body) = (args.first().ok_or("near-fake-ctl URL JSON")?, args.get(1).ok_or("near-fake-ctl URL JSON")?);
        let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
        let r = reqwest_post(&format!("{}/__test/auth", url.trim_end_matches('/')), &v).await?;
        print_json(r);
        return Ok(());
    }
    if cmd == "passkey" {
        match sub {
            "codes" => print_json(serde_json::json!({ "codes": cl_sync::passkeys::codes::ALL })),
            "list" => match engine.passkeys_list().await {
                Ok(l) => print_json(serde_json::json!({ "passkeys": l.iter().map(|p| serde_json::json!({ "id": p.id, "label": p.label, "flagged": p.flagged, "last_used_at": p.last_used_at, "backed_up": p.backed_up })).collect::<Vec<_>>() })),
                Err(e) => { print_json(err_json(&e)); return Err(e.to_string()) }
            },
            "status" | "dismiss" => {
                let r = if sub == "status" { engine.recovery_factor_status().await } else { engine.recovery_factor_prompt_dismiss().await };
                match r { Ok(f) => print_json(serde_json::json!({ "known": f.known, "has_factor": f.has_factor, "factors": f.factors, "passkeys_enabled": f.passkeys_enabled, "factor_required": f.factor_required,
                    "needs_factor": f.needs_factor, "prompt_due": f.prompt_due, "dismissible": f.dismissible, "snoozed_until_ms": f.snoozed_until_ms, "step_up": f.step_up })), Err(e) => { print_json(err_json(&e)); return Err(e.to_string()) } }
            }
            "rename" => match engine.passkey_rename(at(1)?, at(2)?).await { Ok(p) => print_json(serde_json::json!({ "id": p.id, "label": p.label })), Err(e) => { print_json(err_json(&e)); return Err(e.to_string()) } },
            "remove" => match engine.passkey_remove(at(1)?, &step()).await { Ok(()) => print_json(serde_json::json!({ "removed": at(1)? })), Err(e) => { print_json(err_json(&e)); return Err(e.to_string()) } },
            // A harness for an app under test (near-android-3): answer the ceremony options the app wrote to a file with the software authenticator and
            // print the credential JSON (the app's DEV `near_softpk` bridge reads it back). `req-get*.json` / `--get` = a sign-in, else a registration.
            #[cfg(feature = "near-loopback")]
            "soft-answer" => {
                let path = at(1)?;
                let opts = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                let mut soft = soft_load(home);
                if let Some(o) = opt("--origin") { soft.origin = o; }
                soft.uv = opt("--uv").as_deref() != Some("no");
                let resp = if path.contains("req-get") || flag("--get") { soft.get(&opts)? } else { soft.create(&opts)? };
                std::fs::write(soft_path(home), soft.to_json()).map_err(|e| e.to_string())?;
                println!("{resp}");
            }
            #[cfg(feature = "near-loopback")]
            "add" => {
                let mut soft = soft_load(home);
                if let Some(o) = opt("--origin") { soft.origin = o; }
                soft.uv = opt("--uv").as_deref() != Some("no");
                let c = match engine.passkey_register_begin(&step()).await { Ok(c) => c, Err(e) => { print_json(err_json(&e)); return Err(e.to_string()) } };
                let resp = soft.create(&c.options_json)?;
                match engine.passkey_register_finish(&resp, opt("--label").as_deref()).await {
                    Ok(p) => { std::fs::write(soft_path(home), soft.to_json()).map_err(|e| e.to_string())?; print_json(serde_json::json!({ "added": { "id": p.id, "label": p.label } })) }
                    Err(e) => { print_json(err_json(&e)); return Err(e.to_string()) }
                }
            }
            #[cfg(not(feature = "near-loopback"))]
            "add" => return Err("passkey add needs the software authenticator: rebuild with --features near-loopback".into()),
            _ => return Err("passkey list | status | dismiss | add | rename ID LABEL | remove ID | codes".into()),
        }
        return Ok(());
    }
    // ── recover ──
    let show = |engine: &Engine| print_json(recovery_json(&engine.recovery_state()));
    let fail = |e: cl_sync::passkeys::AuthError| -> String { print_json(err_json(&e)); e.to_string() };
    match sub {
        "state" => show(engine),
        "refresh" => { engine.recovery_refresh().await.map_err(fail)?; show(engine) }
        "open-wait" => { engine.recovery_open_wait().await.map_err(fail)?; show(engine) }
        "cancel" => { engine.recovery_cancel().await; show(engine) }
        "reset" => { engine.recovery_reset(); show(engine) }
        "alerts" => {
            let l = engine.recovery_alerts().await.map_err(fail)?;
            print_json(serde_json::json!({ "alerts": l.iter().map(|a| serde_json::json!({ "device_id": a.device_id, "device_name": a.device_name, "platform": a.platform, "remaining_s": a.remaining_s, "due_at_ms": a.due_at_ms, "requested_at": a.requested_at })).collect::<Vec<_>>() }));
        }
        "deny" => { engine.recovery_deny(at(1)?).await.map_err(fail)?; print_json(serde_json::json!({ "denied": at(1)? })) }
        #[cfg(feature = "near-loopback")]
        "passkey" => {
            let mut soft = soft_load(home);
            soft.uv = opt("--uv").as_deref() != Some("no");
            if flag("--rewind") { for id in soft.credential_ids() { soft.rewind_counter(&id); } }
            engine.recovery_begin_passkey(positional.get(1).map(|s| s.as_str())).await.map_err(fail)?;
            let opts = engine.recovery_state().passkey_options_json.ok_or("no options")?;
            let resp = soft.get(&opts)?;
            std::fs::write(soft_path(home), soft.to_json()).map_err(|e| e.to_string())?;
            engine.recovery_passkey_finish(&resp).await.map_err(fail)?;
            show(engine);
        }
        #[cfg(not(feature = "near-loopback"))]
        "passkey" => return Err("recover passkey needs the software authenticator: rebuild with --features near-loopback".into()),
        "password" => {
            engine.recovery_begin_password(at(1)?, at(2)?).await.map_err(fail)?;
            show(engine);
            if engine.recovery_state().phase == cl_sync::recovery::RecoveryPhase::NeedsCode {
                if let Some(c) = opt("--backup") { engine.recovery_submit_code(&c, true).await.map_err(fail)?; }
                else if let Some(c) = opt("--code") { engine.recovery_submit_code(&c, false).await.map_err(fail)?; }
                else if flag("--email-code") { engine.recovery_submit_code("424242", false).await.map_err(fail)?; }
                else { return Ok(()); } // the code screen: a code needs a second flag; this process cannot ask the person
                show(engine);
            }
            if flag("--wait") {
                let mut last = String::new();
                for _ in 0..3600 {
                    let s = engine.recovery_refresh().await.map_err(fail)?;
                    let j = recovery_json(&s).to_string();
                    if j != last { println!("{j}"); last = j; }
                    if !matches!(s.phase, cl_sync::recovery::RecoveryPhase::Waiting) { break; }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
        _ => return Err("recover passkey [ID] | password IDENT PW [--code C|--backup C|--email-code] [--wait] | state | refresh | open-wait | cancel | reset | alerts | deny DEVICE_ID".into()),
    }
    Ok(())
}

/// A tiny JSON POST for `near-fake-ctl` (the fake speaks plain HTTP/1.1 on loopback / LAN).
async fn reqwest_post(url: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.strip_prefix("http://").ok_or("http:// only")?;
    let (hostport, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    let mut sock = tokio::net::TcpStream::connect(hostport).await.map_err(|e| e.to_string())?;
    let b = body.to_string();
    sock.write_all(format!("POST {path} HTTP/1.1\r\nHost: {hostport}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).as_bytes()).await.map_err(|e| e.to_string())?;
    // the fake keeps the connection alive: read the head, then exactly Content-Length bytes
    let mut buf: Vec<u8> = Vec::new();
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
        let mut tmp = [0u8; 4096];
        let n = sock.read(&mut tmp).await.map_err(|e| e.to_string())?;
        if n == 0 { return Err("closed".into()); }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    while buf.len() < head_end + len {
        let mut tmp = [0u8; 4096];
        let n = sock.read(&mut tmp).await.map_err(|e| e.to_string())?;
        if n == 0 { break; }
        buf.extend_from_slice(&tmp[..n]);
    }
    let json = String::from_utf8_lossy(&buf[head_end..]).to_string();
    let json = json.as_str();
    serde_json::from_str(json).map_err(|e| e.to_string())
}
