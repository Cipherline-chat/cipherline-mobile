import SwiftUI

// Layouts that never truncate (usability2, 2026-11-15) — the iOS twin of Android design/Adaptive.kt.
//   • A row of buttons shares the width equally while every label fits on one line; otherwise the
//     buttons stack full width, the LAST one (the primary action, by convention) on top.
//   • A settings row keeps its trailing control beside the text only while the text keeps a
//     readable column (≥ 55 % of the row); otherwise the control drops under the text.

/// Buttons side by side at equal widths when they fit, else stacked full width (primary first).
struct ClButtonRow: Layout {
    var gap: CGFloat = 10

    private func fits(_ subviews: Subviews, width: CGFloat) -> Bool {
        let n = CGFloat(subviews.count)
        let cell = (width - gap * (n - 1)) / n
        return subviews.allSatisfy { $0.sizeThatFits(.unspecified).width <= cell }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard !subviews.isEmpty else { return .zero }
        let width = proposal.width ?? subviews.reduce(0) { $0 + $1.sizeThatFits(.unspecified).width } + gap * CGFloat(subviews.count - 1)
        if fits(subviews, width: width) {
            let cell = (width - gap * CGFloat(subviews.count - 1)) / CGFloat(subviews.count)
            let h = subviews.map { $0.sizeThatFits(ProposedViewSize(width: cell, height: nil)).height }.max() ?? 0
            return CGSize(width: width, height: h)
        }
        let hs = subviews.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }
        return CGSize(width: width, height: hs.reduce(0, +) + gap * 0.6 * CGFloat(subviews.count - 1))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard !subviews.isEmpty else { return }
        let width = bounds.width
        if fits(subviews, width: width) {
            let cell = (width - gap * CGFloat(subviews.count - 1)) / CGFloat(subviews.count)
            var x = bounds.minX
            for s in subviews {
                s.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(width: cell, height: nil))
                x += cell + gap
            }
        } else {
            var y = bounds.minY
            for s in subviews.reversed() {
                let h = s.sizeThatFits(ProposedViewSize(width: width, height: nil)).height
                s.place(at: CGPoint(x: bounds.minX, y: y), anchor: .topLeading, proposal: ProposedViewSize(width: width, height: nil))
                y += h + gap * 0.6
            }
        }
    }
}

/// Text beside a trailing control while the text keeps ≥ `minTextFraction` of the row, else the
/// control under the text. Exactly two subviews: text first, control second.
struct AdaptiveTrailing: Layout {
    var gap: CGFloat = 14
    var stackGap: CGFloat = 10
    var minTextFraction: CGFloat = 0.55
    /// …and never narrower than this (pt), so a word is never broken letter by letter.
    var minTextWidth: CGFloat = 112

    private func beside(_ subviews: Subviews, width: CGFloat) -> Bool {
        guard subviews.count == 2 else { return true }
        return width - subviews[1].sizeThatFits(.unspecified).width - gap >= max(width * minTextFraction, minTextWidth)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        // One child (no control, or a stacked row whose control is inside the text column): just the text.
        if subviews.count == 1 { return subviews[0].sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)) }
        guard subviews.count == 2 else { return .zero }
        let width = proposal.width ?? 320
        let ctrl = subviews[1].sizeThatFits(.unspecified)
        if beside(subviews, width: width) {
            let t = subviews[0].sizeThatFits(ProposedViewSize(width: width - ctrl.width - gap, height: nil))
            return CGSize(width: width, height: max(t.height, ctrl.height))
        }
        let t = subviews[0].sizeThatFits(ProposedViewSize(width: width, height: nil))
        let c = subviews[1].sizeThatFits(ProposedViewSize(width: width, height: nil))
        return CGSize(width: width, height: t.height + stackGap + c.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        if subviews.count == 1 { subviews[0].place(at: bounds.origin, anchor: .topLeading, proposal: ProposedViewSize(width: bounds.width, height: nil)); return }
        guard subviews.count == 2 else { return }
        let width = bounds.width
        let ctrl = subviews[1].sizeThatFits(.unspecified)
        if beside(subviews, width: width) {
            subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(width: width - ctrl.width - gap, height: nil))
            subviews[1].place(at: CGPoint(x: bounds.maxX, y: bounds.midY), anchor: .trailing, proposal: ProposedViewSize(width: ctrl.width, height: nil))
        } else {
            let t = subviews[0].sizeThatFits(ProposedViewSize(width: width, height: nil))
            subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: width, height: nil))
            subviews[1].place(at: CGPoint(x: bounds.minX, y: bounds.minY + t.height + stackGap), anchor: .topLeading, proposal: ProposedViewSize(width: width, height: nil))
        }
    }
}

/// Two equal fields side by side (Messages / Attachments retention), or stacked when a half would be
/// narrower than `minHalf` ("6 m…" at a large text size on a small phone). Twin of Android AdaptivePair.
struct AdaptivePair: Layout {
    var gap: CGFloat = 8
    var minHalf: CGFloat = 120

    private func sideBySide(_ width: CGFloat) -> Bool { (width - gap) / 2 >= minHalf }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        if sideBySide(width) {
            let half = (width - gap) / 2
            let h = subviews.map { $0.sizeThatFits(ProposedViewSize(width: half, height: nil)).height }.max() ?? 0
            return CGSize(width: width, height: h)
        }
        let hs = subviews.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }
        return CGSize(width: width, height: hs.reduce(0, +) + gap * CGFloat(max(0, subviews.count - 1)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        if sideBySide(bounds.width) {
            let half = (bounds.width - gap) / 2
            for (i, s) in subviews.enumerated() {
                s.place(at: CGPoint(x: bounds.minX + CGFloat(i) * (half + gap), y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: half, height: nil))
            }
        } else {
            var y = bounds.minY
            for s in subviews {
                let h = s.sizeThatFits(ProposedViewSize(width: bounds.width, height: nil)).height
                s.place(at: CGPoint(x: bounds.minX, y: y), anchor: .topLeading, proposal: ProposedViewSize(width: bounds.width, height: nil))
                y += h + gap
            }
        }
    }
}

/// Whether the software keyboard is on screen. The top banners step aside while it is: typing needs
/// the whole (already halved) screen (Android usability2: a reply left no room for the thread).
final class KeyboardState: ObservableObject {
    static let shared = KeyboardState()
    @Published private(set) var visible = false
    private var tokens: [NSObjectProtocol] = []
    private init() {
        let nc = NotificationCenter.default
        tokens.append(nc.addObserver(forName: UIResponder.keyboardWillShowNotification, object: nil, queue: .main) { [weak self] _ in self?.visible = true })
        tokens.append(nc.addObserver(forName: UIResponder.keyboardWillHideNotification, object: nil, queue: .main) { [weak self] _ in self?.visible = false })
    }
}

/// usertest3 / ux-polish (Android twin): a "narrow" phone or a large text size — the screen's width in
/// points divided by the Dynamic Type scale is under 330. Headers and rows drop secondary buttons then
/// (they stay reachable elsewhere) so names are not cut to "…". Read `dynamicTypeSize` from the
/// environment in the view so it re-evaluates when the text size changes.
func isNarrowLayout(_ size: DynamicTypeSize) -> Bool {
    let scale = UIFontMetrics.default.scaledValue(for: 100, compatibleWith: UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(size))) / 100
    return UIScreen.main.bounds.width / max(scale, 0.5) < 330
}

/// dm-status: room for the DM header's shield next to the avatar, name and call buttons (Android twin: width / fontScale >= 400 dp).
func isRoomyHeader(_ size: DynamicTypeSize) -> Bool {
    let scale = UIFontMetrics.default.scaledValue(for: 100, compatibleWith: UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(size))) / 100
    return UIScreen.main.bounds.width / max(scale, 0.5) >= 400
}
