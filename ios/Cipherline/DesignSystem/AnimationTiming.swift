import Foundation

/// Pure timing for an animated picture played as a discrete Core Animation keyframe animation (ios-chrome-2 item 2). No UIKit, so
/// CipherlineLogicTests covers it.
enum AnimationTiming {
    /// Key times for `durations` (seconds per frame): one more entry than frames, starting at 0 and ending at exactly 1 — what a
    /// `.discrete` CAKeyframeAnimation needs so that frame i shows from keyTimes[i] to keyTimes[i + 1], i.e. for ITS OWN duration.
    /// Non-finite or non-positive durations count as the 20 ms floor every decoder clamps to.
    static func keyTimes(_ durations: [Double]) -> [Double] {
        guard !durations.isEmpty else { return [0, 1] }
        let d = durations.map { $0.isFinite && $0 > 0 ? max($0, 0.02) : 0.02 }
        let total = d.reduce(0, +)
        var out = [0.0]
        var acc = 0.0
        for x in d.dropLast() { acc += x; out.append(min(acc / total, 1)) }
        out.append(1)
        return out
    }
}
