import XCTest

/// desktop-gaps: the gradient-name rule (desktop roleStyle.ts roleNameStyle) and the slowmode countdown's spoken words.
final class DesktopGapsRuleTests: XCTestCase {
    func testGradientNeedsBothDistinctColours() {
        XCTAssertTrue(RoleGradientRule.usesGradient(highContrast: false, nameMinContrast: 1, primary: "#25e0c8", secondary: "#a855f7"))
        XCTAssertFalse(RoleGradientRule.usesGradient(highContrast: false, nameMinContrast: 1, primary: nil, secondary: "#a855f7"))
        XCTAssertFalse(RoleGradientRule.usesGradient(highContrast: false, nameMinContrast: 1, primary: "#25e0c8", secondary: nil))
        XCTAssertFalse(RoleGradientRule.usesGradient(highContrast: false, nameMinContrast: 1, primary: "#25E0C8", secondary: "#25e0c8"), "same colour = solid")
    }
    func testHighContrastThemesKeepTheSolidPrimary() {
        XCTAssertFalse(RoleGradientRule.usesGradient(highContrast: true, nameMinContrast: 1, primary: "#25e0c8", secondary: "#a855f7"))
        XCTAssertFalse(RoleGradientRule.usesGradient(highContrast: false, nameMinContrast: 8, primary: "#25e0c8", secondary: "#a855f7"))
        XCTAssertTrue(RoleGradientRule.usesGradient(highContrast: false, nameMinContrast: 4.5, primary: "#25e0c8", secondary: "#a855f7"), "Light themes adjust stops, they still fade")
    }
    func testCountdownWords() {
        XCTAssertEqual(SlowmodeSpeech.words(ms: 22_400), "23 seconds")
        XCTAssertEqual(SlowmodeSpeech.words(ms: 1_000), "1 second")
        XCTAssertEqual(SlowmodeSpeech.words(ms: 65_000), "1 minute 5 seconds")
        XCTAssertEqual(SlowmodeSpeech.words(ms: 3_720_000), "1 hour 2 minutes")
        XCTAssertEqual(SlowmodeSpeech.words(ms: 0), "0 seconds")
    }
}
