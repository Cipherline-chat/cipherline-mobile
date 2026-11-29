import UIKit
import ImageIO

/// Security P-04 (written blind: the Mac is unreachable; uncompiled). Every decode of bytes a PEER or a SERVER controls (avatars, banners,
/// emoji, server icons, shared media, link-card images) goes through here instead of `UIImage(data:)`, which decodes at the file's
/// full declared size: a few hundred bytes can declare 60000 x 60000 pixels and kill the process (in a notification wake as well).
/// Mirrors Android's `ImageGuard`: the declared size is read from the header (cheap, nothing decoded), an absurd one is refused, and a
/// big-but-legal one is downsampled by ImageIO so the bitmap never exceeds `maxSide` on a side.
enum ImageGuard {
    /// A side longer than this is never a picture we will show.
    static let maxSide = 16_384
    /// Declared pixels above this are refused outright.
    static let maxPixels = 100_000_000

    /// Declared width x height of the first image, or nil when ImageIO does not recognise the bytes.
    static func dimensions(_ data: Data) -> (Int, Int)? {
        guard let src = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
              CGImageSourceGetCount(src) > 0,
              let p = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
              let w = p[kCGImagePropertyPixelWidth] as? Int, let h = p[kCGImagePropertyPixelHeight] as? Int else { return nil }
        return (w, h)
    }

    static func acceptable(_ w: Int, _ h: Int) -> Bool { w > 0 && h > 0 && w <= maxSide && h <= maxSide && w * h <= maxPixels }

    /// Same as `UIImage(data:)` for any ordinary picture; nil for a refused size; downsampled (first frame) past `maxSide`.
    static func image(_ data: Data, maxSide limit: Int = 2048) -> UIImage? {
        guard let (w, h) = dimensions(data), acceptable(w, h) else { return nil }
        if max(w, h) <= limit { return UIImage(data: data) }
        guard let src = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                                     kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: limit]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary).map { UIImage(cgImage: $0) }
    }
}
