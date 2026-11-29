import SwiftUI

/// Settings › Security & devices › Add a device, and the general scanner's hand-off (spec B). Twin of android/.../near/NearApprover.kt.
struct NearAddDevicePage: View {
    var initial: String?
    let onClose: () -> Void
    @ObservedObject private var near = Near.shared
    @State private var tab = 0          // 0 scan, 1 show my code, 2 type
    @State private var note: String?
    @State private var typed = ""

    var body: some View {
        let s = near.state
        let screen = screenFor(phase: s.phase)
        VStack(spacing: 0) {
            ClTopBar(title: NS.bTitle, onBack: { reset(); onClose() }) { EmptyView() }
            ScrollView {
                VStack(spacing: 14) { content(s, screen) }
                    .padding(.horizontal, 20).padding(.vertical, 14).frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .modifier(NearCaptureGuard(on: true))
        .nearPermissionPopup(upFront: true)
        .onAppear {
            near.pageOpen = true
            if let i = initial, !isLive(phase: near.state.phase) { near.start(.approveScan(i)) { note = $0 } }
        }
        .onDisappear {
            near.pageOpen = false
            let p = near.state
            if isLive(phase: p.phase) && p.phase != "showing_code" { near.cancel() }
        }
        // The approval sheet: over the check screen, never instead of it.
        .sheet(isPresented: Binding(get: { s.role == "approver" && screen == .awaitApproval }, set: { if !$0 && near.state.phase == "awaiting_approval" { near.cancel() } })) {
            ClPopupHost { ApprovalSheet(s: near.state).clFitSheet() }.interactiveDismissDisabled(near.state.biometricPending)
        }
        .sheet(item: Binding(get: { near.pinRequest.map(PinBox.init) }, set: { if $0 == nil, let id = near.pinRequest { Task { @MainActor in await NearGate.pinAnswered(id: id, pin: nil) } } })) { b in
            ClPopupHost { NearPinSheet(requestId: b.id).clFitSheet() }
        }
    }

    private struct PinBox: Identifiable { let id: String }

    private func reset() { near.cancel(); note = nil; typed = "" }

    @ViewBuilder private func content(_ s: NearStateFfi, _ screen: NearScreen) -> some View {
        switch screen {
        case .showCode:
            ClSegmented(value: Binding(get: { 1 }, set: { t in if t == 0 { reset(); tab = 0 } }), options: [ClOption(value: 0, label: NS.segScan), ClOption(value: 1, label: NS.segShow)])
            InviteBody(s: s)
        case .none, .cancelled:
            EntryBody(tab: $tab, note: $note, typed: $typed, onTab: { t in note = nil; if t == 1 { near.start(.showInvite) { note = $0 } } },
                      onTypedDone: { c in near.start(.approveTyped(c)) { _ in note = Self.noMatch } },
                      onScan: { text in near.start(.approveScan(text)) { _ in note = classifyNearText(text) == .cipherline ? Self.noMatch : NS.notOurs } })
        case .preparing, .scanning:
            NearSpinner(text: "Looking up the code…")
        case .checking:
            CheckingBody(s: s, newDevice: false, onCancel: { reset() })
        case .awaitApproval:
            CheckingBody(s: s, newDevice: false, onCancel: { reset() })
        case .approving:
            NearSpinner(text: "Approving…")
        case .approved, .transferring, .paused, .done:
            let xfer = screen != .approved && s.doneNoHistory != true
            CalmHeader(title: NS.f(NS.doneTitle, ("device", s.peerLabel ?? "The device")), message: xfer ? NS.doneXfer : (s.proven == "wifi" ? NS.doneLanOnly : NS.doneOnly), broken: false, right: platformIcon(s.peerPlatform))
            ClButton(NS.done, fullWidth: true) { reset(); onClose() }
        case .refused:
            switch s.refusal {
            case "no_proximity": RefusalBody(s: s, newDevice: false, onRetry: { reset() }, onRecovery: nil)
            case "locked": Calm(title: NS.burnedTitle, message: NS.burnedBody) { reset() }
            case "biometric_failed": Calm(title: "Nothing was approved", message: NS.apBioFail) { reset() }
            default: Calm(title: NS.deniedTitle, message: NS.deniedBody) { reset(); onClose() }
            }
        case .expired:
            Calm(title: NS.expiredTitle, message: NS.expiredBody) { reset() }
        case .failed:
            switch s.failure {
            case "already_scanning": Calm(title: "Already being approved", message: "Another of your devices scanned this code first. Finish there, or ask the new device for a new code.") { reset() }
            case "near_code_unknown", "bad_code": Calm(title: "That code didn’t match", message: Self.noMatch) { reset() }
            case "near_locked": Calm(title: NS.burnedTitle, message: NS.burnedBody) { reset() }
            case "identity_mismatch": Calm(title: NS.mismatchTitle, message: NS.mismatchBody, button: NS.done) { reset(); onClose() }   // a hard refusal, not a retry prompt
            case "taken_over": Calm(title: NS.tookOverTitle, message: NS.tookOverBody) { reset() }
            default: Calm(title: NS.bLostTitle, message: NS.bLostBody) { reset() }
            }
        }
    }

    static let noMatch = "That code didn’t match. Check it on your other device — it changes every few minutes."
}

private struct Calm: View {
    let title: String
    let message: String
    var button: String = NS.tryAgain
    let again: () -> Void
    var body: some View {
        VStack(spacing: 14) { CalmHeader(title: title, message: message, broken: true); ClButton(button, fullWidth: true, action: again) }
    }
}

private struct EntryBody: View {
    @Binding var tab: Int
    @Binding var note: String?
    @Binding var typed: String
    let onTab: (Int) -> Void
    let onTypedDone: (String) -> Void
    let onScan: (String) -> Void
    var body: some View {
        ClSegmented(value: Binding(get: { tab == 2 ? 0 : tab }, set: { tab = $0; onTab($0) }), options: [ClOption(value: 0, label: NS.segScan), ClOption(value: 1, label: NS.segShow)])
        if tab == 0 {
            ClText(NS.bScanSub, Cl.Roles.bodySm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading)
            NearScanner(onText: onScan)
            if let note { ClRich(text: note, role: Cl.Roles.bodySm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading) }
            ClRich(text: NS.bScanPhone, role: Cl.Roles.caption, tone: .tertiary).frame(maxWidth: .infinity, alignment: .leading)
            ClButton(NS.bType, variant: .link) { tab = 2 }
            #if DEBUG
            DevPaste(onText: onScan)
            #endif
        } else if tab == 2 {
            ClText(NS.bTypeLabel, Cl.Roles.rowTitle).frame(maxWidth: .infinity, alignment: .leading)
            TypedSlots(value: Binding(get: { typed }, set: { typed = $0; note = nil }), onComplete: onTypedDone, error: note != nil)
            ClText(NS.bTypeHelp, Cl.Roles.caption, tone: .tertiary).frame(maxWidth: .infinity, alignment: .leading)
            if let note { ClText(note, Cl.Roles.bodySm, tone: .careful).frame(maxWidth: .infinity, alignment: .leading) }
            ClButton(NS.cont, enabled: typed.count == 8, fullWidth: true) { onTypedDone(typed) }
            ClButton("Scan instead", variant: .link) { tab = 0 }
        }
    }
}

private struct InviteBody: View {
    let s: NearStateFfi
    var body: some View {
        ClText(NS.bShowTitle, Cl.Roles.title, align: .center).accessibilityAddTraits(.isHeader)
        ClText(NS.bShowSub, Cl.Roles.bodySm, tone: .secondary, align: .center)
        if let qr = s.code?.qrText { NearCodeTile(text: qr, size: 270, invite: true).onAppear { nearLogQr(qr) }.onChange(of: qr) { nearLogQr($0) } }
        if let t = s.code?.typedCode { ClRich(text: "Can’t scan? On the new device choose **Type a code instead** and enter \(typedDisplay(t)).", role: Cl.Roles.bodySm, tone: .tertiary, align: .center) }
    }
}
