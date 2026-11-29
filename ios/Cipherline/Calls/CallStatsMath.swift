import Foundation

/// Pure rules behind the call-report video numbers and the share-subscription grace (ios-share-q). No LiveKit import, so every
/// rule is a unit test (`CallStatsMathTests`).

/// A watched share that drops out of the layout plan (focus <-> grid, page flip, strip scroll) keeps being received, at the lighter
/// copy, for this long before it is switched off on the SFU. A resumed share shows nothing until the sharer's next keyframe and a
/// still screen has none to give, so a brief absence from the plan must not become a pause. Hide Video and a backgrounded app
/// switch off at once (they are not layout noise).
enum ShareOffGrace {
    static let holdMs: Int64 = 15_000
    static let recheckSeconds: Double = 16
    static func holds(sinceMs: Int64, nowMs: Int64) -> Bool { nowMs - sinceMs < holdMs }
}

enum CallStatsMath {
    /// kbit/s from two byte counters `dtSeconds` apart; nil when the counters went backwards or no time passed.
    static func kbps(prevBytes: UInt64?, bytes: UInt64?, dtSeconds: Double) -> Int? {
        guard let p = prevBytes, let b = bytes, b >= p, dtSeconds > 0.2 else { return nil }
        return Int((Double(b - p) * 8 / dtSeconds / 1000).rounded())
    }

    /// Packet loss over an interval, percent, from cumulative lost / received counters. nil when nothing arrived or lost.
    static func lossPct(prevLost: Int64?, lost: Int64?, prevRecv: UInt64?, recv: UInt64?) -> Double? {
        guard let pl = prevLost, let l = lost, let pr = prevRecv, let r = recv, l >= pl, r >= pr else { return nil }
        let dl = Double(l - pl), dr = Double(r - pr)
        guard dl + dr > 0 else { return nil }
        return (dl / (dl + dr) * 1000).rounded() / 10
    }

    /// `video/VP8` -> `vp8`, `video/H265` -> `h265`. nil when empty.
    static func codecName(_ mime: String?) -> String? {
        guard let m = mime, !m.isEmpty else { return nil }
        let tail = m.split(separator: "/").last.map(String.init) ?? m
        return token(tail.lowercased(), max: 16)
    }

    /// H.264 `profile-level-id=64001f` -> `64001f`.
    static func profileLevel(fmtp: String?) -> String? {
        guard let f = fmtp, let r = f.range(of: "profile-level-id=") else { return nil }
        let id = f[r.upperBound...].prefix(6).lowercased()
        return id.count == 6 && id.allSatisfy({ $0.isHexDigit }) ? String(id) : nil
    }

    /// A detail-safe word: letters, digits, `_ . : -`, never longer than `max`, nil when nothing is left.
    static func token(_ s: String?, max: Int = 40) -> String? {
        guard let s else { return nil }
        var out = ""
        var lastUs = true
        for c in s.unicodeScalars {
            if (c.value < 128) && (CharacterSet.alphanumerics.contains(c) || ".:-_".unicodeScalars.contains(c)) { out.unicodeScalars.append(c); lastUs = false }
            else if !lastUs { out.append("_"); lastUs = true }
        }
        let t = String(out.trimmingCharacters(in: CharacterSet(charactersIn: "_")).prefix(max))
        return t.isEmpty ? nil : t
    }

    /// Escape-free JSON for a flat detail object (numbers, bools, safe words only; anything else is dropped here too).
    static func detailJson(_ d: [(String, Any)]) -> String {
        var parts: [String] = []
        for (k, v) in d.prefix(12) {
            switch v {
            case let b as Bool: parts.append("\"\(k)\":\(b)")
            case let i as Int: parts.append("\"\(k)\":\(i)")
            case let u as UInt: parts.append("\"\(k)\":\(u)")
            case let u as UInt64: parts.append("\"\(k)\":\(u)")
            case let i as Int64: parts.append("\"\(k)\":\(i)")
            case let x as Double: if x.isFinite { parts.append("\"\(k)\":\((x * 10).rounded() / 10)") }
            case let s as String: if let t = token(s, max: 40) { parts.append("\"\(k)\":\"\(t)\"") }
            default: break
            }
        }
        return "{" + parts.joined(separator: ",") + "}"
    }
}

/// One received video track's health, judged from two readings (the report must show a STALLED received track, not just a
/// low fps number). `bytes` keep arriving but `framesDecoded` does not advance = the decoder (or the E2EE cryptor in front of
/// it) is not producing pictures; no bytes either = nothing is being forwarded (paused layer, congestion, sharer idle).
struct RxStallJudge {
    enum State: String { case ok, noBytes = "no_bytes", stalled, frozen }
    private var lastDecoded: UInt?
    private var lastBytes: UInt64?
    private var lastFreezes: UInt?
    private(set) var flatTicks = 0
    private(set) var state: State = .ok

    /// A static screen share legitimately decodes almost nothing; `isShare` raises the number of flat readings that count.
    mutating func update(decoded: UInt?, bytes: UInt64?, freezes: UInt?, isShare: Bool) -> State {
        defer { lastDecoded = decoded; lastBytes = bytes; lastFreezes = freezes }
        guard let d = decoded, let ld = lastDecoded else { state = .ok; flatTicks = 0; return state }
        let moved = d > ld
        let bytesMoved = (bytes ?? 0) > (lastBytes ?? 0) + (isShare ? 2_000 : 0)
        if let f = freezes, let lf = lastFreezes, f > lf { flatTicks = 0; state = .frozen; return state }
        if moved { flatTicks = 0; state = .ok; return state }
        flatTicks += 1
        let need = isShare ? 4 : 2
        if flatTicks >= need { state = bytesMoved ? .stalled : .noBytes }
        else { state = .ok }
        return state
    }
}
