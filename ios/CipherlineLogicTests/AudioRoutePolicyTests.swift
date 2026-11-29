import XCTest

/// Earpiece / loudspeaker decision (owner 2026-11-21: every call starts on the loudspeaker, the earpiece stays selectable).
/// The simulator has no receiver: the real check needs an iPhone.
final class AudioRoutePolicyTests: XCTestCase {
    typealias P = AudioRoutePolicy
    private func d(choice: P.Choice? = nil, ext: Bool = false) -> P.Decision { P.decide(userChoice: choice, external: ext) }

    func testEveryCallStartsOnTheLoudspeaker() {
        // DM audio, DM video, group DM and server calls all reach the same decision: the policy no longer looks at the call kind or video state.
        let x = d()
        XCTAssertTrue(x.preferSpeaker); XCTAssertTrue(x.overrideSpeaker)
    }
    func testModeFollowsTheRoute() {
        // loudspeaker = the loud hands-free tuning; earpiece = the receiver tuning (and no defaultToSpeaker, so it stays selectable).
        XCTAssertEqual(d().mode, .videoChat, "default start: loudspeaker")
        XCTAssertEqual(d(choice: .speaker).mode, .videoChat)
        XCTAssertEqual(d(choice: .earpiece).mode, .voiceChat)
        XCTAssertEqual(d(choice: .earpiece, ext: true).mode, .voiceChat)
        XCTAssertEqual(d(choice: .speaker, ext: true).mode, .videoChat, "explicit Speaker beats a headset")
        XCTAssertFalse(d(choice: .earpiece).speakerTuned); XCTAssertTrue(d().speakerTuned)
    }
    func testHeadsetOrBluetoothOwningTheRouteKeepsVoiceChat() {
        XCTAssertEqual(d(ext: true).mode, .voiceChat, "Bluetooth / wired / car unchanged")
    }
    func testWithoutVoiceProcessingTheLoudspeakerUsesMediaGain() {
        XCTAssertEqual(P.decide(userChoice: nil, external: false, voiceProcessing: false).mode, .default)
        XCTAssertEqual(P.decide(userChoice: .earpiece, external: false, voiceProcessing: false).mode, .voiceChat, "the earpiece is always voiceChat")
    }
    func testModeIsAFunctionOfTheRouteDecisionOnly() {
        // mute / camera / reconnect never change the mode: same inputs, same answer
        XCTAssertEqual(d(choice: .earpiece).mode, d(choice: .earpiece).mode)
        XCTAssertNotEqual(d(choice: .earpiece).mode, d(choice: .speaker).mode)
    }
    func testExplicitEarpieceSticksAndClearsTheOverride() {
        let x = d(choice: .earpiece)
        XCTAssertFalse(x.preferSpeaker); XCTAssertFalse(x.overrideSpeaker)
    }
    func testExplicitSpeakerIsTheLoudspeakerOverride() {
        let x = d(choice: .speaker)
        XCTAssertTrue(x.preferSpeaker); XCTAssertTrue(x.overrideSpeaker)
    }
    func testChoiceIsAFunctionOfTheChoiceAlone() {
        // re-deciding (mute, camera on/off, reconnect, engine restart) with the same choice gives the same answer, nothing else is an input
        XCTAssertEqual(d(choice: .earpiece), d(choice: .earpiece))
        XCTAssertEqual(d(choice: .speaker), d(choice: .speaker))
        XCTAssertNotEqual(d(choice: .earpiece), d())
    }
    func testExternalRouteWithoutChoiceIsLeftToTheSystem() {
        let x = d(ext: true)
        XCTAssertTrue(x.preferSpeaker, "the wish is still the loudspeaker (used again after unplugging)")
        XCTAssertFalse(x.overrideSpeaker, "AirPods / headset / CarPlay stay in charge")
    }
    func testExplicitSpeakerBeatsHeadset() { XCTAssertTrue(d(choice: .speaker, ext: true).overrideSpeaker) }
    func testExplicitEarpieceWithHeadsetClearsOverride() { XCTAssertFalse(d(choice: .earpiece, ext: true).overrideSpeaker) }
    func testUnpluggingReturnsToTheChoiceOrDefault() {
        XCTAssertTrue(d(ext: false).overrideSpeaker, "default: loudspeaker")
        XCTAssertFalse(d(choice: .earpiece, ext: false).overrideSpeaker)
        XCTAssertTrue(d(choice: .speaker, ext: false).overrideSpeaker)
    }
    func testProximityBlanksOnlyOnARealEarpieceAudioCall() {
        // default (loudspeaker) never blanks; after choosing iPhone an audio-only call blanks; any video keeps the screen on
        XCTAssertFalse(ProximityPolicy.mayBlank(route: "speaker", ownCamera: false, ownShare: false, remoteVideo: false))
        XCTAssertTrue(ProximityPolicy.mayBlank(route: "earpiece", ownCamera: false, ownShare: false, remoteVideo: false))
        XCTAssertFalse(ProximityPolicy.mayBlank(route: "earpiece", ownCamera: true, ownShare: false, remoteVideo: false))
        XCTAssertFalse(ProximityPolicy.mayBlank(route: "earpiece", ownCamera: false, ownShare: false, remoteVideo: true))
        XCTAssertFalse(ProximityPolicy.mayBlank(route: "bluetooth", ownCamera: false, ownShare: false, remoteVideo: false))
    }

    // MARK: route changes
    private func a(_ out: P.Output, _ why: P.ChangeReason, wants: Bool, ms: Int = 5000) -> P.RouteAction {
        P.onRouteChange(output: out, reason: why, wantsSpeaker: wants, msSinceOurApply: ms)
    }
    func testMatchingRouteLeavesItAlone() {
        XCTAssertEqual(a(.earpiece, .override, wants: false), .none)
        XCTAssertEqual(a(.speaker, .categoryChange, wants: true), .none)
    }
    func testExternalRoutesAreTheSystemsPick() {
        for w in [false, true] { XCTAssertEqual(a(.external, .newDevice, wants: w), .none); XCTAssertEqual(a(.unknown, .other, wants: w), .none) }
    }
    func testSystemSpeakerButtonIsAdoptedNotFoughtBack() {
        XCTAssertEqual(a(.speaker, .override, wants: false), .adopt(.speaker))
        XCTAssertEqual(a(.earpiece, .override, wants: true), .adopt(.earpiece))
    }
    func testOurOwnOverrideEchoIsNotAChoice() {
        XCTAssertEqual(a(.speaker, .override, wants: false, ms: 200), .reapply)
    }
    func testReconfigurationPutsTheRouteBack() {
        XCTAssertEqual(a(.speaker, .categoryChange, wants: false), .reapply, "LiveKit / engine restart re-applied a speaker config")
        XCTAssertEqual(a(.earpiece, .categoryChange, wants: true), .reapply)
        XCTAssertEqual(a(.speaker, .oldDevice, wants: false), .reapply, "headset unplugged")
        XCTAssertEqual(a(.earpiece, .other, wants: true), .reapply)
    }

    // MARK: ios-route — indicator and toggle follow the real route
    func testLateOverrideEchoAfterATapIsNotAdopted() {
        // tap earpiece 2.5 s ago; LiveKit's reconfiguration delivers an `.override` after our 1.5 s window while the route still reads speaker
        XCTAssertEqual(P.onRouteChange(output: .speaker, reason: .override, wantsSpeaker: false, msSinceOurApply: 2500, msSinceUserChoice: 2500), .reapply)
        // no recent tap: still a genuine system button
        XCTAssertEqual(P.onRouteChange(output: .speaker, reason: .override, wantsSpeaker: false, msSinceOurApply: 2500, msSinceUserChoice: 60_000), .adopt(.speaker))
    }
    func testIndicatorIsTheRealOutput() {
        XCTAssertEqual(P.indicatorIsSpeaker(output: .speaker), true)
        XCTAssertEqual(P.indicatorIsSpeaker(output: .earpiece), false)
        XCTAssertEqual(P.indicatorIsSpeaker(output: .external), false)
        XCTAssertNil(P.indicatorIsSpeaker(output: .unknown), "transitional read keeps the shown value")
    }
    func testToggleActsOnTheRealRouteNotTheWish() {
        // wish says speaker but the sound is on the earpiece: a tap must go TO the speaker (not "off")
        XCTAssertEqual(P.toggleTarget(actual: .earpiece, wantsSpeaker: true), .speaker)
        XCTAssertEqual(P.toggleTarget(actual: .speaker, wantsSpeaker: false), .earpiece)
        XCTAssertEqual(P.toggleTarget(actual: .speaker, wantsSpeaker: true), .earpiece)
        XCTAssertEqual(P.toggleTarget(actual: .earpiece, wantsSpeaker: false), .speaker)
        XCTAssertEqual(P.toggleTarget(actual: .unknown, wantsSpeaker: true), .earpiece)
        XCTAssertEqual(P.toggleTarget(actual: .external, wantsSpeaker: false), .speaker)
    }
}
