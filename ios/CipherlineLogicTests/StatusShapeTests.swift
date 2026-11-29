import XCTest

/// status-parity: desktop's status shapes (utils/userStatusModel.ts, 2f858c195) on their solid backing disc (38dad3378).
/// Twin of Android `StatusShapeTest`; mirrors desktop's statusShape.test.ts.
final class StatusShapeTests: XCTestCase {
    typealias G = ClStatusDotGeometry

    func testEachStatusHasItsOwnShape() {
        let shapes = ["online", "away", "dnd", "offline"].map(clStatusShapeOf)
        XCTAssertEqual(shapes, [.dot, .crescent, .minus, .ring])
        XCTAssertEqual(Set(shapes).count, 4)
    }

    func testUnknownIsTheOfflineRing() {
        XCTAssertEqual(clStatusShapeOf("invisible"), .ring)
        XCTAssertEqual(clStatusShapeOf(nil), .ring)
        XCTAssertEqual(clStatusLabelOf("invisible"), "Offline")
    }

    func testLabelsAreDesktopStatusConfig() {
        XCTAssertEqual(["online", "away", "dnd", "offline"].map(clStatusLabelOf), ["Online", "Idle", "Do Not Disturb", "Offline"])
    }

    func testGeometryIsDesktopsGradientStops() {
        XCTAssertEqual(G.biteDX, (0.72 - 0.5) * 2, accuracy: 1e-4)
        XCTAssertEqual(G.biteDY, (0.28 - 0.5) * 2, accuracy: 1e-4)
        XCTAssertEqual(G.biteR, 0.46 * 2 * (0.94 + 1) / 2, accuracy: 1e-3)
        XCTAssertEqual(G.ringHole, (0.46 + 0.52) / 2, accuracy: 1e-4)
        XCTAssertEqual(G.minusW, 0.64); XCTAssertEqual(G.minusH, 0.24)
    }

    func testShapesAreDistinctInGreyscale() {
        let grids = ClStatusShape.allCases.map { sh in
            (0..<21).flatMap { i in (0..<21).map { j in "\(G.layer(sh, CGFloat(i) / 10 - 1, CGFloat(j) / 10 - 1))" } }.joined(separator: ",")
        }
        XCTAssertEqual(Set(grids).count, 4)
    }

    func testCutOutsShowTheBackingNeverTheAvatar() {
        XCTAssertEqual(G.layer(.crescent, 0.5, -0.5), .backing)
        XCTAssertEqual(G.layer(.crescent, -0.6, 0.6), .colour)
        XCTAssertEqual(G.layer(.ring, 0, 0), .backing)
        XCTAssertEqual(G.layer(.ring, 0.8, 0), .colour)
        XCTAssertEqual(G.layer(.minus, 0, 0), .hole)
        XCTAssertEqual(G.layer(.minus, 0, 0.5), .colour)
        XCTAssertEqual(G.layer(.dot, 0.5, -0.5), .colour)
    }

    func testCrescentKeepsAVisibleHorn() {
        var colour = 0, inside = 0
        for i in 0...100 { for j in 0...100 {
            let l = G.layer(.crescent, CGFloat(i) / 50 - 1, CGFloat(j) / 50 - 1)
            if l != .outside { inside += 1 }
            if l == .colour { colour += 1 }
        } }
        let f = Double(colour) / Double(inside)
        XCTAssertTrue((0.3...0.6).contains(f), "crescent coverage \(f)")
    }

    func testMobileGlyphIsDesktopsMobileStatusGlyph() {
        XCTAssertEqual(ClMobileGlyphGeometry.of(10), ClMobileGlyphGeometry(w: 8, h: 13, radius: 2, inset: 1, chin: 2, screenRadius: 1))
        XCTAssertEqual(ClMobileGlyphGeometry.of(12), ClMobileGlyphGeometry(w: 10, h: 16, radius: 3, inset: 2, chin: 2, screenRadius: 1))
        XCTAssertEqual(ClMobileGlyphGeometry.of(8), ClMobileGlyphGeometry(w: 6, h: 10, radius: 2, inset: 1, chin: 1, screenRadius: 1))
        XCTAssertEqual(ClMobileGlyphGeometry.of(16), ClMobileGlyphGeometry(w: 13, h: 21, radius: 4, inset: 2, chin: 3, screenRadius: 2))
        for s in [8, 10, 12, 16] as [CGFloat] { let g = ClMobileGlyphGeometry.of(s); XCTAssertTrue(g.w <= s && g.h > s) }
    }

    /// avatar-rings (owner 2026-11-24): one switch; lists are ring-free by default, profile previews opt into `.ringed`.
    func testRingFreeIsTheDefaultAndRingedKeepsEveryRing() {
        XCTAssertEqual(ClPresenceStyle.default, .noRings)
        XCTAssertFalse(ClPresenceStyle.noRings.halo); XCTAssertFalse(ClPresenceStyle.noRings.showOffline); XCTAssertFalse(ClPresenceStyle.noRings.decorations)
        XCTAssertTrue(ClPresenceStyle.ringed.halo); XCTAssertTrue(ClPresenceStyle.ringed.showOffline); XCTAssertTrue(ClPresenceStyle.ringed.decorations)
    }
}
