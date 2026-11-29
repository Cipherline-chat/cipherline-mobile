import Foundation

// profile-locks: how a picker tile reads the core's per-item cosmetic state. Pure (no FFI, no SwiftUI) so the logic tests
// cover it. The unlock RULES themselves live in the core (`cl-sync/cosmetic_unlock.rs`) and are tested there.

/// What the core says about one item (a plain copy of the FFI record's fields the tile needs).
struct CosmeticTileState: Equatable { var selectable: Bool; var loading: Bool; var shortHint: String; var reason: String }

/// What one picker tile may do.
struct CosmeticAccess: Equatable { var selectable: Bool; var lock: String; var reason: String; var loading: Bool }

/// An item the core does not know is LOCKED (fail closed). `equipped`: what is on the profile right now stays a no-op tile
/// (desktop keeps it "on" even when it has since locked).
func cosmeticAccessRule(_ s: CosmeticTileState?, equipped: Bool) -> CosmeticAccess {
    guard let s else { return CosmeticAccess(selectable: equipped, lock: equipped ? "" : "Locked", reason: "Not available", loading: false) }
    if s.selectable || equipped { return CosmeticAccess(selectable: true, lock: "", reason: s.reason, loading: false) }
    return CosmeticAccess(selectable: false, lock: s.shortHint, reason: s.reason, loading: s.loading)
}

/// The device's own calendar date, `YYYY-MM-DD`, for the seasonal windows (the server accepts the widest envelope).
func cosmeticToday(now: Date = Date()) -> String {
    let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.dateFormat = "yyyy-MM-dd"; return f.string(from: now)
}
