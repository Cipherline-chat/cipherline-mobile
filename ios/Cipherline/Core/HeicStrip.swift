import Foundation
import ImageIO

/// photo-orient: a HEIC / HEIF (the iPhone's own photo format) carries GPS and XMP the core cannot clean (it has no HEIC codec). ImageIO re-saves it
/// without them; the orientation tag and colour stay, so it still shows upright everywhere HEIC opens. Shared by the app (`Staging.prepared`) and the
/// Share Extension (before `shareQueue`), which is why it is its own file.
enum HeicStrip {
    static func isHeic(_ mime: String) -> Bool { let m = mime.lowercased(); return m == "image/heic" || m == "image/heif" }

    /// Re-save [url] in place without GPS / XMP; false (file untouched) on any failure.
    static func strip(_ url: URL) -> Bool {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil), let type = CGImageSourceGetType(src) else { return false }
        let tmp = url.appendingPathExtension("prep")
        guard let dst = CGImageDestinationCreateWithURL(tmp as CFURL, type, 1, nil) else { return false }
        // GPS and XMP are excluded outright; the EXIF / TIFF / IPTC / Apple maker dictionaries (camera make and model, capture time, lens, software...) are
        // deleted by setting them to kCFNull. Orientation and the colour profile are not in those dictionaries and stay.
        let opts: [CFString: Any] = [
            kCGImageMetadataShouldExcludeGPS: true, kCGImageMetadataShouldExcludeXMP: true, kCGImageDestinationLossyCompressionQuality: 0.95,
            kCGImagePropertyGPSDictionary: kCFNull as Any, kCGImagePropertyExifDictionary: kCFNull as Any, kCGImagePropertyTIFFDictionary: kCFNull as Any,
            kCGImagePropertyIPTCDictionary: kCFNull as Any, kCGImagePropertyMakerAppleDictionary: kCFNull as Any,
        ]
        CGImageDestinationAddImageFromSource(dst, src, 0, opts as CFDictionary)
        guard CGImageDestinationFinalize(dst) else { try? FileManager.default.removeItem(at: tmp); return false }
        do { _ = try FileManager.default.replaceItemAt(url, withItemAt: tmp); return true } catch { try? FileManager.default.removeItem(at: tmp); return false }
    }
}
