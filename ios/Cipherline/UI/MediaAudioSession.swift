import AVFoundation
import UIKit

/// Takes the audio session for in-app media (see `MediaSessionPolicy` for the why). Reference-counted by token: the first sound-bearing
/// player switches to `.playback` and remembers the previous category; when the last one stops the session is deactivated with
/// `.notifyOthersOnDeactivation` (the user's music resumes) and the previous category restored. Never touches the session in a call.
@MainActor
final class MediaAudioSession {
    static let shared = MediaAudioSession()
    private var tokens = Set<ObjectIdentifier>()
    private var saved: (AVAudioSession.Category, AVAudioSession.Mode, AVAudioSession.CategoryOptions)?
    private var held = false

    private var inCall: Bool { if case .idle = CallManager.shared.state { return false }; return true }

    /// A player (identified by `token`) is now playing with sound. Idempotent.
    func begin(_ token: AnyObject, video: Bool) { begin(ObjectIdentifier(token), video: video) }
    func begin(_ id: ObjectIdentifier, video: Bool) {
        guard let want = MediaSessionPolicy.desired(inCall: inCall, playingWithSound: true, mutedPreview: false, video: video) else { return }
        tokens.insert(id)
        guard !held else { return }
        let s = AVAudioSession.sharedInstance()
        saved = (s.category, s.mode, s.categoryOptions)
        do {
            try s.setCategory(.playback, mode: want.mode == .moviePlayback ? .moviePlayback : .default, options: [])
            try s.setActive(true)
            held = true
        } catch { NSLog("[media-audio] setCategory(.playback) FAILED \(error)") }
    }

    /// The player stopped, was muted, or went away. Idempotent.
    func end(_ token: AnyObject) { end(ObjectIdentifier(token)) }
    func end(_ id: ObjectIdentifier) {
        guard tokens.remove(id) != nil, tokens.isEmpty, held else { return }
        held = false
        let prev = saved; saved = nil
        // A call started meanwhile owns the session now (CallKit activated it): leave it exactly as the call set it.
        if inCall { return }
        let s = AVAudioSession.sharedInstance()
        try? s.setActive(false, options: .notifyOthersOnDeactivation)
        if let prev { try? s.setCategory(prev.0, mode: prev.1, options: prev.2) }
    }
}

/// Follows ONE AVPlayer: holds the media session while it plays un-muted, releases it on pause / mute / end / teardown.
/// A muted player (GIF-like loop, clip without audio) never takes the session.
final class PlayerSessionTracker {
    private weak var player: AVPlayer?
    private var kvo: [NSKeyValueObservation] = []
    private let video: Bool
    init(_ p: AVPlayer, video: Bool = true) {
        player = p; self.video = video
        let f: (AVPlayer, Any) -> Void = { [weak self] _, _ in Task { @MainActor in self?.sync() } }
        kvo = [p.observe(\.timeControlStatus, options: [.initial, .new], changeHandler: f),
               p.observe(\.isMuted, options: [.new], changeHandler: f)]
    }
    @MainActor private func sync() {
        let on = player.map { $0.timeControlStatus != .paused && !$0.isMuted } ?? false
        if on { MediaAudioSession.shared.begin(self, video: video) } else { MediaAudioSession.shared.end(self) }
    }
    deinit { kvo.removeAll(); let me = ObjectIdentifier(self); Task { @MainActor in MediaAudioSession.shared.end(me) } }
}
