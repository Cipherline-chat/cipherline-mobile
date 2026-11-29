import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Security audit A9 (PRIV-07 / IOS-04): the send path FAILS CLOSED on location data.
///
/// The Rust core (`preparePhotoForSend`) finds the type from the file's first bytes (never from the MIME or the extension) and cleans JPEG / PNG / WebP / GIF /
/// MP4 / MOV in place. For a picture it cannot clean (HEIC / HEIF / AVIF / TIFF / DNG and other RAW, JPEG XL...) it answers `needs_transcode`; this file then
/// re-renders the picture to a metadata-free JPEG with ImageIO, and the core checks that result again. Anything that fails on the way throws [Refused]; the staged
/// plaintext copy is deleted and the original is never sent. Pure ImageIO + an injected core call, so it lives in the app, the Share Extension and the logic tests.
enum MediaClean {
    /// A staged file after cleaning (the transcode changes the name to `.jpg` and the MIME to `image/jpeg`).
    struct Cleaned { let url: URL; let name: String; let mime: String }

    /// The send is refused; `message` is shown to the user as it is.
    struct Refused: Error, LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    static func refusal(_ name: String) -> String { "Couldn’t remove the location from \(name), so it wasn’t sent." }

    /// Longest edge of a transcoded picture. A phone photo is 4032 px; a 48 MP ProRAW is scaled to this so the Share Extension (about 120 MB) never decodes it whole.
    static let maxEdge = 4096

    /// `IMG_1.HEIC` -> `IMG_1.jpg`; a name without an extension just gains one.
    static func jpegName(_ name: String) -> String {
        let ns = name as NSString
        let base = ns.pathExtension.isEmpty ? name : ns.deletingPathExtension
        return (base.isEmpty ? "photo" : base) + ".jpg"
    }

    /// Clean `url` (an app-private copy) in place or replace it with a JPEG. `core` is `preparePhotoForSend(path:mime:)` (injected so tests need no core).
    /// Blocking: call it off the main thread. Throws [Refused] after deleting the file(s).
    static func clean(url: URL, name: String, mime: String, core: (String, String) throws -> String) throws -> Cleaned {
        let fm = FileManager.default
        func refuse(_ extra: URL? = nil) -> Refused {
            try? fm.removeItem(at: url)
            if let extra { try? fm.removeItem(at: extra) }
            return Refused(message: refusal(name))
        }
        let answer: String
        do { answer = try core(url.path, mime) } catch { throw refuse() }
        guard answer == "needs_transcode" else { return Cleaned(url: url, name: name, mime: mime) }
        guard let jpg = toJpeg(url) else { throw refuse() }
        // The re-render must itself pass the core's check, and must be a plain picture the core can read.
        guard let again = try? core(jpg.path, "image/jpeg"), again != "needs_transcode" else { throw refuse(jpg) }
        try? fm.removeItem(at: url)
        return Cleaned(url: jpg, name: jpegName(name), mime: "image/jpeg")
    }

    /// Re-render the first picture of `url` to `<url>.jpg`: upright (the orientation is baked into the pixels), colour profile kept, NO metadata of any kind
    /// (nothing from the source's properties is copied). nil on any failure; no partial file is left.
    static func toJpeg(_ url: URL) -> URL? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil), CGImageSourceGetCount(src) > 0 else { return nil }
        let opts: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: maxEdge,
            kCGImageSourceShouldCacheImmediately: true,
        ]
        guard let img = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }
        let out = url.appendingPathExtension("jpg")
        try? FileManager.default.removeItem(at: out)
        guard let dst = CGImageDestinationCreateWithURL(out as CFURL, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dst, img, [kCGImageDestinationLossyCompressionQuality: 0.92] as CFDictionary)   // no properties passed: no EXIF / GPS / TIFF / XMP
        guard CGImageDestinationFinalize(dst), (try? out.checkResourceIsReachable()) == true else { try? FileManager.default.removeItem(at: out); return nil }
        return out
    }

    /// True when the picture at `url` still carries a GPS dictionary (used by tests and as a belt-and-braces check).
    static func hasGPS(_ url: URL) -> Bool {
        guard let s = CGImageSourceCreateWithURL(url as CFURL, nil), let p = CGImageSourceCopyPropertiesAtIndex(s, 0, nil) as? [String: Any] else { return false }
        return p[kCGImagePropertyGPSDictionary as String] != nil
    }
}
