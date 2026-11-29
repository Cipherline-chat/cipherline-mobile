import XCTest

/// notif-back (owner 2026-11-27): a server-channel notification tapped while ANOTHER server is selected opens the channel, and
/// swiping back lands on THAT server's channel list (its server becomes the selected one underneath).
///
/// LIVE (dev stack, a simulator signed in to an account that is a member of two servers; DEBUG build; the tapped notification is
/// simulated with CL_DEV_NOTIF, which sets the same `push.openRequest` a notification tap does):
///   TEST_RUNNER_CL_NB="<channel id in server B>:<channel name>:<server B name>:<server A name>"   (A = the server selected at launch)
/// Optional TEST_RUNNER_CL_DEV_API_PORT. Screenshots go to TEST_RUNNER_CL_SHOTS (default /tmp).
final class NotifBackTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment

    private func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    private func onScreen(_ app: XCUIApplication, _ label: String, timeout: TimeInterval) -> Bool {
        let e = app.staticTexts[label].firstMatch
        let end = Date().addingTimeInterval(timeout)
        repeat {
            if e.exists { let f = e.frame; if f.minX >= 0 && f.maxX <= app.frame.width + 1 && f.width > 0 { return true } }
            Thread.sleep(forTimeInterval: 0.25)
        } while Date() < end
        return false
    }

    private func swipeBack(_ app: XCUIApplication) {
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5))
            .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)))
    }

    /// First-run screens on a fresh account (storage, etc.): tap through the primary buttons, screenshotting each (dev setup only).
    private func clearOnboarding(_ app: XCUIApplication) {
        for i in 0..<10 {
            Thread.sleep(forTimeInterval: 2)
            shot("nb-onboarding-\(i)")
            var tapped = false
            for label in ["Continue", "Skip", "Not now", "Done", "Got it", "Maybe later"] {
                let b = app.buttons[label].firstMatch
                if b.exists && b.isHittable { b.tap(); tapped = true; break }
            }
            if !tapped { return }
        }
    }

    func testBackFromNotificationChannelLandsOnItsServer() throws {
        guard let spec = env["CL_NB"] else { throw XCTSkip("live test: set TEST_RUNNER_CL_NB (see the type's doc)") }
        let p = spec.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        guard p.count == 4 else { return XCTFail("CL_NB needs 4 fields, got \(p.count)") }
        let (cId, cName, serverB, serverA) = (p[0], p[1], p[2], p[3])
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["CL_DEV_SKIP_STORAGE"] = "1"
        app.launchEnvironment["CL_DEV_PAGE"] = "servers"
        if let port = env["CL_DEV_API_PORT"] { app.launchEnvironment["CL_DEV_API_PORT"] = port }
        app.launchEnvironment["CL_DEV_NOTIF"] = "\(cId):\(env["CL_NB_DELAY"] ?? "12")"
        app.launch()
        app.setValue(false, forKey: "idleAnimationWaitEnabled")

        if env["CL_NB_ONBOARD"] != nil { clearOnboarding(app) }
        XCTAssertTrue(onScreen(app, serverA, timeout: 40), "server A's channel list never showed at launch")
        shot("nb-1-before-server-A-selected")
        XCTAssertTrue(onScreen(app, "# \(cName)", timeout: 40), "the notification channel never opened")
        shot("nb-2-channel-open")
        swipeBack(app)
        let landed = onScreen(app, serverB, timeout: 8)
        shot("nb-3-after-swipe-back")
        XCTAssertTrue(landed, "swipe-back did not land on server B's channel list")
        XCTAssertFalse(onScreen(app, "# \(cName)", timeout: 1), "the channel page is still on screen")
    }
}
