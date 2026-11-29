//! Wire compatibility with DESKTOP, proven against desktop's own code: `test-vectors/annotation-desktop.json` is produced by
//! running `apps/desktop/src/utils/annotationCodec.ts` / `annotationTransport.ts` / `annotationStore.ts` (unmodified, bundled
//! with esbuild, run in Node — generator in docs/handoff/annotation.md). Every desktop-encoded message must decode here and
//! re-encode to the same JSON; every raw payload must be accepted / rejected exactly as desktop's decoder does.
use cl_sync::annotation::codec::{chunk_snapshot, decode, to_json, Body, MAX_PAYLOAD_BYTES};
use serde_json::Value;

const ROOM: &str = "0b7f6d1e-room";

fn vectors() -> Value {
    let path = format!("{}/../../test-vectors/annotation-desktop.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Same JSON value (numbers compared as f64): V8 prints 1e-7 where Rust prints 0.0000001.
fn same_json(a: &str, b: &str) -> bool {
    fn norm(v: Value) -> Value {
        match v {
            Value::Number(n) => Value::String(format!("{:e}", n.as_f64().unwrap())),
            Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
            Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, norm(v))).collect()),
            v => v,
        }
    }
    norm(serde_json::from_str(a).unwrap()) == norm(serde_json::from_str(b).unwrap())
}

#[test]
fn every_message_desktop_encodes_decodes_here_and_reencodes_identically() {
    let v = vectors();
    let enc = v["encoded"].as_array().unwrap();
    assert_eq!(enc.len(), 9);
    for e in enc {
        let json = e["json"].as_str().unwrap();
        let m = decode(json.as_bytes(), ROOM).unwrap_or_else(|| panic!("rejected desktop's {json}"));
        assert_eq!(m.kind(), e["t"].as_str().unwrap());
        let ours = to_json(&m);
        if json.contains("e-") {
            assert!(same_json(&ours, json), "{ours} vs {json}");
        } else {
            assert_eq!(ours, json, "byte-identical to desktop");
        }
    }
    for json in v["diff"].as_array().unwrap() {
        let json = json.as_str().unwrap();
        assert_eq!(to_json(&decode(json.as_bytes(), ROOM).unwrap()), json);
    }
}

#[test]
fn accepts_and_rejects_exactly_what_desktop_does() {
    let v = vectors();
    let cases = v["decoded"].as_array().unwrap();
    assert!(cases.len() >= 30);
    for c in cases {
        let label = c["label"].as_str().unwrap();
        let payload = c["payload"].as_str().unwrap();
        let ours = decode(payload.as_bytes(), ROOM);
        assert_eq!(ours.is_some(), c["accepted"].as_bool().unwrap(), "{label}: desktop accepted={}", c["accepted"]);
        if let (Some(m), Some(re)) = (ours, c["reencoded"].as_str()) {
            assert!(same_json(&to_json(&m), re), "{label}");
        }
    }
}

#[test]
fn desktop_snapshot_parts_decode_and_our_chunking_matches_byte_for_byte() {
    let v = vectors();
    let parts: Vec<&str> = v["snapshots"][0]["parts"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    assert!(parts.len() > 1);
    let mut strokes = Vec::new();
    let mut ids = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        assert!(p.len() <= MAX_PAYLOAD_BYTES);
        let m = decode(p.as_bytes(), ROOM).unwrap();
        let Body::Snapshot { strokes: s, identities, .. } = &m.body else { panic!() };
        if i == 0 {
            ids = identities.clone().unwrap();
        }
        strokes.extend(s.clone());
        assert_eq!(&to_json(&m), p);
    }
    let track = decode(parts[0].as_bytes(), ROOM).unwrap().track;
    let ours = chunk_snapshot(ROOM, &track, 9, &strokes, &ids, MAX_PAYLOAD_BYTES);
    let ours: Vec<String> = ours.iter().map(to_json).collect();
    assert_eq!(ours, parts, "same split points as desktop's chunkSnapshot");
}

#[test]
fn desktop_snapshot_with_a_grantee_stroke_is_rejected_by_desktop_and_by_us() {
    // Documents the desktop bug our sender avoids (see transport::snapshot_of).
    let v = vectors();
    let bug = &v["desktopSnapshotBug"];
    assert_eq!(bug["decodesOnDesktop"], Value::Bool(false));
    assert!(decode(bug["json"].as_str().unwrap().as_bytes(), ROOM).is_none());
}
