import CoreGraphics
import Foundation

/// Pure decisions behind a message banner's picture (Foundation + CoreGraphics only, so the logic tests compile it alone).
/// Twin of Android `NotifArt.withBadge` (same proportions) and of the fallback rules in `Push.build`.
enum NotifAvatarPlan {
    /// What fills the circle.
    enum Face: Equatable { case photo, initials }
    /// What sits in the small badge at the top left (server banners only).
    enum Badge: Equatable { case none, serverIcon, serverInitials }

    struct Choice: Equatable { var face: Face; var badge: Badge }

    /// Side of the square the picture is drawn into, in pixels. iOS shows a communication image at ~40 pt (120 px @3x), so 192 is
    /// generous and still ~150 KB of bitmap: cheap enough for a background wake.
    static let side = 192
    /// A decoded avatar / server icon is never larger than this on a side (it is drawn into `side` anyway).
    static let decodeMax = 256
    /// Bytes beyond this are not even looked at (an avatar is a few KB to a few hundred KB).
    static let maxBytes = 4 * 1024 * 1024

    /// The face and the badge for one banner. `isServer` = a server-channel message. A picture the owner switched off
    /// ("Show profile pictures") or one that is missing / undecodable falls back to initials on the id's colour; a server banner
    /// without an icon gets the server-initial tile. DMs and groups never carry a badge.
    static func choose(showPictures: Bool, havePhoto: Bool, isServer: Bool, haveServerIcon: Bool) -> Choice {
        Choice(face: showPictures && havePhoto ? .photo : .initials, badge: !isServer ? .none : haveServerIcon ? .serverIcon : .serverInitials)
    }

    /// Geometry of the badge inside a square of `size`: Android's proportions (diameter 32 %, ring 3 %), centred on the circle's
    /// upper-left diagonal (iOS draws the app icon at the bottom right, so ours sits opposite it) so the whole PAINTED badge (the ring's rounded corner included) stays inside the circle iOS crops the image
    /// to; a badge in the square's corner would be cut off. (Android's own centre formula lets the ring's corner poke ~4 % out.)
    struct BadgeGeometry: Equatable {
        var box: CGRect        // the icon
        var ringBox: CGRect    // the separating ring behind it
        var cornerRadius: CGFloat      // of the icon (rounded square, like the in-app server icon)
        var ringCornerRadius: CGFloat
    }

    static func badgeGeometry(size: CGFloat) -> BadgeGeometry {
        let d = size * 0.32
        let ring = size * 0.03
        let half = d / 2 + ring, r = d * 0.3
        let extent = (half - r) * 2.0.squareRoot() + r      // from the ring box's centre to its painted corner, along the diagonal
        let centre = size / 2 - (size / 2 - extent) / 2.0.squareRoot()
        let box = CGRect(x: centre - d / 2, y: centre - d / 2, width: d, height: d)
        return BadgeGeometry(box: box, ringBox: box.insetBy(dx: -ring, dy: -ring), cornerRadius: d * 0.24, ringCornerRadius: d * 0.3)
    }

    /// Initials of a server name (Android `serverTile`): up to two words (split on space, `-`, `_`), first letters, upper-cased; "?" if none.
    static func serverInitials(_ name: String) -> String {
        let s = name.split(whereSeparator: { " -_".contains($0) }).prefix(2).compactMap { $0.first }.map { String($0).uppercased() }.joined()
        return s.isEmpty ? "?" : s
    }

    /// Initials of a person or group (the app's `initialsFor`: one word = its first two letters, else the first letter of the first two words).
    static func initials(_ name: String) -> String {
        let words = name.split(whereSeparator: { $0.isWhitespace })
        switch words.count {
        case 0: return "?"
        case 1: return String(words[0].prefix(2)).uppercased()
        default: return (String(words[0].prefix(1)) + String(words[1].prefix(1))).uppercased()
        }
    }

    /// May the network be used for pictures in this wake pass? A pass spends at most `networkBudget` seconds waiting on pictures in
    /// total; after that every banner is posted from what is cached (delivery beats decoration).
    static let networkBudget: TimeInterval = 6
    static func mayUseNetwork(spent: TimeInterval) -> Bool { spent < networkBudget }
    /// Longest one picture fetch may hold up one banner.
    static let perFetchTimeout: Double = 2.0
}
