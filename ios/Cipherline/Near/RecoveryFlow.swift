import SwiftUI
import UIKit
import UserNotifications

// Flow H on the NEW device ("No other device? Use recovery"): H-start, passkey, H-pw, H-totp, H-wait (24 h, survives a relaunch, local
// notification when due), H-done and every end state. The core owns the state machine (`RecoveryStateFfi`, docs/handoff/near-core-3.md §2.3);
// `recoveryScreen` (RecoveryLogic.swift, unit-tested) maps it to a screen. Behind CL_NEAR_SIGNIN. Desktop twin: components/near/RecoveryFlow.tsx.

/// The core's recovery state for the UI (one listener per engine).
final class Recovery: ObservableObject {
    static let shared = Recovery()
    @Published private(set) var state = Recovery.blank()
    private var configured: ObjectIdentifier?
    private let listener = Listener()
    static func blank(_ phase: String = "idle") -> RecoveryStateFfi {
        RecoveryStateFfi(phase: phase, rev: 0, route: nil, codeKind: nil, passkeyOptionsJson: nil, deviceId: nil, isRecovery: false, startedMs: nil, dueAtMs: nil,
                         expiresAtMs: nil, remainingS: nil, ready: false, approvalCode: nil, completedBy: nil, offerSignOutOthers: false, email: nil, errorCode: nil,
                         errorMessage: nil, retryAfterS: nil)
    }
    private final class Listener: RecoveryListener {
        func onState(state: RecoveryStateFfi) { DispatchQueue.main.async { Recovery.shared.apply(state) } }
    }
    private var engine: ClEngine? { StorageGuard.problem == nil ? Core.shared.engine : nil }

    func setUp() {
        guard Near.enabled, let e = engine else { return }
        #if DEBUG
        if UserDefaults.standard.string(forKey: "nearscreen") != nil { return }
        #endif
        let id = ObjectIdentifier(e)
        if configured == id { return }
        configured = id
        e.recoverySetListener(listener: listener)
        state = e.recoveryState()
    }
    private func apply(_ s: RecoveryStateFfi) {
        #if DEBUG
        if UserDefaults.standard.string(forKey: "nearscreen") != nil { return }
        #endif
        state = s
        RecoveryNotice.sync(s)
    }
    /// A wait (or an unapproved device) is stored: relaunch lands on the wait screen, not on today's "approve this device".
    var hasWait: Bool { state.phase == "waiting" }
    #if DEBUG
    func debugState(_ s: RecoveryStateFfi) { state = s }
    #endif
}

/// The local "your recovery wait is over" notification (the waiting device gets no pushes before it is approved).
enum RecoveryNotice {
    static let id = "cl.recovery.due"
    static func sync(_ s: RecoveryStateFfi) {
        let c = UNUserNotificationCenter.current()
        guard s.phase == "waiting", s.isRecovery, let due = s.dueAtMs,
              let delay = recoveryNotificationDelay(dueMs: due, nowMs: Int64(Date().timeIntervalSince1970 * 1000)) else {
            if s.phase != "waiting" { c.removePendingNotificationRequests(withIdentifiers: [id]) }
            return
        }
        c.requestAuthorization(options: [.alert, .sound]) { ok, _ in
            guard ok else { return }
            let n = UNMutableNotificationContent()
            n.title = NS.hWaitNotifT; n.body = NS.hWaitNotifB; n.sound = .default
            c.add(UNNotificationRequest(identifier: id, content: n, trigger: UNTimeIntervalNotificationTrigger(timeInterval: delay, repeats: false)))
        }
    }
}

struct RecoveryFlowView: View {
    /// Leave recovery (back to the proximity first screen, or sign out when resumed after a relaunch).
    let onBack: () -> Void
    var onForgot: (() -> Void)? = nil
    /// The device is signed in and approved: open the app.
    let onSignedIn: () -> Void
    var initialLocal: RecoveryLocal = .start
    /// DEBUG gallery: the "Cancel recovery?" confirmation open / the wait offline / a backup code / a local line.
    var cannedCancelAsk = false
    var cannedOffline = false
    var cannedBackup = false
    var cannedError: String? = nil
    @ObservedObject private var rec = Recovery.shared
    @State private var local = RecoveryLocal.start
    @State private var identifier = ""
    @State private var password = ""
    @State private var code = ""
    @State private var backup = false
    @State private var busy = false
    /// A local line (platform sheet cancelled / unsupported / network) shown until the next action.
    @State private var localError: String?
    /// The core's error of this `rev` was already acted on (the person moved on): hide it.
    @State private var clearedRev: UInt64 = 0
    @State private var cancelAsk = false
    @State private var offline = false
    @State private var now = Date()
    @State private var openedWait = false
    @State private var attempted = false
    @State private var signOutAsk = false
    @State private var note: String?
    /// `account_switch_required`: this phone still holds another account; confirm, wipe it, then the same step runs again.
    @State private var switchAsk = false
    @State private var lastBegin: (() async throws -> Void)?
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let s = rec.state
        let screen = recoveryScreen(phase: s.phase, errorCode: s.errorCode, codeKind: s.codeKind, isRecovery: s.isRecovery, notice: s.notice, local: local)
        let coreErr = s.rev > clearedRev ? recoveryErrorText(s.errorCode) : nil
        content(s, screen, err: localError ?? coreErr)
            .onAppear { rec.setUp(); local = initialLocal; cancelAsk = cannedCancelAsk; offline = cannedOffline; backup = cannedBackup; localError = cannedError }
            .task(id: s.passkeyOptionsJson) { await runPasskey(s) }
            .task(id: screen == .wait || screen == .approveWait) { await poll(screen) }
            .onChange(of: screen) { sc in
                // An ordinary pending request after a recovery attempt: ask the server to start the recovery wait (POST reset-request).
                if sc == .approveWait && attempted && !openedWait { openedWait = true; act { try await engine.recoveryOpenWait() } }
            }
            .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
                Task { @MainActor in
                    do { try await wipePreviousAccount(); clear(); if let f = lastBegin { act(f) } } catch { localError = errorText(error) }
                }
            }, onCancel: { clear() })
    }

    // MARK: screens

    @ViewBuilder private func content(_ s: RecoveryStateFfi, _ screen: RecoveryScreen, err: String?) -> some View {
        switch screen {
        case .start:
            NearFrame(onBack: onBack) { StartBody(error: err, busy: busy, onPasskey: startPasskey, onPassword: { clear(); local = .password }) }
        case .password:
            NearFrame(onBack: { clear(); local = .start }) {
                Header(icon: .key, title: NS.hPwTitle)
                ClInput(text: $identifier, label: NS.hPwUser, keyboard: .emailAddress, contentType: .username)
                ClInput(text: $password, label: NS.hPwPass, error: err, secure: true, contentType: .password)
                ClButton(NS.cont, enabled: !identifier.trimmingCharacters(in: .whitespaces).isEmpty && !password.isEmpty, loading: busy, fullWidth: true) {
                    attempted = true
                    let id = identifier.trimmingCharacters(in: .whitespaces), pw = password
                    let f: () async throws -> Void = { try await engine.recoveryBeginPassword(identifier: id, password: pw) }
                    lastBegin = f; act(f)
                }
                if let onForgot { ClButton(NS.hPwForgot, variant: .link, action: onForgot) }
            }
        case .code:
            NearFrame(onBack: { clear(); engine.recoveryReset(); local = .password; code = "" }) {
                Header(icon: .shieldCheck, title: NS.hTotpTitle, sub: backup ? NS.hTotpBackupSub : NS.hTotpSub)
                if backup {
                    ClInput(text: Binding(get: { code }, set: { v in code = String(v.filter { $0.isLetter || $0.isNumber || $0 == "-" }.prefix(19)); clear() }),
                            label: NS.hTotpBackup, error: err, keyboard: .asciiCapable, plain: true)
                } else {
                    AuthNote(text: err, error: true)
                    CodeSlots(code: $code, enabled: !busy, error: err != nil) { _ in submitCode() }
                }
                ClButton(NS.cont, enabled: code.count >= 6, loading: busy, fullWidth: true) { submitCode() }
                ClButton(backup ? NS.hTotpUseApp : NS.hTotpBackup, variant: .link) { backup.toggle(); code = ""; clear() }
            }
        case .passkey:
            NearFrame(onBack: { engine.recoveryReset(); clear() }) { NearSpinner(text: NS.gHandoff) }
        case .working:
            NearFrame { NearSpinner(text: NS.hWorking) }
        case .wait:
            NearFrame { WaitBody(s: s, now: now, offline: offline, error: err, busy: busy, onCancel: { cancelAsk = true }) }
                .alert(NS.hWaitCancelT, isPresented: $cancelAsk) {
                    Button(NS.hWaitKeep, role: .cancel) {}
                    Button(NS.hWaitCancel, role: .destructive) { cancelRecovery() }
                } message: { Text(NS.hWaitCancelS) }
        case .approveWait:
            NearFrame {
                Header(icon: .shieldCheck, title: NS.hApproveTitle, sub: NS.hApproveBody)
                if let c = s.approvalCode, !c.isEmpty {
                    ClText(String(c.prefix(3)) + " " + String(c.dropFirst(3)), Cl.Roles.display, tone: .accent, align: .center)
                        .frame(maxWidth: .infinity).padding(.vertical, 14)
                        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                        .accessibilityLabel("Code \(c.map(String.init).joined(separator: " "))")
                }
                if recoveryLimited(notice: s.notice, errorCode: s.errorCode) {
                    ClText(NS.hLimitTitle, Cl.Roles.rowTitle, align: .center)
                    ClText(NS.hLimitBody, Cl.Roles.bodySm, tone: .secondary, align: .center)
                } else {
                    if let err { ClText(err, Cl.Roles.bodySm, tone: .careful) }
                    ClButton(NS.hLostDevices, variant: .ghost, loading: busy, fullWidth: true) { openedWait = true; act { try await engine.recoveryOpenWait() } }
                }
                ClButton(NS.hBackToSignIn, variant: .link, fullWidth: true) { cancelRecovery() }
            }
        case .done:
            NearFrame { DoneBody(s: s, note: note, onRestore: { finish(restore: true) }, onContinue: { finish(restore: false) }, onSignOutOthers: { signOutAsk = true }) }
                .alert(NS.hDoneSignOutAsk, isPresented: $signOutAsk) {
                    Button(NS.cancel, role: .cancel) {}
                    Button(NS.hDoneSignOutOthers, role: .destructive) {
                        Task { do { let n = try await engine.revokeOtherDevices(); note = NS.f(NS.hDoneSignedOut, ("n", "\(n)")) } catch { note = errorText(error) } }
                    }
                } message: { Text(NS.hDoneSignOutBody) }
        case .denied:
            NearFrame { EndBody(icon: .shieldAlert, title: NS.hDeniedTitle, message: NS.hDeniedBody, button: NS.hDeniedBtn, action: cancelRecovery) }
        case .neither:
            NearFrame(onBack: cancelRecovery) { EndBody(icon: .key, title: NS.hNeitherTitle, message: NS.hNeitherBody, button: NS.hBackToSignIn, action: cancelRecovery) }
        case .noAuth:
            NearFrame(onBack: cancelRecovery) {
                EndBody(icon: .key, title: NS.hNoAuthTitle, message: NS.hNoAuthBody, button: NS.hBackToSignIn, action: cancelRecovery)
                ClButton(NS.hOptPkT, variant: .ghost, fullWidth: true) { engine.recoveryReset(); local = .start; startPasskey() }
            }
        case .cooldown:
            NearFrame(onBack: cancelRecovery) {
                EndBody(icon: .clock, title: NS.hCooldownTitle, message: NS.hCooldownBody, button: NS.hBackToSignIn, action: cancelRecovery)
                if let until = s.deniedUntilMs, until > Int64(Date().timeIntervalSince1970 * 1000) {
                    let w = recoveryWhen(ms: until, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
                    ClRich(text: NS.f(NS.hCooldownUntil, ("time", w.time), ("day", w.day)), role: Cl.Roles.bodySm, tone: .secondary, align: .center)
                } else if let r = s.retryAfterS, r > 0 {
                    let w = recoveryWhen(ms: Int64(Date().timeIntervalSince1970 * 1000) + Int64(r) * 1000, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
                    ClRich(text: NS.f(NS.hCooldownWhen, ("time", w.time), ("day", w.day)), role: Cl.Roles.bodySm, tone: .secondary, align: .center)
                }
            }
        case .superseded:
            // v12 `stopped_device_active`: one of the person's devices was used, so the wait stopped. "Start a new recovery" = the server's reset-request again.
            NearFrame {
                EndBody(icon: .shieldCheck, title: NS.hSupersededTitle, message: NS.hSupersededBody, button: NS.hSupersededAgain) { openedWait = true; act { try await engine.recoveryOpenWait() } }
                ClButton(NS.hBackToSignIn, variant: .link, fullWidth: true) { cancelRecovery() }
            }
        case .ended:
            NearFrame { EndBody(icon: .shieldAlert, title: NS.hEndedTitle, message: NS.hEndedBody, button: NS.hExpiredBtn) { restart() } }
        case .expired:
            NearFrame { EndBody(icon: .clock, title: NS.hExpiredTitle, message: NS.hExpiredBody, button: NS.hExpiredBtn) { restart() } }
        }
    }

    // MARK: actions

    private func clear() { localError = nil; clearedRev = rec.state.rev }

    /// Runs a core call. Its refusal also lands in the state's `error_code` (shown from there); only a network failure is kept locally.
    private func act(_ f: @escaping () async throws -> Void) {
        guard !busy else { return }
        busy = true; localError = nil
        Task { @MainActor in
            do { try await f() } catch {
                if authCode(error) == "account_switch_required" { switchAsk = true }
                else if authCode(error) == "network" { localError = NS.hErrOffline }
                else if recoveryErrorText(rec.state.errorCode) == nil && rec.state.errorCode == nil { localError = recoveryErrorText(authCode(error)) }
            }
            busy = false
        }
    }

    private func startPasskey() {
        clear(); attempted = true
        let f: () async throws -> Void = { try await engine.recoveryBeginPasskey(identifier: nil) }
        lastBegin = f; act(f)
    }

    /// `needs_passkey`: hand the options to the platform sheet, then the response to the core.
    private func runPasskey(_ s: RecoveryStateFfi) async {
        guard s.phase == "needs_passkey", let json = s.passkeyOptionsJson else { return }
        #if DEBUG
        if UserDefaults.standard.string(forKey: "nearscreen") != nil { return }
        #endif
        do {
            let response = try await PasskeyPlatform.shared.assert(optionsJson: json)
            act { try await engine.recoveryPasskeyFinish(responseJson: response) }
        } catch {
            engine.recoveryReset()
            localError = recoveryErrorText(authCode(error))
        }
    }

    private func submitCode() {
        guard code.count >= 6 else { return }
        let c = code, b = backup
        act { try await engine.recoverySubmitCode(code: c, isBackup: b) }
        Task { try? await Task.sleep(nanoseconds: 600_000_000); if rec.state.errorCode == "code_invalid" { code = "" } }
    }

    /// While a wait is on screen: ask the server every 3 s (a due recovery completes on THIS call), and keep the countdown moving.
    private func poll(_ screen: RecoveryScreen) async {
        guard screen == .wait || screen == .approveWait else { return }
        #if DEBUG
        if UserDefaults.standard.string(forKey: "nearscreen") != nil { return }
        #endif
        while !Task.isCancelled {
            do { _ = try await engine.recoveryRefresh(); offline = false } catch { if authCode(error) == "network" { offline = true } }
            now = Date()
            try? await Task.sleep(nanoseconds: recoveryPollSeconds(offline: offline) * 1_000_000_000)
        }
    }

    private func cancelRecovery() {
        busy = true
        Task { @MainActor in
            do { try await engine.recoveryCancel(); busy = false; RecoveryNotice.sync(Recovery.blank()); onBack() }
            catch { busy = false; localError = NS.hWaitCancelErr }
        }
    }

    private func restart() {
        Task { @MainActor in try? await engine.recoveryCancel(); engine.recoveryReset(); clear(); local = .start; openedWait = false; attempted = false; password = ""; code = "" }
    }

    private func finish(restore: Bool) {
        engine.recoveryReset()
        onSignedIn()
        if restore { DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { Near.shared.openStorage = true } }
    }
}

// MARK: - pieces

private struct Header: View {
    let icon: ClIcon
    let title: String
    var sub: String?
    var body: some View {
        VStack(spacing: 12) {
            SdTile(icon: icon, tone: .lume).accessibilityHidden(true)
            ClText(title, Cl.Roles.display, align: .center).accessibilityAddTraits(.isHeader)
            if let sub { ClRich(text: sub, role: Cl.Roles.body, tone: .secondary, align: .center) }
        }.frame(maxWidth: .infinity).padding(.top, 8)
    }
}

/// A full-width choice card (H-start options).
struct OptionCard: View {
    let icon: ClIcon
    let title: String
    let sub: String
    var enabled = true
    let action: () -> Void
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        Button(action: action) {
            HStack(alignment: .top, spacing: 12) {
                SdTile(icon: icon, tone: .lume)
                VStack(alignment: .leading, spacing: 3) {
                    ClText(title, Cl.Roles.rowTitle)
                    ClText(sub, Cl.Roles.caption, tone: .secondary)
                }.frame(maxWidth: .infinity, alignment: .leading)
                ClIconView(icon: .chevronRight, size: 18, color: Cl.Colors.faint).padding(.top, 8)
            }
            .padding(14).frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
            .background(Cl.Colors.deep, in: shape).overlay(shape.strokeBorder(Cl.Colors.border, lineWidth: 1))
            .contentShape(shape)
        }
        .buttonStyle(.plain).disabled(!enabled).opacity(enabled ? 1 : 0.55)
        .accessibilityElement(children: .combine).accessibilityAddTraits(.isButton)
    }
}

private struct StartBody: View {
    let error: String?
    let busy: Bool
    let onPasskey: () -> Void
    let onPassword: () -> Void
    var body: some View {
        Header(icon: .key, title: NS.hStartTitle, sub: NS.hStartBody)
        OptionCard(icon: .biometric, title: NS.hOptPkT, sub: NS.hOptPkS, enabled: !busy, action: onPasskey)
        OptionCard(icon: .key, title: NS.hOptPwT, sub: NS.hOptPwS, enabled: !busy, action: onPassword)
        if let error { ClText(error, Cl.Roles.bodySm, tone: .careful, align: .center) }
        if busy { ProgressView().tint(Cl.Colors.lume) }
        HintRow(text: NS.hWhat, icon: .backup)
    }
}

private struct WaitBody: View {
    let s: RecoveryStateFfi
    let now: Date
    let offline: Bool
    let error: String?
    let busy: Bool
    let onCancel: () -> Void
    var body: some View {
        let nowMs = Int64(now.timeIntervalSince1970 * 1000)
        Header(icon: .clock, title: NS.hWaitTitle)
        if let due = s.dueAtMs {
            let left = recoveryLeft(dueMs: due, nowMs: nowMs)
            let w = recoveryWhen(ms: due, nowMs: nowMs)
            if s.ready || due <= nowMs {
                NearSpinner(text: NS.hWorking)
            } else {
                ClText(NS.f(NS.hWaitLeft, ("h", "\(left.h)"), ("m", "\(left.m)")), Cl.Roles.display, tone: .accent, align: .center)
                    .accessibilityAddTraits(.updatesFrequently)
                ClRich(text: NS.f(NS.hWaitWhen, ("time", w.time), ("day", w.day)), role: Cl.Roles.body, tone: .secondary, align: .center)
                ProgressView(value: recoveryProgress(startedMs: s.startedMs, dueMs: due, nowMs: nowMs)).tint(Cl.Colors.lume)
                    .accessibilityLabel(NS.hWaitTitle)
            }
            HintRow(text: NS.hWaitWhat, icon: .shieldCheck)
            if passkeyWait(route: s.route, isRecovery: s.isRecovery) { HintRow(text: NS.hWaitPk, icon: .key) }
            ClText(NS.f(NS.hWaitClose, ("time", "\(w.time) \(w.day)")), Cl.Roles.bodySm, tone: .tertiary, align: .center)
        } else {
            NearSpinner(text: NS.hWorking)
        }
        if offline { HintRow(text: NS.hWaitOffline, icon: .offline) }
        if let error { ClText(error, Cl.Roles.bodySm, tone: .careful, align: .center) }
        ClButton(NS.hWaitCancel, variant: .ghost, loading: busy, fullWidth: true, action: onCancel)
    }
}

private struct DoneBody: View {
    let s: RecoveryStateFfi
    let note: String?
    let onRestore: () -> Void
    let onContinue: () -> Void
    let onSignOutOthers: () -> Void
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        Header(icon: .shieldCheck, title: NS.hDoneTitle, sub: NS.hDoneBody)
        VStack(alignment: .leading, spacing: 10) {
            ClRich(text: NS.hDoneBack, role: Cl.Roles.bodySm, tone: .secondary)
            ClRich(text: NS.hDoneNotBack, role: Cl.Roles.bodySm, tone: .secondary)
            ClText(NS.hDoneIdentity, Cl.Roles.caption, tone: .tertiary)
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.deep, in: shape).overlay(shape.strokeBorder(Cl.Colors.border, lineWidth: 1))
        ClButton(NS.hDoneRestore, fullWidth: true, action: onRestore)
        ClButton(NS.hDoneContinue, variant: .ghost, fullWidth: true, action: onContinue)
        if s.offerSignOutOthers { ClButton(NS.hDoneSignOutOthers, variant: .link, fullWidth: true, action: onSignOutOthers) }
        if let note { ClText(note, Cl.Roles.bodySm, tone: .secondary, align: .center) }
    }
}

private struct EndBody: View {
    let icon: ClIcon
    let title: String
    let message: String
    let button: String
    let action: () -> Void
    var body: some View {
        Header(icon: icon, title: title, sub: message)
        ClButton(button, fullWidth: true, action: action).padding(.top, 6)
    }
}

/// After a relaunch with a stored wait (or an unapproved device), with the flag on: the recovery screens instead of today's
/// "Approve this device". Leaving signs this device out (the request is withdrawn, so the other devices stop being alerted).
struct RecoveryResumeView: View {
    let onApproved: () -> Void
    let onSignOut: () -> Void
    var body: some View {
        RecoveryFlowView(onBack: onSignOut, onSignedIn: onApproved)
            .task {
                // The state rebuilds from the store with no network; the refresh fills in the rest (and completes a due wait).
                _ = try? await Core.shared.engine.recoveryRefresh()
            }
    }
}
