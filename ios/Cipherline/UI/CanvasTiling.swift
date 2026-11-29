import Foundation

/// Splits a tall drawing surface into vertical tiles. A SwiftUI `Canvas` rasterises into ONE backing layer, and past the GPU's
/// maximum texture size (a few thousand points at 3x) iOS drops or bands it, so a very long styled message painted its card
/// back and stripe only in some horizontal bands. Foundation only (compiled into the logic-test bundle).
enum CanvasTiling {
    /// A safe tile height in points: 1024 pt is 3072 px at 3x, well under every supported GPU's limit.
    static let maxTile: CGFloat = 1024

    struct Tile: Equatable { let offset: CGFloat; let height: CGFloat }

    /// One tile at `height` or below; otherwise full `maxTile` tiles plus a shorter last one. Offsets are exact multiples of
    /// `maxTile` so tile seams land on whole points.
    static func tiles(height: CGFloat, maxTile: CGFloat = CanvasTiling.maxTile) -> [Tile] {
        guard height.isFinite, height > 0 else { return [Tile(offset: 0, height: max(0, height.isFinite ? height : 0))] }
        guard height > maxTile else { return [Tile(offset: 0, height: height)] }
        var out: [Tile] = []
        var y: CGFloat = 0
        while y < height {
            out.append(Tile(offset: y, height: min(maxTile, height - y)))
            y += maxTile
        }
        return out
    }
}
