import SwiftUI

#if DEBUG
/// DEBUG builds only (flag on): `-nearscreen <id>` renders a passkey / recovery / alert screen from a canned core state (how the evidence in
/// docs/evidence/near-ios/passkey-recovery/ was made where no live ceremony is possible). Ids:
/// h-start h-start-err h-pw h-pw-err h-pw-verify h-totp h-totp-err h-totp-backup h-pk h-working h-wait h-wait-offline h-wait-cancel h-wait-due h-approve
/// h-done h-done-others h-denied h-neither h-noauth h-cooldown h-superseded h-expired  h-wait-pk h-limit h-ended (integration round) / g-prompt-date / al-pk-added al-pk-removed
/// g-settings g-settings-none g-settings-err g-add g-add-err g-add-handoff g-stepup g-rename g-remove g-last g-ok g-prompt g-prompt-totponly g-prompt-required
/// al-alert al-detail al-me al-denied al-pk al-au al-pk-remove al-removed
func recoveryGalleryScreen(_ id: String) -> AnyView? {
    guard id.hasPrefix("h-") || id.hasPrefix("g-settings") || (id.hasPrefix("g-") && id != "g-gate") || id.hasPrefix("al-") else { return nil }
    return AnyView(RecoveryGallery(screen: id))
}

private struct RecoveryGallery: View {
    let screen: String
    var body: some View {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        Group {
            if screen.hasPrefix("h-") {
                RecoveryFlowView(onBack: {}, onForgot: {}, onSignedIn: {}, initialLocal: ["h-pw", "h-pw-err", "h-pw-verify"].contains(screen) ? .password : .start,
                                 cannedCancelAsk: screen == "h-wait-cancel", cannedOffline: screen == "h-wait-offline", cannedBackup: screen == "h-totp-backup",
                                 cannedError: screen == "h-start-err" ? NS.hPkCancelled : nil)
            } else if screen.hasPrefix("g-settings") || ["g-add", "g-add-err", "g-add-handoff", "g-stepup", "g-rename", "g-remove", "g-last", "g-ok"].contains(screen) {
                VStack(spacing: 0) {
                    ClTopBar(title: "Security & devices", onBack: {}) { EmptyView() }
                    ScrollView { VStack(spacing: 14) { PasskeysCard(canned: Self.load(screen), cannedOpen: Self.open(screen)) }.padding(16) }
                }.background(Cl.Colors.abyss.ignoresSafeArea())
            } else if screen.hasPrefix("g-prompt") {
                Cl.Colors.abyss.ignoresSafeArea().sheet(isPresented: .constant(true)) {
                    ClPopupHost { FactorPromptSheet(status: Self.status(screen)) {}.presentationDetents([.large]) }
                }
            } else if screen.hasPrefix("al-") {
                VStack(spacing: 0) {
                    RecoveryAlertBanners()
                    ClTopBar(title: "Messages") { EmptyView() }
                    Spacer()
                }
                .background(Cl.Colors.abyss.ignoresSafeArea())
                .modifier(RecoveryAlertSheets())
            }
        }
        .onAppear {
            Recovery.shared.debugState(Self.recovery(screen, now: now))
            Factors.shared.debugStatus(Self.status(screen))
            let a = RecoveryAlertFfi(deviceId: "dev-new-1", deviceName: "iPhone 16", platform: "ios", requestedAt: nil, requestedAtMs: now - 3 * 3_600_000,
                                     dueAtMs: now + 21 * 3_600_000, remainingS: 21 * 3600, dueSoon: false, expiresAtMs: now + 45 * 3_600_000)
            let pk = RecoverySignin(deviceId: "dev-new-2", deviceName: "Galaxy S25", platform: "android", method: "passkey", atMs: now - 120_000)
            let au = RecoverySignin(deviceId: "dev-new-3", deviceName: "ThinkPad X1", platform: "windows", method: "authenticator", atMs: now - 40 * 60_000)
            switch screen {
            case "al-alert": RecoveryAlerts.shared.debugSet(alerts: [a], signins: [])
            case "al-detail": RecoveryAlerts.shared.debugSet(alerts: [a], signins: [], detail: a)
            case "al-me": RecoveryAlerts.shared.debugSet(alerts: [], signins: [], me: NS.f(NS.hAlMeS, ("device", "iPhone 16"), ("time", recoveryWhen(ms: a.dueAtMs!, nowMs: now).time), ("day", recoveryWhen(ms: a.dueAtMs!, nowMs: now).day)))
            case "al-denied": RecoveryAlerts.shared.debugSet(alerts: [], signins: [], denied: "iPhone 16")
            case "al-pk": RecoveryAlerts.shared.debugSet(alerts: [], signins: [pk])
            case "al-au": RecoveryAlerts.shared.debugSet(alerts: [a], signins: [au])
            case "al-pk-added": RecoveryAlerts.shared.debugChanges([PasskeyChange(action: "added", label: "Passkey on iPhone 16", atMs: now - 120_000)])
            case "al-pk-removed": RecoveryAlerts.shared.debugChanges([PasskeyChange(action: "removed", label: "Old security key", atMs: now - 120_000)])
            case "al-removed": RecoveryAlerts.shared.debugSet(alerts: [], signins: [], removed: true)
            default: break
            }
        }
    }

    private static func passkeys(_ now: Int64) -> [PasskeyFfi] {
        let iso = ISO8601DateFormatter()
        func d(_ daysAgo: Int) -> String { iso.string(from: Date(timeIntervalSince1970: Double(now) / 1000 - Double(daysAgo) * 86400)) }
        return [PasskeyFfi(id: "pk1", label: "Passkey on iPhone", createdAt: d(12), lastUsedAt: d(0), deviceType: "multiDevice", backedUp: true, transports: ["internal", "hybrid"], flagged: false),
                PasskeyFfi(id: "pk2", label: "YubiKey 5C", createdAt: d(80), lastUsedAt: d(40), deviceType: "singleDevice", backedUp: false, transports: ["usb"], flagged: true)]
    }
    private static func load(_ id: String) -> PasskeyLoad {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        switch id {
        case "g-settings-none": return .loaded([])
        case "g-settings-err": return .failed
        case "g-last": return .loaded([passkeys(now)[0]])
        default: return .loaded(passkeys(now))
        }
    }
    private static func open(_ id: String) -> String? {
        switch id {
        case "g-add": return "add"
        case "g-add-err": return "add-err"
        case "g-add-handoff": return "add-handoff"
        case "g-stepup": return "stepup"
        case "g-rename": return "rename"
        case "g-remove": return "remove"
        case "g-last": return "last"
        case "g-ok": return "ok"
        default: return nil
        }
    }
    private static func status(_ id: String) -> FactorStatusFfi {
        let none = id == "g-settings-none" || id.hasPrefix("g-prompt")
        return FactorStatusFfi(known: true, hasFactor: !none, factors: none ? [] : ["passkey"], passkeysEnabled: id != "g-prompt-totponly", factorRequired: id == "g-prompt-required",
                               needsFactor: none, promptDue: none, dismissible: id != "g-prompt-required", snoozedUntilMs: nil, stepUp: "code", requiredFromMs: id == "g-prompt-date" ? Int64(Date().timeIntervalSince1970 * 1000) + 20 * 86_400_000 : nil)
    }
    private static func recovery(_ id: String, now: Int64) -> RecoveryStateFfi {
        var s = Recovery.blank()
        s.rev = 1
        let due = now + 23 * 3_600_000 + 41 * 60_000
        func waiting(_ x: inout RecoveryStateFfi) { x.phase = "waiting"; x.isRecovery = true; x.dueAtMs = due; x.startedMs = now - 19 * 60_000; x.route = "authenticator"; x.deviceId = "dev-me" }
        switch id {
        case "h-pw-err": s.errorCode = "invalid_credentials"
        case "h-pw-verify": s.phase = "failed"; s.errorCode = "email_verification_required"
        case "h-totp": s.phase = "needs_code"; s.codeKind = "totp"
        case "h-totp-backup": s.phase = "needs_code"; s.codeKind = "totp"
        case "h-totp-err": s.phase = "needs_code"; s.codeKind = "totp"; s.errorCode = "code_invalid"
        case "h-pk": s.phase = "needs_passkey"; s.passkeyOptionsJson = "{\"challenge\":\"AAAA\",\"rpId\":\"cipherline.chat\"}"
        case "h-working": s.phase = "registering"
        case "h-wait", "h-wait-offline", "h-wait-cancel": waiting(&s)
        // server v14 / v12 (the integration round)
        case "h-wait-pk": waiting(&s); s.route = "passkey"
        case "h-limit": s.phase = "waiting"; s.isRecovery = false; s.approvalCode = "482913"; s.notice = "recovery_limit"
        case "h-ended": s.phase = "failed"; s.errorCode = "request_ended"
        case "h-wait-due": waiting(&s); s.dueAtMs = now - 1000; s.ready = true
        case "h-approve": s.phase = "waiting"; s.isRecovery = false; s.approvalCode = "482913"
        case "h-done": s.phase = "completed"; s.completedBy = "passkey"
        case "h-done-others": s.phase = "completed"; s.completedBy = "recovery_wait"; s.offerSignOutOthers = true
        case "h-denied": s.phase = "denied"; s.errorCode = "recovery_denied"
        case "h-neither": s.phase = "waiting"; s.errorCode = "recovery_factor_required"
        case "h-noauth": s.phase = "needs_code"; s.codeKind = "email"
        case "h-cooldown": s.phase = "waiting"; s.notice = "recovery_denied"; s.deniedUntilMs = now + 15 * 3_600_000
        case "h-superseded": s.phase = "waiting"; s.isRecovery = false; s.notice = recoveryStoppedDeviceActive
        case "h-expired": s.phase = "failed"; s.errorCode = "request_expired"
        default: break
        }
        return s
    }
}
#else
func recoveryGalleryScreen(_ id: String) -> AnyView? { nil }
#endif
