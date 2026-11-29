import XCTest

/// ios-share-audio-2: the "Last screen share" record: lifecycle, the card's rows, the extension payload, and that nothing identifying is in it.
final class ShareDiagTests: XCTestCase {
    private var suite: UserDefaults!
    private var now = Date(timeIntervalSince1970: 1_800_000_000)
    private func make() -> ShareDiag {
        let d = ShareDiag(defaults: suite); d.clock = { [unowned self] in self.now }; return d
    }
    override func setUp() { suite = UserDefaults(suiteName: "cl.test.sharediag.\(UUID().uuidString)") }

    func testNothingIsRecordedOutsideAShare() {
        let d = make()
        d.update { $0.began += 1 }
        XCTAssertEqual(d.record.began, 0)
        XCTAssertEqual(d.record.rows(nowMs: 0).first?.value.contains("none yet"), true)
    }

    func testBeginUpdateEndAndTheGraceForTheHelpersFinalNumbers() {
        let d = make()
        d.begin(); XCTAssertTrue(d.isActive)
        d.update("interruption") { $0.began += 1; $0.reasons["otherApp", default: 0] += 1 }
        now.addTimeInterval(61)
        d.end()
        XCTAssertFalse(d.isActive); XCTAssertEqual(d.record.durationS, 61)
        now.addTimeInterval(5)
        d.update { $0.helperPackets = 900 }          // the helper is torn down just after the share ended
        XCTAssertEqual(d.record.helperPackets, 900)
        now.addTimeInterval(30)
        d.update { $0.helperPackets = 1 }            // too late: ignored
        XCTAssertEqual(d.record.helperPackets, 900)
    }

    func testTheLastShareSurvivesARestartAndIsNeverShownAsRunning() {
        let d = make()
        d.begin(); d.update { $0.extAudioIn = 42 }; now.addTimeInterval(10); d.end()
        let again = ShareDiag(defaults: suite)
        XCTAssertEqual(again.record.extAudioIn, 42); XCTAssertFalse(again.record.active)
        // Killed mid-share: the stored record says active, a new launch must not show "running".
        let k = make(); k.begin(); k.update { $0.began = 3 }
        let relaunch = ShareDiag(defaults: suite)
        XCTAssertFalse(relaunch.record.active)
    }

    func testANewShareReplacesTheOldRecordAndClearForgets() {
        let d = make()
        d.begin(); d.update { $0.began = 5 }; d.end()
        d.begin(); XCTAssertEqual(d.record.began, 0)
        d.clear(); XCTAssertEqual(d.record.startedAtMs, 0)
    }

    func testTimelineIsCappedAndStamped() {
        let d = make(); d.begin()
        for i in 0..<100 { now.addTimeInterval(1); d.update("event \(i)") { _ in } }
        XCTAssertEqual(d.record.timeline.count, ShareDiagRecord.timelineCap)
        XCTAssertTrue(d.record.timeline.last!.hasPrefix("+100s "))
    }

    func testExtensionNumbersLandInTheRecord() {
        let d = make(); d.begin()
        var x = ShareExtStats()
        x.audioIn = 1200; x.audioForwarded = 1190; x.audioSkipped = 4; x.audioDropped = 2; x.audioFailed = 4; x.audioWanted = true
        x.audioRate = 44_100; x.audioChannels = 2; x.audioBits = 16; x.audioFlags = 14; x.peakMB = 31; x.framesIn = 900; x.framesSent = 400
        d.applyExtension(x)
        let r = d.record
        XCTAssertTrue(r.extSeen); XCTAssertEqual(r.extAudioIn, 1200); XCTAssertEqual(r.extForwarded, 1190); XCTAssertTrue(r.extAsked)
        let text = r.report(nowMs: Int64(now.timeIntervalSince1970 * 1000))
        XCTAssertTrue(text.contains("received 1200, forwarded 1190, not asked for 4, dropped 2, failed 4"))
        XCTAssertTrue(text.contains("44100 Hz, 2 ch, 16-bit int, big-endian"))
        XCTAssertTrue(text.contains("peak 31 MB of 50"))
    }

    func testOldExtensionPayloadWithoutAudioFieldsStillDecodes() throws {
        let old = #"{"framesIn":10,"framesSent":9,"droppedPace":1,"droppedError":0,"w":1280,"h":720,"peakMB":22,"preset":"smooth","atMs":123}"#
        let x = try JSONDecoder().decode(ShareExtStats.self, from: Data(old.utf8))
        XCTAssertEqual(x.framesIn, 10); XCTAssertEqual(x.audioIn, 0); XCTAssertFalse(x.audioWanted)
        let round = try JSONDecoder().decode(ShareExtStats.self, from: JSONEncoder().encode(x))
        XCTAssertEqual(round, x)
    }

    func testModeMapCoversEveryLifecycleState() {
        let g = ShareAudioGrant(token: "t", url: "u", identity: "i")
        typealias M = ShareDiagMap
        XCTAssertEqual(M.describe(.live(g, afterLoss: false), mixedActive: false).mode, "helper")
        XCTAssertEqual(M.describe(.requesting(attempt: 0, afterLoss: false), mixedActive: false).helper, "connecting")
        XCTAssertEqual(M.describe(.connecting(g, afterLoss: false), mixedActive: false).helper, "connecting")
        XCTAssertEqual(M.describe(.off(.serverRefused), mixedActive: true).mode, "mixed")
        XCTAssertEqual(M.describe(.off(.serverRefused), mixedActive: false).mode, "off")
        XCTAssertEqual(M.describe(.off(.noKey), mixedActive: false).reason, "no call key yet")
        for r in [ShareAudioReason.noKey, .notSharing, .serverRefused, .networkExhausted, .shareNotListed, .badGrant, .unexpectedHost, .connectFailed, .lost] {
            XCTAssertFalse(M.reasonWords(r).isEmpty)
        }
    }

    func testTheReportCarriesNoIdentifyingText() {
        var r = ShareDiagRecord(); r.startedAtMs = 1; r.mode = "helper"; r.modeReason = "helper connection"; r.helperState = "live"
        r.helperPublished = true; r.helperE2ee = true; r.reasons = ["otherApp": 2]; r.routeChanges = ["oldDevice": 1]
        let text = r.report(nowMs: 1_000_000)
        for forbidden in ["http", "wss:", "ws:", "@", "token", "eyJ", "-0000-"] { XCTAssertFalse(text.lowercased().contains(forbidden), forbidden) }
    }

    func testAudioLayoutWords() {
        XCTAssertEqual(ShareDiagRecord.layout(rate: 0, channels: 0, bits: 0, flags: 0), "none seen")
        XCTAssertEqual(ShareDiagRecord.layout(rate: 48_000, channels: 1, bits: 32, flags: 1 | 32), "48000 Hz, 1 ch, 32-bit float, little-endian, planar")
    }

    func testAgoWords() {
        let n: Int64 = 10_000_000
        XCTAssertEqual(ShareDiagRecord.ago(0, now: n), "never")
        XCTAssertEqual(ShareDiagRecord.ago(n - 30_000, now: n), "just now")
        XCTAssertEqual(ShareDiagRecord.ago(n - 600_000, now: n), "10 min ago")
        XCTAssertEqual(ShareDiagRecord.ago(n - 7_200_000, now: n), "2 h ago")
    }
}
