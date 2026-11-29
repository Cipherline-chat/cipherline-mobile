import SwiftUI
import UIKit

/// ios-profile item 6: an INLINE colour picker — a saturation / brightness square you drag in, and a hue strip under it — the iOS
/// twin of Android `ColourPicker` (ui/ProfileTheme.kt). Reusable: it edits a `#rrggbb` string and knows nothing about profiles.
/// (iOS's own `ColorPicker` is only a small well that opens a system sheet; on the profile's Custom theme it read as "no colour
/// picker". If another lane adds a picker for dividers, converge on this file: `DesignSystem/ClColourPicker.swift`.)
struct ClColourPicker: View {
    @Binding var hex: String
    let label: String
    /// Keep the hue while saturation or brightness hits zero (a grey has no hue of its own).
    @State private var hue: Double = 0
    @State private var seeded = false

    private var hsb: (h: Double, s: Double, b: Double) { ClColourPicker.hsb(hex) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            GeometryReader { g in
                let w = max(g.size.width, 1), h = max(g.size.height, 1)
                ZStack(alignment: .topLeading) {
                    Color(hue: hue, saturation: 1, brightness: 1)
                    LinearGradient(colors: [.white, .white.opacity(0)], startPoint: .leading, endPoint: .trailing)
                    LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
                    Circle().strokeBorder(.white, lineWidth: 2.5).frame(width: 20, height: 20)
                        .overlay(Circle().strokeBorder(.black.opacity(0.35), lineWidth: 1).frame(width: 24, height: 24))
                        .position(x: hsb.s * w, y: (1 - hsb.b) * h)
                        .allowsHitTesting(false)
                }
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onChanged { v in
                    emit(hue, min(max(v.location.x / w, 0), 1), 1 - min(max(v.location.y / h, 0), 1))
                })
            }
            .frame(height: 160)
            .clNoPageSwipe()
            .accessibilityElement()
            .accessibilityLabel("\(label): saturation and brightness")
            .accessibilityValue(hex)
            .accessibilityAdjustableAction { d in
                let s = hsb.s, b = hsb.b
                emit(hue, s, min(max(b + (d == .increment ? 0.05 : -0.05), 0), 1))
            }
            // The hue strip.
            GeometryReader { g in
                let w = max(g.size.width, 1)
                ZStack(alignment: .leading) {
                    Capsule().fill(LinearGradient(colors: stride(from: 0.0, through: 1.0, by: 1.0 / 6).map { Color(hue: $0, saturation: 1, brightness: 1) }, startPoint: .leading, endPoint: .trailing))
                        .frame(height: 14)
                    Circle().fill(Color(hue: hue, saturation: 1, brightness: 1)).frame(width: 26, height: 26)
                        .overlay(Circle().strokeBorder(.white, lineWidth: 2.5))
                        .shadow(color: .black.opacity(0.35), radius: 2)
                        .offset(x: hue * (w - 26))
                        .allowsHitTesting(false)
                }
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onChanged { v in
                    let h = min(max((v.location.x - 13) / max(w - 26, 1), 0), 0.9999)
                    hue = h
                    emit(h, hsb.s < 0.02 ? 0.6 : hsb.s, hsb.b < 0.02 ? 0.8 : hsb.b)
                })
            }
            .frame(height: 44)
            .clNoPageSwipe()
            .accessibilityElement()
            .accessibilityLabel("\(label) hue")
            .accessibilityValue("\(Int(hue * 360)) degrees")
            .accessibilityAdjustableAction { d in
                let h = (hue + (d == .increment ? 10.0 : -10.0) / 360).truncatingRemainder(dividingBy: 1)
                hue = h < 0 ? h + 1 : h
                emit(hue, hsb.s < 0.02 ? 0.6 : hsb.s, hsb.b < 0.02 ? 0.8 : hsb.b)
            }
        }
        .onAppear { if !seeded { hue = hsb.h; seeded = true } }
        .onChange(of: hex) { _ in let c = hsb; if c.s > 0.02 && c.b > 0.02 { hue = c.h } }
    }

    private func emit(_ h: Double, _ s: Double, _ b: Double) {
        hex = ClColourPicker.hex(UIColor(hue: h, saturation: s, brightness: b, alpha: 1))
    }

    static func hsb(_ hex: String) -> (h: Double, s: Double, b: Double) {
        var h: CGFloat = 0, s: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        UIColor(Color(hexLoose: hex)).getHue(&h, saturation: &s, brightness: &b, alpha: &a)
        return (Double(h), Double(s), Double(b))
    }

    static func hex(_ c: UIColor) -> String {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        c.getRed(&r, green: &g, blue: &b, alpha: &a)
        func n(_ v: CGFloat) -> Int { Int((min(max(v, 0), 1) * 255).rounded()) }
        return String(format: "#%02x%02x%02x", n(r), n(g), n(b))
    }
}
