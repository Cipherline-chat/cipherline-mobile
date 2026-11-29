import XCTest

/// Notifications end to end on the simulator against the dev stack. The driver script watches for
/// `<CL_SHOTS>/ready`, then has the peer send a DM and delivers a `{t: wake}` push with
/// `xcrun simctl push` (the dev API has no APNs credentials). Inputs as ThreadFlowTests, plus
/// CL_REPLY — the text to answer with from the notification.
final class NotificationFlowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    var app: XCUIApplication!

    func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    /// Tap until the field has keyboard focus (the first tap after launch is sometimes eaten).
    func type(_ field: XCUIElement, _ text: String) {
        for _ in 0..<5 {
            field.tap()
            sleep(1)
            if (field.value(forKey: "hasKeyboardFocus") as? Bool) == true { break }
        }
        field.typeText(text)
    }

    func testWakeNotificationAndInlineReply() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launch()
        if app.buttons["Sign in"].waitForExistence(timeout: 8) {
            type(app.textFields.element(boundBy: 0), env["CL_EMAIL"] ?? "")
            type(app.secureTextFields.element(boundBy: 0), env["CL_PASSWORD"] ?? "")
            app.buttons["Sign in"].tap()
            XCTAssertTrue(app.buttons["Verify"].waitForExistence(timeout: 30))
            var code = ""
            for _ in 0..<90 {
                code = (try? String(contentsOfFile: env["CL_CODE_FILE"] ?? "/tmp/cl-code", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if code.count == 6 { break }
                sleep(1)
            }
            XCTAssertEqual(code.count, 6, "no 2FA code arrived")
            type(app.textFields.element(boundBy: 0), code)
            app.buttons["Verify"].tap()
        }
        // The simulator's own "Save Password?" sheet (Passwords app), when it shows up.
        for target in [app!, springboard] where target.buttons["Not Now"].waitForExistence(timeout: 4) {
            target.buttons["Not Now"].tap()
        }
        // The system's notification permission prompt (asked once, after sign-in).
        let allow = springboard.alerts.buttons["Allow"]
        if allow.waitForExistence(timeout: 20) {
            shot("n1-permission")
            allow.tap()
        }
        sleep(4)
        shot("n2-home")
        XCUIDevice.shared.press(.home)
        sleep(6)
        FileManager.default.createFile(atPath: "\(env["CL_SHOTS"] ?? "/tmp")/ready", contents: Data())

        // The banner the app posts after the wake.
        let banner = springboard.otherElements["Notification"].firstMatch
        XCTAssertTrue(banner.waitForExistence(timeout: 120), "no notification banner")
        shot("n3-banner")
        // Expand it (pull down) to reach the actions.
        banner.press(forDuration: 1.2)
        sleep(2)
        shot("n4-expanded")
        let reply = springboard.buttons["Reply"]
        XCTAssertTrue(reply.waitForExistence(timeout: 10), "no Reply action")
        reply.tap()
        sleep(1)
        springboard.typeText(env["CL_REPLY"] ?? "on my way")
        shot("n5-typing")
        let send = springboard.buttons["Send"]
        if send.waitForExistence(timeout: 5) { send.tap() } else { springboard.typeText("\n") }
        sleep(6)
        shot("n6-after-reply")
    }
}
