import XCTest

/// Owner rule 2026-11-19: a server icon animates only for the server you are in. Twin: Android ServerIconRuleTest.
final class ServerIconRuleTests: XCTestCase {
    func testCurrentServerPlays() { XCTAssertTrue(shouldAnimateServerIcon(isCurrentServer: true, reducedMotion: false)) }
    func testOtherServerIsStill() { XCTAssertFalse(shouldAnimateServerIcon(isCurrentServer: false, reducedMotion: false)) }
    func testReducedMotionStopsTheCurrentServer() { XCTAssertFalse(shouldAnimateServerIcon(isCurrentServer: true, reducedMotion: true)) }
    func testAutoplayOffStopsTheCurrentServer() { XCTAssertFalse(shouldAnimateServerIcon(isCurrentServer: true, reducedMotion: false, autoplayGifs: false)) }
    func testExhaustive() {
        for c in [true, false] { for r in [true, false] { for a in [true, false] {
            XCTAssertEqual(shouldAnimateServerIcon(isCurrentServer: c, reducedMotion: r, autoplayGifs: a), c && !r && a)
        } } }
    }
}

/// avatar-still: a profile picture is still by default; only profile views opt in. Twin: Android AvatarStillRuleTest.
final class AvatarStillRuleTests: XCTestCase {
    func testAvatarsAreStillByDefault() { XCTAssertFalse(avatarAnimatesByDefault()) }
}
