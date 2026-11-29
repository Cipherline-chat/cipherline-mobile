import SwiftUI
import UIKit

/// The composer's text field, backed by a `UITextView` (SwiftUI's iOS 16 `TextField` exposes no
/// caret). It reports the caret (UTF-16 offset of the selection end) so the `@` / `:emoji` /
/// `#channel` triggers read where you are typing and a pick inserts there, like Android; it lets
/// an image on the pasteboard be pasted into the composer (desktop pastes images into the box);
/// and a hardware keyboard's Return sends while Shift+Return makes a newline.
struct ComposerTextView: UIViewRepresentable {
    @Binding var text: String
    @Binding var caret: Int
    /// Set to move the caret (after an app-made edit); cleared once applied.
    @Binding var forcedCaret: Int?
    @Binding var focused: Bool
    var maxLines = 5
    /// The selection (UTF-16), for the formatting panel; and one to apply after a formatting edit (cleared once applied).
    var selection: Binding<NSRange>? = nil
    var forcedSelection: Binding<NSRange?>? = nil
    /// The picked message font: the box shows it, and the markup is styled in place (FormattedText.swift ComposerStyling).
    var styleFont: String? = nil
    /// msg-styles: the message is being written inside its card (1:1 with the posted row): the row's body size and the card's ink.
    var cardInk: CardInk? = nil
    var inCard = false
    var onPasteImages: ([UIImage]) -> Void
    var onSend: () -> Void

    /// perf-b: UIKit builds its first `UITextView` / TextKit stack slowly (4.5 % of the first chat open, on the main thread while the
    /// page slid in). One throwaway text view, set up and measured like the composer's, pays that once at idle (ThreadPrefetch.warmUIOnce).
    static func prewarm() {
        let v = PasteTextView()
        v.textContainerInset = .zero
        v.textContainer.lineFragmentPadding = 0
        v.font = UIFont(name: "Nunito-Regular", size: 14.5) ?? .systemFont(ofSize: 14.5)
        v.text = "Aa"
        _ = v.sizeThatFits(CGSize(width: 240, height: CGFloat.greatestFiniteMagnitude))
        v.layoutIfNeeded()
    }

    func makeUIView(context: Context) -> PasteTextView {
        let v = PasteTextView()
        v.delegate = context.coordinator
        v.backgroundColor = .clear
        v.textContainerInset = .zero
        v.textContainer.lineFragmentPadding = 0
        v.font = UIFont(name: "Nunito-Regular", size: 14.5) ?? .systemFont(ofSize: 14.5)
        v.textColor = UIColor(Cl.Colors.text)
        v.tintColor = UIColor(Cl.Colors.lume)
        v.keyboardAppearance = ClTheme.palette.lightAppearance ? .light : .dark   // app themes (updateUIView keeps it in step)
        v.isScrollEnabled = true
        v.showsVerticalScrollIndicator = false
        v.autocorrectionType = .default
        v.returnKeyType = .default
        v.accessibilityLabel = "Message"
        v.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        v.onPasteImages = { context.coordinator.parent.onPasteImages($0) }
        v.onReturn = { context.coordinator.parent.onSend() }
        context.coordinator.before = text
        return v
    }

    func updateUIView(_ v: PasteTextView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.updating = true
        defer { context.coordinator.updating = false }
        // App themes: keyboard, ink and caret follow the theme (reading the palette here re-runs this on a switch).
        let kb: UIKeyboardAppearance = ClTheme.palette.lightAppearance ? .light : .dark
        if v.keyboardAppearance != kb { v.keyboardAppearance = kb; v.textColor = UIColor(Cl.Colors.text); context.coordinator.styledFor = nil; v.reloadInputViews() }
        // Never overwrite while an IME composition is in flight.
        if v.text != text, v.markedTextRange == nil {
            v.text = text
            context.coordinator.before = text
            let at = min(forcedCaret ?? (text as NSString).length, (text as NSString).length)
            v.selectedRange = NSRange(location: at, length: 0)
            DispatchQueue.main.async { if self.caret != at { self.caret = at }; self.forcedCaret = nil }
        } else if let f = forcedCaret {
            let at = min(f, (text as NSString).length)
            v.selectedRange = NSRange(location: at, length: 0)
            DispatchQueue.main.async { if self.caret != at { self.caret = at }; self.forcedCaret = nil }
        }
        if let fs = forcedSelection?.wrappedValue, v.markedTextRange == nil {
            let len = (text as NSString).length
            let r = NSRange(location: min(fs.location, len), length: max(0, min(fs.length, len - min(fs.location, len))))
            v.selectedRange = r
            DispatchQueue.main.async { self.forcedSelection?.wrappedValue = nil; self.selection?.wrappedValue = r; self.caret = r.location + r.length }
        }
        // Settings → Accessibility (message text size × Dynamic Type, Font, Bold Text, line / letter spacing): a UITextView does
        // not follow SwiftUI's Dynamic Type by itself, so the composer's size is worked out here (it was a fixed 14.5 pt).
        let a11y = ComposerA11y(context.environment, inCard: inCard)
        if context.coordinator.styledFor != text || context.coordinator.styledFont != styleFont || context.coordinator.styledInk != cardInk || context.coordinator.styledInCard != inCard || context.coordinator.styledA11y != a11y {
            context.coordinator.styledA11y = a11y
            ComposerStyling.apply(v, font: styleFont, ink: cardInk, inCard: inCard, a11y: a11y)
            v.tintColor = UIColor(cardInk?.color ?? Cl.Colors.lume)
            context.coordinator.styledFor = text; context.coordinator.styledFont = styleFont; context.coordinator.styledInk = cardInk; context.coordinator.styledInCard = inCard
        }
        if focused, !v.isFirstResponder { DispatchQueue.main.async { v.becomeFirstResponder() } }
        else if !focused, v.isFirstResponder { DispatchQueue.main.async { v.resignFirstResponder() } }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: PasteTextView, context: Context) -> CGSize? {
        let w = proposal.width ?? 240
        let line = uiView.font?.lineHeight ?? 18
        let fit = uiView.sizeThatFits(CGSize(width: w, height: .greatestFiniteMagnitude)).height
        // In a card (msg-styles) the box is fit-content like the posted card: as wide as its widest line, at most `w`.
        if inCard {
            let natural = ceil(uiView.attributedText.boundingRect(with: CGSize(width: w, height: .greatestFiniteMagnitude), options: [.usesLineFragmentOrigin, .usesFontLeading], context: nil).width)
            return CGSize(width: min(w, max(natural + 2, 4)), height: min(max(fit, line), line * CGFloat(max(maxLines, 8))))
        }
        return CGSize(width: w, height: min(max(fit, line), line * CGFloat(maxLines)))
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: ComposerTextView
        var updating = false
        var styledFor: String?
        var styledFont: String?
        var styledInk: CardInk?
        var styledInCard = false
        var styledA11y: ComposerA11y? = nil
        /// The text before the last change (the newline key on a list line continues the list).
        var before = ""
        init(_ p: ComposerTextView) { parent = p }
        func textViewDidChange(_ tv: UITextView) {
            var t = tv.text ?? ""
            // The newline key on a `- ` / `1. ` line adds the next item, or ends the list on an empty one (desktop Shift+Enter).
            let ns = t as NSString, prev = before as NSString, at = tv.selectedRange.location
            if tv.markedTextRange == nil, tv.selectedRange.length == 0, ns.length == prev.length + 1, at >= 1, ns.substring(with: NSRange(location: at - 1, length: 1)) == "\n",
               ns.replacingCharacters(in: NSRange(location: at - 1, length: 1), with: "") == before,
               let r = formatContinueList(value: before, selStart: UInt32(at - 1), selEnd: UInt32(at - 1)) {
                tv.text = r.value; t = r.value
                tv.selectedRange = NSRange(location: Int(r.selStart), length: Int(r.selEnd) - Int(r.selStart))
            }
            before = t
            if tv.markedTextRange == nil { ComposerStyling.apply(tv, font: parent.styleFont, ink: parent.cardInk, inCard: parent.inCard); styledFor = t; styledFont = parent.styleFont }
            let c = tv.selectedRange.location + tv.selectedRange.length
            // Synchronous: an async write left the binding stale, and the next update pass put the
            // OLD text back (typed characters landed out of order).
            parent.text = t; parent.caret = c
        }
        func textViewDidChangeSelection(_ tv: UITextView) {
            let c = tv.selectedRange.location + tv.selectedRange.length
            if updating { return }
            let r = tv.selectedRange
            DispatchQueue.main.async { if self.parent.selection?.wrappedValue != r { self.parent.selection?.wrappedValue = r } }
            DispatchQueue.main.async { if self.parent.caret != c { self.parent.caret = c } }
        }
        func textViewDidBeginEditing(_ tv: UITextView) { DispatchQueue.main.async { self.parent.focused = true } }
        func textViewDidEndEditing(_ tv: UITextView) { DispatchQueue.main.async { self.parent.focused = false } }
    }
}

final class PasteTextView: UITextView {
    var onPasteImages: (([UIImage]) -> Void)?
    var onReturn: (() -> Void)?
    /// The composer that has the keyboard right now, if any (ios-chrome-pass F: "is the composer really focused?").
    static weak var editing: PasteTextView?
    static var anyEditing: Bool { editing?.isFirstResponder == true && editing?.window != nil }

    override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok { Self.editing = self }
        return ok
    }
    override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        if ok, Self.editing === self { Self.editing = nil }
        return ok
    }

    /// An image on the pasteboard (and no text) pastes as an attachment, not into the text.
    override func paste(_ sender: Any?) {
        let pb = UIPasteboard.general
        if pb.hasImages, !pb.hasStrings {
            let imgs = pb.images ?? (pb.image.map { [$0] } ?? [])
            if !imgs.isEmpty { onPasteImages?(imgs); return }
        }
        super.paste(sender)
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)), UIPasteboard.general.hasImages { return true }
        return super.canPerformAction(action, withSender: sender)
    }

    // A hardware keyboard: Return sends, Shift+Return is a newline. Touch keyboards send "\n"
    // through the text system, not as a key command, so they still insert a newline.
    override var keyCommands: [UIKeyCommand]? {
        let send = UIKeyCommand(input: "\r", modifierFlags: [], action: #selector(sendKey))
        let newline = UIKeyCommand(input: "\r", modifierFlags: .shift, action: #selector(newlineKey))
        send.wantsPriorityOverSystemBehavior = true
        newline.wantsPriorityOverSystemBehavior = true
        return [send, newline]
    }
    @objc private func sendKey() { onReturn?() }
    @objc private func newlineKey() { insertText("\n") }
}


/// The composer's text metrics under Settings → Accessibility (the posted row's rules, A11yStore.messageRole), in UIKit points.
struct ComposerA11y: Equatable {
    var name: String
    var size: CGFloat
    var relaxed: Bool
    var kern: CGFloat
    init(_ env: EnvironmentValues, inCard: Bool) {
        let store = A11yStore.shared
        let base = Cl.TypeRole(postScriptName: "Nunito-Regular", size: inCard ? 15 : 14.5, lineHeight: inCard ? 22 : 20, tracking: 0)
        let r = store.messageRole(base, dts: env.dynamicTypeSize, bold: env.legibilityWeight == .bold)
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(env.dynamicTypeSize))
        name = r.postScriptName
        size = UIFontMetrics(forTextStyle: .body).scaledValue(for: r.size, compatibleWith: traits)
        relaxed = store.relaxed
        kern = store.wide ? 0.06 * size : 0
    }
}
