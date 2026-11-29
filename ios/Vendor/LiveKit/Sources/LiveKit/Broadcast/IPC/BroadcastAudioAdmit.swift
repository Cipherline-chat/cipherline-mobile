// CIPHERLINE PATCH (new file): what the broadcast extension does with each ReplayKit `.audioApp` buffer, as a pure decision plus
// numbers-only counters. Foundation only (no LiveKit, no ReplayKit), so `CipherlineLogicTests` compiles this very file.
//
// Why it exists: upstream sent every audio buffer in its own unordered, unbounded `Task` (packets could swap places, and a stalled
// app side let them pile up in a process that is killed at 50 MB), and nothing said how many buffers were received, skipped or
// dropped. The decision is separated from the I/O so the extension can report it and the app's "Last screen share" card can show it.

import Foundation

enum BroadcastAudioAdmit {
    /// Most buffers allowed in flight (queued or being written). ReplayKit delivers ~50 per second, so 100 is two seconds of audio:
    /// beyond that the app side is not keeping up and the newest buffers are dropped instead of growing the extension's memory.
    static let maxInFlight = 100

    enum Verdict: Equatable {
        case send
        /// The app has not asked for audio (no tap attached): nothing is encoded or sent.
        case skipNotWanted
        /// The app side is stalled: dropped, counted.
        case dropBackpressure
    }

    static func decide(wanted: Bool, inFlight: Int) -> Verdict {
        guard wanted else { return .skipNotWanted }
        return inFlight >= maxInFlight ? .dropBackpressure : .send
    }
}

/// Numbers only (no audio, no names): what happened to the `.audioApp` buffers in this broadcast.
public struct BroadcastAudioCounters: Sendable, Equatable, Codable {
    /// Buffers ReplayKit handed to the extension.
    public var received = 0
    /// Written to the socket towards the app.
    public var forwarded = 0
    /// Not forwarded because the app had not asked for audio (no tap attached yet / any more).
    public var skippedNotWanted = 0
    /// Dropped because too many were already waiting (the app side stalled).
    public var droppedBackpressure = 0
    /// The buffer could not be read or the socket write failed.
    public var failed = 0
    /// The app currently asks for audio (the last `wantsAudio` it sent).
    public var wanted = false
    /// How many times the app changed its mind (on/off), a sign the helper restarted.
    public var wantChanges = 0
    /// The first buffer's layout, as numbers (sample rate, channels, bits, flags): what ReplayKit really delivers on this phone.
    public var firstRate = 0
    public var firstChannels = 0
    public var firstBits = 0
    public var firstFlags = 0

    public init() {}
}
