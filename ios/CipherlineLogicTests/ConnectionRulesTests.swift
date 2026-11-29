import XCTest

/// offline-banner: only a real outage says anything in a header; a socket closed on purpose or not started never says "Offline".
final class ConnectionRulesTests: XCTestCase {
    func testOpenPausedAndStoppedSayNothingInAHeader() {
        for s in ["Open", "Paused", "Stopped", ""] { XCTAssertNil(connectionLabel(s), s) }
    }
    func testAnOutageAndASlowStartAreNamed() {
        XCTAssertEqual(connectionLabel("Reconnecting { in_ms: 2000, attempt: 3 }"), "Reconnecting…")
        XCTAssertEqual(connectionLabel("Connecting"), "Connecting…")
    }
    func testOnlyReconnectingIsAnOutage() {
        XCTAssertTrue(connectionIsOutage("Reconnecting { in_ms: 1, attempt: 1 }"))
        for s in ["Open", "Connecting", "Paused", "Stopped"] { XCTAssertFalse(connectionIsOutage(s), s) }
    }
    func testDiagnosticsStillSaysWhatTheSocketIsDoing() {
        XCTAssertEqual(connectionRawLabel("Paused"), "Paused (app in the background)")
        XCTAssertEqual(connectionRawLabel("Stopped"), "Not connected")
        XCTAssertEqual(connectionRawLabel("Open"), "Connected")
    }
    func testGateOnScreenEverythingPasses() {
        for s in ["Open", "Connecting", "Reconnecting { in_ms: 1, attempt: 1 }", "Paused", "Stopped"] { XCTAssertEqual(connectionGate(onScreen: true, state: s), .pass, s) }
    }
    func testGateOffScreenHoldsOpenDropsPausedAndNeverDropsAnOutage() {
        XCTAssertEqual(connectionGate(onScreen: false, state: "Open"), .holdOpen)
        for s in ["Connecting", "Paused", "Stopped"] { XCTAssertEqual(connectionGate(onScreen: false, state: s), .drop, s) }
        XCTAssertEqual(connectionGate(onScreen: false, state: "Reconnecting { in_ms: 1, attempt: 1 }"), .pass, "a real outage must reach the screens")
    }
}
