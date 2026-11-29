import XCTest

/// scroll-perf: the feed's fast timestamp reader must agree with the ISO-8601 formatter it replaces, and decline (nil) everything else.
final class FastIsoTests: XCTestCase {
    private let withFraction: ISO8601DateFormatter = { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f }()
    private let plain = ISO8601DateFormatter()

    func testMatchesTheFormatterAcrossManyInstants() {
        var seed: UInt64 = 7
        func next() -> UInt64 { seed = seed &* 6364136223846793005 &+ 1442695040888963407; return seed >> 33 }
        for _ in 0..<5000 {
            let ms = 1_000_000_000_000 + Int64(next() % 1_000_000_000_000)   // 2001 ... 2033
            let d = Date(timeIntervalSince1970: Double(ms) / 1000)
            let s = withFraction.string(from: d)
            XCTAssertEqual(fastIsoMs(s), ms, s)
            let p = plain.string(from: d)
            XCTAssertEqual(fastIsoMs(p), (ms / 1000) * 1000, p)
        }
    }

    func testFractionsOfAnyLengthTruncateToMillis() {
        for (f, want) in [("5", 500), ("50", 500), ("509", 509), ("5099", 509), ("509999", 509), ("509999999", 509)] {
            XCTAssertEqual(fastIsoMs("2026-11-18T15:39:55.\(f)Z"), 1_795_016_395_000 + Int64(want), f)
        }
    }

    func testOtherShapesAndInvalidDatesAreDeclined() {
        for s in ["2026-11-18T15:39:55+02:00", "2026-11-18 15:39:55Z", "2026-02-30T10:00:00Z", "2026-13-01T10:00:00Z", "2026-11-18T25:00:00Z", "", "garbage",
                  "1969-12-31T23:59:59Z", "2026-11-18T15:39:55.Z", "2026-11-18T15:39:55.12x4Z", "2100-02-29T00:00:00Z"] {
            XCTAssertNil(fastIsoMs(s), s)
        }
        XCTAssertNotNil(fastIsoMs("2024-02-29T00:00:00Z"))
        XCTAssertNotNil(fastIsoMs("2000-02-29T12:00:00Z"))
    }
}
