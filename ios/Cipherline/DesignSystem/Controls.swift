import SwiftUI
import UIKit

/// Press tracking with the house feel (in over 80 ms, out on the spring) for any control.
private struct PressTracker: ViewModifier {
    @Binding var held: CGFloat
    let enabled: Bool
    let onTap: () -> Void

    /// A real Button + `ClPressStyle`, NOT `.gesture(DragGesture(minimumDistance: 0))` (claims the touch on landing, so a swipe that
    /// starts on a toggle never scrolls the list) and NOT a simultaneous zero-distance drag beside `onTapGesture` (measured on the
    /// simulator: still blocks). UIKit cancels a Button's touch once it turns into a scroll, and the press springs back.
    func body(content: Content) -> some View {
        // The focus ring goes INSIDE the label: `isFocused` there is the Button's (keyboard / Switch Control focus).
        Button(action: { if enabled { onTap() } }) { content.contentShape(Rectangle()).clFocusRing() }
            .buttonStyle(ClPressStyle(held: $held, enabled: enabled))
    }
}

extension View {
    func clPress(_ held: Binding<CGFloat>, enabled: Bool = true, onTap: @escaping () -> Void) -> some View {
        modifier(PressTracker(held: held, enabled: enabled, onTap: onTap))
    }
}

private struct ControlLabels: View {
    let label: String?
    let description: String?
    let tone: ClTone
    var body: some View {
        if let label {
            VStack(alignment: .leading, spacing: 2) {
                ClText(label, Cl.Roles.rowTitle, tone: tone)
                if let description { ClText(description, Cl.Roles.caption, tone: .tertiary) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// `ClToggle` — see the Compose twin.
struct ClToggle: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    @Binding var isOn: Bool
    var label: String? = nil
    /// The settings row it sits in (SdRow): VoiceOver says "Send read receipts, On", not just "On".
    @Environment(\.clRowLabel) private var rowLabel
    var description: String? = nil
    var enabled = true
    @State private var held: CGFloat = 0

    var body: some View {
        let t: CGFloat = isOn ? 1 : 0
        HStack(spacing: Cl.Spacing.md) {
            ZStack(alignment: .topLeading) {
                Capsule().fill(Color.mix(clK.colorsSink, clK.colorsLumeDeep, t)).scaleEffect(x: 1 + held * 0.04, y: 1).offset(y: 2)
                Capsule().fill(Color.mix(clK.colorsSurface, clK.colorsLume, t))
                    .overlay(Capsule().strokeBorder(clK.colorsBorder.opacity(1 - t), lineWidth: 1.5))
                    .offset(y: held)
                Circle().fill(Color.mix(clK.colorsFaint, clK.colorsText, t))
                    .frame(width: Cl.Controls.Toggle.knob, height: Cl.Controls.Toggle.knob)
                    .scaleEffect(1 - held * 0.15)
                    .offset(x: Cl.Controls.Toggle.knobInset + t * Cl.Controls.Toggle.travel, y: Cl.Controls.Toggle.knobInset + held)
            }
            .frame(width: Cl.Controls.Toggle.width, height: Cl.Controls.Toggle.height)
            ControlLabels(label: label, description: description, tone: enabled ? .body : .tertiary)
        }
        .padding(.vertical, Cl.Spacing.xs)
        .frame(minHeight: Cl.Controls.minTouchTarget) // RN minHeight includes the padding
        .opacity(enabled ? 1 : 0.5)
        .clPress($held, enabled: enabled) {
            UISelectionFeedbackGenerator().selectionChanged()
            withAnimation(.clSpring) { isOn.toggle() }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label ?? rowLabel ?? "")
        .accessibilityValue(isOn ? "On" : "Off")
        .accessibilityAddTraits(ClA11yTraits.toggle)
    }
}

/// `ClCheckbox` — 22 pt box on a 2 pt sheet; the check draws itself over 280 ms.
struct ClCheckbox: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    @Binding var checked: Bool
    var label: String? = nil
    var indeterminate = false
    var enabled = true
    @State private var held: CGFloat = 0
    @State private var draw: CGFloat = 0

    var body: some View {
        let selected = checked || indeterminate
        let shape = RoundedRectangle(cornerRadius: Cl.Controls.Checkbox.radius, style: .continuous)
        HStack(spacing: 11) {
            ZStack {
                shape.fill(selected ? clK.colorsLumeDeep : clK.colorsSink).scaleEffect(x: 1 + held * 0.1, y: 1).offset(y: 2)
                shape.fill(selected ? clK.colorsLume : clK.colorsSurface)
                    .overlay(shape.strokeBorder(selected ? clK.colorsLume : clK.colorsBorder, lineWidth: Cl.Borders.hairlineWidth))
                    .overlay {
                        if indeterminate {
                            RoundedRectangle(cornerRadius: 2).fill(clK.colorsOnLume).frame(width: 10, height: 3)
                        } else {
                            CheckShape().trim(from: 0, to: draw)
                                .stroke(clK.colorsOnLume, style: StrokeStyle(lineWidth: 3, lineCap: .round, lineJoin: .round))
                                .frame(width: 14, height: 14)
                        }
                    }
                    .offset(y: held * 2)
            }
            .frame(width: Cl.Controls.Checkbox.box, height: Cl.Controls.Checkbox.box)
            if let label {
                ClText(label, Cl.TypeRole(postScriptName: "Nunito-Bold", size: Cl.Roles.bodySm.size, lineHeight: Cl.Roles.bodySm.lineHeight, tracking: 0), tone: checked ? .body : .secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.vertical, Cl.Spacing.xs)
        .frame(minHeight: Cl.Controls.minTouchTarget) // RN minHeight includes the padding
        .opacity(enabled ? 1 : 0.5)
        .onAppear { draw = checked ? 1 : 0 }
        .onChange(of: checked) { now in
            withAnimation(.cl(Cl.Easings.decelerate, Cl.Timings.drawCheck).delay(Double(Cl.Timings.drawCheckDelay) / 1000)) { draw = now ? 1 : 0 }
        }
        .clPress($held, enabled: enabled) {
            UISelectionFeedbackGenerator().selectionChanged()
            checked.toggle()
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label ?? "")
        .accessibilityValue(indeterminate ? "Mixed" : checked ? "Checked" : "Unchecked")
        .accessibilityAddTraits(ClA11yTraits.toggle)
    }
}

private struct CheckShape: Shape {
    func path(in r: CGRect) -> Path {
        let s = r.width / 14
        var p = Path()
        p.move(to: CGPoint(x: 2.5 * s, y: 7.5 * s))
        p.addLine(to: CGPoint(x: 5.5 * s, y: 10.5 * s))
        p.addLine(to: CGPoint(x: 11.5 * s, y: 3.5 * s))
        return p
    }
}

/// `ClRadio` — 22 pt disc on a sheet; the 9 pt dot springs in.
struct ClRadio: View {
    let selected: Bool
    let label: String
    var description: String? = nil
    var enabled = true
    let onSelect: () -> Void
    @State private var held: CGFloat = 0

    var body: some View {
        HStack(spacing: 11) {
            ZStack {
                Circle().fill(selected ? Cl.Colors.lumeDeep : Cl.Colors.sink).scaleEffect(x: 1 + held * 0.1, y: 1).offset(y: 2)
                Circle().fill(selected ? Cl.Colors.lume : Cl.Colors.surface)
                    .overlay(Circle().strokeBorder(selected ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1.5))
                    .overlay(Circle().fill(Cl.Colors.onLume).frame(width: Cl.Geometry.Radio.dot, height: Cl.Geometry.Radio.dot).scaleEffect(selected ? 1 : 0.001))
                    .offset(y: held * 2)
            }
            .frame(width: Cl.Geometry.Radio.box, height: Cl.Geometry.Radio.box)
            VStack(alignment: .leading, spacing: 2) {
                ClText(label, Cl.TypeRole(postScriptName: "Nunito-Bold", size: Cl.Roles.bodySm.size, lineHeight: Cl.Roles.bodySm.lineHeight, tracking: 0), tone: selected ? .body : .secondary)
                if let description { ClText(description, Cl.Roles.caption, tone: .tertiary) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, Cl.Spacing.xs)
        .frame(minHeight: Cl.Controls.minTouchTargetCompact) // RN minHeight includes the padding
        .opacity(enabled ? 1 : 0.5)
        .animation(selected ? .clSpring : .clPress, value: selected)
        .clPress($held, enabled: enabled, onTap: onSelect)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }
}

struct ClOption<T: Hashable>: Identifiable {
    let value: T
    let label: String
    var count: Int? = nil
    var attention = false
    var description: String? = nil
    var id: T { value }
}

struct ClRadioGroup<T: Hashable>: View {
    @Binding var value: T
    let options: [ClOption<T>]
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(options) { o in ClRadio(selected: o.value == value, label: o.label, description: o.description) { value = o.value } }
        }
    }
}

/// `ClSegmented` — a surface track with a lume indicator that glides to the selection
/// (360 ms, mild overshoot).
struct ClSegmented<T: Hashable>: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    @Binding var value: T
    let options: [ClOption<T>]
    @Namespace private var ns

    var body: some View {
        HStack(spacing: 0) {
            ForEach(options) { o in
                let selected = o.value == value
                HStack(spacing: 6) {
                    ClText(o.label, Cl.Roles.segment, tone: selected ? .onAccent : .secondary, lines: 1)
                    if let c = o.count { ClText("\(c)", Cl.Roles.segment, tone: selected ? .onAccent : o.attention ? .careful : .tertiary, lines: 1) }
                }
                .padding(.horizontal, Cl.Spacing.lg)
                .padding(.vertical, 7)
                .frame(minHeight: Cl.Controls.minTouchTargetCompact - Cl.Controls.Segment.padding * 2)
                .background {
                    if selected {
                        RoundedRectangle(cornerRadius: Cl.Controls.Segment.indicatorRadius, style: .continuous).fill(clK.colorsLume)
                            .matchedGeometryEffect(id: "indicator", in: ns)
                    }
                }
                .contentShape(Rectangle())
                .onTapGesture {
                    if !selected { UISelectionFeedbackGenerator().selectionChanged() }
                    withAnimation(.cl(Cl.Easings.segmentOvershoot, Cl.Timings.segmentIndicator)) { value = o.value }
                }
                .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            }
        }
        .padding(Cl.Controls.Segment.padding)
        .background(clK.colorsSurface, in: RoundedRectangle(cornerRadius: Cl.Controls.Segment.radius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Cl.Controls.Segment.radius, style: .continuous).strokeBorder(clK.colorsBorder, lineWidth: Cl.Borders.hairlineWidth))
        .fixedSize()
    }
}

enum ClIconButtonVariant { case plain, filled, danger, ok }

/// `ClIconButton` — the 44 pt hit square; scale ×0.9 on the spring while held.
struct ClIconButton: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let icon: ClIcon
    let label: String
    var variant: ClIconButtonVariant = .plain
    var active = false
    var enabled = true
    var tone: Color? = nil
    var strokeWidth: CGFloat = 2.2
    let action: () -> Void
    @State private var held: CGFloat = 0

    var body: some View {
        let (bg, glyph0, border): (Color, Color, Color?) = {
            if !enabled { return (.clear, clK.colorsFaint, clK.colorsBorder) }
            switch variant {
            case .filled: return (clK.colorsLume, clK.colorsOnLume, nil)
            case .danger: return active ? (clK.colorsFlash, clK.colorsOnFlash, nil) : (clK.colorsFlashTint, clK.colorsFlash, nil)
            case .ok: return (Cl.OkButton.cap, Cl.OkButton.on, nil)
            case .plain: return active ? (clK.colorsLumeTint, clK.colorsLume, nil) : (.clear, clK.colorsMuted, nil)
            }
        }()
        let shape = variant == .plain ? AnyShape(RoundedRectangle(cornerRadius: Cl.Geometry.IconButton.radius, style: .continuous)) : AnyShape(Circle())
        ClIconView(icon: icon, size: 22, color: tone.flatMap { enabled ? $0 : nil } ?? glyph0, strokeWidth: strokeWidth)
            .frame(width: Cl.Geometry.IconButton.size, height: Cl.Geometry.IconButton.size)
            .background(bg, in: shape)
            .overlay { if let border { shape.stroke(border, lineWidth: Cl.Borders.hairlineWidth) } }
            .scaleEffect(1 - held * 0.1)
            .clPress($held, enabled: enabled, onTap: action)
            .accessibilityElement()
            .accessibilityLabel(label)
            .accessibilityAddTraits(.isButton)
    }
}

private struct ClRowLabelKey: EnvironmentKey { static let defaultValue: String? = nil }
extension EnvironmentValues {
    /// The title of the row a control sits in, for its accessibility label.
    var clRowLabel: String? {
        get { self[ClRowLabelKey.self] }
        set { self[ClRowLabelKey.self] = newValue }
    }
}

/// A sheet as tall as its content (Android's wrap-content bottom sheets), growing to full height
/// only when the content needs it. Put it on the sheet's root view; `extra` covers the grabber.
struct ClFitSheet: ViewModifier {
    var extra: CGFloat = 24
    @State private var h: CGFloat = 0
    func body(content: Content) -> some View {
        content
            .fixedSize(horizontal: false, vertical: true)
            .background(GeometryReader { g in Color.clear.onAppear { h = g.size.height }.onChange(of: g.size.height) { h = $0 } })
            .frame(maxHeight: .infinity, alignment: .top)
            .presentationDetents(h > 0 ? [.height(h + extra), .large] : [.large])
            .presentationDragIndicator(.visible)
    }
}
extension View { func clFitSheet(extra: CGFloat = 24) -> some View { modifier(ClFitSheet(extra: extra)) } }

/// sheets-avatars (owner 2026-11-20, real iPhone: "pop-ups go up way too far … when the keyboard goes up it pushes it up even
/// higher"): the form pop-up (Add a friend, Join a server, …) as tall as its content and no taller — Android's wrap-content
/// `ClSheet`. The ONLY detent is the measured content height; the system clamps it to the large height and longer content scrolls.
///
/// ios-verify-fixes (three simulator verifiers, 2026-11-21) — the keyboard cases:
/// - (a) A form taller than the room above the keyboard (Set your status) grew to the status bar and scrolled its own title out
///   of view. With the keyboard up the detent is now capped to the room between the keyboard and the status bar (plus a gap),
///   so the sheet keeps standing on the keyboard, and an optional pinned `header` (regular height only) stays on top while the
///   body scrolls INSIDE the sheet.
/// - (b) Landscape (compact height: iOS ignores detents and shows the sheet full height, under the keyboard): the primary
///   button sat under the keyboard. An optional `footer` is pinned with `safeAreaInset(edge: .bottom)`, which rides on the
///   keyboard, so the field (scrolled into view by the system) and the primary button are both visible.
/// - (c) A ~30 pt band between the sheet and the keyboard: see `ClHugSheetMath.keyboardDetent` and the bottom safe-area note in
///   `body` (the sheet's content kept the home-indicator inset while the sheet stood on the keyboard).
/// Use the modifier for a plain body (`.clHugSheet()`), or `ClHugSheetScaffold(header:content:footer:)` from inside the sheet
/// view when it has a title / primary row worth pinning. Content: a plain VStack (never `maxHeight: .infinity`).
struct ClHugSheetScaffold<Header: View, Body: View, Footer: View>: View {
    var header: Header
    var content: Body
    var footer: Footer
    var hasHeader = true
    var hasFooter = true
    @State private var bodyH: CGFloat = 0
    @State private var headerH: CGFloat = 0
    @State private var footerH: CGFloat = 0
    @State private var kb = ClHugKeyboard()
    @Environment(\.verticalSizeClass) private var vClass

    init(@ViewBuilder header: () -> Header, @ViewBuilder content: () -> Body, @ViewBuilder footer: () -> Footer) {
        self.header = header(); self.content = content(); self.footer = footer()
    }
    fileprivate init(header: Header, content: Body, footer: Footer, hasHeader: Bool, hasFooter: Bool) {
        self.header = header; self.content = content; self.footer = footer; self.hasHeader = hasHeader; self.hasFooter = hasFooter
    }

    var body: some View {
        // The header is pinned only in regular height; in landscape (~150 pt above the keyboard) it scrolls with the body.
        let pinHeader = hasHeader && vClass != .compact
        let total = bodyH + (hasHeader ? headerH : 0) + (hasFooter ? footerH : 0)
        let detent = kb.up
            ? ClHugSheetMath.keyboardDetent(total, bottomInset: kb.bottomInset, windowHeight: kb.windowHeight, keyboardHeight: kb.height, topInset: kb.topInset)
            : ClHugSheetMath.detent(total)
        VStack(spacing: 0) {
            if pinHeader { header.frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true).background(measure($headerH)) }
            ScrollViewReader { proxy in
                ScrollView(.vertical, showsIndicators: false) {
                    VStack(spacing: 0) {
                        if hasHeader && !pinHeader { header.frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true).background(measure($headerH)) }
                        content
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .fixedSize(horizontal: false, vertical: true)
                            .background(measure($bodyH))
                        Color.clear.frame(height: 0).id(ClHugSheetMath.bottomAnchor)
                    }
                }
                .clBounceBasedOnSize()
                // Body taller than the room left above the keyboard: its end (the focused field sits at the end of these forms,
                // the primary row is the pinned footer) scrolls into view. A body that fits does not move (no-op). A plain body
                // without a footer is left to the system's scroll-to-the-focused-field in landscape (its end is the button row).
                .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardDidShowNotification)) { _ in
                    guard vClass != .compact || hasFooter else { return }
                    withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(ClHugSheetMath.bottomAnchor, anchor: .bottom) }
                }
            }
            if hasFooter { footer.frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true).background(measure($footerH)) }
        }
        // (c) While the sheet stands on the keyboard there is no home indicator under it, but the sheet's content still carried
        // the bottom safe-area inset, which drew as an empty band above the keyboard. The detent already leaves it out.
        .ignoresSafeArea(.container, edges: kb.up && vClass != .compact ? .bottom : [])
        .presentationDetents(detent > 0 ? [.height(detent)] : [.medium])
        .presentationDragIndicator(.visible)   // Android's sheet handle; drag down still dismisses
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)) { kb = ClHugKeyboard(note: $0) }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in kb = ClHugKeyboard() }
    }

    private func measure(_ to: Binding<CGFloat>) -> some View {
        GeometryReader { g in Color.clear.onAppear { set(to, g.size.height) }.onChange(of: g.size.height) { set(to, $0) } }
    }
    private func set(_ to: Binding<CGFloat>, _ v: CGFloat) { if abs(v - to.wrappedValue) > 0.5 { to.wrappedValue = v } }
}

extension ClHugSheetScaffold where Header == EmptyView {
    init(@ViewBuilder content: () -> Body, @ViewBuilder footer: () -> Footer) {
        self.init(header: EmptyView(), content: content(), footer: footer(), hasHeader: false, hasFooter: true)
    }
}

/// The keyboard as the hug sheet needs it: its height on screen and the window's insets (read when the keyboard moves).
struct ClHugKeyboard: Equatable {
    var height: CGFloat = 0
    var windowHeight: CGFloat = 0
    var topInset: CGFloat = 0
    var bottomInset: CGFloat = 0
    var up: Bool { height > 0 }
    init() {}
    init(note: Notification) {
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        let screen = window?.bounds ?? UIScreen.main.bounds
        let end = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect) ?? .zero
        // A floating / undocked or hidden keyboard (end frame below the screen) counts as no keyboard.
        height = max(0, screen.maxY - end.minY)
        if end.width < screen.width * 0.9 { height = 0 }
        windowHeight = screen.height
        topInset = window?.safeAreaInsets.top ?? 0
        bottomInset = window?.safeAreaInsets.bottom ?? 0
    }
}

/// Every existing `.clHugSheet()` (no pinned parts): the content is the whole scrolling body.
struct ClHugSheet: ViewModifier {
    func body(content: Content) -> some View {
        ClHugSheetScaffold(header: EmptyView(), content: content, footer: EmptyView(), hasHeader: false, hasFooter: false)
    }
}
extension View {
    func clHugSheet() -> some View { modifier(ClHugSheet()) }
    @ViewBuilder fileprivate func clBounceBasedOnSize() -> some View {
        if #available(iOS 16.4, *) { scrollBounceBehavior(.basedOnSize) } else { self }
    }
}


/// The one popup surface (member-card spec, desktop `.ctxm`): `deep` fill over the scrim, a 1 pt `border`
/// hairline along the sheet's rounded top, radius 24 — never the system grey / glass sheet material.
/// Applied to every sheet the app presents (`ClPopupHost` wraps sheet contents).
struct ClPopupSurface: ViewModifier {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    func body(content: Content) -> some View {
        if #available(iOS 16.4, *) {
            content
                .presentationBackground {
                    ZStack {
                        clK.colorsDeep
                        RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(clK.colorsBorder, lineWidth: 1).padding(.bottom, -40)
                    }
                }
                .presentationCornerRadius(24)
        } else { content }
    }
}
extension View { func clPopupSurface() -> some View { modifier(ClPopupSurface()) } }

/// Sheet content wrapper that applies the popup surface (keeps `if`/`else` sheet bodies valid).
struct ClPopupHost<C: View>: View {
    @ViewBuilder var content: () -> C
    var body: some View { content().clPopupSurface() }
}


/// The app's modal dialog (Android AlertDialog on the popup surface): scrim, deep card, 1 pt border, radius 14,
/// title + message + up to two buttons (primary filled lume, secondary ghost). Used where a system alert looked foreign.
struct ClDialog: View {
    /// iOS Reduce Transparency: a near-opaque scrim (0.62 → 0.9) so the page behind does not show through.
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.clIsland) private var island   // in a dark island (the call overlay) the card paints Dark too, or its Dark-toned text vanishes on a light card
    let title: String
    let message: String
    var primary: (String, () -> Void)? = nil
    let secondary: (String, () -> Void)
    var body: some View {
        ZStack {
            (reduceTransparency ? (island ? ClDark.Colors.abyss : Cl.Colors.abyss).opacity(0.9) : (island ? ClDark.Glass.sheetScrim : Cl.Glass.sheetScrim)).ignoresSafeArea().onTapGesture {}
            VStack(alignment: .leading, spacing: 10) {
                ClText(title, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                ClText(message, Cl.Roles.bodySm, tone: .secondary).fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    ClButton(secondary.0, variant: .ghost, size: .sm, action: secondary.1)
                    if let primary { ClButton(primary.0, size: .sm, action: primary.1) }
                }.padding(.top, 6)
            }
            .padding(20)
            .frame(maxWidth: 340, alignment: .leading)
            .background((island ? ClDark.Colors.deep : Cl.Colors.deep), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(island ? ClDark.Colors.border : Cl.Colors.border, lineWidth: 1))
            .padding(.horizontal, 24)
            .accessibilityElement(children: .contain)
            .accessibilityAddTraits(.isModal)
        }
    }
}
