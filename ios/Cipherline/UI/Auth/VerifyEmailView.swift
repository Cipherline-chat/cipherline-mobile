import SwiftUI

/// The 6-digit code from the verification email → the account is created and this device registered.
struct VerifyEmailView: View {
    let email: String
    let referral: String?
    let onStartOver: () -> Void
    let onDone: () -> Void
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @State private var switchAsk = false
    @State private var info: String? = "Check your email for a 6-digit code."
    @StateObject private var cooldown = Countdown(60)

    var body: some View {
        AuthPage(title: "Verify your email", subtitle: "We sent a 6-digit code to \(email).", onBack: onStartOver, shake: error, icon: .send, step: (2, 2)) {
            AuthNote(text: info)
            AuthNote(text: error, error: true)
            CodeSlots(code: $code, enabled: !busy, error: error != nil) { _ in submit() }
            ClButton(busy ? "Verifying…" : "Verify and continue", enabled: code.count == 6, loading: busy, fullWidth: true) { submit() }
            ClButton(cooldown.seconds > 0 ? "Resend in \(cooldown.seconds)s" : "Resend code", variant: .ghost, enabled: cooldown.seconds == 0, fullWidth: true) {
                Task {
                    do { try await Core.shared.engine.resendVerificationEmail(email: email); info = "Code re-sent. Check your inbox."; error = nil; cooldown.restart(60) }
                    catch { self.info = nil; self.error = errorText(error) }
                }
            }
            ClButton("← Wrong email? Start over", variant: .link, action: onStartOver)
        }
        .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
            busy = true
            Task {
                do { _ = try await confirmAccountSwitch(); Core.shared.engine.dismissBackupOffer(); onDone() }
                catch { self.error = errorText(error) }
                busy = false
            }
        }, onCancel: { code = ""; Task { await Core.shared.engine.cancelAccountSwitch() } })
        .onChange(of: code) { v in if !v.isEmpty { error = nil } }
    }

    private func submit() {
        guard !busy else { return }
        guard code.count == 6 else { error = "Enter the 6-digit code from your email."; return }
        busy = true; error = nil; info = nil
        Task {
            do {
                _ = try await Core.shared.engine.signUpFinish(email: email, code: code, referralCode: referral)
                Core.shared.engine.dismissBackupOffer() // UT-N: a brand-new account has nothing to restore
                onDone()
            }
            catch {
                // Reached from an unverified sign-in to a different account: ask before wiping.
                if isAccountSwitch(error) { switchAsk = true; busy = false; return }
                self.error = errorText(error); try? await Task.sleep(nanoseconds: 450_000_000); code = ""
            }
            busy = false
        }
    }
}
