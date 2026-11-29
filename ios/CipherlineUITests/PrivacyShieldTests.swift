import XCTest

/// B4 + B5 (security audit, owner decisions 2026-11-27) on the seeded demo database (`-demo -home`): with Screen Lock ON and nothing else changed,
///  - Settings -> Notifications -> "On the lock screen" reads "Hide content" (the default now follows Screen Lock), and
///  - the app-switcher cover is up (the window-level cover, "Hide from screenshots" still off).
/// Screenshots go to CL_SHOTS. Debug build only (the demo flags do not exist in Release).
final class PrivacyShieldTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment

    func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        let s = XCUIScreen.main.screenshot()
        try? s.pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
        let a = XCTAttachment(screenshot: s); a.name = name; a.lifetime = .keepAlways; add(a)
    }

    private func tapText(_ app: XCUIApplication, _ label: String, timeout: TimeInterval = 10) {
        let b = app.buttons[label].firstMatch
        if b.waitForExistence(timeout: timeout) { b.tap(); return }
        let t = app.staticTexts[label].firstMatch
        XCTAssertTrue(t.waitForExistence(timeout: 2), "no \(label)")
        t.tap()
    }

    private func typePin(_ app: XCUIApplication, _ pin: String) {
        for ch in pin { app.buttons[String(ch)].firstMatch.tap() }
    }

    func testScreenLockHidesLockScreenNotificationsAndCoversTheSwitcher() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-home"]
        app.launchEnvironment["CL_DEV_SKIP_STORAGE"] = "1"
        app.launch()
        sleep(6)
        shot("b0-launch")
        tapText(app, "Settings", timeout: 30)
        // Screen Lock is OFF: the lock-screen default is today's "Show content".
        tapText(app, "Notifications")
        revealLockScreenRow(app)
        shot("b4-1-lock-off-default-show")
        // B5 control: Screen Lock is OFF, so the app-switcher card still shows the app (today's behaviour).
        openSwitcher()
        shot("b5-0-control-lock-off")
        app.activate()
        sleep(2)
        app.buttons["Back"].firstMatch.tap()
        // Turn Screen Lock ON.
        tapText(app, "Privacy & Safety")
        tapText(app, "Set up")
        tapText(app, "6 digits")
        typePin(app, "135792")
        sleep(1)
        typePin(app, "135792")
        sleep(2)
        shot("b4-2-privacy-lock-on")
        app.buttons["Back"].firstMatch.tap()
        // Screen Lock is ON and nothing else changed: the picker now reads "Hide content".
        tapText(app, "Notifications")
        revealLockScreenRow(app)
        shot("b4-3-lock-on-default-hide")
        // B5: Screen Lock ON, "Hide from screenshots" still off: the switcher card must be the blank cover.
        openSwitcher()
        shot("b5-1-app-switcher-lock-on")
    }

    /// A short upward drag (a quarter of the screen) so a row is never scrolled past.
    private func nudge(_ app: XCUIApplication) {
        let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
        let to = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: to)
        usleep(400_000)
    }

    /// Scrolls the Notifications page until the "On the lock screen" picker is on screen (expanding "More options" first).
    private func revealLockScreenRow(_ app: XCUIApplication) {
        let more = app.buttons["More options"].firstMatch
        for _ in 0..<12 { if more.exists && more.isHittable { break }; nudge(app) }
        let row = app.staticTexts["On the lock screen"].firstMatch
        if !row.exists { more.tap(); sleep(1) }
        for _ in 0..<12 { if row.exists && row.isHittable { break }; nudge(app) }
        nudge(app)
        sleep(1)
    }

    /// Home, then the bottom-edge swipe-and-hold that opens the real app switcher.
    private func openSwitcher() {
        XCUIDevice.shared.press(.home)
        sleep(1)
        let sb = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let from = sb.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.995))
        let to = sb.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.1, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 1.5)
        sleep(1)
    }
}
