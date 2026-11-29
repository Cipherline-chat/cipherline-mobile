import Foundation

/// Instant "is this person speaking?" from the audio itself (speaking-fast, owner 2026-11-24: "speaking indicators on the mobile app
/// are really slow, I want them to be instant for both ends"). Port of Android's `calls/SpeakingFast.kt`; both mirror desktop's
/// `apps/desktop/src/utils/speakingAnalyser.ts` (used by `components/call/VideoTile.tsx` `subscribeFastSpeaking` / `useFastIsSpeaking`):
///   - RMS against one fixed threshold, 0.001 linear = -60 dBFS ("if you can hear them, their ring is lit");
///   - ATTACK is instant; RELEASE is 300 ms after the first quiet window, a loud window inside the gap cancels it;
///   - a window is >= 30 ms of audio (desktop polls every 30 ms over 43 ms of samples).
/// LiveKit's `isSpeaking` (the SFU's smoothed list, ~1 s) is only the FALLBACK for a person whose audio is not being read. Fed by
/// `RemoteVoiceMeter` (decoded remote PCM, the leveler's own pass) and `VoiceProcessor` (our mic after the engine). Nothing allocates
/// per frame.
enum SpeakingFast {
    static let threshold = 0.001
    static let releaseMs: Int64 = 300
    static let windowMs = 30.0
    static let silentAfterMs: Int64 = 60
    static let unavailableAfterMs: Int64 = 1_500
    static let local = "\u{0}local"
    /// Debug builds only (`dev.speaking_slow=true`): switch the whole path off to measure the old SFU-flag behaviour on the same build.
    nonisolated(unsafe) static var enabled = true

    static func nowMs() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    /// Pure state machine: threshold, instant attack, `releaseMs` hang. Time is injected.
    struct Detector {
        private(set) var speaking = false
        private var quietSince: Int64 = -1
        var threshold = SpeakingFast.threshold
        var releaseMs = SpeakingFast.releaseMs

        @discardableResult
        mutating func update(rms: Double, nowMs: Int64) -> Bool {
            if rms > threshold { quietSince = -1; speaking = true }
            else if speaking {
                if quietSince < 0 { quietSince = nowMs }
                if nowMs - quietSince >= releaseMs { speaking = false; quietSince = -1 }
            }
            return speaking
        }
        mutating func reset() { speaking = false; quietSince = -1 }
    }

    /// One person's audio: windows the incoming energy and runs a `Detector`. Called from audio threads.
    final class Source: @unchecked Sendable {
        private let lock = NSLock()
        private var d = Detector()
        private var sumSq = 0.0, count = 0, winMs = 0.0
        private let clock: () -> Int64
        private(set) var lastFrameMs: Int64 = 0
        private(set) var speaking = false
        init(clock: @escaping () -> Int64 = SpeakingFast.nowMs) { self.clock = clock }

        /// `energy` = sum of squares over `samples` samples (full scale 1) lasting `durMs`. Returns true when `speaking` changed.
        func feed(energy: Double, samples: Int, durMs: Double) -> Bool {
            guard SpeakingFast.enabled, samples > 0, durMs > 0 else { return false }
            lock.lock(); defer { lock.unlock() }
            let now = clock()
            lastFrameMs = now
            sumSq += energy; count += samples; winMs += durMs
            guard winMs >= SpeakingFast.windowMs else { return false }
            let rms = (sumSq / Double(count)).squareRoot()
            sumSq = 0; count = 0; winMs = 0
            return apply(d.update(rms: rms, nowMs: now))
        }
        /// A level in dBFS for `durMs` ms of audio (the capture hook's engine meter).
        func feed(db: Float, durMs: Double) -> Bool { feed(energy: pow(10, Double(db) / 10), samples: 1, durMs: durMs) }

        /// No frames are arriving: after `silentAfterMs` that is silence, so the release can run.
        func poll(now: Int64) -> Bool {
            lock.lock(); defer { lock.unlock() }
            guard speaking, now - lastFrameMs >= SpeakingFast.silentAfterMs else { return false }
            return apply(d.update(rms: 0, nowMs: now))
        }
        func available(now: Int64) -> Bool { lock.lock(); defer { lock.unlock() }; return lastFrameMs != 0 && now - lastFrameMs <= SpeakingFast.unavailableAfterMs }
        func reset() { lock.lock(); d.reset(); sumSq = 0; count = 0; winMs = 0; lastFrameMs = 0; speaking = false; lock.unlock() }
        private func apply(_ now: Bool) -> Bool { let c = now != speaking; speaking = now; return c }
    }

    private static let lock = NSLock()
    private static var sources: [String: Source] = [:]
    /// Called (on an audio thread) whenever anyone's state changed: the call coalesces it to the main actor.
    nonisolated(unsafe) static var listener: (@Sendable () -> Void)?

    static func source(_ key: String) -> Source {
        lock.lock(); defer { lock.unlock() }
        if let s = sources[key] { return s }
        let s = Source(); sources[key] = s; return s
    }
    static func drop(_ key: String) {
        lock.lock(); let s = sources.removeValue(forKey: key); lock.unlock()
        if let s, s.speaking { s.reset(); listener?() }
    }
    static func clear() { lock.lock(); sources = [:]; lock.unlock() }
    private static func all() -> [Source] { lock.lock(); defer { lock.unlock() }; return Array(sources.values) }
    static func anySpeaking() -> Bool { all().contains { $0.speaking } }
    /// Release anyone whose audio stopped arriving. True when something changed.
    static func pollAll(now: Int64 = nowMs()) -> Bool { var c = false; for s in all() where s.poll(now: now) { c = true }; return c }

    /// The verdict for `key`: the audio when it is being read, else the SFU's flag.
    static func effective(_ key: String, sfu: Bool, now: Int64 = nowMs()) -> Bool {
        guard enabled else { return sfu }
        lock.lock(); let s = sources[key]; lock.unlock()
        guard let s else { return sfu }
        return s.available(now: now) ? s.speaking : sfu
    }
}
