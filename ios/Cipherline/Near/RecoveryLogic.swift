import Foundation

// Pure decisions for passkeys (flow G), recovery (flow H), the recovery alerts and the permission pop-up. Foundation only: compiled into
// CipherlineLogicTests with NearStrings + NearStringsGH, so every code -> sentence and state -> screen rule is unit-tested without a core.
// The core (agent/near-core-3, docs/handoff/near-core-3.md) owns the state machine; these functions only READ its state. Every sentence is
// chosen from a stable code, never from the server's text (that is a display fallback only, for an unknown code).

// MARK: - Recovery (new device): core state -> screen

enum RecoveryScreen: Equatable {
    /// H-start (two option cards) and H-pw: what the person picked while the core is `idle`.
    case start, password
    /// H-totp (authenticator / backup code).
    case code
    /// The platform passkey sheet is up (or about to be).
    case passkey
    /// `signing_in` / `registering`, or a due wait being completed.
    case working
    /// H-wait (24 h).
    case wait
    /// An ordinary (not recovery) pending request: the older "approve on your other device" screen.
    case approveWait
    case done, denied, neither, noAuth, cooldown, superseded, expired
    /// `request_ended`: withdrawn or removed, nothing more known (server v12 outcome after the session ended).
    case ended
}

/// Which input screen the person chose while the core is idle.
enum RecoveryLocal: Equatable { case start, password }

/// A code the v12 server will send on the approval poll when an approved device was used during the wait (`stopped_device_active`,
/// near-api-v12). The core (near-core-3) does not surface it yet; the screen is ready for it.
let recoveryStoppedDeviceActive = "stopped_device_active"

/// Core state -> screen. `phase` / `errorCode` / `codeKind` / `isRecovery` are `RecoveryStateFfi` fields.
func recoveryScreen(phase: String, errorCode: String?, codeKind: String?, isRecovery: Bool, notice: String? = nil, local: RecoveryLocal) -> RecoveryScreen {
    switch phase {
    case "completed": return .done
    case "denied": return .denied
    case "failed":
        switch errorCode {
        case "email_verification_required": return .password
        case recoveryStoppedDeviceActive: return .superseded
        case "request_ended": return .ended
        default: return .expired   // request_expired / device_approval_expired
        }
    case "signing_in", "registering": return .working
    case "needs_passkey": return .passkey
    case "needs_code": return codeKind == "email" ? .noAuth : .code
    default: break
    }
    // idle / waiting: a refusal code decides the end state.
    switch errorCode {
    case "recovery_factor_required": return .neither
    case "recovery_denied": return phase == "waiting" || phase == "idle" ? .cooldown : .denied
    case "device_approval_expired", "request_expired": return .expired
    case recoveryStoppedDeviceActive: return .superseded
    default: break
    }
    // server v12 `notice` on an ordinary pending request: why a recovery is not (or no longer) running.
    if phase == "waiting" && !isRecovery {
        // "Start a new recovery" from `stopped_device_active` (or any open-wait) refused with `recovery_limit`: say so on the approval screen (found live)
        if errorCode == "recovery_limit" { return .approveWait }
        switch notice {
        case recoveryStoppedDeviceActive: return .superseded
        case "recovery_factor_required": return .neither
        case "recovery_denied": return .cooldown
        default: break   // recovery_limit stays on the approval screen (its code is still needed): see `recoveryLimited`
        }
    }
    if phase == "waiting" { return isRecovery ? .wait : .approveWait }
    return local == .password ? .password : .start
}

/// The inline line under the current screen's controls, from the core's `error_code` (or the local `network`).
func recoveryErrorText(_ code: String?) -> String? {
    guard let code else { return nil }
    switch code {
    case "invalid_credentials": return NS.hPwBad
    case "email_verification_required": return NS.hPwVerify
    case "code_invalid": return NS.hTotpBad
    case "login_session_expired": return NS.hTotpExpired
    case "too_many_attempts", "account_locked", "rate_limited": return NS.hErrRate
    case "account_disabled": return NS.hAccountDisabled
    case "account_switch_required": return NS.hAccountSwitch
    case "network": return NS.hErrOffline
    case "passkey_sign_in_failed", "passkey_verification_failed", "passkey_challenge_invalid", "passkey_challenge_mismatch", "passkey_response_invalid": return NS.hPkFailed
    case "passkey_challenge_expired": return NS.gExpired
    case "passkey_cancelled": return NS.hPkCancelled          // local: the person closed the system sheet
    case "passkeys_unavailable", "passkey_unsupported": return NS.hPkUnsupportedIos
    case "passkeys_temporarily_unavailable": return NS.gTempUnavailable
    // End states have their own screen, never an inline line.
    case "recovery_factor_required", "recovery_denied", "recovery_limit", "request_denied", "request_ended", "device_approval_expired", "request_expired", recoveryStoppedDeviceActive: return nil
    // `wrong_state`: a double tap; nothing to say.
    case "wrong_state": return nil
    default: return NS.hErrGeneric
    }
}

/// `recovery_limit` (too many recovery requests today): said on the ordinary approval screen, which then offers no "I lost my other devices".
func recoveryLimited(notice: String?, errorCode: String?) -> Bool { notice == "recovery_limit" || errorCode == "recovery_limit" }

/// A passkey sign-in that WAITS (`recovery_passkey`): the wait screen adds "Your passkey is new ...".
func passkeyWait(route: String?, isRecovery: Bool) -> Bool { isRecovery && route == "passkey" }

/// `account:passkey_changed` is not announced back to the device that made the change.
func announcePasskeyChange(byDeviceId: String?, ownDeviceId: String?) -> Bool { !(ownDeviceId != nil && byDeviceId == ownDeviceId) }

func passkeyChangeTitle(_ action: String) -> String { action == "added" ? NS.gChangedAddedT : NS.gChangedRemovedT }

/// "Required from {date}" for the factor prompt: only while the date is still ahead (server v12 `recovery_factor_required_from`).
func requiredFromLine(ms: Int64?, nowMs: Int64, locale: Locale = .current, timeZone: TimeZone = .current) -> String? {
    guard let ms, ms > nowMs else { return nil }
    let f = DateFormatter(); f.locale = locale; f.timeZone = timeZone; f.setLocalizedDateFormatFromTemplate("d MMMM yyyy")
    return NS.f(NS.gPromptDate, ("date", f.string(from: Date(timeIntervalSince1970: Double(ms) / 1000))))
}

/// Where an error belongs: passkey refusals show on H-start, sign-in refusals on H-pw, code refusals on H-totp.
func recoveryErrorBelongsToPasskey(_ code: String?) -> Bool { code?.hasPrefix("passkey") == true }

// MARK: - The wait

/// "{h} h {m} min left", minutes rounded UP (never says "0 min" while time is left).
func recoveryLeft(dueMs: Int64, nowMs: Int64) -> (h: Int, m: Int) {
    let ms = max(0, dueMs - nowMs)
    let mins = Int((ms + 59_999) / 60_000)
    return (mins / 60, mins % 60)
}

/// 24 h (RECOVERY_WAIT_HOURS): used only to draw the bar when the start time is unknown.
let recoveryDefaultWaitMs: Int64 = 24 * 3_600_000

/// 0...1 of the wait gone.
func recoveryProgress(startedMs: Int64?, dueMs: Int64, nowMs: Int64) -> Double {
    let start = startedMs ?? (dueMs - recoveryDefaultWaitMs)
    let span = Double(max(1, dueMs - start))
    return min(1, max(0, Double(nowMs - start) / span))
}

/// "3:42 PM" + "today" / "tomorrow" / "on Saturday" / "on 28 Nov" for a moment. `locale` / `tz` injectable for tests.
func recoveryWhen(ms: Int64, nowMs: Int64, locale: Locale = .current, timeZone: TimeZone = .current) -> (time: String, day: String) {
    var cal = Calendar(identifier: .gregorian); cal.timeZone = timeZone; cal.locale = locale
    let at = Date(timeIntervalSince1970: Double(ms) / 1000), now = Date(timeIntervalSince1970: Double(nowMs) / 1000)
    let tf = DateFormatter(); tf.locale = locale; tf.timeZone = timeZone; tf.dateStyle = .none; tf.timeStyle = .short
    let days = cal.dateComponents([.day], from: cal.startOfDay(for: now), to: cal.startOfDay(for: at)).day ?? 0
    let day: String
    switch days {
    case 0: day = "today"
    case 1: day = "tomorrow"
    case 2...6:
        let wf = DateFormatter(); wf.locale = locale; wf.timeZone = timeZone; wf.setLocalizedDateFormatFromTemplate("EEEE")
        day = "on " + wf.string(from: at)
    default:
        let df = DateFormatter(); df.locale = locale; df.timeZone = timeZone; df.setLocalizedDateFormatFromTemplate("d MMM")
        day = "on " + df.string(from: at)
    }
    return (tf.string(from: at), day)
}

/// The local "your recovery wait is over" notification: seconds from now, nil when it is already due (the screen completes it itself).
func recoveryNotificationDelay(dueMs: Int64, nowMs: Int64) -> TimeInterval? {
    let s = Double(dueMs - nowMs) / 1000
    return s > 1 ? s : nil
}

/// How often the wait screen asks the server (core: "every ~3 s while the wait is on screen"); slower while offline.
func recoveryPollSeconds(offline: Bool) -> UInt64 { offline ? 10 : 3 }

// MARK: - Passkeys (flow G)

/// A passkey server answer -> the line a person reads. `stepUp` = `FactorStatusFfi.step_up` (`code` | `password`).
func passkeyErrorText(_ code: String, stepUp: String) -> String {
    switch code {
    case "step_up_failed": return stepUp == "password" ? NS.gStepupWrongPw : NS.gStepupWrongTotp
    case "passkey_limit": return NS.gLimit
    case "passkey_exists": return NS.gExists
    case "passkey_challenge_invalid", "passkey_challenge_expired": return NS.gExpired
    case "device_not_approved": return NS.gNotApproved
    case "passkeys_unavailable", "passkey_unsupported": return NS.gUnsupportedIos
    case "passkeys_temporarily_unavailable": return NS.gTempUnavailable
    case "rate_limited", "too_many_attempts": return NS.gRate
    case "network": return NS.gOffline
    case "passkey_cancelled": return NS.gCancelled
    case "last_recovery_factor": return NS.gLastBody
    default: return NS.gErr
    }
}

/// Removing this passkey would leave the account with no way back: a usable (not flagged) passkey that is the only one, and no authenticator.
/// The server refuses too (`last_recovery_factor`); this only lets the screen say so before asking for a proof.
func isLastRecoveryFactor(removingFlagged: Bool, usablePasskeys: Int, factors: [String]) -> Bool {
    !removingFlagged && usablePasskeys <= 1 && !factors.contains("authenticator")
}

/// "Added 12 Nov 2026 · last used today" from the server's ISO timestamps.
func passkeyRowLine(createdAt: String?, lastUsedAt: String?, nowMs: Int64, locale: Locale = .current, timeZone: TimeZone = .current) -> String {
    func day(_ iso: String?) -> String? {
        guard let iso, let d = isoDate(iso) else { return nil }
        var cal = Calendar(identifier: .gregorian); cal.timeZone = timeZone
        if cal.isDate(d, inSameDayAs: Date(timeIntervalSince1970: Double(nowMs) / 1000)) { return NS.gSPkToday }
        let f = DateFormatter(); f.locale = locale; f.timeZone = timeZone; f.setLocalizedDateFormatFromTemplate("d MMM yyyy")
        return f.string(from: d)
    }
    return NS.f(NS.gSPkRow, ("added", day(createdAt) ?? "—"), ("used", day(lastUsedAt) ?? NS.gSPkNever))
}

func isoDate(_ s: String) -> Date? {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    if let d = f.date(from: s) { return d }
    f.formatOptions = [.withInternetDateTime]
    return f.date(from: s)
}

/// The passkey label: 1-64 characters, trimmed; empty -> the default.
func passkeyLabel(_ typed: String, deviceName: String) -> String {
    let t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    let s = t.isEmpty ? NS.f(NS.gLabelDefault, ("device", deviceName)) : t
    return String(s.prefix(64))
}

/// "Add a way back into your account": only when the server reported the account (`known`), the core says it is due, and nothing more
/// important is on screen (a call or a history transfer).
func shouldShowFactorPrompt(known: Bool, promptDue: Bool, inCall: Bool, transferring: Bool) -> Bool {
    known && promptDue && !inCall && !transferring
}

// MARK: - WebAuthn JSON <-> the platform's fields (AuthenticationServices takes fields, not JSON)

func b64urlDecode(_ s: String) -> Data? {
    var t = s.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/").trimmingCharacters(in: CharacterSet(charactersIn: "="))
    while t.count % 4 != 0 { t += "=" }
    return Data(base64Encoded: t)
}
func b64url(_ d: Data) -> String {
    d.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").trimmingCharacters(in: CharacterSet(charactersIn: "="))
}

struct PasskeyCreateOptions: Equatable {
    let rpId: String
    let challenge: Data
    let userId: Data
    let userName: String
    let exclude: [Data]
}
struct PasskeyGetOptions: Equatable {
    let rpId: String
    let challenge: Data
    let allow: [Data]
}

/// `PublicKeyCredentialCreationOptionsJSON` (the server's `options`, as the core hands it over).
func parseCreateOptions(_ json: String) -> PasskeyCreateOptions? {
    guard let o = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any],
          let rp = o["rp"] as? [String: Any], let rpId = rp["id"] as? String, !rpId.isEmpty,
          let ch = (o["challenge"] as? String).flatMap(b64urlDecode), !ch.isEmpty,
          let user = o["user"] as? [String: Any], let uid = (user["id"] as? String).flatMap(b64urlDecode), !uid.isEmpty else { return nil }
    let name = (user["name"] as? String) ?? (user["displayName"] as? String) ?? ""
    let ex = (o["excludeCredentials"] as? [[String: Any]] ?? []).compactMap { ($0["id"] as? String).flatMap(b64urlDecode) }
    return PasskeyCreateOptions(rpId: rpId, challenge: ch, userId: uid, userName: name, exclude: ex)
}

/// `PublicKeyCredentialRequestOptionsJSON`. `rpId` is optional in WebAuthn; Cipherline's relying party is `cipherline.chat`.
func parseGetOptions(_ json: String) -> PasskeyGetOptions? {
    guard let o = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any],
          let ch = (o["challenge"] as? String).flatMap(b64urlDecode), !ch.isEmpty else { return nil }
    let allow = (o["allowCredentials"] as? [[String: Any]] ?? []).compactMap { ($0["id"] as? String).flatMap(b64urlDecode) }
    return PasskeyGetOptions(rpId: (o["rpId"] as? String) ?? "cipherline.chat", challenge: ch, allow: allow)
}

private func jsonText(_ o: [String: Any]) -> String {
    (try? JSONSerialization.data(withJSONObject: o, options: [.sortedKeys])).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
}

/// `RegistrationResponseJSON` (what @simplewebauthn/server verifies), all binary fields base64url.
func registrationResponseJSON(credentialId: Data, clientDataJSON: Data, attestationObject: Data) -> String {
    let id = b64url(credentialId)
    return jsonText(["id": id, "rawId": id, "type": "public-key", "authenticatorAttachment": "platform", "clientExtensionResults": [String: Any](),
                     "response": ["clientDataJSON": b64url(clientDataJSON), "attestationObject": b64url(attestationObject), "transports": ["internal", "hybrid"]]])
}

/// `AuthenticationResponseJSON`.
func assertionResponseJSON(credentialId: Data, clientDataJSON: Data, authenticatorData: Data, signature: Data, userHandle: Data?) -> String {
    let id = b64url(credentialId)
    var r: [String: Any] = ["clientDataJSON": b64url(clientDataJSON), "authenticatorData": b64url(authenticatorData), "signature": b64url(signature)]
    if let userHandle, !userHandle.isEmpty { r["userHandle"] = b64url(userHandle) }
    return jsonText(["id": id, "rawId": id, "type": "public-key", "authenticatorAttachment": "platform", "clientExtensionResults": [String: Any](), "response": r])
}

// MARK: - Recovery alerts on the other devices

/// "It's me" is remembered on THIS device only, per alerted device id, until the alert would have ended; expired entries are dropped.
func pruneItsMe(_ map: [String: Int64], nowMs: Int64) -> [String: Int64] { map.filter { $0.value > nowMs && $0.key.count <= 128 } }

/// Platform word for "({platform})": the new device's own claim, sanitised by the core.
func alertPlatformWord(_ p: String) -> String {
    switch p.lowercased() {
    case "ios": return "iPhone"
    case "android": return "Android"
    case "windows": return "Windows"
    case "macos", "mac", "darwin": return "Mac"
    case "linux": return "Linux"
    case "": return "unknown device"
    default: return p
    }
}

/// "just now" / "5 minutes ago" / "3 hours ago" for the passkey sign-in banner.
func agoWords(ms: Int64, nowMs: Int64) -> String {
    let s = max(0, nowMs - ms) / 1000
    if s < 90 { return "just now" }
    let m = s / 60
    if m < 90 { return "\(m) minutes ago" }
    let h = m / 60
    return h < 36 ? "\(h) hours ago" : "\(h / 24) days ago"
}

// MARK: - The visible recovery push (server near-api-v13)

/// What a notification means for the recovery alerts. `security_alert` is a fixed, content-free visible push ("Security alert" / "Open Cipherline
/// to review a sign-in to your account"), followed by the usual wake; the details are always read from GET /devices/pending, never from the push.
enum SecurityAlertRoute: Equatable {
    /// Not ours: the existing handlers decide.
    case none
    /// Flag on: re-read the recovery alerts and open the review (the alert's details sheet, or the banners).
    case review
    /// Flag off: an older-style build just opens the app (the existing device-trust banners re-read on launch).
    case openApp
}

let securityAlertType = "security_alert"

func securityAlertRoute(t: String?, nearEnabled: Bool) -> SecurityAlertRoute {
    guard t == securityAlertType else { return .none }
    return nearEnabled ? .review : .openApp
}

// MARK: - The permission pop-up

/// What the pop-up says and offers. iOS cannot re-ask a refused permission, so both `bluetooth_denied` and `_permanently` open Settings.
enum PermPopup: Equatable {
    /// Bluetooth refused: Open Settings, and "Use Wi‑Fi instead" while a check is waiting on it.
    case bluetoothDenied(canSkip: Bool)
    /// Bluetooth switched off: apps cannot turn it on (Control Center); "Use Wi‑Fi instead" while waiting.
    case bluetoothOff(canSkip: Bool)
    /// Local Network refused: Open Settings, then try again (a new session).
    case localNetworkDenied
    var key: String {
        switch self {
        case .bluetoothDenied: return "bt_denied"
        case .bluetoothOff: return "bt_off"
        case .localNetworkDenied: return "ln_denied"
        }
    }
}

/// The first need (`NearNeedFfi.code`) worth a pop-up that the person has not dismissed in this session. `waiting` = a session is in a check
/// that is waiting for the fix (so skipping Bluetooth is possible). `bluetooth_unsupported` / `local_network_firewall` are informational: none.
func permPopup(needs: [String], dismissed: Set<String>, waiting: Bool) -> PermPopup? {
    for code in needs {
        let p: PermPopup?
        switch code {
        case "bluetooth_denied", "bluetooth_denied_permanently": p = .bluetoothDenied(canSkip: waiting)
        case "bluetooth_off": p = .bluetoothOff(canSkip: waiting)
        case "local_network_denied", "local_network_denied_permanently": p = .localNetworkDenied
        default: p = nil
        }
        if let p, !dismissed.contains(p.key) { return p }
    }
    return nil
}
