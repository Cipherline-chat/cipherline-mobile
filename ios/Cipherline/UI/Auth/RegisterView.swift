import SwiftUI

/// `MM/DD/YYYY` as the person types digits.
func formatDob(_ raw: String) -> String {
    let d = Array(raw.filter(\.isNumber).prefix(8))
    var out = ""
    for (i, c) in d.enumerated() { if i == 2 || i == 4 { out.append("/") }; out.append(c) }
    return out
}

/// `MM/DD/YYYY` → `YYYY-MM-DD`, or nil while incomplete.
func dobIso(_ text: String) -> String? {
    let p = text.split(separator: "/", omittingEmptySubsequences: false)
    guard p.count == 3, p[0].count == 2, p[1].count == 2, p[2].count == 4 else { return nil }
    return "\(p[2])-\(p[0])-\(p[1])"
}

/// A pasted referral link or bare code → the code (8 hex, upper-case), or nil.
func extractReferral(_ input: String) -> String? {
    guard let a = parseAttribution(text: input), a.kind == "ref" else { return nil }
    return a.code
}

struct RegisterView: View {
    let initialReferral: String?
    let onBack: () -> Void
    let onVerify: (String, String?) -> Void
    @State private var switchAsk = false
    @State private var email = ""
    @State private var password = ""
    @State private var confirm = ""
    @State private var mm = ""
    @State private var dd = ""
    @State private var yy = ""
    @State private var tos = false
    @State private var referral = ""
    @State private var referralOpen = false
    @State private var referralValid: Bool?
    @State private var referrer: String?
    @State private var busy = false
    @State private var error: String?
    /// zxcvbn runs off the typing path (it stalled every keystroke, and a secure field then dropped
    /// characters typed in quick succession — measured: 11 chars/s kept only the last one).
    @State private var strength: PasswordStrengthFfi?
    @Environment(\.openURL) private var openURL

    var body: some View {
        let strength = self.strength ?? passwordStrength(password: "", hint: "")
        let dob = mm.isEmpty && dd.isEmpty && yy.isEmpty ? "" : "\(mm)/\(dd)/\(yy)"
        let iso = mm.count == 2 && dd.count == 2 && yy.count == 4 ? "\(yy)-\(mm)-\(dd)" : nil
        let age = iso.map { checkDateOfBirth(dob: $0) }
        let dobError: String? = age == .under13 ? under13Message() : age == .invalid ? "Enter a valid date of birth." : nil
        AuthPage(title: "Create your account", subtitle: "Your messages are end-to-end encrypted. Only you and your people can read them.", onBack: onBack, shake: error, step: (1, 2),
                 bottom: AnyView(VStack(spacing: 6) {
                     AuthNote(text: error, error: true)
                     ClButton("Create account", loading: busy, fullWidth: true) { submit(dob: dob, iso: iso, dobError: dobError) }
                 })) {
            if Attribution.shared.pendingInvite != nil { InfoBanner(text: "You were invited to a server. Once your account is ready, we’ll ask if you’d like to join.") }
            ClInput(text: $email, label: "Email", keyboard: .emailAddress)
            VStack(alignment: .leading, spacing: 8) {
                ClInput(text: $password, label: "Password", secure: true, contentType: .oneTimeCode)
                StrengthBar(score: Int(strength.score), empty: password.isEmpty)
            }
            ClInput(text: $confirm, label: "Confirm password", error: !confirm.isEmpty && confirm != password ? "Passwords do not match." : nil, secure: true, contentType: .oneTimeCode)
            // Android / desktop: three boxes (month, day, year).
            VStack(alignment: .leading, spacing: 6) {
                ClText("Date of birth", Cl.Roles.fieldLabel, tone: dobError != nil ? .careful : .secondary)
                HStack(spacing: 10) {
                    ClInput(text: Binding(get: { mm }, set: { mm = String($0.filter(\.isNumber).prefix(2)); error = nil}), placeholder: "MM", keyboard: .numberPad).frame(minWidth: 0, maxWidth: .infinity)
                    ClInput(text: Binding(get: { dd }, set: { dd = String($0.filter(\.isNumber).prefix(2)); error = nil}), placeholder: "DD", keyboard: .numberPad).frame(minWidth: 0, maxWidth: .infinity)
                    ClInput(text: Binding(get: { yy }, set: { yy = String($0.filter(\.isNumber).prefix(4)); error = nil }), placeholder: "YYYY", keyboard: .numberPad).frame(minWidth: 0, maxWidth: .infinity)
                }
                ClText(dobError ?? "You must be 13 or older. We only use this to check your age; it is not stored.", Cl.Roles.fieldNote, tone: dobError != nil ? .careful : .tertiary)
            }
            if !referralOpen {
                ClButton("Have a referral code? +7 free days", variant: .link, size: .sm) { referralOpen = true }
            } else if referralValid == true, let referrer {
                ReferralAppliedCard(referrerTag: referrer, onRemove: { Attribution.shared.clearReferral(); referral = ""; referralOpen = false })
            } else {
                ClInput(text: $referral, label: "Referral code", placeholder: "Referral code or link",
                        error: referralValid == false ? "That referral code isn’t valid." : nil,
                        note: referralValid == true ? (referrer.map { "Invited by \($0). You’ll both get 7 free days." } ?? "Code accepted. +7 free days.") : nil, plain: true)
                ClButton("Remove referral code", variant: .link, size: .sm) { referral = ""; referralOpen = false }
            }
            ClCheckbox(checked: $tos, label: "I accept the Terms of Service and Privacy Policy")
            HStack(spacing: 8) {
                ClButton("Terms", variant: .ghost, size: .sm) { openURL(URL(string: "https://cipherline.chat/terms")!) }
                ClButton("Privacy Policy", variant: .ghost, size: .sm) { openURL(URL(string: "https://cipherline.chat/privacy")!) }
            }
        }
        .task(id: password + "\u{1}" + email) {
            let pw = password, hint = String(email.split(separator: "@").first ?? "")
            self.strength = await Task.detached { passwordStrength(password: pw, hint: hint) }.value
        }
        .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
            Task {
                do { try await wipePreviousAccount(); startSignUp(referral.isEmpty ? nil : extractReferral(referral)) }
                catch { self.error = errorText(error) }
            }
        }, onCancel: {})
        .onAppear { if let r = initialReferral { referral = r; referralOpen = true } }
        // Live referral check, debounced (desktop: resolve-referral); the task restarts on every edit.
        .task(id: referral) {
            referralValid = nil; referrer = nil
            if referral.isEmpty { return }
            guard let code = extractReferral(referral) else { referralValid = false; return }
            try? await Task.sleep(nanoseconds: 450_000_000)
            if Task.isCancelled { return }
            if let r = try? await Core.shared.engine.resolveReferral(code: code) {
                referralValid = r.valid; referrer = r.referrer
                // Carried across restarts until signup uses it.
                if r.valid { Attribution.shared.setReferral(code) }
            }
        }
    }

    private func submit(dob: String, iso: String?, dobError: String?) {
        let strength = passwordStrength(password: password, hint: String(email.split(separator: "@").first ?? ""))
        let code = referral.isEmpty ? nil : extractReferral(referral)
        if email.isEmpty || password.isEmpty || confirm.isEmpty || dob.isEmpty { error = "Please fill in all fields." }
        else if !tos { error = "Please accept the Terms of Service to continue." }
        else if password != confirm { error = "Passwords do not match." }
        else if !referral.isEmpty && referralValid == false { error = "That referral code isn’t valid — remove it or fix it to continue." }
        else if !referral.isEmpty && referralValid == nil { error = "Still checking your referral code — wait a moment and try again." }
        else if iso == nil { error = "Enter a valid date of birth." }
        else if let dobError { error = dobError }
        else if !strength.acceptable { error = strength.message }
        else {
            error = nil
            // A new account is always a different one: if this phone still holds another account's data, ask first.
            if Core.shared.engine.previousAccount() != nil { switchAsk = true } else { startSignUp(code) }
        }
    }

    private func startSignUp(_ code: String?) {
        guard let iso = dobIso("\(mm)/\(dd)/\(yy)") else { error = "Enter a valid date of birth."; return }
        busy = true
        Task {
            do { let sent = try await Core.shared.engine.signUpStart(email: email, password: password, dateOfBirth: iso, turnstileToken: nil); onVerify(sent, code) }
            catch { self.error = errorText(error) }
            busy = false
        }
    }
}
