import SwiftUI
import UIKit

// Desktop settings/panes/DevicesPane.tsx — the twin of Android ui/SettingsSecurity.kt: Account
// security (Change password, the TotpSettingsCard) then Your devices, Sign out everywhere else,
// Something look wrong?. The sheets follow ChangePasswordModal / TotpSetupModal step for step.

/// Lucide `smartphone` — desktop DevicesPane's phone glyph (local; the generated set stays untouched).
let smartphoneIcon = ClIcon(paths: [
    .init(d: "M7 2L17 2C18.105 2 19 2.895 19 4L19 20C19 21.105 18.105 22 17 22L7 22C5.895 22 5 21.105 5 20L5 4C5 2.895 5.895 2 7 2Z", fill: false, stroke: true),
    .init(d: "M12 18L12.01 18", fill: false, stroke: true),
])

private enum SecuritySheet: String, Identifiable { case password, setup, disable, regen; var id: String { rawValue } }

struct SecurityDevicesPaneView: View {
    @State private var devices: [DeviceFfi]?
    @State private var failed = false
    @State private var totp: [String: Any]?
    @State private var confirmRemove: DeviceFfi?
    @State private var confirmOthers = false
    @State private var sheet: SecuritySheet?
    @State private var note: String?
    // Desktop DevicesPane: new devices waiting to join are listed apart from the approved ones, with Review / Deny, so a request is
    // never lost after its banner was hidden. Re-read on the `device_trust` slot (the core's device:approval_* events). Written blind.
    @State private var pendingDevices: [PendingDeviceFfi] = []
    @State private var reviewing: PendingDeviceFfi?
    @State private var denying: String?
    /// Desktop continuity (GET /devices/presence; seeded on open and on every reconnect, never polled): device id → (connected, attentive).
    @State private var presence: [String: (Bool, Bool)] = [:]
    var body: some View {
        let on = totp?["enabled"] as? Bool == true
        SdCard(title: "Account security") {
            SdRow(title: "Change password", info: "Changing it signs you out on every other device.", icon: .key, first: true) {
                ClButton("Change", variant: .ghost, size: .sm) { sheet = .password }
            }
            SdRow(title: "Authenticator app", icon: .shieldCheck, tone: on ? .lume : .dim, badge: on ? AnyView(SdChip(text: "On", tone: .lume)) : nil) {
                if totp == nil { ClText("…", Cl.Roles.caption, tone: .tertiary) }
                else if on { ClButton("Disable", variant: .ghost, size: .sm) { sheet = .disable } }
                else { ClButton("Set up", size: .sm) { sheet = .setup } }
            }
            if on {
                SdRow(title: "Backup codes", value: "\(totp?["backup_codes_remaining"] as? Int ?? 0) left", icon: .backup) {
                    ClButton("Regenerate", variant: .ghost, size: .sm) { sheet = .regen }
                }
            }
        }
        // Flow G (flag on): passkeys, the second recovery factor beside the authenticator app.
        if Near.enabled { PasskeysCard() }
        SdCard(title: "Your devices", info: "Each device holds its own keys. Removing one signs it out at once and deletes messages still queued for it.") {
            ForEach(Array(pendingDevices.enumerated()), id: \.element.deviceId) { i, d in
                let mobile = ["android", "ios", "mobile"].contains { d.platform.lowercased().contains($0) }
                SdRow(title: d.deviceName.isEmpty ? "Unknown device" : d.deviceName,
                      value: platformLabel(d.platform) + " · " + (d.resetDueAt != nil ? "asked to reset your devices" : (d.expiresAt.map { pendingExpiry($0) } ?? "pending")),
                      icon: mobile ? smartphoneIcon : .screen, tone: .lume, first: i == 0, stacked: true,
                      badge: AnyView(SdChip(text: "Waiting for approval", tone: .lume))) {
                    HStack(spacing: 8) {
                        ClButton("Review", size: .sm) { reviewing = d }
                        ClButton(denying == d.deviceId ? "Denying…" : "Deny", variant: .ghost, size: .sm, enabled: denying == nil) {
                            denying = d.deviceId
                            Task { _ = try? await Core.shared.engine.denyPendingDevice(deviceId: d.deviceId); denying = nil; load() }
                        }
                    }
                }
            }
            if failed {
                SdRow(title: "Failed to load devices.", first: true) { ClButton("Retry", variant: .ghost, size: .sm) { load() } }
            } else if let list = devices {
                if list.isEmpty { ClText("No devices found.", Cl.Roles.caption, tone: .tertiary) }
                ForEach(Array(list.sorted { $0.current && !$1.current }.enumerated()), id: \.element.deviceId) { i, d in
                    let mobile = ["android", "ios", "mobile"].contains { d.platform.lowercased().contains($0) }
                    let status: String? = d.current ? "online now" : (presence[d.deviceId]?.1 == true ? "active now" : presence[d.deviceId]?.0 == true ? "connected" : (d.lastActiveOn ?? d.lastSeenAt).map { "Last active \($0.prefix(10))" })
                    let meta = [platformLabel(d.platform), status].compactMap { $0 }.joined(separator: " · ")
                    SdRow(title: d.deviceName.isEmpty ? "Unknown device" : d.deviceName, value: meta, icon: mobile ? smartphoneIcon : .screen, tone: d.current ? .lume : .dim, first: i == 0,
                          badge: d.current ? AnyView(SdChip(text: "This device", tone: .lume)) : nil) {
                        if !d.current { ClButton("Remove", variant: .ghost, size: .sm) { confirmRemove = d } }
                    }
                }
            } else {
                ClText("Loading…", Cl.Roles.caption, tone: .tertiary)
            }
        }
        if Near.enabled {
            // Proximity sign-in (flag on): the two "Link a device" rows become one; the page has Scan / Show my code / Type a code.
            SdCard {
                SdRow(title: NS.bTitle, icon: .scan, first: true) {
                    ClButton("Add", variant: .ghost, size: .sm) { Near.shared.addInitial = nil; Near.shared.addOpen = true }
                }
            }
        } else {
        SdCard(title: "Link a device") {
            SdRow(title: "Scan a sign-in code", icon: .scan, first: true) {
                ClButton("Scan", variant: .ghost, size: .sm) { LinkNav.shared.scan = true }
            }
            SdRow(title: "Show a code for a new device", icon: .share) {
                ClButton("Show", variant: .ghost, size: .sm) { LinkNav.shared.invite = true }
            }
        }
        }
        SdCard {
            SdRow(title: "Sign out everywhere else", info: "Every other device on your account is signed out at once. This phone stays signed in.", icon: .signOut, tone: .warm, first: true, stacked: true) {
                ClButton("Sign out others", variant: .ghost, size: .sm) { confirmOthers = true }
            }
            SdRow(title: "Refresh device list", icon: .refresh, tone: .dim) {
                ClButton("Refresh", variant: .ghost, size: .sm) { load() }
            }
        }
        if let note { ClText(note, Cl.Roles.bodySm, tone: .secondary) }
        Color.clear.frame(height: 0)
            .task { load(); loadTotp() }
            .onReceive(Core.shared.events) { e in
                if case let .ownDataChanged(slot) = e, slot == "device_trust" { load() }
                if case let .connection(state) = e, state == "Open" { load() }
            }
            .sheet(item: $reviewing) { d in ClPopupHost { ApproveSheet(device: d) { reviewing = nil; load() }.presentationDetents([.medium, .large]) } }
            .alert("Remove this device?", isPresented: Binding(get: { confirmRemove != nil }, set: { if !$0 { confirmRemove = nil } }), presenting: confirmRemove) { d in
                Button("Cancel", role: .cancel) {}
                Button("Remove device", role: .destructive) {
                    Task { do { try await Core.shared.engine.revokeDevice(deviceId: d.deviceId) } catch { note = errorText(error) }; load() }
                }
            } message: { _ in Text("It will be signed out immediately and any pending messages for it will be deleted.") }
            .alert("Sign out every other device?", isPresented: $confirmOthers) {
                Button("Cancel", role: .cancel) {}
                Button("Sign out others", role: .destructive) {
                    Task {
                        do { let n = try await Core.shared.engine.revokeOtherDevices(); note = "Signed out \(n) other device\(n == 1 ? "" : "s")." }
                        catch { note = errorText(error) }
                        load()
                    }
                }
            } message: { Text("Every other device on your account is signed out. This device stays signed in.") }
            .sheet(item: $sheet, onDismiss: { loadTotp() }) { s in ClPopupHost {
                Group {
                    switch s {
                    case .password: ChangePasswordSheet(totpEnabled: on) { done in sheet = nil; if done { note = "Password changed. Signed out of all other sessions."; load() } }
                    case .setup: TotpSetupSheet { sheet = nil }
                    case .disable:
                        EmailStepSheet(title: "Disable authenticator", body_: "After disabling, sign-in codes will be sent to your email instead.", requestPath: "/auth/2fa/totp/request-disable-code", confirm: "Disable", danger: true,
                                       submit: { code in _ = try await apiObj("POST", "/auth/2fa/totp/disable", ["email_code": code]); return nil }) { sheet = nil }
                    case .regen:
                        EmailStepSheet(title: "Regenerate backup codes", body_: "Your existing backup codes will be permanently revoked and replaced with 10 new ones.", requestPath: "/auth/2fa/totp/request-regen-code", confirm: "Regenerate",
                                       submit: { code in (try await apiObj("POST", "/auth/2fa/totp/regenerate-backup-codes", ["email_code": code]))["backup_codes"] as? [String] ?? [] }) { sheet = nil }
                    }
                }
                .presentationDetents([.large])
            } }
    }
    private func load() {
        Task {
            if let o = try? await apiObj("GET", "/devices/presence"), let arr = o["devices"] as? [[String: Any]] {
                var m: [String: (Bool, Bool)] = [:]
                for d in arr { if let id = d["device_id"] as? String { m[id] = (d["connected"] as? Bool ?? false, d["attentive"] as? Bool ?? false) } }
                presence = m
            }
        }
        Task { if let p = try? await Core.shared.engine.pendingDevices() { pendingDevices = p } }
        Task { do { devices = try await Core.shared.engine.devices(); failed = false } catch { failed = true } }
    }
    /// "expires in 4 min" for a pending request (desktop `formatCountdown`).
    private func pendingExpiry(_ iso: String) -> String {
        guard let t = ISO8601DateFormatter().date(from: iso) else { return "pending" }
        let left = Int(t.timeIntervalSinceNow)
        if left <= 0 { return "expired" }
        return "expires in " + (left < 90 ? "\(left)s" : left < 3600 ? "\(left / 60) min" : "\(left / 3600) h")
    }
    private func loadTotp() { Task { if let t = try? await apiObj("GET", "/auth/2fa/totp/status") { totp = t } } }
}

private struct SheetShell<Content: View>: View {
    @ViewBuilder var content: () -> Content
    var body: some View {
        ScrollView { VStack(alignment: .leading, spacing: 10) { content() }.padding(20) }
            .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

private func digits(_ s: String) -> String { String(s.filter(\.isNumber).prefix(6)) }

/// Backup codes, with Copy and the "I've saved…" acknowledgement desktop requires before Done.
private struct BackupCodesView: View {
    let codes: [String]
    let title: String
    let body_: String
    let onDone: () -> Void
    @State private var copied = false
    @State private var ack = false
    var body: some View {
        ClText(title, Cl.Roles.modalTitle)
        ClText(body_, Cl.Roles.body, tone: .secondary)
        VStack(alignment: .leading, spacing: 4) { ForEach(codes, id: \.self) { ClText($0, Cl.Roles.monoStrong) } }
            .padding(14).frame(maxWidth: .infinity, alignment: .leading)
            .background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 12)).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
        ClButton(copied ? "Copied" : "Copy codes", variant: .ghost, size: .sm, icon: .copy) { SecretPasteboard.copy(codes.joined(separator: "\n")); copied = true }
        ClToggle(isOn: $ack, label: "I've saved my new backup codes somewhere safe.")
        ClButton("Done", enabled: ack, fullWidth: true, action: onDone)
    }
}

/// TotpSettingsCard's disable / regenerate: an emailed 6-digit code, then the action.
private struct EmailStepSheet: View {
    let title: String
    let body_: String
    let requestPath: String
    let confirm: String
    var danger = false
    let submit: (String) async throws -> [String]?
    let onDone: () -> Void
    @State private var sent = false
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @State private var codes: [String]?
    var body: some View {
        SheetShell {
            if let c = codes {
                BackupCodesView(codes: c, title: "New backup codes", body_: "Your old codes are now invalid. Save these somewhere safe.", onDone: onDone)
            } else {
                ClText(title, Cl.Roles.modalTitle)
                ClText(body_, Cl.Roles.body, tone: .secondary)
                ClText(sent ? "A 6-digit code was sent to your email. Enter it to continue." : "Sending a verification code to your email…", Cl.Roles.bodySm, tone: .tertiary)
                ClInput(text: Binding(get: { code }, set: { code = digits($0); error = nil }), placeholder: "6-digit code", keyboard: .numberPad)
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, action: onDone)
                    ClButton(confirm, variant: danger ? .danger : .primary, enabled: code.count == 6 && !busy, loading: busy) {
                        Task {
                            busy = true
                            do { if let r = try await submit(code) { codes = r } else { onDone() } } catch { self.error = errorText(error); code = "" }
                            busy = false
                        }
                    }
                }
            }
        }
        .task { do { _ = try await apiObj("POST", requestPath); sent = true } catch { self.error = errorText(error) } }
    }
}

/// TotpSetupModal: email code → QR + secret → authenticator code → backup codes.
struct TotpSetupSheet: View {
    let onDone: () -> Void
    @State private var step = "email"
    @State private var sent = false
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @State private var secret = ""
    @State private var qr: UIImage?
    @State private var setupToken = ""
    @State private var codes: [String] = []
    var body: some View {
        SheetShell {
            switch step {
            case "email":
                ClText("Set up an authenticator", Cl.Roles.modalTitle)
                ClText(sent ? "We sent a 6-digit code to your email. Enter it to continue." : "Sending a verification code to your email…", Cl.Roles.body, tone: .secondary)
                ClInput(text: Binding(get: { code }, set: { code = digits($0); error = nil }), placeholder: "6-digit code", keyboard: .numberPad)
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, action: onDone)
                    ClButton("Continue", enabled: code.count == 6 && !busy, loading: busy) {
                        Task {
                            busy = true
                            do {
                                let r = try await apiObj("POST", "/auth/2fa/totp/setup", ["email_code": code])
                                secret = r["secret_b32"] as? String ?? ""; setupToken = r["setup_token"] as? String ?? ""
                                if let url = r["qr_data_url"] as? String, let b = url.split(separator: ",").last, let d = Data(base64Encoded: String(b)) { qr = UIImage(data: d) }
                                code = ""; step = "setup"
                            } catch { self.error = errorText(error); code = "" }
                            busy = false
                        }
                    }
                }
            case "setup":
                ClText("Scan this code", Cl.Roles.modalTitle)
                ClText("Open your authenticator app and scan the code, or enter the key by hand. Then type the 6-digit code it shows.", Cl.Roles.body, tone: .secondary)
                if let qr { Image(uiImage: qr).interpolation(.none).resizable().frame(width: 200, height: 200).padding(8).background(Color.white, in: RoundedRectangle(cornerRadius: 12)).frame(maxWidth: .infinity) }
                HStack(spacing: 8) {
                    ClText(stride(from: 0, to: secret.count, by: 4).map { i in String(secret.dropFirst(i).prefix(4)) }.joined(separator: " "), Cl.Roles.monoSm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading)
                    ClButton("Copy", variant: .ghost, size: .sm, icon: .copy) { SecretPasteboard.copy(secret) }
                }
                ClInput(text: Binding(get: { code }, set: { code = digits($0); error = nil }), placeholder: "Code from your app", keyboard: .numberPad)
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, action: onDone)
                    ClButton("Turn on", enabled: code.count == 6 && !busy, loading: busy) {
                        Task {
                            busy = true
                            do {
                                let r = try await apiObj("POST", "/auth/2fa/totp/enable", ["secret_b32": secret, "code": code, "setup_token": setupToken])
                                codes = r["backup_codes"] as? [String] ?? []; step = "codes"
                            } catch {
                                let m = errorText(error)
                                self.error = m.lowercased().contains("session expired") || m.lowercased().contains("start over") ? "Setup session expired. Close and reopen this dialog to start over." : m
                                code = ""
                            }
                            busy = false
                        }
                    }
                }
            default:
                BackupCodesView(codes: codes, title: "Save your backup codes", body_: "If you lose your phone, each of these signs you in once. They are shown only now.", onDone: onDone)
            }
        }
        .task { do { _ = try await apiObj("POST", "/auth/2fa/totp/request-setup-code"); sent = true } catch { self.error = errorText(error) } }
    }
}

/// ChangePasswordModal: verify (authenticator / backup code / email) → current + new password.
struct ChangePasswordSheet: View {
    let totpEnabled: Bool
    let onDone: (Bool) -> Void
    @State private var mode = ""
    @State private var emailSent = false
    @State private var code = ""
    @State private var token: String?
    @State private var current = ""
    @State private var next = ""
    @State private var confirm = ""
    @State private var logoutOthers = true
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        SheetShell {
            ClText("Change password", Cl.Roles.modalTitle)
            if let t = token {
                ClText("Identity verified. Choose a strong new password.", Cl.Roles.body, tone: .secondary)
                ClInput(text: $current, label: "Current password", secure: true)
                ClInput(text: $next, label: "New password", helper: "At least 8 characters. A long phrase beats symbols.", secure: true)
                ClInput(text: $confirm, label: "Confirm new password", error: !confirm.isEmpty && confirm != next ? "Passwords do not match" : nil, secure: true)
                ClToggle(isOn: $logoutOthers, label: "Sign out all other devices")
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost) { onDone(false) }
                    ClButton("Change password", enabled: !current.isEmpty && next.count >= 8 && next == confirm && !busy, loading: busy) {
                        Task {
                            busy = true
                            do { try await Core.shared.engine.changePassword(changeToken: t, current: current, newPassword: next, logoutOthers: logoutOthers); onDone(true) }
                            catch {
                                let m = errorText(error)
                                if m.range(of: "token.*invalid|expired|verify.*identity", options: [.regularExpression, .caseInsensitive]) != nil { token = nil; code = "" }
                                self.error = m
                            }
                            busy = false
                        }
                    }
                }
            } else {
                ClText(mode == "totp" ? "Enter the 6-digit code from your authenticator app." : mode == "backup" ? "Enter one of your backup codes." : emailSent ? "We sent a 6-digit code to your email." : "Sending a verification code to your email…", Cl.Roles.body, tone: .secondary)
                ClInput(text: Binding(get: { code }, set: { code = mode == "backup" ? String($0.prefix(24)) : digits($0); error = nil }),
                        placeholder: mode == "backup" ? "abcd-efgh-ijkl-mnop" : "6-digit code", keyboard: mode == "backup" ? .default : .numberPad)
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                if totpEnabled {
                    HStack(spacing: 6) {
                        ForEach([("totp", "Authenticator"), ("backup", "Backup code"), ("email", "Email")].filter { $0.0 != mode }, id: \.0) { m in
                            ClButton("Use \(m.1)", variant: .ghost, size: .sm) { switchMode(m.0) }
                        }
                    }
                }
                let ready = mode == "backup" ? code.trimmingCharacters(in: .whitespaces).count >= 6 : code.count == 6
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost) { onDone(false) }
                    ClButton("Continue", enabled: ready && !busy, loading: busy) {
                        Task {
                            busy = true
                            let key = mode == "totp" ? "totp_code" : mode == "backup" ? "backup_code" : "email_code"
                            do { token = try await apiObj("POST", "/auth/verify-change-code", [key: code.trimmingCharacters(in: .whitespaces)])["change_token"] as? String; if token == nil { error = "That code is invalid or expired." } }
                            catch { self.error = errorText(error); code = "" }
                            busy = false
                        }
                    }
                }
            }
        }
        .task { switchMode(totpEnabled ? "totp" : "email") }
    }
    private func switchMode(_ m: String) {
        mode = m; code = ""; error = nil
        if m == "email" && !emailSent {
            Task { do { _ = try await apiObj("POST", "/auth/request-password-change-code"); emailSent = true } catch { self.error = errorText(error) } }
        }
    }
}

/// Desktop DangerPane's dialog: password, then the authenticator code or an emailed code.
struct DeleteAccountSheet: View {
    let onDone: () -> Void
    @State private var password = ""
    @State private var code = ""
    @State private var totp: Bool?
    @State private var codeSent = false
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        SheetShell {
            ClText("Delete account", Cl.Roles.modalTitle)
            ClText("This permanently erases your account. It can't be undone.", Cl.Roles.body, tone: .secondary)
            ClInput(text: $password, label: "Confirm it's you", placeholder: "Your current password", secure: true)
            if totp == true {
                ClInput(text: $code, placeholder: "Authenticator code", keyboard: .numberPad)
            } else if totp == false {
                if codeSent { ClInput(text: $code, placeholder: "Code from your email", keyboard: .numberPad) }
                else {
                    ClButton("Email me a code", variant: .ghost, size: .sm) {
                        Task { do { try await Core.shared.engine.sendDeletionCode(); codeSent = true } catch { self.error = errorText(error) } }
                    }
                    ClText("Request a code to continue", Cl.Roles.caption, tone: .tertiary)
                }
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            let can = !busy && !password.isEmpty && totp != nil && !(totp == true && code.isEmpty) && !(totp == false && (!codeSent || code.isEmpty))
            HStack(spacing: 10) {
                ClButton("Cancel", variant: .ghost, action: onDone)
                ClButton("Delete forever", variant: .danger, enabled: can, loading: busy) {
                    Task {
                        busy = true
                        do { try await Core.shared.engine.deleteAccount(password: password, totpCode: totp == true ? code : nil, emailCode: totp == false ? code : nil) }
                        catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
        }
        .task { totp = (try? await Core.shared.engine.totpEnabled()) ?? false }
    }
}

/// The API's raw platform id as people say it (UT-N).
func platformLabel(_ p: String) -> String {
    switch p.lowercased() {
    case "android": return "Android"
    case "ios": return "iOS"
    case "win32", "windows": return "Windows"
    case "darwin", "mac", "macos": return "macOS"
    case "linux": return "Linux"
    default: return p
    }
}


/// A SECRET on the pasteboard (two-factor backup codes, the authenticator setup key; security review L-7): `localOnly` keeps it off Universal
/// Clipboard (other devices and the Mac never see it) and it expires after 60 seconds. Ordinary copies (ids, links, message text) use the
/// plain pasteboard. Written blind.
enum SecretPasteboard {
    static func copy(_ text: String) {
        UIPasteboard.general.setItems([[UIPasteboard.typeAutomatic: text]], options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(60)])
    }
}
