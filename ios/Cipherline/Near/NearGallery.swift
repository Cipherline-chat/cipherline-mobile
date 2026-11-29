import SwiftUI

#if DEBUG
/// DEBUG builds only: `xcrun simctl launch <udid> chat.cipherline.app -nearscreen b-approve` (with the flag on) renders one Near screen from a canned state
/// (screenshots without a peer). Twin of android/.../devstack/NearGallery.kt. Ids: a-scan a-preparing a-show a-check a-check-lan a-check-btoff a-wait
/// a-signing a-confirm a-declined a-lost a-expired c-n c-n-perm b-entry b-show b-type b-check b-check-btoff b-approve-sizing b-approve b-approve-nolan b-bio
/// b-bio-fail b-done-xfer b-done-only b-denied b-expired b-lost c-a e-landing e-int e-done e-only e-sender e-partial e-details e-stop f-sender f-storage f-pick.
func nearGalleryScreen() -> AnyView? {
    guard let id = UserDefaults.standard.string(forKey: "nearscreen") else { return nil }
    // The own-device transfer screens render in every DEBUG build (the transfer is not behind a flag any more); the sign-in ones need the flag.
    if !Near.enabled && !(id.hasPrefix("e-") || id.hasPrefix("f-")) { return nil }
    if let v = recoveryGalleryScreen(id) { return v }
    return AnyView(NearGallery(screen: id))
}

/// DEBUG: runs the real approval gate (LocalAuthentication) without a session and shows the outcome the core would receive.
private struct GateProbe: View {
    @ObservedObject private var near = Near.shared
    var body: some View {
        VStack(spacing: 16) {
            ClText("Gate probe", Cl.Roles.title)
            ClText("mode: \(String(describing: NearGate.mode()))", Cl.Roles.body)
            ClButton("Run the gate") { NearGate.request(id: "probe-\(Int.random(in: 0..<9999))") }
            ClText("outcome: \(near.debugGate)", Cl.Roles.body, tone: .accent)
        }.padding(24).frame(maxWidth: .infinity, maxHeight: .infinity).background(Cl.Colors.abyss.ignoresSafeArea())
    }
}

private struct NearGallery: View {
    let screen: String
    @ObservedObject private var st = NearBannerState.shared
    var body: some View {
        let s = Self.canned(screen)
        // Set before the picker's own `.task` runs (a child's task can start before this view's onAppear).
        let _ = { NearPickGallery.fixture = Self.pickFixture(screen); Near.shared.ownTarget = (screen.hasPrefix("e-own") || screen == "e-space" || screen == "e-lost") ? "ThinkPad X1" : nil }()
        Group {
            if screen == "a-scan" || screen.hasPrefix("a-") || screen.hasPrefix("c-n") {
                NearNewDeviceFlow(onCreate: {}, onRecovery: {}, onSignedIn: {})
            } else if screen.hasPrefix("b-") || screen == "c-a" {
                NearAddDevicePage(initial: nil) {}
            } else if screen.hasPrefix("e-") {
                VStack(spacing: 0) { NearBanners().padding(.top, 8); Spacer() }.background(Cl.Colors.abyss.ignoresSafeArea())
            } else if screen.hasPrefix("f-sender") {
                Cl.Colors.abyss.ignoresSafeArea().sheet(isPresented: .constant(true)) { ClPopupHost { NearOwnSenderSheet().clFitSheet() } }
            } else if screen == "f-storage" {
                VStack { MoveHistoryCard().padding(16); Spacer() }.background(Cl.Colors.abyss.ignoresSafeArea())
            } else if screen == "g-gate" {
                GateProbe()
            } else if screen.hasPrefix("f-pick") || ["f-wait", "f-wait-slow", "f-nonet", "f-declined", "f-noanswer", "f-failed", "f-stopped"].contains(screen) {
                NearPickPage {}
            } else if screen == "f-offer" {
                Cl.Colors.abyss.ignoresSafeArea().sheet(isPresented: .constant(true)) { ClPopupHost { HistoryOfferSheet {}.clFitSheet() } }
            }
        }
        .onAppear { if let t = UserDefaults.standard.string(forKey: "theme") { ClTheme.show(ClTheme.resolve(themeBuiltin(id: t))) }; Near.shared.debugState(s); gallerySideEffects() }   // `-theme light|dark`
    }

    private func gallerySideEffects() {
        let base = Near.idle()
        let tr = TransferProgressFfi(sending: false, bytesDone: 912_000_000, bytesTotal: 2_400_000_000, recordsDone: 3200, recordsTotal: 18204, reconnecting: false)
        var xf = base; xf.role = "new_device"; xf.phase = "transferring"; xf.peerLabel = "Pixel 9"; xf.transfer = tr
        switch screen {
        case "e-details": Near.shared.debugState(xf); st.detailsOpen = true
        case "e-stop": Near.shared.debugState(xf); st.stopAsk = true
        case "b-entry", "b-type": break
        case "b-perm-ready": Near.shared.debugReadiness([NearNeedFfi(what: "bluetooth", code: "bluetooth_denied_permanently", action: "open_settings")])
        case "b-perm-ready-off": Near.shared.debugReadiness([NearNeedFfi(what: "bluetooth", code: "bluetooth_off", action: "turn_on")])
        default: break
        }
    }

    /// The picker's canned devices (a Windows PC online, an iPhone seen yesterday = still selectable, a Mac seen 9 days ago = greyed).
    private static func pickFixture(_ id: String) -> PickFixture? {
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.dateFormat = "yyyy-MM-dd"
        let day = { (n: Int) in f.string(from: Date().addingTimeInterval(Double(-n) * 86_400)) }
        let devs = [DeviceFfi(deviceId: "d-pc", deviceName: "ThinkPad X1", platform: "windows", createdAt: nil, lastSeenAt: nil, lastActiveOn: day(0), current: false),
                    DeviceFfi(deviceId: "d-ip", deviceName: "Pixel 9", platform: "android", createdAt: nil, lastSeenAt: nil, lastActiveOn: day(1), current: false),
                    DeviceFfi(deviceId: "d-mac", deviceName: "MacBook Air", platform: "macos", createdAt: nil, lastSeenAt: nil, lastActiveOn: day(9), current: false)]
        switch id {
        case "f-pick": return PickFixture(devices: devs, online: ["d-pc"], picked: nil)
        case "f-pick-loading": return PickFixture(devices: nil, online: [], picked: nil)
        case "f-pick-error": return PickFixture(devices: nil, online: [], picked: nil, loadFailed: true)
        case "f-pick-empty": return PickFixture(devices: [], online: [], picked: nil)
        case "f-wait", "f-nonet", "f-declined", "f-noanswer", "f-failed", "f-stopped": return PickFixture(devices: devs, online: ["d-pc"], picked: "d-pc")
        case "f-wait-slow": return PickFixture(devices: devs, online: ["d-pc"], picked: "d-pc", slow: true)
        default: return nil
        }
    }

    private static func canned(_ id: String) -> NearStateFfi {
        let base = Near.idle()
        let code = ShownCodeFfi(qrText: "CLN1:AEAQAAAAAAAAAB5U7UNUQNM3YEH55AOKXSNEPB5XFPSN7CEQP4RONYJ7F3F4EQAVE7DIPQBZVY6F5VCGDDXCAQLC76EQUYXWFEFLTFTYRA", typedCode: "K7QM-42F8", expiresInS: 120)
        let tr = TransferProgressFfi(sending: false, bytesDone: 912_000_000, bytesTotal: 2_400_000_000, recordsDone: 3200, recordsTotal: 18204, reconnecting: false)
        var offer = TransferOfferFfi(available: true, estimating: false, totalBytes: 2_400_000_000, textBytes: 480_000_000, recordCount: 19384, messages: 18204, attachments: 1180, attachmentBytes: 1_920_000_000)
        offer.historyAllowed = true   // a Bluetooth proof
        func with(_ s: NearStateFfi, _ f: (inout NearStateFfi) -> Void) -> NearStateFfi { var x = s; f(&x); return x }
        var chk = base; chk.role = "new_device"; chk.phase = "proving_ble"; chk.peerLabel = "ThinkPad X1"; chk.peerPlatform = "windows"; chk.checking = "bluetooth"
        var own = base; own.role = "own_receiver"; own.peerLabel = "Your other device"
        var ap = base; ap.role = "approver"; ap.phase = "awaiting_approval"; ap.peerLabel = "ThinkPad X1"; ap.peerPlatform = "windows"; ap.proven = "bluetooth"; ap.offer = offer
        switch id {
        case "a-preparing": return with(base) { $0.role = "new_device"; $0.phase = "creating_session" }
        case "a-show": return with(base) { $0.role = "new_device"; $0.phase = "showing_code"; $0.code = code }
        case "a-check": return chk
        case "a-check-lan": return with(chk) { $0.phase = "proving_lan"; $0.checking = "wifi"; $0.hint = "same_network" }
        case "a-check-btoff": return with(chk) { $0.hint = "bluetooth_off"; $0.phase = "proving_lan"; $0.checking = "wifi" }
        case "a-wait": return with(chk) { $0.phase = "awaiting_approval"; $0.checking = nil; $0.proven = "bluetooth" }
        case "a-signing": return with(chk) { $0.phase = "approving"; $0.checking = nil; $0.proven = "bluetooth" }
        case "a-confirm": return with(chk) { $0.phase = "approved"; $0.checking = nil; $0.proven = "bluetooth"; $0.identity = NearIdentityFfi(userId: "u1", username: "alice_demo", discriminator: 1234, approvedByDeviceName: "ThinkPad X1") }
        case "a-declined": return with(chk) { $0.phase = "refused"; $0.checking = nil; $0.refusal = "denied" }
        case "a-lost": return with(chk) { $0.phase = "failed"; $0.checking = nil; $0.failure = "timeout" }
        case "a-expired": return with(chk) { $0.phase = "expired"; $0.checking = nil }
        case "c-n": return with(chk) { $0.phase = "refused"; $0.checking = nil; $0.refusal = "no_proximity"; $0.bleCause = "no_adapter"; $0.lanCause = "not_found" }
        case "a-perm-bt": return with(chk) { $0.hint = "bluetooth_denied"; $0.needs = [NearNeedFfi(what: "bluetooth", code: "bluetooth_denied_permanently", action: "open_settings")] }
        case "a-perm-btoff": return with(chk) { $0.hint = "bluetooth_off"; $0.needs = [NearNeedFfi(what: "bluetooth", code: "bluetooth_off", action: "turn_on")] }
        case "b-perm-bt": return with(chk) { $0.role = "approver"; $0.peerLabel = "Pixel 9"; $0.peerPlatform = "android"; $0.hint = "bluetooth_denied"
            $0.needs = [NearNeedFfi(what: "bluetooth", code: "bluetooth_denied_permanently", action: "open_settings")] }
        case "c-n-perm-ln": return with(chk) { $0.phase = "refused"; $0.checking = nil; $0.refusal = "no_proximity"; $0.bleCause = "no_adapter"; $0.lanCause = "not_found"
            $0.needs = [NearNeedFfi(what: "local_network", code: "local_network_denied_permanently", action: "open_settings")] }
        case "c-n-perm": return with(chk) { $0.phase = "refused"; $0.checking = nil; $0.refusal = "no_proximity"; $0.bleCause = "denied"; $0.lanCause = "denied" }
        case "b-show": return with(base) { $0.role = "approver"; $0.phase = "showing_code"; $0.code = code }
        case "b-check": return with(chk) { $0.role = "approver"; $0.peerLabel = "Pixel 9"; $0.peerPlatform = "android" }
        case "b-check-btoff": return with(chk) { $0.role = "approver"; $0.hint = "bluetooth_off"; $0.phase = "proving_lan"; $0.checking = "wifi" }
        // security round F3: a same-network proof is approve-only (no history, "same network" wording); a Bluetooth proof shows the sheet at once, probing
        case "b-approve-lan": return with(ap) { $0.proven = "wifi"; var o = offer; o.historyAllowed = false; o.available = false; $0.offer = o }
        case "b-approve-probing": return with(ap) { var o = offer; o.estimating = true; o.available = false; $0.offer = o }
        case "b-fail-mismatch": return with(base) { $0.role = "approver"; $0.phase = "failed"; $0.failure = "identity_mismatch"; $0.peerLabel = "ThinkPad X1"; $0.peerPlatform = "windows" }
        case "b-fail-takeover": return with(base) { $0.role = "approver"; $0.phase = "failed"; $0.failure = "taken_over" }
        case "b-approve-sizing": return with(ap) { var o = offer; o = TransferOfferFfi(available: false, estimating: true, totalBytes: 0, textBytes: 0, recordCount: 0); o.historyAllowed = true; $0.offer = o }
        case "b-approve": return ap
        case "b-approve-nolan": return with(ap) { var o = TransferOfferFfi(available: false, estimating: false, totalBytes: 0, textBytes: 0, recordCount: 0); o.historyAllowed = true; $0.offer = o }
        case "b-bio": return with(ap) { $0.biometricPending = true }
        case "b-bio-fail": return with(ap) { $0.message = "biometric_failed" }
        case "b-done-xfer": return with(ap) { $0.phase = "transferring"; var t = tr; t.sending = true; $0.transfer = t }
        case "b-done-only": return with(ap) { $0.phase = "done"; $0.doneNoHistory = true }
        case "b-denied": return with(ap) { $0.phase = "refused"; $0.refusal = "denied" }
        case "b-expired": return with(ap) { $0.phase = "expired" }
        case "b-lost": return with(ap) { $0.phase = "failed"; $0.failure = "timeout" }
        case "c-a": return with(ap) { $0.phase = "refused"; $0.refusal = "no_proximity"; $0.bleCause = "not_found"; $0.lanCause = "not_found" }
        case "e-landing": return with(base) { $0.role = "new_device"; $0.phase = "transferring"; $0.peerLabel = "Pixel 9"; $0.transfer = tr }
        case "e-int": return with(base) { $0.role = "new_device"; $0.phase = "transferring"; $0.peerLabel = "Pixel 9"; var t = tr; t.reconnecting = true; $0.transfer = t }
        case "e-paused-me": return with(base) { $0.role = "new_device"; $0.phase = "transfer_paused"; $0.peerLabel = "Pixel 9"; $0.transfer = tr; $0.paused = "me" }
        case "e-paused-peer": return with(base) { $0.role = "new_device"; $0.phase = "transfer_paused"; $0.peerLabel = "Pixel 9"; $0.transfer = tr; $0.paused = "peer" }
        case "e-sealing": return with(base) { $0.role = "new_device"; $0.phase = "transferring"; $0.peerLabel = "Pixel 9"; var t = tr; t.bytesDone = 0; $0.transfer = t }
        case "e-done": return with(base) { $0.role = "new_device"; $0.phase = "done"; $0.peerLabel = "Pixel 9"; $0.doneMessages = 18204; $0.doneNoHistory = false }
        case "e-only": return with(base) { $0.role = "new_device"; $0.phase = "done"; $0.peerLabel = "Pixel 9"; $0.doneNoHistory = true }
        case "e-sender": return with(base) { $0.role = "approver"; $0.phase = "transferring"; $0.peerLabel = "ThinkPad X1"; var t = tr; t.sending = true; $0.transfer = t }
        case "e-partial": return with(base) { $0.role = "new_device"; $0.phase = "cancelled"; $0.partial = tr }
        case "f-sender": return with(base) { $0.role = "own_sender"; $0.phase = "awaiting_approval"; $0.peerLabel = "Pixel 9"; $0.peerPlatform = "android"; $0.offer = offer }
        case "f-sender-sizing": return with(base) { $0.role = "own_sender"; $0.phase = "awaiting_approval"; $0.peerLabel = "Pixel 9"; $0.peerPlatform = "android"; var o = offer; o.estimating = true; o.available = false; $0.offer = o }
        case "f-sender-bio": return with(base) { $0.role = "own_sender"; $0.phase = "awaiting_approval"; $0.peerLabel = "Pixel 9"; $0.peerPlatform = "android"; $0.offer = offer; $0.biometricPending = true }
        case "f-wait", "f-wait-slow": return with(own) { $0.phase = "awaiting_approval" }
        case "f-nonet": return with(own) { $0.phase = "refused"; $0.refusal = "no_proximity"; $0.lanCause = "not_found" }
        case "f-declined": return with(own) { $0.phase = "refused"; $0.refusal = "denied" }
        case "f-noanswer": return with(own) { $0.phase = "expired" }
        case "f-failed": return with(own) { $0.phase = "failed"; $0.failure = "protocol" }
        case "f-stopped": return with(own) { $0.phase = "failed"; $0.failure = "peer_aborted" }
        case "e-space": return with(own) { $0.phase = "failed"; $0.failure = "storage"; var t = tr; t.bytesDone = 0; $0.transfer = t }
        case "e-lost": return with(own) { $0.phase = "failed"; $0.failure = "network"; $0.transfer = tr }
        case "e-own": return with(own) { $0.phase = "transferring"; $0.transfer = tr }
        case "e-own-done": return with(own) { $0.phase = "done"; $0.doneMessages = 18204; $0.doneConversations = 42; $0.doneNoHistory = false }
        case "e-own-applying": return with(own) { $0.phase = "transferring"; var t = tr; t.bytesDone = t.bytesTotal; $0.transfer = t }
        default: return base
        }
    }
}
#else
func nearGalleryScreen() -> AnyView? { nil }
#endif
