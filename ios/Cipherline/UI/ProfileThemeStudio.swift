import SwiftUI
import UIKit

/// Custom profile theme colours and "Match my banner / avatar" — desktop `ProfileCosmeticsSection.tsx` (theme studio),
/// `utils/palette.ts` (clustering: the core's `palette.rs`), `utils/profileTheme.ts` (`normalizeHex`). Twin of Android
/// `ui/ProfileTheme.kt`. The server stores only the `#rrggbb` pair; the card keeps text readable whatever is picked.
/// iOS: written blind — it has not been built or run.
func normalizeHex(_ v: String) -> String? {
    let s = v.trimmingCharacters(in: .whitespaces).lowercased()
    let h = s.hasPrefix("#") ? String(s.dropFirst()) : s
    return h.count == 6 && h.allSatisfy({ $0.isHexDigit }) ? "#" + h : nil
}

private func hexOf(_ c: Color) -> String {
    var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
    UIColor(c).getRed(&r, green: &g, blue: &b, alpha: &a)
    return String(format: "#%02x%02x%02x", Int((r * 255).rounded()), Int((g * 255).rounded()), Int((b * 255).rounded()))
}

/// The colours of a picture on this phone (never sent anywhere): decode it small, hand the pixels to the core to cluster.
func imageThemes(attachmentId: String) async -> ImageThemesFfi? {
    guard let bytes = await Core.shared.engine.profileImage(attachmentId: attachmentId) else { return nil }
    return await Task.detached(priority: .userInitiated) { () -> ImageThemesFfi? in
        guard let img = UIImage(data: bytes)?.cgImage else { return nil }
        let k = min(1.0, 64.0 / Double(max(img.width, img.height)))
        let w = max(1, Int(Double(img.width) * k)), h = max(1, Int(Double(img.height) * k))
        var px = [UInt8](repeating: 0, count: w * h * 4)
        guard let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
        // The context holds premultiplied alpha; the clustering wants straight colour.
        for i in stride(from: 0, to: px.count, by: 4) {
            let a = Int(px[i + 3]); if a > 0 && a < 255 { for c in 0..<3 { px[i + c] = UInt8(min(255, Int(px[i + c]) * 255 / a)) } }
        }
        return themesFromImage(rgba: Data(px))
    }.value
}

struct ThemeStudio: View {
    let me: [String: Any]
    let cur: (String, String)?
    let busy: Bool
    let onPreview: ((String, String)?) -> Void
    let setTheme: ((String, String)?) -> Void
    @State private var matching = false
    @State private var matchError = false
    @State private var proposals: [(String, String)]?
    @State private var proposalAt = 0
    @State private var suggested: [String] = []
    /// profile-polish B2: driven by the palette's "Custom" swatch (StyleTab).
    var customOpen: Bool = false
    @State private var editing = 0
    @State private var draft: (String, String) = ("#25e0c8", "#0e8f7c")
    @State private var typed = ""

    private var bannerId: String? { (me["banner_url"] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    private var avatarId: String? { (me["avatar_url"] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    private var sourceId: String? { bannerId ?? avatarId }
    private var sourceName: String { bannerId != nil ? "banner" : "avatar" }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let shown = proposals {
                ClText("From your \(sourceName)", Cl.Roles.rowTitle)
                ClText("Previewing on your card. Apply it to keep it.", Cl.Roles.caption, tone: .tertiary)
                HStack(spacing: 10) {
                    ForEach(Array(shown.enumerated()), id: \.offset) { i, t in
                        Button { proposalAt = i; onPreview(t) } label: {
                            ProfileGradient(top: Color(hexLoose: t.0), bottom: Color(hexLoose: t.1)).clipShape(RoundedRectangle(cornerRadius: 14))
                                .frame(width: 56, height: 56)
                                .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(i == proposalAt ? Cl.Colors.lume : Cl.Colors.border, lineWidth: i == proposalAt ? 2 : 1))
                        }.buttonStyle(.plain).accessibilityLabel("Option \(i + 1): \(t.0) and \(t.1)").accessibilityAddTraits(i == proposalAt ? .isSelected : [])
                    }
                }
                HStack(spacing: 8) {
                    ClButton("Apply", size: .sm, enabled: !busy, icon: .check) { let t = shown[proposalAt]; proposals = nil; draft = t; setTheme(t); onPreview(nil) }
                    ClButton("Cancel", variant: .ghost, size: .sm) { proposals = nil; onPreview(nil) }
                }
            } else {
                HStack(spacing: 8) {
                    ClButton(matching ? "Reading your \(sourceName)…" : "Match my \(sourceName)", variant: .ghost, size: .sm, enabled: sourceId != nil && !busy && !matching, icon: .image) {
                        load { t in suggested = t.suggested; proposals = t.themes.map { ($0.primary, $0.accent) }; proposalAt = 0; onPreview(proposals?.first) }
                    }
                }
                if sourceId == nil { ClText("Add a banner or an avatar to match its colours.", Cl.Roles.caption, tone: .tertiary) }
                if matchError { ClText("Could not read the colours of your \(sourceName). Try again, or pick colours yourself.", Cl.Roles.bodySm, tone: .careful) }
            }
            if customOpen && proposals == nil {
                ClText("Your own colours", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                HStack(spacing: 8) {
                    ForEach(0..<2, id: \.self) { i in
                        let hex = i == 0 ? draft.0 : draft.1
                        Button { editing = i; typed = hex } label: {
                            HStack(spacing: 8) {
                                Circle().fill(Color(hexLoose: hex)).frame(width: 22, height: 22).overlay(Circle().strokeBorder(Cl.Colors.border, lineWidth: 1))
                                VStack(alignment: .leading, spacing: 0) { ClText(i == 0 ? "Primary" : "Accent", Cl.Roles.caption, tone: editing == i ? .accent : .secondary); ClText(hex, Cl.Roles.monoSm, tone: .tertiary) }
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 10).frame(minHeight: 48)
                            .background(RoundedRectangle(cornerRadius: 12).fill(editing == i ? Cl.Colors.lume.opacity(0.1) : .clear))
                            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(editing == i ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1))
                        }.buttonStyle(.plain).accessibilityLabel("\(i == 0 ? "Primary" : "Accent") colour \(hex)")
                    }
                }
                // ios-profile item 6: the inline picker (Android ColourPicker's twin). It was iOS's `ColorPicker`, a small well that
                // opened a system sheet, which the owner did not find ("No color picker for profile").
                ClColourPicker(hex: Binding(
                    get: { editing == 0 ? draft.0 : draft.1 },
                    set: { h in typed = h; if editing == 0 { draft.0 = h } else { draft.1 = h } }
                ), label: editing == 0 ? "Primary colour" : "Accent colour")
                .id(editing)
                ClInput(text: Binding(get: { typed }, set: { t in typed = t; if let h = normalizeHex(t) { if editing == 0 { draft.0 = h } else { draft.1 = h } } }),
                        label: "Hex", placeholder: "#25e0c8", error: !typed.isEmpty && normalizeHex(typed) == nil ? "Use six hex digits, like #25e0c8." : nil, plain: true)
                if !suggested.isEmpty {
                    ClText("From your \(sourceName)", Cl.Roles.caption, tone: .tertiary)
                    FlowLayoutV2(spacing: 8) {
                        ForEach(suggested, id: \.self) { h in
                            Button { typed = h; if editing == 0 { draft.0 = h } else { draft.1 = h } } label: { Circle().fill(Color(hexLoose: h)).frame(width: 36, height: 36).overlay(Circle().strokeBorder(Cl.Colors.border, lineWidth: 1)) }
                                .buttonStyle(.plain).accessibilityLabel("Use \(h)")
                        }
                    }
                }
                ClText("Saves as you go. Text on the card stays readable whatever you pick.", Cl.Roles.caption, tone: .tertiary)
            }
        }
        .padding(.top, 12)
        .onAppear { if let cur { draft = cur }; typed = editing == 0 ? draft.0 : draft.1 }
        // Saves as you go: a short pause after the last colour change, then one PATCH.
        .onChange(of: customOpen) { open in if open, suggested.isEmpty, sourceId != nil { load { suggested = $0.suggested; matchError = false } }; if !open { onPreview(nil) } }
        .task(id: "\(draft.0)\(draft.1)\(customOpen)") {
            guard customOpen, !(cur != nil && cur! == draft) else { return }
            onPreview(draft)
            try? await Task.sleep(nanoseconds: 700_000_000)
            if Task.isCancelled { return }
            setTheme(draft); onPreview(nil)
        }
    }

    private func load(_ then: @escaping (ImageThemesFfi) -> Void) {
        guard let id = sourceId else { return }
        Task {
            matching = true; matchError = false
            let t = await imageThemes(attachmentId: id)
            matching = false
            if let t, !(t.themes.isEmpty && t.suggested.isEmpty) { then(t) } else { matchError = true }
        }
    }
}
