//! Photo send prep: what a picture looks like on the wire, whoever sends it (Android, iOS).
//!
//! A phone camera JPEG stores its pixels sideways and says so only in the EXIF `Orientation` tag. A viewer that ignores EXIF
//! (Android `BitmapFactory`, most non-browser decoders, older app versions) draws it rotated. The same EXIF block carries the
//! GPS position, the device model, the capture time, an embedded thumbnail and often the owner's name. None of that has any
//! business reaching the recipient.
//!
//! [`prepare_photo`] fixes both on SEND, so every receiver (Android, iOS, desktop, older builds) sees an upright, metadata-free file:
//! - **No rotation needed** (orientation 1 or absent, the common case for a gallery picture): the JPEG is not decoded at all. Only the
//!   metadata segments are dropped, byte for byte, so quality and size are unchanged (the file only gets smaller).
//! - **Rotation needed** (orientation 2-8, every portrait phone photo): the pixels are decoded, put upright and re-encoded at
//!   [`REENCODE_QUALITY`] with 4:2:0 chroma, the same layout cameras write, so the size stays in the same ballpark. The rows are
//!   rotated while they are handed to the encoder, so no second full-size copy is held.
//! - **Too big / unreadable / CMYK** (nothing can be re-encoded safely): the file keeps ONE tiny EXIF block that holds only the
//!   orientation, so it still shows upright in EXIF-aware viewers and still carries no location.
//!
//! Kept on purpose: JFIF (`APP0`), the ICC colour profile (`APP2`, else a wide-gamut photo changes colour) and Adobe's colour
//! transform (`APP14`). Everything else before the image data (EXIF, XMP, IPTC, comments, Samsung / Pixel multi-picture and
//! gain-map blocks) goes, and so does anything appended after the end-of-image marker (motion-photo video, trailers).
//!
//! PNG gets its textual / EXIF chunks removed (lossless); WebP (still or animated) loses its EXIF / XMP chunks (lossless); MP4 / MOV lose their
//! location atoms in place (see `strip_mp4_location`). HEIC / HEIF is transcoded by the platform (Android `ImageDecoder`, iOS ImageIO). GIF loses comment / XMP blocks (frames untouched) and
//! documents are returned unchanged. The send path ([`prepare_photo`]) is FAIL CLOSED and content-sniffed (see `media_sniff`). Pure functions over bytes: no I/O, no engine; callers run them off the main thread.

use std::path::Path;

use crate::{Result, SyncError};

/// JPEG quality of a re-encode (cameras typically write 90-97). With 4:2:0 chroma this lands near the size of the original.
pub const REENCODE_QUALITY: u8 = 92;
/// A picture above this many pixels is not decoded (a 64 MP RGB buffer is 192 MB); it keeps an orientation-only EXIF block instead.
pub const MAX_REENCODE_PIXELS: u64 = 64_000_000;

/// What happened to a photo, for tests and the hand-off numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prep {
    /// Not a picture this module handles; the bytes are unchanged.
    Untouched,
    /// Metadata removed, pixels untouched.
    Stripped,
    /// Pixels rotated upright and re-encoded.
    Rotated,
    /// Metadata removed but the pixels could not be rotated; a minimal orientation-only EXIF block was kept.
    OrientationKept,
    /// A picture format the core cannot clean (HEIC / HEIF / AVIF / TIFF / RAW...). The file is UNCHANGED and still carries its metadata: the caller must
    /// re-encode it through the platform decoder (and run [`prepare_photo`] on the result) or refuse the send. Never send it as it is.
    NeedsTranscode,
}

fn be16(b: &[u8], i: usize) -> Option<u16> { Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?)) }

/// One parsed JPEG segment before the image data: `(marker, start, end)` where `start..end` spans marker + length + payload.
struct Seg { marker: u8, start: usize, end: usize }

/// Walks the JPEG: the header segments up to (and including) the first SOS, then the entropy data and any further scans up to EOI.
/// Returns the segments plus the offset just after EOI. `None` for anything that is not a well-formed JPEG.
fn walk(b: &[u8]) -> Option<(Vec<Seg>, usize)> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 { return None; }
    let mut segs = Vec::new();
    let mut i = 2usize;
    loop {
        // Fill bytes (0xFF 0xFF ...) may precede a marker.
        while b.get(i) == Some(&0xFF) && b.get(i + 1) == Some(&0xFF) { i += 1; }
        if *b.get(i)? != 0xFF { return None; }
        let m = *b.get(i + 1)?;
        match m {
            0xD9 => return Some((segs, i + 2)),
            0x01 | 0xD0..=0xD7 => { segs.push(Seg { marker: m, start: i, end: i + 2 }); i += 2; continue; }
            _ => {}
        }
        let len = be16(b, i + 2)? as usize;
        if len < 2 || i + 2 + len > b.len() { return None; }
        let end = i + 2 + len;
        segs.push(Seg { marker: m, start: i, end });
        i = end;
        if m == 0xDA {
            // Entropy-coded data: runs to the next marker that is not a stuffed 0xFF00 or a restart.
            loop {
                let p = b[i..].iter().position(|&x| x == 0xFF)? + i;
                match b.get(p + 1) {
                    Some(0x00) | Some(0xD0..=0xD7) => i = p + 2,
                    Some(0xFF) => i = p + 1,
                    Some(_) => { i = p; break; }
                    None => return None,
                }
            }
        }
    }
}

/// The EXIF Orientation (1-8) of a JPEG; 1 when absent, malformed or out of range.
pub fn exif_orientation(b: &[u8]) -> u8 {
    let Some((segs, _)) = walk(b) else { return 1 };
    for s in segs.iter().filter(|s| s.marker == 0xE1) {
        let p = &b[s.start + 4..s.end];
        if p.len() > 14 && &p[..6] == b"Exif\0\0" {
            if let Some(o) = tiff_orientation(&p[6..]) { return o; }
        }
    }
    1
}

fn tiff_orientation(t: &[u8]) -> Option<u8> {
    let le = match t.get(..2)? { b"II" => true, b"MM" => false, _ => return None };
    let u16_at = |i: usize| -> Option<u16> { let v: [u8; 2] = t.get(i..i + 2)?.try_into().ok()?; Some(if le { u16::from_le_bytes(v) } else { u16::from_be_bytes(v) }) };
    let u32_at = |i: usize| -> Option<u32> { let v: [u8; 4] = t.get(i..i + 4)?.try_into().ok()?; Some(if le { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) }) };
    if u16_at(2)? != 42 { return None; }
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    for k in 0..n.min(512) {
        let e = ifd + 2 + k * 12;
        if u16_at(e)? == 0x0112 {
            // SHORT, count 1: the value sits in the first two bytes of the 4-byte value field.
            let v = u16_at(e + 8)?;
            return if (1..=8).contains(&v) { Some(v as u8) } else { None };
        }
    }
    None
}

/// A complete EXIF segment holding ONLY the orientation tag (big-endian TIFF).
fn minimal_tiff(orientation: u8) -> Vec<u8> {
    let mut p: Vec<u8> = b"MM\0\x2a\0\0\0\x08".to_vec();
    p.extend_from_slice(&[0, 1]); // one IFD entry
    p.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, orientation, 0, 0]); // Orientation, SHORT, count 1
    p.extend_from_slice(&[0, 0, 0, 0]); // no next IFD
    p
}

fn minimal_exif(orientation: u8) -> Vec<u8> {
    let mut p = b"Exif\0\0".to_vec();
    p.extend(minimal_tiff(orientation));
    let mut s = vec![0xFF, 0xE1];
    s.extend_from_slice(&((p.len() + 2) as u16).to_be_bytes());
    s.extend(p);
    s
}

/// Whether a header segment survives the strip.
fn keep(b: &[u8], s: &Seg) -> bool {
    match s.marker {
        0xE0 => true,                                                        // JFIF
        0xE2 => b.get(s.start + 4..s.start + 16) == Some(b"ICC_PROFILE\0"),   // ICC colour profile (not MPF)
        0xEE => true,                                                        // Adobe colour transform
        0xE1 | 0xE3..=0xED | 0xEF | 0xFE => false,                           // EXIF / XMP, vendor blocks, IPTC, comments
        _ => true,                                                           // tables, frame, scan, restart
    }
}

/// The JPEG with its metadata segments and trailing bytes removed; the image data is copied untouched. `extra` goes right after SOI.
fn strip_jpeg(b: &[u8], extra: Option<&[u8]>) -> Option<Vec<u8>> {
    let (segs, eoi) = walk(b)?;
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(&[0xFF, 0xD8]);
    if let Some(x) = extra { out.extend_from_slice(x); }
    let mut pos = 2usize;
    for s in &segs {
        // Bytes between segments are entropy data (after an SOS): copy them as they are.
        if s.start > pos { out.extend_from_slice(&b[pos..s.start]); }
        if keep(b, s) { out.extend_from_slice(&b[s.start..s.end]); }
        pos = s.end;
    }
    out.extend_from_slice(&b[pos..eoi]); // the last scan's data and the EOI marker
    Some(out)
}

/// Source pixel `(sx, sy)` for upright pixel `(x, y)` of a `w` x `h` source under EXIF `orientation`.
#[inline]
pub(crate) fn source_of(orientation: u8, w: usize, h: usize, x: usize, y: usize) -> (usize, usize) {
    match orientation {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (y, h - 1 - x),
        7 => (w - 1 - y, h - 1 - x),
        8 => (w - 1 - y, x),
        _ => (x, y),
    }
}

/// Rows of the upright picture, produced on demand from the sideways RGB buffer.
struct Upright<'a> { rgb: &'a [u8], w: usize, h: usize, orientation: u8 }

impl jpeg_encoder::ImageBuffer for Upright<'_> {
    fn get_jpeg_color_type(&self) -> jpeg_encoder::JpegColorType { jpeg_encoder::JpegColorType::Ycbcr }
    fn width(&self) -> u16 { (if self.orientation >= 5 { self.h } else { self.w }) as u16 }
    fn height(&self) -> u16 { (if self.orientation >= 5 { self.w } else { self.h }) as u16 }
    fn fill_buffers(&self, y: u16, buffers: &mut [Vec<u8>; 4]) {
        let ow = if self.orientation >= 5 { self.h } else { self.w };
        for x in 0..ow {
            let (sx, sy) = source_of(self.orientation, self.w, self.h, x, y as usize);
            let i = (sy * self.w + sx) * 3;
            let (r, g, b) = (self.rgb[i] as f32, self.rgb[i + 1] as f32, self.rgb[i + 2] as f32);
            // JFIF full-range BT.601, the same transform the encoder's own RGB path uses.
            buffers[0].push((0.299 * r + 0.587 * g + 0.114 * b).round().clamp(0.0, 255.0) as u8);
            buffers[1].push((128.0 - 0.168_736 * r - 0.331_264 * g + 0.5 * b).round().clamp(0.0, 255.0) as u8);
            buffers[2].push((128.0 + 0.5 * r - 0.418_688 * g - 0.081_312 * b).round().clamp(0.0, 255.0) as u8);
        }
    }
}

fn icc_of(b: &[u8]) -> Option<Vec<u8>> {
    // One-chunk profiles only (the near-universal case: sRGB / Display P3 are a few hundred bytes to a few KB).
    let (segs, _) = walk(b)?;
    let chunks: Vec<&Seg> = segs.iter().filter(|s| s.marker == 0xE2 && b.get(s.start + 4..s.start + 16) == Some(b"ICC_PROFILE\0")).collect();
    if chunks.len() != 1 { return None; }
    let s = chunks[0];
    let p = b.get(s.start + 18..s.end)?; // after "ICC_PROFILE\0" + chunk index + chunk count
    (!p.is_empty()).then(|| p.to_vec())
}

fn rotate_reencode(b: &[u8], orientation: u8) -> Option<Vec<u8>> {
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(zune_jpeg::zune_core::bytestream::ZCursor::new(b), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB));
    dec.decode_headers().ok()?;
    let info = dec.info()?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 || (w as u64) * (h as u64) > MAX_REENCODE_PIXELS { return None; }
    let rgb = dec.decode().ok()?;
    if rgb.len() != w * h * 3 { return None; }
    let mut out = Vec::with_capacity(b.len());
    let mut enc = jpeg_encoder::Encoder::new(&mut out, REENCODE_QUALITY);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    if let Some(icc) = icc_of(b) { enc.add_icc_profile(&icc).ok()?; }
    enc.encode_image(Upright { rgb: &rgb, w, h, orientation }).ok()?;
    Some(out)
}

/// PNG: drop the chunks that carry metadata (`eXIf`, `tEXt`, `zTXt`, `iTXt`, `tIME`); every other chunk is copied untouched.
fn strip_png(b: &[u8]) -> Option<Vec<u8>> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !b.starts_with(SIG) { return None; }
    let mut out = SIG.to_vec();
    let mut i = SIG.len();
    while i + 12 <= b.len() {
        let len = u32::from_be_bytes(b[i..i + 4].try_into().ok()?) as usize;
        let end = i.checked_add(12)?.checked_add(len)?;
        if end > b.len() { return None; }
        if !matches!(&b[i + 4..i + 8], b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") { out.extend_from_slice(&b[i..end]); }
        let last = &b[i + 4..i + 8] == b"IEND";
        i = end;
        if last { return Some(out); }
    }
    None
}


/// WebP (still or animated): drop the `EXIF` and `XMP ` chunks and clear their `VP8X` flags; every other chunk (pixels, animation frames, ICC,
/// alpha) is copied untouched, so an animated WebP stays animated and nothing is re-encoded. The RIFF size is rewritten.
fn strip_webp(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 20 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" { return None; }
    let riff = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
    let end = riff.checked_add(8)?.min(b.len());
    let mut out = b[..12].to_vec();
    let (mut keep_exif, mut vp8x_at) = (false, None::<usize>);
    let mut i = 12usize;
    while i + 8 <= end {
        let tag = &b[i..i + 4];
        let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let next = i.checked_add(8)?.checked_add(len)?.checked_add(len & 1)?;
        if next > b.len() { return None; }
        if tag == b"EXIF" {
            // A stored-sideways picture says so only here: keep ONE chunk holding just the orientation (no GPS, no time, no make).
            let p = &b[i + 8..i + 8 + len];
            let t = if p.starts_with(b"Exif\0\0") { &p[6..] } else { p };
            if let Some(o) = tiff_orientation(t).filter(|o| *o != 1) {
                let tiff = minimal_tiff(o);
                out.extend_from_slice(b"EXIF");
                out.extend_from_slice(&(tiff.len() as u32).to_le_bytes());
                out.extend(tiff);
                if out.len() % 2 == 1 { out.push(0); }
                keep_exif = true;
            }
        } else if tag == b"XMP " {
            // dropped
        } else if tag == b"VP8X" && len >= 10 {
            let mut c = b[i..next.min(b.len())].to_vec();
            c[8] &= !0x0C; // XMP (0x04) and EXIF (0x08) present flags; EXIF is set again below when an orientation survives
            vp8x_at = Some(out.len());
            out.extend(c);
        } else {
            out.extend_from_slice(&b[i..next]);
        }
        i = next;
    }
    if let (true, Some(at)) = (keep_exif, vp8x_at) { out[at + 8] |= 0x08; }
    let riff_len = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff_len.to_le_bytes());
    Some(out)
}

// ---- MP4 / QuickTime location --------------------------------------------------------------------------------------------------------------------
//
// A phone video carries the capture position in `moov`: `udta/©xyz` (Android MediaRecorder, most Android cameras, GoPro), `udta/loci`, and (iPhone
// QuickTime) `meta` -> `keys` + `ilst` entries whose key is `com.apple.quicktime.location.*`. The fix needs no re-encode and moves no byte: each such
// box is renamed `free` and its payload zeroed IN PLACE, so every size and every chunk offset stays valid and the video plays identically.

fn be32(b: &[u8], i: usize) -> Option<u32> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)) }

/// `(header size, total size)` of the box at `i` inside a buffer of `end` bytes, or None when malformed.
fn box_at(b: &[u8], i: usize, end: usize) -> Option<(usize, usize)> {
    let sz = be32(b, i)? as usize;
    match sz {
        0 => end.checked_sub(i).filter(|n| *n >= 8).map(|n| (8, n)),
        // Sizes are the file's, i.e. hostile: every sum is checked, and a box must lie inside its parent (I-07 / A3).
        1 => {
            let big = usize::try_from(u64::from_be_bytes(b.get(i.checked_add(8)?..i.checked_add(16)?)?.try_into().ok()?)).ok()?;
            (big >= 16 && i.checked_add(big)? <= end).then_some((16, big))
        }
        s if s >= 8 && i.checked_add(s)? <= end => Some((8, s)),
        _ => None,
    }
}

/// Free the location boxes found under `b[start..end]` (a container's children). Returns how many boxes were cleared.
fn free_location(b: &mut [u8], start: usize, end: usize, depth: u8, budget: &mut usize) -> usize {
    if depth > 6 { return 0; }
    let mut n = 0;
    let mut i = start;
    let mut keys_loc: Vec<u32> = Vec::new(); // 1-based ilst indices that are location keys (QuickTime mdta)
    while i.saturating_add(8) <= end {
        // Every box is at least 8 bytes so the walk always advances; the budget also bounds the work on a file made of tiny boxes.
        if *budget == 0 { break; }
        *budget -= 1;
        let Some((hdr, total)) = box_at(b, i, end) else { break };
        let ty: [u8; 4] = b[i + 4..i + 8].try_into().unwrap();
        let body = i + hdr;
        let stop = i + total;
        match &ty {
            b"moov" | b"trak" | b"udta" | b"mdia" | b"minf" | b"stbl" => n += free_location(b, body, stop, depth + 1, budget),
            b"meta" => {
                // ISO `meta` is a full box (4 bytes of version/flags); QuickTime's has none.
                let inner = if be32(b, body) == Some(0) { body + 4 } else { body };
                n += free_location(b, inner, stop, depth + 1, budget);
            }
            b"keys" => {
                // version/flags, entry count, then entries: size, namespace, key bytes.
                let count = be32(b, body + 4).unwrap_or(0) as usize;
                let mut p = body + 8;
                for idx in 1..=count.min(4096) {
                    let Some(sz) = be32(b, p).map(|x| x as usize) else { break };
                    if sz < 8 || p.checked_add(sz).is_none_or(|e| e > stop) { break; }
                    if String::from_utf8_lossy(&b[p + 8..p + sz]).to_ascii_lowercase().contains("location") {
                        keys_loc.push(idx as u32);
                        for x in &mut b[p + 8..p + sz] { *x = b'_'; } // the key name itself goes too
                    }
                    p += sz;
                }
            }
            b"ilst" => {
                let mut p = body;
                while p.saturating_add(8) <= stop {
                    if *budget == 0 { break; }
                    *budget -= 1;
                    let Some((_, t)) = box_at(b, p, stop) else { break };
                    let idx = be32(b, p + 4).unwrap_or(0);
                    let ty4: [u8; 4] = b[p + 4..p + 8].try_into().unwrap();
                    // QuickTime items are named by their `keys` index; iTunes-style items by a four-character code (`©xyz`).
                    if keys_loc.contains(&idx) || matches!(&ty4, [0xA9, b'x', b'y', b'z'] | [0xA9, b'x', b'y', b'Z']) { clear(b, p, t); n += 1; }
                    p += t;
                }
            }
            [0xA9, b'x', b'y', b'z'] | [0xA9, b'x', b'y', b'Z'] | b"loci" | b"gps " | b"GPS " | b"\xA9gps" => { clear(b, i, total); n += 1; }
            _ => {}
        }
        if total == 0 { break; }
        i = stop;
    }
    n
}

/// Rename the box at `i` (`total` bytes) `free` and zero its payload.
fn clear(b: &mut [u8], i: usize, total: usize) {
    let hdr = if be32(b, i) == Some(1) { 16 } else { 8 };
    b[i + 4..i + 8].copy_from_slice(b"free");
    for x in &mut b[i + hdr..i + total] { *x = 0; }
}

/// Boxes visited per buffer (a 128 MiB `moov` of minimal boxes is ~16M; nobody's real one has a tenth of that).
const MP4_BOX_BUDGET: usize = 2_000_000;

/// Clear the location atoms of one `moov` (or any top-level container) buffer; `Some(n)` boxes cleared.
pub fn strip_mp4_location(buf: &mut [u8]) -> usize {
    let end = buf.len();
    let mut budget = MP4_BOX_BUDGET;
    free_location(buf, 0, end, 0, &mut budget)
}

/// Same, on a file, in place: only the `moov`-family boxes are read (never `mdat`), so a multi-GB video costs a few KB of I/O. Returns boxes cleared.
fn strip_mp4_file(path: &str) -> std::io::Result<usize> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    let len = f.metadata()?.len();
    let (mut pos, mut cleared) = (0u64, 0usize);
    let mut boxes = 0usize;
    while pos.saturating_add(8) <= len {
        boxes += 1;
        if boxes > 1_000_000 { break; }
        let mut h = [0u8; 16];
        f.seek(SeekFrom::Start(pos))?;
        let got = f.read(&mut h)?;
        if got < 8 { break; }
        let sz32 = u32::from_be_bytes(h[..4].try_into().unwrap()) as u64;
        let total = match sz32 { 0 => len - pos, 1 if got >= 16 => u64::from_be_bytes(h[8..16].try_into().unwrap()), s => s };
        if total < 8 || pos.checked_add(total).is_none_or(|e| e > len) { break; }
        if matches!(&h[4..8], b"moov" | b"udta" | b"meta") && total <= 128 * 1024 * 1024 {
            let mut buf = vec![0u8; total as usize];
            f.seek(SeekFrom::Start(pos))?;
            f.read_exact(&mut buf)?;
            let n = strip_mp4_location(&mut buf);
            if n > 0 { f.seek(SeekFrom::Start(pos))?; f.write_all(&buf)?; cleared += n; }
        }
        pos += total; // checked above: total >= 8 and pos + total <= len, so this advances and cannot wrap
    }
    Ok(cleared)
}

/// Prepare picture bytes for sending. Never fails: bytes that are not a picture this module knows come back unchanged.
pub fn prepare_photo_bytes(b: &[u8]) -> (Vec<u8>, Prep) {
    if b.starts_with(&[0xFF, 0xD8]) {
        let o = exif_orientation(b);
        if o == 1 {
            return strip_jpeg(b, None).map_or((b.to_vec(), Prep::Untouched), |v| (v, Prep::Stripped));
        }
        if let Some(v) = rotate_reencode(b, o) { return (v, Prep::Rotated); }
        return strip_jpeg(b, Some(&minimal_exif(o))).map_or((b.to_vec(), Prep::Untouched), |v| (v, Prep::OrientationKept));
    }
    if b.starts_with(b"\x89PNG") {
        return strip_png(b).map_or((b.to_vec(), Prep::Untouched), |v| (v, Prep::Stripped));
    }
    if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return strip_webp(b).map_or((b.to_vec(), Prep::Untouched), |v| (v, Prep::Stripped));
    }
    (b.to_vec(), Prep::Untouched)
}

/// Strict twin of [`prepare_photo_bytes`] for the SEND path: the type comes from the CONTENT, and a picture this module recognises but cannot clean is an
/// `Err`, never a pass-through. JPEG / PNG / WebP / GIF are cleaned; other picture formats come back as [`Prep::NeedsTranscode`] with the bytes unchanged.
pub fn prepare_photo_bytes_strict(b: &[u8]) -> Result<(Vec<u8>, Prep)> {
    use crate::media_sniff::{sniff, strip_gif, Kind};
    let cant = |what: &str| SyncError::State(format!("Couldn’t remove the location from this {what}, so it wasn’t sent."));
    match sniff(b) {
        Kind::Jpeg => { let (o, how) = prepare_photo_bytes(b); if how == Prep::Untouched { Err(cant("photo")) } else { Ok((o, how)) } }
        Kind::Png => strip_png(b).map(|v| (v, Prep::Stripped)).ok_or_else(|| cant("picture")),
        Kind::Webp => strip_webp(b).map(|v| (v, Prep::Stripped)).ok_or_else(|| cant("picture")),
        Kind::Gif => strip_gif(b).map(|v| (v, Prep::Stripped)).ok_or_else(|| cant("picture")),
        Kind::NeedsTranscode => Ok((b.to_vec(), Prep::NeedsTranscode)),
        Kind::NoMetadata | Kind::Video | Kind::Mp4 | Kind::Other => Ok((b.to_vec(), Prep::Untouched)),
    }
}

/// Rewrite the staged outgoing file at `path` in place, FAIL CLOSED. The kind comes from the file's first bytes (magic), never from `mime` or the name:
/// JPEG, PNG, WebP and GIF lose their metadata (an animated WebP / GIF stays animated), MP4 / QuickTime lose their location atoms. HEIC / HEIF / AVIF / TIFF /
/// RAW and other formats the core cannot clean return `Ok(Prep::NeedsTranscode)` with the file untouched: the platform must re-encode them, or refuse.
/// Any recognised picture or video that cannot be cleaned, and any file DECLARED `image/*` or `video/*` whose content is not a format this module
/// understands, is an `Err` (the caller must not send the original). Other files (documents) are `Untouched`. Blocking: call it off the main thread.
pub fn prepare_photo(path: &str, mime: &str) -> Result<Prep> {
    use crate::media_sniff::{sniff, Kind};
    use std::io::Read;
    let m = mime.to_ascii_lowercase();
    let mut head = [0u8; 32];
    let n = { let mut f = std::fs::File::open(path).map_err(|e| SyncError::State(format!("can't read the file: {e}")))?; f.read(&mut head).map_err(|e| SyncError::State(format!("can't read the file: {e}")))? };
    let kind = sniff(&head[..n]);
    match kind {
        Kind::Mp4 => {
            let n = strip_mp4_file(path).map_err(|e| SyncError::State(format!("Couldn’t remove the location from this video, so it wasn’t sent ({e}).")))?;
            return Ok(if n > 0 { Prep::Stripped } else { Prep::Untouched });
        }
        Kind::NeedsTranscode => return Ok(Prep::NeedsTranscode),
        Kind::NoMetadata | Kind::Video => return Ok(Prep::Untouched),
        Kind::Other => {
            // Unknown content. A document is fine; something that CLAIMS to be a picture or video (and is not svg text, which holds no EXIF) is not: it cannot be
            // verified, so it does not go out.
            let claims_media = (m.starts_with("image/") && m != "image/svg+xml") || m.starts_with("video/");
            return if claims_media { Err(SyncError::State("Couldn’t check this picture or video for location data, so it wasn’t sent.".into())) } else { Ok(Prep::Untouched) };
        }
        Kind::Jpeg | Kind::Png | Kind::Webp | Kind::Gif => {}
    }
    let bytes = std::fs::read(path).map_err(|e| SyncError::State(format!("can't read the file: {e}")))?;
    let (out, how) = prepare_photo_bytes_strict(&bytes)?;
    if how == Prep::Untouched { return Ok(how); }
    let tmp = Path::new(path).with_extension("prep");
    std::fs::write(&tmp, &out).map_err(|e| SyncError::State(format!("can't write the file: {e}")))?;
    std::fs::rename(&tmp, path).map_err(|e| { let _ = std::fs::remove_file(&tmp); SyncError::State(format!("can't write the file: {e}")) })?;
    Ok(how)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny asymmetric picture: 6 wide x 4 tall, a red block in the top-LEFT corner, blue elsewhere.
    fn sample(w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0u8; w * h * 3];
        for y in 0..h { for x in 0..w {
            let i = (y * w + x) * 3;
            let red = x < w / 3 && y < h / 2;
            px[i..i + 3].copy_from_slice(if red { &[255, 0, 0] } else { &[0, 0, 255] });
        } }
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, 95);
        e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
        e.encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        out
    }

    /// Insert an EXIF segment (orientation + a fake GPS-ish marker string) and an XMP + comment, right after SOI.
    fn with_meta(j: &[u8], orientation: u8) -> Vec<u8> {
        let mut tiff: Vec<u8> = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&[2, 0]);
        tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
        tiff.extend_from_slice(&[0x0F, 0x01, 2, 0, 12, 0, 0, 0, 0, 0, 0, 0]); // Make (ASCII, bogus offset: ignored)
        tiff.extend_from_slice(&[0, 0, 0, 0]);
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend(tiff);
        exif.extend_from_slice(b"GPSLatitude=47.123 SECRET-LOCATION");
        let seg = |m: u8, p: &[u8]| { let mut s = vec![0xFF, m]; s.extend_from_slice(&((p.len() + 2) as u16).to_be_bytes()); s.extend_from_slice(p); s };
        let mut out = vec![0xFF, 0xD8];
        out.extend(seg(0xE1, &exif));
        out.extend(seg(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta>SECRET-XMP</x:xmpmeta>"));
        out.extend(seg(0xFE, b"SECRET-COMMENT"));
        out.extend_from_slice(&j[2..]);
        out.extend_from_slice(b"TRAILER-SECRET-MOTION-PHOTO-VIDEO");
        out
    }

    fn decode(b: &[u8]) -> (usize, usize, Vec<u8>) {
        let mut d = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(b));
        let px = d.decode().unwrap();
        let i = d.info().unwrap();
        (i.width as usize, i.height as usize, px)
    }

    fn has(hay: &[u8], needle: &[u8]) -> bool { hay.windows(needle.len()).any(|w| w == needle) }

    #[test]
    fn reads_orientation_both_endiannesses() {
        let base = sample(6, 4);
        for o in 1..=8u8 { assert_eq!(exif_orientation(&with_meta(&base, o)), o); }
        assert_eq!(exif_orientation(&base), 1);
        // Big-endian block.
        let mut p = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1]; j.extend_from_slice(&((p.len() + 2) as u16).to_be_bytes()); j.append(&mut p); j.extend_from_slice(&base[2..]);
        assert_eq!(exif_orientation(&j), 6);
        // Out-of-range and junk fall back to 1.
        assert_eq!(exif_orientation(&with_meta(&base, 9)), 1);
        assert_eq!(exif_orientation(b"not a jpeg"), 1);
    }

    #[test]
    fn orientation_one_is_a_lossless_strip() {
        let base = sample(6, 4);
        let dirty = with_meta(&base, 1);
        let (clean, how) = prepare_photo_bytes(&dirty);
        assert_eq!(how, Prep::Stripped);
        for secret in [&b"SECRET-LOCATION"[..], b"SECRET-XMP", b"SECRET-COMMENT", b"TRAILER-SECRET", b"Exif"] { assert!(!has(&clean, secret), "{:?} leaked", String::from_utf8_lossy(secret)); }
        // Byte-for-byte the original picture: the stream is identical to what the encoder wrote.
        assert_eq!(clean, base);
        assert_eq!(exif_orientation(&clean), 1);
    }

    #[test]
    fn every_orientation_comes_out_upright_with_no_metadata() {
        // The stored (sideways) picture is `base`; orientation `o` says how to display it. The expected upright picture is the
        // reference mapping applied to the DECODED stored pixels.
        let (w, h) = (48usize, 32usize); // red block = the top-left 16 x 16 (whole chroma blocks, so 4:2:0 does not smear it)
        let base = sample(w, h);
        let (_, _, stored) = decode(&base);
        for o in 2..=8u8 {
            let (out, how) = prepare_photo_bytes(&with_meta(&base, o));
            assert_eq!(how, Prep::Rotated, "orientation {o}");
            assert!(!has(&out, b"SECRET") && !has(&out, b"Exif"), "orientation {o} leaked metadata");
            assert_eq!(exif_orientation(&out), 1, "orientation {o}");
            let (ow, oh, px) = decode(&out);
            let (ew, eh) = if o >= 5 { (h, w) } else { (w, h) };
            assert_eq!((ow, oh), (ew, eh), "orientation {o} dimensions");
            // Compare by the corner colours (chroma subsampling blurs edges, so sample block centres): red block moves with the pixels.
            let red_at = |px: &[u8], pw: usize, x: usize, y: usize| { let i = (y * pw + x) * 3; px[i] > 150 && px[i + 2] < 100 };
            // Where does the source's red block centre (x=1, y=0..1) land?
            for (sx, sy) in [(4usize, 4usize), (8, 8), (40, 6), (30, 26), (6, 26)] {
                // upright pixel that maps back to (sx, sy)
                let (mut ux, mut uy) = (0, 0);
                'f: for y in 0..eh { for x in 0..ew { if source_of(o, w, h, x, y) == (sx, sy) { ux = x; uy = y; break 'f; } } }
                let want = { let i = (sy * w + sx) * 3; stored[i] > 150 && stored[i + 2] < 100 };
                let i = (uy * ow + ux) * 3;
                assert_eq!(red_at(&px, ow, ux, uy), want, "orientation {o}: source ({sx},{sy}) -> upright ({ux},{uy}) rgb {:?}", &px[i..i + 3]);
            }
        }
    }

    #[test]
    fn orientation_six_turns_a_landscape_file_into_a_portrait() {
        // The owner's bug: a phone photo stored 6x4 (landscape) with orientation 6 must come out 4x6 (portrait) and upright.
        let (out, how) = prepare_photo_bytes(&with_meta(&sample(6, 4), 6));
        assert_eq!(how, Prep::Rotated);
        let (w, h, px) = decode(&out);
        assert_eq!((w, h), (4, 6));
        // Source top-left (red) is rotated 90 clockwise: it ends up top-RIGHT.
        let at = |x: usize, y: usize| { let i = (y * w + x) * 3; (px[i], px[i + 2]) };
        assert!(at(3, 0).0 > 150 && at(3, 0).1 < 100, "top-right should be red, got {:?}", at(3, 0));
        assert!(at(0, 5).1 > 150 && at(0, 5).0 < 100, "bottom-left should be blue, got {:?}", at(0, 5));
    }

    #[test]
    fn unrotatable_keeps_only_the_orientation() {
        // A file with headers but no scan cannot be decoded: no GPS, but the tag survives.
        let base = sample(6, 4);
        let sos = base.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        let mut broken = base[..sos].to_vec(); // no scan at all: well-formed headers, nothing to decode
        broken.extend_from_slice(&[0xFF, 0xD9]);
        let (out, how) = prepare_photo_bytes(&with_meta(&broken, 8));
        assert_eq!(how, Prep::OrientationKept);
        assert!(!has(&out, b"SECRET"));
        assert_eq!(exif_orientation(&out), 8);
        // Exactly one APP1 and it is tiny.
        let (segs, _) = walk(&out).unwrap();
        let app1: Vec<_> = segs.iter().filter(|s| s.marker == 0xE1).collect();
        assert_eq!(app1.len(), 1);
        assert!(app1[0].end - app1[0].start < 40);
    }

    #[test]
    fn icc_profile_survives_a_strip_and_a_rotate() {
        let base = sample(6, 4);
        let mut icc = b"ICC_PROFILE\0\x01\x01".to_vec();
        icc.extend_from_slice(b"FAKE-PROFILE-BYTES-0123456789");
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE2];
        j.extend_from_slice(&((icc.len() + 2) as u16).to_be_bytes()); j.extend(&icc); j.extend_from_slice(&base[2..]);
        let (kept, how) = prepare_photo_bytes(&j);
        assert_eq!(how, Prep::Stripped);
        assert!(has(&kept, b"FAKE-PROFILE-BYTES"));
        // A rotate carries the profile too.
        let mut r = with_meta(&base, 6);
        let at = r.len() - b"TRAILER-SECRET-MOTION-PHOTO-VIDEO".len();
        r.truncate(at);
        let mut j2 = vec![0xFF, 0xD8, 0xFF, 0xE2];
        j2.extend_from_slice(&((icc.len() + 2) as u16).to_be_bytes()); j2.extend(&icc); j2.extend_from_slice(&r[2..]);
        let (rot, how) = prepare_photo_bytes(&j2);
        assert_eq!(how, Prep::Rotated);
        assert!(has(&rot, b"FAKE-PROFILE-BYTES"));
    }

    #[test]
    fn rotate_size_stays_close_to_the_original() {
        // A noisy 256 x 192 picture, so the size means something.
        let (w, h) = (256usize, 192usize);
        let mut s = 12345u32;
        let px: Vec<u8> = (0..w * h * 3).map(|i| { s = s.wrapping_mul(1664525).wrapping_add(1013904223); (((s >> 24) as usize + (i / 3 % w)) % 256) as u8 }).collect();
        let mut j = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut j, 94);
        e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
        e.encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        let (out, how) = prepare_photo_bytes(&with_meta(&j, 6));
        assert_eq!(how, Prep::Rotated);
        let ratio = out.len() as f64 / j.len() as f64;
        assert!((0.7..1.3).contains(&ratio), "re-encode changed the size by x{ratio:.2}");
    }

    #[test]
    fn png_text_and_exif_chunks_go_pixels_stay() {
        let chunk = |t: &[u8], d: &[u8]| { let mut c = (d.len() as u32).to_be_bytes().to_vec(); c.extend_from_slice(t); c.extend_from_slice(d); c.extend_from_slice(&[0, 0, 0, 0]); c };
        let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
        p.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]));
        p.extend(chunk(b"eXIf", b"SECRET-GPS"));
        p.extend(chunk(b"tEXt", b"Comment\0SECRET-TEXT"));
        p.extend(chunk(b"IDAT", b"pixels"));
        p.extend(chunk(b"IEND", b""));
        let (out, how) = prepare_photo_bytes(&p);
        assert_eq!(how, Prep::Stripped);
        assert!(!has(&out, b"SECRET") && has(&out, b"pixels") && has(&out, b"IEND"));
    }

    #[test]
    fn other_types_and_junk_are_untouched() {
        for b in [&b"GIF89a....."[..], b"RIFF....WEBPVP8 ", b"", b"\xFF\xD8garbage"] {
            let (out, how) = prepare_photo_bytes(b);
            assert_eq!(out, b);
            assert_eq!(how, Prep::Untouched);
        }
    }

    #[test]
    fn prepare_photo_rewrites_the_file_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("shot");
        std::fs::write(&f, with_meta(&sample(6, 4), 6)).unwrap();
        assert_eq!(prepare_photo(f.to_str().unwrap(), "image/jpeg").unwrap(), Prep::Rotated);
        let out = std::fs::read(&f).unwrap();
        assert_eq!(decode(&out).0, 4);
        assert!(!dir.path().join("shot.prep").exists());
        // Another mime is never touched.
        std::fs::write(&f, b"SECRET").unwrap();
        assert_eq!(prepare_photo(f.to_str().unwrap(), "application/pdf").unwrap(), Prep::Untouched);
        assert!(prepare_photo("/nonexistent/x", "image/jpeg").is_err());
    }

    #[test]
    fn webp_loses_exif_and_xmp_keeps_the_frames() {
        let chunk = |t: &[u8], d: &[u8]| { let mut c = t.to_vec(); c.extend_from_slice(&(d.len() as u32).to_le_bytes()); c.extend_from_slice(d); if d.len() % 2 == 1 { c.push(0); } c };
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &[0x1E, 0, 0, 0, 5, 0, 0, 5, 0, 0])); // animation + EXIF + XMP flags (0x02 | 0x04 | 0x08 | 0x10 alpha)
        body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
        body.extend(chunk(b"ANMF", b"FRAME-ONE-PIXELS"));
        body.extend(chunk(b"EXIF", b"II*\0GPS SECRET-WEBP-GPS odd"));   // no readable orientation: dropped whole
        body.extend(chunk(b"XMP ", b"<x:xmpmeta>SECRET-XMP</x:xmpmeta>"));
        body.extend(chunk(b"ANMF", b"FRAME-TWO-PIXELS"));
        let mut f = b"RIFF".to_vec(); f.extend_from_slice(&(body.len() as u32).to_le_bytes()); f.extend(body);
        let (out, how) = prepare_photo_bytes(&f);
        assert_eq!(how, Prep::Stripped);
        assert!(!has(&out, b"SECRET") && has(&out, b"FRAME-ONE-PIXELS") && has(&out, b"FRAME-TWO-PIXELS") && has(&out, b"ANIM"));
        assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize, out.len() - 8);
        let vp8x = out.windows(4).position(|w| w == b"VP8X").unwrap();
        assert_eq!(out[vp8x + 8] & 0x0C, 0);
        assert_eq!(out[vp8x + 8] & 0x12, 0x12, "animation and alpha flags survive");
    }

    fn mp4_box(t: &[u8], payload: &[u8]) -> Vec<u8> { let mut b = ((payload.len() + 8) as u32).to_be_bytes().to_vec(); b.extend_from_slice(t); b.extend_from_slice(payload); b }

    fn sample_mp4() -> Vec<u8> {
        let xyz = mp4_box(b"\xA9xyz", b"\0\x12\x15\xc7+47.5000-095.1000/");
        let keep = mp4_box(b"\xA9too", b"Lavf-keep-me");
        let udta = mp4_box(b"udta", &[xyz, keep].concat());
        // QuickTime meta (no version/flags): keys [com.apple.quicktime.location.ISO6709, com.apple.quicktime.make], ilst items 1 and 2.
        let key = |n: &[u8]| { let mut k = ((n.len() + 8) as u32).to_be_bytes().to_vec(); k.extend_from_slice(b"mdta"); k.extend_from_slice(n); k };
        let mut keys_p = vec![0, 0, 0, 0, 0, 0, 0, 2]; keys_p.extend(key(b"com.apple.quicktime.location.ISO6709")); keys_p.extend(key(b"com.apple.quicktime.make"));
        let item = |i: u32, d: &[u8]| { let mut p = ((d.len() + 8) as u32).to_be_bytes().to_vec(); p.extend_from_slice(b"data"); let mut x = i.to_be_bytes().to_vec(); x.extend(vec![0u8; 0]); let _ = x; let inner = mp4_box(b"data", d); let mut o = ((inner.len() + 8) as u32).to_be_bytes().to_vec(); o.extend_from_slice(&i.to_be_bytes()); o.extend(inner); o }; 
        let itunes_xyz = { let inner = mp4_box(b"data", b"\0\0\0\x01\0\0\0\0+47.5000-095.1000/"); mp4_box(b"\xA9xyz", &inner) };
        let ilst = mp4_box(b"ilst", &[item(1, b"+47.5000-095.1000+300/"), item(2, b"Apple"), itunes_xyz].concat());
        let meta = mp4_box(b"meta", &[mp4_box(b"keys", &keys_p), ilst].concat());
        let moov = mp4_box(b"moov", &[mp4_box(b"mvhd", &[0u8; 20]), udta, meta].concat());
        [mp4_box(b"ftyp", b"isom\0\0\x02\0isom"), moov, mp4_box(b"mdat", b"VIDEO-FRAMES-DO-NOT-TOUCH")].concat()
    }

    #[test]
    fn mp4_location_atoms_are_freed_in_place() {
        let orig = sample_mp4();
        let mut v = orig.clone();
        let n = strip_mp4_location(&mut v);
        assert_eq!(n, 3, "udta/xyz, the QuickTime location item and an iTunes-style xyz item");
        assert_eq!(v.len(), orig.len(), "no byte moves");
        assert!(!has(&v, b"47.5000") && !has(&v, b"location") && !has(&v, "\u{a9}xyz".as_bytes()) && !has(&v, b"\xA9xyz"));
        assert!(has(&v, b"Lavf-keep-me") && has(&v, b"Apple") && has(&v, b"com.apple.quicktime.make") && has(&v, b"VIDEO-FRAMES-DO-NOT-TOUCH"));
        // Idempotent.
        assert_eq!(strip_mp4_location(&mut v), 0);
    }

    #[test]
    fn mp4_file_strip_touches_only_moov() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("clip");
        let orig = sample_mp4();
        std::fs::write(&f, &orig).unwrap();
        assert_eq!(prepare_photo(f.to_str().unwrap(), "video/mp4").unwrap(), Prep::Stripped);
        let out = std::fs::read(&f).unwrap();
        assert_eq!(out.len(), orig.len());
        assert!(!has(&out, b"47.5000") && has(&out, b"VIDEO-FRAMES-DO-NOT-TOUCH"));
        assert_eq!(prepare_photo(f.to_str().unwrap(), "video/mp4").unwrap(), Prep::Untouched);
        // A "video" whose bytes are not a video cannot be checked: refused (A9), not sent as it is.
        std::fs::write(&f, b"not a video at all, just bytes").unwrap();
        assert!(prepare_photo(f.to_str().unwrap(), "video/mp4").is_err());
    }

    /// Real files: set CL_PHOTO_PREP_SAMPLES to a directory holding ffmpeg-made `vid_gps.mp4` / `vid_qt.mov` (see the hand-off); skipped otherwise.
    #[test]
    fn real_ffmpeg_samples_lose_their_location() {
        let Ok(dir) = std::env::var("CL_PHOTO_PREP_SAMPLES") else { return };
        for (name, mime) in [("vid_gps.mp4", "video/mp4"), ("vid_qt.mov", "video/quicktime")] {
            let src = std::path::Path::new(&dir).join(name);
            let t = tempfile::tempdir().unwrap();
            let f = t.path().join(name);
            std::fs::copy(&src, &f).unwrap();
            let before = std::fs::read(&f).unwrap();
            assert_eq!(prepare_photo(f.to_str().unwrap(), mime).unwrap(), Prep::Stripped, "{name}");
            let after = std::fs::read(&f).unwrap();
            assert_eq!(before.len(), after.len());
            std::fs::copy(&f, std::path::Path::new(&dir).join(format!("stripped_{name}"))).unwrap();
        }
    }

    #[test]
    fn webp_keeps_only_the_orientation_of_its_exif() {
        let chunk = |t: &[u8], d: &[u8]| { let mut c = t.to_vec(); c.extend_from_slice(&(d.len() as u32).to_le_bytes()); c.extend_from_slice(d); if d.len() % 2 == 1 { c.push(0); } c };
        // A little-endian TIFF with Make + Orientation 6 + a GPS-ish string, behind the optional "Exif\0\0" prefix some writers add.
        let mut tiff: Vec<u8> = b"II*\0\x08\0\0\0\x02\0".to_vec();
        tiff.extend_from_slice(&[0x0F, 0x01, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0]);
        tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        tiff.extend_from_slice(&[0, 0, 0, 0]);
        tiff.extend_from_slice(b"SECRET-GPS-LAT");
        for prefix in [&b""[..], b"Exif\0\0"] {
            let mut body = b"WEBP".to_vec();
            body.extend(chunk(b"VP8X", &[0x18, 0, 0, 0, 5, 0, 0, 5, 0, 0]));
            body.extend(chunk(b"VP8 ", b"PIXELS-OF-THE-PICTURE"));
            body.extend(chunk(b"EXIF", &[prefix, &tiff].concat()));
            let mut f = b"RIFF".to_vec(); f.extend_from_slice(&(body.len() as u32).to_le_bytes()); f.extend(body);
            let (out, how) = prepare_photo_bytes(&f);
            assert_eq!(how, Prep::Stripped);
            assert!(!has(&out, b"SECRET") && has(&out, b"PIXELS-OF-THE-PICTURE"));
            let p = out.windows(4).position(|w| w == b"EXIF").unwrap();
            let len = u32::from_le_bytes(out[p + 4..p + 8].try_into().unwrap()) as usize;
            assert_eq!(tiff_orientation(&out[p + 8..p + 8 + len]), Some(6));
            assert!(len < 40);
            let vp8x = out.windows(4).position(|w| w == b"VP8X").unwrap();
            assert_eq!(out[vp8x + 8] & 0x08, 0x08, "EXIF flag stays set while the chunk exists");
            assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize, out.len() - 8);
        }
    }

    fn atom(ty: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(ty);
        v.extend_from_slice(body);
        v
    }

    /// Audit I-07 / A3: `ftyp`, a size-8 box, then a `size == 1` box with largesize 2^64-8 wrapped `pos + total` back to the earlier
    /// box in release builds, so `strip_mp4_file` never ended. It must now return, and quickly.
    #[test]
    fn an_mp4_atom_size_that_overflows_ends_the_walk() {
        let mut f = atom(b"ftyp", b"isom\0\0\0\0");
        f.extend(atom(b"free", b""));
        f.extend_from_slice(&1u32.to_be_bytes());
        f.extend_from_slice(b"moov");
        f.extend_from_slice(&(u64::MAX - 7).to_be_bytes());
        let dir = std::env::temp_dir().join(format!("cl-mp4-ovf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("v.mp4");
        std::fs::write(&path, &f).unwrap();
        let p = path.to_str().unwrap().to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(strip_mp4_file(&p).unwrap()); });
        let n = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("strip_mp4_file must terminate");
        assert_eq!(n, 0);
        let _ = std::fs::remove_dir_all(&dir);
        // The in-memory walker: same boxes, no panic, nothing cleared.
        let mut buf = f.clone();
        assert_eq!(strip_mp4_location(&mut buf), 0);
        assert_eq!(buf, f);
        // A largesize that merely points past the end is refused too.
        assert_eq!(box_at(&f, f.len() - 16, f.len()), None);
        assert_eq!(box_at(&[0xFF, 0xFF, 0xFF, 0xFF, b'm', b'o', b'o', b'v'], 0, 8), None);
    }

    /// A sane file still has its location atom cleared (the overflow guards did not break the walker).
    #[test]
    fn mp4_location_still_cleared_after_the_overflow_guards() {
        let mut moov_body = atom(b"udta", &atom(&[0xA9, b'x', b'y', b'z'], b"+47.1-122.2/"));
        moov_body.extend(atom(b"free", b"zz"));
        let mut f = atom(b"ftyp", b"isom\0\0\0\0");
        f.extend(atom(b"moov", &moov_body));
        assert_eq!(strip_mp4_location(&mut f), 1);
        assert!(!f.windows(5).any(|w| w == b"+47.1"));
    }

    /// Many tiny boxes: bounded work, never a hang.
    #[test]
    fn a_file_of_minimal_boxes_is_walked_in_bounded_time() {
        let mut f = Vec::new();
        for _ in 0..50_000 { f.extend(atom(b"free", b"")); }
        let mut moov = atom(b"moov", &f);
        assert_eq!(strip_mp4_location(&mut moov), 0);
    }

    // ---- A9: fail closed, kind from content ---------------------------------------------------------------------------------------------------

    fn prep_file(bytes: &[u8], name: &str, mime: &str) -> (tempfile::TempDir, String, Result<Prep>) {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(name);
        std::fs::write(&f, bytes).unwrap();
        let p = f.to_str().unwrap().to_owned();
        let r = prepare_photo(&p, mime);
        (dir, p, r)
    }

    #[test]
    fn an_extensionless_jpeg_with_a_generic_mime_is_still_stripped() {
        // Before: mime application/octet-stream (no extension) -> Untouched -> GPS sent.
        for mime in ["application/octet-stream", "", "image/png", "text/plain"] {
            let (_d, p, r) = prep_file(&with_meta(&sample(6, 4), 1), "IMG_0001", mime);
            assert_eq!(r.unwrap(), Prep::Stripped, "mime {mime:?}");
            assert!(!has(&std::fs::read(&p).unwrap(), b"SECRET"), "mime {mime:?} leaked");
        }
    }

    #[test]
    fn a_malformed_jpeg_is_refused_not_passed_through() {
        // Valid SOI and an EXIF segment whose length runs past the end: walk() fails.
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xF0];
        j.extend_from_slice(b"Exif\0\0GPSLatitude=47.1 SECRET-LOCATION");
        let (_d, p, r) = prep_file(&j, "bad.jpg", "image/jpeg");
        assert!(r.is_err());
        // The strict byte API agrees, the lenient one (emoji uploads) is unchanged.
        assert!(prepare_photo_bytes_strict(&j).is_err());
        assert!(has(&std::fs::read(&p).unwrap(), b"SECRET"), "the file is left as it was; the caller must not send it");
    }

    #[test]
    fn picture_formats_the_core_cannot_clean_ask_for_a_transcode() {
        let heic = [&b"\0\0\0\x18ftypheic\0\0\0\0"[..], b"GPS-SECRET"].concat();
        let avif = [&b"\0\0\0\x1cftypavif\0\0\0\0"[..], b"GPS-SECRET"].concat();
        let tiff = [&b"II*\0\x08\0\0\0"[..], b"GPS-SECRET"].concat();
        let dng = [&b"MM\0*\0\0\0\x08"[..], b"GPS-SECRET"].concat();
        for (name, b) in [("a", &heic), ("b", &avif), ("c", &tiff), ("d", &dng)] {
            // Whatever it is called or declared, it is never reported as fine.
            for mime in ["image/heic", "application/octet-stream", "image/jpeg", ""] {
                let (_d, _p, r) = prep_file(b, name, mime);
                assert_eq!(r.unwrap(), Prep::NeedsTranscode, "{name} {mime:?}");
            }
        }
    }

    #[test]
    fn something_declared_as_a_picture_or_video_but_unknown_is_refused() {
        for mime in ["image/x-unknown", "image/jxx", "video/x-matroska", "video/webm", "video/x-msvideo", "image/jpeg"] {
            let (_d, _p, r) = prep_file(b"definitely not a picture 0123456789", "x", mime);
            assert!(r.is_err(), "{mime}");
        }
        // Documents and svg text are not pictures with EXIF: still fine.
        for mime in ["application/pdf", "application/octet-stream", "text/plain", "image/svg+xml"] {
            let (_d, _p, r) = prep_file(b"%PDF-1.7 hello", "x", mime);
            assert_eq!(r.unwrap(), Prep::Untouched, "{mime}");
        }
    }

    #[test]
    fn a_video_is_found_by_content_too() {
        let (_d, _p, r) = prep_file(&sample_mp4(), "clip", "application/octet-stream");
        assert_eq!(r.unwrap(), Prep::Stripped);
    }

    #[test]
    fn an_animated_gif_stays_animated_and_loses_its_comment() {
        let mut g = b"GIF89a\x02\0\x02\0\x80\0\0".to_vec();
        g.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        g.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0\x21\xFE\x0cSECRET-PLACE\0");
        for _ in 0..4 { g.extend_from_slice(&[0x21, 0xF9, 4, 0, 10, 0, 0, 0, 0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 2, 0x4C, 0x01, 0]); }
        g.push(0x3B);
        let (_d, p, r) = prep_file(&g, "anim", "application/octet-stream");
        assert_eq!(r.unwrap(), Prep::Stripped);
        let out = std::fs::read(&p).unwrap();
        assert!(!has(&out, b"SECRET"));
        assert_eq!(out.windows(2).filter(|w| *w == [0x21, 0xF9]).count(), 4, "all four frames");
        assert!(has(&out, b"NETSCAPE2.0"), "loop block kept");
    }

    #[test]
    fn a_cut_off_png_or_gif_is_refused() {
        let (_d, _p, r) = prep_file(b"\x89PNG\r\n\x1a\n\0\0\xff\xffIDATxx", "p", "image/png");
        assert!(r.is_err());
        let (_d, _p, r) = prep_file(b"GIF89a\x01\0\x01\0\x80", "g", "image/gif");
        assert!(r.is_err());
    }

    #[test]
    fn webm_mkv_and_avi_are_sent_as_they_are() {
        let webm = [&[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01][..], b"webm-body"].concat();
        let avi = [&b"RIFF\x20\0\0\0AVI LIST"[..], b"avi-body"].concat();
        for (name, bytes, mime) in [("a.webm", &webm, "video/webm"), ("b.mkv", &webm, "video/x-matroska"), ("c.avi", &avi, "video/x-msvideo"), ("noext", &webm, "application/octet-stream")] {
            let (_d, p, r) = prep_file(bytes, name, mime);
            assert_eq!(r.unwrap(), Prep::Untouched, "{name}");
            assert_eq!(&std::fs::read(&p).unwrap(), bytes, "{name} must be byte-identical");
        }
    }
}
