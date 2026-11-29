import Foundation

/// gif-freeze: what an animated picture a PEER sent (GIF attachment, KLIPY / link-embed GIF, saved GIF, sticker) may cost before ImageIO or
/// the core's display decoder is allowed to touch it. The twin of Android `core/AnimationGuard.kt`; both mirror the core's own caps
/// (`cl_sync::animated_crop`: SOURCE_MAX_SIDE 4096, MAX_SOURCE_FRAMES 600, INPUT_MAX_BYTES 25 MiB, DISPLAY_WORK_MAX_PIXELS).
///
/// Before this, `decodeAnimated` built a `UIImage.animatedImage` from up to 300 FULL-SIZE frames (a 4000 x 4000 GIF = 19 GB; a 1080p one
/// = 2.5 GB): iOS killed the app (a freeze, then a relaunch). Everything here reads headers and block lengths only (no LZW, no pixels),
/// so it is safe on any thread and has no UIKit dependency (compiled into the logic-test target).
enum GifGuard {
    static let maxBytes = 25 * 1024 * 1024
    static let maxSide = 4096
    /// Above this a canvas shows its first frame but never plays (4K UHD).
    static let maxCanvasPixels = 8_388_608
    /// Above this not even the first frame is decoded (ImageIO / Wuffs buffer the whole canvas).
    static let maxStillCanvasPixels = 16_777_216
    static let maxFrames = 600
    /// canvas pixels x frames decoded per loop.
    static let maxWorkPixels = 400_000_000
    /// Animations that may MOVE at once across chat (message GIFs, embed GIFs); the rest keep a still with a "GIF" tag.
    static let maxPlaying = 4

    enum Plan: Equatable {
        case animate
        /// First frame only, tagged "GIF" (over a budget; a still is cheap).
        case still
        /// Decode nothing, draw the "GIF" placeholder.
        case refuse
        /// One frame / another format: the ordinary still path.
        case notAnimated
    }

    struct Verdict: Equatable {
        let plan: Plan
        let reason: String
        var width = 0
        var height = 0
        var frames = 0
    }

    private static func u8(_ b: [UInt8], _ i: Int) -> Int { Int(b[i]) }

    /// Logical-screen size and frame count of a GIF (blocks walked, LZW never touched), stopping at `stopAt` frames. nil = not a GIF.
    static func scanGif(_ d: Data, stopAt: Int = maxFrames + 1) -> (width: Int, height: Int, frames: Int)? {
        let b = [UInt8](d)
        guard b.count >= 13, b[0] == 0x47, b[1] == 0x49, b[2] == 0x46, b[3] == 0x38 else { return nil }
        let w = u8(b, 6) | (u8(b, 7) << 8), h = u8(b, 8) | (u8(b, 9) << 8)
        let flags = u8(b, 10)
        var i = 13
        if flags & 0x80 != 0 { i += 3 * (1 << ((flags & 7) + 1)) }
        var frames = 0
        func skipSubBlocks() -> Bool {
            while i < b.count {
                let n = u8(b, i)
                if n == 0 { i += 1; return true }
                i += 1 + n
            }
            return false
        }
        walk: while i < b.count && frames < stopAt {
            switch b[i] {
            case 0x3B: break walk
            case 0x21:
                i += 2
                if i > b.count || !skipSubBlocks() { break walk }
            case 0x2C:
                if i + 10 > b.count { break walk }
                let lf = u8(b, i + 9)
                i += 10
                if lf & 0x80 != 0 { i += 3 * (1 << ((lf & 7) + 1)) }
                i += 1
                if i > b.count || !skipSubBlocks() { break walk }
                frames += 1
            default: break walk
            }
        }
        return (w, h, frames)
    }

    private static func tag(_ b: [UInt8], _ o: Int, _ s: String) -> Bool {
        let u = Array(s.utf8)
        return o + u.count <= b.count && (0..<u.count).allSatisfy { b[o + $0] == u[$0] }
    }

    private static func be32(_ b: [UInt8], _ o: Int) -> Int { (u8(b, o) << 24) | (u8(b, o + 1) << 16) | (u8(b, o + 2) << 8) | u8(b, o + 3) }
    private static func le24(_ b: [UInt8], _ o: Int) -> Int { u8(b, o) | (u8(b, o + 1) << 8) | (u8(b, o + 2) << 16) }

    /// The budget rule over the facts above (tested directly).
    static func judge(bytes: Int, width w: Int, height h: Int, frames: Int) -> Verdict {
        func v(_ p: Plan, _ r: String) -> Verdict { Verdict(plan: p, reason: r, width: w, height: h, frames: frames) }
        if frames < 2 { return v(.notAnimated, "single frame") }
        if w < 1 || h < 1 { return v(.refuse, "empty canvas") }
        let px = w * h
        if w > maxSide || h > maxSide || px > maxStillCanvasPixels { return v(.refuse, "canvas \(w)x\(h) is too large to decode") }
        if bytes > maxBytes { return v(.still, "file is larger than \(maxBytes >> 20) MB") }
        if px > maxCanvasPixels { return v(.still, "canvas \(w)x\(h) is too large to play") }
        if frames > maxFrames { return v(.still, "more than \(maxFrames) frames") }
        if px * frames > maxWorkPixels { return v(.still, "too much work per loop") }
        return v(.animate, "within budget")
    }

    /// The plan for `d`: headers only. Unrecognised bytes are `.notAnimated` (the ordinary `ImageGuard` path decides).
    static func plan(_ d: Data) -> Verdict {
        if let (w, h, n) = scanGif(d) {
            return n == 0 ? Verdict(plan: .refuse, reason: "no frames", width: w, height: h, frames: 0) : judge(bytes: d.count, width: w, height: h, frames: n)
        }
        let b = [UInt8](d.prefix(1 << 20))
        // Animated WebP: VP8X with the animation bit; canvas = 24-bit (w-1, h-1) at 24 / 27; ANMF chunks counted.
        if tag(b, 0, "RIFF"), tag(b, 8, "WEBP") {
            guard tag(b, 12, "VP8X"), b.count > 30, b[20] & 0x02 != 0 else { return Verdict(plan: .notAnimated, reason: "still webp") }
            let w = le24(b, 24) + 1, h = le24(b, 27) + 1
            var all = [UInt8](d)
            if all.count > 64 << 20 { all = [] }
            var o = 12, n = 0
            while o + 8 <= all.count && n <= maxFrames {
                let size = u8(all, o + 4) | (u8(all, o + 5) << 8) | (u8(all, o + 6) << 16) | (u8(all, o + 7) << 24)
                if tag(all, o, "ANMF") { n += 1 }
                let next = o + 8 + size + (size & 1)
                if next > all.count { break }
                o = next
            }
            return judge(bytes: d.count, width: w, height: h, frames: n)
        }
        // APNG: acTL num_frames before the first IDAT; canvas = IHDR.
        if b.count > 33, b[0] == 0x89, tag(b, 1, "PNG") {
            let w = be32(b, 16), h = be32(b, 20)
            var o = 8
            while o + 12 <= b.count {
                let len = be32(b, o)
                if tag(b, o + 4, "acTL"), o + 12 <= b.count { return judge(bytes: d.count, width: w, height: h, frames: be32(b, o + 8)) }
                if tag(b, o + 4, "IDAT") || len > b.count { break }
                o += 12 + len
            }
            return Verdict(plan: .notAnimated, reason: "still png", width: w, height: h, frames: 1)
        }
        return Verdict(plan: .notAnimated, reason: "not an animation")
    }

    /// May a FIRST FRAME of `d` be decoded? False for an animation whose canvas is refused (the decoder would allocate the whole canvas).
    static func stillAllowed(_ d: Data) -> Bool { plan(d).plan != .refuse }

    /// True for a GIF / WebP / APNG with more than one frame whatever the budget says: drives the "GIF" tag on a frozen one.
    static func isAnimation(_ d: Data) -> Bool {
        let v = plan(d)
        return v.plan == .animate || v.plan == .still || (v.plan == .refuse && v.frames >= 2)
    }
}

/// How many chat animations are MOVING right now. Lock-guarded (not actor-bound) so a SwiftUI appear / change closure may call it from
/// whichever isolation the SDK gives it.
enum GifPlayingSlots {
    private final class Counter: @unchecked Sendable { let lock = NSLock(); var n = 0 }
    private static let counter = Counter()
    static func tryAcquire(force: Bool = false) -> Bool {
        counter.lock.lock(); defer { counter.lock.unlock() }
        if !force && counter.n >= GifGuard.maxPlaying { return false }
        counter.n += 1
        return true
    }
    static func release() { counter.lock.lock(); defer { counter.lock.unlock() }; if counter.n > 0 { counter.n -= 1 } }
    static var now: Int { counter.lock.lock(); defer { counter.lock.unlock() }; return counter.n }
}
