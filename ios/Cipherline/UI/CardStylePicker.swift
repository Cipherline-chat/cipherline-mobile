import SwiftUI

/// The card style the message being written carries (desktop composerCardStyle.ts; Android ComposerCardState): a
/// deliberate, PER-MESSAGE choice that resets after the send. While editing it starts as the message's own style and is
/// sent only if changed (`touched`: desktop cardStyleEditField). A value type held in `ComposerFormatState.card`.
struct ComposerCardState {
    /// Canonical style JSON, or nil = plain.
    private(set) var style: String?
    /// The resolved card the composer draws (the SAME renderer as the posted row).
    private(set) var preview: CardFfi?
    var touched = false
    private var beforeEdit: String?

    mutating func set(_ json: String?, conversationId: String, touch: Bool = true) {
        style = json
        preview = json.flatMap { Core.shared.engine.cardStylePreview(styleJson: $0, conversationId: conversationId) }
        if touch { touched = true }
    }
    mutating func startEdit(own: String?, conversationId: String) { let b = style; set(own, conversationId: conversationId, touch: false); beforeEdit = b; touched = false }
    mutating func cancelEdit(conversationId: String) { let b = beforeEdit; set(b, conversationId: conversationId, touch: false); touched = false; beforeEdit = nil }
    mutating func clear() { self = ComposerCardState() }
}

/// "Style this message" (the twin of Android's `CardStylePickerSheet`): None, desktop's templates and the user's
/// "My styles" as a two-column grid of even tiles. Each tile is the REAL card (static) holding a short sample message,
/// so its stripe, gradient, alignment and text colour show; the name sits under it. Styles are created and edited on
/// desktop; the phone only picks one. `sample`: the text the tiles preview (the draft, or the message being restyled);
/// blank = each template's own sample.
struct CardStylePickerSheet: View {
    let conversationId: String
    let current: String?
    var title = "Style this message"
    var sample: String? = nil
    let onPick: (String?) -> Void
    let onDismiss: () -> Void
    @State private var choices: CardChoicesFfi?
    @Environment(\.dynamicTypeSize) private var typeSize
    /// The sample's lines (title 21.5 + gap 2 + two body lines of 20.5, plus a little slack), scaled with the text size.
    @ScaledMetric(relativeTo: .body) private var textH: CGFloat = 69

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    ClText(title, Cl.Roles.modalTitle)
                    ClText("For this message only.", Cl.Roles.caption, tone: .secondary)
                }
                if let c = choices, c.allowed {
                    let own = sample.flatMap(cardSampleOf)
                    // One tile height for every card (the tallest card chrome + the sample's lines), so rows are even.
                    let chrome = (c.templates + c.library).compactMap { $0.card }.map { k in
                        CGFloat(k.padV * 2) + (k.borderWidths.count == 4 ? CGFloat(k.borderWidths[0] + k.borderWidths[2]) : 0)
                    }.max() ?? 0
                    // Two columns, one at accessibility text sizes.
                    let cols = typeSize.isAccessibilitySize ? 1 : 2
                    noneTile(own, current == nil) { pick(nil) }
                    ClSectionLabel(text: "Templates", padded: false).padding(.top, 4)
                    grid(c.templates, cols: cols, tileH: chrome + textH, own: own)
                    ClSectionLabel(text: "My styles", padded: false).padding(.top, 8)
                    if c.library.isEmpty {
                        ClText("Created on desktop — Settings → Message styles", Cl.Roles.caption, tone: .tertiary)
                    } else {
                        grid(c.library, cols: cols, tileH: chrome + textH, own: own)
                    }
                } else {
                    ClText(choices?.reason ?? "Styles aren’t available here.", Cl.Roles.body, tone: .tertiary).padding(.vertical, 12)
                }
            }
            .padding(16)
        }
        .background(Cl.Colors.deep)
        .presentationDetents([.medium, .large])
        .onAppear { choices = Core.shared.engine.cardStyleChoices(conversationId: conversationId) }
    }

    private func pick(_ s: String?) { UIImpactFeedbackGenerator(style: .light).impactOccurred(); onPick(s); onDismiss() }

    private func grid(_ items: [CardChoiceFfi], cols: Int, tileH: CGFloat, own: CardSample?) -> some View {
        let rows = stride(from: 0, to: items.count, by: cols).map { Array(items[$0..<min($0 + cols, items.count)]) }
        return VStack(spacing: 12) {
            ForEach(rows.indices, id: \.self) { i in
                HStack(alignment: .top, spacing: 12) {
                    ForEach(rows[i], id: \.id) { t in
                        tile(t, tileH: tileH, on: current != nil && current == t.styleJson, sample: own ?? cardTemplateSample(t.id))
                    }
                    ForEach(0..<(cols - rows[i].count), id: \.self) { _ in Color.clear.frame(maxWidth: .infinity, maxHeight: 1) }
                }
            }
        }
    }

    /// One style: the real card, static, filling an even tile with a sample message inside; its name under it.
    private func tile(_ t: CardChoiceFfi, tileH: CGFloat, on: Bool, sample: CardSample) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            selectFrame(on: on, label: t.label, hint: t.hint, action: { pick(t.styleJson) }) {
                // Static (no animation in a grid). Every card is exactly tileH tall: the sample gets what the card's own
                // padding and border leave, and the shadow frame's reach above / below is given back (negative padding),
                // so the glow paints into the gaps without making rows uneven.
                let k = t.card.map { var c = $0; c.animation = nil; return c }
                let own = k.map { CGFloat($0.padV * 2) + ($0.borderWidths.count == 4 ? CGFloat($0.borderWidths[0] + $0.borderWidths[2]) : 0) } ?? 0
                let reach = (k?.reach.count ?? 0) == 4 ? k!.reach.map { CGFloat($0) } : [0, 0, 0, 0]
                MessageCardView(card: k) {
                    CardSampleText(sample: sample).frame(maxWidth: .infinity).frame(height: max(0, tileH - own))
                }
                .padding(.top, -reach[0]).padding(.bottom, -reach[2])
                .frame(maxWidth: .infinity)
            }
            ClText(t.label, Cl.Roles.rowSub, color: on ? Cl.Colors.lume : Cl.Colors.muted, lines: 2)
                .padding(.horizontal, 6)
                .accessibilityHidden(true)
        }
        .frame(maxWidth: .infinity)
    }

    /// "None": a compact, full-width tile with the sample as a plain message (dashed outline = no card).
    private func noneTile(_ own: CardSample?, _ on: Bool, _ action: @escaping () -> Void) -> some View {
        selectFrame(on: on, label: "None", hint: "A plain message", action: action) {
            HStack(spacing: 10) {
                ClText("None", Cl.Roles.rowTitle, color: on ? Cl.Colors.lume : Cl.Colors.text)
                ClText(own.map { [$0.heading, $0.body.isEmpty ? nil : $0.body].compactMap { $0 }.joined(separator: " ") } ?? "A plain message",
                       Cl.Roles.body, tone: .secondary, lines: 1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 44)
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Cl.Colors.border, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
        }
    }

    /// The lume selection ring (2 pt, 4 pt clear of the card) and its check badge; the same frame for every tile.
    private func selectFrame<C: View>(on: Bool, label: String, hint: String, action: @escaping () -> Void, @ViewBuilder content: () -> C) -> some View {
        Button(action: action) {
            content()
                .padding(6)
                .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(on ? Cl.Colors.lume : .clear, lineWidth: 2))
                .contentShape(RoundedRectangle(cornerRadius: 16))
        }
        .buttonStyle(.plain)
        // The button itself is the one VoiceOver element: name + hint, selected state.
        .accessibilityLabel(hint.isEmpty ? label : "\(label). \(hint)")
        .accessibilityAddTraits(on ? [.isSelected, .isButton] : .isButton)
        .overlay(alignment: .topTrailing) {
            if on {
                ClIconView(icon: .check, size: 14, color: Cl.Colors.onLume)
                    .frame(width: 20, height: 20).background(Cl.Colors.lume, in: Circle())
                    .offset(x: 4, y: -4).allowsHitTesting(false).accessibilityHidden(true)
            }
        }
    }
}

/// The sample a tile holds: an optional title line and up to two body lines.
struct CardSample: Equatable { var heading: String?; var body: String }

/// Each template's own little message (its purpose at a glance); "My styles" use a neutral one. Same as Android.
func cardTemplateSample(_ id: String) -> CardSample {
    switch id {
    case "rules": return CardSample(heading: "Server rules", body: "Be kind to all.")
    case "announcement": return CardSample(heading: "Big news", body: "v2 is live!")
    case "info": return CardSample(heading: "How to join", body: "Tap the link.")
    case "welcome": return CardSample(heading: "Welcome!", body: "Say hi!")
    case "notice": return CardSample(heading: "Heads up", body: "Down at 9 PM.")
    case "event": return CardSample(heading: "Game night", body: "Friday · 8 PM")
    case "success": return CardSample(heading: "Deployed", body: "All green.")
    case "failure": return CardSample(heading: "Build failed", body: "3 tests broke.")
    default: return CardSample(heading: "Hello there", body: "How it looks.")
    }
}

/// The user's own text as a sample: a leading `#` line becomes the title, the next lines the body (markers dropped).
func cardSampleOf(_ text: String) -> CardSample? {
    let lines = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }.prefix(4).map { l in
        String(["**", "__", "~~", "||", "`"].reduce(l) { $0.replacingOccurrences(of: $1, with: "") }.prefix(120))
    }
    guard let first = lines.first else { return nil }
    if first.hasPrefix("#") || first.hasPrefix("-# ") {
        let h = first.trimmingCharacters(in: CharacterSet(charactersIn: "#-")).trimmingCharacters(in: .whitespaces)
        return CardSample(heading: h.isEmpty ? nil : h, body: lines.dropFirst().joined(separator: "\n"))
    }
    return CardSample(heading: nil, body: lines.joined(separator: "\n"))
}

/// The sample inside a card, in the card's ink (text colour, alignment, title alignment, spacing, glow), centred vertically.
struct CardSampleText: View {
    let sample: CardSample
    @Environment(\.cardInk) private var ink
    var body: some View {
        let col = ink?.color ?? Cl.Colors.text
        let head = ink?.headingAlign ?? ink?.align ?? .leading
        VStack(spacing: 2) {
            if let h = sample.heading {
                ClText(h, Cl.TypeRole(postScriptName: "Fredoka-SemiBold", size: 15, lineHeight: 21.5, tracking: 0), color: col, align: head, lines: 1)
                    .cardTextEffects(ink).multilineTextAlignment(head)
                    .frame(maxWidth: .infinity, alignment: frameAlign(head))
            }
            if !sample.body.isEmpty {
                ClText(sample.body, Cl.TypeRole(postScriptName: "Nunito-Regular", size: 15, lineHeight: 20.5, tracking: 0),
                       color: col.opacity(ink?.color != nil ? 0.92 : 0.86), align: ink?.align ?? .leading, lines: sample.heading != nil ? 2 : 3)
                    .cardTextEffects(ink)
                    .frame(maxWidth: .infinity, alignment: frameAlign(ink?.align ?? .leading))
            }
        }
    }
    private func frameAlign(_ a: TextAlignment) -> Alignment { a == .center ? .center : a == .trailing ? .trailing : .leading }
}

/// A label drawn in a card's ink.
struct CardLabel: View {
    let text: String
    @Environment(\.cardInk) private var ink
    var body: some View { ClText(text, Cl.Roles.body, color: ink?.color ?? Cl.Colors.text, align: ink?.align ?? .leading).cardTextEffects(ink) }
}

/// Settings → Appearance → Message styles (desktop MessageStylesSettings): the reader's mode and a read-only "My styles".
struct MessageStylesSettingsCard: View {
    @State private var mode = Core.shared.engine.messageStylesMode()
    @State private var items: [CardChoiceFfi] = []
    private var hint: String {
        switch mode { case "static": return "Cards keep their look but never move."; case "plain": return "Every message shows as plain text, without its card."; default: return "Cards show with their colours and animation." }
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ClText("Show message styles", Cl.Roles.rowTitle)
            ClText("\(hint) Servers can turn styles off for their channels, and you can show any single message plain from its long-press menu.", Cl.Roles.caption, tone: .secondary)
            Picker("Show message styles", selection: Binding(get: { mode }, set: { m in mode = m; try? Core.shared.engine.setMessageStylesMode(mode: m) })) {
                Text("Show all").tag("all"); Text("Without animation").tag("static"); Text("Plain").tag("plain")
            }.pickerStyle(.segmented)
            ClText("My styles", Cl.Roles.rowTitle).padding(.top, 8)
            ClText("Styles you saved on desktop. Pick one for a message from Styles in the composer’s ^ panel. Styles are created and edited on desktop.", Cl.Roles.caption, tone: .secondary)
            if items.isEmpty { ClText("No saved styles yet.", Cl.Roles.caption, tone: .tertiary) }
            ForEach(items, id: \.id) { c in MessageCardView(card: c.card.map { var x = $0; x.animation = nil; return x }) { CardLabel(text: c.label) } }
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .onAppear { items = Core.shared.engine.cardLibraryItems() }
        .onReceive(Core.shared.events) { e in if case let .ownDataChanged(slot) = e, slot == "card_styles" { items = Core.shared.engine.cardLibraryItems() } }
    }
}

/// The composer's placeholder inside a card: a dimmer share of the card's text colour (desktop message-card.css).
struct CardPlaceholder: View {
    let text: String
    @Environment(\.cardInk) private var ink
    var body: some View {
        ClText(text, Cl.TypeRole(postScriptName: "Nunito-Regular", size: 15, lineHeight: 22, tracking: 0),
               color: (ink?.color ?? Cl.Colors.text).opacity(ink?.color != nil ? 0.78 : 0.58), lines: 1)
            .allowsHitTesting(false)
    }
}
