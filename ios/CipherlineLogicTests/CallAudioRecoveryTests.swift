import XCTest

/// ios-share-audio-2: the session options a call wants per state, and the interruption / reset / route recovery state machine (pure).
final class CallAudioRecoveryTests: XCTestCase {
    typealias R = CallAudioRecovery
    private let healthy = R.Health(engineExpected: true, engineRunning: true, categoryOk: true)
    private let stopped = R.Health(engineExpected: true, engineRunning: false, categoryOk: true)

    private func run(_ events: [R.Event], from s: R.State = R.State()) -> (R.State, [[R.Action]]) {
        var st = s; var all = [[R.Action]]()
        for e in events { let (n, a) = R.reduce(st, e); st = n; all.append(a) }
        return (st, all)
    }
    private func has(_ a: [R.Action], _ x: R.Action) -> Bool { a.contains(x) }

    // MARK: session options per state

    func testMixOnlyWhileSharingOrAfterAnOtherAppInterruption() {
        XCTAssertFalse(CallSessionPolicy.mixWanted(sharing: false, interruptedByOtherApp: false))
        XCTAssertTrue(CallSessionPolicy.mixWanted(sharing: true, interruptedByOtherApp: false))
        XCTAssertTrue(CallSessionPolicy.mixWanted(sharing: false, interruptedByOtherApp: true))
        XCTAssertTrue(CallSessionPolicy.mixWanted(sharing: true, interruptedByOtherApp: true))
        // The escape hatch (dev.ios_share_mix = off): sharing alone no longer mixes; an interruption still does.
        XCTAssertFalse(CallSessionPolicy.mixWanted(sharing: true, interruptedByOtherApp: false, proactive: false))
        XCTAssertTrue(CallSessionPolicy.mixWanted(sharing: true, interruptedByOtherApp: true, proactive: false))
    }

    func testDuckingIsMinimalWhileMixingAndUntouchedOtherwise() {
        XCTAssertEqual(CallDuckingPolicy.spec(mix: true), .init(advancedDucking: false, level: .min))
        XCTAssertNil(CallDuckingPolicy.spec(mix: false))
    }

    func testSpecKeepsBluetoothAndFollowsTheRouteMode() {
        let v = CallSessionPolicy.spec(mode: .voiceChat, mixWithOthers: false)
        XCTAssertEqual(v, .init(allowBluetooth: true, allowBluetoothA2DP: true, defaultToSpeaker: false, mixWithOthers: false))
        let l = CallSessionPolicy.spec(mode: .videoChat, mixWithOthers: true)
        XCTAssertEqual(l, .init(allowBluetooth: true, allowBluetoothA2DP: true, defaultToSpeaker: true, mixWithOthers: true))
        XCTAssertTrue(CallSessionPolicy.spec(mode: .default, mixWithOthers: false).defaultToSpeaker)
    }

    func testInterruptReasonRawValues() {
        XCTAssertEqual(R.InterruptReason.from(raw: 0), .otherApp)
        XCTAssertEqual(R.InterruptReason.from(raw: 1), .appSuspended)
        XCTAssertEqual(R.InterruptReason.from(raw: 2), .micMuted)
        XCTAssertEqual(R.InterruptReason.from(raw: 4), .routeDisconnected)
        XCTAssertEqual(R.InterruptReason.from(raw: nil), .unknown)
        XCTAssertEqual(R.InterruptReason.from(raw: 99), .unknown)
        XCTAssertTrue(R.InterruptReason.otherApp.mixHelps)
        XCTAssertFalse(R.InterruptReason.micMuted.mixHelps)
        XCTAssertFalse(R.InterruptReason.routeDisconnected.mixHelps)
    }

    // MARK: share start / stop

    func testShareStartTurnsMixOnAndChecksTheEngineAfterwards() {
        let (s, a) = R.reduce(R.State(), .sharingChanged(true))
        XCTAssertTrue(s.sharing); XCTAssertTrue(s.mix)
        XCTAssertTrue(has(a, .setMix(true))); XCTAssertTrue(has(a, .scheduleCheck(afterMs: 1500)))
    }

    func testShareStopTurnsMixOffUnlessAnInterruptionMadeItSticky() {
        let (s1, a1) = run([.sharingChanged(true), .sharingChanged(false)])
        XCTAssertFalse(s1.mix); XCTAssertTrue(has(a1[1], .setMix(false)))
        var sticky = R.State(); sticky.stickyMix = true
        let (s2, a2) = run([.sharingChanged(true), .sharingChanged(false)], from: sticky)
        XCTAssertTrue(s2.mix)
        XCTAssertFalse(a2[1].contains { if case .setMix = $0 { return true } else { return false } }, "mix did not change, nothing to apply")
    }

    func testProactiveOffMeansShareStartDoesNothingToTheSession() {
        var st = R.State(); st.proactiveMix = false
        let (s, a) = R.reduce(st, .sharingChanged(true))
        XCTAssertFalse(s.mix)
        XCTAssertFalse(a.contains { if case .setMix = $0 { return true } else { return false } })
    }

    // MARK: interruptions

    func testInterruptionByAnotherAppMixesImmediatelyAndStaysMixed() {
        let (s, a) = R.reduce(R.State(), .interruptionBegan(.otherApp))
        XCTAssertTrue(s.interrupted); XCTAssertTrue(s.stickyMix); XCTAssertTrue(s.recovering)
        XCTAssertTrue(has(a, .setMix(true)))
        XCTAssertTrue(has(a, .scheduleCheck(afterMs: R.neverEndedMs)), "an interruption whose end never arrives is retried anyway")
    }

    func testMicMutedInterruptionDoesNotTurnMixingOn() {
        let (s, a) = R.reduce(R.State(), .interruptionBegan(.micMuted))
        XCTAssertFalse(s.stickyMix); XCTAssertFalse(s.mix)
        XCTAssertFalse(has(a, .setMix(true)))
    }

    func testInterruptionEndedRecoversWhetherOrNotIOSSaysResume() {
        for resume in [true, false] {
            let (s, a) = R.reduce(R.State(), .interruptionEnded(shouldResume: resume))
            XCTAssertFalse(s.interrupted)
            for x in [R.Action.reconfigureSession, .activateSession, .reapplyRoute] { XCTAssertTrue(has(a, x), "resume=\(resume) \(x)") }
            XCTAssertFalse(has(a, .cycleEngine), "attempt 1 does not touch the engine")
            XCTAssertTrue(has(a, .scheduleCheck(afterMs: R.checkDelaysMs[0])), "and it is verified")
        }
    }

    func testStoppedEngineEscalatesThenGivesUp() {
        var (s, _) = R.reduce(R.State(), .interruptionEnded(shouldResume: true)) // attempt 1 done
        var cycled = false, mic = false, delays = [Int]()
        for _ in 0..<R.maxAttempts {
            let (n, a) = R.reduce(s, .checked(stopped)); s = n
            if has(a, .cycleEngine) { cycled = true }
            if has(a, .republishMic) { mic = true }
            for case .scheduleCheck(let ms) in a { delays.append(ms) }
        }
        XCTAssertTrue(cycled); XCTAssertTrue(mic)
        XCTAssertFalse(s.recovering, "gave up")
        XCTAssertEqual(s.failures, 1)
        XCTAssertEqual(delays, [1500, 3000, 6000, 10_000], "growing back-off between attempts")
        // Once given up, a later explicit event starts a fresh episode (the watchdog adds a 30 s cooldown on top).
        let (again, _) = R.reduce(s, .interruptionEnded(shouldResume: true))
        XCTAssertTrue(again.recovering); XCTAssertEqual(again.failures, 1)
    }

    func testHealthyCheckEndsTheEpisodeAndCountsTheRecovery() {
        var (s, _) = R.reduce(R.State(), .interruptionEnded(shouldResume: true))
        (s, _) = R.reduce(s, .checked(healthy))
        XCTAssertFalse(s.recovering); XCTAssertEqual(s.recoveries, 1); XCTAssertEqual(s.failures, 0)
        // A healthy check outside an episode does nothing at all.
        let (s2, a2) = R.reduce(R.State(), .checked(healthy))
        XCTAssertEqual(s2, R.State()); XCTAssertTrue(a2.isEmpty)
    }

    func testRecoveryAfterAnUnhealthyCheckThenHealthy() {
        let (s, _) = run([.interruptionBegan(.otherApp), .interruptionEnded(shouldResume: false), .checked(stopped), .checked(healthy)])
        XCTAssertEqual(s.recoveries, 1); XCTAssertFalse(s.recovering); XCTAssertTrue(s.stickyMix)
        XCTAssertEqual(s.began, 1); XCTAssertEqual(s.endedCount, 1)
    }

    func testAnEngineNobodyNeedsIsNotRestarted() {
        // Listen-only and alone: the engine may legitimately be off. No cycling, the episode just ends.
        let idle = R.Health(engineExpected: false, engineRunning: false, categoryOk: false)
        XCTAssertTrue(idle.healthy)
        let (s, a) = R.reduce(R.State(), .checked(idle))
        XCTAssertEqual(s, R.State()); XCTAssertTrue(a.isEmpty)
    }

    func testStoppedEngineOutsideAnEpisodeStartsOneFromTheWatchdog() {
        let (s, a) = R.reduce(R.State(), .checked(stopped))
        XCTAssertTrue(s.recovering); XCTAssertEqual(s.attempt, 1)
        XCTAssertTrue(has(a, .reconfigureSession)); XCTAssertTrue(has(a, .activateSession))
    }

    // MARK: media services + routes

    func testMediaServicesResetRebuildsEverything() {
        let (s1, a1) = R.reduce(R.State(), .mediaServicesLost)
        XCTAssertEqual(s1.lost, 1); XCTAssertTrue(has(a1, .scheduleCheck(afterMs: 5000)))
        let (s2, a2) = R.reduce(s1, .mediaServicesReset)
        XCTAssertEqual(s2.resets, 1)
        for x in [R.Action.reconfigureSession, .activateSession, .cycleEngine, .republishMic, .reapplyRoute] { XCTAssertTrue(has(a2, x), "\(x)") }
    }

    func testRouteChangeSchedulesAQuietCheckOnlyForDeviceChanges() {
        for why in [R.RouteReason.newDevice, .oldDevice, .configChange, .wakeFromSleep] {
            let (_, a) = R.reduce(R.State(), .routeChanged(why))
            XCTAssertEqual(a, [.scheduleCheck(afterMs: 1500)], "\(why)")
        }
        for why in [R.RouteReason.override, .categoryChange, .other] {
            let (_, a) = R.reduce(R.State(), .routeChanged(why))
            XCTAssertTrue(a.isEmpty, "\(why): our own route work must not trigger recovery")
        }
        var busy = R.State(); busy.recovering = true
        XCTAssertTrue(R.reduce(busy, .routeChanged(.oldDevice)).1.isEmpty, "no second schedule inside an episode")
    }

    // MARK: call end

    func testCallEndSwitchesMixOffAndIgnoresEverythingAfter() {
        let (s, a) = run([.sharingChanged(true), .interruptionBegan(.otherApp), .callEnded, .interruptionEnded(shouldResume: true), .checked(stopped)])
        XCTAssertTrue(s.ended); XCTAssertFalse(s.recovering)
        XCTAssertTrue(has(a[2], .setMix(false)))
        XCTAssertTrue(a[3].isEmpty); XCTAssertTrue(a[4].isEmpty)
    }
}
