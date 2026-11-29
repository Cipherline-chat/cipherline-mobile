import XCTest

/// The `<userId>~share-audio` helper connection (viewer side): identity parsing incl. hostile look-alikes, counts, Watch gate, volume.
final class ShareAudioHelperTests: XCTestCase {
    private let u = "3f2b8c1e-0a44-4d51-9a77-5b6e1c2d9f10"
    private let v = "9a1d7e22-61c3-4be0-8d0a-1f4a77c0b3aa"

    func testHelperIdentityRoundTrip() {
        let h = ShareAudioHelper.helperIdentity(userId: u)
        XCTAssertEqual(h, u + "~share-audio")
        XCTAssertTrue(ShareAudioHelper.isHelper(h))
        XCTAssertEqual(ShareAudioHelper.owner(h), u)
        XCTAssertEqual(ShareAudioHelper.accountId(h), u)
    }

    func testRealUsersAreNotHelpers() {
        XCTAssertFalse(ShareAudioHelper.isHelper(u))
        XCTAssertNil(ShareAudioHelper.owner(u))
        XCTAssertEqual(ShareAudioHelper.accountId(u), u)
        XCTAssertFalse(ShareAudioHelper.isHelper(nil))
        XCTAssertFalse(ShareAudioHelper.isHelper(""))
    }

    func testHostileLookAlikesAreNotHelpers() {
        // The bare suffix has no owner; hiding it would hide nobody useful, and its "owner" would be "".
        XCTAssertFalse(ShareAudioHelper.isHelper("~share-audio"))
        // Nested / doubled forms: owner would contain "~" (never a server-issued id).
        XCTAssertFalse(ShareAudioHelper.isHelper(u + "~share-audio~share-audio"))
        XCTAssertFalse(ShareAudioHelper.isHelper(u + "~x~share-audio"))
        // Suffix not at the end / wrong case / near misses.
        XCTAssertFalse(ShareAudioHelper.isHelper(u + "~share-audio-2"))
        XCTAssertFalse(ShareAudioHelper.isHelper("~share-audio" + u))
        XCTAssertFalse(ShareAudioHelper.isHelper(u + "~SHARE-AUDIO"))
        XCTAssertFalse(ShareAudioHelper.isHelper(u + "share-audio"))
        XCTAssertFalse(ShareAudioHelper.isHelper(u + " ~share-audio~"))
        // A user id that merely CONTAINS the pattern in the middle stays a person.
        XCTAssertFalse(ShareAudioHelper.isHelper("a~share-audiob"))
    }

    func testPeopleAndCounts() {
        let ids = [u, ShareAudioHelper.helperIdentity(userId: u), v, "~share-audio"]
        // 3 people ("~share-audio" alone is not a helper) -- and the sharer's own helper never adds one.
        XCTAssertEqual(ShareAudioHelper.people(ids), [u, v, "~share-audio"])
        XCTAssertEqual(ShareAudioHelper.people([u, ShareAudioHelper.helperIdentity(userId: u)]).count, 1, "alone in call stays alone")
        XCTAssertEqual(ShareAudioHelper.people([ShareAudioHelper.helperIdentity(userId: u)]), [], "an orphan helper is nobody")
    }

    func testHelperAudioOnlyWhileTheSharerIsWatchedAndSharing() {
        let h = ShareAudioHelper.helperIdentity(userId: u)
        func want(_ w: Set<String>, _ s: Set<String>) -> Bool { ShareAudioHelper.shareAudioWanted(identity: h, watching: w, sharing: s, selfId: v) }
        XCTAssertFalse(want([], [u]), "not watched: silent (the owner's complaint)")
        XCTAssertTrue(want([u], [u]), "watched + sharing")
        XCTAssertFalse(want([u], []), "share ended: audio goes with it")
        XCTAssertFalse(want([v], [u]), "watching someone else's share does not unlock this sharer's audio")
        XCTAssertFalse(want([h], [u]), "a Watch keyed to the helper identity means nothing")
    }

    func testOwnHelperIsNeverHeardAndPlainShareAudioKeepsItsRule() {
        let mine = ShareAudioHelper.helperIdentity(userId: v)
        XCTAssertFalse(ShareAudioHelper.shareAudioWanted(identity: mine, watching: [v], sharing: [v], selfId: v))
        // A desktop sharer's own share audio: watched => subscribed (unchanged behaviour).
        XCTAssertTrue(ShareAudioHelper.shareAudioWanted(identity: u, watching: [u], sharing: [], selfId: v))
        XCTAssertFalse(ShareAudioHelper.shareAudioWanted(identity: u, watching: [], sharing: [u], selfId: v))
    }

    func testVolumeAppliesUnderTheSharer() {
        let h = ShareAudioHelper.helperIdentity(userId: u)
        func vol(_ id: String, share: Bool, deaf: Bool = false, serverDeaf: Bool = false, shareMuted: Set<String> = [], voiceMuted: Set<String> = []) -> Double {
            ShareAudioHelper.playbackVolume(identity: id, isShareAudio: share, deaf: deaf, serverDeaf: serverDeaf, master: 1,
                                            voiceVolume: { $0 == self.u ? 50 : 100 }, voiceMuted: { voiceMuted.contains($0) },
                                            shareVolume: { $0 == self.u ? 150 : 100 }, shareMuted: { shareMuted.contains($0) })
        }
        XCTAssertEqual(vol(h, share: true), 1.5, "the sharer's Screen Audio slider, not the voice one")
        XCTAssertEqual(vol(u, share: false), 0.5)
        XCTAssertEqual(vol(h, share: true, shareMuted: [u]), 0, "Mute Stream on the sharer")
        XCTAssertEqual(vol(h, share: true, deaf: true), 0, "deafen")
        XCTAssertEqual(vol(h, share: true, serverDeaf: true), 1.5, "moderator deafen leaves share audio alone, like a desktop sharer")
        XCTAssertEqual(vol(h, share: false), 0, "anything but share audio from a helper is never played")
        XCTAssertEqual(vol(h, share: true, voiceMuted: [u]), 1.5, "muting the person's voice does not mute the stream")
    }

    // MARK: mixed-audio fallback: auto-watch

    func testALiveMixedShareIsWatchedOnItsOwn() {
        XCTAssertTrue(ShareAutoWatch.shouldAutoWatch(sharerMixed: true, sharing: true, watching: false, declined: false))
    }

    func testNeverAutoWatchAShareWhoseSoundWatchCanGate() {
        // helper mode / no sound: the sharer does not say mixed, so the Watch button stays
        XCTAssertFalse(ShareAutoWatch.shouldAutoWatch(sharerMixed: false, sharing: true, watching: false, declined: false))
    }

    func testNoShareAlreadyWatchingOrStoppedOnPurposeMeansNoAutoWatch() {
        XCTAssertFalse(ShareAutoWatch.shouldAutoWatch(sharerMixed: true, sharing: false, watching: false, declined: false))
        XCTAssertFalse(ShareAutoWatch.shouldAutoWatch(sharerMixed: true, sharing: true, watching: true, declined: false))
        XCTAssertFalse(ShareAutoWatch.shouldAutoWatch(sharerMixed: true, sharing: true, watching: false, declined: true))
    }

    func testADeclineLastsForThatShareOnly() {
        XCTAssertEqual(ShareAutoWatch.keepDeclined(["a", "b"], live: ["a", "c"]), ["a"])
        XCTAssertEqual(ShareAutoWatch.keepDeclined(["a", "b"], live: []), [])
    }

    // MARK: the iOS share-volume decision (what a viewer hears of a share)

    func testShareAudioPlaysAtOutputTimesScreenVolumeAndTheMuteAndDeafenSilenceIt() {
        func vol(shareVol: Double = 100, shareMuted: Bool = false, deaf: Bool = false, serverDeaf: Bool = false, id: String? = nil) -> Double {
            ShareAudioHelper.playbackVolume(identity: id ?? ShareAudioHelper.helperIdentity(userId: u), isShareAudio: true, deaf: deaf, serverDeaf: serverDeaf,
                                            master: 1.0, voiceVolume: { _ in 100 }, voiceMuted: { _ in true },
                                            shareVolume: { $0 == self.u ? shareVol : -1 }, shareMuted: { _ in shareMuted })
        }
        XCTAssertEqual(vol(), 1.0)                       // helper audio plays under its sharer
        XCTAssertEqual(vol(shareVol: 200), 2.0)
        XCTAssertEqual(vol(id: u), 1.0)                  // a plain sharer's own share audio (desktop / Android share) too
        XCTAssertEqual(vol(shareMuted: true), 0)
        XCTAssertEqual(vol(deaf: true), 0)
        XCTAssertEqual(vol(serverDeaf: true), 1.0)       // a moderator deafen mutes microphones only, never share audio
        // the voice mute of the same person must not silence their share (separate streams)
        XCTAssertEqual(vol(), 1.0)
    }
}
