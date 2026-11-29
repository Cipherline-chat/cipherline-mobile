import SwiftUI
import UIKit

// Closed-beta diagnostics — twin of android ui/BetaDiagnostics.kt (diagnostics lane; WRITTEN WITHOUT A
// MAC, NOT COMPILED). Desktop: diagnostics/BetaDiagnosticsHost, BetaDiagnosticsSetting, CallRatingCard,
// utils/betaDiagnostics/*; the logic and every gate live in the core (cl_sync::beta_diag).
//
// Sent only while ALL of: the server says `beta_diagnostics: true` (GET /client-status), the person
// switched "Share beta diagnostics" ON (opt-in, off by default, per account on this phone), someone is
// signed in. Automatically: scrubbed failure reports (codes and counts), one device profile per
// session, one quality summary per call. The ONE thing sent with sharing OFF: a call rating the person
// submits on the post-call card, with that call's quality summary (desktop's stated exception).
// Never message content, names or who you talk to. A build the server does not know yet is dropped quietly.
//
// The call-stats sampler is `Calls/CallStatsSampler.swift` (started and stopped by `CallBeta`): every 5 s it feeds the
// core one network sample. A call with nothing measured in it sends no summary and prompts for no rating.

@MainActor
final class BetaDiag: ObservableObject {
    static let shared = BetaDiag()
    struct Card: Equatable { let held: Bool; let at: Date }
    @Published var card: Card?
    /// Cached by the host so hot paths can skip the FFI hop while collection is off.
    private(set) var active = false

    func setActive(_ on: Bool) { active = on }

    /// Report one event. `detail` = enums / numbers / bools only (anything else is dropped by the core).
    nonisolated func report(_ kind: String, _ detail: [String: Any]? = nil, message: String? = nil) {
        Task.detached {
            let d = detail.flatMap { try? JSONSerialization.data(withJSONObject: $0) }.flatMap { String(data: $0, encoding: .utf8) }
            if betaReport(kind: kind, detailJson: d, message: message) { await Core.shared.engine.betaFlush() }
        }
    }

    /// The call ended: the core queues the summary (sharing on) and decides the every-25th-call card.
    func callEnded() {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        Task {
            let e = Core.shared.engine.betaCallEnd(nowMs: now)
            if e.showCard { card = Card(held: e.held, at: Date()) }
            await Core.shared.engine.betaFlush()
        }
    }

    /// Dev builds only: make the next eligible call the 25th.
    static var devBuild: Bool { !ApiEnv.base.contains("cipherline.chat") }
}

/// Coarse hardware class only — counts, buckets; no serial, no account, no handset name, no device list.
func betaProfile() -> BetaProfileInputFfi {
    let v = ProcessInfo.processInfo.operatingSystemVersion
    let sha = Bundle.main.object(forInfoDictionaryKey: "CLGitSha") as? String ?? "unknown"
    var sys = utsname(); uname(&sys)
    let machine = withUnsafePointer(to: &sys.machine) { $0.withMemoryRebound(to: CChar.self, capacity: 1) { String(cString: $0) } }
    let audio = AVAudioSessionCounts.read()
    let net = "unknown"   // wifi / cellular / ethernet needs an NWPathMonitor reading; the server accepts `unknown`
    return BetaProfileInputFfi(
        osVersion: "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)",
        buildCommit: sha.range(of: "^[0-9a-f]{7,40}$", options: .regularExpression) != nil ? sha : "unknown",
        arch: "arm64",
        cpuModelClass: machine.hasPrefix("iPhone") || machine.hasPrefix("iPad") ? "Apple SoC" : "unknown",
        cpuCores: UInt32(ProcessInfo.processInfo.activeProcessorCount),
        ramGb: Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824.0,
        gpuVendor: "Apple", gpuRenderer: "Apple GPU", gpuAccel: true,
        displays: 1, maxScaleFactor: Double(UIScreen.main.scale),
        audioInputs: UInt32(audio.inputs), audioOutputs: UInt32(audio.outputs), cameraCount: 2,
        networkType: net, locale: Locale.current.language.languageCode?.identifier ?? "xx"
    )
}

import AVFoundation
private enum AVAudioSessionCounts {
    static func read() -> (inputs: Int, outputs: Int) {
        let s = AVAudioSession.sharedInstance()
        return (s.availableInputs?.count ?? 0, s.currentRoute.outputs.count)
    }
}

/// Mounted once for the signed-in app (CipherlineApp `.background`): opens the core's signed-in gate,
/// closes it on sign-out, flushes every minute, sends the profile when collection turns on, and shows
/// the post-call rating card.
struct BetaDiagnosticsHost: View {
    @ObservedObject private var diag = BetaDiag.shared
    @ObservedObject private var call = CallManager.shared
    @Environment(\.scenePhase) private var scene
    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .task {
                Core.shared.engine.betaStart(appVersion: ApiEnv.appVersion, platform: "ios")
                CallBeta.attach(CallManager.shared)
                var was = false
                var ticks = 0
                while !Task.isCancelled {
                    let on = betaState().active
                    diag.setActive(on)
                    if on && !was { Core.shared.engine.betaSendProfile(p: betaProfile()); await Core.shared.engine.betaFlush() }
                    was = on
                    ticks += 1
                    if on && ticks % 30 == 0 { await Core.shared.engine.betaFlush() }
                    try? await Task.sleep(nanoseconds: 2_000_000_000)
                }
            }
            .onDisappear { diag.setActive(false); diag.card = nil; Core.shared.engine.betaStop() }
            .sheet(isPresented: Binding(get: { shouldShow }, set: { if !$0 { dismiss() } })) { ClPopupHost {
                if let c = diag.card { CallRatingSheet(card: c) { dismiss() }.presentationDetents([.medium, .large]) }
            } }
    }
    /// Welcome only when the app is on screen and no call is ringing or running; a card whose call ended > 5 min ago is stale.
    private var shouldShow: Bool {
        guard let c = diag.card, Date().timeIntervalSince(c.at) < 300, scene == .active, call.waiting == nil else { return false }
        if case .idle = call.state { return true }
        return false
    }
    private func dismiss() { diag.card = nil; Core.shared.engine.betaDismissCard() }
}

// MARK: Settings row

/// Shown ONLY while the server has beta diagnostics switched on (desktop BetaDiagnosticsSetting).
struct BetaDiagnosticsRow: View {
    @State private var serverOn = betaState().serverEnabled
    @State private var on = Core.shared.engine.betaEnabled()
    var body: some View {
        Group {
            if serverOn {
                SdRow(title: "Share diagnostics", info: "Sends failure reports (scrubbed codes and counts), your hardware profile and call-quality numbers. Never message content, names or who you talk to; deleted after 30 days.", icon: .bug) {
                    ClToggle(isOn: Binding(get: { on }, set: { on = $0; Core.shared.engine.betaSetEnabled(on: $0) }))
                }
                if BetaDiag.devBuild {
                    SdRow(title: "Rating card (dev build)", info: "Makes the next call of 30 s or more show the “How was that call?” card.", icon: .star) {
                        ClButton("Arm", variant: .ghost, size: .sm) { Core.shared.engine.betaDebugArmRating() }
                    }
                }
            }
        }
        .task { while !Task.isCancelled { serverOn = betaState().serverEnabled; try? await Task.sleep(nanoseconds: 2_000_000_000) } }
    }
}

// MARK: Rating card

private let starHint = ["", "Bad", "Poor", "Okay", "Good", "Great"]
private let ratingTags: [(String, String)] = [
    ("echo", "Echo"), ("robotic", "Robotic voice"), ("cut_out", "Audio cut out"), ("one_way", "Couldn’t hear / be heard"), ("lag", "Delay / lag"),
    ("video_frozen", "Video froze"), ("video_blurry", "Video blurry"), ("share_problem", "Screen share issue"), ("too_quiet", "Too quiet"),
    ("too_loud", "Too loud"), ("other", "Something else"),
]

struct CallRatingSheet: View {
    let card: BetaDiag.Card
    let close: () -> Void
    private enum Step { case rate, thanks, offer, sending, done }
    @State private var rating = 0
    @State private var tags = Set<String>()
    @State private var step = Step.rate
    @State private var touched = false
    @State private var sent = 0
    @State private var waitingOnLimit = false
    @ClReduceMotion private var reduce
    private let total = 3

    var body: some View {
        let offer = step == .offer || step == .sending || step == .done
        VStack(alignment: .leading, spacing: 12) {
            ClText(offer ? "Send a call quality report?" : "How was that call?", Cl.Roles.title)
            ClText(offer ? "Sorry that call was rough. A report shares call audio, camera and screen share diagnostics from it, never message content."
                         : "Your rating is sent with this call’s quality stats. Optional.", Cl.Roles.caption, tone: .tertiary)
            switch step {
            case .thanks: Label("Thanks — that helps.", systemImage: "checkmark").accessibilityAddTraits(.updatesFrequently)
            case .offer:
                HStack(spacing: 8) {
                    ClButton("Not now", variant: .ghost, fullWidth: true) { close() }
                    ClButton("Send report", fullWidth: true) { sendReports() }
                }
            case .sending: ClText(waitingOnLimit ? "Sent \(sent) of \(total). The rest will send automatically in about a minute." : "Sending… \(sent) of \(total)", Cl.Roles.body)
            case .done:
                if sent == total { Label("Reports sent. Thank you.", systemImage: "checkmark") }
                else {
                    ClText("Sent \(sent) of \(total). The rest couldn’t be sent right now; you can send one from Settings → Report a problem.", Cl.Roles.body)
                    ClButton("Close", variant: .ghost, fullWidth: true) { close() }
                }
            case .rate:
                HStack { ForEach(1...5, id: \.self) { n in
                    Button { rating = n; touched = true } label: { Image(systemName: n <= rating ? "star.fill" : "star").font(.system(size: 30)).foregroundColor(n <= rating ? Cl.Colors.flash : Cl.Colors.muted).frame(width: 52, height: 52) }
                        .accessibilityLabel("\(n) star\(n == 1 ? "" : "s") — \(starHint[n])").accessibilityAddTraits(rating == n ? .isSelected : [])
                }}.frame(maxWidth: .infinity)
                ClText(rating > 0 ? starHint[rating] : " ", Cl.Roles.caption, tone: .secondary)
                if (1...4).contains(rating) {
                    ClText("What went wrong? (optional)", Cl.Roles.bodyStrong)
                    FlowLayoutTags(tags: ratingTags, picked: $tags) { touched = true }
                }
                HStack(spacing: 8) {
                    ClButton("Not now", variant: .ghost, fullWidth: true) { close() }
                    ClButton("Send", enabled: rating > 0, fullWidth: true) {
                        let r = UInt8(rating), t = Array(tags)
                        Task.detached { _ = await Core.shared.engine.betaSubmitRating(rating: r, tags: t) }
                        step = rating <= 2 ? .offer : .thanks
                    }
                }
            }
        }
        .padding(20)
        .task(id: step) {
            // Leaves on its own if ignored; the confirmation leaves after a beat.
            if step == .rate && !touched { try? await Task.sleep(nanoseconds: 45_000_000_000); if step == .rate && !touched { close() } }
            if step == .thanks || (step == .done && sent == total) { try? await Task.sleep(nanoseconds: 1_600_000_000); close() }
        }
    }

    /// A LOW rating offers the three call reports a person would file by hand (trigger `in_call`); a 429 waits ~a minute, twice.
    private func sendReports() {
        step = .sending
        let (r, t) = (rating, Array(tags).sorted())
        Task {
            var n = 0
            let desc = "Rated \(r) out of 5 right after the call ended." + (t.isEmpty ? "" : " Reported problems: \(t.joined(separator: ", ")).")
            for category in ["call_audio", "screen_share", "video_camera"] {
                var attempt = 0
                while true {
                    let body = try? Core.shared.engine.diagBuildReport(input: ReportInputFfi(perf: [], category: category, description: desc, replyEmail: "", trigger: "in_call", device: deviceInfoForReport(), crash: nil))
                    let res = body == nil ? nil : await Core.shared.engine.diagSendReport(body: body!)
                    if res?.ok == true { n += 1; sent = n; break }
                    let retry = res.map { $0.reason == "rate_limited" || $0.reason == "offline" || $0.reason == "server" } ?? false
                    if !retry || attempt >= 2 { break }
                    attempt += 1; waitingOnLimit = true
                    try? await Task.sleep(nanoseconds: (res?.reason == "rate_limited" ? 62 : 10) * 1_000_000_000)
                    waitingOnLimit = false
                }
            }
            sent = n; step = .done
        }
    }
}

/// Wrapping toggle chips.
private struct FlowLayoutTags: View {
    let tags: [(String, String)]
    @Binding var picked: Set<String>
    let touch: () -> Void
    var body: some View {
        // A simple wrapping layout without a custom Layout type: rows of up to two chips.
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(stride(from: 0, to: tags.count, by: 2)), id: \.self) { i in
                HStack(spacing: 8) { ForEach(tags[i..<min(i + 2, tags.count)], id: \.0) { (id, label) in
                    Button { touch(); if picked.contains(id) { picked.remove(id) } else { picked.insert(id) } } label: {
                        ClText(label, Cl.Roles.caption).padding(.horizontal, 14).frame(minHeight: 48)
                            .background(picked.contains(id) ? Cl.Colors.lume.opacity(0.18) : Color.clear, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(picked.contains(id) ? Cl.Colors.lume : Cl.Colors.border))
                    }.accessibilityAddTraits(picked.contains(id) ? .isSelected : [])
                } }
            }
        }
    }
}
