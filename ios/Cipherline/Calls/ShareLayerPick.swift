import Foundation

/// Which copy of a WATCHED screen share this phone asks the SFU for (twin of Android `ShareLayerPick`, calls-4; desktop
/// `pickShareLayer`). The sharer publishes [lighter copy (<= 720p, <= 30 fps), full]; a phone shows ~500-700 px of that
/// picture on the stage, so the full layer (seen: 3440x1440, 77 fps, 24 Mbit/s) is several times more than it can display.
///
/// LiveKit Swift does not expose the publication's layer list (Android reads it by reflection), so iOS cannot pick the
/// layer itself. It tells the SFU how big the picture is ON SCREEN (`set(preferredDimensions:)`) and the SFU picks the
/// smallest layer that covers it (its own tolerance is 0.9, close to desktop's 1 / 1.15). Fullscreen and PiP still ask
/// for the full layer outright. Pure, so every rule is a unit test.
enum ShareLayerPick {
    /// A re-ask needs the shown picture to have changed by more than this (px, either side): rotation and layout
    /// changes pass, sub-pixel layout noise does not (Android: 24).
    static let resizeStep = 24

    /// Size, in device pixels, of an `aspect` (w / h) picture letterboxed (fit) into a `viewW` x `viewH` view.
    /// nil = the view is not measured. Unknown aspect = the view itself.
    static func need(viewW: Int, viewH: Int, aspect: Double?) -> (w: Int, h: Int)? {
        guard viewW > 0, viewH > 0 else { return nil }
        guard let a = aspect, a > 0.01 else { return (viewW, viewH) }
        let shownW = min(Double(viewW), Double(viewH) * a)
        return (max(1, Int(shownW.rounded())), max(1, Int((shownW / a).rounded())))
    }

    static func changed(_ before: (w: Int, h: Int)?, _ now: (w: Int, h: Int)) -> Bool {
        guard let b = before else { return true }
        return abs(b.w - now.w) > resizeStep || abs(b.h - now.h) > resizeStep
    }
}

/// Desktop ShareLossFallback's "no lower layer" rule (Android `CallRoom.shareLowTick`): the sharer can switch the
/// lighter copy off, and the SFU then forwards NOTHING to a viewer who asked for it (a frozen picture). While this phone
/// asks for a fitted picture and no frame arrives for `quietMs`, ask for the full layer instead: for the rest of the
/// share when the fitted request never delivered, for `retryMs` when it had (a still screen, or the copy stopped) and
/// then try the fitted one again. iOS has no receive statistics, so "delivered" = decoded frames.
struct ShareQuiet: Equatable {
    static let quietMs: Int64 = 4_000
    static let retryMs: Int64 = 60_000
    /// Frames in the first moments after the request are still the previous layer in flight: they do not prove the copy runs.
    static let settleMs: Int64 = 2_000
    static let forGood = Int64.max

    enum Step: Equatable { case none, forceFull(delivered: Bool), retryFit }

    private(set) var fitSince: Int64?
    private(set) var delivered = false
    private(set) var quietSince: Int64?
    /// Until when the full layer is forced (`forGood` = the rest of the share).
    private(set) var fullUntil: Int64?

    var forced: Bool { fullUntil != nil }

    /// ios-call-2 #8: a fitted copy stalled (> 1 s without a frame): the full layer for the rest of this share. Full screen
    /// (always the full layer) never went dark, so the lighter copy is not worth another dark gap at the next 60 s retry.
    mutating func forceFull(nowMs: Int64) {
        fullUntil = Self.forGood; fitSince = nil; quietSince = nil; delivered = false
    }

    /// One tick. `fitting` = the fitted request is what was last sent for this share; `frames` = frames decoded since the last tick.
    mutating func step(fitting: Bool, frames: Int, nowMs: Int64) -> Step {
        if let until = fullUntil {
            guard until != Self.forGood, nowMs >= until else { return .none }
            fullUntil = nil; fitSince = nil; quietSince = nil; delivered = false
            return .retryFit
        }
        guard fitting else { fitSince = nil; quietSince = nil; delivered = false; return .none }
        let since = fitSince ?? nowMs
        fitSince = since
        if frames > 0 {
            if nowMs - since >= Self.settleMs { delivered = true }
            quietSince = nil
            return .none
        }
        let quiet = quietSince ?? nowMs
        quietSince = quiet
        guard nowMs - quiet >= Self.quietMs else { return .none }
        let had = delivered
        quietSince = nil; fitSince = nil; delivered = false
        fullUntil = had ? nowMs + Self.retryMs : Self.forGood
        return .forceFull(delivered: had)
    }
}

/// ios-call-2 #8: when a watched share counts as stalled.
enum ShareStall {
    /// More than this without a decoded frame while subscribed and unmuted.
    static let thresholdMs: Int64 = 1_000
    /// Still stalled this long after the full layer was asked for: one off/on of the subscription (keyframe request).
    static let reenableMs: Int64 = 4_000
}
