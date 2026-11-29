import SwiftUI
import UIKit

enum ClButtonVariant { case primary, danger, ok, ghost, link, hero }
enum ClButtonSize: CaseIterable { case sm, md, lg }

private struct Glass { let cap, ring, label, l1, l2: Color }
private struct Paint { let cap, slab1, slab2, on: Color; let flat: Bool; let glass: Glass }

// App themes: painted from the palette on screen (a theme switch repaints); inside a dark island (call stage) from Dark.
private func paint(_ v: ClButtonVariant, island: Bool = false) -> Paint {
    let p = ClTheme.here(island: island), k = p.tokens   // call-popups-dark: the island palette (HC dark under a high-contrast theme)
    let lume = Glass(cap: k.seaGlassLumeCap, ring: k.seaGlassLumeRing, label: k.seaGlassLumeLabel, l1: k.seaGlassLumeL1, l2: k.seaGlassLumeL2)
    switch v {
    case .primary, .hero: return Paint(cap: k.colorsLume, slab1: k.colorsLumePress, slab2: k.colorsLumeDeep, on: k.colorsOnLume, flat: false, glass: lume)
    case .danger: return Paint(cap: k.colorsFlash, slab1: k.colorsFlashPress, slab2: k.colorsFlashDeep, on: k.colorsOnFlash, flat: false,
                               glass: Glass(cap: k.seaGlassFlashCap, ring: k.seaGlassFlashRing, label: k.seaGlassFlashLabel, l1: k.seaGlassFlashL1, l2: k.seaGlassFlashL2))
    case .ok: return Paint(cap: Cl.OkButton.cap, slab1: Cl.OkButton.press, slab2: Cl.OkButton.deep, on: Cl.OkButton.on, flat: false,
                           glass: Glass(cap: k.seaGlassOkCap, ring: k.seaGlassOkRing, label: k.seaGlassOkLabel, l1: k.seaGlassOkL1, l2: k.seaGlassOkL2))
    case .ghost: return Paint(cap: k.colorsSurface, slab1: .clear, slab2: .clear, on: k.colorsText, flat: true, glass: lume)
    case .link: return Paint(cap: .clear, slab1: .clear, slab2: .clear, on: p.ext.lumeText, flat: true, glass: lume)
    }
}

private struct Dims { let radius, padV, padH: CGFloat; let role: Cl.TypeRole; let l1, l2, iconCap: CGFloat }

private func dims(_ v: ClButtonVariant, _ s: ClButtonSize) -> Dims {
    if v == .hero { return Dims(radius: 16, padV: Cl.Geometry.HeroPadding.vertical, padH: Cl.Geometry.HeroPadding.horizontal, role: Cl.Roles.labelHero, l1: Cl.Geometry.ButtonSlabOffsetsLg.l1, l2: Cl.Geometry.ButtonSlabOffsetsLg.l2, iconCap: Cl.Geometry.IconCap.md) }
    switch s {
    case .sm: return Dims(radius: 11, padV: 9, padH: 18, role: Cl.Roles.labelSm, l1: 2, l2: 4, iconCap: Cl.Geometry.IconCap.sm)
    case .md: return Dims(radius: 14, padV: 13, padH: 25, role: Cl.Roles.label, l1: 2, l2: 4, iconCap: Cl.Geometry.IconCap.md)
    case .lg: return Dims(radius: 16, padV: 16, padH: 32, role: Cl.Roles.labelLg, l1: 3, l2: 5, iconCap: Cl.Geometry.IconCap.md)
    }
}

/// `ClButton` — RN `src/design/primitives/ClButton.tsx`; see the Compose twin for the anatomy.
/// Press feedback for a Button: `held` goes 1 while pressed (in over `clPress`, out on the spring). A scroll cancels the press.
struct ClPressStyle: ButtonStyle {
    @Binding var held: CGFloat
    var enabled = true
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.onChange(of: configuration.isPressed) { pressed in
            guard enabled || !pressed else { return }
            withAnimation(pressed ? .clPress : .clSpring) { held = pressed ? 1 : 0 }
        }
    }
}

struct ClButton: View {
    var title: String? = nil
    var variant: ClButtonVariant = .primary
    var size: ClButtonSize = .md
    var enabled = true
    var loading = false
    var fullWidth = false
    var icon: ClIcon? = nil
    var iconOnly = false
    var accessibilityLabel: String? = nil
    let action: () -> Void

    @State private var press: CGFloat = 0
    @State private var seat: CGFloat = 0
    @State private var bulge: CGFloat = 0
    @State private var flood: CGFloat = 1
    @State private var bloom: CGFloat = -1
    @State private var bloomAt: CGPoint = .zero
    @State private var primed = false
    @Environment(\.clIsland) private var island   // app themes: a dark island paints Dark

    init(_ title: String? = nil, variant: ClButtonVariant = .primary, size: ClButtonSize = .md, enabled: Bool = true, loading: Bool = false, fullWidth: Bool = false, icon: ClIcon? = nil, iconOnly: Bool = false, accessibilityLabel: String? = nil, action: @escaping () -> Void) {
        self.title = title; self.variant = variant; self.size = size; self.enabled = enabled; self.loading = loading; self.fullWidth = fullWidth
        self.icon = icon; self.iconOnly = iconOnly; self.accessibilityLabel = accessibilityLabel; self.action = action
    }

    var body: some View {
        let p = paint(variant, island: island), d = dims(variant, size)
        let stacked = !p.flat, ghost = variant == .ghost, link = variant == .link
        let inert = !enabled || loading
        let shape = RoundedRectangle(cornerRadius: iconOnly ? d.iconCap / 2 : d.radius, style: .continuous)
        let k = ClTheme.here(island: island).tokens   // call-popups-dark: rings / disabled label from the island palette inside an island
        let labelColor = link ? (enabled ? p.on : k.colorsFaint) : Color.mix(p.glass.label, p.on, flood)
        let glyph: CGFloat = size == .sm ? 16 : (iconOnly ? 20 : 18)
        let b = max(press, bulge)

        let content = HStack(spacing: 8) {
            if let icon { ClIconView(icon: icon, size: glyph, color: labelColor) }
            if let title, !iconOnly { ClText(title, d.role, color: labelColor, lines: 1) }
        }
        .opacity(loading ? 0 : 1)
        .overlay { if loading { ClTypingDots(color: enabled ? p.on : p.glass.label) } }
        .padding(.vertical, iconOnly || link ? 0 : d.padV)
        .padding(.horizontal, iconOnly || link ? 0 : d.padH)
        .frame(width: iconOnly ? d.iconCap : nil, height: iconOnly ? d.iconCap : nil)
        .frame(maxWidth: fullWidth ? .infinity : nil)

        let flatLight = ClTheme.palette.isLight && !island
        let capBody = content
            .background(link ? Color.clear : Color.mix(p.glass.cap, p.cap, flood))
            .overlay {
                if ghost {
                    shape.strokeBorder(k.colorsBorder, lineWidth: 1.5).opacity(flood)
                    ZStack {
                        // Item 5: Dark's crush (black + top shadow) read as a smear on a light theme; there, the lume wash.
                        if flatLight { k.colorsLume.opacity(0.14) } else {
                            Color.black.opacity(0.18)
                            LinearGradient(stops: [.init(color: .black.opacity(0.55), location: 0), .init(color: .clear, location: 0.35)], startPoint: .top, endPoint: .bottom)
                        }
                        shape.strokeBorder(k.colorsLume, lineWidth: 1.5)
                    }.opacity(press)
                }
                if !link {
                    ZStack {
                        // Item 5 (owner: "on light mode the send button has a weird shadow at the top"): the sea-glass inner top
                        // shadow is Dark's depth cue; a light theme keeps the ring only.
                        if !flatLight { LinearGradient(stops: [.init(color: .black.opacity(0.45), location: 0), .init(color: .clear, location: 0.3)], startPoint: .top, endPoint: .bottom) }
                        shape.strokeBorder(p.glass.ring, lineWidth: 1.5)
                    }.opacity(1 - flood)
                }
                if stacked && bloom >= 0 {
                    // Bloom: a 12 pt white disc from the touch point, ×0.4 → ×11, fading.
                    RadialGradient(colors: [.white.opacity(0.65 * (1 - bloom)), .clear], center: .center, startRadius: 0, endRadius: 6)
                        .frame(width: 12, height: 12)
                        .scaleEffect(0.4 + bloom * (11 - 0.4))
                        .position(bloomAt)
                        .allowsHitTesting(false)
                }
            }
            .clipShape(shape)
            .scaleEffect(ghost ? 1 - press * 0.04 : 1)
            .opacity(link ? 1 - press * 0.35 : 1)
            .offset(y: seat + (link ? 0 : press * Cl.Controls.buttonCapPressY))
            .contentShape(shape)

        // A real Button with a ButtonStyle for the press: UIKit cancels it when the touch turns into a scroll, so a swipe that starts on a
        // button scrolls the page. (An exclusive `.gesture(DragGesture(minimumDistance: 0))` claimed the touch on landing, and a simultaneous
        // zero-distance drag beside an onTapGesture still did, measured on the simulator.) Only the tap's location is read on the side,
        // for the bloom: a spatial tap never claims a scroll.
        let cap = Button {
            guard !inert else { return }
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            if stacked {
                bloom = 0
                withAnimation(.cl(Cl.Easings.easeOut, Cl.Timings.bloom)) { bloom = 1 }
                DispatchQueue.main.asyncAfter(deadline: .now() + Double(Cl.Timings.bloom) / 1000) { bloom = -1 } // iOS 16: no completion API
            }
            action()
        } label: { capBody.clFocusRing(d.radius) }   // Settings → Accessibility → Always show focus outline
        .buttonStyle(ClPressStyle(held: $press, enabled: !inert))
        .simultaneousGesture(SpatialTapGesture().onEnded { bloomAt = $0.location })

        ZStack {
            if stacked {
                shape.fill(Color.mix(p.glass.l2, p.slab2, flood)).scaleEffect(x: 1 + b * 0.045, y: 1).offset(y: d.l2)
                shape.fill(Color.mix(p.glass.l1, p.slab1, flood)).scaleEffect(x: 1 + b * 0.025, y: 1).offset(y: d.l1)
            }
            cap
        }
        .fixedSize(horizontal: !fullWidth, vertical: true)
        .padding(.top, ghost ? d.l2 / 2 : 0)
        .padding(.bottom, stacked ? d.l2 : d.l2 / 2)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityLabel ?? title ?? "")
        .accessibilityAddTraits(.isButton)
        // A disabled button says so (UIKit's "dimmed"): a greyed Send / Save read as a working button.
        .accessibilityValue(enabled ? "" : "Dimmed")
        .accessibilityAction { if !inert { action() } }
        .onAppear {
            guard !primed else { return }
            primed = true
            seat = enabled ? 0 : Cl.Controls.buttonCapPressY
            bulge = enabled ? 0 : 1
            flood = enabled ? 1 : 0
        }
        .onChange(of: enabled) { now in
            if !now {
                withAnimation(.clSpring) { seat = Cl.Controls.buttonCapPressY; bulge = 1 }
                withAnimation(.linear(duration: 0.35)) { flood = 0 }
            } else {
                // Wake pop: −3 pt overshoot while the colour floods back.
                let wake = Double(Cl.Timings.wakePop) / 1000
                withAnimation(.cl(Cl.Easings.segmentOvershoot, Cl.Timings.wakePop * 0.45)) { seat = -3 }
                DispatchQueue.main.asyncAfter(deadline: .now() + wake * 0.45) { withAnimation(.cl(Cl.Easings.segmentOvershoot, Cl.Timings.wakePop * 0.55)) { seat = 0 } }
                withAnimation(.cl(Cl.Easings.segmentOvershoot, Cl.Timings.wakePop)) { bulge = 0 }
                withAnimation(.linear(duration: 0.35)) { flood = 1 }
            }
        }
    }
}
