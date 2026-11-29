import CoreBluetooth
import XCTest

/// Proximity sign-in's pure decisions (Near/NearLogic.swift, Foundation only). Twin of android NearLogicTest.
final class NearLogicTests: XCTestCase {
    // The core's test vector: AES-128(k = 00..0f, r = 10..1b || "CLN1"), computed independently with python `cryptography` and by the Android test.
    let vectorText = "6f7eadb4-7881-fa09-e4fc-2a9925298744"
    let vectorBytes: [UInt8] = [0x6f, 0x7e, 0xad, 0xb4, 0x78, 0x81, 0xfa, 0x09, 0xe4, 0xfc, 0x2a, 0x99, 0x25, 0x29, 0x87, 0x44]

    // MARK: UUID byte order (core 16 bytes <-> CBUUID)

    func testCoreTextToBytesAndBack() {
        XCTAssertEqual(uuidBytes(fromCoreText: vectorText), vectorBytes)
        XCTAssertEqual(coreUuidText(bytes: vectorBytes), vectorText)
        XCTAssertNil(uuidBytes(fromCoreText: "6F7EADB478817FA09E4FC2A9925298744"))       // no dashes
        XCTAssertNil(uuidBytes(fromCoreText: "6f7eadb4-7881-fa09-e4fc-2a99252987zz"))     // not hex
        XCTAssertNil(coreUuidText(bytes: Array(vectorBytes.dropLast())))
    }

    func testCBUUIDCarriesTheSameBigEndianBytes() {
        let fromText = CBUUID(string: vectorText)
        XCTAssertEqual([UInt8](fromText.data), vectorBytes, "CBUUID(string:) must hold the core's bytes in the core's order")
        let fromBytes = CBUUID(data: Data(vectorBytes))
        XCTAssertEqual(fromBytes.uuidString.lowercased(), vectorText)
        XCTAssertEqual(scannedCoreText(rawBytes: [UInt8](fromBytes.data)), vectorText, "what the scanner hands the core is the text the advertiser was given")
        // Foundation's UUID stores the same canonical order.
        let u = UUID(uuidString: vectorText)!.uuid
        XCTAssertEqual([u.0, u.1, u.2, u.3, u.4, u.5, u.6, u.7, u.8, u.9, u.10, u.11, u.12, u.13, u.14, u.15], vectorBytes)
    }

    func testShortAndBaseExpandedUUIDsAreNeverOurs() {
        // Keep each CBUUID alive while its bytes are read (a temporary's `data` can dangle once the CBUUID is released).
        let short = CBUUID(string: "180F")
        XCTAssertEqual([UInt8](short.data).count, 2)
        XCTAssertNil(scannedCoreText(rawBytes: [UInt8](short.data)))                                  // 16-bit
        let expanded = CBUUID(string: "0000180F-0000-1000-8000-00805F9B34FB")
        XCTAssertEqual([UInt8](expanded.data).count, 16)
        XCTAssertNil(scannedCoreText(rawBytes: [UInt8](expanded.data)))                               // 128-bit spelling of a 16-bit one
        XCTAssertTrue(isBaseExpanded("0000180f-0000-1000-8000-00805f9b34fb"))
        XCTAssertFalse(isBaseExpanded(vectorText))
        XCTAssertNil(scannedCoreText(rawBytes: [1, 2, 3, 4]))
    }

    // MARK: on-link interfaces

    func testOnLinkInterfaceNames() {
        for ok in ["en0", "en1", "en5", "bridge100"] { XCTAssertTrue(isOnLinkInterfaceName(ok), ok) }
        for bad in ["pdp_ip0", "pdp_ip3", "utun0", "utun4", "ipsec0", "ppp0", "awdl0", "llw0", "lo0", "ap1", "gif0", "stf0", "anpi0", "XHC20", "vmenet0", ""] {
            XCTAssertFalse(isOnLinkInterfaceName(bad), bad)
        }
    }

    func testInterfaceMustBeUpRunningAndNotLoopback() {
        let wifi: Set<String> = ["en0"]
        XCTAssertTrue(shouldOfferInterface(name: "en0", isUp: true, isRunning: true, isLoopback: false, wifiOrWiredNames: wifi))
        XCTAssertFalse(shouldOfferInterface(name: "en0", isUp: false, isRunning: true, isLoopback: false, wifiOrWiredNames: wifi))
        XCTAssertFalse(shouldOfferInterface(name: "en0", isUp: true, isRunning: false, isLoopback: false, wifiOrWiredNames: wifi))
        XCTAssertFalse(shouldOfferInterface(name: "en0", isUp: true, isRunning: true, isLoopback: true, wifiOrWiredNames: wifi))
        XCTAssertFalse(shouldOfferInterface(name: "pdp_ip0", isUp: true, isRunning: true, isLoopback: false, wifiOrWiredNames: wifi))
        // F3: the system's path says which interface is Wi-Fi / wired; anything else is never offered, and an unknown path offers nothing
        XCTAssertFalse(shouldOfferInterface(name: "en0", isUp: true, isRunning: true, isLoopback: false, wifiOrWiredNames: nil), "path not known yet: fail closed")
        XCTAssertFalse(shouldOfferInterface(name: "en0", isUp: true, isRunning: true, isLoopback: false, wifiOrWiredNames: ["en1"]), "en0 is not Wi-Fi / wired on this path")
        XCTAssertFalse(shouldOfferInterface(name: "bridge100", isUp: true, isRunning: true, isLoopback: false, wifiOrWiredNames: ["en0"]), "a hotspot bridge is not on the list")
        XCTAssertFalse(shouldOfferInterface(name: "utun3", isUp: true, isRunning: true, isLoopback: false, wifiOrWiredNames: ["utun3"]), "a VPN tunnel stays denied by name even if a path lists it")
    }

    func testPrefixLength() {
        XCTAssertEqual(prefixLength(ofMask: [255, 255, 255, 0]), 24)
        XCTAssertEqual(prefixLength(ofMask: [255, 255, 0, 0]), 16)
        XCTAssertEqual(prefixLength(ofMask: [255, 255, 255, 255]), 32)
        XCTAssertEqual(prefixLength(ofMask: [0, 0, 0, 0]), 0)
        XCTAssertEqual(prefixLength(ofMask: [255, 255, 255, 128]), 25)
        XCTAssertEqual(prefixLength(ofMask: [UInt8](repeating: 255, count: 8) + [UInt8](repeating: 0, count: 8)), 64)
        XCTAssertNil(prefixLength(ofMask: [255, 0, 255, 0]), "a non-contiguous mask is not a prefix")
    }

    // MARK: permission decision table

    func testAdapterDecisionTable() {
        // no radio first (the simulator), then the person's refusal, then still deciding, then off, then usable
        XCTAssertEqual(decideAdapter(auth: .notDetermined, state: .unsupported), .unsupported)
        XCTAssertEqual(decideAdapter(auth: .allowedAlways, state: .unsupported), .unsupported)
        XCTAssertEqual(decideAdapter(auth: .denied, state: .poweredOn), .denied)
        XCTAssertEqual(decideAdapter(auth: .restricted, state: .poweredOn), .denied)
        XCTAssertEqual(decideAdapter(auth: .allowedAlways, state: .unauthorized), .denied)
        XCTAssertEqual(decideAdapter(auth: .denied, state: .poweredOff), .denied, "denied is reported before off: the app could not turn it on anyway")
        XCTAssertEqual(decideAdapter(auth: .notDetermined, state: .unknown), .unknown)
        XCTAssertEqual(decideAdapter(auth: .notDetermined, state: .poweredOn), .unknown, "the prompt is still up")
        XCTAssertEqual(decideAdapter(auth: .allowedAlways, state: .unknown), .unknown)
        XCTAssertEqual(decideAdapter(auth: .allowedAlways, state: .resetting), .unknown)
        XCTAssertEqual(decideAdapter(auth: .allowedAlways, state: .poweredOff), .off)
        XCTAssertEqual(decideAdapter(auth: .allowedAlways, state: .poweredOn), .usable)
    }

    func testBluetoothIsAskedOnlyBeforeTheFirstAnswer() {
        XCTAssertTrue(needsBluetoothAsk(auth: .notDetermined))
        for a in [NearBleAuth.allowedAlways, .denied, .restricted] { XCTAssertFalse(needsBluetoothAsk(auth: a)) }
    }

    func testCameraCard() {
        XCTAssertEqual(cameraCard(.notDetermined), .allowCard)
        XCTAssertEqual(cameraCard(.authorized), .scanner)
        XCTAssertEqual(cameraCard(.denied), .off)
        XCTAssertEqual(cameraCard(.restricted), .off)
    }

    func testGateDecision() {
        XCTAssertEqual(decideGate(systemAvailable: true, domainChanged: false, appPinOn: false), .system)
        XCTAssertEqual(decideGate(systemAvailable: true, domainChanged: false, appPinOn: true), .system)
        XCTAssertEqual(decideGate(systemAvailable: true, domainChanged: true, appPinOn: true), .appPin, "a changed enrolment is not trusted when the app PIN can stand in")
        XCTAssertEqual(decideGate(systemAvailable: true, domainChanged: true, appPinOn: false), .system)
        XCTAssertEqual(decideGate(systemAvailable: false, domainChanged: false, appPinOn: true), .appPin)
        XCTAssertEqual(decideGate(systemAvailable: false, domainChanged: false, appPinOn: false), .none, "no gate = the approve buttons stay disabled")
        XCTAssertEqual(decideGate(systemAvailable: false, domainChanged: true, appPinOn: false), .none)
    }

    // MARK: state -> screen

    func testEveryCorePhaseMapsToAScreen() {
        let expected: [String: NearScreen] = [
            "idle": .none, "creating_session": .preparing, "showing_code": .showCode, "scanning": .scanning, "peer_connected": .checking, "negotiating": .checking,
            "proving_ble": .checking, "proving_lan": .checking, "proof_verified": .checking, "awaiting_approval": .awaitApproval, "approving": .approving, "approved": .approved,
            "transferring": .transferring, "transfer_paused": .paused, "done": .done, "refused": .refused, "expired": .expired, "cancelled": .cancelled, "failed": .failed,
        ]
        for (phase, screen) in expected { XCTAssertEqual(screenFor(phase: phase), screen, phase) }
        XCTAssertEqual(screenFor(phase: "something_new"), .none)
    }

    func testLivePhases() {
        for p in ["creating_session", "showing_code", "scanning", "peer_connected", "proving_ble", "awaiting_approval", "approving", "approved", "transferring", "transfer_paused"] { XCTAssertTrue(isLive(phase: p), p) }
        for p in ["idle", "done", "refused", "expired", "cancelled", "failed", "unknown"] { XCTAssertFalse(isLive(phase: p), p) }
    }

    func testBannerPriority() {
        func b(_ role: String, _ phase: String, reco: Bool = false, page: Bool = false, noHist: Bool? = nil, partial: Bool = false, dd: Bool = false, od: Bool = false) -> NearBannerKind? {
            bannerFor(role: role, phase: phase, reconnecting: reco, pageOpen: page, doneNoHistory: noHist, hasPartial: partial, doneDismissed: dd, onlyDismissed: od)
        }
        XCTAssertEqual(b("approver", "proving_lan"), .incoming)
        XCTAssertEqual(b("approver", "awaiting_approval"), .incoming)
        XCTAssertNil(b("approver", "awaiting_approval", page: true), "the Add a device page is already showing it")
        XCTAssertNil(b("new_device", "proving_ble"))
        XCTAssertEqual(b("new_device", "transferring"), .transferring)
        XCTAssertEqual(b("new_device", "transferring", reco: true), .reconnecting)
        XCTAssertEqual(b("new_device", "transfer_paused"), .reconnecting)
        XCTAssertEqual(b("new_device", "done", noHist: true), .only)
        XCTAssertNil(b("new_device", "done", noHist: true, od: true))
        XCTAssertEqual(b("new_device", "done", noHist: false), .done)
        XCTAssertNil(b("new_device", "done", noHist: false, dd: true))
        XCTAssertNil(b("approver", "done", noHist: true), "an approve-only approver has nothing to report")
        XCTAssertEqual(b("approver", "done", noHist: false), .done)
        XCTAssertEqual(b("new_device", "cancelled", partial: true), .partial)
        XCTAssertNil(b("new_device", "cancelled", partial: false))
        XCTAssertNil(b("none", "idle"))
        XCTAssertEqual(bannerFor(role: "new_device", phase: "transferring", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, paused: "me"), .paused)
        XCTAssertEqual(bannerFor(role: "approver", phase: "transfer_paused", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, paused: "peer"), .paused)
        XCTAssertEqual(bannerFor(role: "new_device", phase: "transfer_paused", reconnecting: false, pageOpen: false, doneNoHistory: nil, hasPartial: false, doneDismissed: false, onlyDismissed: false, paused: nil), .reconnecting, "a dropped connection is never reported as paused")
    }

    // MARK: ETA, bytes, typed codes, causes

    func testEtaNeedsTenSecondsAndFivePercent() {
        XCTAssertNil(etaMinutes(elapsedMs: 9_999, done: 500, total: 1000))
        XCTAssertNil(etaMinutes(elapsedMs: 20_000, done: 49, total: 1000))
        XCTAssertNil(etaMinutes(elapsedMs: 20_000, done: 0, total: 1000))
        XCTAssertNil(etaMinutes(elapsedMs: 20_000, done: 10, total: 0))
        XCTAssertEqual(etaMinutes(elapsedMs: 60_000, done: 500, total: 1000), 1)
        XCTAssertEqual(etaMinutes(elapsedMs: 60_000, done: 100, total: 1000), 9)
        XCTAssertEqual(etaMinutes(elapsedMs: 10_000, done: 999, total: 1000), 1, "never 0 minutes")
    }

    func testByteFormatting() {
        XCTAssertEqual(fmtBytes(512), "512 B")
        XCTAssertEqual(fmtBytes(2048), "2 KB")
        XCTAssertEqual(fmtBytes(5 << 20), "5 MB")
        XCTAssertEqual(fmtBytes(2_400_000_000), "2.2 GB")
    }

    func testTypedCodeNormalisation() {
        XCTAssertEqual(normalizeTyped("k7qm-42f8"), "K7QM42F8")
        XCTAssertEqual(normalizeTyped("K7QM·42F8"), "K7QM42F8")
        XCTAssertEqual(normalizeTyped(" o1il 0000 "), "01110000")
        XCTAssertEqual(normalizeTyped("ABCDEFGHJK").count, 8)
        XCTAssertEqual(typedDisplay("K7QM-42F8"), "K7QM·42F8")
        XCTAssertEqual(typedDisplay("K7QM"), "K7QM")
        XCTAssertEqual(typedSpelled("K7QM42F8"), "K 7 Q M, 4 2 F 8")
    }

    func testCauseWordingAndPermissionRefusal() {
        XCTAssertEqual(bleCauseText("off"), "Bluetooth was off")
        XCTAssertEqual(bleCauseText("not_found"), "didn’t find it nearby")
        XCTAssertEqual(lanCauseText("firewall"), "blocked by a firewall")
        XCTAssertEqual(lanCauseText(nil), "not on the same network")
        XCTAssertTrue(bothBlockedByPermission(ble: "denied", lan: "denied"))
        XCTAssertTrue(bothBlockedByPermission(ble: "no_adapter", lan: "denied"))
        XCTAssertFalse(bothBlockedByPermission(ble: "not_found", lan: "denied"))
        XCTAssertFalse(bothBlockedByPermission(ble: "denied", lan: "not_found"))
    }

    func testScannedTextClassification() {
        XCTAssertEqual(classifyNearText("CLN1:ABC"), .cipherline)
        XCTAssertEqual(classifyNearText("  cipherline://near/1?x=1 "), .cipherline)
        XCTAssertEqual(classifyNearText("cipherline://near-invite/1?x=1"), .cipherline)
        XCTAssertEqual(classifyNearText("https://example.com"), .notOurs)
        XCTAssertEqual(classifyNearText("cipherline://link/1?x"), .notOurs)
    }

    func testHistoryUiSameNetworkIsApproveOnlyAndBluetoothProbesThenOffers() {
        XCTAssertEqual(historyUi(historyAllowed: false, proven: "wifi", estimating: false, available: true), .lanOnly)   // even if the probe says available
        XCTAssertEqual(historyUi(historyAllowed: false, proven: "bluetooth", estimating: true, available: false), .lanOnly)
        XCTAssertEqual(historyUi(historyAllowed: nil, proven: "wifi", estimating: false, available: false), .lanOnly)    // an older core: the proof decides
        XCTAssertEqual(historyUi(historyAllowed: true, proven: "bluetooth", estimating: true, available: false), .probing) // the sheet is up at once
        XCTAssertEqual(historyUi(historyAllowed: true, proven: "bluetooth", estimating: false, available: true), .available) // flips when the probe succeeds
        XCTAssertEqual(historyUi(historyAllowed: true, proven: "bluetooth", estimating: false, available: false), .unavailable)
    }

    func testADeviceLabelLosesControlBidiAndZeroWidthCharactersAndIsCapped() {
        XCTAssertEqual(cleanLabel("Pixel\u{202E} 9\u{0}"), "Pixel 9")
        XCTAssertEqual(cleanLabel("a\u{200B}b\u{200E}c\u{061C}d\u{FEFF}e"), "abcde")
        XCTAssertEqual(cleanLabel("\u{202E}\u{2066} "), "")
        XCTAssertEqual(cleanLabel(nil), "")
        XCTAssertEqual(cleanLabel(String(repeating: "x", count: 200)).count, 64)
    }

    func testThePCSaidNoBusyAndAnOlderDevicesEarlierRequestAreNotThePersonsNotNow() {
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "busy", failure: nil), .busy)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "earlier_request", failure: nil), .earlierRequest)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "denied", failure: nil), .declined)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "locked", failure: nil), .declined)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "no_proximity", failure: nil), .noNetwork)
        XCTAssertFalse(NS.fBusyTitle.contains("not now")); XCTAssertFalse(NS.fEarlierTitle.contains("not now"))
        XCTAssertTrue(NS.fBusy.contains("Nothing was sent")); XCTAssertTrue(NS.fEarlier.contains("Nothing was sent"))
    }

    func testB5AnExpiredOrUnansweredRequestIsATimeoutOnlyAMissingNetworkSaysNotOnTheSameWifi() {
        XCTAssertEqual(ownAskEnd(screen: .expired, refusal: nil, failure: nil), .timedOut)
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: "timeout"), .timedOut)
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: "no_answer"), .timedOut)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "no_proximity", failure: nil), .noNetwork)
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: "network"), .noNetwork)
        XCTAssertEqual(ownAskEnd(screen: .refused, refusal: "denied", failure: nil), .declined)
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: "storage"), .failed)
        XCTAssertEqual(ownAskEnd(screen: .failed, refusal: nil, failure: nil), .failed)
    }

    func testB3APhoneIsAlwaysPickableAComputerOnlyWhenConnected() {
        XCTAssertTrue(pickerSelectable(platform: "ios", connected: false))
        XCTAssertTrue(pickerSelectable(platform: "Android", connected: false))
        XCTAssertFalse(pickerSelectable(platform: "linux", connected: false))
        XCTAssertFalse(pickerSelectable(platform: "windows", connected: false))
        XCTAssertFalse(pickerSelectable(platform: nil, connected: false))
        XCTAssertTrue(pickerSelectable(platform: "linux", connected: true))
    }

    func testB8TheReceiverAtTotalOfTotalIsApplying() {
        XCTAssertTrue(isApplying(role: "own_receiver", phase: "transferring", paused: nil, reconnecting: false, bytesDone: 112, bytesTotal: 112))
        XCTAssertTrue(isApplying(role: "new_device", phase: "transferring", paused: nil, reconnecting: false, bytesDone: 200, bytesTotal: 100))
        XCTAssertFalse(isApplying(role: "own_receiver", phase: "transferring", paused: nil, reconnecting: false, bytesDone: 111, bytesTotal: 112))
        XCTAssertFalse(isApplying(role: "own_receiver", phase: "transferring", paused: nil, reconnecting: false, bytesDone: 0, bytesTotal: 0))
        XCTAssertFalse(isApplying(role: "own_sender", phase: "transferring", paused: nil, reconnecting: false, bytesDone: 112, bytesTotal: 112))
        XCTAssertFalse(isApplying(role: "approver", phase: "transferring", paused: nil, reconnecting: false, bytesDone: 112, bytesTotal: 112))
        XCTAssertFalse(isApplying(role: "own_receiver", phase: "transferring", paused: "me", reconnecting: false, bytesDone: 112, bytesTotal: 112))
        XCTAssertFalse(isApplying(role: "own_receiver", phase: "transferring", paused: nil, reconnecting: true, bytesDone: 112, bytesTotal: 112))
        XCTAssertFalse(isApplying(role: "own_receiver", phase: "done", paused: nil, reconnecting: false, bytesDone: 112, bytesTotal: 112))
    }
}
