import XCTest

/// ios-call-pass: the proximity decision (the simulator has no sensor — the real check needs an iPhone).
final class CallProximityTests: XCTestCase {
    private func blank(_ route: String, cam: Bool = false, share: Bool = false, remote: Bool = false) -> Bool {
        ProximityPolicy.mayBlank(route: route, ownCamera: cam, ownShare: share, remoteVideo: remote)
    }
    func testAudioOnlyEarpieceMayBlank() { XCTAssertTrue(blank("earpiece")) }
    func testSpeakerNeverBlanks() {
        XCTAssertFalse(blank("speaker"))
        XCTAssertFalse(blank("speaker", cam: true))
    }
    func testHeadsetRoutesNeverBlank() {
        for r in ["wired", "bluetooth", "unknown"] { XCTAssertFalse(blank(r), r) }
    }
    func testAnyVideoOnEarpieceKeepsScreenOn() {
        XCTAssertFalse(blank("earpiece", cam: true), "own camera (owner: covering the sensor stopped the camera)")
        XCTAssertFalse(blank("earpiece", share: true), "own screen share")
        XCTAssertFalse(blank("earpiece", remote: true), "someone else's camera or share")
    }
    func testCallKitIsToldVideoWhenBlankingIsNotAllowed() {
        XCTAssertFalse(ProximityPolicy.callKitHasVideo(mayBlank: true))
        XCTAssertTrue(ProximityPolicy.callKitHasVideo(mayBlank: false))
    }
}

/// ios-call-pass: the full iOS PiP gate (owner: a black window with only his own camera on).
final class PipGateTests: XCTestCase {
    func testNoRemotePictureNeverStarts() {
        XCTAssertFalse(PipPolicy.mayStart(remotePicture: false, pageVisible: true, isShare: false, msSinceLastFrame: 10))
    }
    func testMinimisedPageNeverStarts() {
        XCTAssertFalse(PipPolicy.mayStart(remotePicture: true, pageVisible: false, isShare: false, msSinceLastFrame: 10))
    }
    func testNoFrameYetNeverStarts() {
        XCTAssertFalse(PipPolicy.mayStart(remotePicture: true, pageVisible: true, isShare: false, msSinceLastFrame: nil))
        XCTAssertFalse(PipPolicy.mayStart(remotePicture: true, pageVisible: true, isShare: true, msSinceLastFrame: nil))
    }
    func testFreshCameraStarts() {
        XCTAssertTrue(PipPolicy.mayStart(remotePicture: true, pageVisible: true, isShare: false, msSinceLastFrame: 0))
        XCTAssertTrue(PipPolicy.mayStart(remotePicture: true, pageVisible: true, isShare: false, msSinceLastFrame: PipPolicy.freshMs))
    }
    func testStaleCameraDoesNotStart() {
        XCTAssertFalse(PipPolicy.mayStart(remotePicture: true, pageVisible: true, isShare: false, msSinceLastFrame: PipPolicy.freshMs + 1))
    }
    func testStillShareStillStarts() {
        XCTAssertTrue(PipPolicy.mayStart(remotePicture: true, pageVisible: true, isShare: true, msSinceLastFrame: 60_000))
    }
    func testOpenWindowCloses() {
        XCTAssertTrue(PipPolicy.closeOpen(remotePicture: true, isShare: false, msSinceLastFrame: 0, appInForeground: true), "back in the app")
        XCTAssertTrue(PipPolicy.closeOpen(remotePicture: false, isShare: true, msSinceLastFrame: 0, appInForeground: false), "picture ended")
        XCTAssertTrue(PipPolicy.closeOpen(remotePicture: true, isShare: false, msSinceLastFrame: PipPolicy.staleCloseMs + 1, appInForeground: false), "camera dark")
        XCTAssertTrue(PipPolicy.closeOpen(remotePicture: true, isShare: false, msSinceLastFrame: nil, appInForeground: false), "never painted")
    }
    func testOpenWindowStays() {
        XCTAssertFalse(PipPolicy.closeOpen(remotePicture: true, isShare: false, msSinceLastFrame: 500, appInForeground: false))
        XCTAssertFalse(PipPolicy.closeOpen(remotePicture: true, isShare: true, msSinceLastFrame: 60_000, appInForeground: false), "still share")
    }
}

/// ios-call-pass: the camera watchdog never judges a capturer iOS paused (owner: "it stopped the camera").
final class CameraJudgeTests: XCTestCase {
    func testOnlyActiveAndLit() {
        XCTAssertTrue(CameraHealth.canJudge(appActive: true, screenDarkAtEar: false))
        XCTAssertFalse(CameraHealth.canJudge(appActive: false, screenDarkAtEar: false), "background / Control Center / locked")
        XCTAssertFalse(CameraHealth.canJudge(appActive: true, screenDarkAtEar: true), "screen dark at the ear")
    }
}
