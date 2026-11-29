import AVFoundation
import Foundation

/// The call cues, desktop `utils/notificationSounds.ts` + `ringback.ts` + `rareRingtone.ts`.
/// Mirrors Android `calls/CallSounds.kt` (see its header for the rules): one gate
/// (`notif.sounds_enabled`), a stock volume per cue (the incoming ring uses the
/// `notif.ring_volume` slider), times `notif.master_volume`. 0 = silent. The files are the
/// project's own synthesised set (apps/desktop/public/sounds), bundled as Sounds/cl_*.wav.
@MainActor
enum CallSounds {
    enum Cue: String {
        case join = "join_call_sound", leave = "leave_call", mute, unmute, deafen, undeafen
        case cameraOn = "camera_on", cameraOff = "camera_off"
        case screenShareOn = "screenshare_started", screenShareOff = "screenshare_ended"
        case callEnded = "call_ended", callMoved = "reconnected", prompt = "call_prompt"
        case viewerJoin = "stream_viewer_join", viewerLeave = "stream_viewer_leave"
        /// ACC-060 (blind): friend request / accepted, "Beacon" (added to a group), "Anchor" (you pinned). Files must be added as Sounds/cl_*.wav.
        case friendRequest = "friend_request", friendAccepted = "friend_accepted", invite, pinned
        /// lane annotation: someone asks to draw on your video (desktop subtle.wav = Sounds/cl_annotation_request.wav).
        case annotationRequest = "annotation_request"

        /// A call cue (silent under Do Not Disturb, `CallDnd`). The social / housekeeping cues are not.
        var isCall: Bool { switch self { case .friendRequest, .friendAccepted, .invite, .pinned: return false; default: return true } }

        var volume: Float {
            switch self {
            case .join, .leave, .screenShareOn, .screenShareOff, .callEnded, .callMoved, .viewerJoin, .viewerLeave: return 0.7
            case .mute, .unmute, .deafen, .undeafen, .cameraOn, .cameraOff: return 0.55
            case .prompt: return 0.8
            case .friendRequest, .friendAccepted, .invite: return 0.9
            case .pinned: return 0.55
            case .annotationRequest: return 1.0
            }
        }
    }

    private static var players: [AVAudioPlayer] = []
    private static var loop: AVAudioPlayer?
    private static var loopName = ""

    private static func setting(_ k: String) -> String? { Core.shared.engine.setting(key: k) }
    private static func num(_ k: String, _ d: Float) -> Float { setting(k).flatMap(Float.init) ?? d }
    private static func on(_ k: String, _ d: Bool) -> Bool { setting(k).map { $0 == "true" } ?? d }

    /// Desktop `resolve()`: nil = stay silent.
    static func resolveVolume(_ stock: Float, ring: Bool = false, app: Bool = false) -> Float? {
        guard on("notif.sounds_enabled", true) else { return nil }
        // ACC-059 (desktop `sound_groups.app`): a gate AND a volume scalar over every cue that is not message / mention / ring / ringback.
        if app && !on("notif.app_sounds_enabled", true) { return nil }
        let grp: Float = app ? min(1, max(0, num("notif.app_sounds_volume", 100) / 100)) : 1
        let cat = ring ? min(1, max(0, num("notif.ring_volume", 70) / 100)) : stock
        let v = min(1, max(0, cat * grp * num("notif.master_volume", 80) / 100))
        return v == 0 ? nil : v
    }

    /// Do Not Disturb right now: own status `dnd` or the manual switch. Read at play time, never cached. Also refreshes `DndFlag`
    /// so the next CallKit report (no database) agrees. Fails open (not DND) when the status cannot be read.
    static var dnd: Bool {
        let d = CallDnd.isDnd(status: Core.shared.engine.ownStatusCached().status, manual: on("notif.dnd_manual", false))
        DndFlag.set(d)
        return d
    }

    private static func player(_ file: String) -> AVAudioPlayer? {
        guard let url = Bundle.main.url(forResource: "cl_\(file)", withExtension: "wav") else { return nil }
        return try? AVAudioPlayer(contentsOf: url)
    }

    static func play(_ cue: Cue) {
        NSLog("[sound] \(cue.rawValue)") // ios-call-2 #3: one line per cue played (count them against mute toggles)
        if cue.isCall, dnd { NSLog("[sound] dnd: \(cue.rawValue) silenced"); return }
        guard let vol = resolveVolume(cue.volume, app: true), let p = player(cue.rawValue) else { return }
        p.volume = vol
        players.removeAll { !$0.isPlaying }
        players.append(p)
        p.play()
    }

    private static func startLoop(_ name: String, file: String, volume: Float) {
        stopLoop()
        guard let p = player(file) else { return }
        p.numberOfLoops = -1
        p.volume = volume
        p.play()
        loop = p; loopName = name
    }

    static func stopLoop() { loop?.stop(); loop = nil; loopName = "" }
    static func stopRing() { if loopName == "ring" || loopName == "ring_rare" { stopLoop() } }
    static func stopRingback() { if loopName == "ringback" { stopLoop() } }

    /// Looping incoming ringtone at the ring slider; about 1 call in 1000 rings the alternate tune.
    @discardableResult
    static func startRing(rare: Bool = Int.random(in: 0..<1000) == 0) -> Bool {
        if dnd { NSLog("[sound] dnd: ring silenced"); return false }
        guard let v = resolveVolume(1, ring: true) else { return false }
        startLoop(rare ? "ring_rare" : "ring", file: rare ? "call_sound_rare" : "call_sound", volume: v)
        // Egg (desktop rareRingtone): counted when the alternate tune actually starts playing, not when it is rolled.
        if rare && loop != nil { Task { @MainActor in Eggs.found("rare-ringtone") } }
        return loop != nil
    }

    static func startRingback() {
        if dnd { NSLog("[sound] dnd: ringback silenced"); return }
        guard on("notif.ringback_enabled", true), let v = resolveVolume(0.7) else { return }
        startLoop("ringback", file: "ringing", volume: v)
    }

    /// Settings "Test": a burst of the real ring at the slider's volume.
    static func testRing(ringPct: Float, masterPct: Float) {
        let v = min(1, max(0, ringPct / 100 * masterPct / 100))
        guard v > 0 else { return }
        startLoop("ring_test", file: "call_sound", volume: v)
        Task { try? await Task.sleep(nanoseconds: 2_500_000_000); if loopName == "ring_test" { stopLoop() } }
    }

    /// Room cues (desktop CallPane): join on connect; join/leave as the roster changes after a 2 s
    /// settle; ringback for a call you started, at most 15 s and never once anyone has been there.
    static func watch(_ room: CallRoom, outgoing: Bool) -> Task<Void, Never> {
        Task { @MainActor in
            play(.join)
            let t0 = Date()
            var prev = room.tiles.count
            var seenIds = Set(room.tiles.map(\.id))
            var ever = false
            var spent = false
            var ringback: Task<Void, Never>?
            while !Task.isCancelled, room.phase != .ended {
                let n = room.tiles.count
                switch CallCueRules.rosterCue(previous: prev, now: n, sinceConnect: Date().timeIntervalSince(t0)) {
                case .join?: play(.join); if let j = room.tiles.filter({ !$0.isLocal }).map(\.id).first(where: { !seenIds.contains($0) }) { seenIds.insert(j); Task { await EntranceJoin.onJoin(j) } }
                case .leave?: play(.leave)
                case nil: break
                }
                prev = n
                if n > 1 { ever = true }
                let wanted = outgoing && room.phase == .connected && n <= 1 && !ever && !spent
                if wanted, ringback == nil {
                    startRingback()
                    ringback = Task { @MainActor in try? await Task.sleep(nanoseconds: 15_000_000_000); spent = true; stopRingback() }
                } else if !wanted, ringback != nil { ringback?.cancel(); ringback = nil; stopRingback() }
                try? await Task.sleep(nanoseconds: 250_000_000)
            }
            ringback?.cancel(); stopRingback()
        }
    }
}
