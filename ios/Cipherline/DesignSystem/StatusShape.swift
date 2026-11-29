import CoreGraphics

// status-parity: desktop's status shapes (utils/userStatusModel.ts `statusShape` / `statusDotFill`, 2f858c195) and their solid
// backing disc (38dad3378). Dependency-free so CipherlineLogicTests compiles it on its own; drawn by `ClStatusDot` (Content.swift).

/// Desktop `statusShape` on the wire value: idle = crescent, dnd = minus, offline (and anything unknown, e.g. "invisible",
/// which renders offline as desktop's `normalizeStatus`) = ring, online = the plain dot.
func clStatusShapeOf(_ status: String?) -> ClStatusShape {
    switch status { case "online": return .dot; case "away": return .crescent; case "dnd": return .minus; default: return .ring }
}

/// Desktop `STATUS_CONFIG` labels: what every status line and spoken status says.
func clStatusLabelOf(_ status: String?) -> String {
    switch status { case "online": return "Online"; case "away": return "Idle"; case "dnd": return "Do Not Disturb"; default: return "Offline" }
}

/// Desktop `StatusShape` (utils/userStatusModel.ts, 2f858c195).
enum ClStatusShape: CaseIterable { case dot, crescent, minus, ring }

/// Desktop `statusDotFill` geometry in fractions of the dot's RADIUS r (minus bar: of its diameter), at the midpoint of each
/// anti-aliased gradient stop. Twin of Android `ClStatusDotGeometry`.
/// - crescent `radial-gradient(ellipse 46% 46% at 72% 28%, transparent 0 94%, c 100%)`: bite centre (72 %, 28 %) of the box =
///   (+0.44 r, −0.44 r) from the centre (top right, not mirrored in RTL, as desktop); bite edge 97 % of 46 % of D = 0.8924 r.
/// - ring `radial-gradient(circle closest-side, transparent 0 46%, c 52%)`: hole radius 0.49 r.
/// - minus `linear-gradient(hole, hole) 50% 50% / 64% 24% no-repeat`: a centred square-ended bar, 64 % × 24 % of the box.
enum ClStatusDotGeometry {
    static let biteDX: CGFloat = 0.44
    static let biteDY: CGFloat = -0.44
    static let biteR: CGFloat = 0.8924
    static let ringHole: CGFloat = 0.49
    static let minusW: CGFloat = 0.64
    static let minusH: CGFloat = 0.24

    enum Layer { case outside, colour, backing, hole }
    /// What a point shows, for the tests: (dx, dy) from the dot's centre in units of r (y down).
    static func layer(_ shape: ClStatusShape, _ dx: CGFloat, _ dy: CGFloat) -> Layer {
        if dx * dx + dy * dy > 1 { return .outside }
        switch shape {
        case .dot: return .colour
        case .crescent:
            let bx = dx - biteDX, by = dy - biteDY
            return bx * bx + by * by < biteR * biteR ? .backing : .colour
        case .ring: return dx * dx + dy * dy < ringHole * ringHole ? .backing : .colour
        case .minus: return abs(dx) <= minusW && abs(dy) <= minusH ? .hole : .colour
        }
    }
}

/// Desktop `MobileStatusGlyph` geometry for a dot of `size` px (pt here), with desktop's `Math.round`. Twin of Android's.
struct ClMobileGlyphGeometry: Equatable {
    let w: CGFloat, h: CGFloat, radius: CGFloat, inset: CGFloat, chin: CGFloat, screenRadius: CGFloat
    static func of(_ size: CGFloat) -> ClMobileGlyphGeometry {
        func r(_ v: CGFloat) -> CGFloat { (v + 0.5).rounded(.down) }   // JS Math.round
        let radius = max(2, r(size * 0.22)), inset = max(1, r(size * 0.14))
        return ClMobileGlyphGeometry(w: max(6, r(size * 0.8)), h: max(9, r(size * 1.3)), radius: radius, inset: inset,
                                     chin: max(1, r(size * 0.16)), screenRadius: max(1, radius - inset))
    }
}

/// The rings around an avatar in a subtree (twin of Android `ClPresenceStyle`): ONE switch for every avatar ring.
/// Owner 2026-11-24 ("I still see the avatar rings on the server member list, the DM chat picker, the DM title bar and in the
/// group chat members list"; rings belong ONLY in the profile preview): the DEFAULT is `.noRings`, so every list, row, picker
/// and title bar (and any new one) is ring-free: no avatar decoration (lume ring, neon ring, …), no backing ring around the
/// presence dot (it keeps its place on the avatar's corner) and no hollow offline ring (offline shows nothing there).
/// The profile preview surfaces opt back in with `.ringed`: `DecoratedAvatar` (profile page, DM profile card, style editor)
/// does it itself; the member card's avatar sets it.
struct ClPresenceStyle: Equatable {
    var halo = true
    var showOffline = true
    /// Draw the person's avatar decoration (`AvatarDecorStore`) around a plain `ClAvatar`.
    var decorations = true
    static let ringed = ClPresenceStyle()
    static let noRings = ClPresenceStyle(halo: false, showOffline: false, decorations: false)
    /// What a subtree gets when nobody sets `\.presenceStyle` (Content.swift): ring-free.
    static let `default` = noRings
}
