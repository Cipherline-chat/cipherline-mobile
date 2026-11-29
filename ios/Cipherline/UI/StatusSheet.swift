import ObjectiveC
import SwiftUI
import UIKit

// Desktop StatusPicker + CustomStatusInline + utils/customStatus.ts — the twin of Android
// ui/StatusSheet.kt: Online / Idle / Do Not Disturb / Offline (appear offline) and a custom status
// with an emoji and "Clear after", read from and written to the server (`GET /auth/me`,
// `PATCH /auth/status`). iOS: written blind — it has not been built or run.

final class OwnStatus: ObservableObject {
    static let shared = OwnStatus()
    @Published private(set) var value: OwnStatusFfi = Core.shared.engine.ownStatusCached() { didSet { DndFlag.set(value.status == "dnd" || Core.shared.engine.setting(key: "notif.dnd_manual") == "true") } } // CallKit reads the flag without the database (CallDnd)
    func refresh() async { if let o = try? await Core.shared.engine.ownStatus() { value = o } }
    func save(status: String, text: String?, emoji: String?, clearMode: UInt8, expiresAtMs: Int64) async throws {
        value = try await Core.shared.engine.setOwnStatus(status: status, text: text, emoji: emoji, clearMode: clearMode, expiresAtMs: expiresAtMs)
    }
}

func presenceOfStatus(_ s: String) -> ClPresence {
    clPresenceOf(s)
}

private let statusRows: [(String, String, String)] = [
    ("online", "Online", "People see you’re around."), ("away", "Idle", "Shows you as away."),
    ("dnd", "Do Not Disturb", "You’re shown as busy and notifications pause."), ("offline", "Offline", "Appear offline. You can still use everything."),
]
private let clearOptions: [SdOption<String>] = [.init(value: "never", label: "Don’t clear"), .init(value: "30m", label: "30 minutes"), .init(value: "1h", label: "1 hour"), .init(value: "4h", label: "4 hours"), .init(value: "today", label: "Today")]

struct StatusSheet: View {
    let onClose: () -> Void
    @ObservedObject private var own = OwnStatus.shared
    @State private var status = OwnStatus.shared.value.status
    @State private var text = OwnStatus.shared.value.text ?? ""
    @State private var emoji = OwnStatus.shared.value.emoji ?? ""
    @State private var clear = OwnStatus.shared.value.expiresAt != nil ? "keep" : "never"
    @State private var busy = false
    @State private var error: String?
    @State private var picking = false
    private var cur: OwnStatusFfi { own.value }
    private var issue: String? { Core.shared.engine.statusTextError(text: text) }
    @State private var flips: [Int64] = []
    @State private var flapMsg: String?
    private var empty: Bool { text.isEmpty && emoji.isEmpty }
    private var hadStatus: Bool { cur.text != nil || cur.emoji != nil }
    /// Something custom (text / emoji / clear time) is waiting to be saved.
    private var pending: Bool { dirty && (!empty || hadStatus) }
    private var dirty: Bool { text != (cur.text ?? "") || emoji != (cur.emoji ?? "") || clear != (cur.expiresAt != nil ? "keep" : "never") }

    var body: some View {
        // sheets-avatars (owner: "the set your status is another pop-up that goes up way too far"): no own ScrollView any more —
        // the presenter's `clHugSheet()` sizes the sheet to this VStack and scrolls it when it does not fit.
        // ios-verify-fixes (a): the title is the hug sheet's pinned header and Save / Done its pinned footer, so with the keyboard
        // up (sheet capped to the room above it) the title stays in view and only the middle scrolls inside the sheet.
        ClHugSheetScaffold {
            ClText(flapMsg ?? "Set your status", Cl.Roles.title).padding(.leading, 4).padding(.bottom, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16).padding(.top, 16)
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(statusRows, id: \.0) { (id, label, sub) in
                    let on = status == id
                    Button {
                        guard !on, !busy else { return }
                        let prev = status; status = id
                        // Egg (desktop statusFlap): six status CHANGES inside a minute and the label asks if you're still deciding for 4 s.
                        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
                        let flap = eggFlapStep(times: flips, nowMs: nowMs); flips = flap.times
                        if flap.fire {
                            let before = Int(Core.shared.engine.eggSeenCount(id: "status-flap"))
                            if Core.shared.engine.eggClaim(id: "status-flap", nowMs: nowMs, maxTimes: nil, cooldownMs: 300_000) {
                                let pool = eggPool(name: "status_flap"); flapMsg = pool[before % pool.count]; Eggs.found("status-flap")
                                Task { try? await Task.sleep(nanoseconds: 4_000_000_000); flapMsg = nil }
                            }
                        }
                        Task { await run { try await own.save(status: id, text: cur.text, emoji: cur.emoji, clearMode: 0, expiresAtMs: 0) } onFail: { status = prev } }
                    } label: {
                        HStack(spacing: 12) {
                            // Backing = the row under it (desktop StatusPicker sets --status-backing per option).
                            ClStatusDot(status: presenceOfStatus(id), size: 12, backing: on ? Color.mix(Cl.Colors.deep, Cl.Colors.lume, 0.1) : Cl.Colors.deep)
                            VStack(alignment: .leading, spacing: 0) { ClText(label, Cl.Roles.rowTitle, tone: on ? .accent : .body); ClText(sub, Cl.Roles.caption, tone: .tertiary) }
                            Spacer()
                            if on { ClIconView(icon: .check, size: 14, color: Cl.Colors.lume, strokeWidth: 2.6) }
                        }
                        .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: 52)
                        .background(RoundedRectangle(cornerRadius: 12).fill(on ? Cl.Colors.lume.opacity(0.1) : .clear))
                    }
                    .buttonStyle(.plain).accessibilityLabel("\(label)\(on ? ", selected" : "")")
                }
                ClText("Custom status", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.leading, 4).padding(.top, 16).padding(.bottom, 6)
                HStack(alignment: .top, spacing: 8) {
                    Button { picking = true } label: {
                        ZStack { RoundedRectangle(cornerRadius: 13).fill(Cl.Colors.surface); if let pid = StatusEmoji.personalId(emoji) { PersonalEmojiImage(id: pid, name: "status", size: 30) } else if emoji.isEmpty { ClIconView(icon: .emoji, size: 20, color: Cl.Colors.faint) } else { ClText(emoji, Cl.Roles.title) } }
                            .frame(width: 48, height: 48)
                    }.buttonStyle(.plain).accessibilityLabel(emoji.isEmpty ? "Add a status emoji" : "Change status emoji")
                    ClInput(text: Binding(get: { text }, set: { text = String($0.prefix(100)); error = nil }), placeholder: "What’s happening?", error: issue)
                }
                ClText("\(text.count)/100", Cl.Roles.monoSm, tone: .tertiary).padding(.leading, 4).padding(.top, 4)
                HStack(spacing: 10) {
                    ClText("Clear after", Cl.Roles.caption, tone: .tertiary)
                    ClSelect(value: clear, onChange: { clear = $0 }, options: cur.expiresAt != nil ? [.init(value: "keep", label: "Keep current")] + clearOptions : clearOptions, label: "Clear after", fill: true)
                }.padding(.top, 10)
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful).padding(.top, 8) }
            }
            .padding(.horizontal, 16).padding(.bottom, 4)
        } footer: {
            HStack(spacing: 8) {
                // A presence row applies on tap, so with nothing custom to save this button is "Done" (it closes the sheet)
                // instead of a greyed-out Save that looked like the tap had not counted.
                ClButton(pending ? "Save" : "Done", enabled: pending ? issue == nil && !busy : !busy, loading: busy) {
                    guard pending else { onClose(); return }
                    Task {
                        await run {
                            let (mode, at): (UInt8, Int64) = clear == "keep" ? (0, 0) : clear == "never" ? (1, 0) : (2, Core.shared.engine.clearAfterMs(option: clear, nowMs: Int64(Date().timeIntervalSince1970 * 1000), endOfTodayMs: endOfToday()))
                            try await own.save(status: status, text: text.isEmpty ? nil : text, emoji: emoji.isEmpty ? nil : emoji, clearMode: empty ? 1 : mode, expiresAtMs: at)
                            await StatusEmojiShare.refresh()
                            onClose()
                        }
                    }
                }
                if hadStatus { ClButton("Clear status", variant: .ghost, enabled: !busy) { Task { await run { try await own.save(status: status, text: nil, emoji: nil, clearMode: 1, expiresAtMs: 0); onClose() } } } }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16).padding(.top, 10).padding(.bottom, 16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task { await own.refresh() }
        .sheet(isPresented: $picking) { ClPopupHost {
            EmojiPickerSheet(onPick: { _, v in
                // A unicode emoji is kept; a "My Emojis" pick becomes `cl:<id>` unless its type cannot be a status (PNG / WebP / GIF only).
                if !v.hasPrefix("<:") { emoji = v; error = nil }
                else if let r = StatusEmoji.ref(ofToken: v) {
                    if let m = Core.shared.engine.personalEmojiImage(id: String(r.dropFirst(3)))?.mime, !StatusEmoji.mimes.contains(m) { error = "That emoji cannot be used in a status. Pick a PNG, WebP or GIF one." }
                    else { emoji = r; error = nil }
                }
                picking = false
            }).presentationDetents([.large])
        } }
    }
    private func endOfToday() -> Int64 {
        let c = Calendar.current
        let end = c.date(bySettingHour: 23, minute: 59, second: 59, of: Date()) ?? Date()
        return Int64(end.timeIntervalSince1970 * 1000)
    }
    private func run(_ block: () async throws -> Void, onFail: (() -> Void)? = nil) async {
        busy = true; error = nil
        do { try await block() } catch { self.error = errorText(error); onFail?() }
        busy = false
    }
}

// ── Auto-Away: presence:idle ──────────────────────────────────────────────────────────────────────

/// No input in this app for the "Idle timeout" (Settings → Notifications) = idle; any input brings you back.
/// ios-calls-3 #7: input comes from `UIApplication.sendEvent` (every touch / key press in every window: sheets, covers, the call page,
/// UIKit views, the keyboard); the decision is `PresenceIdlePlan` (logic-tested). A call or a playing video is never idle.
final class PresenceIdle {
    static let shared = PresenceIdle()
    private var plan = PresenceIdlePlan(now: PresenceIdle.now)
    private var timer: Timer?
    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
    private var limitSeconds: Double {
        #if DEBUG
        if let s = DevHooks.env["CL_DEV_IDLE_SECONDS"].flatMap(Double.init) { return s }
        #endif
        return Double(Core.shared.engine.idleMinutes()) * 60
    }
    func start() {
        guard timer == nil else { return }
        Self.installSendEventHook()
        var every: TimeInterval = 15
        #if DEBUG
        if DevHooks.env["CL_DEV_IDLE_SECONDS"] != nil { every = 2 }
        #endif
        timer = Timer.scheduledTimer(withTimeInterval: every, repeats: true) { [weak self] _ in self?.check() }
    }
    func touch() { apply(plan.input(now: Self.now)) }
    func resume() { apply(plan.resume(now: Self.now)) }
    func resend() { if plan.resend() == .reportIdle { Core.shared.engine.reportIdle(idle: true) } }
    private func check() {
        let active = UIApplication.shared.applicationState == .active
        let (call, media) = MainActor.assumeIsolated { (CallManager.shared.activeRoom != nil || { if case .securing = CallManager.shared.state { return true }; return false }(), VideoFocus.shared.isPlaying) }
        apply(plan.tick(now: Self.now, limit: limitSeconds, appActive: active, inCall: call, mediaPlaying: media))
    }
    private func apply(_ a: PresenceIdlePlan.Action) {
        switch a {
        case .none: break
        case .reportIdle: NSLog("[presence] idle"); Core.shared.engine.reportIdle(idle: true)
        case .reportActive: NSLog("[presence] active"); Core.shared.engine.reportIdle(idle: false)
        }
    }

    private static var hooked = false
    /// Every event the app receives, in any window, passes `UIApplication.sendEvent`.
    private static func installSendEventHook() {
        guard !hooked else { return }
        hooked = true
        let cls: AnyClass = UIApplication.self
        guard let orig = class_getInstanceMethod(cls, #selector(UIApplication.sendEvent(_:))),
              let swz = class_getInstanceMethod(cls, #selector(UIApplication.cl_presenceSendEvent(_:))) else { return }
        method_exchangeImplementations(orig, swz)
    }
}

extension UIApplication {
    @objc func cl_presenceSendEvent(_ event: UIEvent) {
        if event.type == .touches || event.type == .presses { PresenceIdle.shared.touch() }
        cl_presenceSendEvent(event) // the original (the implementations are exchanged)
    }
}

/// Reports every touch to Screen Lock-independent idle tracking.
struct PresenceIdleModifier: ViewModifier {
    @Environment(\.scenePhase) private var phase
    func body(content: Content) -> some View {
        content
            .onAppear { PresenceIdle.shared.start() }
            .onChange(of: phase) { p in if p == .active { PresenceIdle.shared.resume(); Task { await OwnStatus.shared.refresh() } } }
            .onReceive(Core.shared.events) { e in
                if case .connection = e { PresenceIdle.shared.resend(); Task { await OwnStatus.shared.refresh(); await StatusEmojiShare.refresh() } }
                if case .friendsChanged = e { Task { await StatusEmojiShare.refresh() } }
                // SOC-066: your own status changed on another device (the server is the source of truth): adopt it.
                if case let .live(name, _) = e, name == "presence:self" { Task { await OwnStatus.shared.refresh(); await StatusEmojiShare.refresh() } }
            }
            // Waits clear of the boot burst, then brings the public avatar copy in line (desktop `usePublicAvatarSync`).
            .task { try? await Task.sleep(nanoseconds: 20_000_000_000); await PublicAvatar.sync() }
            .safeAreaInset(edge: .top, spacing: 0) { HighFiveHost() }
    }
}
