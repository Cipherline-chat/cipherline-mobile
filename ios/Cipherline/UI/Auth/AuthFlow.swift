import SwiftUI

/// Everything shown while signed out: sign-in (+2FA), registration + email verification, and the
/// forgot-password chain. `notice` = why the last session ended.
struct AuthFlowView: View {
    let notice: String?
    let onSignedIn: () -> Void

    private enum Step: Equatable {
        case login, register, qr
        /// Today's password sign-in (flag on: only when a session ended with a notice, so the notice is seen).
        case password
        /// Flag on: "No other device? Use recovery" (flow H: passkey, or password + authenticator with the 24 h wait).
        case recovery
        case verify(email: String, referral: String?)
        case forgot
        case resetCode(email: String)
        case resetTwoFactor(token: String)
        case newPassword(token: String)
    }
    @State private var step = Step.login
    @State private var loginInfo: String?
    @State private var forgotEmail = ""

    init(notice: String?, onSignedIn: @escaping () -> Void) {
        self.notice = notice
        self.onSignedIn = onSignedIn
        _loginInfo = State(initialValue: notice)
        // A referral carried in from a link opens the sign-up form straight away (desktop AuthScreen).
        // A session that ended with a notice shows today's sign-in so the notice is seen (flag on: the proximity first screen has none).
        _step = State(initialValue: notice == nil && Attribution.shared.pendingReferral != nil ? .register : (Near.enabled && notice != nil ? .password : .login))
    }

    var body: some View {
        switch step {
        case .login where Near.enabled:
            NearNewDeviceFlow(onCreate: { loginInfo = nil; step = .register }, onRecovery: { loginInfo = nil; step = .recovery }, onSignedIn: onSignedIn)
        case .recovery:
            RecoveryFlowView(onBack: { step = .login }, onForgot: { step = .forgot }, onSignedIn: onSignedIn)
        case .password:
            SignInView(notice: loginInfo, onRegister: { loginInfo = nil; step = .register }, onForgot: { loginInfo = nil; step = .forgot },
                       onVerifyEmail: { step = .verify(email: $0, referral: nil) }, onSignedIn: onSignedIn, onQr: { loginInfo = nil; step = .login })
        case .login:
            SignInView(notice: loginInfo, onRegister: { loginInfo = nil; step = .register }, onForgot: { loginInfo = nil; step = .forgot },
                       onVerifyEmail: { step = .verify(email: $0, referral: nil) }, onSignedIn: onSignedIn, onQr: { step = .qr })
        case .qr:
            QrSignInView(onBack: { step = .login }, onSignedIn: onSignedIn)
        case .register:
            RegisterView(initialReferral: Attribution.shared.pendingReferral, onBack: { step = .login }, onVerify: { step = .verify(email: $0, referral: $1) })
        case let .verify(email, referral):
            VerifyEmailView(email: email, referral: referral, onStartOver: { step = .register }, onDone: onSignedIn)
        case .forgot:
            ForgotView(initialEmail: forgotEmail, onBack: { step = .login }, onSent: { forgotEmail = $0; step = .resetCode(email: $0) })
        case let .resetCode(email):
            ResetCodeView(email: email, onBack: { step = .forgot }, onVerified: { token, twoFa in step = twoFa ? .resetTwoFactor(token: token) : .newPassword(token: token) })
        case let .resetTwoFactor(token):
            ResetTwoFactorView(token: token, onBack: { step = .forgot }, onVerified: { step = .newPassword(token: $0) })
        case let .newPassword(token):
            NewPasswordView(token: token, onBack: { step = .forgot }, onDone: { loginInfo = "Password reset. Please sign in with your new password."; step = .login })
        }
    }
}

/// Why a session ended, in desktop's words — nil for a deliberate sign-out.
func sessionEndedNotice(_ reason: String?) -> String? {
    guard let reason, reason != "Signed out." else { return nil }
    if reason == "Your account was deleted." || reason == "This device was signed out." { return reason }
    return "Your session has ended. Please sign in again."
}
