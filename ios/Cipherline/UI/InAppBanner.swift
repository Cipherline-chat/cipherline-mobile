import SwiftUI
import AudioToolbox

/// The in-app "new message" banner (conv-state N51/N19). A message for ANOTHER chat (or a friend request) that arrives
/// while the app is open is not a system notification (the core says `inApp`, never for the open chat): it slides down from
/// the top, names the chat and, per the Message preview setting, the sender and text. Tap opens it; swipe up or 5 s dismisses.
/// The sound follows Notification sounds. WRITTEN BLIND (no Mac build host).
@MainActor
final class InAppBanner: ObservableObject {
    static let shared = InAppBanner()
    struct Item: Equatable { let key: String; let title: String; let body: String; let openId: String?; let seq: Int }
    @Published var current: Item?
    private var seq = 0

    func show(key: String, title: String, body: String, openId: String?) { seq += 1; current = Item(key: key, title: title, body: body, openId: openId, seq: seq) }
    /// The chat was read (here or elsewhere) or opened: its banner goes.
    func clear(_ key: String) { if current?.key == key { current = nil } }
    func playSound() { AudioServicesPlaySystemSound(1007) }
}

struct InAppBannerHost: View {
    @ObservedObject private var banner = InAppBanner.shared
    @ObservedObject private var push = Push.shared
    @ClReduceMotion private var reduce
    @ObservedObject private var a11y = A11yStore.shared
    private var sticky: Bool { a11y.noticeMs(5_000) == 0 }

    var body: some View {
        VStack {
            if let s = banner.current {
                VStack(alignment: .leading, spacing: 2) {
                    ClText(s.title, Cl.Roles.rowTitle).lineLimit(1)
                    if !s.body.isEmpty { ClText(s.body, Cl.Roles.rowSub).lineLimit(2) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, 16).padding(.trailing, sticky ? 48 : 16).padding(.vertical, 10)
                .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16))
                // "Until I close them": a visible close as well as the swipe.
                .overlay(alignment: .trailing) { if sticky { ClIconButton(icon: .close, label: "Dismiss") { banner.current = nil }.padding(.trailing, 2) } }
                .padding(.horizontal, 12)
                .transition(reduce ? .opacity : .move(edge: .top).combined(with: .opacity))
                .onTapGesture { banner.current = nil; if s.openId != nil { push.openRequest = s.openId } }
                .gesture(DragGesture(minimumDistance: 8).onEnded { if $0.translation.height < -8 { banner.current = nil } })
                .accessibilityElement(children: .combine)
                .accessibilityLabel(s.openId == nil ? "\(s.title). \(s.body)" : s.openId == Push.openFriends ? "\(s.title). \(s.body). Tap to open Friends." : "New message from \(s.title). \(s.body). Tap to open.")
                .accessibilityAddTraits(s.openId == nil ? [] : .isButton)
                // "Until I close them": the swipe has a VoiceOver twin.
                .accessibilityAction(named: "Dismiss") { banner.current = nil }
                .task(id: s.seq) {
                    // VoiceOver hears it whatever the duration (iOS has no "time to take action" setting to honour).
                    UIAccessibility.post(notification: .announcement, argument: "\(s.title). \(s.body)")
                    // Settings → Accessibility → Pop-up duration (desktop toastDuration): Normal 5 s, Long twice, sticky = until closed.
                    let ms = A11yStore.shared.noticeMs(5_000)
                    guard ms > 0 else { return }
                    try? await Task.sleep(nanoseconds: ms * 1_000_000)
                    if banner.current?.seq == s.seq { banner.current = nil }
                }
            }
            Spacer()
        }
        .padding(.top, 8)
        .animation(reduce ? nil : .easeOut(duration: 0.22), value: banner.current)
        .allowsHitTesting(banner.current != nil)
    }
}
