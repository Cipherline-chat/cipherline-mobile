import CoreGraphics

/// perf-c: the pure rules behind an inline picture's reserved box and its on-disk thumbnail (logic-tested, no UIKit). A row must have the size of its
/// final picture from its FIRST frame, so the feed never jumps when a picture lands.
enum MediaBoxPlan {
    /// Desktop `maxWidth/maxHeight: 320px`.
    static let maxSide: CGFloat = 320
    /// What a picture whose dimensions nobody knows yet reserves (the core remembers them after the first decode, so this is first-sight only).
    static let unknown = CGSize(width: 240, height: 180)

    /// Fit inside `max` x `max`, never upscaled; nil without usable dimensions.
    static func fit(_ w: Int64?, _ h: Int64?, max m: CGFloat = maxSide) -> CGSize? {
        guard let w, let h, w > 0, h > 0 else { return nil }
        let s = min(1, m / CGFloat(w), m / CGFloat(h))
        return CGSize(width: CGFloat(w) * s, height: CGFloat(h) * s)
    }

    /// The box a row draws: the dimensions the core declared, else the decoded picture's, else `unknown`. The first two agree for the same picture
    /// (the core stores what the first decode measured), which is what keeps the row's height the same before and after the picture loads.
    static func box(declaredW: Int64?, declaredH: Int64?, decodedW: Int64?, decodedH: Int64?) -> CGSize {
        fit(declaredW ?? decodedW, declaredH ?? decodedH) ?? unknown
    }

    /// Longest side of the stored thumbnail: the 320 pt box at the screen scale, capped at the core's largest bucket (1024).
    static func thumbPx(scale: CGFloat) -> UInt32 { UInt32(min(1024, max(1, (maxSide * scale).rounded()))) }

    /// A thumbnail with transparency is kept as PNG (JPEG would paint it black); everything else as JPEG.
    static func thumbIsPNG(hasAlpha: Bool) -> Bool { hasAlpha }
}
