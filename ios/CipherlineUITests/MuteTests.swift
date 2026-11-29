import XCTest

/// DM / group mute controls in chat info on the seeded demo database (`-demo`, no server). Run once per appearance
/// (`xcrun simctl ui <sim> appearance light|dark`); screenshots go to CL_SHOTS, named with CL_SHOT_TAG.
final class MuteTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name)-\(env["CL_SHOT_TAG"] ?? "x").png"))
    }

    func testMuteAndUnmuteConversationFromChatInfo() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        let info = app.buttons["Chat info"]
        XCTAssertTrue(info.waitForExistence(timeout: 20), "no chat info button")
        info.tap()
        XCTAssertTrue(app.staticTexts["Notifications"].waitForExistence(timeout: 10) || app.staticTexts["NOTIFICATIONS"].waitForExistence(timeout: 3))
        let mute = app.buttons["Mute Conversation"].firstMatch
        for _ in 0..<5 where !mute.exists { app.swipeUp() }
        XCTAssertTrue(mute.waitForExistence(timeout: 5), "no Mute Conversation row")
        shot("m1-info-unmuted")
        mute.tap()
        let fifteen = app.buttons["For 15 minutes"].firstMatch
        XCTAssertTrue(fifteen.waitForExistence(timeout: 5), "no duration menu")
        shot("m2-durations")
        fifteen.tap()
        let unmute = app.buttons["Unmute Conversation"].firstMatch
        XCTAssertTrue(unmute.waitForExistence(timeout: 5), "not muted after picking a duration")
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Muted until'")).firstMatch.waitForExistence(timeout: 3), "no Muted until hint")
        shot("m3-muted")
        unmute.tap()
        XCTAssertTrue(app.buttons["Mute Conversation"].firstMatch.waitForExistence(timeout: 5), "still muted after Unmute")
        shot("m4-unmuted-again")
    }
}
