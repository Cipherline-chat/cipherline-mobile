import Foundation

/// "Last screen share" (Settings > Advanced > Troubleshooting logs): what happened to the call's sound and to the share's sound during the
/// most recent screen share on this phone (ios-share-audio-2). `NSLog` is compiled out of Release (ClLog.swift), so before this card a
/// real iPhone could not tell us anything about a share. NUMBERS AND FIXED WORDS ONLY: no names, ids, URLs, tokens, file names, no audio.
/// Stored on this phone (UserDefaults, one record, overwritten by the next share); copied by the person if they choose.
struct ShareDiagRecord: Codable, Equatable {
    var startedAtMs: Int64 = 0
    var durationS = 0
    var endedAtMs: Int64 = 0
    var active = false
    var version = 1

    // what share audio did
    var mode = "pending"            // pending | helper | mixed | off
    var modeReason = ""             // fixed words from `ShareAudioFallback` / the lifecycle
    var helperState = "none"        // none | connecting | live | lost | failed
    var helperPublished = false
    var helperE2ee = false
    var helperPackets = 0, helperUnreadable = 0, helperSamples = 0, helperDropped = 0, helperUnderruns = 0
    var mixedPackets = 0, mixedUnreadable = 0, mixedFrames = 0

    // the broadcast extension (its own process; numbers it publishes through the app group)
    var extSeen = false
    var extAudioIn = 0, extForwarded = 0, extSkipped = 0, extDropped = 0, extFailed = 0
    var extAsked = false, extWantChanges = 0
    var extRate = 0, extChannels = 0, extBits = 0, extFlags = 0
    var extMicBuffers = 0, extPeakMB = 0, extVideoIn = 0, extVideoSent = 0
    /// What reached the app's tap (the helper or the mixed feed counts the same packets; this is the receiver side).
    var tapPackets = 0

    // the audio session
    var began = 0, ended = 0
    var reasons: [String: Int] = [:]
    var reactivateOk = 0, reactivateFailed = 0
    var recoveries = 0, recoveryFailures = 0
    var routeChanges: [String: Int] = [:]
    var mediaLost = 0, mediaReset = 0
    var engineCycles = 0, micRepublish = 0
    var mixOn = false, mixChanges = 0

    // the call's own audio, sampled every 5 s while sharing
    var samples = 0, micLiveSamples = 0, engineRunningSamples = 0, remoteVoiceSamples = 0, maxRemoteVoices = 0

    var timeline: [String] = []
    static let timelineCap = 40

    // MARK: report (the card and the copy text are the same lines)

    struct Row: Equatable { let label: String; let value: String }

    static func ago(_ ms: Int64, now: Int64) -> String {
        guard ms > 0 else { return "never" }
        let s = max(0, (now - ms) / 1000)
        if s < 90 { return "just now" }
        if s < 5400 { return "\(s / 60) min ago" }
        if s < 172_800 { return "\(s / 3600) h ago" }
        return "\(s / 86_400) days ago"
    }

    static func layout(rate: Int, channels: Int, bits: Int, flags: Int) -> String {
        guard rate > 0 else { return "none seen" }
        let order = flags & 2 != 0 ? "big-endian" : "little-endian"
        let kind = flags & 1 != 0 ? "float" : "int"
        let planar = flags & 32 != 0 ? ", planar" : ""
        return "\(rate) Hz, \(channels) ch, \(bits)-bit \(kind), \(order)\(planar)"
    }

    private static func counts(_ d: [String: Int]) -> String {
        d.isEmpty ? "none" : d.sorted { $0.key < $1.key }.map { "\($0.key) \($0.value)" }.joined(separator: ", ")
    }

    func rows(nowMs: Int64) -> [Row] {
        guard startedAtMs > 0 else { return [Row(label: "Status", value: "none yet. Share your screen in a call, then look here.")] }
        var r: [Row] = []
        let dur = active ? "running" : "\(durationS) s"
        r.append(Row(label: "When", value: "\(Self.ago(startedAtMs, now: nowMs)), \(dur)"))
        let modeWord: String
        switch mode {
        case "helper": modeWord = "own connection (heard only after Watch)"
        case "mixed": modeWord = "mixed into the microphone"
        case "off": modeWord = "off, no share sound is sent"
        default: modeWord = "not decided yet"
        }
        r.append(Row(label: "Share audio mode", value: modeReason.isEmpty ? modeWord : "\(modeWord): \(modeReason)"))
        if extSeen {
            r.append(Row(label: "Extension audio buffers", value: "received \(extAudioIn), forwarded \(extForwarded), not asked for \(extSkipped), dropped \(extDropped), failed \(extFailed)"))
            r.append(Row(label: "Extension audio request", value: "\(extAsked ? "app is asking" : "app is not asking"), changed \(extWantChanges)x; first buffer: \(Self.layout(rate: extRate, channels: extChannels, bits: extBits, flags: extFlags))"))
            r.append(Row(label: "Extension memory and video", value: "peak \(extPeakMB) MB of 50, frames in \(extVideoIn), sent \(extVideoSent)\(extMicBuffers > 0 ? ", mic buffers \(extMicBuffers)" : "")"))
        } else {
            r.append(Row(label: "Extension", value: "no numbers received (the broadcast has not reported yet)"))
        }
        r.append(Row(label: "App received", value: "\(tapPackets) audio packets from the extension"))
        r.append(Row(label: "Helper connection", value: "\(helperState)\(helperPublished ? ", track published" : ", no track")\(helperE2ee ? ", encrypted" : "")"))
        if helperState != "none" || helperPackets > 0 {
            r.append(Row(label: "Helper audio", value: "packets \(helperPackets), unreadable \(helperUnreadable), samples \(helperSamples), dropped \(helperDropped), underruns \(helperUnderruns)"))
        }
        if mode == "mixed" || mixedPackets > 0 {
            r.append(Row(label: "Mixed feed", value: "packets \(mixedPackets), unreadable \(mixedUnreadable), frames to the mixer \(mixedFrames)"))
        }
        r.append(Row(label: "Audio interruptions", value: "began \(began) (\(Self.counts(reasons))), ended \(ended), reactivated ok \(reactivateOk) / failed \(reactivateFailed)"))
        r.append(Row(label: "Recovery", value: "recovered \(recoveries), gave up \(recoveryFailures), engine restarts \(engineCycles), mic restarts \(micRepublish)"))
        r.append(Row(label: "Route changes", value: Self.counts(routeChanges)))
        r.append(Row(label: "Media services", value: "lost \(mediaLost), reset \(mediaReset)"))
        r.append(Row(label: "Mixing with other apps", value: "\(mixOn ? "on" : "off"), switched \(mixChanges)x"))
        if samples > 0 {
            r.append(Row(label: "Call audio during the share", value: "microphone live \(micLiveSamples)/\(samples), engine running \(engineRunningSamples)/\(samples), remote voices up to \(maxRemoteVoices) (heard in \(remoteVoiceSamples)/\(samples))"))
        } else {
            r.append(Row(label: "Call audio during the share", value: "not sampled yet"))
        }
        return r
    }

    func report(nowMs: Int64) -> String {
        var out = rows(nowMs: nowMs).map { "\($0.label): \($0.value)" }
        if !timeline.isEmpty { out.append("Timeline:"); out.append(contentsOf: timeline.map { "  \($0)" }) }
        return out.joined(separator: "\n")
    }
}

/// The recorder. Thread-safe (the extension poll, the audio watcher and the helper all write); persisted at most every 2 s and at the
/// end of a share. Never holds anything but `ShareDiagRecord`.
final class ShareDiag: @unchecked Sendable {
    static let shared = ShareDiag()
    private static let key = "cl.share.diag.last"
    private let lock = NSLock()
    private var rec: ShareDiagRecord
    private var lastSave = Date.distantPast
    var clock: () -> Date = { Date() }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        rec = defaults.data(forKey: Self.key).flatMap { try? JSONDecoder().decode(ShareDiagRecord.self, from: $0) } ?? ShareDiagRecord()
        rec.active = false // a record found at launch is never "running"
    }
    private let defaults: UserDefaults

    var record: ShareDiagRecord { lock.lock(); defer { lock.unlock() }; return rec }
    var isActive: Bool { lock.lock(); defer { lock.unlock() }; return rec.active }

    func begin() {
        lock.lock()
        rec = ShareDiagRecord()
        rec.startedAtMs = Int64(clock().timeIntervalSince1970 * 1000)
        rec.active = true
        noteLocked("share started")
        saveLocked(force: true)
        lock.unlock()
    }

    func end() {
        lock.lock()
        guard rec.active else { lock.unlock(); return }
        rec.durationS = max(0, Int(clock().timeIntervalSince1970 - Double(rec.startedAtMs) / 1000))
        noteLocked("share ended")
        rec.active = false
        rec.endedAtMs = Int64(clock().timeIntervalSince1970 * 1000)
        saveLocked(force: true)
        lock.unlock()
    }

    /// Mutate the active record (ignored when no share is being recorded). `note` adds a timeline line.
    /// A share's helper is torn down a moment AFTER the share ends (its final numbers arrive then): updates are still taken for this long.
    static let graceMs: Int64 = 15_000

    func update(_ note: String? = nil, _ change: (inout ShareDiagRecord) -> Void) {
        lock.lock()
        let now = Int64(clock().timeIntervalSince1970 * 1000)
        guard rec.active || (rec.endedAtMs > 0 && now - rec.endedAtMs <= Self.graceMs) else { lock.unlock(); return }
        change(&rec)
        if let note { noteLocked(note) }
        saveLocked(force: !rec.active)
        lock.unlock()
    }

    func clear() {
        lock.lock(); rec = ShareDiagRecord(); defaults.removeObject(forKey: Self.key); lock.unlock()
    }

    private func noteLocked(_ s: String) {
        let t = max(0, Int(clock().timeIntervalSince1970 - Double(rec.startedAtMs) / 1000))
        if rec.timeline.count >= ShareDiagRecord.timelineCap { rec.timeline.removeFirst(rec.timeline.count - ShareDiagRecord.timelineCap + 1) }
        rec.timeline.append("+\(t)s \(s)")
    }

    private func saveLocked(force: Bool) {
        guard force || clock().timeIntervalSince(lastSave) > 2 else { return }
        lastSave = clock()
        rec.durationS = rec.active ? max(0, Int(clock().timeIntervalSince1970 - Double(rec.startedAtMs) / 1000)) : rec.durationS
        if let d = try? JSONEncoder().encode(rec) { defaults.set(d, forKey: Self.key) }
    }

    /// Fold the broadcast extension's published numbers into the record.
    func applyExtension(_ x: ShareExtStats) {
        update { r in
            r.extSeen = true
            r.extAudioIn = x.audioIn; r.extForwarded = x.audioForwarded; r.extSkipped = x.audioSkipped
            r.extDropped = x.audioDropped; r.extFailed = x.audioFailed
            r.extAsked = x.audioWanted; r.extWantChanges = x.audioWantChanges
            r.extRate = x.audioRate; r.extChannels = x.audioChannels; r.extBits = x.audioBits; r.extFlags = x.audioFlags
            r.extMicBuffers = x.micBuffers; r.extPeakMB = x.peakMB; r.extVideoIn = x.framesIn; r.extVideoSent = x.framesSent
        }
    }
}

/// What `CallRoom` hands over for the record: the share audio's mode and numbers right now.
struct ShareAudioSnapshot: Equatable {
    var mode = "pending"
    var reason = ""
    var helperState = "none"
    var helperPackets = 0, helperUnreadable = 0, helperSamples = 0, helperDropped = 0, helperUnderruns = 0
    var mixedPackets = 0, mixedUnreadable = 0, mixedFrames = 0
}

enum ShareDiagMap {
    /// The helper lifecycle's state in the card's fixed words: (helper state, mode, reason).
    /// `mixedActive`: the fallback feed is attached (the helper ended in a state `ShareAudioFallback` falls back from).
    static func describe(_ s: ShareAudioLifecycle.State, mixedActive: Bool) -> (helper: String, mode: String, reason: String) {
        switch s {
        case .idle: return ("none", mixedActive ? "mixed" : "pending", mixedActive ? "helper not available" : "waiting for the share to be up")
        case .requesting: return ("connecting", "pending", "asking the server for the helper connection")
        case .waiting: return ("connecting", "pending", "waiting for the server to list the share, or a network error, retrying")
        case .connecting: return ("connecting", "pending", "connecting the helper")
        case .live(_, let afterLoss): return ("live", "helper", afterLoss ? "helper connection, after one reconnect" : "helper connection")
        case .off(let r):
            let word = reasonWords(r)
            if mixedActive { return ("failed", "mixed", "helper unavailable (\(word)), sound goes into the microphone") }
            return ("failed", "off", word)
        }
    }

    static func reasonWords(_ r: ShareAudioReason) -> String {
        switch r {
        case .noKey: return "no call key yet"
        case .notSharing: return "the share was not up"
        case .serverRefused: return "server said no (route missing or switched off)"
        case .networkExhausted: return "network errors, retries used up"
        case .shareNotListed: return "server never listed the share as sharing"
        case .badGrant: return "unusable grant from the server"
        case .unexpectedHost: return "unexpected media address"
        case .connectFailed: return "helper connection failed"
        case .lost: return "helper connection lost twice"
        }
    }
}
