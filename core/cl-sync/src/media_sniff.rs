//! Content-based media type detection for the send path (security audit A9 / PRIV-07, IOS-04).
//!
//! The location stripper must not trust a declared MIME type or a file extension: an extensionless JPEG, a camera app's AVIF or a
//! TIFF-based RAW file arrives as `application/octet-stream` and used to be sent untouched, GPS included. [`sniff`] looks at the first
//! bytes only; [`strip_gif`] is the one cleaner that lives here (comment and unknown application blocks go, frames and timing stay).

/// What the first bytes of a file say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jpeg,
    Png,
    Webp,
    Gif,
    /// MP4 / QuickTime / 3GPP: location atoms are cleared in place.
    Mp4,
    /// A picture format the core cannot clean in place (HEIC / HEIF / AVIF / TIFF / DNG and other RAW / JXL / PSD / JPEG 2000): the platform must
    /// re-encode it through its own decoder, or the send is refused.
    NeedsTranscode,
    /// WebM / Matroska (EBML) or AVI: sent as they are. Phone cameras never make them and the location leak was MP4/MOV atoms; no cheap, safe in-place
    /// tag removal exists for them, so they are not rewritten (and not refused).
    Video,
    /// A picture that carries no metadata block (BMP).
    NoMetadata,
    /// Not a media container this module knows.
    Other,
}

/// Classify `head` (the first 32 bytes are enough; more is fine).
pub fn sniff(head: &[u8]) -> Kind {
    let h = head;
    if h.starts_with(&[0xFF, 0xD8, 0xFF]) { return Kind::Jpeg; }
    if h.starts_with(b"\x89PNG\r\n\x1a\n") { return Kind::Png; }
    if h.len() >= 12 && &h[..4] == b"RIFF" && &h[8..12] == b"WEBP" { return Kind::Webp; }
    if h.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) || (h.len() >= 12 && &h[..4] == b"RIFF" && &h[8..12] == b"AVI ") { return Kind::Video; }
    if h.starts_with(b"GIF87a") || h.starts_with(b"GIF89a") { return Kind::Gif; }
    // TIFF and the RAW formats built on it (DNG, CR2, NEF, ARW...), Olympus ORF, Panasonic RW2, Fuji RAF, Sigma X3F, Canon CRW (HEAP).
    if h.starts_with(b"II*\0") || h.starts_with(b"MM\0*") || h.starts_with(b"IIRO") || h.starts_with(b"IIRS") || h.starts_with(b"IIU\0") || h.starts_with(b"II+\0") || h.starts_with(b"MM\0+")
        || h.starts_with(b"FUJIFILMCCD-RAW") || h.starts_with(b"FOVb") || (h.len() >= 14 && &h[6..14] == b"HEAPCCDR") { return Kind::NeedsTranscode; }
    if h.starts_with(&[0xFF, 0x0A]) || h.starts_with(&[0, 0, 0, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A]) { return Kind::NeedsTranscode; } // JPEG XL
    if h.starts_with(b"8BPS") || h.starts_with(&[0, 0, 0, 0x0C, b'j', b'P', b' ', b' ']) || h.starts_with(&[0xFF, 0x4F, 0xFF, 0x51]) { return Kind::NeedsTranscode; } // PSD, JPEG 2000
    if h.len() >= 14 && &h[..2] == b"BM" && h[6..10] == [0, 0, 0, 0] { return Kind::NoMetadata; }
    // ISO base media: `ftyp` at offset 4 and a major brand. HEIF family and AVIF / Canon CR3 are pictures, everything else is video.
    if h.len() >= 12 && &h[4..8] == b"ftyp" {
        let brand = &h[8..12];
        return if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs" | b"mif1" | b"msf1" | b"mif2" | b"avif" | b"avis" | b"avci" | b"crx ") { Kind::NeedsTranscode } else { Kind::Mp4 };
    }
    // A QuickTime movie may start without `ftyp`.
    if h.len() >= 8 && matches!(&h[4..8], b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot") { return Kind::Mp4; }
    Kind::Other
}

const KEEP_APPS: [&[u8; 11]; 3] = [b"NETSCAPE2.0", b"ANIMEXTS1.0", b"ICCRGBG1012"];

/// A GIF without its comment blocks and without application blocks other than looping and colour profile (XMP and vendor data go). Frames, delays,
/// disposal and the loop count are copied byte for byte, so an animated GIF stays animated. `None` for a GIF that is cut off mid-block.
pub fn strip_gif(b: &[u8]) -> Option<Vec<u8>> {
    if !(b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) || b.len() < 13 { return None; }
    let mut out = b[..13].to_vec();
    let mut i = 13usize;
    if b[10] & 0x80 != 0 {
        let n = 3usize << ((b[10] & 7) + 1);
        out.extend_from_slice(b.get(i..i + n)?);
        i += n;
    }
    // Copies the sub-block chain starting at `i` (up to and including the 0 terminator) into `out` when `keep`; returns the index after it.
    fn chain(b: &[u8], mut i: usize, out: &mut Vec<u8>, keep: bool) -> Option<usize> {
        loop {
            let n = *b.get(i)? as usize;
            if keep { out.extend_from_slice(b.get(i..i + 1 + n)?); } else { b.get(i..i + 1 + n)?; }
            i += 1 + n;
            if n == 0 { return Some(i); }
        }
    }
    loop {
        let Some(&t) = b.get(i) else { break }; // no trailer: the file ends on a block boundary, close it below
        match t {
            0x3B => break,
            0x21 => {
                let label = *b.get(i + 1)?;
                match label {
                    0xFE => { i = chain(b, i + 2, &mut Vec::new(), false)?; } // comment: dropped
                    0xFF => {
                        let n = *b.get(i + 2)? as usize;
                        let id = b.get(i + 3..i + 3 + n)?;
                        let keep = n == 11 && KEEP_APPS.iter().any(|k| &k[..] == id);
                        if keep { out.extend_from_slice(b.get(i..i + 3 + n)?); }
                        i = chain(b, i + 3 + n, &mut out, keep)?;
                    }
                    _ => { out.extend_from_slice(b.get(i..i + 2)?); i = chain(b, i + 2, &mut out, true)?; } // graphic control, plain text
                }
            }
            0x2C => {
                let d = b.get(i..i + 10)?;
                out.extend_from_slice(d);
                i += 10;
                if d[9] & 0x80 != 0 {
                    let n = 3usize << ((d[9] & 7) + 1);
                    out.extend_from_slice(b.get(i..i + n)?);
                    i += n;
                }
                out.push(*b.get(i)?); // LZW minimum code size
                i = chain(b, i + 1, &mut out, true)?;
            }
            _ => return None,
        }
    }
    out.push(0x3B);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_by_content() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]), Kind::Jpeg);
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nxxxx"), Kind::Png);
        assert_eq!(sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Kind::Webp);
        assert_eq!(sniff(b"GIF89a\x01\0\x01\0\0\0"), Kind::Gif);
        assert_eq!(sniff(b"II*\0\x08\0\0\0"), Kind::NeedsTranscode); // TIFF / DNG
        assert_eq!(sniff(b"MM\0*\0\0\0\x08"), Kind::NeedsTranscode);
        assert_eq!(sniff(b"\0\0\0\x18ftypheic\0\0\0\0"), Kind::NeedsTranscode);
        assert_eq!(sniff(b"\0\0\0\x18ftypmif1\0\0\0\0"), Kind::NeedsTranscode);
        assert_eq!(sniff(b"\0\0\0\x1cftypavif\0\0\0\0"), Kind::NeedsTranscode);
        assert_eq!(sniff(b"\0\0\0\x18ftypisom\0\0\0\0"), Kind::Mp4);
        assert_eq!(sniff(b"\0\0\0\x14ftypqt  \0\0\0\0"), Kind::Mp4);
        assert_eq!(sniff(b"\0\0\0\x08wide\0\0\0\x10mdat"), Kind::Mp4);
        assert_eq!(sniff(&[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42]), Kind::Video, "WebM / Matroska");
        assert_eq!(sniff(b"RIFF\x10\0\0\0AVI LIST"), Kind::Video);
        assert_eq!(sniff(b"%PDF-1.7\n"), Kind::Other);
        assert_eq!(sniff(b""), Kind::Other);
    }

    fn gif(frames: usize, extras: &[u8]) -> Vec<u8> {
        let mut g = b"GIF89a\x02\0\x02\0\x80\0\0".to_vec();
        g.extend_from_slice(&[0, 0, 0, 255, 255, 255]); // 2-colour global table
        g.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0");
        g.extend_from_slice(extras);
        for _ in 0..frames {
            g.extend_from_slice(&[0x21, 0xF9, 4, 0, 10, 0, 0, 0]); // graphic control: 100 ms
            g.extend_from_slice(&[0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 2, 0x4C, 0x01, 0]);
        }
        g.push(0x3B);
        g
    }

    #[test]
    fn gif_keeps_every_frame_and_loses_comments_and_xmp() {
        let extras: &[u8] = b"\x21\xFE\x0dGPS 47.1 -122\0\x21\xFF\x0BXMP DataXMP\x04abcd\0";
        let dirty = gif(3, extras);
        assert!(dirty.windows(3).any(|w| w == b"GPS"));
        let clean = strip_gif(&dirty).expect("strips");
        assert!(!clean.windows(3).any(|w| w == b"GPS") && !clean.windows(7).any(|w| w == b"DataXMP"));
        assert_eq!(clean, gif(3, b""), "the animation (3 frames, loop block, delays) is byte-identical");
        assert_eq!(clean.windows(2).filter(|w| *w == [0x21, 0xF9]).count(), 3);
    }

    #[test]
    fn truncated_gif_is_an_error_not_a_pass_through() {
        let g = gif(2, b"");
        assert!(strip_gif(&g[..g.len() - 6]).is_none());
        assert!(strip_gif(b"GIF89a").is_none());
    }
}
