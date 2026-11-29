import XCTest

/// Passkeys (G), recovery (H), the recovery alerts and the permission pop-up: the pure rules in Near/RecoveryLogic.swift, with the string tables.
final class RecoveryLogicTests: XCTestCase {
    /// `auth_error_codes()` of the integrated core (41: near-core-3's 39 + `request_ended` from near-android-3 + `recovery_limit` from the v14 round). Kept in step by hand: the core's list is the source.
    let allCodes = ["passkeys_unavailable", "passkeys_temporarily_unavailable", "device_not_approved", "passkey_limit", "passkey_exists", "passkey_challenge_invalid",
                    "passkey_challenge_expired", "passkey_challenge_mismatch", "passkey_response_invalid", "passkey_verification_failed", "passkey_sign_in_failed",
                    "last_recovery_factor", "passkey_not_found", "step_up_failed", "rate_limited", "not_signed_in", "invalid_request", "forbidden", "not_found", "server_error",
                    "request_failed", "account_switch_required", "invalid_credentials", "account_locked", "account_disabled", "too_many_attempts", "code_invalid",
                    "login_session_expired", "email_verification_required", "recovery_factor_required", "recovery_denied", "recovery_limit", "device_approval_expired",
                    "device_approval_required", "device_approval_bad_signature", "no_recovery_scheduled", "request_no_longer_pending", "request_denied",
                    "request_expired", "request_ended", "wrong_state"]

    func testFortyOneCodes() { XCTAssertEqual(allCodes.count, 41); XCTAssertEqual(Set(allCodes).count, 41) }

    // MARK: state -> screen

    func screen(_ phase: String, _ err: String? = nil, kind: String? = nil, recovery: Bool = false, notice: String? = nil, local: RecoveryLocal = .start) -> RecoveryScreen {
        recoveryScreen(phase: phase, errorCode: err, codeKind: kind, isRecovery: recovery, notice: notice, local: local)
    }

    func testPhases() {
        XCTAssertEqual(screen("idle"), .start)
        XCTAssertEqual(screen("idle", local: .password), .password)
        XCTAssertEqual(screen("signing_in"), .working)
        XCTAssertEqual(screen("registering"), .working)
        XCTAssertEqual(screen("needs_passkey"), .passkey)
        XCTAssertEqual(screen("needs_code", kind: "totp"), .code)
        XCTAssertEqual(screen("needs_code", kind: "email"), .noAuth, "an emailed code cannot sign in a new device (desktop h.noauth)")
        XCTAssertEqual(screen("waiting", recovery: true), .wait)
        XCTAssertEqual(screen("waiting", recovery: false), .approveWait)
        XCTAssertEqual(screen("completed"), .done)
        XCTAssertEqual(screen("denied", "recovery_denied"), .denied)
        XCTAssertEqual(screen("denied", "request_denied"), .denied)
    }

    func testEndStatesFromCodes() {
        XCTAssertEqual(screen("failed", "request_expired"), .expired)
        XCTAssertEqual(screen("failed", "device_approval_expired"), .expired)
        XCTAssertEqual(screen("failed", "email_verification_required", local: .password), .password)
        XCTAssertEqual(screen("idle", "recovery_factor_required"), .neither)
        XCTAssertEqual(screen("waiting", "recovery_factor_required"), .neither, "open-wait refused on a password + emailed-code session")
        XCTAssertEqual(screen("waiting", "recovery_denied"), .cooldown, "a sign-in inside the 24 h cooldown is an ordinary request; open-wait says recovery_denied")
        XCTAssertEqual(screen("idle", "recovery_denied"), .cooldown)
        XCTAssertEqual(screen("waiting", "device_approval_expired"), .expired)
        XCTAssertEqual(screen("failed", recoveryStoppedDeviceActive), .superseded)
        XCTAssertEqual(screen("waiting", recoveryStoppedDeviceActive, recovery: true), .superseded)
        // A wrong code never leaves the code screen; a wrong password stays on the password screen.
        XCTAssertEqual(screen("needs_code", "code_invalid", kind: "totp"), .code)
        XCTAssertEqual(screen("idle", "invalid_credentials", local: .password), .password)
    }

    func testServerV12AndV14Notices() {
        XCTAssertEqual(screen("waiting", notice: "stopped_device_active"), .superseded, "v12: a device was used during the wait")
        XCTAssertEqual(screen("waiting", notice: "recovery_factor_required"), .neither)
        XCTAssertEqual(screen("waiting", notice: "recovery_denied"), .cooldown)
        XCTAssertEqual(screen("waiting", notice: "recovery_limit"), .approveWait, "the limit is a line on the approval screen: its code is still needed")
        XCTAssertEqual(screen("waiting", recovery: true, notice: "recovery_denied"), .wait, "a real wait ignores a stale notice")
        XCTAssertEqual(screen("failed", "request_ended"), .ended, "v12 outcome: nothing more known")
        XCTAssertEqual(screen("waiting", "recovery_limit", notice: "stopped_device_active"), .approveWait, "found live: a refused 'Start a new recovery' must not leave the superseded screen with no answer")
        XCTAssertTrue(recoveryLimited(notice: "recovery_limit", errorCode: nil)); XCTAssertTrue(recoveryLimited(notice: nil, errorCode: "recovery_limit")); XCTAssertFalse(recoveryLimited(notice: "recovery_denied", errorCode: nil))
        XCTAssertTrue(passkeyWait(route: "passkey", isRecovery: true)); XCTAssertFalse(passkeyWait(route: "passkey", isRecovery: false)); XCTAssertFalse(passkeyWait(route: "authenticator", isRecovery: true))
        XCTAssertFalse(announcePasskeyChange(byDeviceId: "dev-A", ownDeviceId: "dev-A")); XCTAssertTrue(announcePasskeyChange(byDeviceId: "dev-B", ownDeviceId: "dev-A"))
        XCTAssertTrue(announcePasskeyChange(byDeviceId: nil, ownDeviceId: "dev-A")); XCTAssertTrue(announcePasskeyChange(byDeviceId: "dev-A", ownDeviceId: nil))
        XCTAssertEqual(passkeyChangeTitle("added"), NS.gChangedAddedT); XCTAssertEqual(passkeyChangeTitle("removed"), NS.gChangedRemovedT)
        // "Required from {date}": only while the date is still ahead
        let tz = TimeZone(identifier: "UTC")!, loc = Locale(identifier: "en_US")
        XCTAssertEqual(requiredFromLine(ms: 1_800_000_000_000, nowMs: 1_790_000_000_000, locale: loc, timeZone: tz), "Required from January 15, 2027.")
        XCTAssertNil(requiredFromLine(ms: 1_790_000_000_000, nowMs: 1_800_000_000_000, locale: loc, timeZone: tz))
        XCTAssertNil(requiredFromLine(ms: nil, nowMs: 1, locale: loc, timeZone: tz))
    }

    func testEveryCodeHasALineOrAScreen() {
        for c in allCodes {
            let line = recoveryErrorText(c)
            let endScreen = [RecoveryScreen.neither, .cooldown, .expired, .denied, .superseded].contains(screen("waiting", c)) || screen("denied", c) == .denied
                || screen("failed", c) == .ended || recoveryLimited(notice: nil, errorCode: c)
            XCTAssertTrue(line != nil || endScreen || c == "wrong_state", "\(c) has neither a sentence nor an end screen")
            XCTAssertFalse(passkeyErrorText(c, stepUp: "code").isEmpty)
        }
    }

    func testRecoveryLines() {
        XCTAssertEqual(recoveryErrorText("invalid_credentials"), NS.hPwBad)
        XCTAssertEqual(recoveryErrorText("code_invalid"), NS.hTotpBad)
        XCTAssertEqual(recoveryErrorText("login_session_expired"), NS.hTotpExpired)
        XCTAssertEqual(recoveryErrorText("account_locked"), NS.hErrRate)
        XCTAssertEqual(recoveryErrorText("network"), NS.hErrOffline)
        XCTAssertEqual(recoveryErrorText("passkey_sign_in_failed"), NS.hPkFailed)
        XCTAssertEqual(recoveryErrorText("passkey_cancelled"), NS.hPkCancelled)
        XCTAssertEqual(recoveryErrorText("passkey_unsupported"), NS.hPkUnsupportedIos)
        XCTAssertEqual(recoveryErrorText("server_error"), NS.hErrGeneric)
        XCTAssertEqual(recoveryErrorText("something_new_from_a_newer_server"), NS.hErrGeneric, "unknown codes never show the server's text")
        XCTAssertNil(recoveryErrorText(nil))
        XCTAssertNil(recoveryErrorText("recovery_denied"))
    }

    func testPasskeyLines() {
        XCTAssertEqual(passkeyErrorText("step_up_failed", stepUp: "code"), NS.gStepupWrongTotp)
        XCTAssertEqual(passkeyErrorText("step_up_failed", stepUp: "password"), NS.gStepupWrongPw)
        XCTAssertEqual(passkeyErrorText("passkey_limit", stepUp: "code"), NS.gLimit)
        XCTAssertEqual(passkeyErrorText("passkey_exists", stepUp: "code"), NS.gExists)
        XCTAssertEqual(passkeyErrorText("passkey_challenge_expired", stepUp: "code"), NS.gExpired)
        XCTAssertEqual(passkeyErrorText("device_not_approved", stepUp: "code"), NS.gNotApproved)
        XCTAssertEqual(passkeyErrorText("passkey_cancelled", stepUp: "code"), NS.gCancelled)
        XCTAssertEqual(passkeyErrorText("passkey_unsupported", stepUp: "code"), NS.gUnsupportedIos)
        XCTAssertEqual(passkeyErrorText("network", stepUp: "code"), NS.gOffline)
        XCTAssertEqual(passkeyErrorText("server_error", stepUp: "code"), NS.gErr)
    }

    // MARK: last factor

    func testLastFactorGuard() {
        XCTAssertTrue(isLastRecoveryFactor(removingFlagged: false, usablePasskeys: 1, factors: ["passkey"]))
        XCTAssertFalse(isLastRecoveryFactor(removingFlagged: false, usablePasskeys: 1, factors: ["passkey", "authenticator"]))
        XCTAssertFalse(isLastRecoveryFactor(removingFlagged: false, usablePasskeys: 2, factors: ["passkey"]))
        XCTAssertFalse(isLastRecoveryFactor(removingFlagged: true, usablePasskeys: 1, factors: ["passkey"]), "a blocked passkey is no factor: always removable")
    }

    // MARK: the wait

    func testLeftRoundsUp() {
        XCTAssertEqual(recoveryLeft(dueMs: 24 * 3_600_000, nowMs: 0).h, 24)
        XCTAssertEqual(recoveryLeft(dueMs: 24 * 3_600_000, nowMs: 0).m, 0)
        let l = recoveryLeft(dueMs: 3_600_000 + 1, nowMs: 0)
        XCTAssertEqual(l.h, 1); XCTAssertEqual(l.m, 1)
        let z = recoveryLeft(dueMs: 0, nowMs: 5)
        XCTAssertEqual(z.h, 0); XCTAssertEqual(z.m, 0)
        XCTAssertEqual(recoveryLeft(dueMs: 30_000, nowMs: 0).m, 1, "never 0 min while time is left")
    }

    func testProgress() {
        XCTAssertEqual(recoveryProgress(startedMs: 0, dueMs: 100, nowMs: 50), 0.5, accuracy: 0.001)
        XCTAssertEqual(recoveryProgress(startedMs: 0, dueMs: 100, nowMs: 500), 1)
        XCTAssertEqual(recoveryProgress(startedMs: 0, dueMs: 100, nowMs: -5), 0)
        XCTAssertEqual(recoveryProgress(startedMs: nil, dueMs: recoveryDefaultWaitMs, nowMs: recoveryDefaultWaitMs / 2), 0.5, accuracy: 0.001)
    }

    func testWhenWords() {
        let tz = TimeZone(identifier: "America/Chicago")!, loc = Locale(identifier: "en_US")
        var cal = Calendar(identifier: .gregorian); cal.timeZone = tz
        let now = cal.date(from: DateComponents(year: 2026, month: 11, day: 20, hour: 9, minute: 0))!
        let ms = { (d: Date) in Int64(d.timeIntervalSince1970 * 1000) }
        let later = cal.date(byAdding: .hour, value: 3, to: now)!
        XCTAssertEqual(recoveryWhen(ms: ms(later), nowMs: ms(now), locale: loc, timeZone: tz).day, "today")
        XCTAssertEqual(recoveryWhen(ms: ms(later), nowMs: ms(now), locale: loc, timeZone: tz).time, "12:00\u{202F}PM")
        let tomorrow = cal.date(byAdding: .hour, value: 24, to: now)!
        XCTAssertEqual(recoveryWhen(ms: ms(tomorrow), nowMs: ms(now), locale: loc, timeZone: tz).day, "tomorrow")
        let sat = cal.date(byAdding: .day, value: 3, to: now)!
        XCTAssertEqual(recoveryWhen(ms: ms(sat), nowMs: ms(now), locale: loc, timeZone: tz).day, "on Monday")
        let far = cal.date(byAdding: .day, value: 9, to: now)!
        XCTAssertEqual(recoveryWhen(ms: ms(far), nowMs: ms(now), locale: loc, timeZone: tz).day, "on Nov 29")
    }

    func testNotificationDelay() {
        XCTAssertEqual(recoveryNotificationDelay(dueMs: 61_000, nowMs: 1_000), 60)
        XCTAssertNil(recoveryNotificationDelay(dueMs: 1_000, nowMs: 1_000))
        XCTAssertNil(recoveryNotificationDelay(dueMs: 0, nowMs: 1_000))
        XCTAssertEqual(recoveryPollSeconds(offline: false), 3)
    }

    // MARK: passkeys

    func testRowLine() {
        let tz = TimeZone(identifier: "UTC")!, loc = Locale(identifier: "en_GB")
        let now = Int64(ISO8601DateFormatter().date(from: "2026-11-20T12:00:00Z")!.timeIntervalSince1970 * 1000)
        XCTAssertEqual(passkeyRowLine(createdAt: "2026-11-08T10:00:00.000Z", lastUsedAt: "2026-11-20T08:00:00Z", nowMs: now, locale: loc, timeZone: tz), "Added 8 Nov 2026 · last used today")
        XCTAssertEqual(passkeyRowLine(createdAt: "2026-11-08T10:00:00Z", lastUsedAt: nil, nowMs: now, locale: loc, timeZone: tz), "Added 8 Nov 2026 · last used never")
        XCTAssertEqual(passkeyRowLine(createdAt: "garbage", lastUsedAt: nil, nowMs: now, locale: loc, timeZone: tz), "Added — · last used never")
    }

    func testLabel() {
        XCTAssertEqual(passkeyLabel("  ", deviceName: "iPhone"), "Passkey on iPhone")
        XCTAssertEqual(passkeyLabel(" Work phone ", deviceName: "iPhone"), "Work phone")
        XCTAssertEqual(passkeyLabel(String(repeating: "x", count: 80), deviceName: "iPhone").count, 64)
    }

    func testFactorPrompt() {
        XCTAssertTrue(shouldShowFactorPrompt(known: true, promptDue: true, inCall: false, transferring: false))
        XCTAssertFalse(shouldShowFactorPrompt(known: false, promptDue: true, inCall: false, transferring: false), "an older server: never nag")
        XCTAssertFalse(shouldShowFactorPrompt(known: true, promptDue: false, inCall: false, transferring: false))
        XCTAssertFalse(shouldShowFactorPrompt(known: true, promptDue: true, inCall: true, transferring: false))
        XCTAssertFalse(shouldShowFactorPrompt(known: true, promptDue: true, inCall: false, transferring: true))
    }

    // MARK: WebAuthn JSON

    func testB64url() {
        let d = Data([0xfb, 0xff, 0x00, 0x10])
        XCTAssertEqual(b64url(d), "-_8AEA")
        XCTAssertEqual(b64urlDecode("-_8AEA"), d)
        XCTAssertEqual(b64urlDecode("-_8AEA=="), d)
        XCTAssertNil(b64urlDecode("!!"))
    }

    func testCreateOptions() {
        let json = #"{"rp":{"name":"Cipherline","id":"cipherline.chat"},"user":{"id":"dXNlci0x","name":"pat","displayName":"pat"},"challenge":"Y2hhbGxlbmdl","pubKeyCredParams":[{"alg":-7,"type":"public-key"}],"excludeCredentials":[{"id":"AQID","type":"public-key"}],"authenticatorSelection":{"residentKey":"required","userVerification":"required"}}"#
        let o = parseCreateOptions(json)
        XCTAssertEqual(o?.rpId, "cipherline.chat")
        XCTAssertEqual(o?.challenge, Data("challenge".utf8))
        XCTAssertEqual(o?.userId, Data("user-1".utf8))
        XCTAssertEqual(o?.userName, "pat")
        XCTAssertEqual(o?.exclude, [Data([1, 2, 3])])
        XCTAssertNil(parseCreateOptions(#"{"rp":{"id":"cipherline.chat"},"challenge":"Y2g"}"#), "no user")
        XCTAssertNil(parseCreateOptions("not json"))
    }

    func testGetOptions() {
        let o = parseGetOptions(#"{"challenge":"Y2hhbGxlbmdl","rpId":"cipherline.chat","allowCredentials":[],"userVerification":"required"}"#)
        XCTAssertEqual(o?.rpId, "cipherline.chat")
        XCTAssertEqual(o?.challenge, Data("challenge".utf8))
        XCTAssertEqual(o?.allow, [])
        XCTAssertEqual(parseGetOptions(#"{"challenge":"Y2g"}"#)?.rpId, "cipherline.chat")
        XCTAssertNil(parseGetOptions(#"{"rpId":"cipherline.chat"}"#))
    }

    /// The shape the core checks (`check_response`: id, type, response.clientDataJSON base64url) and @simplewebauthn verifies.
    func testResponseJSON() throws {
        let cd = Data(#"{"type":"webauthn.create","challenge":"Y2hhbGxlbmdl","origin":"https://cipherline.chat"}"#.utf8)
        let reg = registrationResponseJSON(credentialId: Data([1, 2, 255]), clientDataJSON: cd, attestationObject: Data([9, 9]))
        let r = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(reg.utf8)) as? [String: Any])
        XCTAssertEqual(r["id"] as? String, "AQL_")
        XCTAssertEqual(r["rawId"] as? String, "AQL_")
        XCTAssertEqual(r["type"] as? String, "public-key")
        let resp = try XCTUnwrap(r["response"] as? [String: Any])
        XCTAssertEqual(b64urlDecode(resp["clientDataJSON"] as! String), cd)
        XCTAssertEqual(resp["attestationObject"] as? String, "CQk")
        let asr = assertionResponseJSON(credentialId: Data([1]), clientDataJSON: cd, authenticatorData: Data([2]), signature: Data([3]), userHandle: Data())
        let a = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(asr.utf8)) as? [String: Any])
        let ar = try XCTUnwrap(a["response"] as? [String: Any])
        XCTAssertEqual(ar["authenticatorData"] as? String, "Ag")
        XCTAssertEqual(ar["signature"] as? String, "Aw")
        XCTAssertNil(ar["userHandle"], "an empty user handle is left out")
    }

    // MARK: alerts

    func testItsMePrune() {
        XCTAssertEqual(pruneItsMe(["a": 10, "b": 100], nowMs: 50), ["b": 100])
        XCTAssertEqual(pruneItsMe([String(repeating: "x", count: 200): 100], nowMs: 0), [:])
    }

    func testAlertWords() {
        XCTAssertEqual(alertPlatformWord("ios"), "iPhone")
        XCTAssertEqual(alertPlatformWord("Windows"), "Windows")
        XCTAssertEqual(alertPlatformWord(""), "unknown device")
        XCTAssertEqual(agoWords(ms: 0, nowMs: 30_000), "just now")
        XCTAssertEqual(agoWords(ms: 0, nowMs: 5 * 60_000), "5 minutes ago")
        XCTAssertEqual(agoWords(ms: 0, nowMs: 3 * 3_600_000), "3 hours ago")
    }

    // MARK: the permission pop-up

    func testPermPopupTable() {
        XCTAssertEqual(permPopup(needs: ["bluetooth_denied_permanently"], dismissed: [], waiting: true), .bluetoothDenied(canSkip: true))
        XCTAssertEqual(permPopup(needs: ["bluetooth_denied"], dismissed: [], waiting: false), .bluetoothDenied(canSkip: false), "iOS cannot re-ask: Settings either way")
        XCTAssertEqual(permPopup(needs: ["bluetooth_off"], dismissed: [], waiting: true), .bluetoothOff(canSkip: true))
        XCTAssertEqual(permPopup(needs: ["local_network_denied_permanently"], dismissed: [], waiting: false), .localNetworkDenied)
        XCTAssertNil(permPopup(needs: ["bluetooth_unsupported"], dismissed: [], waiting: true), "informational, nothing to fix")
        XCTAssertNil(permPopup(needs: ["local_network_firewall"], dismissed: [], waiting: true))
        XCTAssertNil(permPopup(needs: [], dismissed: [], waiting: true))
        XCTAssertNil(permPopup(needs: ["bluetooth_off"], dismissed: ["bt_off"], waiting: true), "Not now holds for the visit")
        XCTAssertEqual(permPopup(needs: ["bluetooth_off", "local_network_denied"], dismissed: ["bt_off"], waiting: true), .localNetworkDenied)
    }

    func testPopupCopyNamesAuthentication() {
        // Owner: the pop-up explains that the permission is needed for signing in (authentication), not just "Bluetooth is off".
        for body in [NS.permBtBody, NS.permBtOffBody, NS.permLnBody] { XCTAssertTrue(body.contains("signs in to your account"), body) }
        XCTAssertTrue(NS.permBtBody.contains("Settings"))
    }

    // MARK: the visible recovery push (near-api-v13)

    func testSecurityAlertRouting() {
        XCTAssertEqual(securityAlertRoute(t: "security_alert", nearEnabled: true), .review)
        XCTAssertEqual(securityAlertRoute(t: "security_alert", nearEnabled: false), .openApp, "flag off: harmless, just opens the app")
        XCTAssertEqual(securityAlertRoute(t: "wake", nearEnabled: true), .none)
        XCTAssertEqual(securityAlertRoute(t: "call", nearEnabled: true), .none)
        XCTAssertEqual(securityAlertRoute(t: nil, nearEnabled: true), .none, "message banners have no t: untouched")
    }
}
