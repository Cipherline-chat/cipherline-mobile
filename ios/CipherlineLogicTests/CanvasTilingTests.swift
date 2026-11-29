import XCTest

/// tall-card: a very tall message card is painted as a stack of Canvas tiles (UI/CanvasTiling.swift).
final class CanvasTilingTests: XCTestCase {
    func testShortAndExactlyOneTileStaysASingleTile() {
        XCTAssertEqual(CanvasTiling.tiles(height: 80), [.init(offset: 0, height: 80)])
        XCTAssertEqual(CanvasTiling.tiles(height: 1024), [.init(offset: 0, height: 1024)])
    }
    func testJustOverTheThresholdSplitsIntoTwo() {
        XCTAssertEqual(CanvasTiling.tiles(height: 1025), [.init(offset: 0, height: 1024), .init(offset: 1024, height: 1)])
    }
    func testExactMultipleHasNoEmptyTrailingTile() {
        XCTAssertEqual(CanvasTiling.tiles(height: 2048), [.init(offset: 0, height: 1024), .init(offset: 1024, height: 1024)])
    }
    func testTilesAreContiguousAndCoverTheWholeHeight() {
        for h: CGFloat in [1, 1023.5, 1500.25, 4096, 9000.75, 20000] {
            let t = CanvasTiling.tiles(height: h)
            XCTAssertEqual(t.reduce(0) { $0 + $1.height }, h, accuracy: 0.0001, "h=\(h)")
            var y: CGFloat = 0
            for tile in t { XCTAssertEqual(tile.offset, y, "h=\(h)"); XCTAssertLessThanOrEqual(tile.height, CanvasTiling.maxTile); y += tile.height }
        }
    }
    func testDegenerateHeightsDoNotLoop() {
        XCTAssertEqual(CanvasTiling.tiles(height: 0).count, 1)
        XCTAssertEqual(CanvasTiling.tiles(height: -5).first?.height, 0)
        XCTAssertEqual(CanvasTiling.tiles(height: .infinity).count, 1)
        XCTAssertEqual(CanvasTiling.tiles(height: .nan).count, 1)
    }
    func testCustomTileHeight() {
        XCTAssertEqual(CanvasTiling.tiles(height: 250, maxTile: 100).map(\.height), [100, 100, 50])
    }
}
