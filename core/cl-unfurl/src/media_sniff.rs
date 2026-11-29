//! What a media file IS, from its bytes (desktop `electron/unfurl/media-sniff.ts`, 2026-11-24 embeds-media-everywhere). Pure.
//!
//! The sender decides "image / GIF / video" by CONTENT, never by the URL's extension: a Discord CDN link ends in
//! `.gif?ex=…&is=…&hm=…`, Gravatar and picsum serve images at paths with no extension, i.imgur.com/<id> can redirect to an
//! HTML page. So the sender reads the first bytes (a ranged GET, [`crate::media_probe`]) and this module reads them:
//!
//!   GIF        size; animated = a second image descriptor, or the NETSCAPE2.0 looping extension;
//!   PNG        size; animated = an `acTL` chunk before the first IDAT (APNG);
//!   JPEG       size from the first SOFn marker;
//!   WebP       size (VP8 / VP8L / VP8X); animated = the VP8X animation flag;
//!   AVIF       `ftyp` brand avif / avis (avis = animated);
//!   MP4 / MOV  `ftyp` (brand `qt  ` = QuickTime); from `moov`: duration (mvhd), each track's kind (hdlr vide / soun) and the video
//!              track's size (tkhd). A file whose `moov` comes after the bytes read says nothing more: `complete: false`;
//!   WebM       the EBML magic.
//!
//! Everything is bounds-checked; truncated or hostile bytes give less, never a panic. `is_short_loop`: a video with no audio
//! track, at most [`SHORT_LOOP_MAX_S`] long, is a GIF.

/// A video this short with no sound track is a GIF.
pub const SHORT_LOOP_MAX_S: f64 = 15.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaFacts {
    pub mime: &'static str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// More than one frame (GIF, APNG, animated WebP / AVIF). None when the bytes did not tell.
    pub animated: Option<bool>,
    pub duration_s: Option<f64>,
    /// Video only, when `moov` was read.
    pub has_audio: Option<bool>,
    pub has_video: Option<bool>,
    /// Video only: false when the container index was not in the bytes read.
    pub complete: Option<bool>,
}

fn at(b: &[u8], o: usize) -> u32 { b.get(o).copied().unwrap_or(0) as u32 }
fn u16be(b: &[u8], o: usize) -> u32 { (at(b, o) << 8) | at(b, o + 1) }
fn u32be(b: &[u8], o: usize) -> u64 { ((at(b, o) as u64) << 24) + ((at(b, o + 1) as u64) << 16) + ((at(b, o + 2) as u64) << 8) + at(b, o + 3) as u64 }
fn u16le(b: &[u8], o: usize) -> u32 { at(b, o) | (at(b, o + 1) << 8) }
fn u24le(b: &[u8], o: usize) -> u32 { at(b, o) | (at(b, o + 1) << 8) | (at(b, o + 2) << 16) }
fn ascii(b: &[u8], o: usize, n: usize) -> &[u8] { if o + n <= b.len() { &b[o..o + n] } else { &[] } }
fn dim(n: u64) -> Option<u32> { (1..=65535).contains(&n).then_some(n as u32) }

fn gif_facts(b: &[u8]) -> MediaFacts {
    let mut out = MediaFacts { mime: "image/gif", width: dim(u16le(b, 6) as u64), height: dim(u16le(b, 8) as u64), ..Default::default() };
    let mut o = 13usize;
    let flags = at(b, 10);
    if flags & 0x80 != 0 { o += 3 * (1 << ((flags & 7) + 1)); }
    let mut frames = 0;
    let mut netscape = false;
    let mut guard = 0;
    while o < b.len() && guard < 100_000 {
        guard += 1;
        let t = b[o];
        if t == 0x3b { break; }
        if t == 0x21 {
            let label = at(b, o + 1);
            if label == 0xff && ascii(b, o + 3, 11) == b"NETSCAPE2.0" { netscape = true; }
            o += 2;
            while o < b.len() && b[o] != 0 { o += b[o] as usize + 1; }
            o += 1;
            continue;
        }
        if t == 0x2c {
            frames += 1;
            if frames >= 2 { break; }
            if o + 10 > b.len() { break; }
            let lf = b[o + 9];
            o += 10;
            if lf & 0x80 != 0 { o += 3 * (1 << ((lf & 7) + 1)); }
            o += 1;
            while o < b.len() && b[o] != 0 { o += b[o] as usize + 1; }
            o += 1;
            continue;
        }
        break;
    }
    if frames >= 2 || netscape { out.animated = Some(true); } else if o < b.len() && b[o] == 0x3b { out.animated = Some(false); }
    out
}

fn png_facts(b: &[u8]) -> MediaFacts {
    let mut out = MediaFacts { mime: "image/png", width: dim(u32be(b, 16)), height: dim(u32be(b, 20)), ..Default::default() };
    let mut o = 8u64;
    let mut guard = 0;
    while o + 8 <= b.len() as u64 && guard < 10_000 {
        guard += 1;
        let len = u32be(b, o as usize);
        let t = ascii(b, o as usize + 4, 4);
        if t == b"acTL" { out.animated = Some(true); break; }
        if t == b"IDAT" { out.animated = Some(false); break; }
        o += 12 + len;
    }
    out
}

fn jpeg_facts(b: &[u8]) -> MediaFacts {
    let mut out = MediaFacts { mime: "image/jpeg", animated: Some(false), ..Default::default() };
    let mut o = 2usize;
    let mut guard = 0;
    while o + 9 < b.len() && guard < 10_000 {
        guard += 1;
        if b[o] != 0xff { o += 1; continue; }
        let m = b[o + 1];
        if m == 0xff { o += 1; continue; }
        if m == 0xd8 || m == 0x01 || (0xd0..=0xd7).contains(&m) { o += 2; continue; }
        if (0xc0..=0xcf).contains(&m) && m != 0xc4 && m != 0xc8 && m != 0xcc {
            out.height = dim(u16be(b, o + 5) as u64);
            out.width = dim(u16be(b, o + 7) as u64);
            break;
        }
        if m == 0xda { break; }
        o += 2 + u16be(b, o + 2) as usize;
    }
    out
}

fn webp_facts(b: &[u8]) -> MediaFacts {
    let mut out = MediaFacts { mime: "image/webp", ..Default::default() };
    let chunk = ascii(b, 12, 4);
    if chunk == b"VP8X" && b.len() >= 30 {
        out.animated = Some(b[20] & 0x02 != 0);
        out.width = dim(u24le(b, 24) as u64 + 1);
        out.height = dim(u24le(b, 27) as u64 + 1);
    } else if chunk == b"VP8 " && b.len() >= 30 {
        out.animated = Some(false);
        out.width = dim((u16le(b, 26) & 0x3fff) as u64);
        out.height = dim((u16le(b, 28) & 0x3fff) as u64);
    } else if chunk == b"VP8L" && b.len() >= 25 && b[20] == 0x2f {
        out.animated = Some(false);
        let bits = at(b, 21) | (at(b, 22) << 8) | (at(b, 23) << 16) | (at(b, 24) << 24);
        out.width = dim((bits & 0x3fff) as u64 + 1);
        out.height = dim(((bits >> 14) & 0x3fff) as u64 + 1);
    }
    out
}

struct BoxAt<'a> { kind: &'a [u8], body: u64, end: u64 }

/// The boxes in b[from, to): bounded, stops at anything malformed.
fn boxes(b: &[u8], from: u64, to: u64) -> Vec<BoxAt<'_>> {
    let mut out = Vec::new();
    let mut o = from;
    while o + 8 <= to && out.len() < 512 {
        let mut size = u32be(b, o as usize);
        let kind = ascii(b, o as usize + 4, 4);
        let mut body = o + 8;
        if size == 1 {
            if o + 16 > to { break; }
            size = u32be(b, o as usize + 12) + u32be(b, o as usize + 8).saturating_mul(1 << 32);
            body = o + 16;
        } else if size == 0 {
            size = to - o;
        }
        if size < body - o { break; }
        let end = o.saturating_add(size);
        out.push(BoxAt { kind, body, end });
        o = end;
    }
    out
}

fn mp4_facts(b: &[u8]) -> MediaFacts {
    let brand = ascii(b, 8, 4);
    let mut out = MediaFacts { mime: if brand == b"qt  " { "video/quicktime" } else { "video/mp4" }, complete: Some(false), ..Default::default() };
    let len = b.len() as u64;
    let top = boxes(b, 0, len);
    let Some(moov) = top.iter().find(|x| x.kind == b"moov") else { return out };
    if moov.end > len { return out; }
    out.complete = Some(true);
    let (mut audio, mut video) = (false, false);
    for x in boxes(b, moov.body, moov.end) {
        if x.kind == b"mvhd" {
            let v = at(b, x.body as usize);
            let bo = x.body as usize;
            let scale = if v == 1 { u32be(b, bo + 20) } else { u32be(b, bo + 12) };
            let dur = if v == 1 { (u32be(b, bo + 24) as f64) * 4_294_967_296.0 + u32be(b, bo + 28) as f64 } else { u32be(b, bo + 16) as f64 };
            if scale > 0 && dur > 0.0 {
                let s = dur / scale as f64;
                // Math.round(s * 100) / 100
                if s.is_finite() && s > 0.0 && s <= 86400.0 { out.duration_s = Some((s * 100.0 + 0.5).floor() / 100.0); }
            }
        } else if x.kind == b"trak" {
            let mut handler: &[u8] = &[];
            let (mut w, mut h) = (0u64, 0u64);
            for t in boxes(b, x.body, x.end.min(len)) {
                if t.kind == b"tkhd" {
                    // Width / height are the box's last 8 bytes, 16.16 fixed point (Math.round).
                    if t.end >= 8 {
                        w = ((u32be(b, (t.end - 8) as usize) as f64) / 65536.0 + 0.5).floor() as u64;
                        h = ((u32be(b, (t.end - 4) as usize) as f64) / 65536.0 + 0.5).floor() as u64;
                    }
                } else if t.kind == b"mdia" {
                    if let Some(hd) = boxes(b, t.body, t.end.min(len)).into_iter().find(|m| m.kind == b"hdlr") { handler = ascii(b, hd.body as usize + 8, 4); }
                }
            }
            if handler == b"soun" { audio = true; }
            if handler == b"vide" {
                video = true;
                if out.width.is_none() { if let (Some(w), Some(h)) = (dim(w), dim(h)) { out.width = Some(w); out.height = Some(h); } }
            }
        }
    }
    out.has_audio = Some(audio);
    out.has_video = Some(video);
    out
}

impl MediaFacts {
    /// Desktop's `MediaFacts` object as JSON (camelCase, absent fields left out, whole numbers without a fraction).
    pub fn to_json(&self) -> serde_json::Value {
        let mut m = serde_json::Map::new();
        m.insert("mime".into(), self.mime.into());
        if let Some(v) = self.width { m.insert("width".into(), v.into()); }
        if let Some(v) = self.height { m.insert("height".into(), v.into()); }
        if let Some(v) = self.animated { m.insert("animated".into(), v.into()); }
        if let Some(v) = self.duration_s { m.insert("durationS".into(), if v.fract() == 0.0 { (v as i64).into() } else { v.into() }); }
        if let Some(v) = self.has_audio { m.insert("hasAudio".into(), v.into()); }
        if let Some(v) = self.has_video { m.insert("hasVideo".into(), v.into()); }
        if let Some(v) = self.complete { m.insert("complete".into(), v.into()); }
        serde_json::Value::Object(m)
    }
}

/// The media type and facts of a file's first bytes; None when it is none of the types above (HTML, JSON, text, …).
pub fn sniff_media(b: &[u8]) -> Option<MediaFacts> {
    if b.len() < 12 {
        if b.len() >= 6 && &b[..4] == b"GIF8" { return Some(gif_facts(b)); }
        return None;
    }
    if &b[..4] == b"GIF8" { return Some(gif_facts(b)); }
    if b[0] == 0x89 && &b[1..4] == b"PNG" { return Some(png_facts(b)); }
    if b[0] == 0xff && b[1] == 0xd8 && b[2] == 0xff { return Some(jpeg_facts(b)); }
    if &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some(webp_facts(b)); }
    if b[..4] == [0x1a, 0x45, 0xdf, 0xa3] { return Some(MediaFacts { mime: "video/webm", complete: Some(false), ..Default::default() }); }
    if &b[4..8] == b"ftyp" {
        let brand = &b[8..12];
        if brand == b"avif" { return Some(MediaFacts { mime: "image/avif", animated: Some(false), ..Default::default() }); }
        if brand == b"avis" { return Some(MediaFacts { mime: "image/avif", animated: Some(true), ..Default::default() }); }
        return Some(mp4_facts(b));
    }
    None
}

/// A GIF-like video: no sound track and short. Unknown facts (moov not read) are never a loop.
pub fn is_short_loop(f: Option<&MediaFacts>) -> bool {
    f.is_some_and(|f| f.mime.starts_with("video/") && f.has_audio == Some(false) && f.duration_s.is_some_and(|d| d > 0.0 && d <= SHORT_LOOP_MAX_S))
}

const DISCORD_MEDIA_HOSTS: [&str; 4] = ["cdn.discordapp.com", "media.discordapp.net", "cdn.discord.com", "media.discord.com"];

/// Does this media link carry an expiring signature (a reader opening it later gets a 404)? Discord attachments (`ex` + `hm`, and
/// any link on Discord's attachment paths), AWS SigV4, Google Cloud, CloudFront, Azure SAS, Facebook / Instagram CDN, else an
/// expiry-named parameter holding a timestamp next to a signature-named one. A signature alone is not expiry.
pub fn is_expiring_media_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false };
    let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
    // URLSearchParams: later duplicates win (Map.set).
    let mut q: Vec<(String, String)> = Vec::new();
    for (k, v) in u.query_pairs() {
        let k = k.to_lowercase();
        if let Some(e) = q.iter_mut().find(|(x, _)| *x == k) { e.1 = v.into_owned(); } else { q.push((k, v.into_owned())); }
    }
    let get = |k: &str| q.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
    let has = |ks: &[&str]| ks.iter().all(|k| get(k).is_some());
    let path = u.path();
    if DISCORD_MEDIA_HOSTS.contains(&host.as_str()) && (path.starts_with("/attachments/") || path.starts_with("/ephemeral-attachments/") || has(&["ex", "hm"])) { return true; }
    if has(&["ex", "hm"]) && get("ex").is_some_and(|v| (6..=16).contains(&v.len()) && v.bytes().all(|c| c.is_ascii_hexdigit())) { return true; }
    if has(&["x-amz-signature"]) && (get("x-amz-expires").is_some() || get("x-amz-date").is_some()) { return true; }
    if has(&["x-goog-signature"]) && get("x-goog-expires").is_some() { return true; }
    if has(&["signature", "key-pair-id"]) && (get("expires").is_some() || get("policy").is_some()) { return true; }
    if has(&["googleaccessid", "expires", "signature"]) { return true; }
    if has(&["se", "sig"]) && get("sv").is_some() { return true; }
    if has(&["oe", "oh"]) { return true; }
    const EXP: [&str; 9] = ["expires", "expire", "expiry", "exp", "e", "expiration", "validto", "valid_until", "deadline"];
    const SIG: [&str; 11] = ["signature", "sig", "token", "hmac", "hash", "hdnts", "auth", "sign", "st", "md5", "s"];
    let ts = |v: &str| ((9..=13).contains(&v.len()) && v.bytes().all(|c| c.is_ascii_digit())) || (v.len() == 8 && v.bytes().all(|c| c.is_ascii_hexdigit()));
    EXP.iter().any(|k| get(k).is_some_and(ts)) && SIG.iter().any(|k| get(k).is_some_and(|v| v.encode_utf16().count() >= 8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn vectors() -> Value { serde_json::from_str(include_str!("../../../test-vectors/link-embeds-media.json")).unwrap() }
    fn fixture(name: &str) -> Vec<u8> { std::fs::read(format!("{}/fixtures/media/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
    fn hex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }

    /// Every corpus file (saved live by desktop, 2026-11-24) and its prefixes, plus hostile containers: the same facts as desktop's sniffMedia.
    #[test]
    fn sniff_equals_desktop_over_the_live_corpus() {
        let v = vectors();
        let cases = v["sniff"].as_array().unwrap();
        assert!(cases.len() > 100);
        for c in cases {
            let bytes = match c.get("file").and_then(Value::as_str) { Some(f) => { let b = fixture(f); b[..c["len"].as_u64().unwrap() as usize].to_vec() } None => hex(c["hex"].as_str().unwrap()) };
            let got = sniff_media(&bytes);
            assert_eq!(got.as_ref().map(MediaFacts::to_json).unwrap_or(Value::Null), c["output"], "{c}");
            assert_eq!(is_short_loop(got.as_ref()), c["short_loop"].as_bool().unwrap(), "{c}");
        }
    }

    #[test]
    fn short_loops_equal_desktop() {
        for c in vectors()["short_loop"].as_array().unwrap() {
            let f = &c["facts"];
            let facts = MediaFacts { mime: if f["mime"] == "image/gif" { "image/gif" } else if f["mime"] == "video/webm" { "video/webm" } else { "video/mp4" }, has_audio: f["hasAudio"].as_bool(), duration_s: f["durationS"].as_f64(), ..Default::default() };
            assert_eq!(is_short_loop(Some(&facts)), c["output"].as_bool().unwrap(), "{c}");
        }
    }

    #[test]
    fn expiring_links_equal_desktop() {
        for c in vectors()["expiring"].as_array().unwrap() {
            assert_eq!(is_expiring_media_url(c["url"].as_str().unwrap()), c["output"].as_bool().unwrap(), "{c}");
        }
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let gif = fixture("discord-cdn-gif.bin");
        let mp4 = fixture("discord-cdn-mp4-loop.bin");
        for n in 0..gif.len().min(6000) { let _ = sniff_media(&gif[..n]); }
        for n in 0..mp4.len().min(6000) { let _ = sniff_media(&mp4[..n]); }
        let mut evil = vec![0u8; 64];
        evil[..12].copy_from_slice(&[0, 0, 0, 0x18, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm']);
        for i in 12..64 { evil[i] = 0xff; let _ = sniff_media(&evil); }
    }
}
