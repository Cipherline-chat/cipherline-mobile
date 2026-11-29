import ImageIO
import UIKit

/// The banner picture in the extension: the app's `NotifAvatarArt` without SwiftUI or the design system (an extension has a tight
/// memory limit, so it links UIKit drawing only). Same geometry (`NotifAvatarPlan`), same colours: the palette below is the app's
/// `Cl.avatarPalette` / desktop `userColor` (keep in step with design/tokens.json), the ring is the island theme's abyss.
enum NseArt {
    private static let palette: [UIColor] = [
        UIColor(red: 0.3451, green: 0.3961, blue: 0.9490, alpha: 1), UIColor(red: 0.9216, green: 0.2706, blue: 0.6196, alpha: 1),
        UIColor(red: 0.9294, green: 0.2588, blue: 0.2706, alpha: 1), UIColor(red: 0.9412, green: 0.6980, blue: 0.1961, alpha: 1),
        UIColor(red: 0.3412, green: 0.9490, blue: 0.5294, alpha: 1), UIColor(red: 0.3608, green: 0.8588, blue: 0.9412, alpha: 1),
        UIColor(red: 0.6078, green: 0.5176, blue: 0.9255, alpha: 1), UIColor(red: 1.0000, green: 0.5490, blue: 0.2588, alpha: 1),
        UIColor(red: 0.2314, green: 0.6471, blue: 0.3647, alpha: 1), UIColor(red: 0.9137, green: 0.1176, blue: 0.3882, alpha: 1),
    ]
    private static let abyss = UIColor(red: 11 / 255, green: 15 / 255, blue: 30 / 255, alpha: 1)

    /// Desktop's `userColor` hash, byte-identical with the app's `avatarColor`.
    static func color(_ id: String) -> UIColor {
        var h: Int32 = 0
        for u in id.utf16 { h = h &* 31 &+ Int32(u) }
        return palette[Int(abs(Int64(h)) % Int64(palette.count))]
    }

    static func decode(_ data: Data) -> UIImage? {
        guard data.count <= NotifAvatarPlan.maxBytes, let (w, h) = ImageGuard.dimensions(data), ImageGuard.acceptable(w, h),
              let src = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
        let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                                     kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: NotifAvatarPlan.decodeMax]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary).map { UIImage(cgImage: $0) }
    }

    private static func drawCentred(_ text: String, in rect: CGRect, size: CGFloat) {
        let s = NSAttributedString(string: text, attributes: [.font: UIFont.systemFont(ofSize: size, weight: .heavy), .foregroundColor: abyss])
        let sz = s.size()
        s.draw(at: CGPoint(x: rect.midX - sz.width / 2, y: rect.midY - sz.height / 2))
    }

    private static func drawFill(_ img: UIImage, in rect: CGRect) {
        guard let cg = img.cgImage else { return }
        let sw = CGFloat(cg.width), sh = CGFloat(cg.height), s = min(sw, sh)
        guard s > 0, let cropped = cg.cropping(to: CGRect(x: (sw - s) / 2, y: (sh - s) / 2, width: s, height: s)) else { return }
        UIImage(cgImage: cropped).draw(in: rect)
    }

    static func render(_ choice: NotifAvatarPlan.Choice, photo: UIImage?, personId: String, personName: String,
                       serverIcon: UIImage?, serverId: String, serverName: String) -> Data? {
        let side = CGFloat(NotifAvatarPlan.side)
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 1; fmt.opaque = false
        let img = UIGraphicsImageRenderer(size: CGSize(width: side, height: side), format: fmt).image { ctx in
            let full = CGRect(x: 0, y: 0, width: side, height: side)
            ctx.cgContext.saveGState()
            UIBezierPath(ovalIn: full).addClip()
            if choice.face == .photo, let photo { drawFill(photo, in: full) } else {
                color(personId).setFill(); ctx.fill(full)
                drawCentred(NotifAvatarPlan.initials(personName), in: full, size: side * 0.38)
            }
            ctx.cgContext.restoreGState()
            guard choice.badge != .none else { return }
            let g = NotifAvatarPlan.badgeGeometry(size: side)
            abyss.setFill()
            UIBezierPath(roundedRect: g.ringBox, cornerRadius: g.ringCornerRadius).fill()
            ctx.cgContext.saveGState()
            UIBezierPath(roundedRect: g.box, cornerRadius: g.cornerRadius).addClip()
            if choice.badge == .serverIcon, let serverIcon { drawFill(serverIcon, in: g.box) } else {
                color(serverId).setFill(); ctx.fill(g.box)
                drawCentred(NotifAvatarPlan.serverInitials(serverName), in: g.box, size: g.box.width * 0.38)
            }
            ctx.cgContext.restoreGState()
        }
        return img.pngData()
    }
}
