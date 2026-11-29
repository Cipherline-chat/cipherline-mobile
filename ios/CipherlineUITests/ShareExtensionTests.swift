import XCTest

/// share-redo: the REAL Share Extension, driven from Photos on the simulator. Photos → a photo → Share → Cipherline: the share sheet must
/// open INSIDE Photos (no jump to the app) and draw its first state. On a simulator whose app is not signed in that is "Sign in to share";
/// signed in, the destinations list. Screenshots go to TEST_RUNNER_CL_SHOTS (default /tmp).
final class ShareExtensionTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment

    private func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    func testShareFromPhotosOpensTheSheetInsidePhotos() throws {
        let photos = XCUIApplication(bundleIdentifier: "com.apple.mobileslideshow")
        photos.launch()
        sleep(3)
        // Photos' own first-launch notification question.
        let sb = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        for label in ["Don’t Allow", "Don't Allow"] where sb.buttons[label].waitForExistence(timeout: 2) { sb.buttons[label].tap(); sleep(1) }
        // The first photo of the simulator's sample library (top-left of the grid).
        photos.coordinate(withNormalizedOffset: CGVector(dx: 0.17, dy: 0.22)).tap()
        sleep(2)
        let share = photos.buttons["Share"].firstMatch
        if !share.waitForExistence(timeout: 10) { print(photos.debugDescription); shot("share-ext-0-nophoto"); XCTFail("no Share button"); return }
        share.tap()
        sleep(3)
        shot("share-ext-1-system-sheet")
        // The share sheet's app row (a scroll view of app icons); our extension is "Cipherline".
        let sheetApps = XCUIApplication(bundleIdentifier: "com.apple.mobileslideshow")
        var ours = sheetApps.cells["Cipherline"].firstMatch
        if !ours.waitForExistence(timeout: 5) { ours = sheetApps.buttons["Cipherline"].firstMatch }
        if !ours.waitForExistence(timeout: 5) {
            // Not in the first row: "More" lists every share extension.
            let more = sheetApps.cells["More"].firstMatch.exists ? sheetApps.cells["More"].firstMatch : sheetApps.buttons["More"].firstMatch
            if more.exists { more.tap(); sleep(2); ours = sheetApps.cells["Cipherline"].firstMatch.exists ? sheetApps.cells["Cipherline"].firstMatch : sheetApps.buttons["Cipherline"].firstMatch }
        }
        if !ours.exists { print(sheetApps.debugDescription); shot("share-ext-1b-no-cipherline"); XCTFail("Cipherline not in the share sheet"); return }
        ours.tap()
        sleep(5)
        shot("share-ext-2-cipherline-sheet")
        // The extension's own UI is hosted inside Photos' process tree: its texts are reachable from Photos' query root.
        let title = sheetApps.staticTexts["Share to Cipherline"].firstMatch
        XCTAssertTrue(title.waitForExistence(timeout: 10), "the Cipherline share sheet is up inside Photos")
        let signedOut = sheetApps.staticTexts["Sign in to share"].firstMatch.exists
        let picking = sheetApps.staticTexts["RECENT"].firstMatch.exists || sheetApps.staticTexts["CHATS"].firstMatch.exists
        XCTAssertTrue(signedOut || picking, "first state drawn")
        XCTAssertEqual(XCUIApplication(bundleIdentifier: "chat.cipherline.app").state, .notRunning, "no jump to the app")
        // Close: back to Photos.
        let close = sheetApps.buttons["Cancel"].firstMatch.exists ? sheetApps.buttons["Cancel"].firstMatch : sheetApps.buttons["Not now"].firstMatch
        if close.exists { close.tap(); sleep(2) }
        shot("share-ext-3-back-in-photos")
        XCTAssertFalse(sheetApps.staticTexts["Share to Cipherline"].firstMatch.exists, "closed back to Photos")
    }
}
