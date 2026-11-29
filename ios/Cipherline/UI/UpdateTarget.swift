import Foundation

/// Where the iOS "Update required" screen sends people: the App Store page, always (an iOS app updates only through the store).
/// A server `update_url` is used only when it is itself an App Store link. Pure (Foundation only) so `UpdateTargetTests` pins it.
enum UpdateTarget {
    static let appStoreURL = "https://apps.apple.com/app/id6817891453"

    static func url(serverURL: String?) -> String {
        guard let s = serverURL, let u = URL(string: s), u.scheme?.lowercased() == "https", u.user == nil,
              let h = u.host?.lowercased(), h == "apps.apple.com" || h == "itunes.apple.com" else { return appStoreURL }
        return s
    }
}
