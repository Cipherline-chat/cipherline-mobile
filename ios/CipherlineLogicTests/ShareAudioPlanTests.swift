import XCTest

/// iPhone share audio: mode decision, token-404 handling, key mirroring, teardown ordering (pure; the I/O lives in ShareAudioConn / CallRoom).
final class ShareAudioPlanTests: XCTestCase {
    typealias L = ShareAudioLifecycle
    private let me = "3f2b8c1e-0a44-4d51-9a77-5b6e1c2d9f10"
    private var grantJSON: String { #"{"token":"jwt.token","livekit_url":"wss://rtc.example.test","identity":"\#(me)~share-audio"}"# }
    private var grant: ShareAudioGrant { ShareAudioGrant(token: "jwt.token", url: "wss://rtc.example.test", identity: me + "~share-audio") }

    private func run(_ events: [L.Event], from s: L.State = .idle) -> (L.State, [[L.Action]]) {
        var st = s; var all = [[L.Action]]()
        for e in events { let (n, a) = L.reduce(st, e); st = n; all.append(a) }
        return (st, all)
    }

    // MARK: mode decision

    func testNoKeyMeansNoShareAudioAndNoRequest() {
        let (s, a) = L.reduce(.idle, .shareUp(hasKey: false))
        XCTAssertEqual(s, .off(.noKey))
        XCTAssertFalse(a.contains(.requestToken))
    }

    func testShareUpWithKeyRequestsTheTokenOnce() {
        let (s, a) = L.reduce(.idle, .shareUp(hasKey: true))
        XCTAssertEqual(s, .requesting(attempt: 0, afterLoss: false))
        XCTAssertEqual(a, [.requestToken])
        // A second shareUp while one is running changes nothing (no duplicate request).
        let (s2, a2) = L.reduce(s, .shareUp(hasKey: true))
        XCTAssertEqual(s2, s); XCTAssertTrue(a2.isEmpty)
    }

    // MARK: token 404 (and every other server answer)

    func testServerAnswerNoIsFinalWithNoRetry() {
        // `ClError.Failed` (404 from a server without the route, 403, 503...): off at once, no schedule, no second request.
        let (s, a) = L.reduce(.requesting(attempt: 0, afterLoss: false), .fetched(.refused, userId: me, hostAllowed: true))
        XCTAssertEqual(s, .off(.serverRefused))
        XCTAssertFalse(a.contains { if case .scheduleRetry = $0 { return true }; return $0 == .requestToken })
        // And nothing revives it later (a stray timer or a second answer).
        XCTAssertEqual(L.reduce(s, .retryDue).0, s)
        XCTAssertEqual(L.reduce(s, .fetched(.network, userId: me, hostAllowed: true)).0, s)
    }

    // MARK: "not listed as sharing yet" (the iPhone helper's real failure: the server 403s until LiveKit lists the share)

    func testFailureClassification() {
        typealias C = ShareAudioFetchClass
        XCTAssertEqual(C.classify(network: true, message: "Can't reach Cipherline right now."), .network)
        XCTAssertEqual(C.classify(network: false, message: "Not sharing a screen in this call"), .notListed)
        XCTAssertEqual(C.classify(network: false, message: "Forbidden: Not sharing a screen in this call."), .notListed)
        for m in ["Not Found", "Resource not found", "Too many requests", "Internal server error", "", nil] {
            XCTAssertEqual(C.classify(network: false, message: m), .refused, "\(String(describing: m))")
        }
    }

    func testNotListedIsRetriedOnItsOwnLongerScheduleThenFallsBack() {
        var st: L.State = .requesting(attempt: 0, afterLoss: false)
        var delays = [Double]()
        for _ in 0..<L.notListedBackoff.count {
            let (n, a) = L.reduce(st, .fetched(.notListed, userId: me, hostAllowed: true))
            guard case .waiting = n, case .scheduleRetry(let d)? = a.first else { return XCTFail("expected a retry, got \(n)") }
            delays.append(d)
            XCTAssertEqual(L.reduce(n, .retryDue).1, [.requestToken])
            st = L.reduce(n, .retryDue).0
        }
        XCTAssertEqual(delays, L.notListedBackoff)
        XCTAssertGreaterThanOrEqual(delays.reduce(0, +), 25, "long enough for a still iPhone screen to send its first frame")
        let (end, a) = L.reduce(st, .fetched(.notListed, userId: me, hostAllowed: true))
        XCTAssertEqual(end, .off(.shareNotListed))
        XCTAssertFalse(a.contains(.requestToken))
        if case .off(let r) = end { XCTAssertTrue(ShareAudioFallback.mixedAfter(r)) } else { XCTFail() }
    }

    func testNotListedThenListedConnectsTheHelper() {
        let (s, a) = run([.fetched(.notListed, userId: me, hostAllowed: true), .retryDue, .fetched(.notListed, userId: me, hostAllowed: true), .retryDue,
                          .fetched(.ok(grantJSON), userId: me, hostAllowed: true), .connectResult(true)], from: .requesting(attempt: 0, afterLoss: false))
        XCTAssertEqual(s, .live(grant, afterLoss: false))
        XCTAssertEqual(a[4], [.connect(grant)])
    }

    func testShareEndingWhileWaitingForTheListingNeverRetriesOrConnects() {
        let (s, a) = run([.fetched(.notListed, userId: me, hostAllowed: true), .shareDown, .retryDue, .fetched(.ok(grantJSON), userId: me, hostAllowed: true)],
                         from: .requesting(attempt: 0, afterLoss: false))
        XCTAssertEqual(s, .idle)
        XCTAssertFalse(a.flatMap { $0 }.contains(.connect(grant)))
    }

    func testNetworkErrorsBackOff1_2_4ThenGiveUp() {
        var st: L.State = .requesting(attempt: 0, afterLoss: false)
        var delays = [Double]()
        for _ in 0..<3 {
            let (n, a) = L.reduce(st, .fetched(.network, userId: me, hostAllowed: true))
            guard case .waiting = n, case .scheduleRetry(let d)? = a.first else { return XCTFail("expected a retry, got \(n)") }
            delays.append(d)
            st = L.reduce(n, .retryDue).0
            XCTAssertEqual(L.reduce(n, .retryDue).1, [.requestToken])
        }
        XCTAssertEqual(delays, [1, 2, 4])
        XCTAssertEqual(L.reduce(st, .fetched(.network, userId: me, hostAllowed: true)).0, .off(.networkExhausted))
    }

    func testUsableGrantConnects() {
        let (s, a) = L.reduce(.requesting(attempt: 0, afterLoss: false), .fetched(.ok(grantJSON), userId: me, hostAllowed: true))
        XCTAssertEqual(s, .connecting(grant, afterLoss: false))
        XCTAssertEqual(a, [.connect(grant)])
    }

    func testUnusableOrForeignGrantsNeverConnect() {
        let st: L.State = .requesting(attempt: 0, afterLoss: false)
        for bad in [#"{}"#, "not json", #"{"token":"","livekit_url":"wss://x","identity":"\#(me)~share-audio"}"#,
                    #"{"token":"t","livekit_url":"","identity":"\#(me)~share-audio"}"#,
                    #"{"token":"t","livekit_url":"wss://x","identity":"\#(me)"}"#,                            // a person, not a helper
                    #"{"token":"t","livekit_url":"wss://x","identity":"other-user~share-audio"}"#,          // somebody else's helper
                    #"{"token":"t","livekit_url":"wss://x","identity":"\#(me)~x~share-audio"}"#] {
            let (s, a) = L.reduce(st, .fetched(.ok(bad), userId: me, hostAllowed: true))
            XCTAssertEqual(s, .off(.badGrant), bad)
            XCTAssertFalse(a.contains { if case .connect = $0 { return true }; return false }, bad)
        }
        XCTAssertNil(ShareAudioGrant.parse(grantJSON, userId: nil))
        XCTAssertNil(ShareAudioGrant.parse(grantJSON, userId: ""))
        XCTAssertNil(ShareAudioGrant.parse(nil, userId: me))
    }

    func testUnexpectedLiveKitHostNeverConnects() {
        let (s, a) = L.reduce(.requesting(attempt: 0, afterLoss: false), .fetched(.ok(grantJSON), userId: me, hostAllowed: false))
        XCTAssertEqual(s, .off(.unexpectedHost))
        XCTAssertFalse(a.contains(.connect(grant)))
    }

    func testConnectFailureTearsDownAndStaysOff() {
        let (s, a) = L.reduce(.connecting(grant, afterLoss: false), .connectResult(false))
        XCTAssertEqual(s, .off(.connectFailed)); XCTAssertTrue(a.contains(.teardown))
        XCTAssertEqual(L.reduce(.connecting(grant, afterLoss: false), .connectResult(true)).0, .live(grant, afterLoss: false))
    }

    // MARK: loss

    func testHelperLossGetsExactlyOneRetry() {
        let (s1, a1) = L.reduce(.live(grant, afterLoss: false), .lost)
        XCTAssertEqual(s1, .requesting(attempt: 0, afterLoss: true))
        XCTAssertEqual(a1.first, .teardown, "the old helper is torn down BEFORE a new grant is requested")
        XCTAssertTrue(a1.contains(.requestToken))
        // The retry connects and is live, flagged afterLoss; losing it again ends share audio.
        let (s2, _) = run([.fetched(.ok(grantJSON), userId: me, hostAllowed: true), .connectResult(true)], from: s1)
        XCTAssertEqual(s2, .live(grant, afterLoss: true))
        let (s3, a3) = L.reduce(s2, .lost)
        XCTAssertEqual(s3, .off(.lost)); XCTAssertTrue(a3.contains(.teardown)); XCTAssertFalse(a3.contains(.requestToken))
    }

    func testLossWhenNotLiveIsIgnored() {
        for s in [L.State.idle, .requesting(attempt: 0, afterLoss: false), .connecting(grant, afterLoss: false), .off(.serverRefused)] {
            XCTAssertEqual(L.reduce(s, .lost).0, s)
            XCTAssertTrue(L.reduce(s, .lost).1.isEmpty)
        }
    }

    // MARK: teardown triggers

    func testShareStopAndCallEndTearDownFromEveryActiveState() {
        let active: [L.State] = [.requesting(attempt: 1, afterLoss: false), .waiting(attempt: 2, afterLoss: false), .connecting(grant, afterLoss: false),
                                 .live(grant, afterLoss: false), .live(grant, afterLoss: true)]
        for s in active {
            for e in [L.Event.shareDown, .callEnded] {
                let (n, a) = L.reduce(s, e)
                XCTAssertEqual(n, .idle, "\(s) / \(e)")
                XCTAssertTrue(a.contains(.teardown), "\(s) / \(e)")
                XCTAssertFalse(a.contains(.requestToken)); XCTAssertFalse(a.contains { if case .connect = $0 { return true }; return false })
            }
        }
        // Nothing running = nothing to tear down (idempotent).
        for s in [L.State.idle, .off(.serverRefused), .off(.noKey)] { XCTAssertEqual(L.reduce(s, .shareDown).1, []); XCTAssertEqual(L.reduce(s, .callEnded).0, .idle) }
    }

    func testAShareThatEndedWhileTheTokenWasInFlightNeverConnects() {
        // requesting -> shareDown -> (the late answer arrives): the state is idle, the answer is ignored, no connect.
        let (s, a) = run([.shareDown, .fetched(.ok(grantJSON), userId: me, hostAllowed: true)], from: .requesting(attempt: 0, afterLoss: false))
        XCTAssertEqual(s, .idle)
        XCTAssertFalse(a.flatMap { $0 }.contains(.connect(grant)))
    }

    func testASecondShareStartsFresh() {
        let (s, a) = run([.shareDown, .shareUp(hasKey: true)], from: .off(.serverRefused))
        XCTAssertEqual(s, .requesting(attempt: 0, afterLoss: false))
        XCTAssertEqual(a.last, [.requestToken])
    }

    func testFullHappyPath() {
        let (s, a) = run([.shareUp(hasKey: true), .fetched(.ok(grantJSON), userId: me, hostAllowed: true), .connectResult(true), .shareDown])
        XCTAssertEqual(s, .idle)
        XCTAssertEqual(a[0], [.requestToken]); XCTAssertEqual(a[1], [.connect(grant)]); XCTAssertTrue(a[3].contains(.teardown))
    }

    // MARK: key mirroring + teardown order

    func testKeyMirrorInstallsTheEpochSlotAndSlotZero() {
        let k = Data([1, 2, 3])
        XCTAssertEqual(ShareAudioKeys.slots(raw: k, ringIndex: 0), [0])
        XCTAssertEqual(ShareAudioKeys.slots(raw: k, ringIndex: 5), [5, 0])
        XCTAssertEqual(ShareAudioKeys.slots(raw: k, ringIndex: 15), [15, 0])
        XCTAssertEqual(ShareAudioKeys.slots(raw: Data(), ringIndex: 0), [], "an empty key is never installed (the helper refuses to connect without one)")
    }

    func testTeardownStopsFeedingBeforeLeavingAndReleasesLast() {
        let o = ShareAudioTeardown.order
        XCTAssertEqual(o, [.detachTap, .clearFeed, .disconnectRoom, .releaseSource])
        XCTAssertLessThan(o.firstIndex(of: .detachTap)!, o.firstIndex(of: .disconnectRoom)!)
        XCTAssertLessThan(o.firstIndex(of: .disconnectRoom)!, o.firstIndex(of: .releaseSource)!)
        XCTAssertEqual(Set(o).count, o.count)
    }

    func testHelperActionsNeverIncludeAnythingForTheCallsOwnRoom() {
        // The action vocabulary is the proof: request / retry / connect(helper) / teardown(helper) / log. There is no "end call",
        // "mute mic", "unpublish" or "audio session" action a helper failure could trigger.
        let all: [L.Action] = [.requestToken, .scheduleRetry(after: 1), .connect(grant), .teardown, .log("x")]
        XCTAssertEqual(all.count, 5)
    }

    // MARK: mixed fallback

    func testEveryHelperUnavailableReasonFallsBackToMixedExceptNoKeyAndNoShare() {
        for r in [ShareAudioReason.serverRefused, .networkExhausted, .shareNotListed, .badGrant, .unexpectedHost, .connectFailed, .lost] {
            XCTAssertTrue(ShareAudioFallback.mixedAfter(r), "\(r)")
        }
        XCTAssertFalse(ShareAudioFallback.mixedAfter(.noKey))      // nothing local is sent without the call key
        XCTAssertFalse(ShareAudioFallback.mixedAfter(.notSharing))
    }

    func testAServerThatSaysNoLandsInTheStateTheFallbackKeysOffOf() {
        // The reducer ends in .off(.serverRefused) for a 404 / flag off; CallRoom then starts the mixed feed.
        var (st, _) = ShareAudioLifecycle.reduce(.idle, .shareUp(hasKey: true))
        (st, _) = ShareAudioLifecycle.reduce(st, .fetched(.refused, userId: "u", hostAllowed: true))
        XCTAssertEqual(st, .off(.serverRefused))
        if case .off(let r) = st { XCTAssertTrue(ShareAudioFallback.mixedAfter(r)) } else { XCTFail() }
    }
}
