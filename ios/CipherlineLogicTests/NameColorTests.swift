import XCTest

/// Role / username colours as text (desktop utils/roleColor.ts readableNameColor), light-theme sweep.
final class NameColorTests: XCTestCase {
    private let lightGrounds = [ClRGBA(hex: "#FFF8EE")!, ClRGBA(hex: "#FFFFFF")!, ClRGBA(hex: "#FBF4E8")!]
    private let darkGrounds = [ClRGBA(hex: "#0B0F1E")!, ClRGBA(hex: "#131A30")!, ClRGBA(hex: "#0A1120")!]
    private let midnight = [ClRGBA(hex: "#000000")!, ClRGBA(hex: "#0A0C12")!, ClRGBA(hex: "#05060A")!]

    func testDarkKeepsTheColourExactly() {
        let y = ClRGBA(hex: "#FFE066")!
        XCTAssertEqual(ClNameColor.readable(y, minRatio: 1, grounds: darkGrounds), y)
    }

    func testLightDarkensPaleRoleColoursToAA() {
        for hex in ["#FFE066", "#7CFFB2", "#25E0C8", "#F472B6", "#94A3B8", "#FFFFFF"] {
            let out = ClNameColor.readable(ClRGBA(hex: hex)!, minRatio: 4.5, grounds: lightGrounds)
            for g in lightGrounds { XCTAssertGreaterThanOrEqual(ClNameColor.contrast(out, g), 4.5 - 0.01, "\(hex) on \(g)") }
        }
    }

    func testAlreadyReadableColourPassesThrough() {
        let navy = ClRGBA(hex: "#1D4ED8")!
        XCTAssertEqual(ClNameColor.readable(navy, minRatio: 4.5, grounds: lightGrounds), navy)
    }

    func testDarkThemesWithAFloorLighten() {
        let deepBlue = ClRGBA(hex: "#1E3A8A")!
        let out = ClNameColor.readable(deepBlue, minRatio: 4.5, grounds: midnight)
        XCTAssertGreaterThanOrEqual(ClNameColor.contrast(out, midnight[1]), 4.5 - 0.01)
        XCTAssertGreaterThan(ClNameColor.luminance(out), ClNameColor.luminance(deepBlue))
    }

    func testHueIsKept() {
        let pink = ClRGBA(hex: "#F472B6")!
        let out = ClNameColor.readable(pink, minRatio: 4.5, grounds: lightGrounds)
        XCTAssertGreaterThan(out.r, out.g, "still pink, not grey")
        XCTAssertGreaterThan(out.b, out.g)
    }
}
