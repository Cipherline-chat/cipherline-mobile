//! The wire schema for in-call annotations and the strict decoder every receiver applies before
//! a byte of it touches the store — a port of desktop `utils/annotationCodec.ts`, byte-compatible
//! with it (same JSON, same key order, same bounds).
//!
//! Two rules govern it:
//!   1. Authorship is never taken from the payload. Live stroke messages carry no `by`: the
//!      receiver stamps the SFU-attested sender identity that arrived with the packet. Only a
//!      `snapshot` (relayed by the streamer) carries `by` per stroke, trusted only because the
//!      snapshot itself came from the track's owner.
//!   2. Every message is bound to a `room` and a `track`; anything for another room is refused.
//!
//! Confidentiality is NOT this layer's job: it is LiveKit's data-channel E2EE (see the lane
//! hand-off `docs/handoff/annotation.md`).
use serde_json::{json, Map, Value};

use super::geometry::{is_valid_wire_point, Point};

pub const ANNOT_TOPIC: &str = "annot";
/// The only tool there is (desktop keeps the field so older peers still decode laser strokes).
pub const WIRE_TOOL: &str = "laser";
pub const MAX_PAYLOAD_BYTES: usize = 4096;
pub const MAX_APPEND_POINTS: usize = 64;
pub const MAX_IDENTITIES: usize = 64;
const MAX_IDENTITY_LEN: usize = 128;
const MAX_TRACK_LEN: usize = 192;
const MAX_SNAPSHOT_STROKE_POINTS: usize = 5000;

/// A stroke as it travels inside a snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct WireStroke {
    pub id: String,
    pub by: String,
    pub color: String,
    pub width: f64,
    pub points: Vec<Point>,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    StrokeBegin { id: String, color: String, width: f64, p: Point },
    StrokeAppend { id: String, pts: Vec<Point> },
    StrokeEnd { id: String },
    GrantRequest,
    GrantGrant { identity: String },
    GrantDeny { identity: String },
    GrantRevoke { identity: String },
    GrantList { identities: Vec<String> },
    SnapshotRequest,
    /// Chunked: `part` of `of`; identities ride only on part 0.
    Snapshot { seq: u64, part: u64, of: u64, strokes: Vec<WireStroke>, identities: Option<Vec<String>> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnnotMsg {
    pub room: String,
    pub track: String,
    pub body: Body,
}

impl AnnotMsg {
    pub fn new(room: &str, track: &str, body: Body) -> Self {
        Self { room: room.to_owned(), track: track.to_owned(), body }
    }

    /// The wire `t`.
    pub fn kind(&self) -> &'static str {
        match self.body {
            Body::StrokeBegin { .. } => "stroke.begin",
            Body::StrokeAppend { .. } => "stroke.append",
            Body::StrokeEnd { .. } => "stroke.end",
            Body::GrantRequest => "grant.request",
            Body::GrantGrant { .. } => "grant.grant",
            Body::GrantDeny { .. } => "grant.deny",
            Body::GrantRevoke { .. } => "grant.revoke",
            Body::GrantList { .. } => "grant.list",
            Body::SnapshotRequest => "snapshot.request",
            Body::Snapshot { .. } => "snapshot",
        }
    }

    pub fn is_append(&self) -> bool {
        matches!(self.body, Body::StrokeAppend { .. })
    }
}

fn pt(p: &Point) -> Value {
    json!({ "x": p.x, "y": p.y })
}

fn num(v: f64) -> Value {
    serde_json::Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null)
}

fn stroke_value(s: &WireStroke) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(s.id.clone()));
    m.insert("by".into(), Value::String(s.by.clone()));
    m.insert("tool".into(), Value::String(WIRE_TOOL.into()));
    m.insert("color".into(), Value::String(s.color.clone()));
    m.insert("width".into(), num(s.width));
    m.insert("points".into(), Value::Array(s.points.iter().map(pt).collect()));
    m.insert("done".into(), Value::Bool(s.done));
    Value::Object(m)
}

/// The JSON value, keys in desktop's construction order.
pub fn to_value(msg: &AnnotMsg) -> Value {
    let mut m = Map::new();
    m.insert("t".into(), Value::String(msg.kind().into()));
    m.insert("room".into(), Value::String(msg.room.clone()));
    m.insert("track".into(), Value::String(msg.track.clone()));
    match &msg.body {
        Body::StrokeBegin { id, color, width, p } => {
            m.insert("id".into(), Value::String(id.clone()));
            m.insert("tool".into(), Value::String(WIRE_TOOL.into()));
            m.insert("color".into(), Value::String(color.clone()));
            m.insert("width".into(), num(*width));
            m.insert("p".into(), pt(p));
        }
        Body::StrokeAppend { id, pts } => {
            m.insert("id".into(), Value::String(id.clone()));
            m.insert("pts".into(), Value::Array(pts.iter().map(pt).collect()));
        }
        Body::StrokeEnd { id } => {
            m.insert("id".into(), Value::String(id.clone()));
        }
        Body::GrantRequest | Body::SnapshotRequest => {}
        Body::GrantGrant { identity } | Body::GrantDeny { identity } | Body::GrantRevoke { identity } => {
            m.insert("identity".into(), Value::String(identity.clone()));
        }
        Body::GrantList { identities } => {
            m.insert("identities".into(), Value::Array(identities.iter().cloned().map(Value::String).collect()));
        }
        Body::Snapshot { seq, part, of, strokes, identities } => {
            m.insert("seq".into(), json!(seq));
            m.insert("part".into(), json!(part));
            m.insert("of".into(), json!(of));
            m.insert("strokes".into(), Value::Array(strokes.iter().map(stroke_value).collect()));
            if let Some(ids) = identities {
                m.insert("identities".into(), Value::Array(ids.iter().cloned().map(Value::String).collect()));
            }
        }
    }
    Value::Object(m)
}

/// `JSON.stringify` of the message, as V8 would print it.
pub fn to_json(msg: &AnnotMsg) -> String {
    cl_crypto::js_json::stringify(&to_value(msg))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooLarge(pub usize);

/// Encode one message; refuses anything over the payload cap (snapshots must be chunked).
pub fn encode(msg: &AnnotMsg) -> Result<Vec<u8>, TooLarge> {
    let bytes = to_json(msg).into_bytes();
    if bytes.len() > MAX_PAYLOAD_BYTES {
        return Err(TooLarge(bytes.len()));
    }
    Ok(bytes)
}

// ── validators (JavaScript semantics: string length is UTF-16 code units) ──
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}
fn is_str(v: &Value, max: usize) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty() && js_len(s) <= max)
}
fn is_id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}
fn is_tool(v: &Value) -> bool {
    v.as_str() == Some(WIRE_TOOL)
}
pub fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
fn color(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| is_color(s))
}
fn width(v: &Value) -> Option<f64> {
    v.as_f64().filter(|w| w.is_finite() && (1.0..=24.0).contains(w))
}
/// JS `String.prototype.trim` whitespace: Unicode White_Space plus the BOM.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}
/// A concrete participant identity — never a wildcard, never empty, never padded. There is no
/// room-wide grant in this protocol, by decision.
pub fn is_identity_str(s: &str) -> bool {
    !s.is_empty() && js_len(s) <= MAX_IDENTITY_LEN && s != "*" && js_trim(s) == s
}
fn identity(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| is_identity_str(s))
}
fn identities(v: &Value) -> Option<Vec<String>> {
    let a = v.as_array()?;
    if a.len() > MAX_IDENTITIES {
        return None;
    }
    let mut out: Vec<String> = Vec::with_capacity(a.len());
    for x in a {
        let s = identity(x)?;
        if out.iter().any(|o| o == s) {
            return None;
        }
        out.push(s.to_owned());
    }
    Some(out)
}
fn point(v: &Value) -> Option<Point> {
    let o = v.as_object()?;
    let p = Point::new(o.get("x")?.as_f64()?, o.get("y")?.as_f64()?);
    is_valid_wire_point(p).then_some(p)
}
fn points(v: &Value, max: usize) -> Option<Vec<Point>> {
    let a = v.as_array()?;
    if a.is_empty() || a.len() > max {
        return None;
    }
    a.iter().map(point).collect()
}
/// JS `Number.isInteger(n) && n >= 0`.
fn non_neg_int(v: Option<&Value>) -> Option<u64> {
    let f = v?.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f >= 0.0).then_some(f as u64)
}

fn wire_stroke(v: &Value) -> Option<WireStroke> {
    let s = v.as_object()?;
    if s.len() != 7 || !is_tool(s.get("tool")?) {
        return None;
    }
    Some(WireStroke {
        id: is_id(s.get("id")?)?.to_owned(),
        by: identity(s.get("by")?)?.to_owned(),
        color: color(s.get("color")?)?.to_owned(),
        width: width(s.get("width")?)?,
        points: points(s.get("points")?, MAX_SNAPSHOT_STROKE_POINTS)?,
        done: s.get("done")?.as_bool()?,
    })
}

/// Decode and validate one packet. `None` for anything malformed, unknown, out of bounds, or
/// bound to a different room — receivers drop silently.
pub fn decode(bytes: &[u8], expect_room: &str) -> Option<AnnotMsg> {
    if bytes.is_empty() || bytes.len() > MAX_PAYLOAD_BYTES {
        return None;
    }
    // TextDecoder semantics: invalid UTF-8 becomes U+FFFD rather than failing outright.
    let text = String::from_utf8_lossy(bytes);
    let raw: Value = serde_json::from_str(&text).ok()?;
    let m = raw.as_object()?;
    let t = m.get("t")?.as_str()?;
    if m.get("room").and_then(Value::as_str) != Some(expect_room) {
        return None;
    }
    let track = is_str(m.get("track")?, MAX_TRACK_LEN)?;
    if !track.contains('|') {
        return None;
    }
    let body = match t {
        "stroke.begin" => {
            if !is_tool(m.get("tool")?) {
                return None;
            }
            Body::StrokeBegin {
                id: is_id(m.get("id")?)?.to_owned(),
                color: color(m.get("color")?)?.to_owned(),
                width: width(m.get("width")?)?,
                p: point(m.get("p")?)?,
            }
        }
        "stroke.append" => Body::StrokeAppend { id: is_id(m.get("id")?)?.to_owned(), pts: points(m.get("pts")?, MAX_APPEND_POINTS)? },
        "stroke.end" => Body::StrokeEnd { id: is_id(m.get("id")?)?.to_owned() },
        "grant.request" => Body::GrantRequest,
        "snapshot.request" => Body::SnapshotRequest,
        "grant.grant" => Body::GrantGrant { identity: identity(m.get("identity")?)?.to_owned() },
        "grant.deny" => Body::GrantDeny { identity: identity(m.get("identity")?)?.to_owned() },
        "grant.revoke" => Body::GrantRevoke { identity: identity(m.get("identity")?)?.to_owned() },
        "grant.list" => Body::GrantList { identities: identities(m.get("identities")?)? },
        "snapshot" => {
            let (seq, part, of) = (non_neg_int(m.get("seq"))?, non_neg_int(m.get("part"))?, non_neg_int(m.get("of"))?);
            if of < 1 || part >= of {
                return None;
            }
            let strokes = m.get("strokes")?.as_array()?.iter().map(wire_stroke).collect::<Option<Vec<_>>>()?;
            let ids = match m.get("identities") {
                None => None,
                Some(v) => {
                    if part != 0 {
                        return None;
                    }
                    Some(identities(v)?)
                }
            };
            Body::Snapshot { seq, part, of, strokes, identities: ids }
        }
        _ => return None,
    };
    Some(AnnotMsg { room: expect_room.to_owned(), track: track.to_owned(), body })
}

fn encoded_len(msg: &AnnotMsg) -> usize {
    to_json(msg).len()
}

/// Split a track's full state into `snapshot` messages that each fit the payload cap. Strokes
/// are never split across parts; a single stroke too large for one part on its own is truncated
/// to what fits. An empty state still yields one (empty) part so a late joiner gets an answer.
pub fn chunk_snapshot(room: &str, track: &str, seq: u64, strokes: &[WireStroke], ids: &[String], max_bytes: usize) -> Vec<AnnotMsg> {
    let frame = |list: Vec<WireStroke>, part: u64, with_ids: bool| {
        AnnotMsg::new(room, track, Body::Snapshot { seq, part, of: 1, strokes: list, identities: with_ids.then(|| ids.to_vec()) })
    };
    let mut parts: Vec<Vec<WireStroke>> = Vec::new();
    let mut cur: Vec<WireStroke> = Vec::new();
    for s in strokes {
        let mut trial = cur.clone();
        trial.push(s.clone());
        let n = parts.len() as u64;
        if encoded_len(&frame(trial.clone(), n, n == 0)) <= max_bytes {
            cur = trial;
            continue;
        }
        if !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
        let n = parts.len() as u64;
        let mut alone = s.clone();
        while encoded_len(&frame(vec![alone.clone()], n, n == 0)) > max_bytes && alone.points.len() > 1 {
            let keep = ((alone.points.len() as f64 * 0.7).floor() as usize).max(1);
            alone.points.truncate(keep);
        }
        cur = vec![alone];
    }
    if !cur.is_empty() || parts.is_empty() {
        parts.push(cur);
    }
    let of = parts.len() as u64;
    parts
        .into_iter()
        .enumerate()
        .map(|(i, list)| {
            let mut m = frame(list, i as u64, i == 0);
            if let Body::Snapshot { of: o, .. } = &mut m.body {
                *o = of;
            }
            m
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: &str = "room-abc";
    const TRACK: &str = "alice|screen_share";

    fn rt(m: &AnnotMsg) -> Option<AnnotMsg> {
        decode(&encode(m).unwrap(), ROOM)
    }
    fn from_json(v: Value) -> Option<AnnotMsg> {
        decode(serde_json::to_string(&v).unwrap().as_bytes(), ROOM)
    }
    fn m(body: Body) -> AnnotMsg {
        AnnotMsg::new(ROOM, TRACK, body)
    }

    #[test]
    fn round_trips() {
        for msg in [
            m(Body::StrokeBegin { id: "s1".into(), color: "#25E0C8".into(), width: 4.0, p: Point::new(0.1, 0.2) }),
            m(Body::StrokeAppend { id: "s1".into(), pts: vec![Point::new(0.3, 0.4), Point::new(1.0, 0.0)] }),
            m(Body::StrokeEnd { id: "s1".into() }),
            m(Body::GrantRequest),
            m(Body::GrantDeny { identity: "bob".into() }),
            m(Body::GrantGrant { identity: "bob".into() }),
            m(Body::GrantRevoke { identity: "bob".into() }),
            m(Body::GrantList { identities: vec!["bob".into(), "carol".into()] }),
            m(Body::SnapshotRequest),
        ] {
            assert_eq!(rt(&msg).as_ref(), Some(&msg), "{msg:?}");
        }
    }

    #[test]
    fn encodes_exactly_what_desktop_json_stringify_produces() {
        // Expected strings are JSON.stringify of the objects desktop's annotationTransport builds.
        let b = m(Body::StrokeBegin { id: "s1".into(), color: "#25E0C8".into(), width: 4.0, p: Point::new(0.1, 0.25) });
        assert_eq!(to_json(&b), r##"{"t":"stroke.begin","room":"room-abc","track":"alice|screen_share","id":"s1","tool":"laser","color":"#25E0C8","width":4,"p":{"x":0.1,"y":0.25}}"##);
        let l = m(Body::GrantList { identities: vec!["bob".into()] });
        assert_eq!(to_json(&l), r#"{"t":"grant.list","room":"room-abc","track":"alice|screen_share","identities":["bob"]}"#);
        let a = m(Body::StrokeAppend { id: "s1".into(), pts: vec![Point::new(1.0, 0.0)] });
        assert_eq!(to_json(&a), r#"{"t":"stroke.append","room":"room-abc","track":"alice|screen_share","id":"s1","pts":[{"x":1,"y":0}]}"#);
    }

    #[test]
    fn rejects_a_message_bound_to_another_room() {
        let msg = AnnotMsg::new("other-room", TRACK, Body::GrantRequest);
        assert!(decode(&encode(&msg).unwrap(), ROOM).is_none());
    }

    #[test]
    fn rejects_a_track_key_that_is_not_identity_pipe_source() {
        assert!(from_json(json!({"t":"grant.request","room":ROOM,"track":"nopipe"})).is_none());
    }

    #[test]
    fn rejects_every_malformed_shape() {
        let many: Vec<Value> = (0..65).map(|_| json!({"x":0,"y":0})).collect();
        let cases = vec![
            ("unknown type", json!({"t":"stroke.explode","room":ROOM,"track":TRACK,"id":"s1"})),
            ("array root", json!([1, 2])),
            ("retired clear", json!({"t":"clear","room":ROOM,"track":TRACK})),
            ("retired undo", json!({"t":"stroke.undo","room":ROOM,"track":TRACK,"id":"s1"})),
            ("pen tool", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","tool":"pen","color":"#000000","width":4,"p":{"x":0,"y":0}})),
            ("no tool", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","color":"#000000","width":4,"p":{"x":0,"y":0}})),
            ("pen in snapshot", json!({"t":"snapshot","room":ROOM,"track":TRACK,"seq":1,"part":0,"of":1,"strokes":[{"id":"a","by":"bob","tool":"pen","color":"#000000","width":1,"points":[{"x":0,"y":0}],"done":true}]})),
            ("bad colour", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","tool":"laser","color":"red","width":4,"p":{"x":0,"y":0}})),
            ("width 0", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","tool":"laser","color":"#000000","width":0,"p":{"x":0,"y":0}})),
            ("width 25", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","tool":"laser","color":"#000000","width":25,"p":{"x":0,"y":0}})),
            ("outside frame", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","tool":"laser","color":"#000000","width":4,"p":{"x":1.2,"y":0}})),
            ("null point (JSON has no NaN)", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"s1","tool":"laser","color":"#000000","width":4,"p":{"x":null,"y":0}})),
            ("id with spaces", json!({"t":"stroke.begin","room":ROOM,"track":TRACK,"id":"bad id","tool":"laser","color":"#000000","width":4,"p":{"x":0,"y":0}})),
            ("append empty", json!({"t":"stroke.append","room":ROOM,"track":TRACK,"id":"s1","pts":[]})),
            ("append too many", json!({"t":"stroke.append","room":ROOM,"track":TRACK,"id":"s1","pts":many})),
            ("string coordinate", json!({"t":"stroke.append","room":ROOM,"track":TRACK,"id":"s1","pts":[{"x":"0.5","y":0}]})),
            ("wildcard grant", json!({"t":"grant.grant","room":ROOM,"track":TRACK,"identity":"*"})),
            ("empty identity", json!({"t":"grant.grant","room":ROOM,"track":TRACK,"identity":""})),
            ("padded identity", json!({"t":"grant.grant","room":ROOM,"track":TRACK,"identity":" bob"})),
            ("list with wildcard", json!({"t":"grant.list","room":ROOM,"track":TRACK,"identities":["bob","*"]})),
            ("list duplicates", json!({"t":"grant.list","room":ROOM,"track":TRACK,"identities":["bob","bob"]})),
            ("part >= of", json!({"t":"snapshot","room":ROOM,"track":TRACK,"seq":1,"part":1,"of":1,"strokes":[]})),
            ("ids on part 1", json!({"t":"snapshot","room":ROOM,"track":TRACK,"seq":1,"part":1,"of":2,"strokes":[],"identities":["bob"]})),
            ("stroke missing by", json!({"t":"snapshot","room":ROOM,"track":TRACK,"seq":1,"part":0,"of":1,"strokes":[{"id":"a","tool":"laser","color":"#000000","width":1,"points":[{"x":0,"y":0}],"done":true}]})),
            ("stroke extra field", json!({"t":"snapshot","room":ROOM,"track":TRACK,"seq":1,"part":0,"of":1,"strokes":[{"id":"a","by":"bob","tool":"laser","color":"#000000","width":1,"points":[{"x":0,"y":0}],"done":true,"extra":1}]})),
            ("fractional seq", json!({"t":"snapshot","room":ROOM,"track":TRACK,"seq":1.5,"part":0,"of":1,"strokes":[]})),
            ("track too long", json!({"t":"grant.request","room":ROOM,"track":format!("a|{}", "x".repeat(191))})),
            ("room missing", json!({"t":"grant.request","track":TRACK})),
        ];
        for (label, v) in cases {
            assert!(from_json(v).is_none(), "{label} should be rejected");
        }
    }

    #[test]
    fn accepts_integral_floats_and_extra_top_level_keys_like_javascript() {
        let got = decode(br#"{"t":"snapshot","room":"room-abc","track":"alice|screen_share","seq":2.0,"part":0,"of":1,"strokes":[],"x":1}"#, ROOM).unwrap();
        assert!(matches!(got.body, Body::Snapshot { seq: 2, part: 0, of: 1, .. }));
    }

    #[test]
    fn rejects_non_json_empty_and_oversize() {
        assert!(decode(b"{not json", ROOM).is_none());
        assert!(decode(b"", ROOM).is_none());
        assert!(decode(&vec![b' '; MAX_PAYLOAD_BYTES + 1], ROOM).is_none());
    }

    #[test]
    fn encode_refuses_an_oversize_packet() {
        let ids: Vec<String> = (0..64).map(|i| format!("{}{i}", "x".repeat(100))).collect();
        assert!(encode(&m(Body::GrantList { identities: ids })).is_err());
    }

    fn stroke(id: &str, n: usize) -> WireStroke {
        WireStroke {
            id: id.into(),
            by: "alice".into(),
            color: "#25E0C8".into(),
            width: 4.0,
            done: true,
            points: (0..n).map(|i| Point::new((i % 100) as f64 / 100.0, ((i * 7) % 100) as f64 / 100.0)).collect(),
        }
    }

    #[test]
    fn small_state_fits_one_part_with_identities() {
        let parts = chunk_snapshot(ROOM, TRACK, 7, &[stroke("a", 3), stroke("b", 3)], &["bob".into()], MAX_PAYLOAD_BYTES);
        assert_eq!(parts.len(), 1);
        let Body::Snapshot { part, of, identities, strokes, .. } = &parts[0].body else { panic!() };
        assert_eq!((*part, *of), (0, 1));
        assert_eq!(identities.as_deref(), Some(&["bob".to_string()][..]));
        assert_eq!(strokes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn splits_large_state_never_splitting_a_stroke_and_reassembles_losslessly() {
        let strokes: Vec<_> = (0..40).map(|i| stroke(&format!("s{i}"), 60)).collect();
        let parts = chunk_snapshot(ROOM, TRACK, 7, &strokes, &["bob".into(), "carol".into()], MAX_PAYLOAD_BYTES);
        assert!(parts.len() > 1);
        let mut back = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            let bytes = encode(p).expect("each part fits");
            assert!(bytes.len() <= MAX_PAYLOAD_BYTES);
            assert_eq!(decode(&bytes, ROOM).as_ref(), Some(p));
            let Body::Snapshot { of, identities, strokes, .. } = &p.body else { panic!() };
            assert_eq!(*of as usize, parts.len());
            assert_eq!(identities.is_some(), i == 0);
            back.extend(strokes.clone());
        }
        assert_eq!(back, strokes);
    }

    #[test]
    fn truncates_a_giant_stroke_instead_of_dropping_the_snapshot() {
        let parts = chunk_snapshot(ROOM, TRACK, 1, &[stroke("giant", 5000)], &[], MAX_PAYLOAD_BYTES);
        assert_eq!(parts.len(), 1);
        assert!(encode(&parts[0]).is_ok());
        let Body::Snapshot { strokes, .. } = &parts[0].body else { panic!() };
        assert!(strokes[0].points.len() < 5000 && !strokes[0].points.is_empty());
    }

    #[test]
    fn empty_state_still_yields_one_empty_part() {
        let parts = chunk_snapshot(ROOM, TRACK, 1, &[], &[], MAX_PAYLOAD_BYTES);
        assert_eq!(parts.len(), 1);
        assert_eq!(to_json(&parts[0]), r#"{"t":"snapshot","room":"room-abc","track":"alice|screen_share","seq":1,"part":0,"of":1,"strokes":[],"identities":[]}"#);
    }
}
