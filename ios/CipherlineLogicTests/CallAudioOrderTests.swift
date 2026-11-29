import XCTest

/// ios-calls-3 #5: the CallKit audio ordering, both orders (see CallAudioOrder.swift).
final class CallAudioOrderTests: XCTestCase {
    private typealias E = CallAudioOrder.Effect

    func testAnswerConfiguresSessionAndHoldsEngineOff() {
        var m = CallAudioOrder()
        XCTAssertEqual(m.handle(.answerAction), [.configureSession, .setEngineAvailable(false)])
    }

    func testAnswerWhileSessionAlreadyActiveNeverSwitchesAudioOff() {
        var m = CallAudioOrder()
        _ = m.handle(.didActivate)
        let out = m.handle(.answerAction)
        XCTAssertEqual(out, [.configureSession])
        XCTAssertFalse(out.contains(.setEngineAvailable(false)))
    }

    /// Order A: CallKit activates first, then the room connects.
    func testActivateThenConnect() {
        var m = CallAudioOrder()
        _ = m.handle(.answerAction)
        let act = m.handle(.didActivate)
        XCTAssertEqual(act, [.configureSession, .setEngineAvailable(true), .applyRoute])   // no room yet: nothing to retry or watch
        let con = m.handle(.roomConnected)
        XCTAssertEqual(con, [.applyRoute, .setEngineAvailable(true), .armWatchdog(afterMs: 600)])
        XCTAssertTrue(m.activated && m.connected)
    }

    /// Order B (the locked phone): the room connects and publishes the microphone BEFORE didActivate.
    func testConnectThenActivate() {
        var m = CallAudioOrder()
        _ = m.handle(.answerAction)
        XCTAssertEqual(m.handle(.roomConnected), [.applyRoute])                  // engine stays held until the session is active
        XCTAssertEqual(m.handle(.micPublishFailed), [])                           // not active yet: wait, do not retry into a dead session
        XCTAssertTrue(m.micPending)
        let act = m.handle(.didActivate)
        XCTAssertEqual(act, [.configureSession, .setEngineAvailable(true), .applyRoute, .retryMic, .armWatchdog(afterMs: 600)])
    }

    func testMicFailureAfterActivationRetriesAtOnce() {
        var m = CallAudioOrder()
        _ = m.handle(.didActivate); _ = m.handle(.roomConnected)
        XCTAssertEqual(m.handle(.micPublishFailed), [.retryMic])
        _ = m.handle(.micPublished)
        XCTAssertFalse(m.micPending)
    }

    func testMicPublishedBeforeActivationDoesNotRetry() {
        var m = CallAudioOrder()
        _ = m.handle(.roomConnected); _ = m.handle(.micPublished)
        XCTAssertFalse(m.handle(.didActivate).contains(.retryMic))
    }

    func testWatchdogCyclesAnEngineThatDidNotStartThenGivesUp() {
        var m = CallAudioOrder()
        _ = m.handle(.didActivate); _ = m.handle(.roomConnected)
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [.cycleEngine, .retryMic, .applyRoute, .armWatchdog(afterMs: 1500)])
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [.cycleEngine, .retryMic, .applyRoute])   // second and last
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [])
    }

    func testWatchdogStopsWhenEngineRuns() {
        var m = CallAudioOrder()
        _ = m.handle(.didActivate); _ = m.handle(.roomConnected)
        XCTAssertEqual(m.handle(.watchdog(engineRunning: true)), [])
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [])
    }

    func testWatchdogIgnoredBeforeBothHappened() {
        var m = CallAudioOrder()
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [])
        _ = m.handle(.roomConnected)
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [])   // connected but not activated
    }

    func testDeactivateHoldsEngineOffAndSilencesWatchdog() {
        var m = CallAudioOrder()
        _ = m.handle(.didActivate); _ = m.handle(.roomConnected)
        XCTAssertEqual(m.handle(.didDeactivate), [.setEngineAvailable(false)])
        XCTAssertEqual(m.handle(.watchdog(engineRunning: false)), [])
        // activated again (a second activation in the same call, e.g. after a phone interruption): the engine comes back
        XCTAssertTrue(m.handle(.didActivate).contains(.setEngineAvailable(true)))
    }

    func testCallEndedForgetsEverything() {
        var m = CallAudioOrder()
        _ = m.handle(.didActivate); _ = m.handle(.roomConnected); _ = m.handle(.micPublishFailed)
        _ = m.handle(.callEnded)
        XCTAssertFalse(m.activated); XCTAssertFalse(m.connected); XCTAssertFalse(m.micPending)
        XCTAssertEqual(m.handle(.answerAction), [.configureSession, .setEngineAvailable(false)])
    }

    /// The invariant: once activated, the only thing that holds the engine off is didDeactivate.
    func testNothingHoldsTheEngineOffAfterActivationExceptDeactivate() {
        let events: [CallAudioOrder.Event] = [.answerAction, .startAction, .roomConnected, .micPublishFailed, .micPublished,
                                              .watchdog(engineRunning: false), .watchdog(engineRunning: true)]
        for e in events {
            var m = CallAudioOrder(); _ = m.handle(.didActivate)
            XCTAssertFalse(m.handle(e).contains(.setEngineAvailable(false)), "\(e)")
        }
    }
}
