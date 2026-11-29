import XCTest

/// `share_audio_mixed`: the sharer's "my sound is in my voice" flag (the helper-less fallback). Shares the metadata blob with the API's
/// `server_*` keys and desktop's keys: it must keep what it does not own and never cause a publish -> echo -> publish loop.
final class CallMetaMixedTests: XCTestCase {
    func testTheFlagRidesTheMetadataAndIsRemovedWhenOff() {
        let on = CallMeta.merged(current: "{\"server_muted_audio\":true}", deafened: false, watching: [], shareAudioMixed: true)!
        XCTAssertTrue(CallMeta.parse(on).shareAudioMixed)
        XCTAssertTrue(CallMeta.parse(on).serverMutedAudio)
        XCTAssertNil(CallMeta.merged(current: on, deafened: false, watching: [], shareAudioMixed: true)) // already right
        let off = CallMeta.merged(current: on, deafened: false, watching: [], shareAudioMixed: false)!
        XCTAssertFalse(CallMeta.parse(off).shareAudioMixed)
        XCTAssertFalse(off.contains("share_audio_mixed"))
    }

    func testOnlyARealTrueCounts() {
        XCTAssertFalse(CallMeta.parse("{\"share_audio_mixed\":\"yes\"}").shareAudioMixed)
        XCTAssertFalse(CallMeta.parse(nil).shareAudioMixed)
        XCTAssertTrue(CallMeta.parse("{\"share_audio_mixed\":true}").shareAudioMixed)
    }
}
