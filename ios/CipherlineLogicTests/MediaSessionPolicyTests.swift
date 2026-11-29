import XCTest

/// Owner 2026-11-25: video was silent on the iPhone's Ring/Silent switch. When does the app take the `.playback` session?
final class MediaSessionPolicyTests: XCTestCase {
    typealias P = MediaSessionPolicy
    private func d(call: Bool = false, sound: Bool = true, muted: Bool = false, video: Bool = true) -> P.Desired? {
        P.desired(inCall: call, playingWithSound: sound, mutedPreview: muted, video: video)
    }

    func testAVideoPlayingWithSoundTakesMoviePlayback() { XCTAssertEqual(d(), P.Desired(mode: .moviePlayback)) }
    func testAnAudioClipTakesPlaybackWithoutTheMovieMode() { XCTAssertEqual(d(video: false), P.Desired(mode: .standard)) }
    func testAMutedPreviewNeverTakesTheSession() { XCTAssertNil(d(muted: true)) }
    func testNothingPlayingWithSoundLeavesTheSessionAlone() { XCTAssertNil(d(sound: false)) }
    func testACallOwnsTheSessionWhateverPlays() {
        XCTAssertNil(d(call: true))
        XCTAssertNil(d(call: true, video: false))
        XCTAssertNil(d(call: true, sound: false, muted: true))
    }
    func testEveryCombinationOnlyYieldsADecisionOutsideACallWithSound() {
        for call in [false, true] { for sound in [false, true] { for muted in [false, true] {
            let want = !call && sound && !muted
            XCTAssertEqual(d(call: call, sound: sound, muted: muted) != nil, want, "call=\(call) sound=\(sound) muted=\(muted)")
        } } }
    }
}
