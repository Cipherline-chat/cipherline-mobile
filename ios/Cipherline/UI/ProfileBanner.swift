import SwiftUI
import UIKit

/// ios-profile item 1: ONE profile-banner view for every surface that shows someone's banner — the full profile, the DM info
/// card, the member card's mini profile. Before, each surface loaded the banner itself (the member card not at all: it only ever
/// painted the theme strip, so the preview never showed the picture the full profile did).
/// - Placeholder while it loads and when there is none: the profile's own banner fill (the theme's true colours, else the
///   default raise → deep), so the strip never flashes empty.
/// - The picture is decrypted once per banner id and its still kept here (`ProfileBannerStore`), so a preview opened after the
///   full profile (or the other way round) paints at once; an animated banner's bytes go to `AnimatedMedia` and play through
///   `ClAnimatedPicture` — the same decode / Core Animation playback path as server banners (ios-chrome-2), not a second one.
struct ProfileBannerArt: View {
    let bannerId: String?
    let themePrimary: String?
    let themeAccent: String?
    /// A surface the person opened (the full profile) may take the larger frame budget; cards are list-class.
    var priority = false
    var maxPx: CGFloat = 1024
    @State private var still: UIImage?
    @State private var loadedId: String?

    var body: some View {
        ZStack {
            ProfileBannerFill(primary: themePrimary, accent: themeAccent)
            if let id = bannerId, let s = (loadedId == id ? still : nil) ?? ProfileBannerStore.shared.still(id) {
                ClAnimatedPicture(key: "pbanner:\(id)", still: s, priority: priority, maxPx: maxPx)
                    // The picture fills the box it is given; it must not widen it (aspect-fill reports its own, wider size).
                    .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
                    .transition(.opacity)
            }
        }
        .clipped()
        .accessibilityHidden(true)
        .task(id: bannerId) {
            guard let id = bannerId else { still = nil; loadedId = nil; return }
            if let s = ProfileBannerStore.shared.still(id), !AnimatedMedia.needsBytes("pbanner:\(id)") { still = s; loadedId = id; return }
            if let s = await ProfileBannerStore.shared.load(id), !Task.isCancelled { still = s; loadedId = id }
        }
    }
}

/// The banner box without a picture: the theme's TRUE colours (desktop / Android `bannerFill`), else the default gradient.
struct ProfileBannerFill: View {
    let primary: String?
    let accent: String?
    var body: some View {
        if let a = primary.flatMap({ Color(hexLoose: $0) }), let b = accent.flatMap({ Color(hexLoose: $0) }) {
            ProfileGradient(top: a, bottom: b)
        } else {
            ProfileGradient(top: ClDark.Colors.raise, bottom: ClDark.Colors.deep)   // app themes: profile cards are dark islands
        }
    }
}

/// Decrypted profile-banner stills by attachment id (a banner id never changes content: a new banner is a new id).
@MainActor
final class ProfileBannerStore {
    static let shared = ProfileBannerStore()
    private let cache = NSCache<NSString, UIImage>()
    private var inflight: [String: Task<UIImage?, Never>] = [:]
    // 24 stills at most, and at most ~24 MB of decoded pixels (a 2048 px banner is ~8 MB: 24 of them was ~190 MB before the system purged).
    init() { cache.countLimit = 24; cache.totalCostLimit = DeviceClass.cacheBytes(24 * 1024 * 1024) }

    func still(_ id: String) -> UIImage? { cache.object(forKey: id as NSString) }

    /// Fetch + decrypt (the core caches the bytes), offer them to `AnimatedMedia` (kept only if they animate), decode the still.
    /// Callers asking at the same time share one fetch.
    func load(_ id: String) async -> UIImage? {
        if let t = inflight[id] { return await t.value }
        let t = Task { @MainActor () -> UIImage? in
            guard let bytes = await Core.shared.engine.profileImage(attachmentId: id) else { return nil }
            let d = Data(bytes)
            AnimatedMedia.offer("pbanner:\(id)", d)
            let img = await Task.detached(priority: .userInitiated) { ImageGuard.image(d) }.value
            if let img { self.cache.setObject(img, forKey: id as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4)) }
            return img
        }
        inflight[id] = t
        let r = await t.value
        inflight[id] = nil
        return r
    }
}
