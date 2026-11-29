import XCTest

/// ios-channel-open (owner 2026-11-25, iPhone: "you cannot click into channels … it marked stuff as read"): a channel opened from a
/// banner / notification while another channel is open stacks on the channel trail; swiping back from it left the channel page
/// mounted OFF SCREEN with a channel still set, so every later tap on a channel row only swapped that hidden page's content (its
/// thread opened, so the channel was marked read) and nothing ever slid in, until the app was relaunched.
///
/// LIVE (dev stack, a simulator already signed in to an account that is a member of the server; DEBUG build):
///   TEST_RUNNER_CL_TRAIL="<server id>:<channel A id>:<channel A name>:<channel B id>:<channel B name>:<channel C name>"
/// C is any other text channel in the server's list. Screenshots go to TEST_RUNNER_CL_SHOTS (default /tmp).
final class ChannelTrailTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment

    private func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    /// The element exists AND lies on screen (a page parked off screen to the right still has its elements in the tree).
    private func onScreen(_ app: XCUIApplication, _ label: String, timeout: TimeInterval) -> Bool {
        let e = app.staticTexts[label].firstMatch
        let end = Date().addingTimeInterval(timeout)
        repeat {
            if e.exists { let f = e.frame; if f.minX >= 0 && f.maxX <= app.frame.width + 1 && f.width > 0 { return true } }
            Thread.sleep(forTimeInterval: 0.25)
        } while Date() < end
        return false
    }

    /// A left-edge swipe to the right (the page's swipe-back), through coordinates (the app never idles: ambient motion).
    private func swipeBack(_ app: XCUIApplication) {
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5))
            .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)))
    }

    func testSwipeBackFromBannerOpenedChannelThenAChannelRowStillOpens() throws {
        guard let spec = env["CL_TRAIL"] else { throw XCTSkip("live test: set TEST_RUNNER_CL_TRAIL (see the type's doc)") }
        let p = spec.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        guard p.count == 6 else { return XCTFail("CL_TRAIL needs 6 fields, got \(p.count)") }
        let (sid, aId, aName, bId, bName, cName) = (p[0], p[1], p[2], p[3], p[4], p[5])
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["CL_DEV_SKIP_STORAGE"] = "1"
        app.launchEnvironment["CL_DEV_PAGE"] = "servers"
        app.launchEnvironment["CL_DEV_CHANNEL"] = "\(sid):\(aId)"      // channel A opens…
        app.launchEnvironment["CL_DEV_OPENREQ"] = "\(bId):4"           // …then B, as a tapped banner opens it (stacks A on the trail)
        app.launch()
        app.setValue(false, forKey: "idleAnimationWaitEnabled")

        XCTAssertTrue(onScreen(app, "# \(aName)", timeout: 40), "channel A never opened")
        XCTAssertTrue(onScreen(app, "# \(bName)", timeout: 20), "channel B (banner open) never showed")
        shot("trail-1-b-open")

        // Back from B: the trail returns to A, on screen.
        swipeBack(app)
        let backToA = onScreen(app, "# \(aName)", timeout: 6)
        shot("trail-2-after-swipe-back")
        XCTAssertTrue(backToA, "swipe-back from the banner-opened channel did not bring channel A back on screen")

        // Back from A: the server's channel list; a channel row must open its channel.
        swipeBack(app)
        let row = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", cName)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 8), "the channel list is not reachable (row \(cName) missing)")
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: row.frame.midX, dy: row.frame.midY)).tap()
        let opened = onScreen(app, "# \(cName)", timeout: 6)
        shot("trail-3-after-row-tap")
        XCTAssertTrue(opened, "tapping a channel row did nothing (the channel page stayed off screen)")
    }
}
