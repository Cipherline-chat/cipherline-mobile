import CoreGraphics

/// sheets-avatars: the pure part of `ClHugSheet` (logic-tested). The measured content height becomes the sheet's one detent,
/// rounded up to whole points (a fractional detent re-measures and jitters by a sub-point every layout pass); 0 / negative /
/// non-finite = not measured yet.
enum ClHugSheetMath {
    static let bottomAnchor = "cl-hug-sheet-end"
    static func detent(_ measured: CGFloat) -> CGFloat {
        guard measured.isFinite, measured > 0 else { return 0 }
        return measured.rounded(.up)
    }

    /// With the keyboard up the sheet stands on the keyboard, where there is no home indicator: iOS still adds the bottom safe
    /// area to a `.height` detent, so it is taken off here (never below the content's own height minus that inset, never < 1).
    static func detent(_ h: CGFloat, keyboardUp: Bool, bottomInset: CGFloat) -> CGFloat {
        let base = detent(h)
        guard base > 0, keyboardUp, bottomInset.isFinite, bottomInset > 0 else { return base }
        return max(1, base - bottomInset.rounded(.up))
    }

    /// ios-verify-fixes (a): with the keyboard up the sheet stands on the keyboard and may not grow past the room between the
    /// keyboard and the status bar / Dynamic Island (`topInset`) less a `gap`; content taller than that scrolls inside the sheet.
    /// Unknown geometry (0 window / keyboard height) leaves the keyboard detent as it was.
    static func keyboardDetent(_ h: CGFloat, bottomInset: CGFloat, windowHeight: CGFloat, keyboardHeight: CGFloat, topInset: CGFloat, gap: CGFloat = 12) -> CGFloat {
        let base = detent(h, keyboardUp: keyboardHeight > 0, bottomInset: bottomInset)
        guard base > 0, windowHeight.isFinite, keyboardHeight.isFinite, windowHeight > 0, keyboardHeight > 0 else { return base }
        // iOS still adds the home-indicator inset to a `.height` detent while the sheet stands on the keyboard (measured on a 13 mini:
        // a 413 pt detent drew 447 pt and was clamped at the status bar), so the cap leaves that inset out too.
        let room = (windowHeight - keyboardHeight - max(topInset, 0) - gap - max(bottomInset, 0)).rounded(.down)
        guard room >= 1 else { return base }
        return min(base, room)
    }
}

