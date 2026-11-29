import SwiftUI

// Desktop's settings kit (`styles/settings-descent.css`, `cl-kit.css` .sel/.selm) — the iOS twin
// of Android design/Settings.kt: card, row (tile · title + description · control), chip, select,
// slider and the "More options" disclosure, with desktop's measurements.

enum SdTone { case lume, dim, warm, flash }

private let sdH3 = Cl.TypeRole(postScriptName: "Fredoka-Medium", size: 16.5, lineHeight: 21, tracking: 0)
private let sdSub = Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 12.5, lineHeight: 17, tracking: 0)
private let sdRowTitle = Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 14, lineHeight: 18, tracking: 0)
private let sdRowDesc = Cl.TypeRole(postScriptName: "Nunito-Regular", size: 12.5, lineHeight: 18, tracking: 0)
var sdHairline: Color { Cl.Colors.border.opacity(0.5) }   // app themes: follows the theme (Dark: #2A3558 @ .5, as before)

/// `.sd-card`: deep, 1 pt border, radius 20, padding 18 on a phone. A card has a title and, only when the
/// section's consequence cannot be guessed, an (i) — never a paragraph under the title. `footer` is at most
/// one short line under the rows (settings-clean, owner 2026-11-16: "just too much text").
struct SdCard<Content: View>: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    var title: String? = nil
    var danger = false
    var info: String? = nil
    var footer: String? = nil
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let title {
                HStack(spacing: 0) {
                    ClText(title, sdH3, color: danger ? clK.colorsFlash : clK.colorsText).accessibilityAddTraits(.isHeader)
                    if let info { SdInfoButton(about: title, text: info).padding(.leading, 4) }
                    Spacer(minLength: 0)
                }.padding(.bottom, 4)
            }
            content()
            if let footer { ClText(footer, sdSub, tone: .secondary).padding(.top, 8) }
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(clK.colorsDeep, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(danger ? clK.colorsFlash.opacity(0.4) : clK.colorsBorder, lineWidth: 1))
        .sdEnterNext()
    }
}

/// The settings (i): a 44 pt button beside a title that opens a small popover (a compact popover on a phone,
/// not a sheet) with the one or two sentences the title cannot carry. VoiceOver: "More about <title>", and the
/// text is the hint, so it is heard without opening anything.
struct SdInfoButton: View {
    let about: String
    let text: String
    @State private var open = false
    var body: some View {
        Button { open = true } label: {
            // srv-settings #162: a 28 × 24 glyph box that does not inflate the title line; the hit area stays 44 pt.
            ClIconView(icon: .info, size: 17, color: open ? Cl.Colors.lume : Cl.Colors.faint)
                .frame(width: 28, height: 24).contentShape(Rectangle().inset(by: -10))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("More about \(about)")
        .accessibilityHint(text)
        .popover(isPresented: $open, arrowEdge: .top) {
            ClText(text, sdSub, color: Cl.Colors.muted)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 280, alignment: .leading)
                .padding(14)
                .modifier(SdCompactPopover())
        }
    }
}

/// iOS 16.4+: keep the popover a popover on a phone (`.presentationCompactAdaptation(.popover)`); older iOS shows a small sheet.
private struct SdCompactPopover: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 16.4, *) {
            content.presentationCompactAdaptation(.popover).presentationBackground(Cl.Colors.deep)   // popup surface (member-card spec)
        } else {
            content.presentationDetents([.height(180)])
        }
    }
}

/// `.sd-tile`: 36 × 36, radius 10, lume tint (dim / warm / flash variants).
struct SdTile: View {
    let icon: ClIcon
    var tone: SdTone = .lume
    var body: some View {
        let (bg, border, fg): (Color, Color, Color) = {
            switch tone {
            case .lume: return (Cl.Colors.lume.opacity(0.1), Cl.Colors.lume.opacity(0.2), Cl.Colors.lume)
            case .dim: return (Cl.Colors.raise, Cl.Colors.border, Cl.Colors.faint)
            case .warm: return (Cl.Colors.glow.opacity(0.1), Cl.Colors.glow.opacity(0.25), Cl.Colors.glow)
            case .flash: return (Cl.Colors.flash.opacity(0.1), Cl.Colors.flash.opacity(0.25), Cl.Colors.flash)
            }
        }()
        ClIconView(icon: icon, size: 16, color: fg)
            .frame(width: 36, height: 36)
            .background(bg, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(border, lineWidth: 1))
    }
}

/// `.sd-row`: tile · title (14/800) · control. There is NO description: the title carries the meaning.
/// `value` = the current state in one quiet line ("On · 5 devices", "2.1 GB"); `info` = the (i) popover for a
/// consequence the title can't carry; `note` = an always-visible line kept ONLY for a warning, an error or a
/// destructive effect (tone warm / flash). Rows after the first get the hairline; a wide control drops under
/// the text when `stacked`.
struct SdRow<Control: View>: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let title: String
    var value: String? = nil
    var info: String? = nil
    var note: String? = nil
    var noteTone: SdTone = .warm
    var icon: ClIcon? = nil
    var tone: SdTone = .lume
    var first = false
    var enabled = true
    var stacked = false
    var badge: AnyView? = nil
    @ViewBuilder var control: () -> Control
    var body: some View {
        VStack(spacing: 0) {
            if !first { sdHairline.frame(height: 1) }
            HStack(alignment: stacked ? .top : .center, spacing: 14) {
                if let icon { SdTile(icon: icon, tone: tone) }
                AdaptiveTrailing {
                    VStack(alignment: .leading, spacing: 2) {
                        // srv-settings: with a badge, title and badge share a line only when both fit; otherwise the badge drops
                        // under the title (a long unbroken device name was broken down to one character on its last line).
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 0) {
                                ClText(title, sdRowTitle, color: clK.colorsText).fixedSize()
                                if let info { SdInfoButton(about: title, text: info).padding(.leading, 4) }
                                if let badge { badge.padding(.leading, info == nil ? 8 : 0) }
                            }
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 0) {
                                    ClText(title, sdRowTitle, color: clK.colorsText)
                                    if let info { SdInfoButton(about: title, text: info).padding(.leading, 4) }
                                }
                                if let badge { badge }
                            }
                        }
                        if let value { ClText(value, sdRowDesc, color: clK.colorsMuted).lineLimit(1) }
                        if let note { ClText(note, sdRowDesc, color: noteTone == .flash ? clK.colorsFlash : noteTone == .dim ? clK.colorsMuted : clK.colorsGlow) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if !stacked { control().environment(\.clRowLabel, title) } else { EmptyView() }
                }
            }
            .padding(.top, 13).padding(.bottom, stacked ? 0 : 13)
            // srv-settings #162: a stacked control spans the row's full width under the tile and the title (it sat indented
            // beside the empty tile column — the microphone / speaker / camera pickers, "Sign out others", Delete account).
            if stacked { control().frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10).padding(.bottom, 13).environment(\.clRowLabel, title) }
        }
        .opacity(enabled ? 1 : 0.5)
        .allowsHitTesting(enabled)
    }
}

extension SdRow where Control == EmptyView {
    init(_ title: String, value: String? = nil, info: String? = nil, note: String? = nil, noteTone: SdTone = .warm, icon: ClIcon? = nil, tone: SdTone = .lume, first: Bool = false, badge: AnyView? = nil) {
        self.init(title: title, value: value, info: info, note: note, noteTone: noteTone, icon: icon, tone: tone, first: first, badge: badge) { EmptyView() }
    }
}

/// `.sd-chip` (+ `--lume`, `--flash`).
struct SdChip: View {
    let text: String
    var tone: SdTone = .dim
    var body: some View {
        let upper = tone == .lume || tone == .flash
        let (bg, fg): (Color, Color) = tone == .lume ? (Cl.Colors.lume.opacity(0.14), Cl.Colors.lume)
            : tone == .flash ? (Cl.Colors.flash.opacity(0.14), Cl.Colors.flash) : (Cl.Colors.bright.opacity(0.06), Cl.Colors.muted)
        Text(upper ? text.uppercased() : text)
            .font(.custom("Nunito-ExtraBold", fixedSize: upper ? 9.5 : 10.5)).tracking(upper ? 0.8 : 0.4)
            .foregroundStyle(fg).padding(.horizontal, 7).padding(.vertical, 3)
            .background(bg, in: RoundedRectangle(cornerRadius: 6))
            .lineLimit(1).fixedSize() // never squeezed one letter per line beside a long title (UT-N)
    }
}

struct SdOption<T: Hashable>: Hashable {
    let value: T
    let label: String
}

/// `ClSelect`: the `.selt` trigger (surface, 1.5 pt border, radius 13, 14/700, chevron); the menu is
/// the system menu with a check on the picked one.
struct ClSelect<T: Hashable>: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let value: T
    let onChange: (T) -> Void
    let options: [SdOption<T>]
    let label: String
    var fill = false
    var body: some View {
        Menu {
            ForEach(options, id: \.self) { o in
                Button { if o.value != value { onChange(o.value) } } label: {
                    if o.value == value { Label(o.label, systemImage: "checkmark") } else { Text(o.label) }
                }
            }
        } label: {
            HStack(spacing: 10) {
                Text(options.first { $0.value == value }?.label ?? "Select…").font(.custom("Nunito-Bold", fixedSize: 14)).foregroundStyle(clK.colorsText).lineLimit(1)
                if fill { Spacer(minLength: 0) }
                ClIconView(icon: .chevronDown, size: 14, color: clK.colorsFaint)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .frame(maxWidth: fill ? .infinity : nil, minHeight: 48)
            .background(clK.colorsSurface, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(clK.colorsBorder, lineWidth: 1.5))
        }
        .accessibilityLabel(label)
    }
}

/// The `.selt` trigger shared by pickers that open their own sheet (the channel picker): surface, 1.5 pt border
/// (lume while open), radius 13, 48 pt tall like buttons and fields, value 14/700 + chevron. Twin of Android `SdPickerField`.
struct SdPickerField: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let value: String
    let label: String
    var open = false
    var leading: ClIcon? = nil
    var dim = false
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let leading { ClIconView(icon: leading, size: 15, color: clK.colorsFaint) }
                Text(value).font(.custom("Nunito-Bold", fixedSize: 14)).foregroundStyle(dim ? clK.colorsMuted : clK.colorsText).lineLimit(1)
                Spacer(minLength: 0)
                ClIconView(icon: .chevronDown, size: 14, color: clK.colorsFaint).rotationEffect(.degrees(open ? 180 : 0))
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background(clK.colorsSurface, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(open ? clK.colorsLume : clK.colorsBorder, lineWidth: 1.5))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(label): \(value)")
    }
}

/// A two-to-four-way choice as one segmented track, 48 pt tall (twin of Android `SdSegmented`).
struct SdSegmented: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let options: [String]
    let selected: Int
    let label: String
    let onPick: (Int) -> Void
    var body: some View {
        HStack(spacing: 2) {
            ForEach(options.indices, id: \.self) { i in
                let on = i == selected
                Button { if !on { onPick(i) } } label: {
                    ClText(options[i], Cl.Roles.label, tone: on ? .accent : .secondary, lines: 1)
                        .padding(.horizontal, 10).frame(maxWidth: .infinity, minHeight: 42)
                        .background(on ? clK.colorsLume.opacity(0.16) : .clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(label): \(options[i])")
                .accessibilityAddTraits(on ? [.isSelected] : [])
            }
        }
        .padding(3)
        .background(clK.colorsSurface, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(clK.colorsBorder, lineWidth: 1))
    }
}

/// `ClSlider`: a 4 pt surface track, lume fill, 18 pt thumb; snaps to `step`; double-tap resets.
struct ClSlider: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let value: Double
    let onChange: (Double) -> Void
    var min: Double = 0
    var max: Double = 100
    var step: Double = 1
    var resetValue: Double? = nil
    var enabled = true
    var label = ""
    /// What VoiceOver says for a value ("125 percent", "15 pixels, default"); nil = the number.
    var valueText: ((Double) -> String)? = nil
    @State private var pushed = false
    private func frac() -> CGFloat {
        let f = CGFloat((value - min) / (max - min))
        return Swift.min(1, Swift.max(0, f))
    }
    private func at(_ x: CGFloat, width w: CGFloat) -> Double {
        let thumb: CGFloat = 18
        let f = Double(Swift.min(1, Swift.max(0, (x - thumb / 2) / (w - thumb))))
        let raw: Double = min + f * (max - min)
        let snapped: Double = (raw / step).rounded() * step
        return Swift.min(max, Swift.max(min, snapped))
    }
    var body: some View {
        GeometryReader { (g: GeometryProxy) in
            let w: CGFloat = g.size.width
            let fr: CGFloat = frac()
            ZStack(alignment: .leading) {
                Capsule().fill(clK.colorsSurface).frame(height: 4)
                Capsule().fill(clK.colorsLume).frame(width: w * fr, height: 4)
                Circle().fill(clK.colorsText).overlay(Circle().strokeBorder(clK.colorsLume, lineWidth: 3)).frame(width: 18, height: 18)
                    .offset(x: (w - 18) * fr)
            }
            .frame(height: 28).contentShape(Rectangle())
            // The touches are a UIKit overlay (HScrub): a sideways drag moves the thumb, a tap sets the value where it lands, a double tap
            // resets; a vertical start FAILS there so the page scrolls and the value is left alone. (Every SwiftUI drag gesture on a view
            // inside a ScrollView stopped it scrolling when the touch started here, zero-distance or not: measured on the simulator.)
            .overlay(HScrub(
                onDrag: { (p: CGPoint, ended: Bool) in
                    if ended { pushed = false; return }
                    onChange(at(p.x, width: w))
                    // Egg (desktop VolumeCeilingWatch): a drag that carries on past the right end of a 200 % volume slider is a "push".
                    if max == 200, value >= max, p.x > w + 24, !pushed { pushed = true; Task { @MainActor in VolumeCeiling.push() } }
                },
                onTap: { (p: CGPoint) in onChange(at(p.x, width: w)) },
                onDoubleTap: resetValue.map { r in { onChange(r) } }))
        }
        .frame(height: 28)
        .clNoPageSwipe()
        .opacity(enabled ? 1 : 0.5).allowsHitTesting(enabled)
        .accessibilityElement()
        .accessibilityLabel(label)
        .accessibilityValue(valueText?(value) ?? "\(Int(value))")
        .accessibilityAdjustableAction { dir in
            let big = Swift.max(step, (max - min) / 20)
            switch dir {
            case .increment: onChange(Swift.min(max, value + big))
            case .decrement: onChange(Swift.max(min, value - big))
            @unknown default: break
            }
        }
    }
}


/// `.sx-disc` — "More options": a quiet disclosure row that reveals the rest of a card.
struct SdDisclosure<Content: View>: View {
    let title: String
    @ViewBuilder var content: () -> Content
    @State private var open = false
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            sdHairline.frame(height: 1)
            Button { withAnimation(.easeOut(duration: 0.22)) { open.toggle() } } label: {
                HStack {
                    ClText(title, Cl.TypeRole(postScriptName: "Nunito-Bold", size: 13, lineHeight: 17, tracking: 0), tone: .secondary)
                    Spacer()
                    ClIconView(icon: .chevronDown, size: 14, color: Cl.Colors.faint).rotationEffect(.degrees(open ? 180 : 0))
                }
                .padding(.vertical, 12).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if open { VStack(alignment: .leading, spacing: 0) { content() }.padding(.leading, 8) }
        }
    }
}

/// Press feedback for a settings row (desktop's nav-item hover tint, as a touch press): a lume wash and a
/// 0.98 squeeze while held; just the wash under Reduce Motion.
struct SdPressStyle: ButtonStyle {
    @ClReduceMotion private var reduce
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(Cl.Colors.lume.opacity(configuration.isPressed ? 0.08 : 0))
            .scaleEffect(configuration.isPressed && !reduce ? 0.98 : 1)
            .animation(reduce ? nil : .spring(response: 0.3, dampingFraction: 0.7), value: configuration.isPressed)
    }
}
