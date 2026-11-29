import SwiftUI

// The client gate (desktop ClientControlGate / UpdateRequiredScreen / AppSuspendedScreen), iOS twin of
// Android ui/ClientBlock.kt. The server decides (426 below the floor, 503 APP_SUSPENDED while shut
// down); this only draws it as a FULL-SCREEN blocking page that clears by itself. WRITTEN BLIND
// (no Mac build from the dev box) — compare against ClientBlock.kt.

@MainActor
final class ClientGate: ObservableObject {
    static let shared = ClientGate()
    struct Update { let required: String?; let url: String }
    struct Notice { let title: String; let message: String; let until: String?; let since: String? }
    @Published var update: Update?
    @Published var paused: Notice?
    @Published var back = false
    @Published var checking = false
    @Published var nextCheckAt: Date?
    var blocking: Bool { update != nil || paused != nil || back }
    private var attempt = 0
    private var loop: Task<Void, Never>?
    private var kicked = false

    func start() {
        guard loop == nil else { return }
        loop = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.check()
                let wait: Double = self.paused != nil ? Double(clientPollDelayMs(attempt: UInt32(self.attempt), rand01: Double.random(in: 0...1))) / 1000 : 300
                if self.paused != nil { self.attempt += 1 } else { self.attempt = 0 }
                self.nextCheckAt = Date().addingTimeInterval(wait)
                let end = Date().addingTimeInterval(wait)
                self.kicked = false
                while Date() < end && !self.kicked && !Task.isCancelled { try? await Task.sleep(nanoseconds: 500_000_000) }
            }
        }
    }
    func kick() { kicked = true }

    func check() async {
        checking = true; defer { checking = false }
        // DEV ONLY (a loopback dev API): `CL_DEV_CLIENT_STATUS=<raw /client-status JSON>` rehearses the
        // gate pages, like Android's cl_debug.json `client_status`.
        #if DEBUG
        let devStatus = ApiEnv.base.contains("127.0.0.1") ? DevHooks.env["CL_DEV_CLIENT_STATUS"] : nil
        #else
        let devStatus: String? = nil
        #endif
        var fetched: String? = devStatus
        if fetched == nil { fetched = try? await Core.shared.engine.checkClientStatus(appVersion: ApiEnv.appVersion, platform: "ios") }
        guard let raw = fetched,
              let r = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] else { return }
        let wasPaused = paused != nil
        betaSetServerEnabled(on: r["beta_diagnostics"] as? Bool == true)   // closed-beta diagnostics: the server half of the gate
        let sd = r["shutdown"] as? [String: Any]
        func s(_ d: [String: Any]?, _ k: String) -> String? { (d?[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        update = (r["below_floor"] as? Bool == true) ? Update(required: s(r, "required_version"), url: UpdateTarget.url(serverURL: LinkGuard.updateURL(s(r, "update_url")))) : nil
        paused = sd.map { Notice(title: s($0, "title") ?? "", message: s($0, "message") ?? "", until: s($0, "until"), since: s($0, "since")) }
        if wasPaused && paused == nil && update == nil {
            back = true; Core.shared.engine.nudge()
            try? await Task.sleep(nanoseconds: 1_800_000_000)
            back = false
        }
    }
    func onUpgradeRequired() { if update == nil { update = Update(required: nil, url: UpdateTarget.appStoreURL) }; kick() }
}

struct ClientBlockOverlay: View {
    @ObservedObject var gate: ClientGate
    var body: some View {
        if let u = gate.update { UpdateRequiredPage(u) }
        else if gate.paused != nil || gate.back { SuspendedPage(gate) }
    }
}

private struct BlockPage<Content: View>: View {
    let tone: Color; let icon: ClIcon; let eyebrow: String; let title: String; let message: String
    @ViewBuilder var content: () -> Content
    var body: some View {
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            ScrollView {
                VStack(spacing: 8) {
                    ZStack {
                        Circle().fill(tone.opacity(0.12)).overlay(Circle().strokeBorder(tone.opacity(0.35), lineWidth: 1))
                        ClIconView(icon: icon, size: 34, color: tone)
                    }.frame(width: 84, height: 84).padding(.bottom, 14)
                    ClText(eyebrow, Cl.Roles.sectionHeader, color: tone, align: .center, uppercase: true)
                    ClText(title, Cl.Roles.display, align: .center)
                    ClText(message, Cl.Roles.body, tone: .secondary, align: .center)
                    content()
                }
                .padding(.horizontal, 28).padding(.vertical, 24)
                .frame(maxWidth: .infinity, minHeight: UIScreen.main.bounds.height * 0.8)
            }
        }
        .accessibilityElement(children: .contain)
    }
}

private struct UpdateRequiredPage: View {
    let u: ClientGate.Update
    init(_ u: ClientGate.Update) { self.u = u }
    var body: some View {
        BlockPage(tone: Cl.Colors.lume, icon: .upload, eyebrow: "Update required", title: "Time for a quick update",
                  message: "This version of Cipherline can’t connect anymore — a newer one is required to keep you safe. Your messages and keys stay on this device.") {
            HStack(spacing: 12) {
                chip("Installed", ApiEnv.appVersion, false)
                ClIconView(icon: .chevronRight, size: 18, color: Cl.Colors.faint)
                chip("Required", u.required.map { "\($0)+" } ?? "Latest", true)
            }.padding(.top, 18)
            VStack(spacing: 14) {
                ClButton("Update now", size: .lg, fullWidth: true, icon: .external) { openURL(u.url) }
                HStack(spacing: 6) {
                    ClIconView(icon: .shieldCheck, size: 13, color: Cl.Colors.faint)
                    ClText("Updates are signed by Cipherline and verified before they install.", Cl.Roles.timestamp, tone: .tertiary, align: .center)
                }
            }.padding(.top, 24)
        }
    }
    private func chip(_ l: String, _ v: String, _ target: Bool) -> some View {
        VStack(spacing: 2) {
            ClText(l, Cl.Roles.timestamp, tone: .tertiary, uppercase: true)
            ClText(v, Cl.Roles.monoStrong, tone: target ? .accent : .body)
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(target ? Cl.Colors.lumeTint : Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(target ? Cl.Colors.lume.opacity(0.4) : Cl.Colors.border))
    }
}

private func parseIso(_ s: String?) -> Date? {
    guard let s else { return nil }
    let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f.date(from: s) ?? ISO8601DateFormatter().date(from: s)
}

private struct SuspendedPage: View {
    @ObservedObject var gate: ClientGate
    init(_ g: ClientGate) { gate = g }
    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { ctx in
            let n = gate.paused
            BlockPage(tone: gate.back ? Cl.Colors.ok : Cl.Colors.glow, icon: gate.back ? .success : .clock,
                      eyebrow: gate.back ? "Back online" : "Temporarily paused", title: gate.back ? "We’re back!" : (n?.title ?? ""),
                      message: gate.back ? "Picking up right where you left off…" : (n?.message ?? "")) {
                if !gate.back, let n {
                    HStack(spacing: 12) {
                        if let u = parseIso(n.until) { info("Expected back", gateWhen(u), clientFormatEta(msUntil: Int64(u.timeIntervalSince(ctx.date) * 1000))) }
                        if let s = parseIso(n.since) { info("Paused since", gateWhen(s), nil) }
                    }.padding(.top, 18)
                    let secs = max(0, Int((gate.nextCheckAt?.timeIntervalSince(ctx.date) ?? 0).rounded(.up)))
                    ClText(gate.checking ? "Checking whether we’re back…" : gate.nextCheckAt != nil ? "This screen clears by itself — next check in \(secs)s" : "This screen clears by itself when we’re back", Cl.Roles.caption, tone: .tertiary, align: .center).padding(.top, 20)
                    ClButton(gate.checking ? "Checking…" : "Check again", size: .lg, enabled: !gate.checking, loading: gate.checking, fullWidth: true) { gate.kick() }.padding(.top, 12)
                    HStack(spacing: 6) {
                        ClIconView(icon: .shieldCheck, size: 13, color: Cl.Colors.faint)
                        ClText("Your messages and encryption keys stay safe on this device.", Cl.Roles.timestamp, tone: .tertiary, align: .center)
                    }.padding(.top, 16)
                }
            }
        }
    }
    private func info(_ l: String, _ v: String, _ sub: String?) -> some View {
        VStack(spacing: 2) {
            ClText(l, Cl.Roles.timestamp, tone: .tertiary, uppercase: true)
            ClText(v, Cl.Roles.rowTitle, align: .center)
            if let sub { ClText(sub, Cl.Roles.timestamp, tone: .warm) }
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border))
    }
}

/// The one hook at the app root: banner column under the status bar (never over the nav pill),
/// blocking pages over everything, trial / upgrade sheets and the level-up celebration.
struct ClientGateRoot<Content: View>: View {
    @ObservedObject private var gate = ClientGate.shared
    @ObservedObject private var banners = BannerModel.shared
    @ObservedObject private var levelUp = LevelUp.shared
    @ObservedObject private var core = Core.shared
    @ObservedObject private var keyboard = KeyboardState.shared
    @ObservedObject private var conn = Connectivity.shared
    @ViewBuilder var content: () -> Content
    var body: some View {
        // perf-a F2: ONE signed-in check per body (cached by Core while true), not four core calls; this body re-runs on every keyboard /
        // connection / banner change.
        let signedIn = core.isSignedIn
        VStack(spacing: 0) {
            if !gate.blocking && conn.offline && !keyboard.visible { OfflineStrip() }
            // usertest3: banners step aside while the keyboard is up (Android usability2 twin).
            if !gate.blocking && !keyboard.visible { BannerHost(model: banners) }
            content()
        }
        .overlay(alignment: .top) { if !gate.blocking, let n = conn.note { BackOnlineToast(note: n, onDismiss: { conn.dismissNote() }) } }
        .animation(.easeOut(duration: 0.2), value: conn.note)
        .onReceive(core.$connection) { c in conn.update(connection: c, signedIn: core.isSignedIn, suspended: gate.paused != nil) }
        .overlay { ClientBlockOverlay(gate: gate) }
        .overlay { if !gate.blocking, signedIn, let c = levelUp.card { LevelUpCelebration(c: c) { levelUp.card = nil } } }
        .overlay { if !gate.blocking && signedIn { AchievementsHost() } }
        .overlay { if !gate.blocking && signedIn { MomentHost() } }
        .modifier(GateOverlays())
        .task { gate.start(); if core.isSignedIn { banners.start(); ExplicitStore.shared.reload(); await levelUp.refresh() } }
        .onReceive(core.events) { e in
            switch e {
            case .upgradeRequired: gate.onUpgradeRequired()
            case .connection: gate.kick(); banners.kick(); if core.isSignedIn { banners.start(); Task { await levelUp.refresh() } }
            case .sessionEnded: banners.stop(); levelUp.card = nil  // moments never render when signed out
            case let .live(name, _):
                if name == "app:suspended" { gate.kick() } else if name == "announcements:changed" { banners.kick() }
                // Explicit images: the one-time "isn't working on this device" notice (desktop useExplicitUnavailableNotice).
                else if name == ExplicitStore.shared.copy.unavailableEvent { InAppBanner.shared.show(key: "explicit-blur-unavailable", title: ExplicitStore.shared.copy.settingsTitle, body: ExplicitStore.shared.copy.unavailableNotice, openId: nil) }
            default: break
            }
        }
    }
}

/// Android fmtWhen: the time alone when it is today, else "Sat, Nov 15, 9:00 PM".
private func gateWhen(_ d: Date) -> String {
    let f = DateFormatter()
    f.setLocalizedDateFormatFromTemplate(Calendar.current.isDateInToday(d) ? "hmma" : "EEEMMMdhmma")
    return f.string(from: d)
}
