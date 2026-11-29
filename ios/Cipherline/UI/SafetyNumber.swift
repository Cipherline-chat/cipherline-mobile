import SwiftUI

/// Open the safety-number page for someone (chat info, profile, the thread's shield and banner).
final class SafetyNav: ObservableObject {
    static let shared = SafetyNav()
    struct Target: Identifiable { let id: String; let name: String }
    @Published var target: Target?
    func open(_ userId: String?, name: String) { if let userId, !userId.isEmpty { target = Target(id: userId, name: name) } }
}

func trustGlyph(_ level: String, warning: Bool) -> (ClIcon, Color) {
    if warning { return (.shieldAlert, Cl.Colors.flash) }
    switch level {
    case "verified": return (.verified, Cl.Colors.ok)
    case "partially_verified": return (.shield, Cl.Colors.glow)
    default: return (.shieldQuestion, Cl.Colors.muted)
    }
}

/// Desktop `SafetyVerificationModal` as a pushed page: your code to read out, Quick verify (their
/// code; one check verifies every device they have) and each of their devices' v2 safety number
/// (twelve groups, four rows of three) with "mark verified". A mismatch marks nothing.
struct SafetyNumberView: View {
    let userId: String
    let name: String
    let onBack: () -> Void
    @State private var version = 0
    @State private var overview: SafetyOverviewFfi?
    @State private var error: String?
    @State private var typed = ""
    @State private var outcome: CodeOutcomeFfi?
    @State private var checking = false
    @State private var copied = false
    @State private var busyDevice: String?
    @State private var deviceError: String?
    @State private var info = false
    @State private var scanning = false
    @State private var showQr = false
    @State private var own: OwnDeviceReportFfi?
    /// ui-3 #6: desktop's "Send my code to <name>" (idle / sending / sent / error).
    @State private var send = "idle"

    private var engine: ClEngine { Core.shared.engine }
    private var trust: ContactTrustFfi { _ = version; return engine.contactTrust(userId: userId, displayName: name) }
    private var warning: IdentityWarningFfi? { _ = version; return devIdentityWarning(engine, userId: userId, displayName: name) }

    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: warning?.verdict == "key_changed" ? "Security alert" : "Verify identity", subtitle: name, onBack: onBack) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    statusCard
                    if let w = warning {
                        VStack(spacing: 8) {
                            if w.verdict == "key_changed" {
                                ClButton("Acknowledge change", variant: .ghost, size: .sm, fullWidth: true) { devResolveIdentityWarning(engine, userId: userId, action: "acknowledge"); version += 1 }
                            }
                            ClButton("Dismiss this warning", variant: .ghost, size: .sm, fullWidth: true) { devResolveIdentityWarning(engine, userId: userId, action: "dismiss"); version += 1 }
                            ClText("Dismissing clears the alert without verifying \(name). It returns if something changes.", Cl.Roles.caption, tone: .tertiary)
                        }
                    }
                    ClText("Make sure it’s really \(name) on the other end", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                    Button { info.toggle() } label: {
                        HStack(spacing: 6) { ClIconView(icon: .info, size: 14, color: Cl.Colors.muted); ClText("What’s a verification code?", Cl.Roles.caption, tone: .accent) }
                            .frame(minHeight: 44, alignment: .leading)
                    }.buttonStyle(.plain)
                    if info {
                        ClText("Everything you and \(name) send is locked with keys only your devices hold. If the code you have for \(name) matches the one they see for themselves, nobody is sitting in the middle. A code that arrives through the app could have been written by an attacker, so compare it somewhere else. It’s a one-time check, and you’ll be warned if their keys ever change.", Cl.Roles.caption, tone: .secondary)
                    }
                    content
                    Color.clear.frame(height: 24)
                }
                .padding(.horizontal, 16).padding(.vertical, 12)
            }
        }
        .background(Cl.Colors.abyss)
        .task(id: version) {
            do { overview = try await engine.safetyOverview(peerUserId: userId); error = nil }
            catch { self.error = "Couldn’t load \(name)’s keys. Check your connection and try again." }
        }
        .onReceive(Core.shared.events) { e in if case let .ownDataChanged(slot) = e, slot == "identity_warning" || slot == "device_trust" { version += 1 } }
        .task(id: version) { if let r = try? await Core.shared.engine.ownDeviceCheck() { own = r } }
    }

    private var statusCard: some View {
        let (icon, tint) = trustGlyph(trust.level, warning: warning != nil)
        return HStack(alignment: .top, spacing: 10) {
            ClIconView(icon: icon, size: 22, color: tint)
            VStack(alignment: .leading, spacing: 4) {
                ClText(warning?.label ?? trust.label, Cl.Roles.rowTitle, tone: warning.map { $0.severe ? .careful : .warm } ?? .body)
                if let w = warning { ClText(w.message + (w.severe ? " " + w.severeNote : ""), Cl.Roles.caption, tone: .secondary) }
                else { ClText(trust.explanation, Cl.Roles.caption, tone: .secondary) }
            }
            Spacer(minLength: 0)
        }
        .padding(14).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
    }

    @ViewBuilder private var content: some View {
        if let ov = overview {
            if ov.devices.isEmpty {
                ClText("\(name) has no encryption keys on record yet, so there is nothing to verify. Wait until they have connected from a device.", Cl.Roles.body, tone: .secondary)
            } else {
                let plural = ov.theirDeviceCount == 1 ? "" : "s"
                card {
                    ClText("Quick verify", Cl.Roles.rowTitle)
                    ClText("Get their code outside Cipherline: in person, or on a call. A code sent here could have been swapped on the way.", Cl.Roles.caption, tone: .secondary)
                    ClInput(text: $typed, label: "Paste \(name)’s code", placeholder: "XXXX XXXX XXXX XXXX …", helper: "Their code covers \(ov.theirDeviceCount) device\(plural). Check that it came from their app.")
                    ClButton(scanning ? "Close scanner" : "Scan \(name)’s code", variant: .ghost, size: .sm, fullWidth: true, icon: .scan) { scanning.toggle() }
                    if scanning {
                        QrScannerView { text in
                            let prefix = "cipherline://verify/1?c="
                            let t = text.trimmingCharacters(in: .whitespaces)
                            guard t.hasPrefix(prefix) else { outcome = .malformed(reason: "That isn’t a Cipherline verification code."); return }
                            scanning = false; typed = String(t.dropFirst(prefix.count)).removingPercentEncoding ?? ""
                            Task {
                                checking = true
                                do { outcome = try await engine.verifyTypedCode(peerUserId: userId, typed: typed) } catch { outcome = .malformed(reason: "Couldn’t check. Try again.") }
                                checking = false; version += 1
                            }
                        }
                    }
                    ClButton(checking ? "Checking" : "Check", size: .sm, enabled: !typed.trimmingCharacters(in: .whitespaces).isEmpty, loading: checking, fullWidth: true) {
                        Task {
                            checking = true
                            do { outcome = try await engine.verifyTypedCode(peerUserId: userId, typed: typed) }
                            catch { outcome = .malformed(reason: "Couldn’t check. Try again.") }
                            checking = false; version += 1
                        }
                    }
                    switch outcome {
                    case .match: line(.check, Cl.Colors.ok, "Match — all \(ov.theirDeviceCount) device\(plural) verified.")
                    case .mismatch: line(.warning, Cl.Colors.flash, "These do not match. The keys this app was given for \(name) are not the keys that code was made from. Nothing was marked verified. Reach them another way before sending anything sensitive.")
                    case let .malformed(reason): ClText(reason, Cl.Roles.caption, tone: .careful)
                    case nil: EmptyView()
                    }
                }
                card {
                    ClText("Your code, so \(name) can check you too", Cl.Roles.rowTitle)
                    // Ghost-device interlock (desktop docs/ghost-device.md): the code commits to a device SET, so it is
                    // withheld while any device on this account has not been confirmed as yours.
                    if let gate = own, !gate.codeMayBeShown {
                        if gate.verdict == "self_key_mismatch" {
                            ClText("Your code is withheld. The server is publishing a key for this device that this device does not hold. Anyone comparing codes with you would be checking the wrong key. Don’t share your code, and don’t send anything sensitive until this is resolved.", Cl.Roles.caption, tone: .careful)
                        } else if gate.verdict == "self_missing" {
                            ClText("This device’s key isn’t published yet, so your code would not include it. Try again in a moment.", Cl.Roles.caption, tone: .tertiary)
                        } else {
                            ClText("Your code is withheld until you confirm \(gate.alerts.count == 1 ? "this device" : "these \(max(gate.alerts.count, 1)) devices"). " + (gate.verdict == "own_key_changed" ? "A device on your account is now presenting a different key. " : "A device you have not confirmed is on your account, and it receives your messages. ") + "If it isn’t yours, someone may be reading your messages.", Cl.Roles.caption, tone: .careful)
                            ForEach(gate.alerts, id: \.deviceId) { a in
                                HStack(spacing: 8) {
                                    ClText(a.deviceName ?? "Device •••" + String(a.deviceId.replacingOccurrences(of: "-", with: "").suffix(4)), Cl.Roles.bodySm, lines: 1)
                                    Spacer(minLength: 0)
                                    ClButton("Not mine", variant: .ghost, size: .sm) { Task { try? await engine.ownDeviceReject(deviceId: a.deviceId); version += 1 } }
                                    ClButton("This is mine", size: .sm) { try? engine.ownDeviceConfirm(deviceId: a.deviceId); version += 1 }
                                }
                            }
                        }
                    } else if let code = ov.myCode {
                        ClText(code, Cl.Roles.monoStrong, tone: .accent)
                        ClButton(showQr ? "Hide QR" : "Show my code as a QR", variant: .ghost, size: .sm, fullWidth: true, icon: .scan) { showQr.toggle() }
                        if showQr {
                            VStack(spacing: 6) {
                                QrCodeImage(text: "cipherline://verify/1?c=" + (code.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? code), size: 220)
                                ClText("\(name) scans this in their Quick verify. Show it in person — never send a picture of it.", Cl.Roles.caption, tone: .tertiary)
                            }.frame(maxWidth: .infinity)
                        }
                        ClText("Your code covers \(ov.myDeviceCount) device\(ov.myDeviceCount == 1 ? "" : "s"). If that is not every device you use, don’t share it.", Cl.Roles.caption, tone: .tertiary)
                        ClButton(copied ? "Copied" : "Copy my code", variant: .ghost, size: .sm, fullWidth: true, icon: copied ? .check : .copy) { UIPasteboard.general.string = code; copied = true }
                        // ui-3 #6: the same `safety_number` message desktop sends (core share_safety_code), only in a 1:1 DM.
                        if let dmId = Core.shared.engine.conversations().first(where: { $0.kind == "dm" && !$0.isSelf && $0.otherUserId == userId })?.id {
                            ClButton(send == "sent" ? "Sent to \(name)" : "Send my code to \(name)", size: .sm, fullWidth: true, icon: send == "sent" ? .check : .send) {
                                guard send != "sent" && send != "sending" else { return }
                                Task { send = "sending"; send = (try? await Core.shared.engine.shareSafetyCode(conversationId: dmId)) != nil ? "sent" : "error" }
                            }
                            if send == "error" { ClText("Could not send. Check your connection and try again.", Cl.Roles.caption, tone: .careful) }
                            ClText("Safe to send, but it can’t replace comparing outside Cipherline.", Cl.Roles.caption, tone: .tertiary)
                        }
                    } else {
                        ClText("Unavailable — could not read your own device keys.", Cl.Roles.caption, tone: .tertiary)
                    }
                }
                ClText("Safety numbers", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                ClText("Compare these with the ones \(name) sees for you. Safety number v2 · 12 groups of five. If \(name)’s app shows only 6 groups, it is out of date and the numbers will not match.", Cl.Roles.caption, tone: .secondary)
                ForEach(ov.devices, id: \.deviceId) { d in deviceCard(d) }
                if let deviceError { ClText(deviceError, Cl.Roles.caption, tone: .careful) }
            }
        } else if let error {
            ClText(error, Cl.Roles.body, tone: .careful)
            ClButton("Try again", variant: .ghost, size: .sm) { self.error = nil; version += 1 }
        } else {
            ClText("Computing fingerprint…", Cl.Roles.body, tone: .tertiary)
        }
    }

    private func deviceCard(_ d: DeviceNumberFfi) -> some View {
        card {
            HStack(spacing: 8) {
                ClText("Device •••" + String(d.deviceId.replacingOccurrences(of: "-", with: "").suffix(4)), Cl.Roles.rowTitle)
                Spacer()
                if d.keyChanged { ClText("Key changed", Cl.Roles.caption, tone: .careful) }
                else if d.verified { HStack(spacing: 4) { ClIconView(icon: .check, size: 13, color: Cl.Colors.ok); ClText("Verified", Cl.Roles.caption, tone: .ok) } }
                else { ClText("Not verified", Cl.Roles.caption, tone: .secondary) }
            }
            if let n = d.number {
                let groups = n.split(separator: " ").map(String.init)
                ForEach(0..<(groups.count + 2) / 3, id: \.self) { r in
                    HStack { ForEach(Array(groups[(r * 3)..<min(r * 3 + 3, groups.count)].enumerated()), id: \.offset) { _, g in ClText(g, Cl.Roles.monoStrong); Spacer(minLength: 0) } }
                }
            } else {
                ClText("This device’s key can’t be used for a number.", Cl.Roles.caption, tone: .tertiary)
            }
            if d.keyChanged { ClText("This device’s identity key changed since you last verified it. This could mean they reinstalled — or that someone is intercepting your messages.", Cl.Roles.caption, tone: .careful) }
            if !d.verified && !d.keyChanged && d.number != nil {
                ClButton("These numbers match — mark verified", variant: .ghost, size: .sm, loading: busyDevice == d.deviceId, fullWidth: true) {
                    Task {
                        busyDevice = d.deviceId; deviceError = nil
                        do { try await engine.markDeviceVerified(peerUserId: userId, deviceId: d.deviceId, pubB64: d.pubB64) }
                        catch { deviceError = "Couldn’t mark it verified." }
                        busyDevice = nil; version += 1
                    }
                }
            }
        }
    }

    private func card<C: View>(@ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 8) { c() }
            .padding(14).frame(maxWidth: .infinity, alignment: .leading)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
    }

    private func line(_ icon: ClIcon, _ tint: Color, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 8) { ClIconView(icon: icon, size: 14, color: tint).padding(.top, 2); ClText(text, Cl.Roles.caption, tone: .secondary) }
    }
}
