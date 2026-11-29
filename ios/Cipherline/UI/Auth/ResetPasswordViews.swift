import SwiftUI

/// Step 0: the email. Always answers "if that email is on file…" (the server never says).
struct ForgotView: View {
    let initialEmail: String
    let onBack: () -> Void
    let onSent: (String) -> Void
    @State private var email = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        AuthPage(title: "Reset password", subtitle: "Enter your email and we’ll send a 6-digit reset code.", onBack: onBack, icon: .key, step: (1, 3)) {
            ClInput(text: $email, label: "Email", error: error, keyboard: .emailAddress)
            ClButton("Send reset code", loading: busy, fullWidth: true) {
                if email.trimmingCharacters(in: .whitespaces).isEmpty { error = "Enter your email."; return }
                busy = true
                Task {
                    do { try await Core.shared.engine.forgotPassword(email: email.trimmingCharacters(in: .whitespaces), turnstileToken: nil); onSent(email.trimmingCharacters(in: .whitespaces).lowercased()) }
                    catch { self.error = errorText(error) }
                    busy = false
                }
            }
        }
        .onAppear { if email.isEmpty { email = initialEmail } }
    }
}

/// Step 1: the emailed code.
struct ResetCodeView: View {
    let email: String
    let onBack: () -> Void
    let onVerified: (String, Bool) -> Void
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @State private var info: String? = "If that email is on file, a reset code has been sent."
    @StateObject private var cooldown = Countdown(60)

    var body: some View {
        AuthPage(title: "Check your email", subtitle: "Enter the 6-digit code we sent to \(email).", onBack: onBack, shake: error, icon: .send, step: (2, 3)) {
            AuthNote(text: info)
            AuthNote(text: error, error: true)
            CodeSlots(code: $code, enabled: !busy, error: error != nil) { _ in submit() }
            ClButton("Continue", enabled: code.count == 6, loading: busy, fullWidth: true) { submit() }
            ClButton(cooldown.seconds > 0 ? "Resend code (\(cooldown.seconds)s)" : "Resend code", variant: .link) {
                guard cooldown.seconds == 0 else { return }
                Task {
                    do { try await Core.shared.engine.forgotPassword(email: email, turnstileToken: nil); info = "Code re-sent. Check your inbox."; error = nil; cooldown.restart(60) }
                    catch { self.error = errorText(error) }
                }
            }
        }
        .onChange(of: code) { v in if !v.isEmpty { error = nil } }
    }

    private func submit() {
        guard !busy else { return }
        guard code.count == 6 else { error = "Enter the 6-digit code from your email."; return }
        busy = true; error = nil; info = nil
        Task {
            do { let r = try await Core.shared.engine.verifyResetCode(email: email, code: code); onVerified(r.resetToken, r.requiresTwoFactor) }
            catch { self.error = errorText(error); try? await Task.sleep(nanoseconds: 450_000_000); code = "" }
            busy = false
        }
    }
}

/// Step 1.5 (authenticator accounts only): authenticator or backup code.
struct ResetTwoFactorView: View {
    let token: String
    let onBack: () -> Void
    let onVerified: (String) -> Void
    @State private var code = ""
    @State private var backup = false
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        AuthPage(title: "Two-factor verification", subtitle: backup ? "Enter one of your backup codes." : "Enter the 6-digit code from your authenticator app.", onBack: onBack, shake: error, icon: .shieldCheck, step: (3, 3)) {
            if backup {
                ClInput(text: Binding(get: { code }, set: { v in code = String(v.filter { $0.isLetter || $0.isNumber || $0 == "-" }.prefix(19)); error = nil }),
                        label: "Backup code", error: error, keyboard: .asciiCapable, plain: true)
                PasteCodeButton(parse: { backupCode($0) }) { code = $0 }
            } else {
                AuthNote(text: error, error: true)
                CodeSlots(code: $code, enabled: !busy, error: error != nil) { _ in }
            }
            ClButton("Continue", loading: busy, fullWidth: true) {
                let ready = backup ? code.trimmingCharacters(in: .whitespaces).count >= 6 : code.count == 6
                if !ready { error = backup ? "Enter your backup code." : "Enter the 6-digit code from your authenticator app."; return }
                busy = true
                Task {
                    do { onVerified(try await Core.shared.engine.verifyResetTwoFactor(resetToken: token, code: code, isBackupCode: backup)) }
                    catch { self.error = errorText(error) }
                    busy = false
                }
            }
            ClButton(backup ? "Use my authenticator code" : "Use a backup code", variant: .link) { backup.toggle(); code = ""; error = nil }
        }
    }
}

/// Step 2: the new password.
struct NewPasswordView: View {
    let token: String
    let onBack: () -> Void
    let onDone: () -> Void
    @State private var pw = ""
    @State private var confirm = ""
    @State private var others = true
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        let strength = passwordStrength(password: pw, hint: "")
        AuthPage(title: "New password", onBack: onBack, shake: error, icon: .lock) {
            VStack(alignment: .leading, spacing: 8) {
                ClInput(text: $pw, label: "New password", secure: true)
                StrengthBar(score: Int(strength.score), empty: pw.isEmpty)
            }
            ClInput(text: $confirm, label: "Confirm new password", error: !confirm.isEmpty && confirm != pw ? "Passwords do not match." : nil, secure: true)
            ClCheckbox(checked: $others, label: "Sign out all my other devices")
            AuthNote(text: error, error: true)
            ClButton("Reset password", loading: busy, fullWidth: true) {
                if pw.count < 8 { error = "New password is too short." }
                else if !strength.acceptable { error = "New password is too weak." }
                else if pw != confirm { error = "Passwords do not match." }
                else {
                    error = nil; busy = true
                    Task {
                        do { try await Core.shared.engine.resetPassword(resetToken: token, newPassword: pw, signOutOtherDevices: others); onDone() }
                        catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
        }
    }
}
