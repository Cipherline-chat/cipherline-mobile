import XCTest

/// smooth-ios (owner 2026-11-26: "make sure everything runs at 120hz … opening channels … opening side bars … swiping back from anywhere"):
/// REAL touches (XCUITest coordinate drags and taps, not the frame meter's scripted pans: lane F found simulated presses lie) over the app's
/// signature transitions, each inside a labelled window of the DEBUG frame meter (`DevFrameMeter`, `window` / `nav` commands), so the frame log
/// holds the frame-interval distribution of every interaction. Needs a DEBUG-hooks build (`SWIFT_ACTIVE_COMPILATION_CONDITIONS=DEBUG`).
///
/// Run (Mac, simulator): `TEST_RUNNER_CL_SMOOTH=<frame log path> xcodebuild test … -only-testing:CipherlineUITests/SmoothnessTests`
/// `TEST_RUNNER_CL_SMOOTH_REPS` (default 4) repeats each interaction. No XCUITest element queries run inside a measuring window: an
/// accessibility snapshot of a long list costs most of the main thread and would swamp the numbers, so every element is located first.
final class SmoothnessTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var log = ""
    var app: XCUIApplication!

    private func cmd(_ s: String) {
        try? s.write(toFile: log + ".cmd", atomically: true, encoding: .utf8)
        // The meter polls once per display frame and deletes the file when it takes it.
        let end = Date().addingTimeInterval(1)
        while FileManager.default.fileExists(atPath: log + ".cmd") && Date() < end { Thread.sleep(forTimeInterval: 0.01) }
    }
    /// Screen points through SPRINGBOARD's element, not the app's: resolving a coordinate takes an accessibility snapshot of the element it
    /// hangs off, and a snapshot of this app costs 50-100 ms of ITS main thread (sampled: `XCTElementSnapshotRequest` was most of the busy
    /// time in the first real-touch runs). Springboard's snapshot runs in springboard; the touches still land on the app on screen.
    private let board = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    private func pt(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate { board.coordinate(withNormalizedOffset: CGVector(dx: x, dy: y)) }
    /// An app element's centre as a springboard coordinate (located once, outside any window).
    private func at(_ e: XCUIElement) -> XCUICoordinate {
        let f = e.frame, s = board.frame
        return pt((f.midX - s.minX) / s.width, (f.midY - s.minY) / s.height)
    }
    /// A finger drag from x0 to x1 at height y, at `speed` pt/s (a brisk human swipe is ~800-1500 pt/s).
    private func drag(_ label: String, _ x0: CGFloat, _ x1: CGFloat, y: CGFloat = 0.5, speed: CGFloat = 1000, window: Double = 1.6) {
        cmd("window \(label) \(window)")
        pt(x0, y).press(forDuration: 0.04, thenDragTo: pt(x1, y), withVelocity: XCUIGestureVelocity(speed), thenHoldForDuration: 0)
        Thread.sleep(forTimeInterval: window + 0.3)
    }
    private func tap(_ label: String, at c: XCUICoordinate, window: Double = 1.6) {
        cmd("window \(label) \(window)")
        c.press(forDuration: 0.06)
        Thread.sleep(forTimeInterval: window + 0.3)
    }
    private func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    func testTransitions() throws {
        guard let l = env["CL_SMOOTH"] else { throw XCTSkip("measurement run: set TEST_RUNNER_CL_SMOOTH=<frame log path>") }
        log = l
        let reps = Int(env["CL_SMOOTH_REPS"] ?? "4") ?? 4
        try? FileManager.default.removeItem(atPath: log)
        try? "perf-srv-a".write(toFile: log + ".perf.srv", atomically: true, encoding: .utf8)   // ServersView's DEV hook selects the seeded server
        app = XCUIApplication()
        app.launchArguments = ["-demo", "-bulk", "-home"]
        app.launchEnvironment["CL_DEV_SKIP_STORAGE"] = "1"
        app.launchEnvironment["CL_DEV_FRAMELOG"] = log
        app.launchEnvironment["CL_DEV_PERFLOG"] = log + ".perf"
        app.launchEnvironment["CL_DEV_SEED_SERVER"] = "60"
        if let t = env["CL_SMOOTH_TIER"] { app.launchEnvironment["CL_DEV_PERF_TIER"] = t }
        app.launch()
        app.setValue(false, forKey: "idleAnimationWaitEnabled")
        board.setValue(false, forKey: "idleAnimationWaitEnabled")
        Thread.sleep(forTimeInterval: 14)
        shot("smooth-0-home")

        // Home pager ("sidebar"): Messages -> Servers and back, then Messages -> Group chats and back (nav pill follows).
        for _ in 0..<reps {
            drag("pager-to-servers", 0.15, 0.85)
            drag("pager-from-servers", 0.85, 0.15)
        }
        for _ in 0..<reps {
            drag("pager-next", 0.85, 0.15)
            drag("pager-prev", 0.15, 0.85)
        }
        // Nav pill: a tap on Group chats then on Messages (the page glides, the pill's blob springs). Located before any window.
        let pillGroups = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Group chats")).firstMatch
        let pillMessages = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Messages")).firstMatch
        if pillGroups.waitForExistence(timeout: 5) && pillMessages.exists {
            let g = at(pillGroups), m = at(pillMessages)
            for _ in 0..<reps { tap("pill-tap", at: g); tap("pill-tap-back", at: m) }
        }

        // DM: open the top chat with a real tap, swipe back from the edge, open again, swipe back from mid-screen.
        let row = pt(0.5, 0.30)
        for i in 0..<reps {
            tap(i == 0 ? "dm-open-1st" : "dm-open", at: row)
            if i == 0 { shot("smooth-1-dm") }
            drag("dm-back-edge", 0.02, 0.9)
            tap("dm-open", at: row)
            drag("dm-back-mid", 0.35, 0.95)
        }

        // Group chat (a second ThreadView kind).
        drag("pager-next", 0.85, 0.15)
        for i in 0..<reps {
            tap(i == 0 ? "group-open-1st" : "group-open", at: row)
            if i == 0 { shot("smooth-2-group") }
            drag("group-back-edge", 0.02, 0.9)
        }
        drag("pager-prev", 0.15, 0.85)

        // Settings (the avatar button on the Messages header).
        let settings = app.buttons["Settings"].firstMatch
        if settings.waitForExistence(timeout: 5) {
            let c = at(settings)
            for i in 0..<reps {
                tap(i == 0 ? "settings-open-1st" : "settings-open", at: c)
                if i == 0 { shot("smooth-3-settings") }
                drag(i % 2 == 0 ? "settings-back-edge" : "settings-back-mid", i % 2 == 0 ? 0.02 : 0.35, i % 2 == 0 ? 0.9 : 0.95)
            }
        }

        // Profile (opened through ProfileNav, as a tapped avatar does; the swipe back is a real touch).
        for i in 0..<reps {
            cmd("nav \(i == 0 ? "profile-open-1st" : "profile-open") 1.6 profile:demo-alice"); Thread.sleep(forTimeInterval: 1.9)
            if i == 0 { shot("smooth-4-profile") }
            drag(i % 2 == 0 ? "profile-back-edge" : "profile-back-mid", i % 2 == 0 ? 0.02 : 0.35, i % 2 == 0 ? 0.9 : 0.95)
        }

        // Servers page: a channel (300 local rows) with a real tap, swipe back edge / mid; the channel info + member list swipe-in.
        drag("pager-to-servers", 0.15, 0.85)
        Thread.sleep(forTimeInterval: 1.5)
        shot("smooth-5-servers")
        let chan = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "general-2")).firstMatch
        guard chan.waitForExistence(timeout: 8) else { shot("smooth-x-no-channel"); return XCTFail("channel general-2 not found") }
        let cc = at(chan)
        for i in 0..<reps {
            tap(i == 0 ? "chan-open-1st" : "chan-open", at: cc)
            if i == 0 { shot("smooth-6-channel") }
            drag("chan-back-edge", 0.02, 0.9)
            tap("chan-open", at: cc)
            drag("chan-back-mid", 0.35, 0.95)
        }
        tap("chan-open", at: cc)
        for i in 0..<reps {
            drag(i == 0 ? "chan-info-open-1st" : "chan-info-open", 0.85, 0.15)
            if i == 0 { shot("smooth-7-channel-info") }
            drag("chan-info-back", 0.1, 0.9)
        }
        drag("chan-back-edge", 0.02, 0.9)

        // Server members page (ServerPageNav, as the server menu opens it).
        for i in 0..<reps {
            cmd("nav \(i == 0 ? "members-open-1st" : "members-open") 1.6 members:perf-srv-a"); Thread.sleep(forTimeInterval: 1.9)
            if i == 0 { shot("smooth-8-members") }
            drag("members-back-edge", 0.02, 0.9)
        }
        shot("smooth-9-end")

        // Control: the SAME pager move through the frame meter's scripted pan (SwipeCenter.handle directly, no touch events), in this same
        // XCUITest session. If these frames are as busy as the real-touch ones, the cost is the test session itself (accessibility is live
        // while XCUITest is attached), not the touch path.
        for _ in 0..<reps {
            cmd("back pager-scripted-next 0.3 0.6 -1"); Thread.sleep(forTimeInterval: 1.8)
            cmd("back pager-scripted-prev 0.3 0.6 1"); Thread.sleep(forTimeInterval: 1.8)
        }
    }

    /// smooth-ios (VoiceOver / accessibility): a chat page PRE-BUILT under a resting finger must not be in the accessibility tree (VoiceOver
    /// would announce a page that is not open). Simulator: VoiceOver itself does not run there; XCUITest reads the same accessibility tree.
    /// Home has no "Back" button; a pushed page has one in its top bar. Run: TEST_RUNNER_CL_SMOOTH=<log> … -only-testing:…/testPrebuiltPageHidden
    func testPrebuiltPageHidden() throws {
        guard let l = env["CL_SMOOTH"] else { throw XCTSkip("measurement run: set TEST_RUNNER_CL_SMOOTH=<frame log path>") }
        log = l
        try? FileManager.default.removeItem(atPath: log)
        app = XCUIApplication()
        app.launchArguments = ["-demo", "-bulk", "-home"]
        app.launchEnvironment["CL_DEV_SKIP_STORAGE"] = "1"
        app.launchEnvironment["CL_DEV_FRAMELOG"] = log
        app.launchEnvironment["CL_DEV_PERFLOG"] = log + ".perf"
        app.launch()
        app.setValue(false, forKey: "idleAnimationWaitEnabled")
        Thread.sleep(forTimeInterval: 12)
        let back = app.buttons["Back"]
        XCTAssertFalse(back.exists, "Home shows no Back button")
        // A finger resting on the chat's row: its page is built off screen and stays built.
        cmd("nav prep 2.5 prep:demo-dm"); Thread.sleep(forTimeInterval: 1.5)
        shot("vo-1-prebuilt")
        let perf = (try? String(contentsOfFile: log + ".perf", encoding: .utf8)) ?? ""
        XCTAssertTrue(perf.contains("prebuild.mount"), "the page was pre-built")
        let prebuiltBacks = app.buttons.matching(identifier: "Back").count
        print("CL_AXCHECK prebuilt-back-buttons=\(prebuiltBacks)")
        try? "prebuilt-back-buttons=\(prebuiltBacks)\n".write(toFile: log + ".ax0", atomically: true, encoding: .utf8)
        XCTAssertEqual(prebuiltBacks, 0, "a pre-built page must not be in the accessibility tree")
        cmd("nav unprep 1.0 unprep:demo-dm"); Thread.sleep(forTimeInterval: 1.2)
        XCTAssertFalse(back.exists, "a dropped pre-build leaves nothing behind")
        // Open it for real: the page (and its Back button) is now in the tree; Back closes it again.
        cmd("open vo-open 1.5 demo-dm"); Thread.sleep(forTimeInterval: 2.0)
        XCTAssertTrue(back.waitForExistence(timeout: 5), "the open page is in the accessibility tree")
        shot("vo-2-open")
        // Control: Home under an open page is `accessibilityHidden` (PageStack's covered view). Does XCUITest honour that at all?
        let homeSearch = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR placeholderValue == %@", "Search DMs", "Search DMs")).count
        print("CL_AXCHECK covered-home-search-elements=\(homeSearch)")
        try? "covered-home-search-elements=\(homeSearch)\n".write(toFile: log + ".ax", atomically: true, encoding: .utf8)
        back.tap(); Thread.sleep(forTimeInterval: 1.5)
        XCTAssertFalse(back.exists, "back closed the page")
        shot("vo-3-closed")
    }
}
