import SwiftUI
import UIKit

/// The public profile picture — desktop `utils/publicAvatar.ts` + `hooks/usePublicAvatarSync.ts`; twin of Android
/// `ui/PublicAvatar.kt`. The ONE profile image that is not end-to-end encrypted (owner decision 2026-10-06): the same cropped avatar
/// also goes up in plaintext to `PUT /users/me/public-avatar` (the core's `publishPublicAvatar`) for the invite / referral page.
/// Only the image and the id of the encrypted avatar it was made from are sent. Always fail-soft.
/// iOS: written blind — it has not been built or run.
enum PublicAvatar {
    private static let maxBytes = 2 * 1024 * 1024
    private static let stillPx: CGFloat = 512
    @MainActor private static var done = Set<String>()

    /// The image to publish: a still PNG / JPEG as is (when it fits), else the first frame (<= 512 px) of an animated or oversized one.
    static func still(_ b: Data) -> Data? {
        let png = b.starts(with: [0x89, 0x50, 0x4e, 0x47]), jpg = b.starts(with: [0xff, 0xd8, 0xff])
        if (png || jpg), b.count <= maxBytes { return b }
        guard let img = ImageGuard.image(b)?.cgImage else { return nil }   // first frame of a GIF / animated WebP
        let k = min(1, stillPx / CGFloat(max(img.width, img.height)))
        let size = CGSize(width: max(1, CGFloat(img.width) * k), height: max(1, CGFloat(img.height) * k))
        let ui = UIGraphicsImageRenderer(size: size).image { _ in UIImage(cgImage: img).draw(in: CGRect(origin: .zero, size: size)) }
        if let p = ui.pngData(), p.count <= maxBytes { return p }
        return ui.jpegData(compressionQuality: 0.9).flatMap { $0.count <= maxBytes ? $0 : nil }
    }

    static func publish(attachmentId: String, bytes: Data) async {
        guard let s = await Task.detached(operation: { still(bytes) }).value else { return }
        _ = try? await Core.shared.engine.publishPublicAvatar(sourceId: attachmentId, image: s)
    }

    /// Startup backfill / self-heal: one status read and at most one write per (account, avatar) per session.
    @MainActor static func sync() async {
        guard let me = try? await apiObj("GET", "/auth/me") else { return }
        let avatar = (me["avatar_url"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let key = "\(Core.shared.engine.userId() ?? ""):\(avatar ?? "")"
        guard done.insert(key).inserted else { return }
        guard let action = try? await Core.shared.engine.publicAvatarSyncAction(avatarId: avatar) else { done.remove(key); return }
        if action == "upload", let avatar, let b = await Core.shared.engine.profileImage(attachmentId: avatar) { await publish(attachmentId: avatar, bytes: b) }
    }
}
