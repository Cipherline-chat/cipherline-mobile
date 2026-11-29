import Foundation

/// When the call may be in Picture-in-Picture. Pure rules, no UIKit/LiveKit; the Kotlin twin is `calls/PipPolicy.kt`.
///
/// PiP exists to keep somebody's PICTURE visible outside the app. With no picture it is a pointless window, and the audio is
/// already covered (iOS: CallKit / the green pill; Android: the ongoing-call notification). So:
///  - allowed only while a REMOTE camera or screen share is on (our own camera does not count: PiP of yourself helps nobody;
///    this is also what the in-app stage's `pipTrack` already did on iOS), and on iOS only once its first frame has arrived
///    (a track that exists but has painted nothing would show a blank window);
///  - an open window closes when that stops being true, and always when the user is back in the app.
enum PipPolicy {
    /// May PiP start (automatically, when the app is left) / stay open?
    static func allowed(remoteCameras: Int, remoteShares: Int, firstFrameSeen: Bool = true) -> Bool {
        (remoteCameras > 0 || remoteShares > 0) && firstFrameSeen
    }

    /// Should an already-open PiP window be closed right now?
    static func shouldClose(windowOpen: Bool, allowed: Bool, appInForeground: Bool) -> Bool {
        windowOpen && (!allowed || appInForeground)
    }

    // MARK: ios-call-pass — the full iOS gate (owner 2026-11-20: a BLACK window with only his own camera on)

    /// A camera that has not delivered a frame for this long is not "a picture to watch" (a track that stopped, a peer whose
    /// camera went off while the call page was minimised): never start a window on it.
    static let freshMs: Int64 = 2_500
    /// An open window on a camera that has stopped delivering frames for this long closes (a black window helps nobody).
    /// A screen share is exempt: a still desktop legitimately sends very few frames.
    static let staleCloseMs: Int64 = 4_000
    /// ios-call-2 (Android twin) kept an open window on a person card for 1.5 s after its last candidate went away. ios-calls-3 #2
    /// (owner: "when no camera is on picture in picture still shows. I'd like it gone"): 0 = the window closes the moment the last
    /// REMOTE picture stops; the audio keeps running (CallKit / the status pill). A camera that is still on but momentarily
    /// stalled is NOT "gone" (its track exists): it keeps the frozen frame up to `staleCloseMs`.
    static let lostGraceSeconds: Double = 0

    /// May the window start automatically when the app is left? A REMOTE picture (camera or share; our own never counts), the
    /// call page on screen (minimised to the pill = nothing was being watched), and frames really arriving.
    static func mayStart(remotePicture: Bool, pageVisible: Bool, isShare: Bool, msSinceLastFrame: Int64?) -> Bool {
        guard remotePicture, pageVisible, let ms = msSinceLastFrame else { return false }
        return isShare || ms <= freshMs
    }

    /// Should an OPEN window close now? Back in the app, the picture gone, or a camera gone dark.
    static func closeOpen(remotePicture: Bool, isShare: Bool, msSinceLastFrame: Int64?, appInForeground: Bool) -> Bool {
        if appInForeground || !remotePicture { return true }
        if isShare { return false }
        return (msSinceLastFrame ?? Int64.max) > staleCloseMs
    }
}

// MARK: part C (owner 2026-11-21: "picture in picture on iphone should not exist unless there is someone else in the call with video on")

/// One decision for the whole PiP life cycle, so it is correct by construction. iOS auto-starts PiP on backgrounding whenever an
/// ELIGIBLE controller with a source exists, whatever our own start calls say, so the controller itself must not exist unless a
/// REMOTE person is delivering a camera picture or a WATCHED remote screen share is up. Never counted: our own camera, our own
/// share, an unwatched remote share, a share-audio helper identity, an audio-only call.
enum PipGate {
    /// What the call's tiles say about one participant (`CallRoom.Tile`: `camera` / `screen` are non-nil only for an unmuted, subscribed track,
    /// and `screen` only for a share this viewer chose to watch).
    struct TileFact: Equatable {
        let id: String
        let isLocal: Bool
        let cameraDelivering: Bool
        let watchedShare: Bool
    }

    /// Remote pictures only: local tiles and share-audio helper identities never count.
    static func remotePictures(_ tiles: [TileFact]) -> (cameras: Int, shares: Int) {
        var c = 0, s = 0
        for t in tiles where !t.isLocal && !ShareAudioHelper.isHelper(t.id) {
            if t.cameraDelivering { c += 1 }
            if t.watchedShare { s += 1 }
        }
        return (c, s)
    }

    struct Plan: Equatable {
        /// The AVPictureInPictureController may exist (created if missing, torn down if not).
        let controllerAlive: Bool
        /// iOS may start the window by itself when the app is left (only ever with `controllerAlive`).
        let autoStart: Bool
        /// An open window must be stopped right now.
        let stopWindow: Bool
        let reason: String
    }

    static func plan(remoteCameras: Int, watchedRemoteShares: Int, appForeground: Bool, windowOpen: Bool,
                     firstFrameSeen: Bool, msSinceLastFrame: Int64?, followingShare: Bool) -> Plan {
        let picture = remoteCameras > 0 || watchedRemoteShares > 0
        if windowOpen {
            // The 4 s stall grace of a camera that was just delivering lives in `closeOpen`; nothing else keeps a window up.
            let stop = PipPolicy.closeOpen(remotePicture: picture, isShare: followingShare, msSinceLastFrame: msSinceLastFrame, appInForeground: appForeground)
            let why = stop ? (appForeground ? "back in app" : picture ? "frames stalled" : "no remote picture") : "remote picture"
            return Plan(controllerAlive: !stop, autoStart: false, stopWindow: stop, reason: why)
        }
        let may = PipPolicy.mayStart(remotePicture: picture, pageVisible: true, isShare: followingShare,
                                     msSinceLastFrame: firstFrameSeen ? msSinceLastFrame : nil)
        return Plan(controllerAlive: may, autoStart: may, stopWindow: false,
                    reason: may ? "remote picture delivering" : picture ? "picture not painting yet" : "no remote picture")
    }
}

// MARK: ios-call-2 #6 — WHO the PiP window shows (owner 2026-11-20). Pure. Mirrors Android `PipSelector` (PipPolicy.kt,
// agent/android-call-2 f1f56ea9) rule for rule, so both phones pick the same person:
//
// 1. Candidates are only OTHER people's video: a remote camera that is on, or a remote screen share this phone is WATCHING (the
//    caller filters). Our own camera never counts. No candidate -> no PiP.
// 2. Shares outrank cameras: if any candidate is a share, only shares are considered.
// 3. A person's continuous speaking run (any pause starts a new run) that reaches 1 000 ms QUALIFIES once, at that moment; their
//    top-rank candidate then takes over, even from someone still talking. It keeps the window until another run qualifies (silence
//    and short bursts never switch it). Two runs qualifying in the same update: the one that started LATER wins (ties: earlier in
//    the candidate order). A run that qualified while its owner was outranked does not fire later.
// 4. No current pick (start, or the shown one left): the most recent speaker among the top rank (speaking now counts as now; the
//    room's lastSpokeAt fills in history), else the first candidate in the call's stable order.
// The window itself: if the last candidate goes the window closes at once (part C: no avatar card exists any more).

final class PipSelector {
    enum Kind: Equatable { case share, camera }
    struct Candidate: Equatable {
        let owner: String
        let kind: Kind
        var key: String { owner + (kind == .share ? "|Share" : "|Camera") }
    }

    let holdMs: Int64
    /// person -> when their current continuous speaking run began.
    private var runStart: [String: Int64] = [:]
    /// people whose current run has already qualified (it fires once).
    private var fired = Set<String>()
    private var lastSpoke: [String: Int64] = [:]
    private(set) var current: Candidate?

    init(holdMs: Int64 = 1_000) { self.holdMs = holdMs }

    /// A new call: forget everything.
    func reset() { runStart = [:]; fired = []; lastSpoke = [:]; current = nil }

    /// `candidates` in a stable order; `speaking` = people speaking at `now`; `spoke` = last-spoke times known from the room.
    @discardableResult
    func update(_ candidates: [Candidate], speaking: Set<String>, now: Int64, spoke: [String: Int64] = [:]) -> Candidate? {
        for id in Array(runStart.keys) where !speaking.contains(id) { runStart[id] = nil; fired.remove(id) }
        for id in speaking { if runStart[id] == nil { runStart[id] = now }; lastSpoke[id] = now }
        for (id, t) in spoke where t > 0 && t > (lastSpoke[id] ?? Int64.min) { lastSpoke[id] = t }

        let top = candidates.contains { $0.kind == .share } ? candidates.filter { $0.kind == .share } : candidates
        let newlyQualified = Set(speaking.filter { !fired.contains($0) && now - (runStart[$0] ?? now) >= holdMs })
        fired.formUnion(newlyQualified)
        if top.isEmpty { current = nil; return nil }
        if let c = current, !top.contains(c) { current = nil }

        // max by (runStart, then the EARLIER index on ties)
        func better(_ a: (Int, Candidate), _ b: (Int, Candidate), _ key: (Candidate) -> Int64) -> Bool {
            let ka = key(a.1), kb = key(b.1)
            return ka != kb ? ka > kb : a.0 < b.0
        }
        let takers = top.enumerated().filter { newlyQualified.contains($0.element.owner) && $0.element != current }.map { ($0.offset, $0.element) }
        if let t = takers.reduce(nil as (Int, Candidate)?, { best, x in best.map { better(x, $0, { self.runStart[$0.owner] ?? 0 }) ? x : $0 } ?? x }) {
            current = t.1; return t.1
        }
        if current == nil {
            let known = top.enumerated().filter { lastSpoke[$0.element.owner] != nil }.map { ($0.offset, $0.element) }
            let recent = known.reduce(nil as (Int, Candidate)?, { best, x in best.map { better(x, $0, { self.lastSpoke[$0.owner] ?? 0 }) ? x : $0 } ?? x })
            current = recent?.1 ?? top.first
        }
        return current
    }
}
