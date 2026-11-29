import SwiftUI

/// Email or username + password, then the 2FA step. `notice` = why the session ended / password reset.
struct SignInView: View {
    let notice: String?
    let onRegister: () -> Void
    let onForgot: () -> Void
    let onVerifyEmail: (String) -> Void
    let onSignedIn: () -> Void
    var onQr: (() -> Void)? = nil
    @State private var identifier = ""
    @State private var password = ""
    @State private var pending: (method: String, token: String)?
    @State private var busy = false
    @State private var error: String?
    @State private var switchAsk = false

    var body: some View {
        if let p = pending {
            TwoFactorStep(method: p.method, token: p.token, onCancel: { pending = nil; error = nil }, onSignedIn: onSignedIn)
        } else {
            AuthPage(title: "Welcome back", subtitle: "Sign in to your Cipherline account.", shake: error) {
                AuthNote(text: notice, warn: !(notice ?? "").hasPrefix("Password reset"))
                ClInput(text: $identifier, label: "Email or username", keyboard: .emailAddress)
                ClInput(text: $password, label: "Password", error: error, secure: true)
                ClButton("Sign in", loading: busy, fullWidth: true) {
                    if identifier.trimmingCharacters(in: .whitespaces).isEmpty || password.isEmpty { error = "Please fill in all fields."; return }
                    busy = true; error = nil
                    Task {
                        do {
                            switch try await Core.shared.engine.signIn(identifier: identifier.trimmingCharacters(in: .whitespaces), password: password) {
                            case .signedIn: onSignedIn()
                            case let .twoFactorRequired(method, pendingToken): pending = (method, pendingToken)
                            case let .verificationRequired(email): onVerifyEmail(email)
                            }
                        } catch {
                            if isAccountSwitch(error) { switchAsk = true } else { self.error = errorText(error) }
                        }
                        busy = false
                    }
                }
                ClButton("Forgot your password?", variant: .link, action: onForgot)
                VStack(alignment: .leading, spacing: 2) {
                    ClText("New to Cipherline?", Cl.Roles.bodySm, tone: .secondary)
                    ClButton("Create an account", variant: .ghost, fullWidth: true, action: onRegister)
                    // Device trust lane: sign in with a QR code from a device that is already signed in.
                    if let onQr { ClButton("Sign in with a QR code", variant: .ghost, fullWidth: true, action: onQr) }
                }
            }
            .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
                Task {
                    do {
                        switch try await confirmAccountSwitch() {
                        case .signedIn: onSignedIn()
                        case let .twoFactorRequired(method, pendingToken): pending = (method, pendingToken)
                        case let .verificationRequired(email): onVerifyEmail(email)
                        }
                    } catch { self.error = errorText(error) }
                }
            }, onCancel: { Task { await Core.shared.engine.cancelAccountSwitch() } })
        }
    }
}

/// 2FA after a correct password: email or authenticator code, or a backup code (explicit toggle).
private struct TwoFactorStep: View {
    let method: String
    let token: String
    let onCancel: () -> Void
    let onSignedIn: () -> Void
    @State private var code = ""
    @State private var backup = false
    @State private var busy = false
    @State private var error: String?
    @State private var info: String?
    @State private var switchAsk = false
    @StateObject private var cooldown = Countdown(60)

    var body: some View {
        AuthPage(title: "Two-step verification",
                 subtitle: backup ? "Enter one of your 16-character backup codes." : method == "email" ? "We emailed you a 6-digit code." : "Enter the 6-digit code from your authenticator app.",
                 onBack: onCancel, icon: .shieldCheck) {
            AuthNote(text: info)
            if backup {
                ClInput(text: Binding(get: { code }, set: { v in code = String(v.filter { $0.isLetter || $0.isNumber || $0 == "-" }.prefix(19)); error = nil }),
                        label: "Backup code", error: error, keyboard: .asciiCapable, plain: true)
                PasteCodeButton(parse: { backupCode($0) }) { code = $0; submit() }
            } else {
                AuthNote(text: error, error: true)
                CodeSlots(code: $code, enabled: !busy, error: error != nil) { _ in submit() }
            }
            ClButton("Verify", enabled: !code.isEmpty, loading: busy, fullWidth: true) { submit() }
            if method == "email" && !backup {
                ClButton(cooldown.seconds > 0 ? "Send a new code (\(cooldown.seconds)s)" : "Send a new code", variant: .link) {
                    guard cooldown.seconds == 0 else { return }
                    Task {
                        do { try await Core.shared.engine.resendTwoFactorEmail(pendingToken: token); info = "Code re-sent. Check your inbox."; error = nil; cooldown.restart(60) }
                        catch { self.error = errorText(error) }
                    }
                }
            }
            if method != "email" { ClButton(backup ? "Use my authenticator code" : "Use a backup code", variant: .link) { backup.toggle(); code = ""; error = nil } }
            ClButton("Cancel", variant: .ghost, fullWidth: true, action: onCancel)
        }
        .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
            Task {
                do { _ = try await confirmAccountSwitch(); onSignedIn() }
                catch { self.error = errorText(error) }
            }
        }, onCancel: { code = ""; Task { await Core.shared.engine.cancelAccountSwitch() } })
        .onChange(of: code) { v in if !v.isEmpty { error = nil } }
    }

    private func submit() {
        guard !busy else { return }
        guard code.count >= 6 else { error = "Enter your code."; return }
        busy = true; error = nil; info = nil
        Task {
            do { try await Core.shared.engine.completeTwoFactor(pendingToken: token, code: code, isBackupCode: backup); onSignedIn() }
            catch {
                // Only reached when the pending token could not name the account up front.
                if isAccountSwitch(error) { switchAsk = true; busy = false; return }
                self.error = errorText(error)
                try? await Task.sleep(nanoseconds: 450_000_000); code = ""
            }
            busy = false
        }
    }
}
