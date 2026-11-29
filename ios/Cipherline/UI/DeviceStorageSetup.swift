import SwiftUI

/// Desktop `DeviceStorageSetupModal`: first-run "Set up storage on this device" (twin of android
/// ui/DeviceStorageSetup.kt; notif-settings lane — written without a Mac, not built). Retention is per
/// device and never travels in a backup or sync, so a device the account has never used must ask once.
/// Keyed off state (core `device_setup.rs`), not a sign-in path; an install that already chose a window is
/// adopted silently. Cannot be dismissed.
/// True while the first-run storage question is up (or not yet checked), so other first-run sheets wait.
final class DeviceSetupGate: ObservableObject {
    static let shared = DeviceSetupGate()
    @Published var pending = true
}

struct DeviceStorageSetupModifier: ViewModifier {
    @State private var needed = false
    @ObservedObject private var onboarding = OnboardingGate.shared
    /// A new account's onboarding asks the same question (its Storage step) — never both at once.
    private func check() {
        let e = Core.shared.engine
        guard e.isSignedIn() else { return }
        #if DEBUG
        if DevHooks.env["CL_DEV_SKIP_STORAGE"] != nil { needed = false; DeviceSetupGate.shared.pending = false; return } // DEV only: unattended simulator runs
        #endif
        // Decided before first render: nothing is evaluated (and `deviceSetupNeeded`, which adopts, is not even called)
        // until onboarding has resolved and is not up — core `standalone_prompt_may_ask`. Never "show, then dismiss".
        // `pending` stays true meanwhile, so FirstRunPlan keeps the later first-run surfaces waiting.
        guard standaloneStoragePromptMayAsk(onboardingResolved: onboarding.resolved, onboardingActive: onboarding.active) else { needed = false; return }
        needed = e.deviceSetupNeeded()
        DeviceSetupGate.shared.pending = needed
    }
    func body(content: Content) -> some View {
        content
            // Once signed in (also after an in-app sign-in, not just at launch): ask if this device has not chosen.
            .task {
                // Signed in AND approved: a device waiting for approval / a recovery wait holds tokens while it is still on the sign-in screens.
                while !Task.isCancelled && !(Core.shared.engine.isSignedIn() && !Core.shared.engine.deviceAwaitsApproval()) { try? await Task.sleep(nanoseconds: 500_000_000) }
                check()
            }
            .onChange(of: onboarding.active) { _ in check() }
            .onChange(of: onboarding.resolved) { _ in check() }
            .fullScreenCover(isPresented: $needed) { DeviceStorageSetupView { needed = false; DeviceSetupGate.shared.pending = false }.interactiveDismissDisabled().clClearCover() }
    }
}

private struct DeviceStorageSetupView: View {
    var done: () -> Void
    private let recommended = recommendedDeviceSetup()
    @State private var chosen: [String: (String, String)] = [:]
    @State private var saving: String?
    @State private var error: String?
    private let labels = ["dm": "Direct messages", "group": "Group chats", "server": "Servers"]

    private func submit(_ how: String) {
        guard saving == nil else { return }
        saving = how; error = nil
        let choices = how == "recommended" ? recommended : recommended.map { SetupChoiceFfi(chatType: $0.chatType, messages: chosen[$0.chatType]?.0 ?? $0.messages, attachments: chosen[$0.chatType]?.1 ?? $0.attachments) }
        do { try Core.shared.engine.saveDeviceSetup(choices: choices, how: how); done() }
        catch { self.error = "Couldn’t save your storage settings. Try again."; saving = nil }
    }

    var body: some View {
        // Android / desktop: a card over the dimmed app, not a page.
        ZStack {
            Cl.Colors.scrim.ignoresSafeArea()
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ClText("Set up storage on this device", Cl.Roles.modalTitle)
                    ClText("Your messages live on your devices, never on our servers. Choose how long this phone keeps them.", Cl.Roles.body, tone: .secondary)
                    ForEach(recommended, id: \.chatType) { r in
                        let m = chosen[r.chatType]?.0 ?? r.messages, a = chosen[r.chatType]?.1 ?? r.attachments
                        VStack(alignment: .leading, spacing: 2) {
                            ClText(labels[r.chatType] ?? r.chatType, Cl.Roles.bodyStrong)
                            AdaptivePair {   // usertest3: stacks when narrow (Android AdaptivePair twin)
                                VStack(alignment: .leading, spacing: 0) { SubLabel(text: "Messages"); ClSelect(value: m, onChange: { chosen[r.chatType] = ($0, a) }, options: retentionOptions(attachment: false), label: "\(labels[r.chatType] ?? "") messages", fill: true) }
                                VStack(alignment: .leading, spacing: 0) { SubLabel(text: "Attachments"); ClSelect(value: a, onChange: { chosen[r.chatType] = (m, $0) }, options: retentionOptions(attachment: true), label: "\(labels[r.chatType] ?? "") attachments", fill: true) }
                            }
                        }
                    }
                    ClText("This phone only: not synced to your other devices, not in backups. Change it any time in Settings → Storage — a backup can be restored from there too.", Cl.Roles.caption, tone: .tertiary)
                    if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
                    ClButton(saving == "chosen" ? "Saving…" : "Save", enabled: saving == nil, loading: saving == "chosen", fullWidth: true) { submit("chosen") }
                    ClButton("Use recommended", variant: .ghost, enabled: saving == nil, loading: saving == "recommended", fullWidth: true) { submit("recommended") }
                }
                .padding(24)
                .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: Cl.Radii.xl))
                .overlay(RoundedRectangle(cornerRadius: Cl.Radii.xl).stroke(Cl.Colors.border, lineWidth: 1))
                .padding(20)
                .frame(minHeight: UIScreen.main.bounds.height - 120)
            }
        }
    }
}

extension View {
    /// A full-screen cover that shows the app beneath (a dimmed card modal); plain abyss before iOS 16.4.
    @ViewBuilder func clClearCover() -> some View {
        if #available(iOS 16.4, *) { self.presentationBackground(.clear) } else { self.background(Cl.Colors.abyss.ignoresSafeArea()) }
    }
}
