import Foundation

/// ios-call-2 #9 / #10 — what a phone screen share sends, shared by the app (publish options) and the broadcast extension
/// (frame size + pacing). Pure Foundation: compiled into the app, the extension and CipherlineLogicTests.
///
/// Smooth = motion first: up to 30 fps, long edge capped at 1280 px, the encoder keeps the FRAME RATE when it must give.
/// Sharp  = text first:   up to 15 fps, long edge capped at 1920 px, the encoder keeps the RESOLUTION when it must give.
/// (Android's ShareQuality copy says Smooth = 720p/15 fps, Sharp = 1080p/30 fps; the two platforms disagree — see the hand-off.)
enum SharePreset: String {
    case smooth, sharp

    var longEdge: Int { self == .smooth ? 1280 : 1920 }
    var fps: Int { self == .smooth ? 30 : 15 }
    /// Encoder ceiling (a still screen costs a fraction; WebRTC's estimator lowers it on a weak uplink).
    var maxBitrate: Int { self == .smooth ? 2_500_000 : 4_000_000 }
    var maintainsFramerate: Bool { self == .smooth }

    // share-ramp: which simulcast layers a share publishes. LiveKit's default for a screen share adds a "lighter copy" at half size
    // (Swift SDK 2.18.0 `defaultScreenShareSimulcastLayers`: scale 2, the top layer's fps, `max / 4` bit/s = 625 kbit/s for Smooth);
    // the SFU starts every new subscriber on the lowest layer and moves it up when its bandwidth estimate allows, so the first seconds
    // of every watch (and every dip) were that 640-px blocky copy. (Android's SDK adds the same layer at 3 fps: frozen as well.)
    // Desktop (`utils/screenShare.ts` `shareHasLowerLayer` / `shareLowLayer`): a share under 1080 px on its short side is ONE layer;
    // a bigger one gets one lower layer at 720p and min(30, fps). Same rule here, VP8 bitrate table (`computeSSBitrate`).
    var shortEdge: Int { self == .smooth ? 720 : 1080 }
    var hasLowerLayer: Bool { shortEdge >= 1080 }
    var lowLayerLongEdge: Int { 1280 }
    var lowLayerShortEdge: Int { 720 }
    var lowLayerFps: Int { min(30, fps) }
    /// `2 Mbit/s * (fps / 30) * 1.25` (720p, VP8), whole 10 kbit/s.
    var lowLayerBitrate: Int { Int((2_000_000.0 * Double(lowLayerFps) / 30.0 * 1.25 / 10_000.0).rounded()) * 10_000 }
    var sheetLine: String { self == .smooth ? "Up to 30 fps, up to 1280 px — scrolling, video and games" : "Up to 15 fps, up to 1920 px — small text and documents" }

    /// App group hand-over: the sheet writes the choice, the extension reads it when the broadcast starts.
    static let appGroup = "group.chat.cipherline.app"
    static let defaultsKey = "cl.share.preset"
    static let statsKey = "cl.share.ext_stats"
}

enum ShareFramePlan {
    /// The size the extension forwards: aspect kept, the long edge capped, never upscaled, even numbers (420 chroma).
    static func target(width: Int, height: Int, longEdge: Int) -> (w: Int, h: Int) {
        guard width > 0, height > 0 else { return (0, 0) }
        let long = max(width, height)
        guard long > longEdge else { return (width & ~1, height & ~1) }
        let k = Double(longEdge) / Double(long)
        let w = max(2, Int((Double(width) * k).rounded()) & ~1)
        let h = max(2, Int((Double(height) * k).rounded()) & ~1)
        return (w, h)
    }
}

/// Frame pacing: admit a frame only when at least ~one frame interval has passed since the last admitted one.
/// ReplayKit delivers up to 60 fps on ProMotion phones; every admitted frame is JPEG-encoded in the extension.
struct FramePacer {
    let intervalMs: Double
    private var lastMs: Double?
    init(fps: Int) { intervalMs = 1000.0 / Double(max(1, fps)) }
    /// 10 % slack so a 30 fps source is not halved by jitter.
    mutating func admit(nowMs: Double) -> Bool {
        if let l = lastMs, nowMs - l < intervalMs * 0.9 { return false }
        lastMs = nowMs
        return true
    }
}

/// Counters the extension publishes through the app group (numbers only), read by the app's stats sampler and the "Last screen share" card.
/// The audio fields (ios-share-audio-2) say what happened to the `.audioApp` buffers: received from ReplayKit, forwarded to the app,
/// skipped (the app had not asked for audio), dropped (the app side stalled), failed (unreadable / write error), whether the app asks
/// for audio right now, and the first buffer's layout as numbers. Decoding tolerates a payload written by an older extension.
struct ShareExtStats: Codable, Equatable {
    var framesIn = 0
    var framesSent = 0
    var droppedPace = 0
    var droppedError = 0
    var w = 0
    var h = 0
    var peakMB = 0
    var preset = "smooth"
    var atMs: Int64 = 0
    var audioIn = 0
    var audioForwarded = 0
    var audioSkipped = 0
    var audioDropped = 0
    var audioFailed = 0
    var audioWanted = false
    var audioWantChanges = 0
    var audioRate = 0
    var audioChannels = 0
    var audioBits = 0
    var audioFlags = 0
    /// Every broadcast callback the extension got, by kind (a broadcast that never gets `.audioApp` shows 0 here).
    var micBuffers = 0

    init() {}

    private enum K: String, CodingKey {
        case framesIn, framesSent, droppedPace, droppedError, w, h, peakMB, preset, atMs
        case audioIn, audioForwarded, audioSkipped, audioDropped, audioFailed, audioWanted, audioWantChanges, audioRate, audioChannels, audioBits, audioFlags, micBuffers
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: K.self)
        func i(_ k: K) -> Int { (try? c.decodeIfPresent(Int.self, forKey: k)) ?? 0 }
        framesIn = i(.framesIn); framesSent = i(.framesSent); droppedPace = i(.droppedPace); droppedError = i(.droppedError)
        w = i(.w); h = i(.h); peakMB = i(.peakMB)
        preset = (try? c.decodeIfPresent(String.self, forKey: .preset)) ?? "smooth"
        atMs = (try? c.decodeIfPresent(Int64.self, forKey: .atMs)) ?? 0
        audioIn = i(.audioIn); audioForwarded = i(.audioForwarded); audioSkipped = i(.audioSkipped); audioDropped = i(.audioDropped)
        audioFailed = i(.audioFailed); audioWanted = (try? c.decodeIfPresent(Bool.self, forKey: .audioWanted)) ?? false
        audioWantChanges = i(.audioWantChanges); audioRate = i(.audioRate); audioChannels = i(.audioChannels); audioBits = i(.audioBits)
        audioFlags = i(.audioFlags); micBuffers = i(.micBuffers)
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: K.self)
        try c.encode(framesIn, forKey: .framesIn); try c.encode(framesSent, forKey: .framesSent)
        try c.encode(droppedPace, forKey: .droppedPace); try c.encode(droppedError, forKey: .droppedError)
        try c.encode(w, forKey: .w); try c.encode(h, forKey: .h); try c.encode(peakMB, forKey: .peakMB)
        try c.encode(preset, forKey: .preset); try c.encode(atMs, forKey: .atMs)
        try c.encode(audioIn, forKey: .audioIn); try c.encode(audioForwarded, forKey: .audioForwarded)
        try c.encode(audioSkipped, forKey: .audioSkipped); try c.encode(audioDropped, forKey: .audioDropped)
        try c.encode(audioFailed, forKey: .audioFailed); try c.encode(audioWanted, forKey: .audioWanted)
        try c.encode(audioWantChanges, forKey: .audioWantChanges); try c.encode(audioRate, forKey: .audioRate)
        try c.encode(audioChannels, forKey: .audioChannels); try c.encode(audioBits, forKey: .audioBits)
        try c.encode(audioFlags, forKey: .audioFlags); try c.encode(micBuffers, forKey: .micBuffers)
    }
}
