import SwiftUI
import UIKit

/// The permission pop-up (owner 2026-11-20: "if they're denied we should have a pop up explaining that it is needed for authentication").
/// Source of truth: the session's `needs` while a check WAITS for a fix (and on the `no_proximity` refusal), else `near_readiness()` before any
/// session (`upFront`: the Add a device page). iOS cannot ask again after a refusal, so Bluetooth / Local Network denied = explanation +
/// Open settings; Bluetooth off = explanation (apps cannot switch it on: Control Center). "Use Wi‑Fi instead" (`near_skip_bluetooth`) only
/// while a check is waiting on Bluetooth. Coming back from Settings re-reads the permissions into the SAME session (`Near.onActive`, scenePhase),
/// so the check carries on without a restart. Decision table: `permPopup` (RecoveryLogic.swift, unit-tested).
struct NearPermissionPopup: ViewModifier {
    var upFront = false
    @ObservedObject private var near = Near.shared
    @Environment(\.scenePhase) private var phase
    /// Dismissed for this screen visit ("Not now", "Use Wi‑Fi instead").
    @State private var dismissed = Set<String>()
    /// Open settings was tapped for this one: offer it again on return if it is still wrong.
    @State private var settingsFor: String?
    @State private var current: PermPopup?

    func body(content: Content) -> some View {
        let s = near.state
        let live = isLive(phase: s.phase) || s.phase == "refused"
        let waiting = s.phase == "proving_ble" || s.phase == "proving_lan"
        let codes = (live ? s.needs : (upFront ? near.readiness : [])).map(\.code)
        let pick = Near.enabled ? permPopup(needs: codes, dismissed: dismissed, waiting: waiting) : nil
        content
            .onAppear { current = pick; if upFront { near.checkReadiness() } }
            .onChange(of: pick) { current = $0 }
            .onChange(of: phase) { p in
                if p == .active {
                    if let k = settingsFor { dismissed.remove(k); settingsFor = nil }
                    near.onActive()
                }
            }
            .alert(title(current), isPresented: Binding(get: { current != nil && Near.enabled }, set: { if !$0 { current = nil } }), presenting: current) { p in
                switch p {
                case let .bluetoothDenied(canSkip):
                    Button(NS.openSettings) { openSettings(p.key) }
                    if canSkip { Button(NS.permUseWifi) { dismissed.insert(p.key); near.skipBluetooth() } }
                    Button(NS.notNow, role: .cancel) { dismissed.insert(p.key) }
                case let .bluetoothOff(canSkip):
                    if canSkip { Button(NS.permUseWifi) { dismissed.insert(p.key); near.skipBluetooth() } }
                    Button(NS.permOk, role: .cancel) { dismissed.insert(p.key) }
                case .localNetworkDenied:
                    Button(NS.openSettings) { openSettings(p.key) }
                    Button(NS.notNow, role: .cancel) { dismissed.insert(p.key) }
                }
            } message: { p in Text(message(p)) }
    }

    private func openSettings(_ key: String) {
        dismissed.insert(key); settingsFor = key
        if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) }
    }
    private func title(_ p: PermPopup?) -> String {
        switch p {
        case .bluetoothDenied: return NS.permBtTitle
        case .bluetoothOff: return NS.permBtOffTitle
        case .localNetworkDenied: return NS.permLnTitle
        case nil: return ""
        }
    }
    private func message(_ p: PermPopup) -> String {
        switch p {
        case .bluetoothDenied: return NS.permBtBody
        case .bluetoothOff: return NS.permBtOffBody
        case .localNetworkDenied: return NS.permLnBody
        }
    }
}

extension View {
    func nearPermissionPopup(upFront: Bool = false) -> some View { modifier(NearPermissionPopup(upFront: upFront)) }
}
