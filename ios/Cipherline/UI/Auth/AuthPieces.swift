import SwiftUI
import UIKit

/// Desktop AuthScreen MASCOT_QUIPS — tap Keys.
private let mascotQuips = [
    "shhh — your messages are encrypted.", "i can't read your messages. nobody can.", "your keys never leave this device.",
    "no, i won't tell. i literally can't.", "boop. still encrypted.", "i'm a vault, not a snitch.",
]

/// Desktop AuthBrand: Keys floats over the wordmark; a tap wiggles him and he says something.
struct AuthBrand: View {
    var compact = false
    @ClReduceMotion private var reduce
    @State private var quip: String?
    @State private var n = 0
    @State private var wiggle = 0.0
    @State private var float = false
    var body: some View {
        VStack(spacing: 4) {
            Image("KeysMark").resizable().scaledToFit().frame(width: compact ? 64 : 84)
                .rotationEffect(.degrees(wiggle)).offset(y: float ? -5 : 0)
                .onTapGesture {
                    quip = mascotQuips[n % mascotQuips.count]; n += 1
                    if !reduce { withAnimation(.spring(response: 0.18, dampingFraction: 0.3)) { wiggle = -9 }; DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { withAnimation(.spring()) { wiggle = 0 } } }
                    let q = quip; DispatchQueue.main.asyncAfter(deadline: .now() + 2.6) { if quip == q { quip = nil } }
                }
                .accessibilityLabel("cipherline")
                .onAppear { if !(reduce || ClStill.on) { withAnimation(.easeInOut(duration: 3.2).repeatForever(autoreverses: true)) { float = true } } }
            ClText("cipherline", Cl.Roles.display)
            ClText(quip ?? "encrypted chat for your community", quip == nil ? Cl.Roles.bodySm : Cl.Roles.labelSm, tone: quip == nil ? .secondary : .accent)
        }.frame(maxWidth: .infinity)
    }
}

/// One full-screen auth page in desktop's look: Keys + wordmark over a glassy card that shakes on a
/// new error (`shake` = the current error; nothing moves under Reduce Motion). Scrolls above the keyboard.
struct AuthPage<Content: View>: View {
    let title: String
    var subtitle: String? = nil
    var onBack: (() -> Void)? = nil
    var shake: String? = nil
    var icon: ClIcon? = nil
    /// (current, count): the step dots top right (Android AuthPage `step`).
    var step: (Int, Int)? = nil
    /// The action area, pinned above the keyboard and the home indicator (Android `bottom`).
    var bottom: AnyView? = nil
    @ViewBuilder var content: () -> Content
    @ClReduceMotion private var reduce
    @State private var dx: CGFloat = 0

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                if let onBack { ClIconButton(icon: .back, label: "Back", action: onBack) }
                Spacer()
                if let step { StepDots(index: step.0 - 1, count: step.1).padding(.trailing, 14) }
            }
            .frame(height: 52).padding(.horizontal, 6)
            ScrollView {
                VStack(spacing: 16) {
                    AuthBrand(compact: icon != nil)
                    VStack(alignment: .leading, spacing: Cl.Spacing.lg) {
                        VStack(spacing: 6) {
                            if let icon {
                                RoundedRectangle(cornerRadius: 16).fill(Cl.Colors.lume.opacity(0.10)).frame(width: 56, height: 56)
                                    .overlay(ClIconView(icon: icon, size: 28, color: Cl.Colors.lume))
                            }
                            ClText(title, Cl.Roles.title, align: .center).accessibilityAddTraits(.isHeader)
                            if let subtitle { ClText(subtitle, Cl.Roles.bodySm, tone: .tertiary, align: .center) }
                        }.frame(maxWidth: .infinity)
                        content()
                    }
                    .padding(.horizontal, 20).padding(.vertical, 22)
                    .background(RoundedRectangle(cornerRadius: 20).fill(Cl.Colors.deep.opacity(0.72)))
                    .overlay(RoundedRectangle(cornerRadius: 20).stroke(Cl.Colors.bright.opacity(0.10), lineWidth: 1))
                    .offset(x: dx)
                }
                .padding(.horizontal, 18).padding(.top, 8).padding(.bottom, 24)
            }
            .scrollDismissesKeyboard(.interactively)
            if let bottom {
                VStack(spacing: 6) { bottom }.padding(.horizontal, 18).padding(.top, 8).padding(.bottom, 12)
            }
        }
        .background(ZStack {
            Cl.Colors.abyss
            RadialGradient(colors: [Cl.Colors.lume.opacity(0.10), .clear], center: .topTrailing, startRadius: 0, endRadius: 420)
        }.ignoresSafeArea())
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .onChange(of: shake) { s in
            guard let s, !s.isEmpty, !reduce else { return }
            for (i, x) in [-9.0, 8, -6, 5, -3, 0].enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.055 * Double(i)) { withAnimation(.linear(duration: 0.055)) { dx = x } }
            }
        }
    }
}

/// A calm info line (green) or error line (coral) under a form.
struct AuthNote: View {
    let text: String?
    var error = false
    var warn = false
    var body: some View {
        if let text, !text.isEmpty { ClText(text, Cl.Roles.fieldNote, tone: error ? .careful : warn ? .warm : .ok) }
    }
}

/// Four segments filled to the zxcvbn score (0–4), desktop's `StrengthBar`.
struct StrengthBar: View {
    let score: Int
    let empty: Bool
    var body: some View {
        let labels = ["Too weak", "Weak", "Okay", "Good", "Strong"]
        let tone: Color = empty ? Cl.Colors.border : (score <= 1 ? Cl.Colors.flash : score == 2 ? Cl.Colors.glow : Cl.Colors.ok)
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                ForEach(0..<4, id: \.self) { i in
                    RoundedRectangle(cornerRadius: 3).fill(!empty && i < max(score, 1) ? tone : Cl.Colors.border).frame(height: 5)
                }
            }
            if !empty, score < labels.count { ClText(labels[score], Cl.Roles.fieldNote, tone: score >= 3 ? .ok : score == 2 ? .warm : .careful) }
        }
        .animation(.easeOut(duration: 0.2), value: score)
    }
}

/// A resend cooldown: `seconds` ticks down once a second after `restart(60)`.
@MainActor final class Countdown: ObservableObject {
    @Published var seconds: Int
    private var task: Task<Void, Never>?
    init(_ initial: Int = 0) { seconds = initial; if initial > 0 { restart(initial) } }
    func restart(_ s: Int) {
        task?.cancel()
        seconds = s
        task = Task { [weak self] in
            while let self, self.seconds > 0 {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if Task.isCancelled { return }
                self.seconds -= 1
            }
        }
    }
    deinit { task?.cancel() }
}


// ── Automatic code entry (desktop SlottedCodeInput) ───────────────────────────────────────
// iOS: written blind — it has not been built or run.

/// The one standalone `length`-digit run in the text ("123 456" / "123-456" fine); a copied
/// referral link like `…/ref/770F39D6` is NOT a code (desktop's "all digits" rule read it as one).
func digitsCode(_ text: String, length: Int = 6) -> String? {
    guard text.count <= 400 else { return nil }
    let half = length / 2
    guard let re = try? NSRegularExpression(pattern: "(?<![A-Za-z0-9])(\\d{\(length)}|\\d{\(half)}[ -]\\d{\(length - half)})(?![A-Za-z0-9])") else { return nil }
    let ns = text as NSString
    let hits = Set(re.matches(in: text, range: NSRange(location: 0, length: ns.length)).map { ns.substring(with: $0.range).filter(\.isNumber) })
    return hits.count == 1 ? hits.first : nil
}

/// A backup code (`abcd-efgh-ijkl-mnop`, case and dashes/spaces tolerated).
func backupCode(_ text: String) -> String? {
    let t = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    return t.range(of: "^[a-z0-9]{4}([- ]?[a-z0-9]{4}){3}$", options: .regularExpression) != nil ? t : nil
}

/// iOS paste etiquette for codes: when the screen appears and whenever the app becomes active again
/// (the person just copied the code in Mail / their authenticator), ask `detectPatterns` — which
/// never reads the content and never shows the "Allow Paste" prompt — whether the pasteboard
/// probably holds a code. It never READS it: reading would raise the system paste prompt every time
/// (a nag). Instead `onDetected` lets the screen offer the system PasteButton (prompt-free, one tap)
/// and the field's `.oneTimeCode` content type lets iOS offer the code from Mail / Messages above
/// the keyboard. (Android reads its clipboard directly: there it is a notice, not a prompt.)
struct ClipboardCodeWatch: ViewModifier {
    let enabled: Bool
    let onDetected: (Bool) -> Void
    @Environment(\.scenePhase) private var phase
    func body(content: Content) -> some View {
        content
            .onAppear { check() }
            .onChange(of: phase) { p in if p == .active { check() } }
            .onReceive(NotificationCenter.default.publisher(for: UIPasteboard.changedNotification)) { _ in check() }
    }
    private func check() {
        guard enabled, UIPasteboard.general.hasStrings else { onDetected(false); return }
        UIPasteboard.general.detectPatterns(for: [.number]) { result in
            let hit: Bool = { if case let .success(found) = result { return found.contains(.number) }; return false }()
            DispatchQueue.main.async { onDetected(hit) }
        }
    }
}

/// Desktop SlottedCodeInput / Android CodeSlots: six digit slots over one hidden field. Typing,
/// iOS's one-time-code suggestion or a paste fill the slots; the last digit submits. When the
/// pasteboard probably holds a code, a "Paste code" button (system PasteButton — no prompt)
/// appears under the slots. `error` flashes the slots red.
struct CodeSlots: View {
    @Binding var code: String
    var length = 6
    var enabled = true
    var error = false
    let onComplete: (String) -> Void
    @FocusState private var focused: Bool
    @State private var onPasteboard = false
    @State private var pasted = false
    var body: some View {
        VStack(spacing: 8) {
            ZStack {
                HStack(spacing: 6) {
                    ForEach(0..<length, id: \.self) { i in
                        let chars = Array(code)
                        let d: Character? = i < chars.count ? chars[i] : nil
                        let cursor = focused && enabled && i == chars.count
                        RoundedRectangle(cornerRadius: 12)
                            .fill(error ? Cl.Colors.flash.opacity(0.08) : d != nil ? Cl.Colors.lume.opacity(0.07) : Cl.Colors.surface)
                            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(error ? Cl.Colors.flash : d != nil ? Cl.Colors.lume.opacity(0.55) : cursor ? Cl.Colors.lume : Cl.Colors.border, lineWidth: cursor || error ? 2 : 1))
                            .overlay {
                                if let d { ClText(String(d), Cl.Roles.title, tone: error ? .careful : .body) }
                                else if cursor { Rectangle().fill(Cl.Colors.lume).frame(width: 2, height: 22) }
                            }
                            .frame(maxWidth: 46).frame(height: 54)
                    }
                }
                .frame(maxWidth: .infinity)
                .accessibilityHidden(true)
                // The real field, invisible on top: taps, the keyboard, paste and iOS code autofill land on it.
                TextField("", text: Binding(get: { code }, set: { v in
                    let digits = String(v.filter(\.isNumber).prefix(length))
                    let wasPaste = digits.count - code.count > 1
                    code = digits
                    if wasPaste { pasted = true }
                    if digits.count == length { onComplete(digits) }
                }))
                .keyboardType(.numberPad)
                .textContentType(.oneTimeCode)
                .focused($focused)
                .disabled(!enabled)
                .foregroundStyle(.clear).tint(.clear)
                .frame(maxWidth: .infinity, minHeight: 54)
                .accessibilityLabel("\(length)-digit code")
                .accessibilityValue(code.isEmpty ? "empty" : code.map(String.init).joined(separator: " "))
            }
            .contentShape(Rectangle())
            .onTapGesture { focused = true }
            if pasted {
                HStack(spacing: 5) { ClIconView(icon: .copy, size: 12, color: Cl.Colors.lume); ClText("Pasted from clipboard", Cl.Roles.fieldNote, tone: .accent) }
                    .task { try? await Task.sleep(nanoseconds: 2_600_000_000); pasted = false }
            } else if onPasteboard && enabled && code.count < length {
                PasteCodeButton { c in pasted = true; code = c; onComplete(c) }
            }
        }
        .onAppear { DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { focused = true } }
        .modifier(ClipboardCodeWatch(enabled: enabled) { onPasteboard = $0 })
    }
}


/// The prompt-free manual paste: "Paste code" (system PasteButton), filled and submitted.
struct PasteCodeButton: View {
    // "Paste code": the system PasteButton reads the pasteboard only on the person's tap (no prompt).
    var parse: (String) -> String? = { digitsCode($0) }
    let onCode: (String) -> Void
    var body: some View {
        PasteButton(payloadType: String.self) { s in
            if let c = s.first.flatMap(parse) { DispatchQueue.main.async { onCode(c) } }
        }
        .buttonBorderShape(.capsule).tint(Cl.Colors.lume).labelStyle(.titleAndIcon)
    }
}
