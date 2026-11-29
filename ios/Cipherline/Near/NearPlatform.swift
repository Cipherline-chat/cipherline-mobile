import CoreBluetooth
import Foundation
import Network
import LocalAuthentication
import SwiftUI
import UIKit

// Everything the core asks of the phone (docs/handoff/near-sync.md "What the platforms implement"). Twin of android/.../near/NearPlatform.kt.
//
// Bluetooth: ONE non-connectable, nameless advertisement of the 128-bit UUID the core gives (CBAdvertisementDataServiceUUIDsKey only), and an
// UNFILTERED foreground scan (the UUID is derived per advertisement, so the scanner cannot know it) that hands every 128-bit service UUID it
// sees back to the core. Both are foreground-only and stop on every exit path (the core stops them, our own cap, the app leaves the screen,
// the session ends). Local network: on-link interface addresses from getifaddrs; the core opens its own listener / dials. Gate: LocalAuthentication.

// MARK: - Bluetooth

final class NearBle: NSObject, CBCentralManagerDelegate, CBPeripheralManagerDelegate {
    private var central: CBCentralManager?
    private var peripheral: CBPeripheralManager?
    private var wantAdvertise: CBUUID?
    private var wantScan = false
    private var seen = Set<String>()
    private var stopAdvWork: DispatchWorkItem?
    private var stopScanWork: DispatchWorkItem?
    private let lock = NSLock()
    private var centralState: CBManagerState = .unknown
    private var peripheralState: CBManagerState = .unknown
    /// Called (on the main queue) with each observed 128-bit service UUID, canonical lower-case text.
    var onSeen: (String) -> Void = { _ in }

    static var auth: NearBleAuth {
        switch CBManager.authorization {
        case .notDetermined: return .notDetermined
        case .restricted: return .restricted
        case .denied: return .denied
        case .allowedAlways: return .allowedAlways
        @unknown default: return .denied
        }
    }

    private static func map(_ s: CBManagerState) -> NearBleState {
        switch s {
        case .unknown: return .unknown
        case .resetting: return .resetting
        case .unsupported: return .unsupported
        case .unauthorized: return .unauthorized
        case .poweredOff: return .poweredOff
        case .poweredOn: return .poweredOn
        @unknown default: return .unknown
        }
    }

    /// Creating the managers is what shows the system Bluetooth prompt (first use only). Main thread.
    func touch() {
        if central == nil { central = CBCentralManager(delegate: self, queue: .main, options: [CBCentralManagerOptionShowPowerAlertKey: false]) }
        if peripheral == nil { peripheral = CBPeripheralManager(delegate: self, queue: .main, options: [CBPeripheralManagerOptionShowPowerAlertKey: false]) }
    }

    /// What `ble_adapter()` answers right now (callable from any thread).
    func adapter() -> NearAdapter {
        lock.lock(); let c = centralState, p = peripheralState; lock.unlock()
        // Both roles are needed (this phone advertises AND scans): the weaker state wins.
        let state: NearBleState
        let cs = Self.map(c), ps = Self.map(p)
        if cs == .unsupported || ps == .unsupported { state = .unsupported }
        else if cs == .unauthorized || ps == .unauthorized { state = .unauthorized }
        else if cs == .poweredOn && ps == .poweredOn { state = .poweredOn }
        else if cs == .poweredOff || ps == .poweredOff { state = .poweredOff }
        else { state = .unknown }
        return decideAdapter(auth: Self.auth, state: state)
    }

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        lock.lock(); centralState = central.state; lock.unlock()
        if central.state == .poweredOn && wantScan { beginScan() }
    }
    func peripheralManagerDidUpdateState(_ peripheral: CBPeripheralManager) {
        lock.lock(); peripheralState = peripheral.state; lock.unlock()
        if peripheral.state == .poweredOn, let u = wantAdvertise { beginAdvertise(u) }
    }

    // advertise
    func advertiseStart(_ text: String) {
        guard uuidBytes(fromCoreText: text) != nil else { return }
        touch()
        let u = CBUUID(string: text)
        wantAdvertise = u
        if peripheral?.state == .poweredOn { beginAdvertise(u) }
        stopAdvWork?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.advertiseStop() }
        stopAdvWork = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 24, execute: w)   // the core's cap is 20 s; ours is a backstop
    }
    private func beginAdvertise(_ u: CBUUID) {
        guard let p = peripheral else { return }
        if p.isAdvertising { p.stopAdvertising() }
        p.startAdvertising([CBAdvertisementDataServiceUUIDsKey: [u]])   // no local name, no manufacturer data, nothing else
    }
    func advertiseStop() {
        stopAdvWork?.cancel(); stopAdvWork = nil
        wantAdvertise = nil
        if let p = peripheral, p.isAdvertising { p.stopAdvertising() }
    }

    // scan
    func scanStart() {
        touch()
        wantScan = true
        seen.removeAll()
        if central?.state == .poweredOn { beginScan() }
        stopScanWork?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.scanStop() }
        stopScanWork = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 14, execute: w)   // the core's cap is 12 s
    }
    private func beginScan() {
        guard let c = central, !c.isScanning else { return }
        // No filter: the UUID we want is derived per advertisement. Foreground only (iOS delivers unfiltered results to a foreground app).
        c.scanForPeripherals(withServices: nil, options: [CBCentralManagerScanOptionAllowDuplicatesKey: true])
    }
    func scanStop() {
        stopScanWork?.cancel(); stopScanWork = nil
        wantScan = false
        if let c = central, c.isScanning { c.stopScan() }
    }

    /// Every exit path: the app leaves the screen, the session ends.
    func stopAll() { advertiseStop(); scanStop() }

    func centralManager(_ central: CBCentralManager, didDiscover peripheral: CBPeripheral, advertisementData: [String: Any], rssi RSSI: NSNumber) {
        var all: [CBUUID] = []
        for k in [CBAdvertisementDataServiceUUIDsKey, CBAdvertisementDataOverflowServiceUUIDsKey, CBAdvertisementDataSolicitedServiceUUIDsKey] {
            if let a = advertisementData[k] as? [CBUUID] { all += a }
        }
        for u in all {
            guard let t = scannedCoreText(rawBytes: [UInt8](u.data)) else { continue }   // 16-/32-bit and base-expanded UUIDs cannot be ours
            if seen.insert(t).inserted || seen.count > 4096 { onSeen(t) }
            if seen.count > 4096 { seen.removeAll() }
        }
    }
}

// MARK: - Network interfaces

/// The system's view of which interfaces are Wi-Fi or wired Ethernet (`NWPathMonitor`, `usesInterfaceType`). Started with the proximity sign-in; a
/// path that has not arrived yet reads as unknown (`nil`) and the interface list stays empty (the core falls through to "not found").
final class NearPathWatcher {
    static let shared = NearPathWatcher()
    private let monitor = NWPathMonitor()
    private let lock = NSLock()
    private var names: Set<String>?
    private init() {}
    func start() {
        monitor.pathUpdateHandler = { [weak self] path in
            // `availableInterfaces` lists every usable interface with its type: keep only Wi-Fi and wired Ethernet (a hotspot client reaches the
            // network over Wi-Fi; a Personal Hotspot host's bridge is not on this list).
            let ok = Set(path.availableInterfaces.filter { $0.type == .wifi || $0.type == .wiredEthernet }.map(\.name))
            self?.lock.lock(); self?.names = ok; self?.lock.unlock()
        }
        monitor.start(queue: DispatchQueue(label: "chat.cipherline.near.path"))
        // A path may already be known: read it synchronously once so the first session does not race the first callback.
        let cur = monitor.currentPath
        if cur.status != .requiresConnection || !cur.availableInterfaces.isEmpty {
            let ok = Set(cur.availableInterfaces.filter { $0.type == .wifi || $0.type == .wiredEthernet }.map(\.name))
            lock.lock(); names = ok; lock.unlock()
        }
    }
    var wifiOrWiredNames: Set<String>? { lock.lock(); defer { lock.unlock() }; return names }
}

enum NearNet {
    /// On-link addresses of Wi-Fi / Ethernet (and a Personal Hotspot's bridge) only: never cellular, never a VPN, never loopback, never AWDL.
    static func interfaces() -> [NetIfaceFfi] {
        var head: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&head) == 0, let first = head else { return [] }
        defer { freeifaddrs(head) }
        var out: [NetIfaceFfi] = []
        var p: UnsafeMutablePointer<ifaddrs>? = first
        while let cur = p {
            defer { p = cur.pointee.ifa_next }
            let name = String(cString: cur.pointee.ifa_name)
            let fl = Int32(cur.pointee.ifa_flags)
            guard shouldOfferInterface(name: name, isUp: fl & IFF_UP != 0, isRunning: fl & IFF_RUNNING != 0, isLoopback: fl & IFF_LOOPBACK != 0, wifiOrWiredNames: NearPathWatcher.shared.wifiOrWiredNames) else { continue }
            guard let addr = cur.pointee.ifa_addr, let mask = cur.pointee.ifa_netmask else { continue }
            let fam = Int32(addr.pointee.sa_family)
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            var prefix: UInt8?
            if fam == AF_INET {
                let m = mask.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr.s_addr }
                prefix = prefixLength(ofMask: withUnsafeBytes(of: m) { Array($0) })
            } else if fam == AF_INET6 {
                let m = mask.withMemoryRebound(to: sockaddr_in6.self, capacity: 1) { $0.pointee.sin6_addr }
                prefix = prefixLength(ofMask: withUnsafeBytes(of: m) { Array($0) })
            } else { continue }
            guard let pl = prefix,
                  getnameinfo(addr, socklen_t(addr.pointee.sa_len), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST) == 0 else { continue }
            let text = String(cString: host).split(separator: "%").first.map(String.init) ?? ""
            if text.isEmpty { continue }
            out.append(NetIfaceFfi(index: if_nametoindex(name), name: name, addr: text, prefixLen: pl))
        }
        return out
    }
}

// MARK: - The approval gate

/// The gate in front of every approval. There is no path that approves without it: the core signs nothing until it has our `.passed` for the request it
/// asked about, and every branch here ends in `Near.gateResult` (`.passed` only after a real authentication).
///
///  1. `LAContext.evaluatePolicy(.deviceOwnerAuthentication)`: Face ID / Touch ID, the device passcode as the fallback.
///  2. The enrolled biometrics changed since the last approval here (ScreenLock's domain-state check) and the Cipherline app PIN is on: the app PIN.
///  3. No passcode on the phone: the Cipherline app PIN when it is on. Neither: `.failed`, and the sheet says why instead of approving.
enum NearGate {
    private static let domainKey = "near.approve_domain"

    private static func domainState() -> (changed: Bool, now: String?) {
        let ctx = LAContext()
        var e: NSError?
        _ = ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &e)   // fills evaluatedPolicyDomainState
        let now = ctx.evaluatedPolicyDomainState?.base64EncodedString()
        let saved = Core.shared.engine.setting(key: domainKey)
        return (saved != nil && saved != now, now)
    }

    private static var appPinOn: Bool { ScreenLock.shared.settings.enabled && ScreenLock.shared.settings.verifier != nil }

    static func mode() -> NearGateMode {
        var e: NSError?
        let sys = LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &e)
        return decideGate(systemAvailable: sys, domainChanged: domainState().changed, appPinOn: appPinOn)
    }

    /// Set while the in-app PIN sheet is up (the UI collects it).
    static func request(id: String) {
        DispatchQueue.main.async {
            switch mode() {
            case .system: system(id)
            case .appPin: Near.shared.pinRequest = id
            case .none: Near.shared.gateResult(id, .failed)
            }
        }
    }

    private static func system(_ id: String) {
        let ctx = LAContext()
        ctx.localizedCancelTitle = "Cancel"
        let device = Near.shared.state.peerLabel ?? "this device"
        let reason = NS.f(NS.bioReason, ("device", device))
        let ds = domainState().now
        ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { ok, err in
            DispatchQueue.main.async {
                if ok {
                    if let ds { try? Core.shared.engine.setSetting(key: domainKey, value: ds) }   // the enrolment this approval trusted
                    Near.shared.gateResult(id, .passed)
                    return
                }
                let code = (err as? LAError)?.code
                // The person cancelled (button, tap outside, app went inactive) = retry offered; anything else (lockout, no passcode) = failed.
                let cancelled = code == .userCancel || code == .appCancel || code == .systemCancel
                Near.shared.gateResult(id, cancelled ? .cancelled : .failed)
            }
        }
    }

    private static var pinFails = 0
    private static var pinBlockedUntil = Date.distantPast

    /// The in-app PIN sheet's answer (nil = dismissed). 5 wrong PINs lock this gate for a minute (the Screen Lock's own throttle does not cover this path).
    @MainActor static func pinAnswered(id: String, pin: String?) async {
        Near.shared.pinRequest = nil
        guard let pin else { Near.shared.gateResult(id, .cancelled); return }
        let now = Date()
        var ok = false
        if now >= pinBlockedUntil { ok = await ScreenLock.shared.check(pin) }
        if ok { pinFails = 0; if let ds = domainState().now { try? Core.shared.engine.setSetting(key: domainKey, value: ds) } }
        else { pinFails += 1; if pinFails >= 5 { pinFails = 0; pinBlockedUntil = now.addingTimeInterval(60) } }
        Near.shared.gateResult(id, ok ? .passed : .failed)
    }
}

// MARK: - The platform object the core calls

final class IosNearPlatform: NearPlatformFfi {
    let ble = NearBle()

    func bleAdapter() -> BleAdapterFfi {
        // The first call from a core thread may be the first Bluetooth use: touch the managers on main (this is what shows the system prompt).
        if NearBle.auth == .notDetermined { DispatchQueue.main.async { self.ble.touch() } }
        switch ble.adapter() {
        case .unknown: return .unknown
        case .usable: return .usable
        case .off: return .off
        // iOS never shows the Bluetooth prompt twice: a refusal is always "denied permanently" (the pop-up's action is Open Settings).
        case .denied: return .deniedPermanently
        case .unsupported: return .unsupported
        }
    }
    func bleAdvertiseStart(uuid: String) { DispatchQueue.main.async { self.ble.advertiseStart(uuid) } }
    func bleAdvertiseStop() { DispatchQueue.main.async { self.ble.advertiseStop() } }
    func bleScanStart() { DispatchQueue.main.async { self.ble.scanStart() } }
    func bleScanStop() { DispatchQueue.main.async { self.ble.scanStop() } }
    func interfaces() -> [NetIfaceFfi] { NearNet.interfaces() }
    func requestBiometric(requestId: String, reason: String) { NearGate.request(id: requestId) }
}
