import XCTest

/// Item 3 (blank screen on opening Theme / Preview): which windows get the theme's ground, palette fallback, apply decision.
final class ThemeApplyPlanTests: XCTestCase {
    func testOnlyTheAppsOwnWindowsGetTheGround() {
        XCTAssertTrue(ThemeApplyPlan.paintsBackground(windowClass: "UIWindow"))
        XCTAssertTrue(ThemeApplyPlan.paintsBackground(windowClass: "SwiftUI.AppWindow"))
        XCTAssertTrue(ThemeApplyPlan.paintsBackground(windowClass: "Cipherline.LockWindowView"))
        // UIKit's keyboard / text-effects windows float above the app: painting them blanked the whole screen.
        XCTAssertFalse(ThemeApplyPlan.paintsBackground(windowClass: "UITextEffectsWindow"))
        XCTAssertFalse(ThemeApplyPlan.paintsBackground(windowClass: "UIRemoteKeyboardWindow"))
        XCTAssertFalse(ThemeApplyPlan.paintsBackground(windowClass: "_UIInteractiveHighlightEffectWindow"))
        XCTAssertFalse(ThemeApplyPlan.paintsBackground(windowClass: "UIKit.UITextEffectsWindow"))
        // The safe preview bar's transparent overlay window must never be painted with the page colour.
        XCTAssertFalse(ThemeApplyPlan.paintsBackground(windowClass: "Cipherline.ThemePreviewWindow"))
        XCTAssertFalse(ThemeApplyPlan.paintsBackground(windowClass: ThemeApplyPlan.previewWindowClass))
    }

    private func full() -> [String: UInt32] {
        var m: [String: UInt32] = [:]
        for k in ThemeApplyPlan.essential { m[k] = 0xFF22_3344 }
        m["abyss"] = 0xFFFF_F8EE; m["text"] = 0xFF1A_1F36
        return m
    }

    func testCompleteOpaquePaletteIsUsable() { XCTAssertTrue(ThemeApplyPlan.usable(colors: full())) }

    func testMissingOrClearPaletteFallsBack() {
        for k in ThemeApplyPlan.essential {
            var m = full(); m[k] = nil
            XCTAssertFalse(ThemeApplyPlan.usable(colors: m), "missing \(k)")
            m = full(); m[k] = 0x00FF_FFFF
            XCTAssertFalse(ThemeApplyPlan.usable(colors: m), "clear \(k)")
        }
        XCTAssertFalse(ThemeApplyPlan.usable(colors: [:]))
    }

    /// Owner 2026-11-26: no readability correction. Text the colour of the page is the user's choice: shown as picked, not Dark.
    func testUnreadableButCompletePaletteIsUsedAsPicked() {
        var m = full(); m["text"] = 0xFFFF_F8EE
        XCTAssertTrue(ThemeApplyPlan.usable(colors: m), "text the colour of the page")
        var black: [String: UInt32] = [:]
        for k in ThemeApplyPlan.essential { black[k] = 0xFF00_0000 }
        XCTAssertTrue(ThemeApplyPlan.usable(colors: black), "black on black")
    }

    func testSamePaletteDoesNothing() {
        XCTAssertEqual(ThemeApplyPlan.step(samePalette: true, observation: true), .keep)
        XCTAssertEqual(ThemeApplyPlan.step(samePalette: true, observation: false), .keep)
    }

    func testNewPaletteRebuildsTheRootOnlyWithoutObservation() {
        XCTAssertEqual(ThemeApplyPlan.step(samePalette: false, observation: true), .show(rebuildRoot: false))
        XCTAssertEqual(ThemeApplyPlan.step(samePalette: false, observation: false), .show(rebuildRoot: true))
    }

    /// Every built-in desktop theme passes (the fixtures the map tests pin).
    func testBuiltinsAreUsable() throws {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "app-themes-desktop", withExtension: "json"))
        let root = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        let builtins = try XCTUnwrap(root["builtins"] as? [[String: Any]])
        XCTAssertGreaterThanOrEqual(builtins.count, 5)
        for b in builtins {
            let id = b["id"] as? String ?? "?"
            let colors = try XCTUnwrap(b["palette"] as? [String: Any], id)
            var m: [String: UInt32] = [:]
            for (k, v) in colors { if let hex = v as? String, let c = ClRGBA(hex: hex), c.a >= 1 { m[k] = 0xFF00_0000 | UInt32(c.r * 255 + 0.5) << 16 | UInt32(c.g * 255 + 0.5) << 8 | UInt32(c.b * 255 + 0.5) } }
            XCTAssertTrue(ThemeApplyPlan.usable(colors: m), id)
        }
    }
}
