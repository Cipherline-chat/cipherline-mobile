import CoreGraphics
import Foundation

/// The small app button on the system call screen (`CXProviderConfiguration.iconTemplateImageData`).
///
/// iOS treats that PNG as a TEMPLATE: only its alpha channel counts, drawn as one solid colour in a 40 x 40 pt square. So the
/// brand mark must (1) be scaled to FIT that square with a little padding (aspect kept; the old code stretched the 4:3 mark
/// over the whole square and the edge was cut off) and (2) show its eyes as transparent holes: a dark eye colour is still
/// opaque in the alpha channel, so the mark came out as a solid blob with "no eyes".
/// Pure functions, no UIKit: unit-tested in CipherlineLogicTests (`CallKitIconTests`).
enum CallKitIcon {
    static let points: CGFloat = 40
    static let padding: CGFloat = 3
    static let scale: Int = 3                       // 3x = 120 px
    static var pixels: Int { Int(points) * scale }

    /// Where to draw an image of `size` so it fits inside the padded square, centred, aspect kept (in points).
    static func fitRect(for size: CGSize) -> CGRect {
        guard size.width > 0, size.height > 0 else { return .zero }
        let room = points - 2 * padding
        let k = min(room / size.width, room / size.height)
        let w = size.width * k, h = size.height * k
        return CGRect(x: (points - w) / 2, y: (points - h) / 2, width: w, height: h)
    }

    /// Premultiplied RGBA (8 bit) in, template out: white, alpha = the mark's coverage, with dark pixels (the eyes) knocked out.
    /// The mark is light teal on transparent, the eyes are a near-black navy: brightness separates them.
    static func templateize(rgba: inout [UInt8]) {
        var i = 0
        while i + 3 < rgba.count {
            let a = Float(rgba[i + 3])
            if a > 0 {
                let lum = (Float(rgba[i]) + Float(rgba[i + 1]) + Float(rgba[i + 2])) / 3 / a   // 0...1, un-premultiplied
                let keep = min(1, max(0, (lum - 0.18) / 0.22))                                 // dark = 0 (hole), light = 1
                let out = UInt8((a * keep).rounded())
                rgba[i] = out; rgba[i + 1] = out; rgba[i + 2] = out; rgba[i + 3] = out         // white, premultiplied
            }
            i += 4
        }
    }
}
