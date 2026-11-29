import SwiftUI
import UIKit

// Flow G: Settings › Security & devices › Passkeys (list, add, rename, remove with step-up, the last-factor guard, a blocked credential, the
// empty / load-error / unavailable states) and the dismissible "Add a way back into your account" prompt. Behind CL_NEAR_SIGNIN.
// Core: passkeys_list / passkey_register_begin|finish / passkey_rename / passkey_remove / recovery_factor_status (docs/handoff/near-core-3.md §2.1-2.2).
// Desktop twin: components/near/PasskeysSection.tsx, PasskeyDialogs.tsx, FactorPrompt.tsx.

/// The account's recovery factors (`GET /auth/me` through the core). Refreshed at app start, after any passkey change, on the Security page.
@MainActor
final class Factors: ObservableObject {
    static let shared = Factors()
    @Published private(set) var status: FactorStatusFfi?
    func refresh() async {
        guard Near.enabled, StorageGuard.problem == nil else { return }
        if let s = try? await Core.shared.engine.recoveryFactorStatus() { status = s }
    }
    #if DEBUG
    func debugStatus(_ s: FactorStatusFfi?) { status = s }
    #endif
}

func emptyFactorStatus() -> FactorStatusFfi {
    FactorStatusFfi(known: false, hasFactor: false, factors: [], passkeysEnabled: false, factorRequired: false, needsFactor: false, promptDue: false, dismissible: true,
                    snoozedUntilMs: nil, stepUp: "code")
}

/// The name iOS gives this phone (iOS 16+: the model, e.g. "iPhone").
var thisDeviceName: String { UIDevice.current.name }

// MARK: - Settings card

enum PasskeyLoad: Equatable { case loading, failed, unavailable, loaded([PasskeyFfi]) }

struct PasskeysCard: View {
    /// DEBUG gallery: a canned list / state.
    var canned: PasskeyLoad? = nil
    /// DEBUG gallery: open `remove` / `last` / `ok` / `add` / `add-err` / `add-handoff` / `rename` at once.
    var cannedOpen: String? = nil
    @ObservedObject private var factors = Factors.shared
    @State private var load = PasskeyLoad.loading
    @State private var sheet: PasskeySheet?
    @State private var removeAsk: PasskeyFfi?
    @State private var lastAsk = false
    @State private var okShown = false
    @State private var note: String?

    var body: some View {
        let st = factors.status ?? emptyFactorStatus()
        let shown = canned ?? load
        Group {
            if shown != .unavailable && (canned != nil || st.passkeysEnabled || !st.known) {
                SdCard(title: NS.gSPkT) {
                    switch shown {
                    case .loading:
                        ClText("Loading…", Cl.Roles.caption, tone: .tertiary)
                    case .failed:
                        SdRow(title: NS.gSPkLoadErr, icon: .warning, tone: .warm, first: true) { ClButton(NS.tryAgain, variant: .ghost, size: .sm) { reload() } }
                    case .unavailable:
                        EmptyView()
                    case let .loaded(list):
                        if list.isEmpty {
                            SdRow(title: NS.gSPkNone, value: NS.gSPkEmpty, icon: .key, tone: st.needsFactor ? .warm : .dim, first: true, stacked: true,
                                  badge: st.needsFactor ? AnyView(SdChip(text: NS.gSPkNeed, tone: .warm)) : nil) { EmptyView() }
                        }
                        ForEach(Array(list.enumerated()), id: \.element.id) { i, p in
                            SdRow(title: p.label.isEmpty ? "Passkey" : p.label,
                                  value: passkeyRowLine(createdAt: p.createdAt, lastUsedAt: p.lastUsedAt, nowMs: Int64(Date().timeIntervalSince1970 * 1000)),
                                  note: p.flagged ? NS.gSPkFlagged : nil, noteTone: .flash,
                                  icon: .key, tone: p.flagged ? .flash : .lume, first: i == 0, stacked: true,
                                  badge: p.flagged ? AnyView(SdChip(text: NS.gSPkFlaggedChip, tone: .flash)) : nil) {
                                HStack(spacing: 8) {
                                    if !p.flagged { ClButton(NS.gSPkRename, variant: .ghost, size: .sm) { sheet = .rename(p) } }
                                    ClButton(NS.gSPkRemove, variant: p.flagged ? .danger : .ghost, size: .sm) { askRemove(p, list: list, st: st) }
                                }
                            }
                        }
                        SdRow(title: NS.gSPkAdd, icon: .plus, tone: .lume) {
                            ClButton("Add", size: .sm, enabled: list.count < 10) { sheet = .add(st.stepUp) }
                        }
                        if let note { ClText(note, Cl.Roles.caption, tone: .careful) }
                    }
                }
            }
        }
        .task { if canned == nil { await Factors.shared.refresh(); reload() } }
        .onAppear {
            guard let o = cannedOpen, case let .loaded(list)? = canned, let p = list.first else { return }
            let su = (factors.status ?? emptyFactorStatus()).stepUp
            switch o {
            case "remove": removeAsk = p
            case "last": lastAsk = true
            case "ok": okShown = true
            case "rename": sheet = .rename(p)
            case "stepup": sheet = .remove(p, su)
            default: sheet = .add(su)
            }
        }
        .sheet(item: $sheet) { s in
            ClPopupHost {
                Group {
                    switch s {
                    case let .add(stepUp): PasskeyAddSheet(stepUp: stepUp, cannedPhase: cannedOpen == "add-err" ? "step_up_failed" : cannedOpen == "add-handoff" ? "handoff" : nil) { added in sheet = nil; if added { okShown = true }; changed() }
                    case let .remove(p, stepUp): StepUpSheet(stepUp: stepUp, removing: p) { r in
                        sheet = nil
                        if r == "last_recovery_factor" { lastAsk = true } else if r == "removed" { changed() }
                    }
                    case let .rename(p): RenameSheet(passkey: p) { sheet = nil; changed() }
                    }
                }
                .presentationDetents([.large])
            }
        }
        .alert(NS.gRemoveTitle, isPresented: Binding(get: { removeAsk != nil }, set: { if !$0 { removeAsk = nil } }), presenting: removeAsk) { p in
            Button(NS.cancel, role: .cancel) {}
            Button(NS.gRemoveBtn, role: .destructive) { sheet = .remove(p, (factors.status ?? emptyFactorStatus()).stepUp) }
        } message: { _ in Text(NS.gRemoveBody) }
        .alert(NS.gLastTitle, isPresented: $lastAsk) { Button(NS.permOk, role: .cancel) {} } message: { Text(NS.gLastBody) }
        .alert(NS.gOkTitle, isPresented: $okShown) { Button(NS.done, role: .cancel) {} } message: { Text(NS.gOkBody) }
    }

    private func askRemove(_ p: PasskeyFfi, list: [PasskeyFfi], st: FactorStatusFfi) {
        let usable = list.filter { !$0.flagged }.count
        if isLastRecoveryFactor(removingFlagged: p.flagged, usablePasskeys: usable, factors: st.factors) { lastAsk = true } else { removeAsk = p }
    }

    private func reload() {
        guard canned == nil else { return }
        Task { @MainActor in
            do { load = .loaded(try await Core.shared.engine.passkeysList()); note = nil }
            catch { load = authCode(error) == "passkeys_unavailable" ? .unavailable : .failed }
        }
    }
    private func changed() { Task { await Factors.shared.refresh(); reload() } }
}

enum PasskeySheet: Identifiable {
    case add(String), remove(PasskeyFfi, String), rename(PasskeyFfi)
    var id: String {
        switch self {
        case .add: return "add"
        case let .remove(p, _): return "rm-" + p.id
        case let .rename(p): return "rn-" + p.id
        }
    }
}

// MARK: - step-up (add / remove)

/// "Confirm it’s you": the proof the server asks for (`step_up`: `code` = authenticator or backup code, `password` = no authenticator). For a
/// removal it also performs the removal; `onDone` gets `removed`, `last_recovery_factor` or `cancelled`.
struct StepUpSheet: View {
    let stepUp: String
    var removing: PasskeyFfi?
    let onDone: (String) -> Void
    @State private var proof = ""
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        PkSheetShell(title: NS.gStepupTitle, sub: stepUp == "password" ? NS.gStepupPw : NS.gStepupTotp, onClose: { onDone("cancelled") }) {
            ProofField(stepUp: stepUp, proof: $proof, error: error)
            ClButton(removing == nil ? NS.cont : NS.gRemoveBtn, variant: removing == nil ? .primary : .danger, enabled: proof.count >= (stepUp == "password" ? 1 : 6),
                     loading: busy, fullWidth: true) { submit() }
            ClButton(NS.cancel, variant: .ghost, fullWidth: true) { onDone("cancelled") }
        }
    }
    private func submit() {
        guard let p = removing else { return }
        busy = true; error = nil
        Task { @MainActor in
            do { try await Core.shared.engine.passkeyRemove(id: p.id, proof: stepUpProof(stepUp, proof)); onDone("removed") }
            catch {
                let c = authCode(error)
                if c == "last_recovery_factor" { onDone(c) } else { self.error = c == "step_up_failed" ? passkeyErrorText(c, stepUp: stepUp) : NS.gRemoveErr + (c == "network" ? " " + NS.gOffline : "") }
            }
            busy = false
        }
    }
}

func stepUpProof(_ stepUp: String, _ text: String) -> StepUpFfi {
    stepUp == "password" ? StepUpFfi(code: nil, password: text) : StepUpFfi(code: text.trimmingCharacters(in: .whitespaces), password: nil)
}

private struct ProofField: View {
    let stepUp: String
    @Binding var proof: String
    let error: String?
    var body: some View {
        if stepUp == "password" {
            ClInput(text: $proof, label: NS.gStepupPwLabel, error: error, secure: true, contentType: .password)
        } else {
            ClInput(text: Binding(get: { proof }, set: { v in proof = String(v.filter { $0.isLetter || $0.isNumber || $0 == "-" }.prefix(19)) }),
                    label: NS.gStepupTotpLabel, error: error, keyboard: .asciiCapable, plain: true, contentType: .oneTimeCode)
        }
    }
}

/// Add a passkey: proof + name -> the system sheet -> saved. `onDone(true)` when one was added.
struct PasskeyAddSheet: View {
    let stepUp: String
    var cannedPhase: String? = nil
    let onDone: (Bool) -> Void
    @State private var proof = ""
    @State private var label = ""
    @State private var busy = false
    @State private var handoff = false
    /// A wrong proof: under the field. Anything else (the system sheet, the server): under the button.
    @State private var error: String?
    @State private var failure: String?
    var body: some View {
        PkSheetShell(title: NS.gSPkAdd, sub: NS.gPromptPkS, onClose: { onDone(false) }) {
            if handoff || cannedPhase == "handoff" {
                NearSpinner(text: NS.gHandoff)
            } else {
                ClText(stepUp == "password" ? NS.gStepupPw : NS.gStepupTotp, Cl.Roles.bodySm, tone: .secondary)
                ProofField(stepUp: stepUp, proof: $proof, error: error)
                ClInput(text: $label, label: NS.gLabelLabel, placeholder: NS.f(NS.gLabelDefault, ("device", thisDeviceName)), plain: false)
                ClButton(NS.gSPkAdd, enabled: proof.count >= (stepUp == "password" ? 1 : 6), loading: busy, fullWidth: true) { add() }
                if let failure { ClText(failure, Cl.Roles.bodySm, tone: .careful) }
                ClButton(NS.cancel, variant: .ghost, fullWidth: true) { onDone(false) }
            }
        }
        .onAppear { if let c = cannedPhase, c != "handoff" { show(c) } }
    }
    private func show(_ code: String) {
        if code == "step_up_failed" { error = passkeyErrorText(code, stepUp: stepUp) } else { failure = passkeyErrorText(code, stepUp: stepUp) }
    }
    private func add() {
        busy = true; error = nil; failure = nil
        let e = Core.shared.engine
        let name = passkeyLabel(label, deviceName: thisDeviceName)
        Task { @MainActor in
            defer { busy = false; handoff = false }
            let ceremony: PasskeyCeremonyFfi
            do { ceremony = try await e.passkeyRegisterBegin(proof: stepUpProof(stepUp, proof)) }
            catch { show(authCode(error)); return }
            handoff = true
            let response: String
            do { response = try await PasskeyPlatform.shared.create(optionsJson: ceremony.optionsJson) }
            catch { e.passkeyCeremonyCancel(); show(authCode(error)); return }
            do { _ = try await e.passkeyRegisterFinish(responseJson: response, label: name); onDone(true) }
            catch { show(authCode(error)) }
        }
    }
}

private struct RenameSheet: View {
    let passkey: PasskeyFfi
    let onDone: () -> Void
    @State private var label = ""
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        PkSheetShell(title: NS.gRenameTitle, onClose: onDone) {
            ClInput(text: $label, label: NS.gRenameLabel, error: error, autoFocus: true)
            ClButton(NS.gRenameBtn, enabled: !label.trimmingCharacters(in: .whitespaces).isEmpty, loading: busy, fullWidth: true) {
                busy = true
                Task { @MainActor in
                    do { _ = try await Core.shared.engine.passkeyRename(id: passkey.id, label: String(label.trimmingCharacters(in: .whitespaces).prefix(64))); onDone() }
                    catch { self.error = NS.gRenameErr }
                    busy = false
                }
            }
            ClButton(NS.cancel, variant: .ghost, fullWidth: true, action: onDone)
        }
        .onAppear { label = passkey.label }
    }
}

struct PkSheetShell<Content: View>: View {
    let title: String
    var sub: String?
    let onClose: () -> Void
    /// false: no close button (a prompt the server made non-dismissible).
    var closable = true
    @ViewBuilder var content: () -> Content
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .top) {
                    SdTile(icon: .key, tone: .lume).accessibilityHidden(true)
                    Spacer()
                    if closable { ClIconButton(icon: .close, label: NS.close, action: onClose) }
                }
                ClText(title, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                if let sub { ClRich(text: sub, role: Cl.Roles.bodySm, tone: .secondary) }
                content()
            }.padding(20)
        }
        .scrollDismissesKeyboard(.interactively)
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

// MARK: - G-prompt: "Add a way back into your account"

struct FactorPromptSheet: View {
    let status: FactorStatusFfi
    let onClose: () -> Void
    @State private var step = "prompt"
    @State private var added = false
    var body: some View {
        switch step {
        case "add":
            PasskeyAddSheet(stepUp: status.stepUp) { ok in if ok { added = true; step = "ok" } else { step = "prompt" }; Task { await Factors.shared.refresh() } }
        case "totp":
            TotpSetupSheet { Task { await Factors.shared.refresh() }; onClose() }
        case "ok":
            PkSheetShell(title: NS.gOkTitle, sub: NS.gOkBody, onClose: onClose) { ClButton(NS.done, fullWidth: true, action: onClose) }
        default:
            PkSheetShell(title: NS.gPromptTitle, sub: NS.gPromptBody + (requiredFromLine(ms: status.requiredFromMs, nowMs: Int64(Date().timeIntervalSince1970 * 1000)).map { " **" + $0 + "**" } ?? ""), onClose: { if status.dismissible { later() } }, closable: status.dismissible) {
                if status.passkeysEnabled {
                    HStack(alignment: .top, spacing: 12) {
                        SdTile(icon: .biometric, tone: .lume)
                        VStack(alignment: .leading, spacing: 2) { ClText(NS.gPromptPkT, Cl.Roles.rowTitle); ClText(NS.gPromptPkS, Cl.Roles.caption, tone: .secondary) }
                    }
                    .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    ClButton(NS.gPromptPkBtn, fullWidth: true) { step = "add" }
                    ClButton(NS.gPromptTotp, variant: .ghost, fullWidth: true) { step = "totp" }
                } else {
                    ClButton(NS.gPromptTotpOnly, fullWidth: true) { step = "totp" }
                }
                if status.dismissible { ClButton(NS.gPromptLater, variant: .link, fullWidth: true) { later() } }
            }
        }
    }
    private func later() {
        Task { _ = try? await Core.shared.engine.recoveryFactorPromptDismiss(); await Factors.shared.refresh() }
        onClose()
    }
}

/// Shows the prompt once per launch when the core says it is due, never during a call or a history transfer.
struct FactorPromptHost: ViewModifier {
    let active: Bool
    @ObservedObject private var factors = Factors.shared
    @ObservedObject private var calls = CallManager.shared
    @State private var shown: FactorStatusFfi?
    @State private var checked = false
    func body(content: Content) -> some View {
        content
            .task(id: active) {
                guard Near.enabled, active, !checked else { return }
                try? await Task.sleep(nanoseconds: 4_000_000_000)   // after the first-run sheets settle
                await factors.refresh()
                checked = true
                guard let s = factors.status else { return }
                var inCall = false
                if case .inCall = calls.state { inCall = true }
                let transferring = ["transferring", "transfer_paused"].contains(Near.shared.state.phase)
                if shouldShowFactorPrompt(known: s.known, promptDue: s.promptDue, inCall: inCall, transferring: transferring) { shown = s }
            }
            .sheet(item: Binding(get: { shown.map(FactorBox.init) }, set: { if $0 == nil { shown = nil } })) { b in
                ClPopupHost { FactorPromptSheet(status: b.status) { shown = nil }.presentationDetents([.large]).interactiveDismissDisabled(!b.status.dismissible) }
            }
    }
    private struct FactorBox: Identifiable { let status: FactorStatusFfi; var id: String { "factor" } }
}
