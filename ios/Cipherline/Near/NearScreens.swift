import SwiftUI
import UIKit

// The shared state screens: checking (A-check / B-check), refusal (C), the approval sheet (B-approve*), the app-PIN gate sheet, the typed code slots.
// Twin of android/.../near/NearScreens.kt.

// MARK: - checking

func checkRows(_ s: NearStateFfi) -> (CheckLine, CheckLine) {
    let device = s.peerLabel ?? "the other device"
    let me = NS.thisPhone
    let bleGone = s.hint == "bluetooth_off" || s.hint == "bluetooth_denied" || s.hint == "bluetooth_unavailable"
    let bleLine: String = {
        switch s.hint {
        case "bluetooth_off": return NS.f(NS.bleOff, ("thisDevice", me))
        case "bluetooth_denied": return NS.bleDenied
        case "bluetooth_unavailable": return NS.bleNoAdapter
        default: return NS.bleNone
        }
    }()
    let skipped: RowState = s.hint == "bluetooth_unavailable" ? .skipped : .notFound
    let ble: CheckLine
    if s.proven == "bluetooth" { ble = CheckLine(state: .found, line: NS.bleOk, icon: NearIcons.bluetooth) }
    else if s.proven == "wifi" || s.checking == "wifi" || s.phase == "proving_lan" || bleGone { ble = CheckLine(state: skipped, line: bleLine, icon: NearIcons.bluetooth) }
    else { ble = CheckLine(state: .trying, line: NS.f(NS.bleTrying, ("device", device)), icon: NearIcons.bluetooth) }
    let lan: CheckLine
    if s.proven == "wifi" { lan = CheckLine(state: .found, line: NS.lanOk, icon: NearIcons.wifi) }
    else if s.proven == "bluetooth" { lan = CheckLine(state: .skipped, line: "Not needed", icon: NearIcons.wifi) }
    else if s.checking == "wifi" || s.phase == "proving_lan" { lan = CheckLine(state: .trying, line: NS.f(NS.lanTrying, ("device", device)), icon: NearIcons.wifi) }
    else { lan = CheckLine(state: .next, line: NS.lanWaiting, icon: NearIcons.wifi) }
    return (ble, lan)
}

/// The checking body for both roles.
struct CheckingBody: View {
    let s: NearStateFfi
    let newDevice: Bool
    let onCancel: () -> Void
    @State private var closerHint = false
    var body: some View {
        let device = s.peerLabel ?? "your other device"
        let title = newDevice ? NS.f(NS.nCheckTitle, ("approver", device), ("thisDevice", NS.thisPhone)) : NS.bCheckTitle
        let sub = newDevice ? NS.nCheckSub : NS.f(NS.bCheckSub, ("device", s.peerLabel ?? "the new device"))
        let (b, l) = checkRows(s)
        VStack(spacing: 14) {
            DevicePair(left: NearIcons.smartphone, right: platformIcon(s.peerPlatform), live: true)
            ClText(title, Cl.Roles.display, align: .center).padding(.top, 4).accessibilityAddTraits(.isHeader)
            ClText(sub, Cl.Roles.bodySm, tone: .secondary, align: .center)
            ProximityCheck(ble: b, lan: l)
            if s.hint == "bluetooth_off" { HintRow(text: NS.hintBtOffIos, icon: NearIcons.bluetooth) }   // apps cannot toggle Bluetooth on iOS: no button
            else if s.hint == "same_network" || s.checking == "wifi" { HintRow(text: NS.hintLanSame, icon: NearIcons.wifi) }
            else if s.hint == "move_closer" || closerHint { HintRow(text: NS.f(NS.hintCloser, ("device", s.peerLabel ?? "the other device")), icon: platformIcon(s.peerPlatform)) }
            if s.hint == "bluetooth_denied" && s.checking == "wifi" { ClText(NS.deniedBt, Cl.Roles.caption, tone: .tertiary, align: .center) }
            ClButton(NS.cancel, variant: .ghost, fullWidth: true, action: onCancel)
        }
        .task(id: s.checking) {
            closerHint = false
            if s.checking == "bluetooth" { try? await Task.sleep(nanoseconds: 6_000_000_000); if !Task.isCancelled { closerHint = true } }
        }
    }
}

// MARK: - refusal (C)

struct RefusalBody: View {
    let s: NearStateFfi
    let newDevice: Bool
    let onRetry: () -> Void
    let onRecovery: (() -> Void)?
    var body: some View {
        let perm = bothBlockedByPermission(ble: s.bleCause, lan: s.lanCause)
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        VStack(spacing: 14) {
            if perm { CalmHeader(title: NS.deniedBothTitle, message: NS.deniedBothBody) }
            else { CalmHeader(title: NS.cTitle, message: newDevice ? NS.cBodyN : NS.f(NS.cBodyA, ("device", s.peerLabel ?? "the new device"))) }
            if !perm {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(alignment: .top, spacing: 12) { SdTile(icon: NearIcons.wifi, tone: .dim); VStack(alignment: .leading, spacing: 0) { ClText(NS.cFix1T, Cl.Roles.rowTitle); ClText(NS.cFix1S, Cl.Roles.caption, tone: .secondary) } }
                    HStack(alignment: .top, spacing: 12) { SdTile(icon: NearIcons.bluetooth, tone: .dim); VStack(alignment: .leading, spacing: 0) { ClText(NS.cFix2T, Cl.Roles.rowTitle); ClText(NS.cFix2S, Cl.Roles.caption, tone: .secondary) } }
                }
                .padding(14).frame(maxWidth: .infinity, alignment: .leading)
                .background(Cl.Colors.deep, in: shape).overlay(shape.strokeBorder(Cl.Colors.border, lineWidth: 1))
            }
            if s.bleCause != nil || s.lanCause != nil {
                ClText(NS.f(NS.cTried, ("ble", bleCauseText(s.bleCause)), ("lan", lanCauseText(s.lanCause))), Cl.Roles.caption, tone: .tertiary, align: .center)
            }
            // iOS cannot tell a denied Local Network permission from distance (no API without Bonjour): point at it when Bluetooth was no help either.
            if !perm && s.lanCause != "denied" && ["off", "denied", "no_adapter", "skipped"].contains(s.bleCause ?? "") {
                ClText(NS.cLanIos, Cl.Roles.caption, tone: .tertiary, align: .center)
                ClButton(NS.openSettings, variant: .ghost, fullWidth: true) { if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) } }
            }
            if perm || s.lanCause == "denied" {
                ClButton(NS.openSettings, variant: .ghost, fullWidth: true) { if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) } }
            }
            ClButton(NS.cRetry, fullWidth: true, action: onRetry)
            if let onRecovery { ClButton(NS.cRecovery, variant: .link, fullWidth: true, action: onRecovery) }
        }
    }
}

// MARK: - the approval sheet (B-approve*)

struct ApprovalSheet: View {
    let s: NearStateFfi
    @State private var attach = true
    @State private var gate = NearGate.mode()
    var body: some View {
        let device = s.peerLabel ?? "this device"
        let offer = s.offer
        let sizing = offer == nil || offer!.estimating
        let hui = historyUi(historyAllowed: offer?.historyAllowed, proven: s.proven, estimating: sizing, available: offer?.available == true)
        let pending = s.biometricPending
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 12) {
                    SdTile(icon: platformIcon(s.peerPlatform))
                    VStack(alignment: .leading, spacing: 0) {
                        ClText(NS.f(NS.apTitle, ("device", device)), Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                        ClText(platformName(s.peerPlatform), Cl.Roles.caption, tone: .secondary)
                    }
                }
                ClText(NS.apClaimed, Cl.Roles.caption, tone: .tertiary)
                HStack(spacing: 10) {
                    ClIconView(icon: s.proven == "wifi" ? NearIcons.wifi : NearIcons.bluetooth, size: 18, color: Cl.Colors.lume)
                    ClText(s.proven == "wifi" ? NS.f(NS.apProofLan, ("thisDevice", NS.thisPhone)) : NS.apProofBle, Cl.Roles.bodyStrong).frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(12).background(Cl.Colors.lume.opacity(0.08), in: shape)
                ClText(NS.apWarn, Cl.Roles.body, tone: .secondary)
                VStack(alignment: .leading, spacing: 10) {
                    switch hui {
                    case .lanOnly: ClRich(text: NS.apLanOnly, role: Cl.Roles.bodySm, tone: .secondary)
                    case .probing: ClText(s.proven == "bluetooth" ? NS.apLanProbe : NS.apSizing, Cl.Roles.bodySm, tone: .secondary)
                    case .available:
                        if let offer {
                            let attBytes = max(0, Int64(offer.totalBytes) - Int64(offer.textBytes))
                            ClRich(text: NS.f(attach ? NS.apSize : NS.apSizeText, ("size", fmtBytes(Int64(attach ? offer.totalBytes : offer.textBytes))), ("messages", offer.messages.formatted()), ("attachments", offer.attachments.formatted())), role: Cl.Roles.bodySm, tone: .secondary)
                            HStack {
                                ClText(NS.f(NS.apAttach, ("attSize", fmtBytes(attBytes))), Cl.Roles.bodyStrong).frame(maxWidth: .infinity, alignment: .leading)
                                ClToggle(isOn: $attach).environment(\.clRowLabel, "Include attachments")
                            }
                        }
                    case .unavailable: ClRich(text: NS.f(NS.apNoLan, ("device", device), ("thisDevice", NS.thisPhone)), role: Cl.Roles.bodySm, tone: .secondary)
                    }
                }
                .padding(12).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.surface, in: shape)
                if s.message == "biometric_failed" { ClText(NS.apBioFail, Cl.Roles.bodySm, tone: .secondary) }
                if gate == .none { HintRow(text: NS.apNoGate, icon: .lock) }
                // "Approve only" is always available once the sheet is up; the Wi-Fi probe only enables the transfer button.
                let can = gate != .none && !pending
                if hui != .lanOnly {
                    ClButton(NS.apBoth, enabled: can && hui == .available, loading: pending || hui == .probing, fullWidth: true) { Near.shared.approve(transfer: true, attachments: attach) }
                    ClButton(NS.apOnly, variant: .ghost, enabled: can, fullWidth: true) { Near.shared.approve(transfer: false, attachments: false) }
                } else {
                    ClButton(NS.apApprove, enabled: can, loading: pending, fullWidth: true) { Near.shared.approve(transfer: false, attachments: false) }
                }
                ClButton(NS.apDeny, variant: .danger, enabled: !pending, fullWidth: true) { Near.shared.deny() }
            }
            .padding(.horizontal, 20).padding(.vertical, 18)
        }
        .onAppear { gate = NearGate.mode() }
    }
}

// MARK: - the app-PIN gate (used only when the phone has no passcode / its biometrics changed, but Cipherline's own PIN is on)

struct NearPinSheet: View {
    let requestId: String
    @State private var pin = ""
    @State private var busy = false
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ClText("Confirm it’s you", Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
            ClText("Enter your Cipherline app PIN to approve \(Near.shared.state.peerLabel ?? "this device").", Cl.Roles.body, tone: .secondary)
            ClInput(text: Binding(get: { pin }, set: { pin = String($0.filter(\.isNumber).prefix(12)) }), label: "App PIN", secure: true, keyboard: .numberPad)
            ClButton(NS.apApprove, enabled: pin.count >= 4, loading: busy, fullWidth: true) {
                busy = true
                let p = pin
                Task { @MainActor in await NearGate.pinAnswered(id: requestId, pin: p); busy = false }
            }
            ClButton(NS.cancel, variant: .ghost, fullWidth: true) { Task { @MainActor in await NearGate.pinAnswered(id: requestId, pin: nil) } }
        }
        .padding(.horizontal, 22).padding(.vertical, 18)
    }
}

// MARK: - eight Crockford slots (UX spec extension of CodeSlots)

struct TypedSlots: View {
    @Binding var value: String
    let onComplete: (String) -> Void
    var error = false
    @FocusState private var focused: Bool
    var body: some View {
        ZStack {
            TextField("", text: Binding(get: { value }, set: { raw in
                let v = normalizeTyped(raw); value = v
                if v.count == 8 { onComplete(v) }
            }))
            .keyboardType(.asciiCapable).textInputAutocapitalization(.characters).autocorrectionDisabled()
            .focused($focused).opacity(0.02).accessibilityLabel("Code, 8 letters and numbers")
            HStack(spacing: 5) {
                ForEach(0..<8, id: \.self) { i in
                    if i == 4 { ClText("·", Cl.Roles.title, tone: .tertiary) }
                    let active = i == value.count
                    let ch = Array(value).indices.contains(i) ? String(Array(value)[i]) : ""
                    ClText(ch, Cl.Roles.monoStrong, tone: .body).font(.custom("JetBrainsMono-SemiBold", size: 20))
                        .frame(width: 34, height: 48)
                        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(error ? Cl.Colors.flash : active ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1))
                }
            }
            .allowsHitTesting(false).accessibilityHidden(true)
        }
        .frame(maxWidth: .infinity)
        .contentShape(Rectangle()).onTapGesture { focused = true }
        .onAppear { DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { focused = true } }
    }
}
