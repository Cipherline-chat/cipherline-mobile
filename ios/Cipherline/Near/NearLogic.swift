import Foundation

// Pure decisions for proximity sign-in (Foundation only, so they are unit-tested in CipherlineLogicTests):
// the Bluetooth authorization / adapter table, the camera card rule, UUID conversion, on-link interface filtering, the
// state -> screen mapping, banner priority, the transfer ETA rule, typed-code normalisation and the wording of the causes.
// Spec: docs/plans/proximity-signin-ux.md (D, §2, §3). Twin of android/.../near/NearLogic.kt.

// MARK: - Bluetooth: authorization + adapter state -> what the core is told

/// `CBManagerAuthorization`, without importing CoreBluetooth.
enum NearBleAuth { case notDetermined, restricted, denied, allowedAlways }
/// `CBManagerState`.
enum NearBleState { case unknown, resetting, unsupported, unauthorized, poweredOff, poweredOn }
/// `BleAdapterFfi`.
enum NearAdapter: Equatable { case unknown, usable, off, denied, unsupported }

/// What `ble_adapter()` answers. Order matters: no radio at all is reported first (the simulator: nothing to ask permission for), then a
/// refusal by the person (denied / restricted / unauthorized), then "still deciding" (`unknown`: the core waits up to 3 s, then falls
/// through to the local network), then off, then usable.
func decideAdapter(auth: NearBleAuth, state: NearBleState) -> NearAdapter {
    if state == .unsupported { return .unsupported }
    if auth == .denied || auth == .restricted || state == .unauthorized { return .denied }
    if auth == .notDetermined { return .unknown }
    switch state {
    case .unknown, .resetting: return .unknown
    case .poweredOff: return .off
    case .poweredOn: return .usable
    case .unsupported, .unauthorized: return .unsupported   // handled above
    }
}

/// Touch the Bluetooth managers (which is what shows the system prompt) BEFORE the session starts, so the answer is in by the time the
/// check needs it. iOS has no pre-prompt sheet (spec D): the purpose string is the only explanation.
func needsBluetoothAsk(auth: NearBleAuth) -> Bool { auth == .notDetermined }

// MARK: - Camera card (spec A: no OS prompt on open)

enum NearCameraAuth { case notDetermined, restricted, denied, authorized }
enum NearCameraCard { case allowCard, off, scanner }

/// The first screen shows the "Allow camera" card until the person taps it; denied / restricted = the "Camera access is off" card.
func cameraCard(_ a: NearCameraAuth) -> NearCameraCard {
    switch a {
    case .notDetermined: return .allowCard
    case .denied, .restricted: return .off
    case .authorized: return .scanner
    }
}

// MARK: - UUIDs

// The core hands over canonical 8-4-4-4-12 lower-case text whose byte order is big-endian (cl_near::ble::uuid_string). `CBUUID(string:)` takes
// the same text and `CBUUID.data` returns the same big-endian bytes; the little-endian reversal on the air is CoreBluetooth's business.

private let baseSuffix = "-0000-1000-8000-00805f9b34fb"

/// 16 bytes (big-endian) of a canonical UUID text; nil for anything else.
func uuidBytes(fromCoreText s: String) -> [UInt8]? {
    let chars = Array(s)
    guard chars.count == 36, [8, 13, 18, 23].allSatisfy({ chars[$0] == "-" }) else { return nil }
    let hex = chars.filter { $0 != "-" }
    guard hex.count == 32 else { return nil }
    var out: [UInt8] = []
    var i = 0
    while i < 32 {
        guard let b = UInt8(String(hex[i...i + 1]), radix: 16) else { return nil }
        out.append(b); i += 2
    }
    return out
}

/// Lower-case 8-4-4-4-12 text of 16 big-endian bytes (what `near_ble_seen` wants).
func coreUuidText(bytes: [UInt8]) -> String? {
    guard bytes.count == 16 else { return nil }
    let h = bytes.map { String(format: "%02x", $0) }.joined()
    let c = Array(h)
    return String(c[0..<8]) + "-" + String(c[8..<12]) + "-" + String(c[12..<16]) + "-" + String(c[16..<20]) + "-" + String(c[20..<32])
}

/// 16- and 32-bit UUIDs arrive expanded onto the Bluetooth base UUID: they are not 128-bit service UUIDs and cannot be ours.
func isBaseExpanded(_ text: String) -> Bool { text.lowercased().hasSuffix(baseSuffix) }

/// What to feed the core from one observed UUID's raw bytes: 16 bytes only, and never the base-expanded form.
func scannedCoreText(rawBytes: [UInt8]) -> String? {
    guard rawBytes.count == 16, let t = coreUuidText(bytes: rawBytes), !isBaseExpanded(t) else { return nil }
    return t
}

// MARK: - On-link interfaces

/// Interfaces whose addresses may be offered to the other device: Wi-Fi / Ethernet (`en*`) and a Personal Hotspot's own bridge (`bridge*`).
/// Never cellular (`pdp_ip*`), VPN / tunnels (`utun*`, `ipsec*`, `ppp*`, `gif*`, `stf*`), Apple Wireless Direct Link / low-latency WLAN
/// (`awdl*`, `llw*`), the loopback, or the access-point side of anything else (`ap*`).
func isOnLinkInterfaceName(_ name: String) -> Bool {
    let n = name.lowercased()
    for bad in ["pdp_ip", "utun", "ipsec", "ppp", "gif", "stf", "awdl", "llw", "lo", "ap", "anpi", "xhc", "vmenet", "p2p"] where n.hasPrefix(bad) { return false }
    return n.hasPrefix("en") || n.hasPrefix("bridge")
}

/// An interface is offered only when it is up, running and not a loopback, its name is not on the deny-list, AND the system's own path says it is
/// Wi-Fi or wired Ethernet (`NWPath` interface type, security round F3): `wifiOrWiredNames` = the names of those interfaces, `nil` = the path is not known
/// yet (fail closed: offer nothing rather than a guess). Never cellular, VPN, AWDL or a tunnel, whatever their names look like.
func shouldOfferInterface(name: String, isUp: Bool, isRunning: Bool, isLoopback: Bool, wifiOrWiredNames: Set<String>?) -> Bool {
    guard let wifiOrWiredNames, wifiOrWiredNames.contains(name) else { return false }
    return isUp && isRunning && !isLoopback && isOnLinkInterfaceName(name)
}

/// Prefix length of a netmask given as its raw bytes (4 for IPv4, 16 for IPv6). A non-contiguous mask is rejected (nil).
func prefixLength(ofMask bytes: [UInt8]) -> UInt8? {
    var ones = 0
    var seenZero = false
    for b in bytes {
        for bit in stride(from: 7, through: 0, by: -1) {
            if (b >> UInt8(bit)) & 1 == 1 { if seenZero { return nil }; ones += 1 } else { seenZero = true }
        }
    }
    return UInt8(ones)
}

// MARK: - state -> screen

enum NearScreen: Equatable { case none, preparing, showCode, scanning, checking, awaitApproval, approving, approved, transferring, paused, done, refused, expired, cancelled, failed }

func screenFor(phase: String) -> NearScreen {
    switch phase {
    case "creating_session": return .preparing
    case "showing_code": return .showCode
    case "scanning": return .scanning
    case "peer_connected", "negotiating", "proving_ble", "proving_lan", "proof_verified": return .checking
    case "awaiting_approval": return .awaitApproval
    case "approving": return .approving
    case "approved": return .approved
    case "transferring": return .transferring
    case "transfer_paused": return .paused
    case "done": return .done
    case "refused": return .refused
    case "expired": return .expired
    case "cancelled": return .cancelled
    case "failed": return .failed
    default: return .none
    }
}

/// A live session: something the person may need to see or cancel.
func isLive(phase: String) -> Bool {
    [NearScreen.preparing, .showCode, .scanning, .checking, .awaitApproval, .approving, .approved, .transferring, .paused].contains(screenFor(phase: phase))
}

// MARK: - transfer ETA (spec §2): only after >= 10 s of steady throughput AND >= 5 % received; minutes, never seconds

func etaMinutes(elapsedMs: Int64, done: Int64, total: Int64) -> Int? {
    if total <= 0 || done <= 0 || elapsedMs < 10_000 || done * 20 < total { return nil }
    let remainingMs = Double(total - done) * Double(elapsedMs) / Double(done)
    return max(1, Int((remainingMs / 60_000).rounded(.up)))
}

func fmtBytes(_ b: Int64) -> String {
    if b >= 1 << 30 { return String(format: "%.1f GB", Double(b) / 1073741824.0) }
    if b >= 1 << 20 { return String(format: "%.0f MB", Double(b) / 1048576.0) }
    if b >= 1 << 10 { return String(format: "%.0f KB", Double(b) / 1024.0) }
    return "\(b) B"
}

// MARK: - typed codes

/// Crockford-style input: upper-case, O -> 0, I / L -> 1, anything not a letter or digit dropped, at most 8 characters.
func normalizeTyped(_ raw: String) -> String {
    String(raw.uppercased().filter { $0.isLetter || $0.isNumber }.map { c -> Character in
        switch c { case "O": return "0"; case "I", "L": return "1"; default: return c }
    }.prefix(8))
}
/// `K7QM-42F8` -> `K7QM·42F8`.
func typedDisplay(_ code: String) -> String {
    let s = code.filter { $0.isLetter || $0.isNumber }
    return s.count == 8 ? String(s.prefix(4)) + "·" + String(s.dropFirst(4)) : code
}
/// `K 7 Q M, 4 2 F 8` for VoiceOver.
func typedSpelled(_ code: String) -> String {
    let s = Array(code.filter { $0.isLetter || $0.isNumber })
    if s.count == 8 { return s[0..<4].map(String.init).joined(separator: " ") + ", " + s[4..<8].map(String.init).joined(separator: " ") }
    return s.map(String.init).joined(separator: " ")
}

// MARK: - wording of the "Tried:" line

func bleCauseText(_ cause: String?) -> String {
    switch cause {
    case "off": return "Bluetooth was off"
    case "denied": return "not allowed to use Bluetooth"
    case "no_adapter": return "no Bluetooth on this device"
    case "skipped": return "not tried"
    default: return "didn’t find it nearby"
    }
}
func lanCauseText(_ cause: String?) -> String {
    switch cause {
    case "denied": return "local network access is off"
    case "firewall": return "blocked by a firewall"
    case "skipped": return "not tried"
    default: return "not on the same network"
    }
}
/// Both proofs were blocked by permissions, not by distance (`C-n-perm`).
func bothBlockedByPermission(ble: String?, lan: String?) -> Bool { (ble == "denied" || ble == "no_adapter") && lan == "denied" }

/// What a scanned / pasted text is, before anything is sent to the core.
enum NearCodeKind { case notOurs, cipherline }
func classifyNearText(_ t: String) -> NearCodeKind {
    let s = t.trimmingCharacters(in: .whitespacesAndNewlines)
    return s.hasPrefix("CLN1:") || s.hasPrefix("cipherline://near") ? .cipherline : .notOurs
}

// MARK: - which banner (spec E)

enum NearBannerKind: Equatable { case incoming, transferring, reconnecting, paused, done, only, partial, receiveFailed }

/// Banner priority is fixed here: incoming review > a running transfer > what the transfer left behind. nil = nothing to show.
func bannerFor(role: String, phase: String, reconnecting: Bool, pageOpen: Bool, doneNoHistory: Bool?, hasPartial: Bool, doneDismissed: Bool, onlyDismissed: Bool, paused: String? = nil, hadTransfer: Bool = false, failure: String? = nil) -> NearBannerKind? {
    let sender = role == "approver" || role == "own_sender"
    let screen = screenFor(phase: phase)
    if role == "approver" && !pageOpen && (screen == .checking || screen == .awaitApproval) { return .incoming }
    // Paused on purpose (`paused` = "me" | "peer") is not a dropped connection (`transfer_paused` with paused == nil: it resumes by itself).
    if paused != nil && (phase == "transferring" || phase == "transfer_paused") { return .paused }
    if phase == "transfer_paused" || (phase == "transferring" && reconnecting) { return .reconnecting }
    if phase == "transferring" { return .transferring }
    if phase == "done" && role == "new_device" && doneNoHistory == true { return onlyDismissed ? nil : .only }
    if phase == "done" && role != "none" && !doneDismissed && !(sender && doneNoHistory == true) { return .done }
    if hasPartial && (phase == "cancelled" || phase == "failed" || phase == "refused") { return .partial }
    // The receiving side broke after the transfer began and nothing is kept (no room, the link died): the picker is gone by then, so say it here.
    // xfer-bg: a request the app was closed in (core failure `interrupted`, reported at the next start) gets the same banner: nothing else is on screen.
    if phase == "failed" && role == "own_receiver" && (hadTransfer || failure == "interrupted") && !doneDismissed && !pageOpen { return .receiveFailed }
    return nil
}

// MARK: - approval gate decision

enum NearGateMode: Equatable { case system, appPin, none }

/// Which gate approves. `systemAvailable` = `canEvaluatePolicy(.deviceOwnerAuthentication)` (a passcode is set). When the enrolled biometrics changed
/// since the last approval on this phone (`domainChanged`, ScreenLock's check: a face or finger was added or removed) and the Cipherline app
/// PIN is on, the app PIN is asked instead of trusting the new enrolment. No gate at all = the approve buttons stay disabled.
func decideGate(systemAvailable: Bool, domainChanged: Bool, appPinOn: Bool) -> NearGateMode {
    if domainChanged && appPinOn { return .appPin }
    if systemAvailable { return .system }
    return appPinOn ? .appPin : .none
}


/// What the approval sheet offers for the history (security round F3). `lanOnly` = a same-network proof: approve only, never a transfer.
enum HistoryUi: Equatable { case lanOnly, probing, available, unavailable }

/// `historyAllowed` is the core's verdict (true only after a Bluetooth proof); a nil (older core) reads as `proven == "wifi"`.
/// After a Bluetooth proof the sheet is on screen at once and `.probing` flips to `.available` / `.unavailable` when the background Wi-Fi probe ends;
/// "Approve only" is enabled in every state, "Approve and transfer history" only in `.available`.
func historyUi(historyAllowed: Bool?, proven: String?, estimating: Bool, available: Bool) -> HistoryUi {
    if historyAllowed == false || (historyAllowed == nil && proven == "wifi") { return .lanOnly }
    if estimating { return .probing }
    return available ? .available : .unavailable
}

/// How a transfer this phone ASKED for ended before any byte moved (the picker's end screens). Expiry and "did not answer" are their own
/// outcome: only a missing local network (or a lost connection) reads "isn't on the same Wi-Fi" (found live, lan-transfer e2e B5: a request
/// that waited minutes for a desktop busy preparing a 300 MB history ended on "not on the same Wi-Fi").
/// The own-device request is still waiting for the other device (leaving the picker withdraws it).
func ownAskPending(phase: String) -> Bool { [NearScreen.preparing, .checking, .awaitApproval, .approving].contains(screenFor(phase: phase)) }

/// The other device approved and the network leg is up: the transfer runs (or ran) under the banner, so the picker closes and never cancels it.
func ownTransferBegun(phase: String) -> Bool { [NearScreen.transferring, .paused, .done].contains(screenFor(phase: phase)) }

/// `timedOut` is also the "other device too old" case: an old device never answers, and no app version is listed to tell in advance.
/// `busy` = the other device's app declined because it was in another session (core refusal `busy`, answer revision 2); `earlierRequest` =
/// an older version still shows this phone's earlier request and says no to every new one until that is answered or times out (core
/// refusal `earlier_request`, "the PC said no", 2026-11-25). Neither is the person's "not now".
enum OwnAskEnd: Equatable { case noNetwork, timedOut, declined, busy, earlierRequest, stopped, failed }

func ownAskEnd(screen: NearScreen, refusal: String?, failure: String?) -> OwnAskEnd {
    switch screen {
    case .refused:
        switch refusal {
        case "no_proximity": return .noNetwork
        case "busy": return .busy
        case "earlier_request": return .earlierRequest
        default: return .declined
        }
    case .expired: return .timedOut
    default:
        switch failure {
        case "timeout", "no_answer", "session_gone": return .timedOut
        case "network": return .noNetwork
        case "peer_aborted": return .stopped
        default: return .failed
        }
    }
}

/// How a receiving transfer ended after it began, when nothing is kept: no room, or the link died.
enum ReceiveEnd: Equatable { case noSpace, lost, interrupted }
func receiveEnd(failure: String?) -> ReceiveEnd { failure == "storage" ? .noSpace : failure == "interrupted" ? .interrupted : .lost }

/// The picker's "last active" words for `last_active_on` (YYYY-MM-DD) or `last_seen_at` (ISO): "today", "yesterday", "Nov 20", "Nov 20, 2025".
func lastActiveText(_ raw: String?, today: Date, calendar: Calendar = Calendar(identifier: .gregorian)) -> String {
    guard let raw, raw.count >= 10 else { return "a while ago" }
    let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.calendar = calendar; f.timeZone = calendar.timeZone; f.dateFormat = "yyyy-MM-dd"
    guard let day = f.date(from: String(raw.prefix(10))) else { return "a while ago" }
    let d0 = calendar.startOfDay(for: today), d1 = calendar.startOfDay(for: day)
    let diff = calendar.dateComponents([.day], from: d1, to: d0).day ?? 99
    if diff == 0 { return NS.fPickToday }
    if diff == 1 { return NS.fPickYesterday }
    let o = DateFormatter(); o.locale = Locale(identifier: "en_US"); o.calendar = calendar; o.timeZone = calendar.timeZone
    o.dateFormat = calendar.component(.year, from: day) == calendar.component(.year, from: today) ? "MMM d" : "MMM d, yyyy"
    return o.string(from: day)
}

/// The receiver's summary line: messages and chats when the core counted them.
func doneLine(messages: UInt32?, chats: UInt32?, device: String) -> String {
    let n = Int(messages ?? 0)
    let m = n.formatted() + (n == 1 ? " message" : " messages")
    if let c = chats, c > 0 { return NS.f(NS.eDoneSChats, ("messages", m), ("chats", c == 1 ? "1 chat" : "\(Int(c).formatted()) chats"), ("device", device)) }
    return NS.f(NS.eDoneS, ("messages", m), ("device", device))
}

/// The phases in which bytes of a history transfer move or wait to resume (iOS asks for background time then).
func keepsTransferAlive(role: String, phase: String) -> Bool {
    if ["own_receiver", "own_sender", "approver", "new_device"].contains(role) && (phase == "transferring" || phase == "transfer_paused") { return true }
    // xfer-bg (owner: "transferring history doesn't work … I have to go out of my app to get the authenticator code"): an own-device transfer is set up
    // entirely over messages (answer, then the local-network proof), and the computer waits only ~20 s for each step. The asking phone keeps going
    // from the moment it asks (the person typically leaves to read an authenticator code for the computer's gate); the holding phone from the
    // moment the person approved (before that, its sheet is on screen).
    if role == "own_receiver" { return ownSetupPhases.contains(phase) || phase == "awaiting_approval" }
    if role == "own_sender" { return ownSetupPhases.contains(phase) }
    return false
}
/// Between an answer and the first byte: the local-network proof.
let ownSetupPhases: Set<String> = ["peer_connected", "negotiating", "proving_lan", "proof_verified", "approving", "approved"]

/// A device the picker lets the person choose. A phone is always offered: phones open their gateway socket without a `device_id`, so the API's
/// per-device `connected` flag is false for every phone for ever (B3; the desktop picker does the same). A computer that is not connected stays greyed.
func pickerSelectable(platform: String?, connected: Bool) -> Bool {
    connected || ["ios", "android"].contains((platform ?? "").lowercased())
}

/// The receiver holds every byte but the core is still adding the history to the chats: the phase stays `transferring` with the counters at
/// total/total, so the banner says "Adding it to your chats…" instead of freezing on "112 of 112 MB, about 1 min left" (B8). Receiving side only.
func isApplying(role: String, phase: String, paused: String?, reconnecting: Bool, bytesDone: UInt64, bytesTotal: UInt64) -> Bool {
    role != "approver" && role != "own_sender" && phase == "transferring" && paused == nil && !reconnecting && bytesTotal > 0 && bytesDone >= bytesTotal
}

/// A device name from the server's directory is untrusted display text: control characters, every bidi override / isolate / mark and the
/// zero-width characters are removed, the result is trimmed and capped at 64 characters. The same rule as the core's `near::own::clean_label`
/// and the desktop's `safeLabel` (security round L8). The holder sheet and the biometric prompt get the core's already-cleaned label;
/// this covers the picker, which shows the directory's name directly. Empty in, empty out (callers supply the fallback).
func cleanLabel(_ s: String?) -> String {
    guard let s else { return "" }
    let kept = s.unicodeScalars.filter { u in
        let v = u.value
        let ctrl = v < 0x20 || (0x7f...0x9f).contains(v)
        let hidden = v == 0x061c || (0x200b...0x200f).contains(v) || v == 0x2028 || v == 0x2029 || (0x202a...0x202e).contains(v) || v == 0x2060 || (0x2066...0x2069).contains(v) || v == 0xfeff
        return !ctrl && !hidden
    }
    var out = String.UnicodeScalarView(); out.append(contentsOf: kept)
    return String(String(out).trimmingCharacters(in: .whitespacesAndNewlines).prefix(64))
}
