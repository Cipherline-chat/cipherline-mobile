import XCTest

/// Settings → Accessibility on iOS: the pure translations of the core's answers (DesignSystem/A11yMath.swift).
final class A11yMathTypeSizeTests: XCTestCase {
    func testHundredPercentIsThePhonesOwnStep() {
        for i in 0..<12 { XCTAssertEqual(A11yMath.typeIndex(osIndex: i, uiPercent: 100), i) }
    }
    func testDesktopStepsFromTheDefaultSize() {
        // large (17 pt) × 80 / 90 / 110 / 125 / 150 / 175 / 200 %.
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 80), 0)    // 13.6 → xSmall 14
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 90), 1)    // 15.3 → small 15
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 110), 4)   // 18.7 → xLarge 19
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 125), 5)   // 21.25 → xxLarge 21
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 150), 6)   // 25.5: tie 23 / 28 → the smaller
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 175), 7)   // 29.75 → AX1 28
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 3, uiPercent: 200), 8)   // 34 → AX2 33
    }
    func testMultipliesThePhonesOwnStepAndStaysInRange() {
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 5, uiPercent: 110), 6)   // xxLarge 21 × 1.1 = 23.1 → xxxLarge
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 11, uiPercent: 200), 11) // AX5 cannot grow
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 0, uiPercent: 80), 0)
        XCTAssertEqual(A11yMath.typeIndex(osIndex: 99, uiPercent: 100), 11)
        XCTAssertEqual(A11yMath.typeIndex(osIndex: -3, uiPercent: 100), 0)
    }
    func testTypeScaleIsRelativeToLarge() {
        XCTAssertEqual(A11yMath.typeScale(3), 1, accuracy: 1e-9)
        XCTAssertEqual(A11yMath.typeScale(7), 28.0 / 17.0, accuracy: 1e-9)
        XCTAssertEqual(A11yMath.typeScale(11), 53.0 / 17.0, accuracy: 1e-9)
    }
}

final class A11yMathFaceTests: XCTestCase {
    func testDefaultFontKeepsTheAppFaces() {
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "default", bold: false).name, "Nunito-Regular")
        XCTAssertEqual(A11yMath.face("Fredoka-SemiBold", font: "default", bold: false).name, "Fredoka-SemiBold")
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "wingdings", bold: false).name, "Nunito-Regular")
    }
    func testChosenFontReplacesBodyAndDisplayByWeight() {
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "lexend", bold: false).name, "Lexend-Regular")
        XCTAssertEqual(A11yMath.face("Nunito-SemiBold", font: "lexend", bold: false).name, "Lexend-Bold")
        XCTAssertEqual(A11yMath.face("Nunito-ExtraBold", font: "atkinson", bold: false).name, "AtkinsonHyperlegible-Bold")
        XCTAssertEqual(A11yMath.face("Fredoka-Medium", font: "atkinson", bold: false).name, "AtkinsonHyperlegible-Regular")
        XCTAssertEqual(A11yMath.face("Fredoka-SemiBold", font: "opendyslexic", bold: false).name, "OpenDyslexic-Bold")
    }
    func testOpenDyslexicIsDrawnAt88Percent() {
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "opendyslexic", bold: false).scale, 0.88, accuracy: 1e-9)
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "lexend", bold: false).scale, 1, accuracy: 1e-9)
    }
    func testCodeAndMessageFontsAreNeverSwapped() {
        XCTAssertEqual(A11yMath.face("JetBrainsMono-Regular", font: "lexend", bold: false).name, "JetBrainsMono-Regular")
        XCTAssertEqual(A11yMath.face("Lora-Regular", font: "atkinson", bold: false).name, "Lora-Regular")
        XCTAssertEqual(A11yMath.face("Caveat-Regular", font: "opendyslexic", bold: false).scale, 1, accuracy: 1e-9)
    }
    func testSwapIsIdempotent() {
        let once = A11yMath.face("Nunito-Regular", font: "opendyslexic", bold: false)
        let twice = A11yMath.face(once.name, font: "opendyslexic", bold: false)
        XCTAssertEqual(twice.name, once.name)
        XCTAssertEqual(twice.scale, 1, accuracy: 1e-9)   // not shrunk to 88 % twice
    }
    func testBoldTextGoesOneRealFaceHeavier() {
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "default", bold: true).name, "Nunito-Bold")
        XCTAssertEqual(A11yMath.face("Nunito-SemiBold", font: "default", bold: true).name, "Nunito-ExtraBold")
        XCTAssertEqual(A11yMath.face("Nunito-ExtraBold", font: "default", bold: true).name, "Nunito-ExtraBold")
        XCTAssertEqual(A11yMath.face("Fredoka-Medium", font: "default", bold: true).name, "Fredoka-SemiBold")
        XCTAssertEqual(A11yMath.face("Nunito-Regular", font: "lexend", bold: true).name, "Lexend-Bold")
        XCTAssertEqual(A11yMath.face("Lora-Regular", font: "default", bold: true).name, "Lora-Regular")   // no bundled heavier face here
    }
}

final class A11yMathTextTests: XCTestCase {
    func testRelaxedLineHeight() {
        XCTAssertEqual(A11yMath.messageLineHeight(20, factor: 1, relaxed: false), 20, accuracy: 1e-9)
        XCTAssertEqual(A11yMath.messageLineHeight(20, factor: 1, relaxed: true), 25, accuracy: 1e-9)
        XCTAssertEqual(A11yMath.messageLineHeight(20, factor: 1.6, relaxed: true), 40, accuracy: 1e-9)
    }
    func testWideTracking() {
        XCTAssertEqual(A11yMath.tracking(size: 15, wide: true, base: 0), 0.9, accuracy: 1e-9)
        XCTAssertEqual(A11yMath.tracking(size: 15, wide: false, base: 0.4), 0.4, accuracy: 1e-9)
    }
    func testClockTemplatesAndSystemPattern() {
        XCTAssertEqual(A11yMath.clockTemplate(h24: true), "Hm")
        XCTAssertEqual(A11yMath.clockTemplate(h24: false), "hma")
        XCTAssertTrue(A11yMath.patternIs24h("HH"))
        XCTAssertTrue(A11yMath.patternIs24h("H"))
        XCTAssertFalse(A11yMath.patternIs24h("h a"))
        XCTAssertFalse(A11yMath.patternIs24h("a h"))   // ko / zh order
    }
    func testVoiceOverValues() {
        XCTAssertEqual(A11yMath.uiScaleValueText(125, max: 110), "125 percent, limited to 110 percent by this screen")
        XCTAssertEqual(A11yMath.uiScaleValueText(110, max: 110), "110 percent")
        XCTAssertEqual(A11yMath.textSizeValueText(15), "15 pixels, default")
        XCTAssertEqual(A11yMath.textSizeValueText(24), "24 pixels")
        XCTAssertEqual(A11yMath.gapValueText(12, isDefault: true), "12 pixels, default")
    }
    func testSliderSteps() {
        let steps = [80, 90, 100, 110, 125, 150, 175, 200]
        XCTAssertEqual(A11yMath.stepAt(steps, 3), 110)
        XCTAssertEqual(A11yMath.stepAt(steps, 2.6), 110)
        XCTAssertEqual(A11yMath.stepAt(steps, -1), 80)
        XCTAssertEqual(A11yMath.stepAt(steps, 40), 200)
        XCTAssertEqual(A11yMath.indexOf(steps, 125, default: 100), 4)
        XCTAssertEqual(A11yMath.indexOf(steps, 123, default: 100), 2)
    }
}
