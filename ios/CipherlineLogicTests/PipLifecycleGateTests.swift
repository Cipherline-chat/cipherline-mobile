import XCTest

/// Part C: the PiP controller exists only while a REMOTE camera delivers / a WATCHED remote share is up.
final class PipLifecycleGateTests: XCTestCase {
    typealias F = PipGate.TileFact
    private let helper = "3f2b8c1e-0a44-4d51-9a77-5b6e1c2d9f10~share-audio"

    private func plan(cams: Int = 0, shares: Int = 0, fg: Bool = false, open: Bool = false, frame: Bool = true, ms: Int64? = 100, share: Bool = false) -> PipGate.Plan {
        PipGate.plan(remoteCameras: cams, watchedRemoteShares: shares, appForeground: fg, windowOpen: open, firstFrameSeen: frame, msSinceLastFrame: ms, followingShare: share)
    }

    func testAudioOnlyCallBackgroundedHasNoController() {
        let p = plan()
        XCTAssertFalse(p.controllerAlive); XCTAssertFalse(p.autoStart); XCTAssertFalse(p.stopWindow)
    }

    func testOnlyOwnCameraOrOwnShareCountsForNothing() {
        let c = PipGate.remotePictures([F(id: "me", isLocal: true, cameraDelivering: true, watchedShare: true), F(id: "b", isLocal: false, cameraDelivering: false, watchedShare: false)])
        XCTAssertEqual(c.cameras, 0); XCTAssertEqual(c.shares, 0)
        XCTAssertFalse(plan(cams: c.cameras, shares: c.shares).controllerAlive)
    }

    func testHelperIdentityNeverCounts() {
        let c = PipGate.remotePictures([F(id: helper, isLocal: false, cameraDelivering: true, watchedShare: true)])
        XCTAssertEqual(c.cameras, 0); XCTAssertEqual(c.shares, 0)
    }

    func testUnwatchedRemoteShareIsNothing() {
        // `Tile.screen` is nil for an unwatched share, so watchedShare is false.
        let c = PipGate.remotePictures([F(id: "b", isLocal: false, cameraDelivering: false, watchedShare: false)])
        XCTAssertFalse(plan(cams: c.cameras, shares: c.shares).controllerAlive)
    }

    func testRemoteCameraMakesItEligibleOnceItPaints() {
        let c = PipGate.remotePictures([F(id: "b", isLocal: false, cameraDelivering: true, watchedShare: false)])
        XCTAssertEqual(c.cameras, 1)
        let p = plan(cams: 1)
        XCTAssertTrue(p.controllerAlive); XCTAssertTrue(p.autoStart)
        XCTAssertFalse(plan(cams: 1, frame: false, ms: nil).controllerAlive, "a track that has painted nothing is not a window")
        XCTAssertFalse(plan(cams: 1, ms: 9_000).controllerAlive, "a stale camera never starts one")
    }

    func testWatchedRemoteShareCounts() {
        XCTAssertTrue(plan(shares: 1, ms: 30_000, share: true).controllerAlive, "a still share sends few frames")
    }

    func testRemoteTurnsCameraOffWhileInPipClosesAndDropsTheController() {
        let p = plan(cams: 0, open: true)
        XCTAssertTrue(p.stopWindow); XCTAssertFalse(p.controllerAlive); XCTAssertFalse(p.autoStart)
    }

    func testStalledCameraKeepsTheWindowFor4SecondsThenCloses() {
        XCTAssertFalse(plan(cams: 1, open: true, ms: 3_900).stopWindow)
        XCTAssertTrue(plan(cams: 1, open: true, ms: 4_100).stopWindow)
    }

    func testBackInTheAppClosesAnOpenWindow() {
        XCTAssertTrue(plan(cams: 1, fg: true, open: true).stopWindow)
    }
}
