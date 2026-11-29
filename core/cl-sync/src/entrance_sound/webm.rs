//! A minimal WebM (Matroska) muxer for ONE mono Opus track (desktop `webm.ts`), so raw Opus packets from a
//! platform encoder become a file every Chromium `<audio>` / `decodeAudioData` plays. Same layout, byte for
//! byte: all sizes known (no unknown-size elements, no Cues / SeekHead), one Cluster.
//!
//!   EBML { 1, 1, 4, 8, "webm", 4, 2 }
//!   Segment { Info { 1 ms scale, "cipherline" x2, Duration }
//!             Tracks { TrackEntry { 1, UID 1, audio, "A_OPUS", CodecPrivate = OpusHead, CodecDelay, SeekPreRoll 80 ms,
//!                                   Audio { 48000.0 Hz, 1 ch } } }
//!             Cluster { Timecode 0, SimpleBlock* } }
pub const DEFAULT_PRE_SKIP: u16 = 312;

/// Matroska variable-length size: the shortest encoding (1..8 bytes).
pub fn vint_size(n: u64) -> Vec<u8> {
    for len in 1..=8u32 {
        if n < (1u64 << (7 * len)) - 1 {
            let mut out = vec![0u8; len as usize];
            let mut v = n;
            for i in (0..len as usize).rev() {
                out[i] = (v & 0xff) as u8;
                v >>= 8;
            }
            out[0] |= 1 << (8 - len);
            return out;
        }
    }
    unreachable!("size too large")
}

fn el(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut idb = Vec::new();
    let mut v = id;
    while v > 0 {
        idb.insert(0, (v & 0xff) as u8);
        v >>= 8;
    }
    let mut out = idb;
    out.extend(vint_size(payload.len() as u64));
    out.extend_from_slice(payload);
    out
}

fn uint(v: u64) -> Vec<u8> {
    let mut b = Vec::new();
    let mut x = v;
    while x > 0 {
        b.insert(0, (x & 0xff) as u8);
        x >>= 8;
    }
    if b.is_empty() { vec![0] } else { b }
}

fn float64(v: f64) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

fn kids(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

/// The 19-byte OpusHead (RFC 7845 §5.1) for a mono stream.
pub fn build_opus_head(pre_skip: u16, input_rate: u32, channels: u8) -> Vec<u8> {
    let mut b = Vec::with_capacity(19);
    b.extend_from_slice(b"OpusHead");
    b.push(1);
    b.push(channels);
    b.extend_from_slice(&pre_skip.to_le_bytes());
    b.extend_from_slice(&input_rate.to_le_bytes());
    b.extend_from_slice(&0i16.to_le_bytes());
    b.push(0);
    b
}

/// Pre-skip from an OpusHead, or None if it is not one.
pub fn opus_head_pre_skip(head: &[u8]) -> Option<u16> {
    (head.len() >= 19 && &head[..8] == b"OpusHead").then(|| u16::from_le_bytes([head[10], head[11]]))
}

pub struct OpusPacket {
    pub data: Vec<u8>,
    /// Presentation time, microseconds.
    pub timestamp_us: i64,
}

/// `opus_head`: the encoder's OpusHead (MediaCodec's CSD-0), if it gave a valid one.
pub fn mux_opus_webm(packets: &[OpusPacket], opus_head: Option<&[u8]>, duration_ms: f64) -> Result<Vec<u8>, String> {
    if packets.is_empty() {
        return Err("no packets".into());
    }
    let head = match opus_head {
        Some(h) if opus_head_pre_skip(h).is_some() => h.to_vec(),
        _ => build_opus_head(DEFAULT_PRE_SKIP, 48_000, 1),
    };
    let pre_skip = opus_head_pre_skip(&head).unwrap_or(DEFAULT_PRE_SKIP) as u64;
    let ebml = el(
        0x1a45dfa3,
        &kids(&[el(0x4286, &uint(1)), el(0x42f7, &uint(1)), el(0x42f2, &uint(4)), el(0x42f3, &uint(8)), el(0x4282, b"webm"), el(0x4287, &uint(4)), el(0x4285, &uint(2))]),
    );
    let info = el(0x1549a966, &kids(&[el(0x2ad7b1, &uint(1_000_000)), el(0x4d80, b"cipherline"), el(0x5741, b"cipherline"), el(0x4489, &float64(duration_ms))]));
    let track = el(
        0xae,
        &kids(&[
            el(0xd7, &uint(1)),
            el(0x73c5, &uint(1)),
            el(0x83, &uint(2)),
            el(0x86, b"A_OPUS"),
            el(0x63a2, &head),
            el(0x56aa, &uint((pre_skip as f64 * 1e9 / 48_000.0).round() as u64)),
            el(0x56bb, &uint(80_000_000)),
            el(0xe1, &kids(&[el(0xb5, &float64(48_000.0)), el(0x9f, &uint(1))])),
        ]),
    );
    let tracks = el(0x1654ae6b, &track);
    let t0 = packets.iter().map(|p| p.timestamp_us).min().unwrap_or(0);
    let mut blocks = Vec::with_capacity(packets.len() + 1);
    blocks.push(el(0xe7, &uint(0)));
    let mut sorted: Vec<&OpusPacket> = packets.iter().collect();
    sorted.sort_by_key(|p| p.timestamp_us);
    for p in sorted {
        let rel_ms = ((p.timestamp_us - t0) as f64 / 1000.0).round() as i64;
        if !(-32768..=32767).contains(&rel_ms) {
            return Err("clip too long for one cluster".into());
        }
        let mut payload = vec![0x81];
        payload.extend_from_slice(&(rel_ms as i16).to_be_bytes());
        payload.push(0x80);
        payload.extend_from_slice(&p.data);
        blocks.push(el(0xa3, &payload));
    }
    let cluster = el(0x1f43b675, &blocks.concat());
    let segment = el(0x18538067, &kids(&[info, tracks, cluster]));
    Ok([ebml, segment].concat())
}

/// Parsed view of one of OUR files (tests, and a sanity check of what a platform encoder handed back).
#[derive(Debug, PartialEq)]
pub struct Parsed {
    pub doc_type: String,
    pub codec: String,
    pub opus_head: Vec<u8>,
    pub sample_rate: f64,
    pub channels: u64,
    pub duration_ms: f64,
    pub packets: Vec<(i16, Vec<u8>)>,
}

fn read_vint(b: &[u8], mut i: usize, keep_marker: bool) -> Option<(u64, usize)> {
    let first = *b.get(i)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || i + len > b.len() {
        return None;
    }
    let mut v = if keep_marker { first as u64 } else { (first as u64) & ((1u64 << (8 - len)) - 1) };
    for k in 1..len {
        v = (v << 8) | b[i + k] as u64;
    }
    i += len;
    Some((v, i))
}

pub fn parse(b: &[u8]) -> Option<Parsed> {
    let mut p = Parsed { doc_type: String::new(), codec: String::new(), opus_head: vec![], sample_rate: 0.0, channels: 0, duration_ms: 0.0, packets: vec![] };
    fn walk(b: &[u8], p: &mut Parsed) -> Option<()> {
        let mut i = 0;
        while i < b.len() {
            let (id, ni) = read_vint(b, i, true)?;
            let (size, ni) = read_vint(b, ni, false)?;
            let end = ni + size as usize;
            let body = b.get(ni..end)?;
            match id {
                0x18538067 | 0x1549a966 | 0x1654ae6b | 0xae | 0xe1 | 0x1f43b675 | 0x1a45dfa3 => walk(body, p)?,
                0x4282 => p.doc_type = String::from_utf8_lossy(body).into(),
                0x86 => p.codec = String::from_utf8_lossy(body).into(),
                0x63a2 => p.opus_head = body.to_vec(),
                0xb5 => p.sample_rate = f64::from_be_bytes(body.try_into().ok()?),
                0x9f => p.channels = body.iter().fold(0u64, |a, x| (a << 8) | *x as u64),
                0x4489 => p.duration_ms = f64::from_be_bytes(body.try_into().ok()?),
                0xa3 => p.packets.push((i16::from_be_bytes([body[1], body[2]]), body[4..].to_vec())),
                _ => {}
            }
            i = end;
        }
        Some(())
    }
    walk(b, &mut p)?;
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vint_sizes() {
        assert_eq!(vint_size(0), vec![0x80]);
        assert_eq!(vint_size(126), vec![0xfe]);
        assert_eq!(vint_size(127), vec![0x40, 0x7f]);
        assert_eq!(vint_size(300), vec![0x41, 0x2c]);
    }

    #[test]
    fn mux_round_trips_and_has_the_webm_magic() {
        let packets: Vec<OpusPacket> = (0..5).map(|i| OpusPacket { data: vec![i as u8; 40 + i], timestamp_us: 1_000_000 + i as i64 * 20_000 }).collect();
        let head = build_opus_head(312, 48_000, 1);
        let b = mux_opus_webm(&packets, Some(&head), 100.0).unwrap();
        assert_eq!(&b[..4], &[0x1a, 0x45, 0xdf, 0xa3]);
        let p = parse(&b).unwrap();
        assert_eq!(p.doc_type, "webm");
        assert_eq!(p.codec, "A_OPUS");
        assert_eq!(p.opus_head, head);
        assert_eq!((p.sample_rate, p.channels, p.duration_ms), (48_000.0, 1, 100.0));
        assert_eq!(p.packets.len(), 5);
        assert_eq!(p.packets[3], (60, vec![3u8; 43]));
        assert_eq!(p.packets[0].0, 0, "block times are relative to the first packet");
    }

    #[test]
    fn no_head_falls_back_to_the_default_pre_skip_and_empty_is_an_error() {
        let b = mux_opus_webm(&[OpusPacket { data: vec![1, 2, 3], timestamp_us: 0 }], Some(b"garbage"), 20.0).unwrap();
        assert_eq!(opus_head_pre_skip(&parse(&b).unwrap().opus_head), Some(DEFAULT_PRE_SKIP));
        assert!(mux_opus_webm(&[], None, 0.0).is_err());
    }
}
