import AVFoundation
import Combine
import Foundation
import SwiftUI
import UIKit

/// What starts a session; `bluetooth` = the Bluetooth proof may be tried, so the system permission is asked first (UX spec D).
enum NearStart {
    case showCode(typed: Bool)
    case scanInvite(String)
    case approveScan(String)
    case approveTyped(String)
    case showInvite
    case ownRequest(String)
    var bluetooth: Bool { if case .ownRequest = self { return false }; return true }
}

/// The iOS side of the own-device LAN history transfer (always on: the only way history moves between this account's devices) and of
/// proximity sign-in (`enabled`, build flag `CL_NEAR_SIGNIN`, OFF by default: with it unset the first screen is today's sign-in, and the core
/// is configured transfer-only). Owns the core's single session state for the UI and the platform hooks. Twin of android/.../near/Near.kt.
final class Near: ObservableObject {
    static let shared = Near()

    /// `CL_NEAR_SIGNIN=1` at build time (xcodebuild … CL_NEAR_SIGNIN=1, or ios/Config/Version.local.xcconfig). Anything else = off.
    static let enabled: Bool = (Bundle.main.object(forInfoDictionaryKey: "CLNearSignin") as? String) == "1"


    @Published private(set) var state = Near.idle()
    /// The in-app PIN sheet is up for this approval request.
    @Published var pinRequest: String?
    /// A session start is waiting for the person to answer the system Bluetooth prompt.
    @Published private(set) var starting = false
    /// The Add a device page is on screen (so no incoming banner).
    @Published var pageOpen = false
    /// Pages the Near surfaces open (hosted by `NearHost`).
    @Published var addOpen = false
    @Published var pickOpen = false
    /// The device this phone asked for its history (the picker sets it): the core only knows it as "Your other device".
    var ownTarget: String?
    /// Its device id (xfer-bg): a rebuilt picker still shows the wait for it.
    var ownTargetId: String?
    /// The person left the picker on purpose (swipe-back) while its request still waits for the other device: withdraw it.
    func withdrawWaitingAsk() { if state.role == "own_receiver" && ownAskPending(phase: state.phase) { cancel() } }
    /// Ask the app to open Settings › Storage (the approve-only banner's "Restore a backup").
    @Published var openStorage = false
    #if DEBUG
    /// The last outcome handed to the core (the gallery's gate probe shows it).
    @Published var debugGate = "none yet"
    #endif
    var addInitial: String?

    private var platform: IosNearPlatform?
    private var configured: ObjectIdentifier?
    private var answered = Set<String>()
    private let listener = Listener()
    private var lanGrantedReported = false

    static func idle() -> NearStateFfi {
        NearStateFfi(phase: "idle", role: "none", rev: 0, code: nil, peerLabel: nil, peerPlatform: nil, checking: nil, hint: nil, proven: nil, offer: nil,
                     biometricPending: false, identity: nil, transfer: nil, refusal: nil, bleCause: nil, lanCause: nil, partial: nil, failure: nil, message: nil,
                     doneMessages: nil, doneConversations: nil, doneNoHistory: nil)
    }

    private final class Listener: NearListener {
        func onState(state: NearStateFfi) { DispatchQueue.main.async { Near.shared.apply(state) } }
    }

    private var engine: ClEngine? { StorageGuard.problem == nil ? Core.shared.engine : nil }

    /// Register the platform hooks with the core (once per engine: the engine is replaced after a storage repair). No-op with the flag off.
    func setUp() {
        guard let e = engine else { return }
        #if DEBUG
        if UserDefaults.standard.string(forKey: "nearscreen") != nil { return }   // the DEBUG gallery renders canned states: no live session may overwrite them
        #endif
        let id = ObjectIdentifier(e)
        if configured == id { return }
        configured = id
        let p = platform ?? IosNearPlatform()
        platform = p
        p.ble.onSeen = { [weak self] uuid in self?.engine?.nearBleSeen(uuid: uuid) }
        var work: String?
        if let base = try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true) {
            var dir = base.appendingPathComponent("near", isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            var rv = URLResourceValues(); rv.isExcludedFromBackup = true   // a half-received history is never an iCloud backup
            try? dir.setResourceValues(rv)
            work = dir.path
        }
        NearPathWatcher.shared.start()   // F3: only Wi-Fi / wired Ethernet interfaces (by the system's own path type) are offered to the core
        let caps = NearCapsFfi(phone: true, os: "ios", bleAdv: Self.enabled, bleScan: Self.enabled, lanListen: true, lanDial: true, concurrent: false)
        // Transfer-only: the core neither binds the device session (prod has no v14) nor starts a sign-in.
        if Self.enabled { e.nearConfigure(platform: p, caps: caps, workDir: work) } else { e.nearConfigureTransferOnly(platform: p, caps: caps, workDir: work) }
        e.nearSetListener(listener: listener)
        state = e.nearState()
    }

    private func apply(_ s: NearStateFfi) {
        state = s
        trackTransfer(s)
        keepAliveInBackground(s)
        // A local-network proof worked, so Local Network access is granted (core: `lan_cause` stays accurate for the next refusal). iOS has no passive signal
        // for DENIED (no API without Bonjour, and a probe would itself raise the prompt before any real use): see docs/handoff/near-ios.md.
        if s.proven == "wifi" && !lanGrantedReported { lanGrantedReported = true; engine?.nearSetLocalNetwork(state: "granted") }
        if !isLive(phase: s.phase) { platform?.ble.stopAll() }
    }

    // MARK: background (iOS suspends a backgrounded app: ask for the system's grace time while bytes move; the transfer resumes by itself after)
    private var bgTask: UIBackgroundTaskIdentifier = .invalid
    private func keepAliveInBackground(_ s: NearStateFfi) {
        if keepsTransferAlive(role: s.role, phase: s.phase) {
            if bgTask == .invalid { bgTask = UIApplication.shared.beginBackgroundTask(withName: "history-transfer") { [weak self] in self?.endBackgroundTime() } }
        } else { endBackgroundTime() }
    }
    private func endBackgroundTime() { if bgTask != .invalid { UIApplication.shared.endBackgroundTask(bgTask); bgTask = .invalid } }

    /// The app left the screen: Bluetooth is foreground-only.
    func onBackground() { platform?.ble.stopAll() }

    // MARK: permissions (the pop-up)

    /// What is wrong before any session (`near_readiness()`): the pop-up shows it up front on the Add a device page.
    @Published private(set) var readiness: [NearNeedFfi] = []

    /// Recompute `readiness`. Never raises a system prompt: with Bluetooth not yet asked nothing is read (the prompt belongs to the moment a
    /// check needs it, spec D); with it allowed the managers are created (no prompt) so "off" is known.
    func checkReadiness() {
        guard Self.enabled else { return }
        setUp()
        guard let p = platform, let e = engine else { return }
        if NearBle.auth == .notDetermined { readiness = []; return }
        p.ble.touch()
        Task { @MainActor in
            for _ in 0..<10 where p.ble.adapter() == .unknown { try? await Task.sleep(nanoseconds: 100_000_000) }
            self.readiness = e.nearReadiness()
        }
    }

    /// Back from Settings / Control Center: re-read the permissions into the live session (`needs`), so a waiting check resumes in the SAME
    /// session, and refresh the up-front list.
    func onActive() {
        guard configured != nil, let e = engine else { return }
        e.nearPermissionsChanged()
        if !readiness.isEmpty || pageOpen { checkReadiness() }
    }

    /// "Use Wi‑Fi instead": stop waiting for Bluetooth; the check moves to the local network now.
    func skipBluetooth() { engine?.nearSkipBluetooth() }

    // MARK: transfer timing (ETA)

    private(set) var transferStarted: Date?
    private func trackTransfer(_ s: NearStateFfi) {
        if s.phase == "transferring" { if transferStarted == nil { transferStarted = Date() } } else if s.phase != "transfer_paused" { transferStarted = nil }
    }
    func eta(for t: TransferProgressFfi?) -> Int? {
        guard let t, let at = transferStarted else { return nil }
        return etaMinutes(elapsedMs: Int64(Date().timeIntervalSince(at) * 1000), done: Int64(t.bytesDone), total: Int64(t.bytesTotal))
    }

    // MARK: starting

    /// Start a session. Asks for Bluetooth first when the proof may use it and the person has not answered yet (the system prompt is the only
    /// explanation iOS gets: spec D). `onError` gets the core's plain sentence for a text that is not a Cipherline code.
    func start(_ s: NearStart, onError: @escaping (String) -> Void = { _ in }) {
        setUp()
        guard let p = platform, engine != nil else { return }
        if s.bluetooth && needsBluetoothAsk(auth: NearBle.auth) {
            starting = true
            p.ble.touch()
            Task { @MainActor in
                // Wait for the answer (or for the radio to turn out not to exist: the simulator), at most 30 s, then carry on either way.
                for _ in 0..<150 {
                    if NearBle.auth != .notDetermined || p.ble.adapter() == .unsupported { break }
                    try? await Task.sleep(nanoseconds: 200_000_000)
                }
                self.starting = false
                self.run(s, onError)
            }
            return
        }
        run(s, onError)
    }

    private func run(_ s: NearStart, _ onError: (String) -> Void) {
        guard let e = engine else { return }
        do {
            switch s {
            case let .showCode(typed): try e.nearShowCode(typed: typed)
            case let .scanInvite(qr): try e.nearScanInvite(qrText: qr)
            case let .approveScan(qr): try e.nearApproveScan(qrText: qr)
            case let .approveTyped(text): try e.nearApproveTyped(text: text)
            case .showInvite: try e.nearShowInvite()
            case let .ownRequest(id): try e.nearOwnRequest(targetDeviceId: id)
            }
        } catch { onError(errorText(error)) }
    }

    // MARK: commands

    func approve(transfer: Bool, attachments: Bool) { _ = engine?.nearApprove(transfer: transfer, includeAttachments: attachments) }
    func deny() { _ = engine?.nearDeny() }
    func confirmIdentity() { _ = engine?.nearConfirmIdentity() }
    func rejectIdentity() { _ = engine?.nearRejectIdentity() }
    func cancel() { starting = false; engine?.nearCancel(); platform?.ble.stopAll() }
    /// Each request id is answered once; the core signs nothing until it has a `.passed` for the id it asked about.
    func gateResult(_ id: String, _ outcome: BioOutcomeFfi) {
        #if DEBUG
        debugGate = "\(id): \(outcome)"
        #endif
        guard answered.insert(id).inserted else { return }
        if answered.count > 64 { answered.removeAll() }
        engine?.nearBiometricResult(requestId: id, outcome: outcome)
    }

    #if DEBUG
    /// Test / screenshot hook: a state to render without a core session (DEBUG builds only).
    func debugState(_ s: NearStateFfi?) { state = s ?? Near.idle() }
    func debugReadiness(_ n: [NearNeedFfi]) { readiness = n }
    #endif
}

/// Banner dismissals that last (per process) or for good (per account, a core setting).
final class NearBannerState: ObservableObject {
    static let shared = NearBannerState()
    @Published var doneDismissed = false
    @Published var detailsOpen = false
    @Published var stopAsk = false
    /// Set for a few seconds after "Keep what arrived" finished.
    @Published var note: String?
    @Published var onlyGone: Bool
    private static let onlyKey = "near_only_banner_dismissed"
    private init() { onlyGone = Self.read() }
    private static func read() -> Bool { Core.shared.engine.setting(key: onlyKey) == "true" }
    func refreshOnly() { onlyGone = Self.read() }
    func dismissOnly() { try? Core.shared.engine.setSetting(key: Self.onlyKey, value: "true"); onlyGone = true }
}
