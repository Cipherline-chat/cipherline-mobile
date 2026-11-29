import XCTest

/// ios-call-2 #6: which video fills Picture-in-Picture. A one-to-one port of Android `PipSelectorTest` (agent/android-call-2
/// f1f56ea9) so both phones are held to the same cases.
final class PipSelectorTests: XCTestCase {
    typealias C = PipSelector.Candidate
    private func cam(_ id: String) -> C { C(owner: id, kind: .camera) }
    private func share(_ id: String) -> C { C(owner: id, kind: .share) }

    func testNoCandidateNoPip() {
        let s = PipSelector()
        XCTAssertNil(s.update([], speaking: [], now: 0))
        XCTAssertNil(s.update([], speaking: ["a"], now: 2_000))
    }

    func testTheLastCandidateGoingAwayClearsTheChoice() {
        let s = PipSelector()
        XCTAssertEqual(s.update([cam("a")], speaking: [], now: 0), cam("a"))
        XCTAssertNil(s.update([], speaking: [], now: 1_000))
        XCTAssertNil(s.current)
    }

    func testNobodySpeakingFirstCandidateAndStable() {
        let s = PipSelector()
        let c = [cam("a"), cam("b"), cam("c")]
        XCTAssertEqual(s.update(c, speaking: [], now: 0), cam("a"))
        XCTAssertEqual(s.update(c.reversed(), speaking: [], now: 10_000), cam("a"))
    }

    func testInitialPickIsTheMostRecentSpeaker() {
        let s = PipSelector()
        let c = [cam("a"), cam("b"), cam("c")]
        XCTAssertEqual(s.update(c, speaking: [], now: 50_000, spoke: ["a": 10_000, "b": 40_000]), cam("b"))
        let s2 = PipSelector()
        XCTAssertEqual(s2.update(c, speaking: ["c"], now: 50_000, spoke: ["b": 49_000]), cam("c"))
    }

    func testASpeakerTakesOverAfterOneFullSecondNotBefore() {
        let s = PipSelector()
        let c = [cam("a"), cam("b")]
        XCTAssertEqual(s.update(c, speaking: [], now: 0), cam("a"))
        XCTAssertEqual(s.update(c, speaking: ["b"], now: 1_000), cam("a"))
        XCTAssertEqual(s.update(c, speaking: ["b"], now: 1_999), cam("a"))
        XCTAssertEqual(s.update(c, speaking: ["b"], now: 2_000), cam("b"))
    }

    func testABrokenRunStartsOver() {
        let s = PipSelector()
        let c = [cam("a"), cam("b")]
        s.update(c, speaking: [], now: 0)
        s.update(c, speaking: ["b"], now: 1_000)
        s.update(c, speaking: [], now: 1_600)
        s.update(c, speaking: ["b"], now: 1_700)
        XCTAssertEqual(s.update(c, speaking: ["b"], now: 2_600), cam("a"))
        XCTAssertEqual(s.update(c, speaking: ["b"], now: 2_700), cam("b"))
    }

    func testItStaysUntilSomeoneElseQualifies() {
        let s = PipSelector()
        let c = [cam("a"), cam("b"), cam("c")]
        s.update(c, speaking: [], now: 0)
        s.update(c, speaking: ["b"], now: 100); XCTAssertEqual(s.update(c, speaking: ["b"], now: 1_100), cam("b"))
        XCTAssertEqual(s.update(c, speaking: [], now: 5_000), cam("b"))
        s.update(c, speaking: ["a"], now: 6_000); XCTAssertEqual(s.update(c, speaking: [], now: 6_500), cam("b")) // a 0.5 s burst
        s.update(c, speaking: ["b"], now: 7_000)
        s.update(c, speaking: ["b", "c"], now: 8_500)
        XCTAssertEqual(s.update(c, speaking: ["b", "c"], now: 9_500), cam("c"))
        XCTAssertEqual(s.update(c, speaking: ["b", "c"], now: 20_000), cam("c"))
        s.update(c, speaking: ["c"], now: 21_000)
        s.update(c, speaking: ["b", "c"], now: 21_100)
        XCTAssertEqual(s.update(c, speaking: ["b", "c"], now: 22_100), cam("b"))
    }

    func testTwoQualifyingInOneUpdateTheLaterStarterWins() {
        let s = PipSelector()
        let c = [cam("a"), cam("b"), cam("c")]
        s.update(c, speaking: [], now: 0)
        s.update(c, speaking: ["b"], now: 1_000)
        s.update(c, speaking: ["b", "c"], now: 1_300)
        XCTAssertEqual(s.update(c, speaking: ["b", "c"], now: 3_000), cam("c"))
    }

    func testSharesRankAboveCameras() {
        let s = PipSelector()
        let c = [cam("a"), share("b"), cam("b")]
        XCTAssertEqual(s.update(c, speaking: [], now: 0), share("b"))
        s.update(c, speaking: ["a"], now: 1_000)
        XCTAssertEqual(s.update(c, speaking: ["a"], now: 5_000), share("b"))
    }

    func testAShareStartingReplacesTheCameraAndEndingHandsBack() {
        let s = PipSelector()
        let cams = [cam("a"), cam("b")]
        s.update(cams, speaking: [], now: 0)
        s.update(cams, speaking: ["b"], now: 100); XCTAssertEqual(s.update(cams, speaking: ["b"], now: 1_200), cam("b"))
        XCTAssertEqual(s.update([share("a")] + cams, speaking: [], now: 2_000), share("a"))
        XCTAssertEqual(s.update(cams, speaking: [], now: 9_000), cam("b"))
    }

    func testAmongSharesTheOneWhoseOwnerTalksWins() {
        let s = PipSelector()
        let c = [share("a"), share("b"), cam("c")]
        XCTAssertEqual(s.update(c, speaking: [], now: 0), share("a"))
        s.update(c, speaking: ["c"], now: 100); XCTAssertEqual(s.update(c, speaking: ["c"], now: 1_500), share("a"))
        s.update(c, speaking: ["b"], now: 2_000)
        XCTAssertEqual(s.update(c, speaking: ["b"], now: 3_000), share("b"))
    }

    func testARunThatQualifiedWhileOutrankedDoesNotFireLater() {
        let s = PipSelector()
        s.update([share("a"), cam("b"), cam("c")], speaking: ["c"], now: 0)
        s.update([share("a"), cam("b"), cam("c")], speaking: ["c"], now: 1_500)
        XCTAssertEqual(s.update([cam("b"), cam("c")], speaking: ["c"], now: 2_000), cam("c"))
        s.update([cam("b"), cam("c")], speaking: ["b", "c"], now: 2_100)
        XCTAssertEqual(s.update([cam("b"), cam("c")], speaking: ["b", "c"], now: 3_100), cam("b"))
        XCTAssertEqual(s.update([cam("b"), cam("c")], speaking: ["b", "c"], now: 9_000), cam("b"))
    }

    func testTheCurrentOneLeavingFallsBackToTheMostRecentSpeaker() {
        let s = PipSelector()
        let c = [cam("a"), cam("b"), cam("c")]
        s.update(c, speaking: [], now: 0)
        s.update(c, speaking: ["c"], now: 100); s.update(c, speaking: ["c"], now: 1_200)
        s.update(c, speaking: ["b"], now: 1_300); XCTAssertEqual(s.update(c, speaking: ["b"], now: 2_400), cam("b"))
        XCTAssertEqual(s.update([cam("a"), cam("c")], speaking: [], now: 5_000), cam("c"))
    }

    func testResetForgetsTheLastCall() {
        let s = PipSelector()
        s.update([cam("a"), cam("b")], speaking: ["b"], now: 0); s.update([cam("a"), cam("b")], speaking: ["b"], now: 1_000)
        s.reset()
        XCTAssertEqual(s.update([cam("a"), cam("b")], speaking: [], now: 2_000), cam("a"))
    }

    func testPolicyCountsOnlyWatchedRemoteVideo() {
        XCTAssertFalse(PipPolicy.allowed(remoteCameras: 0, remoteShares: 0))
        XCTAssertTrue(PipPolicy.allowed(remoteCameras: 1, remoteShares: 0))
        XCTAssertTrue(PipPolicy.allowed(remoteCameras: 0, remoteShares: 1))
    }
}
