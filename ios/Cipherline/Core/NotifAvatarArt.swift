import ImageIO
import SwiftUI
import UIKit

/// Draws a banner's communication image with Core Graphics (no SwiftUI environment, no main-thread hop, safe in a background wake):
/// the sender's picture (or initials on their palette colour) as a circle, and on a server banner the server's icon (or its
/// initials tile) as a small ringed badge at the top left. All sizes and the badge geometry come from `NotifAvatarPlan`.
/// The result lives only in memory and in the system's own intent store; nothing is written to our container.
enum NotifAvatarArt {
    /// Decode picture bytes, first frame only, at most `decodeMax` px on a side. nil = refused (too big, not an image).
    static func decode(_ data: Data) -> UIImage? {
        guard data.count <= NotifAvatarPlan.maxBytes, let (w, h) = ImageGuard.dimensions(data), ImageGuard.acceptable(w, h),
              let src = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
        let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                                     kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: NotifAvatarPlan.decodeMax]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary).map { UIImage(cgImage: $0) }
    }

    private static let abyss = UIColor(ClDark.Colors.abyss)

    private static func font(_ name: String, _ size: CGFloat) -> UIFont { UIFont(name: name, size: size) ?? .systemFont(ofSize: size, weight: .bold) }

    private static func drawCentred(_ text: String, in rect: CGRect, font: UIFont, color: UIColor) {
        let s = NSAttributedString(string: text, attributes: [.font: font, .foregroundColor: color])
        let sz = s.size()
        s.draw(at: CGPoint(x: rect.midX - sz.width / 2, y: rect.midY - sz.height / 2))
    }

    private static func drawFill(_ img: UIImage, in rect: CGRect) {
        let side = min(img.size.width, img.size.height)
        guard side > 0, let cg = img.cgImage else { return }
        // Aspect-fill: the centred square of the picture.
        let sw = CGFloat(cg.width), sh = CGFloat(cg.height), s = min(sw, sh)
        guard let cropped = cg.cropping(to: CGRect(x: (sw - s) / 2, y: (sh - s) / 2, width: s, height: s)) else { return }
        UIImage(cgImage: cropped).draw(in: rect)
    }

    /// PNG bytes of the banner image, or nil if drawing failed.
    static func render(_ choice: NotifAvatarPlan.Choice, photo: UIImage?, personId: String, personName: String,
                       serverIcon: UIImage?, serverId: String, serverName: String) -> Data? {
        let side = CGFloat(NotifAvatarPlan.side)
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 1; fmt.opaque = false
        let img = UIGraphicsImageRenderer(size: CGSize(width: side, height: side), format: fmt).image { ctx in
            let full = CGRect(x: 0, y: 0, width: side, height: side)
            ctx.cgContext.saveGState()
            UIBezierPath(ovalIn: full).addClip()
            if choice.face == .photo, let photo {
                drawFill(photo, in: full)
            } else {
                UIColor(avatarColor(personId)).setFill(); ctx.fill(full)
                drawCentred(NotifAvatarPlan.initials(personName), in: full, font: font("Nunito-ExtraBold", side * 0.38), color: abyss)
            }
            ctx.cgContext.restoreGState()
            guard choice.badge != .none else { return }
            let g = NotifAvatarPlan.badgeGeometry(size: side)
            abyss.setFill()
            UIBezierPath(roundedRect: g.ringBox, cornerRadius: g.ringCornerRadius).fill()
            ctx.cgContext.saveGState()
            UIBezierPath(roundedRect: g.box, cornerRadius: g.cornerRadius).addClip()
            if choice.badge == .serverIcon, let serverIcon {
                drawFill(serverIcon, in: g.box)
            } else {
                UIColor(avatarColor(serverId)).setFill(); ctx.fill(g.box)
                drawCentred(NotifAvatarPlan.serverInitials(serverName), in: g.box, font: font("Fredoka-SemiBold", g.box.width * 0.38), color: abyss)
            }
            ctx.cgContext.restoreGState()
        }
        return img.pngData()
    }
}
