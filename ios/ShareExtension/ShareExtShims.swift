import Combine
import SwiftUI
import UIKit

// share-redo: the Share Extension compiles a SUBSET of the app's design system (tokens, theme, text, icons, buttons). These are the
// few app-side pieces those files lean on, cut down to what an extension has: no account settings store, no dev hooks, no avatar
// loader. Same names, so the shared files compile unchanged in both targets. Extension only (never in the app target).

/// The app's Settings → Accessibility store, reduced to what the design files read: the default faces (Bold Text still applies) and
/// iOS Reduce Motion.
final class A11yStore: ObservableObject {
    static let shared = A11yStore()
    @Published private(set) var reduced = UIAccessibility.isReduceMotionEnabled
    private var bag = Set<AnyCancellable>()
    private init() {
        NotificationCenter.default.publisher(for: UIAccessibility.reduceMotionStatusDidChangeNotification).sink { [weak self] _ in
            self?.reduced = UIAccessibility.isReduceMotionEnabled
        }.store(in: &bag)
    }
    func face(_ name: String, bold: Bool) -> (name: String, scale: CGFloat) { A11yMath.face(name, font: "default", bold: bold) }
}

@propertyWrapper
struct ClReduceMotion: DynamicProperty {
    @ObservedObject private var store = A11yStore.shared
    @Environment(\.accessibilityReduceMotion) private var os
    var wrappedValue: Bool { os || store.reduced }
}

extension View {
    /// The app's "Always show focus outline" ring: the extension keeps the system's own focus indication.
    func clFocusRing(_ radius: CGFloat = 12) -> some View { self }
}

/// DEV hooks are the app's; nothing is read from the environment in the extension.
enum DevHooks { static let env: [String: String] = [:] }

/// Desktop's `userColor` hash, byte-identical to the app's `avatarColor` (DesignSystem/Content.swift).
func avatarColor(_ id: String) -> Color {
    var h: Int32 = 0
    for u in id.utf16 { h = h &* 31 &+ Int32(u) }
    let idx = Int(abs(Int64(h)) % Int64(Cl.avatarPalette.count))
    return Cl.avatarPalette[idx]
}

func initialsFor(_ name: String) -> String {
    let words = name.split(whereSeparator: { $0.isWhitespace })
    switch words.count {
    case 0: return ""
    case 1: return String(words[0].prefix(2)).uppercased()
    default: return (String(words[0].prefix(1)) + String(words[1].prefix(1))).uppercased()
    }
}
