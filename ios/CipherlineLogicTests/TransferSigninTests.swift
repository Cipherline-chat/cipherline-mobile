import XCTest

/// transfer-signin: the sign-in history offer starts the LAN transfer; the server-relayed history sync and the CL_NEAR_TRANSFER flag are gone.
final class TransferSigninTests: XCTestCase {
    private var iosRoot: URL { URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent() }

    func testThePickerWithdrawsAWaitingRequestButNeverATransferThatBegan() {
        for p in ["awaiting_approval", "proving_lan", "negotiating", "approving"] { XCTAssertTrue(ownAskPending(phase: p), p) }
        for p in ["transferring", "transfer_paused", "done"] { XCTAssertFalse(ownAskPending(phase: p), p); XCTAssertTrue(ownTransferBegun(phase: p), p) }
        for p in ["awaiting_approval", "proving_lan", "refused", "failed", "expired", "idle"] { XCTAssertFalse(ownTransferBegun(phase: p), p) }
    }

    func testEveryEndOfTheRequestHasItsOwnWordsAndTheTimeoutSaysToUpdateAnOldDevice() {
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "no_proximity", failure: nil), .noNetwork)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "denied", failure: nil), .declined)
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: "timeout"), .timedOut)
        XCTAssertFalse(NS.fDeclinedTitle.contains("Wi"))
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: "peer_aborted"), .stopped)
        XCTAssertTrue(NS.fNoanswerBody.contains("latest version") && NS.fWaitSlow.contains("update it"))
        XCTAssertTrue(NS.sNet.contains("same Wi") && NS.fPickNet.contains("same Wi"))
    }

    func testATransferThatBrokeAfterItBeganSaysWhyOnTheBanner() {
        XCTAssertEqual(receiveEnd(failure: "storage"), .noSpace); XCTAssertEqual(receiveEnd(failure: nil), .lost)
        XCTAssertEqual(bannerFor(role: "own_receiver", phase: "failed", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, hadTransfer: true), .receiveFailed)
        XCTAssertNil(bannerFor(role: "own_receiver", phase: "failed", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, hadTransfer: false))
        XCTAssertEqual(bannerFor(role: "own_receiver", phase: "failed", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: true, doneDismissed: false, onlyDismissed: false, hadTransfer: true), .partial)
    }

    func testLastActiveReadsAsADay() {
        var cal = Calendar(identifier: .gregorian); cal.timeZone = TimeZone(identifier: "UTC")!
        let f = DateFormatter(); f.calendar = cal; f.timeZone = cal.timeZone; f.dateFormat = "yyyy-MM-dd"
        let today = f.date(from: "2026-11-24")!
        XCTAssertEqual(lastActiveText("2026-11-24", today: today, calendar: cal), "today")
        XCTAssertEqual(lastActiveText("2026-11-23T22:10:00.000Z", today: today, calendar: cal), "yesterday")
        XCTAssertEqual(lastActiveText("2026-11-02", today: today, calendar: cal), "Nov 2")
        XCTAssertEqual(lastActiveText("2025-12-30", today: today, calendar: cal), "Dec 30, 2025")
        XCTAssertEqual(lastActiveText(nil, today: today, calendar: cal), "a while ago")
    }

    func testTheDoneLineCountsChatsWithTheRightPlural() {
        XCTAssertEqual(doneLine(messages: 58, chats: 1, device: "cl"), "58 messages in 1 chat from cl. They’re in your chat list now.")   // found live: "1 chats"
        XCTAssertEqual(doneLine(messages: 1, chats: nil, device: "cl"), "1 message from cl.")
    }

    /// xfer-bg: the asking phone keeps its background time from the moment it asks (the person leaves to read an authenticator code for the computer's
    /// gate); the holding phone from the moment its person approved; an end screen or no session never holds it.
    func testBackgroundTimeFromTheRequestThroughTheProofAndTheTransfer() {
        XCTAssertTrue(keepsTransferAlive(role: "own_receiver", phase: "transferring"))
        XCTAssertTrue(keepsTransferAlive(role: "own_receiver", phase: "awaiting_approval"), "waiting for the computer's answer")
        for p in ["peer_connected", "negotiating", "proving_lan", "proof_verified"] {
            XCTAssertTrue(keepsTransferAlive(role: "own_receiver", phase: p), p)
            XCTAssertTrue(keepsTransferAlive(role: "own_sender", phase: p), p)
        }
        XCTAssertFalse(keepsTransferAlive(role: "own_sender", phase: "awaiting_approval"), "the holder's sheet is on screen")
        for p in ["done", "failed", "refused", "expired", "cancelled", "idle"] { XCTAssertFalse(keepsTransferAlive(role: "own_receiver", phase: p), p) }
        XCTAssertFalse(keepsTransferAlive(role: "new_device", phase: "awaiting_approval"), "sign-in: not this rule")
        XCTAssertFalse(keepsTransferAlive(role: "none", phase: "transferring"))
    }

    /// xfer-bg: a request the app was closed in is reported once at the next start (core failure `interrupted`) with its own words.
    func testAnInterruptedRequestGetsTheReceiveFailedBannerWithItsOwnWords() {
        XCTAssertEqual(receiveEnd(failure: "interrupted"), .interrupted)
        XCTAssertEqual(bannerFor(role: "own_receiver", phase: "failed", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, hadTransfer: false, failure: "interrupted"), .receiveFailed)
        XCTAssertNil(bannerFor(role: "own_receiver", phase: "failed", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, hadTransfer: false, failure: "timeout"), "a failed request before any byte stays on the picker's end screen")
        XCTAssertNil(bannerFor(role: "own_receiver", phase: "failed", reconnecting: false, pageOpen: true, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, hadTransfer: false, failure: "interrupted"))
        XCTAssertTrue(NS.interruptedS.contains("{device}"))
    }

    /// No app source can reach the retired flow, and the local-network purpose string is declared in every build.
    func testNoSourceReachesTheRetiredHistorySyncAndTheLocalNetworkKeyIsAlwaysDeclared() throws {
        let retired = ["requestHistory(", "respondHistoryRequest", "pendingHistoryRequests", "historyStatus(", "historySources(", "cancelHistoryRequest",
                       ".historyRequested", "HistoryRequestFfi", "claimTransfer", "TransferScanView", "TransferDataCard", "HistorySyncSheet", "transferEnabled", "CLNearTransfer"]
        let app = iosRoot.appendingPathComponent("Cipherline")
        guard let walker = FileManager.default.enumerator(at: app, includingPropertiesForKeys: nil) else { return XCTFail("no sources at \(app.path)") }
        var files = 0, hits: [String] = []
        for case let f as URL in walker where f.pathExtension == "swift" {
            files += 1
            let t = try String(contentsOf: f, encoding: .utf8)
            for r in retired where t.contains(r) { hits.append("\(f.lastPathComponent): \(r)") }
        }
        XCTAssertGreaterThan(files, 100)
        XCTAssertEqual(hits, [])
        let plist = try String(contentsOf: app.appendingPathComponent("Info.plist"), encoding: .utf8)
        XCTAssertTrue(plist.contains("<key>NSLocalNetworkUsageDescription</key>"))
        XCTAssertFalse(plist.contains("#if"), "the local-network key must not depend on a build flag")
        let yml = try String(contentsOf: iosRoot.appendingPathComponent("project.yml"), encoding: .utf8)
        XCTAssertFalse(yml.contains("CL_NEAR_TRANSFER:"))
    }
}
