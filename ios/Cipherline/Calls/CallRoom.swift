import Foundation
import AVFoundation
import Combine
import CoreMotion
import LiveKit
import SwiftUI
import UIKit

/// One LiveKit room for a call, always end-to-end encrypted. Mirrors Android `calls/CallRoom.kt`.
///
/// Desktop parity (apps/desktop/src/utils/e2eeActivation.ts, e2eeKeyRing.ts):
///  - The room key is the RAW bytes of the base64 `call_key` (desktop atob's it into an
///    ArrayBuffer). `setKey(keyData:)` takes bytes; never the String overload.
///  - The frame key is derived with HKDF (salt `LKFrameEncryptionKey`). The Swift SDK defaults to
///    PBKDF2, and a KDF mismatch is a silent call, not an error.
///  - Desktop sends on key index 0 unless every peer advertises the `cl.ekr` key ring (we don't).
///  - FAIL CLOSED: `connect` refuses to run without a key; frames are discarded until a cryptor
///    is ready (`discardFrameWhenCryptorNotReady`).
///  - Camera publishes VP8 (unambiguous clear-prefix split; desktop e2eeSenderCodec.ts).
@MainActor
final class CallRoom: NSObject, ObservableObject, RoomDelegate {
    struct Tile: Identifiable {
        let id: String
        let name: String
        let isLocal: Bool
        var speaking: Bool
        let micMuted: Bool
        let video: VideoTrack?
        /// A frame cryptor reported OK for one of this participant's tracks.
        let encrypted: Bool
        /// Desktop CallEncryptionIndicator per person: pending ("Securing…"), ok, failed (frames
        /// that will not decrypt). Local is always ok.
        let e2ee: E2ee
        /// LiveKit ConnectionQuality (desktop ping / signal bars).
        let quality: Quality
        /// The tile shows a screen share (else the camera).
        let isShare: Bool
        /// Has a camera / share this viewer chose to hide (desktop "Hide Video").
        let videoHidden: Bool
        /// Publishes a camera or share (even when hidden here).
        let hasCamera: Bool
        /// LiveKit's last-spoke time (ms): orders big calls so the recent speakers stay in view.
        let lastSpokeAt: Int64
        /// Draw mirrored: only this device's FRONT camera (a back camera / a share is never mirrored).
        let mirror: Bool
        /// Participant-metadata flags (CallMeta): self-deafen and moderator state, in EVERY call kind.
        var deafened = false
        var serverMutedAudio = false
        var serverMutedVideo = false
        var serverMutedScreenShare = false
        var serverDeafened = false
        /// False for phones (they cannot draw annotation strokes back onto their own share).
        var canRenderAnnotations = true
        /// A live screen share this viewer has NOT chosen to watch (desktop ScreenShareGate).
        var shareGate = false
        /// Identities / names watching THIS person's share (derived from everyone's metadata).
        var viewers: [String] = []
        var viewerNames: [String] = []
        var sharing = false
        /// Per-tile Fill (true) / Fit (false) from the tile menu; nil = the layout default.
        var fill: Bool?
        /// Width / height of the picture shown for this person, when LiveKit knows it.
        var videoAspect: CGFloat?
        /// call-layouts: the camera on its own (also while `video` shows their share) and the watched share on its own —
        /// a sharer keeps a camera tile.
        var camera: VideoTrack?
        var screen: VideoTrack?
        var moderated: Bool { serverMutedAudio || serverMutedVideo || serverMutedScreenShare || serverDeafened }
    }

    enum E2ee { case pending, ok, failed }
    enum Quality { case excellent, good, poor, lost, unknown }

    enum Phase { case connecting, connected, reconnecting, ended }

    @Published private(set) var tiles: [Tile] = []
    @Published private(set) var phase: Phase = .connecting { didSet { settlePhaseShown(phase); if phase == .ended { shareAudioEvent(.callEnded); CallAudio.resetNormalizer() } } }
    /// Why LiveKit ended the room on its own (`DUPLICATE_IDENTITY`, …); nil while up or when we left ourselves. Set BEFORE `phase` flips to `.ended`.
    private(set) var disconnectReason: String?
    /// conn-stability (twin of CallRoom.kt `phaseShown`): what the screen SAYS. LiveKit reports `.reconnecting` for every signal blip; the label
    /// is shown only after 4.5 s without a break and stays at least 3 s once shown. Logic keeps using `phase`. WRITTEN BLIND (Mac unreachable).
    @Published private(set) var phaseShown: Phase = .connecting
    private var reconnectTask: Task<Void, Never>?
    private var shownReconnectingAt = Date.distantPast
    private func settlePhaseShown(_ p: Phase) {
        reconnectTask?.cancel()
        if p == .reconnecting {
            reconnectTask = Task { [weak self] in
                try? await Task.sleep(nanoseconds: 4_500_000_000)
                guard !Task.isCancelled, let self else { return }
                self.shownReconnectingAt = Date(); self.phaseShown = .reconnecting
            }
        } else if phaseShown == .reconnecting && p == .connected {
            let wait = max(0, 3.0 - Date().timeIntervalSince(shownReconnectingAt))
            reconnectTask = Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
                guard !Task.isCancelled, let self else { return }
                self.phaseShown = .connected
            }
        } else {
            phaseShown = p
        }
    }
    @Published private(set) var micOn = true
    @Published private(set) var cameraOn = false
    /// True while this phone publishes its screen (calls-os).
    @Published private(set) var screenOn = false { didSet { if oldValue != screenOn { audioWatch?.sharingChanged(screenOn) } } } // ios-share-audio-2: share = mix with other apps + the "Last screen share" record
    var pendingShare: ShareQualityIOS = .smooth
    /// Whether the room key is installed: nothing local is published without it.
    var hasKey: Bool { _hasKey }
    @Published private(set) var speaker = false
    /// Which camera publishes: self-view is mirrored for the FRONT camera only (like every phone).
    @Published private(set) var cameraFront = true
    /// When this device got into the room (the in-call timer), ms since 1970.
    @Published private(set) var connectedAtMs: Int64?

    private let keyProvider = BaseKeyProvider(options: KeyProviderOptions(
        sharedKey: true,
        ratchetSalt: "LKFrameEncryptionKey".data(using: .utf8)!,
        ratchetWindowSize: 0,
        failureTolerance: -1,
        keyRingSize: 16,
        discardFrameWhenCryptorNotReady: true,
        keyDerivationAlgorithm: .hkdf
    ))
    private(set) lazy var room: Room = Room(delegate: self, roomOptions: RoomOptions(
        defaultCameraCaptureOptions: CameraCaptureOptions(position: .front),
        defaultScreenShareCaptureOptions: ScreenShareCaptureOptions(useBroadcastExtension: true),
        defaultAudioCaptureOptions: CallAudio.micCaptureOptions(speaker: false),
        // ios-share-q: the phone's SHARE publishes at the SDK's suggested preset for a ~1920-px capture = 1080p / 15 fps / 2.5 Mbit
        // ceiling, but the frames the broadcast extension hands over are the screen's NATIVE size (up to 1125x2436 = 2.7 MP, more than
        // 1080p): ~0.06 bit/pixel, which is smeared text. `ShareSend.encoding` raises the ceiling to what desktop spends for the same
        // pixel count (ceiling only: the encoder spends what the picture needs). Camera options are untouched (`encoding` stays nil).
        defaultVideoPublishOptions: VideoPublishOptions(screenShareEncoding: ShareSend.encoding, preferredCodec: .vp8),
        // call-layouts: OFF (Android twin): the layout decides per tile what to receive (StageLayout.quality -> setVideoPlan);
        // with adaptive stream on, set(enabled:) / set(videoQuality:) are ignored and the SFU follows view visibility instead.
        adaptiveStream: false,
        dynacast: true,
        // lane annotation: encryptionOptions (not the deprecated e2eeOptions) so DATA packets are E2EE too (Swift SDK 2.18.0:
        // isDataChannelEncryptionEnabled = enabled && options != nil, and e2eeOptions leaves options nil). Media unchanged.
        encryptionOptions: EncryptionOptions(keyProvider: keyProvider)
    ))
    private var _hasKey = false
    /// share-audio: the remote PEOPLE. A phone's share-audio helper connection (`<userId>~share-audio`, `ShareAudioHelper`) is part of its
    /// sharer, never a person: every list, count, cue, roster and "alone" test reads this, not `room.remoteParticipants`.
    private var remotePeople: [RemoteParticipant] { room.remoteParticipants.values.filter { !ShareAudioHelper.isHelper($0.identity?.stringValue) } }
    private var e2ee: [String: E2EEState] = [:]
    private var deaf = false
    /// People whose camera / share this viewer hid (local only: they are not told).
    private var hiddenVideo = Set<String>()

    /// nil = every video visible (small calls). Else only these identities receive video.
    private var visibleVideo: Set<String>?

    /// Desktop "Hide Video": stop receiving this person's camera / share here. The publications are
    /// disabled so the bandwidth is saved too, and stay off when they re-subscribe.
    func setVideoHidden(id: String, hidden: Bool) {
        if hidden { hiddenVideo.insert(id) } else { hiddenVideo.remove(id) }
        applyVideoEnabled()
        refresh()
    }

    /// Large calls: only the tiles on screen receive video. Off-screen cameras / shares are
    /// disabled on the SFU (no forwarding, no decode) and come back when their tile scrolls / pages in.
    func setVisibleVideo(_ ids: Set<String>?) {
        if ids == visibleVideo { return }
        visibleVideo = ids
        applyVideoEnabled()
    }

    /// The person the PiP window shows: receives video even when their tile is off-page.
    private var pipVideo: String?
    func setPipVideo(_ id: String?) {
        if id == pipVideo { return }
        pipVideo = id
        applyVideoEnabled()
    }

    private func wantsVideoOff(_ id: String) -> Bool {
        hiddenVideo.contains(id) || (id != pipVideo && (visibleVideo.map { !$0.contains(id) } ?? false))
    }

    /// call-layouts: per item key ("<id>|Camera" / "<id>|Share") what to receive; nil = no plan yet.
    private var videoPlan: [String: StageLayout.Quality]?
    private var background = false
    private var applied: [String: StageLayout.Quality] = [:]
    /// calls-ux-2 (B1, Android CallRoom.freshUntil twin): a just-subscribed video the plan does not name yet is not switched off by it.
    private var freshUntil: [String: Date] = [:]
    /// The stage's main item key — what PiP shows.
    @Published var stageMain: String?

    func setVideoPlan(_ plan: [String: StageLayout.Quality]?) {
        if plan == videoPlan && visibleVideo == nil { return }
        videoPlan = plan; visibleVideo = nil
        applyVideoEnabled()
    }
    /// App in the background (not PiP): no remote video; audio continues.
    func setBackground(_ on: Bool) { if on != background { background = on; applyVideoEnabled() } }

    /// calls-ux-2 B2 (Android `leavePage`): leaving the call page (minimise) keeps what was on the stage at the LOW layer for
    /// 20 s instead of switching every picture off at once, so coming back shows them without waiting for the SFU to resume
    /// paused layers + a keyframe. After 20 s (still away) everything goes off as before. Returning cancels it.
    private var pageGen = 0
    func leavePage() {
        pageGen += 1
        let gen = pageGen
        if let plan = videoPlan { setVideoPlan(plan.mapValues { $0 == .off ? .off : .low }) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 20) { [weak self] in
            guard let self, self.pageGen == gen else { return }
            self.setVideoPlan([:])
        }
    }
    func returnToPage() { pageGen += 1 }

    private func applyVideoEnabled() {
        let mode = CallAudio.setting("voice.incoming_video_mode") ?? "auto"
        for p in remotePeople {
            guard let id = p.identity?.stringValue else { continue }
            for (pub, kind) in [(p.firstCameraPublication, StageLayout.Kind.camera), (p.firstScreenSharePublication, StageLayout.Kind.share)] {
                guard let r = pub as? RemoteTrackPublication else { continue }
                let pip = pipVideo == id
                var want: StageLayout.Quality
                if hiddenVideo.contains(id) { want = .off }
                else if background { want = pip ? .low : .off }
                else if let plan = videoPlan { want = plan[StageLayout.key(id, kind)] ?? .off }
                else { want = (visibleVideo == nil || visibleVideo!.contains(id)) ? .low : .off }
                if pip && want == .off { want = .low }
                want = StageLayout.incomingMode(want, mode)
                let sid = r.sid.stringValue
                if want == .off, let plan = videoPlan, plan[StageLayout.key(id, kind)] == nil, !hiddenVideo.contains(id), !background,
                   let until = freshUntil[sid], until > Date() { continue }
                if kind == .share {
                    // ios-share-q: a share that merely drops out of the plan for a moment (focus <-> grid, page flip, strip scroll) must
                    // not be switched OFF on the SFU: a resumed share shows nothing until the sharer's next keyframe, and a still screen
                    // has none to give (owner: "went black a couple of times, only in focus and grid, never fullscreen").
                    let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
                    let layoutOff = want == .off && !hiddenVideo.contains(id) && !background
                    if layoutOff {
                        // ios-call-2 #8 measurement: does recomposition ever drop a WATCHED share from the plan? (count in the hand-off)
                        if watching.contains(id) { NSLog("[shareplan] watched share not in plan (plan=\(videoPlan?.count ?? -1) items)") }
                        let since = shareOffSince[sid] ?? nowMs
                        shareOffSince[sid] = since
                        if ShareOffGrace.holds(sinceMs: since, nowMs: nowMs) {
                            want = .low
                            DispatchQueue.main.asyncAfter(deadline: .now() + ShareOffGrace.recheckSeconds) { [weak self] in self?.applyVideoEnabled() }
                        }
                    } else { shareOffSince[sid] = nil }
                    if want == .off { shareSig[sid] = nil; shareFitting.remove(sid); shareOffSince[sid] = nil }
                    else { applyShare(r, sid: sid, want: want); continue }
                }
                if applied[sid] == want { continue }
                applied[sid] = want
                Task {
                    try? await r.set(enabled: want != .off)
                    switch want {
                    case .low: try? await r.set(videoQuality: .low)
                    case .medium: try? await r.set(videoQuality: .medium)
                    case .high: try? await r.set(videoQuality: .high)
                    case .off: break
                    }
                }
            }
        }
    }

    // MARK: watched share: which copy to receive (ShareLayerPick / ShareQuiet; Android calls-4 twin)

    /// share track sid -> the picture as shown, device pixels.
    private var shareNeed: [String: (w: Int, h: Int)] = [:]
    /// share track sid -> what was last asked of the SFU ("WxH|quality").
    private var shareSig: [String: String] = [:]
    /// Shares whose last request was the fitted (on-screen size) one.
    private var shareFitting = Set<String>()
    private var shareQuiet: [String: ShareQuiet] = [:]
    private var shareWatch: [String: (watch: ShareFrameWatch, track: VideoTrack)] = [:]
    private var shareSend: [String: Task<Void, Never>] = [:]
    private var shareTick: Task<Void, Never>?
    /// ios-call-2 #8: when each stalled share stopped delivering (ms since 1970).
    private var shareStallSince: [String: Int64] = [:]
    /// Shares already switched off-and-on in the current stall (once per stall).
    private var shareReenabled = Set<String>()
    private var shareStallCount: [String: Int] = [:]
    private var shareStallReported: [String: Int64] = [:]
    /// Share publications the sharer muted (no frames expected).
    private var shareMuted: [String: Bool] {
        var out: [String: Bool] = [:]
        for p in remotePeople { if let pub = p.firstScreenSharePublication { out[pub.sid.stringValue] = pub.isMuted } }
        return out
    }
    /// share track sid -> when the plan first stopped naming it (see `ShareOffGrace`).
    private var shareOffSince: [String: Int64] = [:]
    /// share track sid -> what was last asked of the SFU ("WxH|quality"), for the call report (`rx_layer`).
    var shareLayerSigs: [String: String] { shareSig }

    /// `.high` (fullscreen / PiP), an unmeasured view, or a share whose lighter copy went quiet = the full layer;
    /// `.low` = the lighter copy; `.medium` = the SFU's pick for the picture as shown.
    private func applyShare(_ r: RemoteTrackPublication, sid: String, want: StageLayout.Quality) {
        var dims = Dimensions(width: 0, height: 0)
        var quality = VideoQuality.high
        if shareQuiet[sid]?.forced == true { /* full */ }
        else if want == .low { quality = .low }
        else if want == .medium, let n = shareNeed[sid] { dims = Dimensions(width: Int32(n.w), height: Int32(n.h)) }
        let fitting = dims.width > 0
        let sig = "\(dims.width)x\(dims.height)|\(quality)"
        if fitting { shareFitting.insert(sid) } else { shareFitting.remove(sid) }
        if shareSig[sid] == sig, let a = applied[sid], a != .off { applied[sid] = want; return }
        applied[sid] = want; shareSig[sid] = sig
        // One request at a time per share, in order: three settings messages that must not overtake each other.
        let prev = shareSend[sid]
        shareSend[sid] = Task {
            await prev?.value
            try? await r.set(enabled: true)
            // The SFU uses the dimensions when they are set and the quality otherwise, so the full / lighter request clears them.
            try? await r.set(preferredDimensions: dims)
            if !fitting { try? await r.set(videoQuality: quality) }
        }
    }

    /// A share tile's size on screen (points x scale = pixels): re-ask when the picture it shows changed enough to matter.
    func reportShareSize(trackSid: String?, viewW: Int, viewH: Int) {
        guard let trackSid else { return }
        var aspect: Double?
        for p in remotePeople {
            if let pub = p.firstScreenSharePublication, pub.sid.stringValue == trackSid, let d = pub.dimensions, d.height > 0 { aspect = Double(d.width) / Double(d.height) }
        }
        guard let need = ShareLayerPick.need(viewW: viewW, viewH: viewH, aspect: aspect) else { return }
        guard ShareLayerPick.changed(shareNeed[trackSid], need) else { return }
        shareNeed[trackSid] = need
        applyVideoEnabled()
    }

    private func watchShare(_ publication: RemoteTrackPublication) {
        let sid = publication.sid.stringValue
        guard shareWatch[sid] == nil, let track = publication.track as? VideoTrack else { return }
        let watch = ShareFrameWatch()
        shareWatch[sid] = (watch, track)
        shareQuiet[sid] = ShareQuiet()
        // Attaching a renderer blocks until WebRTC's worker thread takes it: never on the main thread.
        Task.detached { track.add(videoRenderer: watch) }
        guard shareTick == nil else { return }
        shareTick = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                guard let self, !Task.isCancelled else { return }
                if self.shareWatch.isEmpty { self.shareTick = nil; return }
                self.shareQuietTick()
            }
        }
    }

    private func unwatchShare(_ sid: String) {
        if let w = shareWatch.removeValue(forKey: sid) { Task.detached { w.track.remove(videoRenderer: w.watch) } }
        shareQuiet[sid] = nil; shareSig[sid] = nil; shareSend[sid] = nil; shareFitting.remove(sid); shareStallSince[sid] = nil // shareNeed stays: the tile reports a size once
    }

    private func shareQuietTick() {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        var changed = false
        for (sid, w) in shareWatch {
            let frames = w.watch.take()
            if frames == 0 { NSLog("[sharegap] tick0 sid=\(sid.suffix(6))") } // DEV count: a 1 s tick with no frame
            // ios-call-2 #8: a watched, subscribed, unmuted share that has gone more than 1 s without a frame is STALLED: recover at
            // once (the full layer — what full screen asks for, and full screen never went dark) and log numbers only.
            let gap = w.watch.msSinceFrame() ?? 0
            let live = applied[sid].map { $0 != .off } ?? false && !(shareMuted[sid] ?? false)
            if live && gap > ShareStall.thresholdMs && !DevHooks.shareOld {
                if shareStallSince[sid] == nil {
                    shareStallSince[sid] = now - gap
                    let fit = shareFitting.contains(sid)
                    NSLog("[sharegap] stall sid=\(sid.suffix(6)) gapMs=\(gap) fit=\(fit)")
                    // A still screen stalls every few seconds by design: one report row per share per 30 s, with the count.
                    shareStallCount[sid, default: 0] += 1
                    if now - (shareStallReported[sid] ?? 0) >= 30_000 {
                        shareStallReported[sid] = now
                        betaCallEvent(kind: "rx_share_stall", detailJson: "{\"gap_ms\":\(gap),\"fit\":\(fit),\"q\":\(applied[sid]?.rawValue ?? -1),\"n\":\(shareStallCount[sid] ?? 0)}", nowMs: now)
                    }
                    if fit { var q = shareQuiet[sid] ?? ShareQuiet(); q.forceFull(nowMs: now); shareQuiet[sid] = q; changed = true }
                } else if let since = shareStallSince[sid], now - since > ShareStall.reenableMs, !shareReenabled.contains(sid) {
                    // Still nothing after the full layer: switch the subscription off and on once — the SFU then asks the sharer
                    // for a keyframe (a decoder waiting for one after a pause never recovers on a still screen otherwise).
                    shareReenabled.insert(sid)
                    NSLog("[sharegap] re-enable sid=\(sid.suffix(6)) stalledMs=\(now - since)")
                    betaCallEvent(kind: "rx_share_reenable", detailJson: "{\"stalled_ms\":\(now - since)}", nowMs: now)
                    if let pub = remotePeople.compactMap({ $0.firstScreenSharePublication as? RemoteTrackPublication }).first(where: { $0.sid.stringValue == sid }) {
                        let prev = shareSend[sid]
                        shareSend[sid] = Task { await prev?.value; try? await pub.set(enabled: false); try? await Task.sleep(nanoseconds: 150_000_000); try? await pub.set(enabled: true) }
                    }
                }
            } else if frames > 0, let since = shareStallSince.removeValue(forKey: sid) {
                shareReenabled.remove(sid)
                NSLog("[sharegap] resumed sid=\(sid.suffix(6)) stalledMs=\(now - since)")
                if now - since > ShareStall.reenableMs { betaCallEvent(kind: "rx_share_resume", detailJson: "{\"stalled_ms\":\(now - since)}", nowMs: now) }
            }
            if let size = w.watch.takeSize() { betaCallEvent(kind: "rx_share_size", detailJson: "{\"w\":\(size.w),\"h\":\(size.h),\"fit\":\(shareFitting.contains(sid))}", nowMs: now) }
            var q = shareQuiet[sid] ?? ShareQuiet()
            let step = q.step(fitting: shareFitting.contains(sid) && applied[sid] != .off && applied[sid] != nil, frames: frames, nowMs: now)
            shareQuiet[sid] = q
            switch step {
            case .none: break
            case .forceFull(let delivered):
                betaCallEvent(kind: "rx_full_layer", detailJson: "{\"k\":\"share\",\"delivered\":\(delivered)}", nowMs: now)
                changed = true
            case .retryFit: changed = true
            }
        }
        if changed { applyVideoEnabled() }
    }

    /// Deafen: every remote voice plays at volume 0 (new tracks too) until undeafened.
    /// A moderator deafened this phone: other people's MICROPHONES stop playing; share audio and video keep going.
    func setServerDeafened(_ on: Bool) { CallAudio.serverDeaf = on; applyDeafen() }

    private var fillOverride: [String: Bool] = [:]
    /// Desktop FillRow, per tile.
    func setFill(id: String, fill: Bool?) { fillOverride[id] = fill; refresh() }

    func setDeafened(_ on: Bool) {
        deaf = on
        applyDeafen()
        publishMeta(); refresh()
    }

    // MARK: participant metadata (CallMeta)

    /// Publisher identities whose screen share this phone chose to watch (published as `watching_shares`).
    /// Our profile picture id, written as `avatar_url` like desktop's avatar sync.
    private var ownAvatar: String?
    func setOwnAvatar(_ id: String?) { ownAvatar = id; publishMeta() }
    @Published private(set) var watching = Set<String>()
    @Published private(set) var ownMeta = CallMeta()
    private var viewerCues = ViewerCues()
    private var shareLostSince: [String: Date] = [:]

    /// Read-modify-write of our blob; keeps every key we do not own (the API's `server_*`).
    private func publishMeta() {
        guard phase != .ended, let next = CallMeta.merged(current: room.localParticipant.metadata, deafened: deaf, watching: watching, avatarUrl: ownAvatar,
                                                                                   shareAudioMixed: shareAudioMode == .mixed && screenOn) else { return }
        Task { try? await room.localParticipant.set(metadata: next) }
    }

    /// "Watch" (desktop ScreenShareGate): subscribe to the share (+ its audio) and tell the room.
    func watchShare(_ id: String) {
        watching.insert(id)
        setShareSubscribed(id, true)
        publishMeta(); refresh()
    }

    /// "Stop Watching" (desktop StopWatchingButton).
    func stopWatching(_ id: String) {
        declinedAutoWatch.insert(id) // an on-purpose stop sticks for that share (see autoWatchMixedShares)
        watching.remove(id)
        setShareSubscribed(id, false)
        publishMeta(); refresh()
    }

    /// Subscribe / unsubscribe the sharer's share (video + audio). share-audio: the sharer's helper connection's audio is part of
    /// the same share, so it follows Watch too (`enforceShareAudioGate` keeps it true to the rule when the helper joins late).
    private func setShareSubscribed(_ id: String, _ on: Bool) {
        for p in room.remoteParticipants.values where ShareAudioHelper.accountId(p.identity?.stringValue ?? "") == id {
            let helper = ShareAudioHelper.isHelper(p.identity?.stringValue)
            for pub in p.trackPublications.values {
                guard let r = pub as? RemoteTrackPublication, r.source == .screenShareVideo || r.source == .screenShareAudio, r.isSubscribed != on else { continue }
                // A helper's audio is only wanted while the share is up too.
                if helper && on && !ShareAudioHelper.wantsAudioSubscribed(ownerWatched: true, ownerSharing: ownerSharing(id)) { continue }
                Task { try? await r.set(subscribed: on) }
            }
        }
    }

    /// Sharers whose mixed-audio share this phone stopped watching on purpose: not auto-watched again until that share ends.
    private var declinedAutoWatch = Set<String>()

    /// Mixed-audio fallback: a sharer whose sound rides its microphone (metadata `share_audio_mixed`) cannot be gated by Watch, so its
    /// share is watched automatically instead of showing a click-to-watch button (owner 2026-11-23). Every refresh; idempotent.
    private func autoWatchMixedShares() {
        var live = Set<String>()
        for p in remotePeople {
            guard let id = p.identity?.stringValue else { continue }
            let sharing = p.firstScreenSharePublication != nil
            let mixed = CallMeta.parse(p.metadata).shareAudioMixed
            if sharing && mixed { live.insert(id) }
            if ShareAutoWatch.shouldAutoWatch(sharerMixed: mixed, sharing: sharing, watching: watching.contains(id), declined: declinedAutoWatch.contains(id)) {
                NSLog("[share-audio] sound is mixed into the mic: watching \(id.prefix(8))'s share automatically")
                watchShare(id)
            }
        }
        declinedAutoWatch = ShareAutoWatch.keepDeclined(declinedAutoWatch, live: live)
    }

    private func ownerSharing(_ id: String) -> Bool {
        remotePeople.contains { $0.identity?.stringValue == id && $0.firstScreenSharePublication != nil }
    }

    /// share-audio: the Watch gate for every helper's share audio, re-asserted on each refresh (idempotent): subscribed exactly when
    /// this viewer watches the sharer AND the share is up; unsubscribed on Stop Watching, share end, or an unwatched helper joining.
    private var shareAudioPending = Set<String>()
    private func enforceShareAudioGate() {
        let me = room.localParticipant.identity?.stringValue
        var sharing = Set<String>()
        for p in remotePeople { if let id = p.identity?.stringValue, p.firstScreenSharePublication != nil { sharing.insert(id) } }
        for p in room.remoteParticipants.values {
            guard let hid = p.identity?.stringValue, ShareAudioHelper.isHelper(hid) else { continue }
            for pub in p.trackPublications.values {
                guard let r = pub as? RemoteTrackPublication, r.source == .screenShareAudio else { continue }
                let want = ShareAudioHelper.shareAudioWanted(identity: hid, watching: watching, sharing: sharing, selfId: me)
                let sid = r.sid.stringValue
                guard r.isSubscribed != want, !shareAudioPending.contains(sid) else { continue }
                shareAudioPending.insert(sid)
                NSLog("[share-audio] gate owner=\(ShareAudioHelper.accountId(hid).prefix(8)) watched=\(watching.contains(ShareAudioHelper.accountId(hid))) sharing=\(sharing.contains(ShareAudioHelper.accountId(hid))) -> subscribed=\(want)")
                Task { @MainActor in
                    try? await r.set(subscribed: want)
                    self.shareAudioPending.remove(sid)
                    self.applyDeafen()
                }
            }
        }
    }

    private func pruneWatching() {
        let now = Date()
        for id in watching {
            let p = remotePeople.first { $0.identity?.stringValue == id }
            if p?.firstScreenSharePublication != nil { shareLostSince[id] = nil; continue }
            let since = shareLostSince[id] ?? now
            shareLostSince[id] = since
            if now.timeIntervalSince(since) > 6 { shareLostSince[id] = nil; watching.remove(id); publishMeta() }
        }
    }

    /// Streamer-only chime when somebody starts / stops watching OUR share (desktop reduceViewerCues).
    private func sharerCues() {
        guard let me = room.localParticipant.identity?.stringValue else { return }
        let epoch = screenOn ? "\(room.localParticipant.firstScreenSharePublication?.sid.stringValue ?? "pending"):\(phase == .reconnecting ? "recon" : "live")" : ""
        let v = remotePeople.compactMap { r -> String? in
            guard let rid = r.identity?.stringValue, CallMeta.parse(r.metadata).watching.contains(me) else { return nil }
            return rid
        }
        for c in viewerCues.reduce(epoch: epoch, viewers: v, nowMs: Date().timeIntervalSince1970 * 1000) {
            CallSounds.play(c == .start ? .viewerJoin : .viewerLeave)
        }
    }

    nonisolated func room(_ room: Room, participant: Participant, didUpdateMetadata metadata: String?) {
        Task { @MainActor in
            // Our own blob changed (the API wrote a moderator flag, or our echo landed): re-assert our keys.
            if participant === self.room.localParticipant { self.publishMeta() }
            self.refresh()
        }
    }

    private func applyDeafen() { CallAudio.applyVolumes(room, deaf: deaf) }

    /// Re-apply output volume x per-person volume / mute (after a change in the tile menu).
    func reapplyVolumes() { applyDeafen() }

    /// Install (or replace) the room key. `raw` is the decoded `call_key`. Desktop installs every
    /// epoch at its ring slot AND at index 0 and sends at 0 unless every peer advertises `cl.ekr`.
    func setKey(_ raw: Data, ringIndex: Int32 = 0) {
        precondition(!raw.isEmpty, "empty call key")
        if ringIndex != 0 { keyProvider.setKey(keyData: raw, index: ringIndex) }
        keyProvider.setKey(keyData: raw, index: 0)
        callKeyData = raw
        lastRingIndex = ringIndex
        _hasKey = true
        shareConn?.setKey(raw, ringIndex: ringIndex) // share-audio: the helper's viewers decrypt with the same key
    }
    private var lastRingIndex: Int32 = 0

    // Custom entrance sounds ride the data channel (EntranceTransport). Written blind.
    private(set) var callKeyData: Data?
    var localIdentity: String? { room.localParticipant.identity?.stringValue }
    var entranceTransport: EntranceTransport?
    var annotationTransport: AnnotationTransport? // lane annotation
    func publishData(_ data: Data, topic: String, to identities: [String]) async -> Bool {
        let opts = DataPublishOptions(destinationIdentities: identities.map { Participant.Identity(from: $0) }, topic: topic, reliable: true)
        return (try? await room.localParticipant.publish(data: data, options: opts)) != nil
    }
    nonisolated func room(_ room: Room, participant: RemoteParticipant?, didReceiveData data: Data, forTopic topic: String, encryptionType: EncryptionType) {
        guard let id = participant?.identity?.stringValue, !ShareAudioHelper.isHelper(id) else { return }
        Task { @MainActor in
            if topic == annotTopic() { self.annotationTransport?.onData(sender: id, payload: data); return }
            await self.entranceTransport?.onData(sender: id, topic: topic, payload: data)
        }
    }

    /// LiveKit identities are user ids; the core needs the roster to answer key requests.
    func participantUserIds() -> [String] {
        ([room.localParticipant.identity?.stringValue] + remotePeople.map { $0.identity?.stringValue }).compactMap { $0 }
    }

    /// `publishMic` false = listen-only (CONNECT without SPEAK: the token has no microphone grant,
    /// and publishing it would make LiveKit fail the whole join — desktop CallPane.listenOnly).
    func connect(url: String, token: String, video: Bool, publishMic: Bool = true) async throws {
        guard hasKey else { throw NSError(domain: "CallRoom", code: 1, userInfo: [NSLocalizedDescriptionKey: "refusing to join a call without its key"]) }
        // L-8: the LiveKit address comes from the server: wss only, on this deployment's own domain (dev's loopback redirect below excepted).
        guard ApiEnv.base.contains("127.0.0.1") || LinkGuard.liveKitURLAllowed(url) else { throw NSError(domain: "CallRoom", code: 2, userInfo: [NSLocalizedDescriptionKey: "refusing to join a call on an unexpected server"]) }
        CallAudio.configure() // NS / AEC / AGC + input volume and gate from Settings
        #if DEBUG
        SpeakingFast.enabled = Core.shared.engine.setting(key: "dev.speaking_slow") != "true"
        #endif
        SpeakingFast.clear(); SpeakingFast.listener = { [weak self] in self?.onFastSpeaking() }
        observeBroadcast()
        // ios-call-2 #3 (owner: "Apple's mute sound plays over ours"): LiveKit's default mute mode flips AVAudioEngine's
        // `isVoiceProcessingInputMuted`, and iOS answers THAT with its own mute / unmute sound effect. `.inputMixer` silences the
        // mic at LiveKit's input mixer instead (no session change, no system sound); our CallSounds cue stays the only one.
        do { try AudioManager.shared.set(microphoneMuteMode: .inputMixer) } catch { NSLog("CallRoom: mute mode inputMixer failed: \(error)") }
        NSLog("CallRoom: mic mute mode = \(AudioManager.shared.microphoneMuteMode)")
        // DEV builds (API on the tunnelled loopback): the API hands out wss://rtc.cipherline.chat, which
        // is PRODUCTION. Signal straight to the dev LiveKit through the same reverse tunnel (7880).
        let target = ApiEnv.base.contains("127.0.0.1") ? "ws://127.0.0.1:7880" : url
        let t0 = Date()
        do { try await room.connect(url: target, token: token) }
        catch { NSLog("CallRoom: connect FAILED after %.1fs: \(error) (callkit=\(CallKitBridge.enabled) engine=\(AudioManager.shared.engineAvailability))", Date().timeIntervalSince(t0)); throw error }
        NSLog("CallRoom: connected in %.1fs (callkit=\(CallKitBridge.enabled))", Date().timeIntervalSince(t0))
        // ios-calls-3 #5: the room is up; the CallKit audio machine decides what the engine does (it may still be waiting for didActivate).
        let callKitAudio = CallKitBridge.enabled && !AudioManager.shared.audioSession.isAutomaticConfigurationEnabled
        if callKitAudio { CallKitBridge.shared.audioEvent(.roomConnected) }
        // Push to talk: the mic exists but starts closed; listen-only never publishes it.
        let ptt = CallAudio.pttEnabled
        // No usable microphone (simulator, permission refused, route busy): join listening-only
        // rather than failing the whole call; the mic button still toggles.
        if publishMic {
            do { try await room.localParticipant.setMicrophone(enabled: !ptt); micOn = !ptt; if callKitAudio { CallKitBridge.shared.audioEvent(.micPublished) } }
            catch {
                // ios-calls-3 #5: with CallKit the engine may simply not be allowed yet (didActivate has not arrived): keep the wish,
                // the audio machine retries it on activation. Without CallKit this is the old "listen only" fallback.
                if callKitAudio { micWanted = !ptt; micOn = false; CallKitBridge.shared.audioEvent(.micPublishFailed) } else { micOn = false }
                NSLog("CallRoom: microphone unavailable: \(error) (callKitAudio=\(callKitAudio))")
            }
        } else { micOn = false }
        if video { try await setCamera(true) }
        // Every call starts on the loudspeaker (`AudioRoutePolicy`, owner 2026-11-21); the person's choice (iPhone / Speaker) then wins
        // for the rest of the call. Choosing iPhone clears the override (the earlier bug: it was never cleared, so the earpiece could not be picked).
        observeRoute()
        // ios-share-audio-2: survive another app making sound (interruption / media-services / route recovery) and record what a share does to the call's audio.
        if audioWatch == nil { let w = CallAudioWatch(call: self); audioWatch = w; w.start() }
        applyRoute("connect")
        // calls-3 #2: LiveKit's own audio session setup can move the route after connect — read it back 1 s and 4 s later.
        for d in [1.0, 4.0] { DispatchQueue.main.asyncAfter(deadline: .now() + d) { [weak self] in self?.verifyRoute("connected") } }
        applyDeafen()
        phase = .connected
        ShareAudioDebug.run("call") // DEBUG only: share-audio loopback next to the live call
        // lane annotation / ios-round-4: proof in the log that DATA packets (annotation, entrance sounds) are E2EE too, not just media.
        NSLog("CallRoom: connected e2ee media=\(room.e2eeManager != nil) dataChannel=\(room.e2eeManager?.isDataChannelEncryptionEnabled ?? false)")
        refresh()
    }

    /// ios-calls-3 #5: the person wants the microphone live (set when the first publish was refused while CallKit had not activated the session).
    private var micWanted = false

    /// The CallKit audio machine asks for the microphone again: a publish that was refused (or whose engine never started) before the
    /// session was active. Only when the person wants it live (not push-to-talk, not listen-only, not muted since).
    func retryMicAfterAudioActivation() async {
        guard phase == .connected || phase == .connecting, !isMicTurnedOffByPerson else { NSLog("[callkit-audio] retry mic skipped (person muted / not wanted)"); return }
        do {
            if let pub = room.localParticipant.localAudioTracks.first(where: { $0.source == .microphone }), !pub.isMuted {
                // Published and "live" but the engine did not start capture: mute -> unmute re-runs capture (exactly the person's old workaround, silently).
                try await room.localParticipant.setMicrophone(enabled: false)
                try await room.localParticipant.setMicrophone(enabled: true)
            } else {
                try await room.localParticipant.setMicrophone(enabled: true)
            }
            micOn = true; micWanted = false
            CallKitBridge.shared.audioEvent(.micPublished)
            NSLog("[callkit-audio] mic retry ok")
            refresh()
        } catch { NSLog("[callkit-audio] mic retry FAILED \(error)") }
    }
    private var isMicTurnedOffByPerson: Bool { !micWanted && !micOn }

    func setMic(_ on: Bool) async {
        micWanted = false
        _ = try? await room.localParticipant.setMicrophone(enabled: on); micOn = on; refresh()
    }

    func setCamera(_ on: Bool) async throws {
        // round 2: Settings › Voice & Video "Camera" (front / back) and "Camera quality" now apply (they were UI only on iOS).
        if on && !cameraOnceStarted { cameraFront = (Core.shared.engine.setting(key: "voice.camera") ?? "front") != "back" }
        // calls-3 (#3, Android twin): OFF unpublishes the camera track (its capturer goes with it); ON always builds a fresh one —
        // re-enabling the SAME capturer brought back a dead camera after the system had taken it away.
        if !on {
            cameraPausedForBackground = false
            cameraWatch.stop()
            setTorch(false)
            if let pub = room.localParticipant.localVideoTracks.first(where: { $0.source == .camera }) { try? await room.localParticipant.unpublish(publication: pub) }
            attachOrientation(false)
            cameraOn = false; refresh(); return
        }
        do {
            if let pub = room.localParticipant.localVideoTracks.first(where: { $0.source == .camera }) { try? await room.localParticipant.unpublish(publication: pub) }
            try await room.localParticipant.setCamera(enabled: true, captureOptions: Self.cameraOptions(front: cameraFront))
        } catch {
            cameraProblem = "start: \(type(of: error))"
            CallManager.shared.announce("Your camera couldn't start. Try turning it on again, or check that no other app is using it.")
            cameraOn = false; refresh(); throw error
        }
        attachOrientation(true)
        enableMultitaskingCamera()
        cameraOnceStarted = true
        cameraPausedForBackground = false
        cameraOn = true; refresh()
        cameraWatch.start() // ios-round-4: frames really arrive, or the watchdog rebuilds / gives up (CameraWatch.swift)
    }
    // MARK: ios-call-2 #7 — the camera with the app in the background

    /// iOS 18+ on iPhone (iOS 16+ iPad): `AVCaptureSession.isMultitaskingCameraAccessEnabled` lets a video-calling app keep its
    /// camera while its PiP window shows. Asked on every fresh camera track; false where unsupported (older iOS, the simulator).
    private(set) var cameraMultitasking = false
    /// The camera was muted because the app went to the background with no PiP window; peers see "camera off" until we return.
    private(set) var cameraPausedForBackground = false

    private func enableMultitaskingCamera() {
        guard let cap = (room.localParticipant.firstCameraVideoTrack as? LocalVideoTrack)?.capturer as? CameraCapturer else { cameraMultitasking = false; return }
        let supported = cap.isMultitaskingAccessSupported
        if supported { cap.isMultitaskingAccessEnabled = true }
        cameraMultitasking = supported && cap.isMultitaskingAccessEnabled
        NSLog("[cam] multitasking camera access supported=\(supported) enabled=\(cameraMultitasking)")
    }

    /// Background without PiP: MUTE the camera publication (peers show the person's camera-off state, never a frozen frame) and
    /// stop judging it. The UI keeps "camera on" — it is the person's choice, paused only by the system.
    func pauseCameraForBackground() async {
        guard cameraOn, !cameraPausedForBackground else { return }
        cameraPausedForBackground = true
        cameraWatch.stop()
        if let pub = room.localParticipant.localVideoTracks.first(where: { $0.source == .camera }) { try? await pub.mute() }
        NSLog("[cam] paused for background")
        refresh()
    }

    /// Back in front: a FRESH camera track (re-enabling the capturer the system took away brought back a dead camera before),
    /// which also restarts the no-frames watchdog.
    func resumeCameraAfterBackground() async {
        guard cameraPausedForBackground else { return }
        cameraPausedForBackground = false
        guard cameraOn else { return }
        NSLog("[cam] resuming after background")
        do { try await setCamera(true) } catch { NSLog("[cam] resume failed: \(error)") }
    }

    /// calls-3: the last camera failure (call stats).
    @Published private(set) var cameraProblem: String?
    /// ios-round-4: the camera no-frames watchdog (Android calls-3 follow-up twin).
    private(set) lazy var cameraWatch = CameraWatch(self)
    /// A camera problem for Call stats and the diagnostics' recent errors (Android `camera_problem` / `camera_failed`).
    func noteCameraProblem(_ stage: String, failed: Bool = false) {
        cameraProblem = failed ? "failed: \(stage)" : "restarted: \(stage)"
        BetaDiag.shared.report(failed ? "camera_failed" : "camera_problem", ["stage": stage])
    }

    // MARK: calls-3 (#8) — the back camera's torch while it sends
    @Published private(set) var torchOn = false
    private var cameraDevice: AVCaptureDevice? { ((room.localParticipant.firstCameraVideoTrack as? LocalVideoTrack)?.capturer as? CameraCapturer)?.device }
    var torchAvailable: Bool { cameraOn && !cameraFront && (cameraDevice?.hasTorch ?? false) }
    /// call-popups-dark: the camera a flip in flight is going to (nil when none) — the torch control follows the SELECTED camera
    /// at once instead of waiting for `switchCameraPosition()` to finish (`TorchControl`).
    @Published private(set) var flipTarget: Bool?
    /// The camera you selected: a flip in flight wins over the position the session reports.
    var selectedFront: Bool { TorchControl.selectedFront(actualFront: cameraFront, flipTarget: flipTarget) }
    /// This phone's back camera has a torch (a device fact; the back wide-angle camera is the one the capturer opens for `.back`).
    static let backHasTorch: Bool = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)?.hasTorch ?? false
    @discardableResult func setTorch(_ on: Bool) -> Bool {
        guard let d = cameraDevice, d.hasTorch, (!on || !cameraFront) else { torchOn = false; return !on }
        do { try d.lockForConfiguration(); d.torchMode = on ? .on : .off; d.unlockForConfiguration(); torchOn = on; return true }
        catch { torchOn = false; return false }
    }
    private var cameraOnceStarted = false
    private let orientationProcessor = SentOrientationProcessor()
    /// L9: the sent picture follows the phone with the rotation lock on (gravity, not UIDevice.orientation).
    private func attachOrientation(_ on: Bool) {
        if on, let cap = (room.localParticipant.firstCameraVideoTrack as? LocalVideoTrack)?.capturer as? CameraCapturer {
            orientationProcessor.front = { [weak self] in self?.cameraFront ?? true }
            orientationProcessor.start()
            cap.processor = orientationProcessor
        } else { orientationProcessor.stop() }
    }

    /// The capture size for `voice.camera_quality` (auto = 720p, the iOS default; 1440p asks the camera for its 16:9 1440 format).
    static func cameraOptions(front: Bool? = nil) -> CameraCaptureOptions {
        let st = Core.shared.engine
        let useFront = front ?? ((st.setting(key: "voice.camera") ?? "front") != "back")
        let dims: Dimensions = {
            switch st.setting(key: "voice.camera_quality") ?? "auto" {
            case "1440p": return .h1440_169
            case "1080p": return .h1080_169
            case "480p": return .h540_169
            default: return .h720_169
            }
        }()
        return CameraCaptureOptions(position: useFront ? .front : .back, dimensions: dims)
    }

    /// The in-call camera quality sheet: re-start a running camera with the new size.
    func applyCameraQuality() async {
        guard cameraOn else { return }
        _ = try? await room.localParticipant.setCamera(enabled: false)
        _ = try? await room.localParticipant.setCamera(enabled: true, captureOptions: Self.cameraOptions(front: cameraFront))
        refresh()
    }

    /// Start / stop sending this phone's screen (V7). E2EE: the room key provider wraps every local track,
    /// and this refuses outright without a key. The extension feeds frames from the broadcast process.
    /// ios-call-2 #2 (owner: "a second screenshare after stopping the first doesn't work"): ON is no longer driven from here —
    /// the ReplayKit picker starts the broadcast and `broadcastChanged(true)` publishes a FRESH track for it. OFF asks the
    /// extension to finish (else it kept running and the next "start" found a stale `isBroadcasting`) and unpublishes now.
    func setScreenShare(_ on: Bool) async {
        if on { return } // the picker starts a broadcast; see broadcastChanged
        if screenOn || shareTrackPublished { BroadcastManager.shared.requestStop() }
        await unpublishShare()
        screenOn = false
        refresh()
    }

    private var shareTrackPublished: Bool { room.localParticipant.localVideoTracks.contains { $0.source == .screenShareVideo } }
    private var broadcastSub: AnyCancellable?
    /// Bumped per broadcast start so a stop that overtakes a slow publish wins.
    private var broadcastGen = 0

    /// ios-call-2 #2: follow the broadcast extension ourselves (LiveKit's auto-publish off). LiveKit's own path re-used whatever
    /// screen-share publication was still there — after a stop from the system's red pill the publication outlived its broadcast
    /// (its receiver had closed), so the next broadcast was "published" into a dead capturer and peers saw nothing.
    func observeBroadcast() {
        guard broadcastSub == nil else { return }
        BroadcastManager.shared.shouldPublishTrack = false
        // dropFirst: the publisher replays its current (possibly stale) value on subscribe; only real start / stop notices count.
        broadcastSub = BroadcastManager.shared.isBroadcastingPublisher.dropFirst().receive(on: DispatchQueue.main).sink { [weak self] on in
            Task { @MainActor in await self?.broadcastChanged(on) }
        }
    }

    func broadcastChanged(_ on: Bool) async {
        broadcastGen += 1
        let gen = broadcastGen
        NSLog("[share] broadcast \(on ? "started" : "stopped") gen=\(gen) published=\(shareTrackPublished)")
        shareAudioEvent(.shareDown) // share-audio: a stop, or a new broadcast, always takes the previous helper down first
        guard on else {
            await unpublishShare(); screenOn = false; refresh(); CallManager.shared.reportMedia(); return
        }
        guard _hasKey, phase != .ended else { NSLog("[share] no key / call over: stopping the broadcast"); BroadcastManager.shared.requestStop(); return }
        await unpublishShare() // never re-use a publication from an earlier broadcast
        // ios-call-2 #10: the extension already scaled + paced the frames to this preset (it read the same app-group choice);
        // here the encoder gets the matching ceiling and what to keep when it must give (Smooth: frame rate, Sharp: resolution).
        let q = ShareQualityIOS.current.preset
        let opts = ScreenShareCaptureOptions(dimensions: Dimensions(width: Int32(q.longEdge), height: Int32(q.longEdge * 9 / 16)), fps: q.fps,
                                             useBroadcastExtension: true, useScreenCaptureKit: false)
        let track = await LocalVideoTrack.createBroadcastScreenCapturerTrack(options: opts)
        guard gen == broadcastGen else { NSLog("[share] start overtaken by a stop"); return }
        do {
            // share-ramp: no LiveKit default "lighter copy" (half size, blocky); desktop's layer rule (`SharePreset.hasLowerLayer`).
            let lowLayers = q.hasLowerLayer
                ? [VideoParameters(dimensions: Dimensions(width: Int32(q.lowLayerLongEdge), height: Int32(q.lowLayerShortEdge)),
                                   encoding: VideoEncoding(maxBitrate: q.lowLayerBitrate, maxFps: q.lowLayerFps))]
                : []
            let pub = try await room.localParticipant.publish(videoTrack: track, options: VideoPublishOptions(
                screenShareEncoding: VideoEncoding(maxBitrate: q.maxBitrate, maxFps: q.fps),
                simulcast: q.hasLowerLayer, screenShareSimulcastLayers: lowLayers, preferredCodec: .vp8,
                degradationPreference: q.maintainsFramerate ? .maintainFramerate : .maintainResolution))
            guard gen == broadcastGen else { try? await room.localParticipant.unpublish(publication: pub); return }
            screenOn = true
            shareAudioEvent(.shareUp(hasKey: _hasKey)) // share-audio: request the helper grant once, the video is up
            NSLog("[share] published \(q.rawValue) \(q.longEdge)px \(q.fps)fps \(q.maxBitrate / 1000)kbps sid=\(pub.sid.stringValue.suffix(6))")
        } catch {
            NSLog("[share] publish failed: \(error)")
            BroadcastManager.shared.requestStop()
            screenOn = false
        }
        refresh(); CallManager.shared.reportMedia()
    }

    // MARK: ios-share-audio-2: recovery hooks + the share record

    private var audioWatch: CallAudioWatch?

    /// Re-run the microphone capture after the audio session / engine was taken away and given back (mute -> unmute, silently).
    /// Only when the person has the microphone on; a muted or listen-only phone stays that way.
    func restartMicCapture() async {
        guard phase == .connected, micOn else { return }
        do {
            try await room.localParticipant.setMicrophone(enabled: false)
            try await room.localParticipant.setMicrophone(enabled: true)
            NSLog("[audio-recovery] microphone capture restarted")
        } catch { NSLog("[audio-recovery] microphone restart failed: \(error)") }
    }

    /// What share audio is doing right now, in the record's fixed words (counts only).
    func shareAudioSnapshot() -> ShareAudioSnapshot {
        let d = ShareDiagMap.describe(shareAudioState, mixedActive: mixedFeed != nil)
        var snap = ShareAudioSnapshot(mode: d.mode, reason: d.reason, helperState: d.helper)
        if let c = shareConn, let st = c.feedStats {
            snap.helperPackets = st.packets; snap.helperUnreadable = st.unreadable; snap.helperSamples = st.written
            snap.helperDropped = st.dropped; snap.helperUnderruns = st.underruns
        }
        if let m = mixedFeed { snap.mixedPackets = m.packets; snap.mixedUnreadable = m.unreadable; snap.mixedFrames = m.frames }
        return snap
    }

    // MARK: share audio (iPhone sender): its own E2EE connection, Watch-gated on the viewer side (docs/specs/ios-share-audio-fork.md)

    private var shareAudioState: ShareAudioLifecycle.State = .idle
    private var shareConn: ShareAudioConn?
    private var shareAudioGen = 0
    private var shareAudioWork: Task<Void, Never>?
    private var shareAudioStop: Task<Void, Never>?
    /// What the share's audio does now (`.helper` = it rides its own connection; `.off` = not sent, today's production behaviour).
    /// What the share's audio does now: `.helper` = its own connection; `.mixed` = the fallback (mixed into the mic); `.off` = not sent.
    var shareAudioMode: ShareAudioMode {
        if case .live = shareAudioState { return .helper }
        return mixedFeed != nil ? .mixed : .off
    }

    func shareAudioEvent(_ e: ShareAudioLifecycle.Event) {
        let (next, actions) = ShareAudioLifecycle.reduce(shareAudioState, e)
        shareAudioState = next
        for a in actions { performShareAudio(a) }
        switch e { case .shareDown, .callEnded: stopMixedShareAudio(); default: break }
        // The helper is not available (flag off, refused, failed, lost twice): a share with sound beats a silent one.
        if case .off(let reason) = next, ShareAudioFallback.mixedAfter(reason) { startMixedShareAudio() }
    }

    // The fallback: the extension's app audio into the call's own microphone (ShareAudioMixed.swift).
    private var mixedFeed: ShareAudioMixedFeed?
    private var mixedWanted = false

    private func startMixedShareAudio() {
        guard !mixedWanted, screenOn, _hasKey else { return }
        mixedWanted = true
        // Wait for the helper's teardown first: its `stop()` detaches the tap, which must not take this one with it.
        let previous = shareAudioStop
        Task { @MainActor [weak self] in
            await previous?.value
            guard let self, self.mixedWanted, self.screenOn, self.mixedFeed == nil else { return }
            let feed = ShareAudioMixedFeed()
            self.mixedFeed = feed
            ShareAudioTap.shared.attach { p in feed.ingest(p) }
            NSLog("[share-audio] mixed fallback: share sound goes into the microphone track")
            self.publishMeta()
        }
    }

    private func stopMixedShareAudio() {
        mixedWanted = false
        guard let feed = mixedFeed else { return }
        ShareAudioTap.shared.detach()
        mixedFeed = nil
        NSLog("[share-audio] mixed fallback stopped: packets=\(feed.packets) unreadable=\(feed.unreadable)")
        publishMeta()
    }

    private func performShareAudio(_ a: ShareAudioLifecycle.Action) {
        switch a {
        case .log(let m): NSLog("[share-audio] \(m)")
        case .teardown:
            shareAudioGen += 1
            shareAudioWork?.cancel(); shareAudioWork = nil
            let c = shareConn; shareConn = nil
            let previous = shareAudioStop
            shareAudioStop = Task { @MainActor in await previous?.value; await c?.stop() }
        case .requestToken:
            shareAudioGen += 1
            let gen = shareAudioGen
            let name = room.name, me = localIdentity
            shareAudioWork = Task { @MainActor [weak self] in
                guard let name, !name.isEmpty else { self?.shareAudioFetched(.refused, gen: gen, userId: me, json: nil); return }
                var fetch = ShareAudioLifecycle.Fetch.refused
                var json: String?
                do {
                    let raw = try await Core.shared.engine.apiJson(method: "POST", path: "/calls/\(name)/share-audio-token", bodyJson: "{}")
                    fetch = .ok(raw); json = raw
                } catch ClError.Network { fetch = .network }
                catch is CancellationError { return }
                catch {
                    // `.Failed`: the server answered. 404 (no route / flag off), 429, 5xx...: final. 403 "Not sharing a screen": LiveKit has not
                    // listed our share yet: retried (`.notListed`), exactly as Android does.
                    var msg: String?
                    if case ClError.Failed(let m) = error { msg = m }
                    fetch = ShareAudioFetchClass.classify(network: false, message: msg)
                    ShareDiag.shared.update("helper token: \(fetch == .notListed ? "share not listed yet" : "server said no")") { _ in }
                }
                self?.shareAudioFetched(fetch, gen: gen, userId: me, json: json)
            }
        case .scheduleRetry(let after):
            let gen = shareAudioGen
            shareAudioWork = Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(after * 1_000_000_000))
                guard !Task.isCancelled, let self, gen == self.shareAudioGen else { return }
                self.shareAudioEvent(.retryDue)
            }
        case .connect(let grant):
            let gen = shareAudioGen
            guard let key = callKeyData else { shareAudioEvent(.connectResult(false)); return }
            let ring = lastRingIndex
            let target = ApiEnv.base.contains("127.0.0.1") ? "ws://127.0.0.1:7880" : grant.url
            let conn = ShareAudioConn { [weak self] in
                guard let self, self.shareConn != nil else { return }
                self.shareAudioEvent(.lost)
            }
            shareConn = conn
            let previous = shareAudioStop
            shareAudioWork = Task { @MainActor [weak self] in
                await previous?.value // a retry after a loss waits for the old helper to be gone
                var ok = false
                // The key as it is NOW: a rotation while this waited for the old helper's teardown reached no key provider yet.
                do { try await conn.start(grant: grant, target: target, key: self?.callKeyData ?? key, ringIndex: self?.lastRingIndex ?? ring); ok = true }
                catch { NSLog("[share-audio] connect failed: \(error)") }
                guard let self, gen == self.shareAudioGen else { await conn.stop(); return }
                self.shareAudioEvent(.connectResult(ok))
            }
        }
    }

    private func shareAudioFetched(_ fetch: ShareAudioLifecycle.Fetch, gen: Int, userId: String?, json: String?) {
        guard gen == shareAudioGen else { return }
        let url = ShareAudioGrant.parse(json, userId: userId)?.url
        let hostAllowed = url.map { ApiEnv.base.contains("127.0.0.1") || LinkGuard.liveKitURLAllowed($0) } ?? true
        shareAudioEvent(.fetched(fetch, userId: userId, hostAllowed: hostAllowed))
    }

    private func unpublishShare() async {
        for pub in room.localParticipant.localVideoTracks where pub.source == .screenShareVideo {
            try? await room.localParticipant.unpublish(publication: pub)
        }
    }

    func flipCamera() async {
        guard let track = room.localParticipant.firstCameraVideoTrack as? LocalVideoTrack,
              let capturer = track.capturer as? CameraCapturer else { return }
        setTorch(false) // calls-3 (#8): the torch goes off with a flip
        flipTarget = !cameraFront   // call-popups-dark: the controls follow the new camera now, not after the session switched
        if (try? await capturer.switchCameraPosition()) != nil { cameraFront.toggle(); cameraWatch.flipped(); refresh() }
        flipTarget = nil
    }

    /// The person's choice (in-app Speaker button, route sheet). Sticks until the call ends.
    /// ios-route: the toggle acts on the REAL route read from AVAudioSession right now (an indicator that disagreed with the sound made
    /// "tap to switch" do the wrong thing).
    func toggleSpeaker() {
        let word = Self.routeWord(AVAudioSession.sharedInstance().currentRoute.outputs.first?.portType)
        let out: AudioRoutePolicy.Output = (word == "wired" || word == "bluetooth") ? .external : (AudioRoutePolicy.Output(rawValue: word) ?? .unknown)
        let target = AudioRoutePolicy.toggleTarget(actual: out, wantsSpeaker: lastDecision.preferSpeaker)
        NSLog("[route] toggle actual=\(word) -> \(target.rawValue)")
        setSpeaker(target == .speaker)
    }

    func setSpeaker(_ on: Bool) {
        userChoice = on ? .speaker : .earpiece
        userChoiceAt = Date() // the indicator (`speaker`) is NOT set here: only verifyRoute sets it, from the real route
        // With a headset / AirPods connected the built-in output is only reachable by taking the built-in microphone as the input.
        if routeIsExternal(), let mic = AVAudioSession.sharedInstance().availableInputs?.first(where: { $0.portType == .builtInMic }) {
            try? AVAudioSession.sharedInstance().setPreferredInput(mic)
        }
        applyRoute("choice")
        // calls-3 (#2, Android twin): the indicator shows where the sound REALLY goes (read back from AVAudioSession), not the request.
        // ios-route: iOS / LiveKit can finish moving the route well after 0.35 s on newer iPhones: read it back several times.
        for d in [0.35, 1.2, 3.0] { DispatchQueue.main.asyncAfter(deadline: .now() + d) { [weak self] in self?.verifyRoute("select") } }
    }

    // MARK: ios-audio-route — one decision (`AudioRoutePolicy`), applied the same way everywhere
    /// nil until the person picks; then it wins until the call ends.
    private var userChoice: AudioRoutePolicy.Choice?
    private var lastDecision = AudioRoutePolicy.decide(userChoice: nil, external: false)
    private var lastApplyAt = Date.distantPast
    private var userChoiceAt = Date.distantPast
    private var routePoll: Task<Void, Never>?
    private var reapplyStamps: [Date] = []
    /// The session mode the current route decision wants (CallKit's configure step must not undo it).
    var routeMode: AudioRoutePolicy.Mode { lastDecision.mode }
    /// What the call asked for (Call stats shows it in red when the real route differs).
    var speakerAsked: Bool { lastDecision.preferSpeaker }
    @Published private(set) var actualRoute = "unknown"
    private var routeObserver: NSObjectProtocol?
    private var activateObserver: NSObjectProtocol?

    static func routeWord(_ port: AVAudioSession.Port?) -> String {
        switch port {
        case .some(.builtInSpeaker): return "speaker"
        case .some(.builtInReceiver): return "earpiece"
        case .some(.headphones), .some(.usbAudio), .some(.lineOut): return "wired"
        case .some(.bluetoothHFP), .some(.bluetoothA2DP), .some(.bluetoothLE): return "bluetooth"
        case .some(.carAudio), .some(.airPlay), .some(.HDMI): return "wired"
        default: return "unknown"
        }
    }

    private func routeIsExternal() -> Bool { callExternalRouteAvailable() }

    /// Remote camera / share on this phone (the same test CallManager.trackDevice uses).
    private var watchingVideo: Bool { tiles.contains { !$0.isLocal && ($0.hasCamera || $0.sharing || $0.camera != nil || $0.screen != nil) } }

    /// Decide and apply. Idempotent; called on connect, on a choice, after CallKit activates the session and after a route
    /// change that moved the built-in output. Video state never moves the route (every call starts on the loudspeaker).
    func applyRoute(_ why: String) {
        let d = AudioRoutePolicy.decide(userChoice: userChoice, external: routeIsExternal(), voiceProcessing: CallAudio.voiceProcessingWanted)
        lastDecision = d
        lastApplyAt = Date()
        let s = AVAudioSession.sharedInstance()
        if AudioManager.shared.audioSession.isAutomaticConfigurationEnabled {
            // Part D: LiveKit picks the session for the route itself: speaker -> videoChat + defaultToSpeaker (loud hands-free tuning; the media
            // presets without voice processing), receiver -> voiceChat without defaultToSpeaker. The explicit override below stays on top.
            AudioManager.shared.isSpeakerOutputPreferred = d.speakerTuned
        } else {
            // CallKit owns the session: the mode is ours to keep, per route.
            if s.mode.rawValue != Self.avModeName(d.mode) || s.categoryOptions.contains(.mixWithOthers) != CallSessionMix.wanted { CallKitBridge.configureSession(d.mode) }
        }
        var overrideErr: String?
        do { try s.overrideOutputAudioPort(d.overrideSpeaker ? .speaker : .none) } catch { overrideErr = "\(error)" }
        let o = s.currentRoute.outputs.first?.portType.rawValue ?? "none"
        NSLog("[route] apply why=\(why) choice=\(userChoice?.rawValue ?? "none") ext=\(routeIsExternal()) -> preferSpeaker=\(d.preferSpeaker) mode=\(d.mode.rawValue) override=\(d.overrideSpeaker ? "speaker" : "none") | session cat=\(s.category.rawValue) mode=\(s.mode.rawValue) opts=\(s.categoryOptions.rawValue) out=\(o)\(overrideErr.map { " overrideErr=\($0)" } ?? "")")
        logAudioLevel("apply:\(why)")
        CallAudio.reapplyProcessing(room, speaker: d.preferSpeaker) // audio engine v2: echo cancellation is forced on at the loudspeaker
    }

    private static func avModeName(_ m: AudioRoutePolicy.Mode) -> String {
        switch m { case .voiceChat: return AVAudioSession.Mode.voiceChat.rawValue; case .videoChat: return AVAudioSession.Mode.videoChat.rawValue; case .default: return AVAudioSession.Mode.default.rawValue }
    }

    /// `[audio-level]`: everything that decides how loud other people are, in one line (call start + every route apply / change).
    func logAudioLevel(_ why: String) {
        let s = AVAudioSession.sharedInstance()
        var vols: [String] = []
        for p in room.remoteParticipants.values {
            let id = p.identity?.stringValue ?? ""
            for pub in p.audioTracks {
                let v = (pub.track as? RemoteAudioTrack)?.volume ?? -1
                vols.append("\(id.prefix(6))\(ShareAudioHelper.isHelper(id) ? "~h" : "")/\(pub.source == .screenShareAudio ? "share" : "mic")=\(String(format: "%.2f", v))")
            }
        }
        NSLog("[audio-level] \(why) cat=\(s.category.rawValue) mode=\(s.mode.rawValue) opts=\(s.categoryOptions.rawValue) out=\(s.currentRoute.outputs.first?.portType.rawValue ?? "none") sysVol=\(String(format: "%.2f", s.outputVolume)) vpBypassed=\(AudioManager.shared.isVoiceProcessingBypassed) master=\(CallAudio.num("voice.speaker_volume", 100))% deaf=\(deaf) tracks=[\(vols.joined(separator: " "))]")
    }

    private func observeRoute() {
        guard routeObserver == nil else { return }
        routeObserver = NotificationCenter.default.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] n in
            let raw = (n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt).flatMap(AVAudioSession.RouteChangeReason.init(rawValue:))
            let reason: AudioRoutePolicy.ChangeReason
            switch raw {
            case .some(.override): reason = .override
            case .some(.categoryChange): reason = .categoryChange
            case .some(.newDeviceAvailable): reason = .newDevice
            case .some(.oldDeviceUnavailable): reason = .oldDevice
            default: reason = .other
            }
            Task { @MainActor in self?.verifyRoute("system", reason: reason) }
        }
        // ios-route: a route change that never posts a notification (engine restart on newer iPhones) must not leave a stale indicator.
        routePoll?.cancel()
        routePoll = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_500_000_000)
                guard let self, self.phase != .ended else { return }
                let out = Self.routeWord(AVAudioSession.sharedInstance().currentRoute.outputs.first?.portType)
                if out != self.actualRoute { self.verifyRoute("poll") }
            }
        }
        // CallKit hands the session over (or takes it back): the override does not survive a deactivation.
        activateObserver = NotificationCenter.default.addObserver(forName: CallKitBridge.audioSessionActivated, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in self?.applyRoute("callkit-activated") }
        }
    }

    func verifyRoute(_ why: String, reason: AudioRoutePolicy.ChangeReason = .other) {
        let port = AVAudioSession.sharedInstance().currentRoute.outputs.first?.portType
        let word = Self.routeWord(port)
        actualRoute = word
        // ios-route: the indicator is the real output; a transitional/unknown read keeps what is shown.
        let outForIndicator: AudioRoutePolicy.Output = (word == "wired" || word == "bluetooth") ? .external : (AudioRoutePolicy.Output(rawValue: word) ?? .unknown)
        if let isSpk = AudioRoutePolicy.indicatorIsSpeaker(output: outForIndicator) { speaker = isSpk }
        // Proximity follows route + every kind of video: CallManager.trackDevice (ProximityPolicy), not this.
        NSLog("[route] read why=\(why) reason=\(reason.rawValue) wants=\(lastDecision.preferSpeaker ? "speaker" : "earpiece") actual=\(word)")
        logAudioLevel("read:\(why)")
        guard phase != .ended else { return }
        let out: AudioRoutePolicy.Output = (word == "wired" || word == "bluetooth") ? .external : (AudioRoutePolicy.Output(rawValue: word) ?? .unknown)
        let ms = Int(Date().timeIntervalSince(lastApplyAt) * 1000)
        switch AudioRoutePolicy.onRouteChange(output: out, reason: reason, wantsSpeaker: lastDecision.preferSpeaker, msSinceOurApply: ms, msSinceUserChoice: Int(min(Date().timeIntervalSince(userChoiceAt) * 1000, 1e9))) {
        case .none: break
        case let .adopt(c):
            // The system call screen's speaker button / Control Center moved it: that IS the person's choice now.
            userChoice = c
            lastDecision = AudioRoutePolicy.decide(userChoice: c, external: routeIsExternal())
            NSLog("[route] adopted system choice=\(c.rawValue)")
        case .reapply:
            let now = Date()
            reapplyStamps = reapplyStamps.filter { now.timeIntervalSince($0) * 1000 < Double(AudioRoutePolicy.reapplyWindowMs) }
            guard reapplyStamps.count < AudioRoutePolicy.maxReapplies else { NSLog("[route] reapply suppressed (flapping)"); return }
            reapplyStamps.append(now)
            applyRoute("reapply:\(why)")
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in self?.verifyRoute("recheck") }
        }
    }

    func leave() async {
        guard phase != .ended else { return }
        phase = .ended
        if screenOn || shareTrackPublished { BroadcastManager.shared.requestStop() } // ios-call-2: the red pill must not outlive the call
        shareAudioEvent(.callEnded)
        await shareAudioStop?.value // share-audio: the helper goes first, then the call's own room (below)
        broadcastSub = nil
        cameraWatch.stop()
        shareTick?.cancel(); shareTick = nil
        for sid in Array(shareWatch.keys) { unwatchShare(sid) }
        UIDevice.current.isProximityMonitoringEnabled = false
        for o in [routeObserver, activateObserver] { if let o { NotificationCenter.default.removeObserver(o) } }
        routeObserver = nil; activateObserver = nil
        routePoll?.cancel(); routePoll = nil
        audioWatch?.stop(); audioWatch = nil
        SpeakingFast.listener = nil; fastWatchdog?.cancel(); fastWatchdog = nil; SpeakingFast.clear()
        CallAudio.teardown()
        await room.disconnect()
    }

    // MARK: RoomDelegate (called off the main actor)

    nonisolated func room(_ room: Room, didUpdateConnectionState connectionState: ConnectionState, from oldConnectionState: ConnectionState) {
        Task { @MainActor in
            switch connectionState {
            case .reconnecting: if self.phase != .ended { self.phase = .reconnecting }
            case .connected: if self.phase != .ended { self.phase = .connected }
            case .disconnected:
                // LiveKit reports the REASON in `didDisconnectWithError`, a beat after this callback. Flipping to `.ended` here would
                // hand the manager a room with no reason (DUPLICATE_IDENTITY must close quietly, not offer a rejoin), so an
                // involuntary disconnect waits briefly for it; a failed connect (nothing to explain) and our own leave() end at once.
                if oldConnectionState == .connecting || self.phase == .ended { self.phase = .ended }
                else {
                    try? await Task.sleep(nanoseconds: 400_000_000)
                    if self.phase != .ended { self.phase = .ended }
                }
            default: break
            }
            self.refresh()
        }
    }

    nonisolated func room(_ room: Room, didDisconnectWithError error: LiveKitError?) {
        let name: String? = error.map { $0.type == .duplicateIdentity ? "DUPLICATE_IDENTITY" : String(describing: $0.type) }
        Task { @MainActor in
            guard self.phase != .ended else { return }
            self.disconnectReason = name
            self.phase = .ended
        }
    }

    nonisolated func room(_ room: Room, trackPublication: TrackPublication, didUpdateE2EEState state: E2EEState) {
        let sid = trackPublication.sid
        Task { @MainActor in
            // TrackPublication.participant is internal: find the owner by track sid.
            let owners: [Participant] = [self.room.localParticipant] + Array(self.room.remoteParticipants.values)
            if let who = owners.first(where: { $0.trackPublications[sid] != nil })?.identity?.stringValue {
                // share-audio: a helper's decrypt state is not the person's (the sharer's own tile must not turn "securing" / failed because of it).
                if ShareAudioHelper.isHelper(who) { NSLog("[share-audio] e2ee state=\(state) for the helper's track") }
                else { self.e2ee[who] = state }
            }
            self.refresh()
        }
    }

    nonisolated func room(_ room: Room, participantDidConnect participant: RemoteParticipant) {
        let id = participant.identity?.stringValue
        Task { @MainActor in
            if ShareAudioHelper.isHelper(id) { NSLog("[share-audio] helper connected owner=\(ShareAudioHelper.accountId(id ?? "").prefix(8)) (hidden)") }
            self.refresh()
        }
    }
    nonisolated func room(_ room: Room, participantDidDisconnect participant: RemoteParticipant) {
        let id = participant.identity?.stringValue
        Task { @MainActor in self.refresh(); if let id, !ShareAudioHelper.isHelper(id) { self.annotationTransport?.participantLeft(id) } }
    }
    nonisolated func room(_ room: Room, didUpdateSpeakingParticipants participants: [Participant]) { Task { @MainActor in self.refresh() } }
    nonisolated func room(_ room: Room, participant: RemoteParticipant, didSubscribeTrack publication: RemoteTrackPublication) {
        let id = participant.identity?.stringValue
        Task { @MainActor in
            // Screen shares are opt-in to VIEW (desktop ScreenShareGate): LiveKit auto-subscribes, so drop an unwatched one at once.
            // share-audio: a helper's audio is accounted under its SHARER (`accountId`) and also needs that share to be up.
            if (publication.source == .screenShareVideo || publication.source == .screenShareAudio), let id, !self.watching.contains(ShareAudioHelper.accountId(id)) {
                try? await publication.set(subscribed: false)
            } else if let id, ShareAudioHelper.isHelper(id) {
                // A helper publishes share audio only: anything else is never played; the gate re-checks the share is up.
                if publication.source != .screenShareAudio { try? await publication.set(subscribed: false) } else { self.enforceShareAudioGate() }
            }
            self.applyDeafen()
            // A new camera / share gets the layout's decision at once (off screen = off, thumbnail = low layer).
            if publication.kind == .video {
                let sid = publication.sid.stringValue
                self.applied[sid] = nil
                if publication.source == .screenShareVideo { self.shareSig[sid] = nil; self.watchShare(publication) }
                self.freshUntil[sid] = Date().addingTimeInterval(2.5)
                self.applyVideoEnabled()
                Task { @MainActor in try? await Task.sleep(nanoseconds: 2_600_000_000); self.freshUntil[sid] = nil; self.applyVideoEnabled() }
            }
            self.refresh()
        }
    }
    nonisolated func room(_ room: Room, participant: Participant, didUpdateConnectionQuality connectionQuality: ConnectionQuality) { Task { @MainActor in self.refresh() } }
    nonisolated func room(_ room: Room, participant: RemoteParticipant, didUnsubscribeTrack publication: RemoteTrackPublication) {
        let sid = publication.sid.stringValue
        Task { @MainActor in self.unwatchShare(sid); self.refresh() }
    }
    nonisolated func room(_ room: Room, participant: Participant, trackPublication: TrackPublication, didUpdateIsMuted isMuted: Bool) { Task { @MainActor in self.refresh() } }

    private func tile(_ p: Participant, local: Bool) -> Tile {
        // ios-call-pass: before the room connects the local participant has no identity yet ("(you)" with a blank avatar).
        let id = p.identity?.stringValue ?? (local ? (Core.shared.me ?? "") : "")
        let cam = p.firstCameraPublication
        // A screen share wins the tile over the camera (phones only watch shares).
        let share = local ? nil : p.firstScreenSharePublication // never render our own screen back into our tile
        let hidden = !local && hiddenVideo.contains(id)
        let watched = watching.contains(id)
        let shareTrack = watched && share?.isMuted == false ? share?.track as? VideoTrack : nil
        let camTrack = cam?.isMuted == false ? cam?.track as? VideoTrack : nil
        let video: VideoTrack? = hidden ? nil : (shareTrack ?? camTrack)
        let state = e2ee[id]
        let ok = state == .ok || state == .key_ratcheted
        // Anything settled that is not OK (decryption / encryption failed, missing key, internal
        // error) is a failure; `.new` is "still securing". Matched by name so a case rename in the
        // SDK cannot break the build.
        let failed = state.map { s in let d = String(describing: s).lowercased(); return d.contains("fail") || d.contains("missing") || d.contains("error") } ?? false
        let quality: Quality
        switch p.connectionQuality {
        case .excellent: quality = .excellent
        case .good: quality = .good
        case .poor: quality = .poor
        case .lost: quality = .lost
        default: quality = .unknown
        }
        let meta = CallMeta.parse(p.metadata)
        let me = room.localParticipant.identity?.stringValue ?? ""
        var viewerIds = id.isEmpty ? [] : remotePeople.compactMap { r -> String? in
            guard let rid = r.identity?.stringValue, rid != id, CallMeta.parse(r.metadata).watching.contains(id) else { return nil }
            return rid
        }
        if !local && watched && !me.isEmpty { viewerIds.append(me) }
        viewerIds.sort()
        var t = Tile(
            id: id, name: p.name ?? id, isLocal: local, speaking: fastSpeaking(id, local: local, sfu: p.isSpeaking),
            micMuted: !p.isMicrophoneEnabled(),
            video: video,
            encrypted: ok,
            e2ee: local ? .ok : ok ? .ok : failed ? .failed : .pending,
            quality: quality,
            isShare: video != nil && shareTrack != nil && video === shareTrack,
            videoHidden: hidden && (cam != nil || share != nil),
            hasCamera: camTrack != nil || shareTrack != nil,
            lastSpokeAt: p.lastSpokeAt.map { Int64($0.timeIntervalSince1970 * 1000) } ?? 0,
            mirror: local && video != nil && !(shareTrack != nil && video === shareTrack) && cameraFront
        )
        t.deafened = local ? deaf : meta.deafened
        t.serverMutedAudio = meta.serverMutedAudio; t.serverMutedVideo = meta.serverMutedVideo
        t.serverMutedScreenShare = meta.serverMutedScreenShare; t.serverDeafened = meta.serverDeafened
        t.canRenderAnnotations = local ? false : meta.canRenderAnnotations
        t.shareGate = !local && share != nil && !watched
        t.viewers = viewerIds
        t.viewerNames = viewerIds.map { v in v == me ? "You" : (remotePeople.first { $0.identity?.stringValue == v }?.name ?? "Unknown") }
        t.sharing = local ? screenOn : share != nil
        t.fill = fillOverride[id]
        t.camera = hidden ? nil : camTrack
        t.screen = hidden ? nil : shareTrack
        if let d = (video != nil && shareTrack != nil && video === shareTrack ? share : cam)?.dimensions, d.width > 0, d.height > 0 { t.videoAspect = CGFloat(d.width) / CGFloat(d.height) }
        return t
    }

    // MARK: speaking-fast — the ring follows the audio (SpeakingFast); the SFU's smoothed flag is only the fallback

    private var lastSfu: [String: Bool] = [:]
    private var fastPosted = false
    private var fastWatchdog: Task<Void, Never>?

    private func fastSpeaking(_ id: String, local: Bool, sfu: Bool) -> Bool {
        if lastSfu[id] != sfu { lastSfu[id] = sfu; NSLog("[SpeakFast] sfu \(local ? "local" : String(id.prefix(4))) \(sfu ? "on" : "off")") }
        return SpeakingFast.effective(local ? SpeakingFast.local : id, sfu: sfu)
    }

    /// Audio thread: somebody's state changed. Coalesced to one main-actor pass.
    nonisolated private func onFastSpeaking() {
        Task { @MainActor [weak self] in
            guard let self, !self.fastPosted else { return }
            self.fastPosted = true
            await Task.yield()
            self.fastPosted = false
            self.applyFastSpeaking()
        }
    }

    /// Copy the current verdicts onto the existing tiles (no full rebuild).
    private func applyFastSpeaking() {
        guard phase != .ended else { return }
        var next = tiles
        var changed = false
        for i in next.indices {
            let t = next[i]
            let sfu = t.isLocal ? room.localParticipant.isSpeaking : (remotePeople.first { $0.identity?.stringValue == t.id }?.isSpeaking ?? false)
            let s = SpeakingFast.effective(t.isLocal ? SpeakingFast.local : t.id, sfu: sfu)
            if s != t.speaking { next[i].speaking = s; changed = true; NSLog("[SpeakFast] fast \(t.isLocal ? "local" : String(t.id.prefix(4))) \(s ? "on" : "off")") }
        }
        if changed { tiles = next }
        // Audio that stopped arriving (muted / paused track) sends no windows to release the ring: watch only while somebody is lit.
        if SpeakingFast.anySpeaking(), fastWatchdog == nil {
            fastWatchdog = Task { @MainActor [weak self] in
                while SpeakingFast.anySpeaking(), !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 50_000_000)
                    if SpeakingFast.pollAll() { self?.applyFastSpeaking() }
                }
                self?.fastWatchdog = nil
            }
        }
    }

    private func refresh() {
        guard phase != .ended else { return }
        ownMeta = CallMeta.parse(room.localParticipant.metadata)
        pruneWatching()
        autoWatchMixedShares()
        tiles = [tile(room.localParticipant, local: true)] + remotePeople.map { tile($0, local: false) }
        enforceShareAudioGate()
        // The timer starts when the call really connects: in the room AND someone else is in it — never
        // while it still says "Calling…" / "Waiting for others to join…" (ux-polish #2, Android twin).
        if connectedAtMs == nil, phase == .connected, !remotePeople.isEmpty {
            connectedAtMs = Int64(Date().timeIntervalSince1970 * 1000)
        }
        sharerCues()
        remoteTrackCues()
        longCall()
    }

    // MARK: remote camera / share cues (desktop callTrackCues + CallPane TrackCueController)

    private var cuesReadyAt: Date?
    private var seenCam: [String: Bool] = [:], seenShare: [String: Bool] = [:], shareGoneSince: [String: Date] = [:]

    private func remoteTrackCues() {
        let now = Date()
        if cuesReadyAt == nil, phase == .connected { cuesReadyAt = now.addingTimeInterval(1.5) }
        let ready = cuesReadyAt.map { now >= $0 } ?? false
        var ids = Set<String>()
        for p in remotePeople {
            guard let id = p.identity?.stringValue else { continue }
            ids.insert(id)
            let cam = p.firstCameraPublication.map { !$0.isMuted } ?? false
            let share = p.firstScreenSharePublication != nil
            let prevCam = seenCam.updateValue(cam, forKey: id)
            if ready, let prevCam, prevCam != cam { CallSounds.play(cam ? .cameraOn : .cameraOff) }
            if share {
                shareGoneSince[id] = nil
                if ready, seenShare[id] == false { CallSounds.play(.screenShareOn) }
                seenShare[id] = true
            } else if seenShare[id] == true {
                // A republish (change source / quality) drops the publication for a moment: only a share gone for a while ended.
                let since = shareGoneSince[id] ?? now
                shareGoneSince[id] = since
                if now.timeIntervalSince(since) >= 1.5 { shareGoneSince[id] = nil; seenShare[id] = false; if ready { CallSounds.play(.screenShareOff) } }
            } else { seenShare[id] = false }
        }
        seenCam = seenCam.filter { ids.contains($0.key) }; seenShare = seenShare.filter { ids.contains($0.key) }; shareGoneSince = shareGoneSince.filter { ids.contains($0.key) }
    }

    // Desktop CallMilestones: "Three hours in. Maybe stretch?", once per call, client clock only.
    private var longCallFired = false
    private func longCall() {
        guard !longCallFired, phase == .connected, let at = connectedAtMs, Int64(Date().timeIntervalSince1970 * 1000) - at >= 3 * 60 * 60 * 1000 else { return }
        longCallFired = true
        CallManager.shared.notice = "Three hours in. Maybe stretch?"
        CallSounds.play(.prompt)
    }
}



/// Rewrites a camera frame's rotation from the phone's gravity (CameraOrientation), so the picture we send follows how
/// the phone is held even with the rotation lock on. Leaves frames alone while undecided (flat / no sensor).
final class SentOrientationProcessor: VideoProcessor {
    private let motion = CMMotionManager()
    private var held: CameraOrientation.Held?
    private let lock = NSLock()
    var front: () -> Bool = { true }
    func start() {
        guard motion.isDeviceMotionAvailable, !motion.isDeviceMotionActive else { return }
        motion.deviceMotionUpdateInterval = 0.2
        motion.startDeviceMotionUpdates(to: OperationQueue()) { [weak self] m, _ in
            guard let self, let g = m?.gravity, let h = CameraOrientation.held(gx: g.x, gy: g.y, gz: g.z) else { return }
            self.lock.lock(); self.held = h; self.lock.unlock()
        }
    }
    func stop() { motion.stopDeviceMotionUpdates() }
    func process(frame: VideoFrame) -> VideoFrame? {
        lock.lock(); let h = held; lock.unlock()
        guard let h, let rot = VideoRotation(rawValue: CameraOrientation.rotation(h, front: front())) else { return frame }
        if rot == frame.rotation { return frame }
        return VideoFrame(dimensions: frame.dimensions, rotation: rot, timeStampNs: frame.timeStampNs, buffer: frame.buffer)
    }
}

/// Counts the frames a watched share decodes (and remembers their size), for `ShareQuiet`: iOS has no receive statistics.
/// A plain sink next to the tile's own view; it draws nothing.
final class ShareFrameWatch: NSObject, VideoRenderer, @unchecked Sendable {
    private let lock = NSLock()
    private var frames = 0
    private var size: (w: Int, h: Int)?
    private var sizeDirty = false
    @MainActor var isAdaptiveStreamEnabled: Bool { false }
    @MainActor var adaptiveStreamSize: CGSize { .zero }
    nonisolated func set(size: CGSize) {
        let s = (w: Int(size.width), h: Int(size.height))
        lock.lock(); if self.size?.w != s.w || self.size?.h != s.h { self.size = s; sizeDirty = true }; lock.unlock()
    }
    private var lastFrameAt: Date?
    nonisolated func render(frame: VideoFrame) { lock.lock(); frames += 1; lastFrameAt = Date(); lock.unlock() }
    /// ms since the last decoded frame (nil = none yet).
    func msSinceFrame(now: Date = Date()) -> Int64? { lock.lock(); defer { lock.unlock() }; return lastFrameAt.map { Int64(now.timeIntervalSince($0) * 1000) } }
    func take() -> Int { lock.lock(); defer { lock.unlock() }; let n = frames; frames = 0; return n }
    /// The decoded size, once per change.
    func takeSize() -> (w: Int, h: Int)? { lock.lock(); defer { lock.unlock() }; guard sizeDirty else { return nil }; sizeDirty = false; return size }
}
