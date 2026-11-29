import SwiftUI
import UIKit
import CoreText

// Desktop's message formatting (components/formatting/FormattedText.tsx + FormatParts.tsx + styles/formatting.css),
// drawn from the core's parse (`formatMessage`, the Rust port of desktop markdown.ts checked against desktop's own
// answers). The SwiftUI twin of android ui/FormattedText.kt. WRITTEN BLIND: the Mac build host is unreachable, so this
// file has not been compiled.
//
// Blocks in a VStack; a quote is a left bar around its blocks. Every run of ordinary text goes through the thread's
// own leaf renderer (mentions, `#channel`, bare-URL links), so those keep working inside formatting. Masked links open
// through `openLink` with their label: the shared "You're leaving Cipherline" sheet shows the full URL and, when the label
// names another site, says so (desktop dropped its own masked-link confirm for it). Spoilers are hidden and inert until tapped.

final class FormattedCache {
    static let shared = FormattedCache()
    private var map: [String: FormattedFfi] = [:]
    private var order: [String] = []
    func get(_ text: String, truncated: Bool = false) -> FormattedFfi {
        let k = (truncated ? "1" : "0") + text
        if let hit = map[k] { return hit }
        let out = formatMessage(text: text, truncated: truncated)
        map[k] = out; order.append(k)
        if order.count > 400 { map.removeValue(forKey: order.removeFirst()) }
        return out
    }
}

/// The message fonts (desktop MESSAGE_FONTS): latin subsets of desktop's own files, bundled (Fonts/msg_*.ttf). Never fetched.
enum MessageFonts {
    private static let files = ["msg_lora_400_normal", "msg_lora_400_italic", "msg_lora_700_normal", "msg_lora_700_italic", "msg_caveat_400_normal", "msg_caveat_700_normal",
                                "msg_special_elite_400_normal", "msg_permanent_marker_400_normal", "msg_atkinson_hyperlegible_400_normal", "msg_atkinson_hyperlegible_400_italic",
                                "msg_atkinson_hyperlegible_700_normal", "msg_atkinson_hyperlegible_700_italic"]
    private static let registered: Bool = {
        for n in files { if let u = Bundle.main.url(forResource: n, withExtension: "ttf") { CTFontManagerRegisterFontsForURL(u as CFURL, .process, nil) } }
        return true
    }()
    /// perf-b: registers the fonts ahead of the first chat open (ThreadPrefetch.warmUIOnce, off the main thread); the lazy `registered`
    /// is a one-time initializer, so a composer that asks meanwhile simply waits for the same single registration.
    static func prewarm() { _ = registered }
    /// PostScript name of the regular face for a font id, or nil for the default.
    static func postScript(_ id: String?) -> String? {
        _ = registered
        switch id {
        case "serif": return "Lora-Regular"
        case "mono": return "JetBrainsMono-Regular"
        case "hand": return "Caveat-Regular"
        case "typewriter": return "SpecialElite-Regular"
        case "marker": return "PermanentMarker-Regular"
        case "readable": return "AtkinsonHyperlegible-Regular"
        default: return nil
        }
    }
    /// Desktop's per-face `size-adjust`: Caveat 115 %, Permanent Marker 88 %.
    static func adjust(_ id: String?) -> CGFloat { id == "hand" ? 1.15 : id == "marker" ? 0.88 : 1 }
}

/// The body role with the message's own font and size (desktop `--cl-msg-scale`, the `font` field).
func withMessageStyle(_ role: Cl.TypeRole, _ s: MessageStyleFfi?) -> Cl.TypeRole {
    guard let s, s.font != nil || s.scale != 1 else { return role }
    let k = CGFloat(s.scale) * MessageFonts.adjust(s.font)
    return Cl.TypeRole(postScriptName: MessageFonts.postScript(s.font) ?? role.postScriptName, size: role.size * k, lineHeight: role.lineHeight * k, tracking: role.tracking)
}

/// A run's font. Italic: the family's real italic face when it has one (Lora, Atkinson Hyperlegible); otherwise a slanted copy
/// of the upright face — the app's Nunito and JetBrains Mono ship no italic, and SwiftUI's `.italic()` silently does nothing
/// for a custom family without one (italic text drew upright). Android synthesises the slant the same way.
func fmtFont(_ name: String, size: CGFloat, weight: Font.Weight?, italic: Bool) -> Font {
    // Nunito's real weights are separate faces: pick the face (a synthesised slant needs a concrete one).
    var face = name
    if name.hasPrefix("Nunito-"), let weight {
        switch weight {
        case .heavy, .black: face = "Nunito-ExtraBold"
        case .bold: face = "Nunito-Bold"
        case .semibold: face = "Nunito-SemiBold"
        default: break
        }
    }
    guard italic else {
        let f = Font.custom(face, size: size)
        return face == name ? (weight.map { f.weight($0) } ?? f) : f
    }
    if let base = UIFont(name: face, size: size) {
        var traits = base.fontDescriptor.symbolicTraits
        traits.insert(.traitItalic)
        if face == name, let weight, [.semibold, .bold, .heavy, .black].contains(weight) { traits.insert(.traitBold) }
        if let d = base.fontDescriptor.withSymbolicTraits(traits), UIFont(descriptor: d, size: size).fontDescriptor.symbolicTraits.contains(.traitItalic) {
            let real = UIFont(descriptor: d, size: size)
            if real.familyName == base.familyName { return Font(real as CTFont) }
        }
    }
    var slant = CGAffineTransform(a: 1, b: 0, c: 0.2, d: 1, tx: 0, ty: 0)
    return Font(CTFontCreateWithName(face as CFString, size, &slant))
}

private let spoilerHidden = Color(red: 94 / 255, green: 107 / 255, blue: 143 / 255).opacity(0.55)
private var spoilerShown: Color { Cl.Colors.bright.opacity(0.07) }
/// Code colours: the theme's desktop `code-*` tokens (Dark's are the values this table always had).
private var hl: [String: Color] {
    let e = ClTheme.palette.ext
    return ["kw": e.codeKw, "str": e.codeStr, "num": e.codeNum, "lit": e.codeLit, "type": e.codeType, "prop": e.codeType, "tag": e.codeLit,
            "attr": e.codeStr, "meta": e.codeKw, "add": e.codeAdd, "del": e.codeDel]
}

/// One piece of a leaf run: styled text, a custom emoji's (still) image, or a small placeholder symbol while it loads.
enum FmtLeafPiece { case text(AttributedString), image(UIImage, CGFloat), symbol(String) }

/// A formatted message. `leaf` is the thread's own renderer for one run of text (mentions, `#channel`, links).
struct FormattedMessageView: View {
    let fmt: FormattedFfi
    let role: Cl.TypeRole
    /// The UNscaled body size, for size spans (absolute: 15 x 0.875 / 1.5).
    let baseSize: CGFloat
    let leaf: (String) -> [FmtLeafPiece]
    @State private var revealed: Set<UInt32> = []
    /// Inside a message card: its text colour (code, links, quote bars, markers derive from it) and alignment.
    @Environment(\.cardInk) private var ink
    private var bodyColor: Color { ink?.color ?? Cl.Colors.text.opacity(0.9) }
    private func hAlign(_ a: TextAlignment) -> HorizontalAlignment { a == .center ? .center : a == .trailing ? .trailing : .leading }
    /// A block in a card follows the card's alignment; headings their own heading alignment (desktop data-card-heading-align).
    @ViewBuilder private func aligned(_ b: FmtBlockFfi) -> some View {
        if let ink, ink.align != .leading || ink.headingAlign != nil {
            let a: TextAlignment = { if case .heading = b.kind { return ink.headingAlign ?? ink.align }; return ink.align }()
            // The card is fit-content (never widened): a block's own lines align within it, and the stack aligns the blocks.
            block(b).multilineTextAlignment(a)
        } else { block(b) }
    }

    private var groups: [(UInt32, [FmtBlockFfi])] {
        var out: [(UInt32, [FmtBlockFfi])] = []
        for b in fmt.blocks {
            if let last = out.last, last.0 == b.quote { out[out.count - 1].1.append(b) } else { out.append((b.quote, [b])) }
        }
        return out
    }

    var body: some View {
        VStack(alignment: ink.map { hAlign($0.align) } ?? .leading, spacing: 2) {
            ForEach(Array(groups.enumerated()), id: \.offset) { _, g in
                if g.0 == 0 {
                    ForEach(Array(g.1.enumerated()), id: \.offset) { _, b in aligned(b) }
                } else {
                    HStack(alignment: .top, spacing: 11) {
                        RoundedRectangle(cornerRadius: 2).fill(ink?.color?.opacity(0.45) ?? Cl.Colors.border).frame(width: 3)
                        VStack(alignment: .leading, spacing: 2) { ForEach(Array(g.1.enumerated()), id: \.offset) { _, b in aligned(b) } }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, 2)
                }
            }
        }
        .tint(Cl.Colors.lumeText)   // app themes: links draw in the tint; the readable accent shade (Dark: unchanged)
        .environment(\.openURL, OpenURLAction { url in
            switch url.scheme {
            case "cipherline-spoiler": if let id = UInt32(url.host ?? "") { revealed.insert(id) }; return .handled
            case "cipherline-mlink": if let id = UInt32(url.host ?? ""), let l = fmt.links.first(where: { $0.id == id }) { openLink(l.url, label: l.label) }; return .handled
            case "cipherline-profile": ProfileNav.shared.open(url.host); return .handled
            case "cipherline-channel": ChannelNav.open(url.lastPathComponent); return .handled
            default: openLink(url.absoluteString); return .handled
            }
        })
    }

    @ViewBuilder private func block(_ b: FmtBlockFfi) -> some View {
        switch b.kind {
        case let .code(lang, code, segs, clipped): CodeBlockView(lang: lang, code: code, segs: segs, clipped: clipped, scale: role.size / 15)
        case let .para(pad): runsText(b.runs, role: role, color: bodyColor, trailingBlank: pad)
        case let .heading(level):
            // A card's heading alignment centres the title over the h1 rule too (desktop data-card-heading-align).
            VStack(alignment: hAlign(ink?.headingAlign ?? ink?.align ?? .leading), spacing: 2) {
                switch level {
                case 1: runsText(b.runs, role: Cl.TypeRole(postScriptName: role.postScriptName == "Nunito-Regular" ? "Fredoka-SemiBold" : role.postScriptName, size: role.size, lineHeight: role.lineHeight, tracking: 0), color: Cl.Colors.text)
                    // In a card (fit-content) the rule must not widen the card: it spans the stack, not the proposal.
                    if ink == nil { Rectangle().fill(Cl.Colors.bright.opacity(0.08)).frame(height: 1) }
                    else { Rectangle().fill(Cl.Colors.bright.opacity(0.08)).frame(minWidth: 0, maxWidth: 0, minHeight: 1, maxHeight: 1).hidden() }
                case 2: runsText(b.runs, role: role, color: Cl.Colors.lumeText, weight: .heavy)
                default: runsText(b.runs, role: role, color: Cl.Colors.muted, weight: .heavy, upper: true)
                }
            }.padding(.top, 4)
        case .subtext: runsText(b.runs, role: role, color: ink?.color?.opacity(0.7) ?? Cl.Colors.faint, weight: .semibold)
        case let .item(ordered, number, depth):
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(ordered ? "\(number)." : ["•", "◦", "▪"][Int(depth) % 3]).font(.custom(role.postScriptName, size: role.size)).foregroundColor(ink?.color?.opacity(0.7) ?? Cl.Colors.muted).frame(minWidth: 20, alignment: .leading)
                runsText(b.runs, role: role, color: bodyColor)
            }.padding(.leading, CGFloat(depth) * 20)
        }
    }

    private func runsText(_ runs: [FmtRunFfi], role: Cl.TypeRole, color: Color, weight: Font.Weight? = nil, upper: Bool = false, trailingBlank: Bool = false) -> some View {
        var out = Text("")
        for r in runs {
            let hidden = r.spoilers.first { !revealed.contains($0) }
            let text = upper ? r.text.uppercased() : r.text
            let pieces: [FmtLeafPiece]
            if hidden != nil || r.link != 0 || upper { pieces = [.text(AttributedString(formatPlain(text: text)))] }
            else if r.code { pieces = [.text(AttributedString(text))] }
            else { pieces = leaf(text) }
            for piece in pieces {
                switch piece {
                case let .text(a): out = out + Text(styled(a, r, role: role, weight: weight, hidden: hidden))
                case let .image(img, side): out = out + Text(Image(uiImage: img)).baselineOffset(-side * 0.2)
                case let .symbol(name): out = out + Text(Image(systemName: name)).foregroundColor(Cl.Colors.faint)
                }
            }
        }
        if trailingBlank { out = out + Text("\n") }
        let hint = runs.contains { $0.spoilers.contains { !revealed.contains($0) } }
        return out.tracking(role.tracking).foregroundColor(color).lineSpacing(max(0, role.lineHeight - role.size * 1.2)).cardTextEffects(ink)
            .accessibilityHint(hint ? "Contains a hidden spoiler. Double-tap to reveal." : "")
    }

    private func styled(_ a0: AttributedString, _ r: FmtRunFfi, role: Cl.TypeRole, weight: Font.Weight?, hidden: UInt32?) -> AttributedString {
            var a = a0
            var size = role.size
            if let z = r.size { size = baseSize * (z == "small" ? 0.875 : 1.5) }
            let w: Font.Weight? = r.bold ? .heavy : weight
            a.font = fmtFont(r.code ? "JetBrainsMono-Regular" : role.postScriptName, size: r.code ? size * 0.86 : size, weight: w, italic: r.italic)
            if r.underline || r.link != 0 { a.underlineStyle = .single }
            if r.strike { a.strikethroughStyle = .single }
            if r.code { a.backgroundColor = ink?.color?.opacity(0.12) ?? Cl.Colors.bright.opacity(0.07); if let c = ink?.color { a.foregroundColor = c } }
            if r.link != 0 { a.foregroundColor = ink?.color ?? Cl.Colors.lumeText; a.link = URL(string: "cipherline-mlink://\(r.link)") }
            if !r.spoilers.isEmpty { a.backgroundColor = hidden != nil ? (ink?.color?.opacity(0.55) ?? spoilerHidden) : (ink?.color?.opacity(0.10) ?? spoilerShown) }
            if let hidden { a.foregroundColor = .clear; a.link = URL(string: "cipherline-spoiler://\(hidden)") }
            return a
    }
}


/// Desktop CodeBlock: a dark well, language + Copy row, highlighted, scrolls sideways and never wraps.
private struct CodeBlockView: View {
    let lang: String?
    let code: String
    let segs: [HlSegFfi]
    let clipped: Bool
    let scale: CGFloat
    @State private var copied = false
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text((lang ?? "code").uppercased()).font(.custom("JetBrainsMono-Regular", size: 10.5 * scale)).tracking(0.6).foregroundColor(Cl.Colors.faint)
                Spacer()
                if !clipped {
                    Button { UIPasteboard.general.string = code; copied = true; DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { copied = false } } label: {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc").font(.system(size: 13)).foregroundColor(copied ? Cl.Colors.lume : Cl.Colors.faint).frame(width: 40, height: 40)
                    }.buttonStyle(.plain).accessibilityLabel(copied ? "Copied" : "Copy code")
                }
            }.padding(.leading, 11).padding(.trailing, 4)
            ScrollView(.horizontal, showsIndicators: false) {
                Text(highlighted).font(.custom("JetBrainsMono-Regular", size: 12.5 * scale)).foregroundColor(ClTheme.palette.ext.codeText).lineSpacing(12.5 * scale * 0.35)
                    .fixedSize(horizontal: true, vertical: false).padding(.horizontal, 12).padding(.bottom, 10)
            }
        }
        .background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Cl.Colors.bright.opacity(0.07), lineWidth: 1))
        .padding(.vertical, 4)
    }
    private var highlighted: AttributedString {
        var out = AttributedString()
        for s in segs {
            var a = AttributedString(s.text)
            switch s.kind {
            case "com": a.foregroundColor = Cl.Colors.faint; a.font = fmtFont("JetBrainsMono-Regular", size: 12.5 * scale, weight: nil, italic: true)
            case "fn": a.foregroundColor = Cl.Colors.lumeText
            case "add": a.foregroundColor = hl["add"]; a.backgroundColor = Color(red: 74 / 255, green: 222 / 255, blue: 128 / 255).opacity(0.08)
            case "del": a.foregroundColor = hl["del"]; a.backgroundColor = Color(red: 1, green: 92 / 255, blue: 122 / 255).opacity(0.08)
            case let k?: a.foregroundColor = hl[k]
            case nil: break
            }
            out += a
        }
        return out
    }
}

// MARK: - Composer panel ("^": formatting tools + attach actions)

/// The composer's "^" panel (owner 2026-11-17): desktop's FormatToolbar tools in desktop's groups, the message font and
/// text size pickers, and the old paperclip menu's attach actions — compact, above the composer, never a full sheet.
final class ComposerFormatState: ObservableObject {
    @Published var open = false
    @Published var font: String?
    @Published var picker: String?
    /// msg-styles: the card style this message carries (per message, reset after a send).
    @Published var card = ComposerCardState()
    func close() { open = false; picker = nil }
}

struct ComposerArrowButton: View {
    @ObservedObject var state: ComposerFormatState
    var shrugDeg: Double = 0
    @ClReduceMotion private var reduce
    var body: some View {
        Button { if state.open { state.close() } else { state.open = true } } label: {
            ZStack(alignment: .topTrailing) {
                ClIconView(icon: .chevronUp, size: 20, color: state.open ? Cl.Colors.lume : Cl.Colors.muted)
                    .rotationEffect(.degrees((state.open ? 180 : 0) + shrugDeg))
                    .animation(reduce ? nil : .easeOut(duration: 0.18), value: state.open)
                    .frame(width: 44, height: 44)
                if state.font != nil || state.card.style != nil { Circle().fill(Cl.Colors.glow).frame(width: 6, height: 6).padding(9) }
            }
            .background(state.open ? Cl.Colors.lumeTint : .clear, in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(state.open ? "Hide formatting and attachments" : "Formatting and attachments")
    }
}

struct AttachActionsIOS { let photos: () -> Void; let files: () -> Void; let camera: () -> Void; let pasteImage: (() -> Void)? }

struct ComposerPanelView: View {
    @ObservedObject var state: ComposerFormatState
    let text: String
    let selection: NSRange
    /// Apply an edit: new text and selection (UTF-16).
    let onEdit: (String, NSRange) -> Void
    /// msg-styles: open the style picker (nil where styling is not allowed here).
    var onStyles: (() -> Void)? = nil
    let attach: AttachActionsIOS?

    private var active: FormatActiveFfi { formatActive(value: text, selStart: UInt32(selection.location), selEnd: UInt32(selection.location + selection.length)) }
    private func apply(_ a: String) {
        let r = formatCompose(value: text, selStart: UInt32(selection.location), selEnd: UInt32(selection.location + selection.length), action: a)
        onEdit(r.value, NSRange(location: Int(r.selStart), length: Int(r.selEnd) - Int(r.selStart)))
    }
    private func size(_ id: String?) {
        let r = formatSetSize(value: text, selStart: UInt32(selection.location), selEnd: UInt32(selection.location + selection.length), size: id)
        onEdit(r.value, NSRange(location: Int(r.selStart), length: Int(r.selEnd) - Int(r.selStart)))
    }

    private static let row1: [(String, String, String)] = [("bold", "Bold", "B"), ("italic", "Italic", "I"), ("underline", "Underline", "U"), ("strike", "Strikethrough", "S"), ("link", "Link", "🔗"), ("bullet", "Bulleted list", "•≡"), ("number", "Numbered list", "1≡")]
    private static let row2: [(String, String, String)] = [("quote", "Quote", "❝"), ("code", "Code", "</>"), ("codeBlock", "Code block", "{ }"), ("spoiler", "Spoiler", "◌"), ("heading", "Heading", "H1")]

    var body: some View {
        let act = active
        VStack(spacing: 2) {
            switch state.picker {
            case "font":
                pickerHeader("Message font")
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 2), count: 4), spacing: 2) {
                    ForEach(messageFontOptions(), id: \.label) { o in ClTracked {
                        let on = o.id == state.font
                        Button { state.font = o.id; state.picker = nil } label: {
                            Text(o.label).font(.custom(MessageFonts.postScript(o.id) ?? "Nunito-Regular", size: 14 * MessageFonts.adjust(o.id))).foregroundColor(on ? Cl.Colors.lume : Cl.Colors.text)
                                .frame(maxWidth: .infinity, minHeight: 48).background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 9))
                        }.buttonStyle(.plain).accessibilityLabel("\(o.label), \(o.hint)").accessibilityAddTraits(on ? .isSelected : [])
                    }}
                }
            case "size":
                pickerHeader("Text size · the selected text, or what you type next")
                HStack(spacing: 2) {
                    ForEach(messageSizeOptions(), id: \.label) { o in
                        let on = (o.id ?? "normal") == act.size
                        Button { size(o.id); state.picker = nil } label: {
                            VStack(spacing: 1) {
                                Text(o.label).font(.custom("Nunito-Bold", size: 15 * CGFloat(o.scale))).foregroundColor(on ? Cl.Colors.lume : Cl.Colors.text)
                                Text(o.hint).font(.custom("Nunito-Regular", size: 10.5)).foregroundColor(Cl.Colors.faint).lineLimit(1)
                            }.frame(maxWidth: .infinity, minHeight: 60).background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 9))
                        }.buttonStyle(.plain).accessibilityLabel("\(o.label), \(o.hint)")
                    }
                }
            default:
                HStack(spacing: 0) { ForEach(Self.row1, id: \.0) { t in key(t, act) } }
                HStack(spacing: 0) {
                    ForEach(Self.row2, id: \.0) { t in key(t, act) }
                    pickKey("Aa", label: "Message font", on: state.font != nil) { state.picker = "font" }
                    pickKey("AA", label: "Text size", on: act.size != "normal") { state.picker = "size" }
                }
            }
            if attach != nil || onStyles != nil, state.picker == nil {
                Rectangle().fill(Cl.Colors.border).frame(height: 1).padding(.horizontal, 6)
                HStack(spacing: 2) {
                    if let attach {
                        attachKey("photo.on.rectangle", "Photo or video") { state.close(); attach.photos() }
                        attachKey("folder", "File") { state.close(); attach.files() }
                        attachKey("camera", "Take photo") { state.close(); attach.camera() }
                    } else {
                        // Editing: only Styles applies; it keeps its slot in the four-wide row.
                        ForEach(0..<3, id: \.self) { _ in Color.clear.frame(maxWidth: .infinity, minHeight: 52) }
                    }
                    // Owner 2026-11-18: "Styles" sits right of Take photo (the row is four wide).
                    if let onStyles { stylesKey(on: state.card.style != nil) { state.close(); onStyles() } }
                    else { Color.clear.frame(maxWidth: .infinity, minHeight: 52) }
                    if let p = attach?.pasteImage { attachKey("doc.on.clipboard", "Paste image") { state.close(); p() } }
                }
            }
        }
        .padding(4)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1.5))
        .padding(.bottom, 6)
    }

    private func key(_ t: (String, String, String), _ act: FormatActiveFfi) -> some View {
        let on = act.actions.contains(t.0)
        let glyph = t.0 == "heading" && on ? "H\(max(1, act.headingLevel))" : t.2
        // Icon tools draw a symbol (desktop/Android use lucide icons there: link, lists, quote, eye-off for the spoiler).
        let symbol: String? = ["link": "link", "bullet": "list.bullet", "number": "list.number", "quote": "quote.opening", "spoiler": "eye.slash"][t.0]
        var label = symbol.map { Text(Image(systemName: $0)).font(.system(size: 16, weight: .semibold)) } ?? Text(glyph).font(.custom("Nunito-Bold", size: 16))
        if t.0 == "bold" { label = label.fontWeight(.heavy) }
        if t.0 == "italic" { label = label.italic() }
        if t.0 == "underline" { label = label.underline() }
        if t.0 == "strike" { label = label.strikethrough() }
        return Button { apply(t.0) } label: {
            label.foregroundColor(on ? Cl.Colors.lume : Cl.Colors.muted).frame(maxWidth: .infinity, minHeight: 48)
                .background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain).accessibilityLabel(t.1).accessibilityAddTraits(on ? .isSelected : [])
    }

    private func pickKey(_ s: String, label: String, on: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            // The small chevron says it opens a choice (Android / desktop draw the same).
            (Text(s).font(.custom("Fredoka-SemiBold", size: 15)) + Text(Image(systemName: "chevron.down")).font(.system(size: 8, weight: .bold)))
                .foregroundColor(on ? Cl.Colors.lume : Cl.Colors.muted).frame(maxWidth: .infinity, minHeight: 48)
                .background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 9))
        }.buttonStyle(.plain).accessibilityLabel(label)
    }

    private func stylesKey(on: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 3) {
                CardStyleGlyph(size: 18, color: on ? Cl.Colors.lume : Cl.Colors.text)
                Text("Styles").font(.custom("Nunito-Bold", size: 10.5)).foregroundColor(on ? Cl.Colors.lume : Cl.Colors.muted).lineLimit(1)
            }
            .frame(maxWidth: .infinity, minHeight: 52)
            .background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain).accessibilityLabel(on ? "Styles, a style is set for this message" : "Styles").accessibilityAddTraits(on ? .isSelected : [])
    }

    private func attachKey(_ sf: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 3) {
                Image(systemName: sf).font(.system(size: 17)).foregroundColor(Cl.Colors.text)
                Text(label).font(.custom("Nunito-Bold", size: 10.5)).foregroundColor(Cl.Colors.muted).lineLimit(1)
            }.frame(maxWidth: .infinity, minHeight: 52)
        }.buttonStyle(.plain).accessibilityLabel(label)
    }

    private func pickerHeader(_ title: String) -> some View {
        HStack(spacing: 4) {
            Button { state.picker = nil } label: { ClIconView(icon: .chevronLeft, size: 16, color: Cl.Colors.muted).frame(width: 36, height: 36) }
                .buttonStyle(.plain).accessibilityLabel("Back to formatting")
            Text(title.uppercased()).font(.custom("Nunito-ExtraBold", size: 10.5)).tracking(0.8).foregroundColor(Cl.Colors.faint).lineLimit(1)
            Spacer()
        }
    }
}

/// The composer's own text styled in place (UITextView attributes; the text itself — the markup that is sent — is untouched):
/// bold drawn bold, spoilers shaded, code in mono, size spans at their size, syntax characters faint.
enum ComposerStyling {
    static func apply(_ v: UITextView, font: String?, ink: CardInk? = nil, inCard: Bool = false, a11y: ComposerA11y? = nil) {
        guard v.markedTextRange == nil else { return }
        let text = v.text ?? ""
        // Settings → Accessibility: the chosen face (a per-message font still wins) and the message text size × Dynamic Type.
        let baseName = MessageFonts.postScript(font) ?? a11y?.name ?? "Nunito-Regular"
        // In a card the box uses the posted row's body size (15), so what you type wraps where the sent message will.
        let size: CGFloat = a11y?.size ?? (inCard ? 15 : 14.5)
        let base = UIFont(name: baseName, size: size * MessageFonts.adjust(font)) ?? .systemFont(ofSize: size)
        let ink0 = UIColor(ink?.color ?? (inCard ? Cl.Colors.text.opacity(0.9) : Cl.Colors.text))
        let para = NSMutableParagraphStyle()
        para.alignment = ink?.align == .center ? .center : ink?.align == .trailing ? .right : .natural
        if inCard { let lh = 22 * size / 15 * (a11y?.relaxed == true ? 1.25 : 1); para.minimumLineHeight = lh; para.maximumLineHeight = lh }
        else if a11y?.relaxed == true { para.lineHeightMultiple = 1.25 }
        var extra: [NSAttributedString.Key: Any] = [.paragraphStyle: para]
        if let k = a11y?.kern, k != 0 { extra[.kern] = k }
        if let ink, ink.letterSpacing != 0 { extra[.kern] = ink.letterSpacing }
        if let ink, let g = ink.glowColor { let sh = NSShadow(); sh.shadowColor = UIColor(g); sh.shadowBlurRadius = ink.glowBlur; sh.shadowOffset = .zero; extra[.shadow] = sh }
        let storage = v.textStorage
        let full = NSRange(location: 0, length: storage.length)
        let sel = v.selectedRange
        storage.beginEditing()
        storage.setAttributes([.font: base, .foregroundColor: ink0].merging(extra) { a, _ in a }, range: full)
        let spans = formatFieldSpans(value: text)
        func add(_ s: FieldSpanFfi, _ attrs: [NSAttributedString.Key: Any]) {
            let r = NSRange(location: Int(s.start), length: Int(s.end) - Int(s.start))
            if r.location + r.length <= storage.length { storage.addAttributes(attrs, range: r) }
        }
        for s in spans where s.style != "marker" {
            switch s.style {
            case "bold": add(s, [.font: UIFont(name: "Nunito-ExtraBold", size: base.pointSize) ?? base])
            case "italic": add(s, [.obliqueness: 0.18])
            case "underline": add(s, [.underlineStyle: NSUnderlineStyle.single.rawValue])
            case "strike": add(s, [.strikethroughStyle: NSUnderlineStyle.single.rawValue])
            case "spoiler": add(s, [.backgroundColor: UIColor(red: 94 / 255, green: 107 / 255, blue: 143 / 255, alpha: 0.55)])
            case "code", "codeBlock": add(s, [.font: UIFont(name: "JetBrainsMono-Regular", size: base.pointSize * 0.9) ?? base, .backgroundColor: UIColor(Cl.Colors.bright).withAlphaComponent(0.07)])
            case "link": add(s, [.foregroundColor: UIColor(Cl.Colors.lumeText)])
            case "small": add(s, [.font: base.withSize(base.pointSize * 0.875)])
            case "large": add(s, [.font: base.withSize(base.pointSize * 1.5)])
            case "h1": add(s, [.font: UIFont(name: font == nil ? "Fredoka-SemiBold" : baseName, size: base.pointSize) ?? base])
            case "h2": add(s, [.foregroundColor: UIColor(Cl.Colors.lumeText), .font: UIFont(name: "Nunito-ExtraBold", size: base.pointSize) ?? base])
            case "h3": add(s, [.foregroundColor: UIColor(Cl.Colors.muted), .font: UIFont(name: "Nunito-ExtraBold", size: base.pointSize) ?? base])
            case "subtext": add(s, [.foregroundColor: UIColor(Cl.Colors.faint)])
            case "quote": add(s, [.foregroundColor: UIColor(Cl.Colors.muted)])
            default: break
            }
        }
        for s in spans where s.style == "marker" { add(s, [.foregroundColor: UIColor(Cl.Colors.faint).withAlphaComponent(0.6)]) }
        storage.endEditing()
        v.selectedRange = sel
        v.typingAttributes = [.font: base, .foregroundColor: ink0].merging(extra) { a, _ in a }
    }
}
