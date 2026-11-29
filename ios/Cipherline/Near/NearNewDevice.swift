import SwiftUI

/// Spec Q3 recommends dropping "Sign in as @name?"; the core (and the server design QR-1) still names the account before anything is persisted, so it stays
/// until the owner decides (as on Android). One constant turns it into an automatic `confirmIdentity`.
let confirmAccountOnNewDevice = true

/// Flag-on replacement for the sign-in screen (spec A): scanner first, "Show a code instead", then the session screens. The password sign-in and
/// recovery live behind `onRecovery` (today's screen) until the recovery lane lands. Twin of android/.../near/NearNewDevice.kt.
struct NearNewDeviceFlow: View {
    let onCreate: () -> Void
    let onRecovery: () -> Void
    let onSignedIn: () -> Void
    @ObservedObject private var near = Near.shared
    private enum First { case scan, show }
    @State private var mode = First.scan
    @State private var scanNote: String?
    @State private var sawApproved = false
    @State private var switchAsk = false
    @State private var signedInSent = false

    var body: some View {
        let s = near.state
        let screen = screenFor(phase: s.phase)
        content(s, screen)
            .onChange(of: s.phase) { phase in
                if screenFor(phase: phase) == .approved { sawApproved = true }
                if !signedInSent && s.role == "new_device" && [.transferring, .paused, .done].contains(screenFor(phase: phase)) { signedInSent = true; onSignedIn() }   // the app opens at once; any transfer continues as a banner
                if phase == "failed" && s.failure == "near_disabled" { onRecovery() }   // the server has proximity off: today's sign-in
                // The new device confirmed an account that differs from the one this phone holds: the core's failure code (no sentence matching).
                if phase == "failed" && s.failure == "account_switch_required" { switchAsk = true }
                if !confirmAccountOnNewDevice && screenFor(phase: phase) == .approved { near.confirmIdentity() }
            }
            .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
                Task {
                    do { _ = try await confirmAccountSwitch(); signedInSent = true; onSignedIn() }
                    catch { again(); scanNote = "Couldn’t finish signing in. Try again." }
                }
            }, onCancel: { Task { await Core.shared.engine.cancelAccountSwitch() }; again() })
            .onAppear { near.setUp() }
            .nearPermissionPopup()
    }

    private func again() { near.cancel(); scanNote = nil; sawApproved = false; mode = .scan }
    private func showCode() { mode = .show; near.start(.showCode(typed: true)) }

    @ViewBuilder private func content(_ s: NearStateFfi, _ screen: NearScreen) -> some View {
        if near.starting {
            NearFrame(onBack: { again() }, secure: true) { NearSpinner(text: NS.preparing) }
        } else {
            switch screen {
            case .preparing:
                NearFrame(onBack: { again() }, secure: mode == .show) { NearSpinner(text: NS.preparing) }
            case .showCode:
                NearFrame(onBack: { again() }, secure: true) { ShowCodeBody(s: s, onScan: { again() }, onRecovery: onRecovery) }
            case .checking:
                NearFrame(secure: true) { CheckingBody(s: s, newDevice: true, onCancel: { again() }) }
            case .awaitApproval:
                NearFrame(secure: true) {
                    let dev = s.peerLabel ?? "your other device"
                    CalmHeader(title: NS.f(NS.nWaitTitle, ("approver", dev)), message: NS.f(NS.nWaitBody, ("approver", dev)), broken: false, right: platformIcon(s.peerPlatform))
                    if let p = s.proven { ProofLine(proven: p) }
                    ClButton(NS.cancel, variant: .ghost, fullWidth: true) { again() }
                }
            case .approving:
                NearFrame { NearSpinner(text: NS.signing) }
            case .approved:
                NearFrame { ConfirmAccountBody(s: s, onYes: { near.confirmIdentity() }, onNo: { near.rejectIdentity() }) }
            case .transferring, .paused, .done:
                NearFrame { NearSpinner(text: NS.signing) }
            case .refused:
                NearFrame {
                    switch s.refusal {
                    case "no_proximity": RefusalBody(s: s, newDevice: true, onRetry: { again() }, onRecovery: onRecovery)
                    case "denied": Terminal(title: NS.declinedTitle, message: NS.declinedBody, button: NS.declinedBtn) { again() }
                    case "locked": Terminal(title: NS.burnedTitle, message: NS.burnedBody, button: NS.declinedBtn) { again() }
                    default: Terminal(title: NS.lostTitle, message: NS.lostBody, button: NS.tryAgain) { again() }
                    }
                }
            case .expired:
                NearFrame { Terminal(title: "That code expired", message: "Show a new code and try again.", button: NS.declinedBtn) { again() } }
            case .failed:
                NearFrame {
                    switch s.failure {
                    case "network" where sawApproved: Terminal(title: "Couldn’t finish signing in", message: "Approved, but this device couldn’t finish. Check your connection and try again.", button: NS.tryAgain) { again() }
                    case "network": Terminal(title: NS.offlineTitle, message: NS.offlineBody, button: NS.tryAgain) { again() }
                    case "timeout", "no_answer", "session_gone": Terminal(title: NS.lostTitle, message: NS.lostBody, button: NS.declinedBtn) { again() }
                    default: Terminal(title: NS.errorTitle, message: (s.message?.count ?? 0) > 12 ? s.message : NS.errorBody, button: NS.tryAgain) { again() }
                    }
                }
            case .none, .scanning, .cancelled:
                if mode == .show { NearFrame(onBack: { again() }, secure: true) { NearSpinner(text: NS.preparing) } }
                else { firstScreen }
            }
        }
    }

    // MARK: first screen

    @ViewBuilder private var firstScreen: some View {
        NearFrame(brand: true) {
            ClText(NS.aTitle, Cl.Roles.title, align: .center).accessibilityAddTraits(.isHeader)
            ClRich(text: NS.aSub, role: Cl.Roles.bodySm, tone: .secondary, align: .center)
            NearScanner { text in
                Near.shared.start(.scanInvite(text)) { _ in scanNote = classifyNearText(text) == .cipherline ? NS.newDeviceCode : NS.notOurs }
            }
            if let scanNote { ClRich(text: scanNote, role: Cl.Roles.bodySm, tone: .secondary, align: .center) }
            ClText(NS.otherPhone, Cl.Roles.caption, tone: .tertiary)
            ClButton(NS.showInstead, variant: .ghost, fullWidth: true, icon: NearIcons.smartphone) { showCode() }
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
            HStack(spacing: 4) { ClText(NS.recoveryLead, Cl.Roles.bodySm, tone: .secondary); ClButton(NS.recoveryLink + " →", variant: .link, size: .sm, action: onRecovery) }
            HStack(spacing: 4) { ClText(NS.createLead, Cl.Roles.bodySm, tone: .secondary); ClButton(NS.createBtn, variant: .link, size: .sm, action: onCreate) }
            #if DEBUG
            DevPaste { text in Near.shared.start(.scanInvite(text)) { _ in scanNote = NS.notOurs } }
            #endif
        }
    }
}

private struct Terminal: View {
    let title: String
    let message: String?
    let button: String
    let action: () -> Void
    var body: some View {
        VStack(spacing: 14) {
            CalmHeader(title: title, message: message)
            ClButton(button, fullWidth: true, action: action)
        }.padding(.top, 20)
    }
}

private struct ShowCodeBody: View {
    let s: NearStateFfi
    let onScan: () -> Void
    let onRecovery: () -> Void
    var body: some View {
        ClText(NS.showTitle, Cl.Roles.title, align: .center).accessibilityAddTraits(.isHeader)
        ClRich(text: NS.showSub, role: Cl.Roles.bodySm, tone: .secondary, align: .center)
        if let qr = s.code?.qrText {
            NearCodeTile(text: qr, size: 270)
                .onAppear { nearLogQr(qr) }.onChange(of: qr) { nearLogQr($0) }
        }
        ClText(NS.showNear, Cl.Roles.bodySm, tone: .secondary, align: .center)
        if let code = s.code?.typedCode {
            HStack(spacing: 4) {
                ClText("Can’t scan? Type", Cl.Roles.bodySm, tone: .tertiary)
                ClText(typedDisplay(code), Cl.Roles.monoStrong)
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                    .accessibilityLabel("Typed code: \(typedSpelled(code))")
                ClText("there.", Cl.Roles.bodySm, tone: .tertiary)
            }
        }
        ClButton(NS.showBack, variant: .ghost, fullWidth: true, icon: .scan, action: onScan)
        HStack(spacing: 4) { ClText(NS.recoveryLead, Cl.Roles.bodySm, tone: .secondary); ClButton(NS.recoveryLink + " →", variant: .link, size: .sm, action: onRecovery) }
    }
}

/// DEBUG builds only: the simulator has no camera and the QR is on this screen, so the payload goes to the log for the peer driver.
func nearLogQr(_ text: String) {
    #if DEBUG
    NSLog("CL_NEAR_QR %@", text)
    #endif
}

struct ConfirmAccountBody: View {
    let s: NearStateFfi
    let onYes: () -> Void
    let onNo: () -> Void
    var body: some View {
        let id = s.identity
        let tag = (id?.username ?? "") + (id?.discriminator.map { "#" + String(format: "%04d", $0) } ?? "")
        let by = (id?.approvedByDeviceName).flatMap { $0.isEmpty ? nil : $0 } ?? "Another device"
        VStack(spacing: 14) {
            CalmHeader(title: "Sign in as \(tag)?", message: "\(by) approved this sign-in. Continue only if this is your account.", broken: false, right: platformIcon(s.peerPlatform))
            ClButton("Continue as \(tag)", fullWidth: true, action: onYes)
            ClButton("This isn’t my account", variant: .danger, fullWidth: true, action: onNo)
        }
    }
}
