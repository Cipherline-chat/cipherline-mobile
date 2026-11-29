import AuthenticationServices
import Foundation
import UIKit

/// The platform side of a WebAuthn ceremony (docs/handoff/near-core-3.md §1): the core hands over the server's options JSON and takes the
/// response JSON back; the key never leaves the platform. AuthenticationServices takes fields, not JSON, so the options are parsed
/// (`parseCreateOptions` / `parseGetOptions`, unit-tested) and the credential is reassembled into WebAuthn's JSON shape.
///
/// Relying party `cipherline.chat`: iOS lets the app use it only with the Associated Domains entitlement `webcredentials:cipherline.chat`
/// AND the website listing this app under `webcredentials` in /.well-known/apple-app-site-association (owner steps, docs/handoff/near-ios.md).
/// Until both exist the system refuses the request (ASAuthorizationError.failed / .notHandled): the screens say `passkey_unsupported`.
enum PasskeyPlatformError: Error, Equatable {
    /// The person closed the sheet (ASAuthorizationError.canceled).
    case cancelled
    /// The system cannot run passkeys for this app (no associated domain, no passcode, unsupported).
    case unsupported
    /// The options did not parse, or the system failed for another reason.
    case failed(String)

    /// The code the screens map to a sentence (`recoveryErrorText` / `passkeyErrorText`).
    var code: String {
        switch self {
        case .cancelled: return "passkey_cancelled"
        case .unsupported: return "passkey_unsupported"
        case .failed: return "passkey_response_invalid"
        }
    }
}

@MainActor
final class PasskeyPlatform: NSObject, ASAuthorizationControllerDelegate, ASAuthorizationControllerPresentationContextProviding {
    static let shared = PasskeyPlatform()
    private var continuation: CheckedContinuation<String, Error>?
    private var controller: ASAuthorizationController?

    /// Registration (Settings › Add a passkey). Returns `RegistrationResponseJSON`.
    func create(optionsJson: String) async throws -> String {
        guard let o = parseCreateOptions(optionsJson) else { throw PasskeyPlatformError.failed("options") }
        let p = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: o.rpId)
        let r = p.createCredentialRegistrationRequest(challenge: o.challenge, name: o.userName, userID: o.userId)
        r.userVerificationPreference = .required
        if #available(iOS 17.4, *) {
            r.excludedCredentials = o.exclude.map { ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: $0) }
        }
        return try await run(r)
    }

    /// Sign-in (recovery by passkey). Returns `AuthenticationResponseJSON`.
    func assert(optionsJson: String) async throws -> String {
        guard let o = parseGetOptions(optionsJson) else { throw PasskeyPlatformError.failed("options") }
        let p = ASAuthorizationPlatformPublicKeyCredentialProvider(relyingPartyIdentifier: o.rpId)
        let r = p.createCredentialAssertionRequest(challenge: o.challenge)
        r.userVerificationPreference = .required
        if !o.allow.isEmpty { r.allowedCredentials = o.allow.map { ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: $0) } }
        return try await run(r)
    }

    private func run(_ request: ASAuthorizationRequest) async throws -> String {
        // One ceremony at a time: a second one supersedes the first (the core does the same with its open ceremony).
        if let c = continuation { continuation = nil; c.resume(throwing: PasskeyPlatformError.cancelled) }
        controller?.cancel()
        return try await withCheckedThrowingContinuation { c in
            continuation = c
            let ctl = ASAuthorizationController(authorizationRequests: [request])
            ctl.delegate = self
            ctl.presentationContextProvider = self
            controller = ctl
            ctl.performRequests()
        }
    }

    func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.flatMap(\.windows).first { $0.isKeyWindow } ?? scenes.first?.windows.first ?? ASPresentationAnchor()
    }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization) {
        let out: Result<String, Error>
        if let r = authorization.credential as? ASAuthorizationPlatformPublicKeyCredentialRegistration, let att = r.rawAttestationObject {
            out = .success(registrationResponseJSON(credentialId: r.credentialID, clientDataJSON: r.rawClientDataJSON, attestationObject: att))
        } else if let a = authorization.credential as? ASAuthorizationPlatformPublicKeyCredentialAssertion {
            out = .success(assertionResponseJSON(credentialId: a.credentialID, clientDataJSON: a.rawClientDataJSON, authenticatorData: a.rawAuthenticatorData,
                                                 signature: a.signature, userHandle: a.userID))
        } else {
            out = .failure(PasskeyPlatformError.failed("credential"))
        }
        finish(out)
    }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: Error) {
        let e: PasskeyPlatformError
        if let a = error as? ASAuthorizationError {
            switch a.code {
            case .canceled: e = .cancelled
            case .notHandled, .notInteractive, .failed, .invalidResponse: e = .unsupported   // no associated domain / no passcode: the system says "failed"
            default: e = .failed("\(a.code.rawValue)")
            }
        } else { e = .failed((error as NSError).domain) }
        NSLog("CL_PASSKEY ceremony error %@", String(describing: error))
        finish(.failure(e))
    }

    private func finish(_ r: Result<String, Error>) {
        controller = nil
        guard let c = continuation else { return }
        continuation = nil
        c.resume(with: r)
    }
}

/// `AuthErrorFfi` -> its stable code (`network` for nothing-reached-a-verdict, `internal` for a bug-class failure).
func authCode(_ error: Error) -> String {
    if let e = error as? AuthErrorFfi {
        switch e {
        case let .Refused(code, _, _): return code
        case .Network: return "network"
        case .Internal: return "internal"
        }
    }
    if let p = error as? PasskeyPlatformError { return p.code }
    return "internal"
}

/// The server-given wait for a refusal that carries one.
func authRetryAfter(_ error: Error) -> UInt64? {
    if let e = error as? AuthErrorFfi, case let .Refused(_, _, r) = e { return r }
    return nil
}
