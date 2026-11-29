import SwiftUI
import UIKit
import UserNotifications

// Flow H on the EXISTING devices: "Someone is recovering your account" (Deny / It's me / Review -> details), the post-Deny result, and
// "A new device signed in with your passkey / password and authenticator" (Remove device / It's me). Behind CL_NEAR_SIGNIN.
// Nothing is shown from a push or an event payload alone: the pending alerts are read from `GET /devices/pending` (`recovery_alerts()`);
// the gateway event / the content-free wake only trigger the re-read (docs/handoff/near-core-3.md §2.4). Desktop twin: RecoveryAlertHost.tsx.

/// A `device:recovery_signin` event (sanitised, length-capped by the core).
struct RecoverySignin: Equatable, Identifiable {
    let deviceId: String
    let deviceName: String
    let platform: String
    /// `passkey` | `authenticator` | `authenticator_idle`.
    let method: String
    let atMs: Int64
    var id: String { deviceId }
    init(deviceId: String, deviceName: String, platform: String, method: String, atMs: Int64) {
        self.deviceId = deviceId; self.deviceName = deviceName; self.platform = platform; self.method = method; self.atMs = atMs
    }
    init?(json: String) {
        guard let d = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any], let id = d["device_id"] as? String, !id.isEmpty else { return nil }
        let at: Int64 = (d["at"] as? String).flatMap(isoDate).map { Int64($0.timeIntervalSince1970 * 1000) }
            ?? (d["at"] as? NSNumber).map { $0.int64Value } ?? Int64(Date().timeIntervalSince1970 * 1000)
        self.init(deviceId: id, deviceName: String((d["device_name"] as? String ?? "").prefix(64)), platform: String((d["platform"] as? String ?? "").prefix(32)),
                  method: d["method"] as? String ?? "passkey", atMs: at)
    }
}

/// Server v14 `account:passkey_changed` (sanitised by the core): a passkey was added to / removed from the account.
struct PasskeyChange: Equatable, Identifiable {
    let action: String
    let label: String
    let atMs: Int64
    var id: String { "\(action)-\(atMs)" }
    init(action: String, label: String, atMs: Int64) { self.action = action; self.label = label; self.atMs = atMs }
    /// nil for a malformed event, or one this device made itself (not announced back).
    init?(json: String, ownDeviceId: String?) {
        guard let d = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any], let action = d["action"] as? String, action == "added" || action == "removed" else { return nil }
        let by = (d["by_device_id"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        guard announcePasskeyChange(byDeviceId: by, ownDeviceId: ownDeviceId) else { return nil }
        self.action = action
        self.label = String((d["label"] as? String ?? "Passkey").prefix(64))
        self.atMs = (d["at"] as? String).flatMap(isoDate).map { Int64($0.timeIntervalSince1970 * 1000) } ?? Int64(Date().timeIntervalSince1970 * 1000)
    }
}

@MainActor
final class RecoveryAlerts: ObservableObject {
    static let shared = RecoveryAlerts()
    @Published private(set) var alerts: [RecoveryAlertFfi] = []
    @Published private(set) var signins: [RecoverySignin] = []
    @Published private(set) var changes: [PasskeyChange] = []
    @Published private(set) var itsMe: [String: Int64] = [:]
    /// "OK. “X” signs in at …" after It's me, for a few seconds.
    @Published var meNote: String?
    @Published var detail: RecoveryAlertFfi?
    /// The post-Deny result (device name).
    @Published var deniedResult: String?
    /// The removed-device result after "Remove device" on a passkey sign-in.
    @Published var removedResult = false
    private static let itsMeKey = "near_recovery_itsme"
    private var canned = false

    private var nowMs: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
    var visible: [RecoveryAlertFfi] { alerts.filter { itsMe[$0.deviceId] == nil } }

    func reload() async {
        guard Near.enabled, !canned, StorageGuard.problem == nil else { return }
        loadItsMe()
        if let a = try? await Core.shared.engine.recoveryAlerts() { alerts = a }
    }

    func onLive(name: String, json: String) {
        guard Near.enabled else { return }
        if name == "account:passkey_changed", let c = PasskeyChange(json: json, ownDeviceId: Core.shared.engine.deviceId()) {
            changes = Array((changes + [c]).suffix(3))
            return
        }
        guard name == "device:recovery_signin", let s = RecoverySignin(json: json) else { return }
        signins = Array((signins.filter { $0.deviceId != s.deviceId } + [s]).suffix(3))
    }

    func dismissChange(_ c: PasskeyChange) { changes.removeAll { $0 == c } }

    func deny(_ a: RecoveryAlertFfi) async -> String? {
        do {
            try await Core.shared.engine.recoveryDeny(deviceId: a.deviceId)
            detail = nil
            deniedResult = a.deviceName.isEmpty ? "the new device" : a.deviceName
            await reload()
            return nil
        } catch {
            let c = authCode(error)
            if c == "request_no_longer_pending" || c == "no_recovery_scheduled" { await reload(); return NS.hAlGone }
            return NS.hAlErr
        }
    }

    func itsMe(_ a: RecoveryAlertFfi) {
        let until = max(a.dueAtMs ?? 0, a.expiresAtMs ?? 0, nowMs + 24 * 3_600_000)
        itsMe = pruneItsMe(itsMe.merging([a.deviceId: until]) { $1 }, nowMs: nowMs)
        if let data = try? JSONSerialization.data(withJSONObject: itsMe), let s = String(data: data, encoding: .utf8) {
            try? Core.shared.engine.setSetting(key: Self.itsMeKey, value: s)
        }
        detail = nil
        let w = recoveryWhen(ms: a.dueAtMs ?? nowMs, nowMs: nowMs)
        meNote = NS.f(NS.hAlMeS, ("device", a.deviceName.isEmpty ? "the new device" : a.deviceName), ("time", w.time), ("day", w.day))
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [a.deviceId])
        Task { try? await Task.sleep(nanoseconds: 6_000_000_000); if meNote != nil { meNote = nil } }
    }

    /// The `security_alert` push was tapped: re-read, then open the details of the pending recovery (the passkey-sign-in banner shows by itself).
    func openReview() async {
        await reload()
        if let a = visible.first { detail = a }
    }

    func dismissSignin(_ s: RecoverySignin) { signins.removeAll { $0.deviceId == s.deviceId } }

    func removeSignin(_ s: RecoverySignin) async -> String? {
        do { try await Core.shared.engine.revokeDevice(deviceId: s.deviceId); dismissSignin(s); removedResult = true; return nil }
        catch { return NS.hPkRemoveErr }
    }

    private func loadItsMe() {
        guard let s = Core.shared.engine.setting(key: Self.itsMeKey), let d = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: NSNumber] else { return }
        itsMe = pruneItsMe(d.mapValues { $0.int64Value }, nowMs: nowMs)
    }

    #if DEBUG
    func debugSet(alerts: [RecoveryAlertFfi], signins: [RecoverySignin], detail: RecoveryAlertFfi? = nil, denied: String? = nil, removed: Bool = false, me: String? = nil) {
        canned = true; self.alerts = alerts; self.signins = signins; self.detail = detail; deniedResult = denied; removedResult = removed; meNote = me; itsMe = [:]
    }
    func debugChanges(_ c: [PasskeyChange]) { canned = true; changes = c }
    #endif
}

/// The wake handler's part (the second wake 2 h before due replaces the first: same id = the device id).
enum RecoveryAlertNotices {
    static func post() async {
        guard Near.enabled, let alerts = try? await Core.shared.engine.recoveryAlerts() else { return }
        let me = (Core.shared.engine.setting(key: "near_recovery_itsme")).flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: NSNumber] } ?? [:]
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        for a in alerts where me[a.deviceId] == nil {
            let w = recoveryWhen(ms: a.dueAtMs ?? now, nowMs: now)
            let c = UNMutableNotificationContent()
            c.title = NS.hAlNotifT
            c.body = NS.f(NS.hAlNotifB, ("device", a.deviceName.isEmpty ? "A new device" : a.deviceName), ("time", w.time), ("day", w.day))
            c.sound = .default
            if #available(iOS 15.0, *) { c.interruptionLevel = .timeSensitive }
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: a.deviceId, content: c, trigger: nil))
        }
    }
}

// MARK: - banners (inside DeviceTrustHost's top inset, above the other security alerts)

struct RecoveryAlertBanners: View {
    @ObservedObject private var m = RecoveryAlerts.shared
    @State private var errors: [String: String] = [:]
    @State private var busy: String?
    @State private var removeAsk: RecoverySignin?
    var body: some View {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        if !m.visible.isEmpty || !m.signins.isEmpty || !m.changes.isEmpty || m.meNote != nil {
            VStack(spacing: 8) {
                ForEach(m.visible, id: \.deviceId) { a in
                    let w = recoveryWhen(ms: a.dueAtMs ?? now, nowMs: now)
                    RecBanner(title: NS.hAlT, message: NS.f(NS.hAlS, ("device", a.deviceName.isEmpty ? "A new device" : a.deviceName), ("platform", alertPlatformWord(a.platform)),
                                                          ("time", w.time), ("day", w.day)), error: errors[a.deviceId]) {
                        HStack(spacing: 8) {
                            ClButton(NS.hAlDeny, variant: .danger, size: .sm, loading: busy == a.deviceId) { deny(a) }
                            ClButton(NS.hAlMe, variant: .ghost, size: .sm) { m.itsMe(a) }
                            ClButton(NS.hAlReview, variant: .link, size: .sm) { m.detail = a }
                        }
                    }
                }
                ForEach(m.changes) { c in
                    RecBanner(title: passkeyChangeTitle(c.action), message: NS.f(NS.gChangedS, ("label", c.label), ("when", agoWords(ms: c.atMs, nowMs: now))), error: nil) {
                        ClButton(NS.hAlMe, variant: .ghost, size: .sm) { m.dismissChange(c) }
                    }
                }
                ForEach(m.signins) { s in
                    RecBanner(title: s.method == "passkey" ? NS.hPkT : NS.hAuT,
                              message: NS.f(NS.hPkS, ("device", s.deviceName.isEmpty ? "A new device" : s.deviceName), ("platform", alertPlatformWord(s.platform)),
                                            ("when", agoWords(ms: s.atMs, nowMs: now))), error: errors[s.deviceId]) {
                        HStack(spacing: 8) {
                            ClButton(NS.hPkRemove, variant: .danger, size: .sm, loading: busy == s.deviceId) { removeAsk = s }
                            ClButton(NS.hAlMe, variant: .ghost, size: .sm) { m.dismissSignin(s) }
                        }
                    }
                }
                if let n = m.meNote { HintRow(text: n, icon: .shieldCheck) }
            }
            .padding(.horizontal, 10).padding(.top, 8)
            .alert(removeAsk.map { NS.f(NS.removeTitle, ("device", $0.deviceName.isEmpty ? "this device" : $0.deviceName)) } ?? "",
                   isPresented: Binding(get: { removeAsk != nil }, set: { if !$0 { removeAsk = nil } }), presenting: removeAsk) { s in
                Button(NS.cancel, role: .cancel) {}
                Button(NS.removeBtn, role: .destructive) { remove(s) }
            } message: { _ in Text(NS.removeBody) }
        }
    }

    private func deny(_ a: RecoveryAlertFfi) {
        busy = a.deviceId; errors[a.deviceId] = nil
        Task { @MainActor in errors[a.deviceId] = await m.deny(a); busy = nil }
    }
    private func remove(_ s: RecoverySignin) {
        busy = s.deviceId; errors[s.deviceId] = nil
        Task { @MainActor in errors[s.deviceId] = await m.removeSignin(s); busy = nil }
    }
}

private struct RecBanner<Actions: View>: View {
    let title: String
    let message: String
    var error: String?
    @ViewBuilder let actions: () -> Actions
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: .shieldAlert, size: 20, color: Cl.Colors.flash)
                VStack(alignment: .leading, spacing: 3) { ClText(title, Cl.Roles.rowTitle, tone: .careful); ClRich(text: message, role: Cl.Roles.caption, tone: .secondary) }
            }
            actions()
            if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.flash.opacity(0.6), lineWidth: 1))
        .accessibilityElement(children: .contain)
    }
}

// MARK: - sheets: details, post-Deny, removed

struct RecoveryAlertSheets: ViewModifier {
    @ObservedObject private var m = RecoveryAlerts.shared
    @State private var changePassword = false
    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { m.detail.map(AlertBox.init) }, set: { if $0 == nil { m.detail = nil } })) { b in
                ClPopupHost { RecoveryAlertDetail(alert: b.alert).presentationDetents([.large]) }
            }
            .sheet(isPresented: Binding(get: { m.deniedResult != nil }, set: { if !$0 { m.deniedResult = nil } })) {
                ClPopupHost {
                    Group {
                        if changePassword {
                            ChangePasswordSheet(totpEnabled: true) { _ in changePassword = false; m.deniedResult = nil }
                        } else {
                            PkSheetShell(title: NS.hAlDeniedT, sub: NS.f(NS.hAlDeniedS, ("device", m.deniedResult ?? "")), onClose: { m.deniedResult = nil }) {
                                ClButton(NS.hAlDeniedBtn, fullWidth: true) { changePassword = true }
                                ClButton(NS.close, variant: .ghost, fullWidth: true) { m.deniedResult = nil }
                            }
                        }
                    }.presentationDetents([.medium, .large])
                }
            }
            .sheet(isPresented: Binding(get: { m.removedResult }, set: { if !$0 { m.removedResult = false } })) {
                ClPopupHost {
                    PkSheetShell(title: NS.hPkRemovedT, sub: NS.hPkRemovedS, onClose: { m.removedResult = false }) {
                        ClButton(NS.done, fullWidth: true) { m.removedResult = false }
                    }.presentationDetents([.medium])
                }
            }
    }
    private struct AlertBox: Identifiable { let alert: RecoveryAlertFfi; var id: String { alert.deviceId } }
}

/// H-al-detail: the facts (as the new device reports them), the warning, Deny / It's me.
struct RecoveryAlertDetail: View {
    let alert: RecoveryAlertFfi
    @ObservedObject private var m = RecoveryAlerts.shared
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let started = alert.requestedAtMs.map { recoveryWhen(ms: $0, nowMs: now) }
        let gets = recoveryWhen(ms: alert.dueAtMs ?? now, nowMs: now)
        PkSheetShell(title: NS.hAlT, onClose: { m.detail = nil }) {
            VStack(spacing: 0) {
                Fact(k: NS.hAlKDevice, v: "“\(alert.deviceName.isEmpty ? "Unknown" : alert.deviceName)”")
                Fact(k: NS.hAlKType, v: alertPlatformWord(alert.platform))
                if let started { Fact(k: NS.hAlKStarted, v: "\(started.time) \(started.day)") }
                Fact(k: NS.hAlKGets, v: "\(gets.time) \(gets.day)", last: true)
            }
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: .warning, size: 18, color: Cl.Colors.flash)
                ClText(NS.hAlDetailWarn, Cl.Roles.bodySm, tone: .secondary)
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            ClButton(NS.hAlDeny, variant: .danger, loading: busy, fullWidth: true) {
                busy = true
                Task { @MainActor in error = await m.deny(alert); busy = false }
            }
            ClButton(NS.hAlMe, variant: .ghost, fullWidth: true) { m.itsMe(alert) }
        }
    }
    private struct Fact: View {
        let k: String
        let v: String
        var last = false
        var body: some View {
            VStack(spacing: 0) {
                HStack(alignment: .firstTextBaseline) {
                    ClText(k, Cl.Roles.bodySm, tone: .tertiary)
                    Spacer(minLength: 12)
                    ClText(v, Cl.Roles.bodyStrong, align: .trailing)
                }.padding(.horizontal, 14).padding(.vertical, 11)
                if !last { Rectangle().fill(Cl.Colors.border).frame(height: 1).padding(.leading, 14) }
            }
            .accessibilityElement(children: .combine)
        }
    }
}

/// Wires the alerts into the signed-in app: re-read on `device_trust` / reconnect / app active, record `device:recovery_signin`.
struct RecoveryAlertsHost: ViewModifier {
    @Environment(\.scenePhase) private var phase
    func body(content: Content) -> some View {
        if Near.enabled {
            content
                .modifier(RecoveryAlertSheets())
                .task { await RecoveryAlerts.shared.reload() }
                .task { while !Task.isCancelled { try? await Task.sleep(nanoseconds: 60_000_000_000); await RecoveryAlerts.shared.reload() } }
                .onChange(of: phase) { if $0 == .active { Task { await RecoveryAlerts.shared.reload() } } }
                .onReceive(Core.shared.events) { e in
                    if case let .ownDataChanged(slot) = e, slot == "device_trust" { Task { await RecoveryAlerts.shared.reload() } }
                    if case let .connection(state) = e, state == "Open" { Task { await RecoveryAlerts.shared.reload() } }
                    if case let .live(name, json) = e { RecoveryAlerts.shared.onLive(name: name, json: json) }
                }
        } else {
            content
        }
    }
}
