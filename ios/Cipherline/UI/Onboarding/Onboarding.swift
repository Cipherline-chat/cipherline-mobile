import SwiftUI
import PhotosUI
import UIKit

// The round-6 first-run setup (desktop components/onboarding/*; Android ui/onboarding/*):
// storage → privacy → profile → bring a friend → the ending, over the app after sign-up, resumable
// from the core's marker (or the server's username_pending). Plus the "Finish setting up" checklist.
// iOS: written blind — it has not been built or run.

let onboardingSteps = ["storage", "privacy", "profile", "invite"]

final class OnboardingGate: ObservableObject {
    static let shared = OnboardingGate()
    @Published var active = false
    /// The host has answered "is the setup needed?" (yes → `active` is up; no / finished → down). The standalone
    /// storage prompt waits for this: a new account has no marker yet, so before it resolves it looks like a device that never chose.
    @Published var resolved = false
}

final class OnboardingState: ObservableObject {
    @Published var username: String?
    @Published var discriminator: Int?
    @Published var bio = ""
    @Published var friendRequestSentTo: String?
    @Published var joinOfficial = true  // on by default (owner 2026-11-24); the toggle can switch it off
}

struct OnboardingDeps {
    let marker: OnboardingMarkerFfi?
    let me: OnboardingMeFfi?
    let referrer: ReferrerFfi?
    let pendingInvite: String?
}

/// The gate: latched open once up, until the ending finishes.
/// perf-a F2 / F4 #10: no core call in an initializer, and no `GET /auth/me` on a launch where setup is already known to be done. The local
/// facts (marker, "verified done") come from the launch prefetch, or one worker read when it had not landed; only an account with no marker
/// and nothing proven yet asks the server, and a completed answer is remembered per account (`SetupGatePlan`).
struct OnboardingHost: View {
    let onDone: () -> Void
    /// False until the marker has been read (the gate shows an opaque cover so Home never flashes under a first-run flow).
    @State private var resolved = HomePrefetch.shared.setupFacts(for: Core.shared.me) != nil
    @State private var start: String? = HomePrefetch.shared.setupFacts(for: Core.shared.me)?.marker
    @State private var me: OnboardingMeFfi?
    @State private var checked = false
    var body: some View {
        Group {
            if let s = start {
                OnboardingFlow(deps: OnboardingDeps(marker: Core.shared.engine.onboardingMarker(), me: me,
                                                    referrer: Core.shared.engine.referrer().flatMap { $0.discriminator == nil ? nil : $0 },
                                                    pendingInvite: Attribution.shared.pendingInvite), initialStep: s) {
                    Core.shared.engine.finishOnboarding()
                    if let uid = Core.shared.me { try? Core.shared.engine.setSetting(key: SetupGatePlan.verifiedKey(uid), value: "1") }   // the next launch skips /auth/me
                    OnboardingGate.shared.active = false; OnboardingGate.shared.resolved = true; onDone()
                }
                .onAppear { OnboardingGate.shared.active = true; OnboardingGate.shared.resolved = true }   // active first: the prompt never sees resolved && !active while the setup is up
            } else if !resolved { Cl.Colors.abyss.ignoresSafeArea() } else { Color.clear }
        }
        .task {
            let uid = Core.shared.me
            var verified = false
            if !resolved {   // the prefetch had not landed: one worker read of the same two local facts
                let facts = await engineIO { (Core.shared.engine.onboardingMarker()?.step, uid.map { Core.shared.engine.setting(key: SetupGatePlan.verifiedKey($0)) != nil } ?? false) }
                start = facts.0; verified = facts.1; resolved = true
            } else if let uid { verified = HomePrefetch.shared.setupFacts(for: uid)?.verified ?? false }
            let hasMarker = start != nil
            if hasMarker || SetupGatePlan.needsServerCheck(markerPresent: false, verified: verified) {   // a marker still wants the profile fields from /auth/me
                me = try? await Core.shared.engine.onboardingMe()
                if start == nil { start = Core.shared.engine.onboardingStartStep(usernamePending: me?.usernamePending) }
                if start == nil, SetupGatePlan.provesDone(markerPresent: false, answered: me != nil, usernamePending: me?.usernamePending), let uid {
                    try? Core.shared.engine.setSetting(key: SetupGatePlan.verifiedKey(uid), value: "1")
                }
            }
            checked = true
            if start == nil { OnboardingGate.shared.active = false; OnboardingGate.shared.resolved = true; onDone() }
        }
    }
}

struct OnboardingFlow: View {
    let deps: OnboardingDeps
    let onDone: () -> Void
    @StateObject private var state = OnboardingState()
    @State private var step: String
    @State private var ending: Bool
    @State private var forward = true
    @ClReduceMotion private var reduce

    init(deps: OnboardingDeps, initialStep: String, onDone: @escaping () -> Void) {
        self.deps = deps; self.onDone = onDone
        _step = State(initialValue: initialStep == "ending" ? "invite" : initialStep)
        _ending = State(initialValue: initialStep == "ending")
    }

    private var idx: Int { onboardingSteps.firstIndex(of: step) ?? 0 }
    private func go(_ next: String, _ fwd: Bool) {
        Core.shared.engine.setOnboardingStep(step: next)
        if next == "ending" { Core.shared.engine.clearReferrer(); ending = true; return }
        forward = fwd
        withAnimation(reduce ? nil : .easeOut(duration: 0.25)) { step = next }
    }
    private var onNext: () -> Void { { go(idx + 1 < onboardingSteps.count ? onboardingSteps[idx + 1] : "ending", true) } }
    private var onBack: (() -> Void)? { idx > 0 ? { go(onboardingSteps[idx - 1], false) } : nil }

    var body: some View {
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            RadialGradient(colors: [Cl.Colors.lume.opacity(0.10), .clear], center: .topTrailing, startRadius: 0, endRadius: 420).ignoresSafeArea()
            if ending {
                OnboardingEnding(deps: deps, state: state, onDone: onDone)
            } else {
                VStack(spacing: 0) {
                    HStack {
                        HStack(spacing: 8) { Image("KeysMark").resizable().scaledToFit().frame(width: 20).accessibilityHidden(true); ClText("Cipherline", Cl.Roles.topBarTitle) }
                        Spacer()
                        StepDots(index: idx, count: onboardingSteps.count)
                    }.padding(.horizontal, 18).padding(.vertical, 10)
                    Group {
                        switch step {
                        case "storage": StorageStep(onNext: onNext, onBack: onBack)
                        case "privacy": PrivacyStep(onNext: onNext, onBack: onBack)
                        case "profile": ProfileStep(deps: deps, state: state, onNext: onNext, onBack: onBack)
                        default: InviteStep(deps: deps, state: state, onNext: onNext, onBack: onBack)
                        }
                    }
                    .id(step)
                    .transition(reduce ? .opacity : .asymmetric(insertion: .move(edge: forward ? .trailing : .leading).combined(with: .opacity), removal: .opacity))
                }
            }
        }
    }
}

struct StepDots: View {
    let index: Int
    let count: Int
    var body: some View {
        HStack(spacing: 6) {
            ForEach(0..<count, id: \.self) { i in Capsule().fill(i <= index ? Cl.Colors.lume : Cl.Colors.raise).frame(width: i == index ? 22 : 7, height: 7) }
        }
        .animation(.easeOut(duration: 0.25), value: index)
        .accessibilityElement().accessibilityLabel("Step \(index + 1) of \(count)")
    }
}

/// A step: scrolling copy, the actions pinned above the keyboard and the home indicator.
struct StepPage<Content: View>: View {
    let eyebrow: String
    let title: String
    let lede: String?
    let onBack: (() -> Void)?
    let onNext: () -> Void
    var nextLabel = "Continue"
    var nextEnabled = true
    var loading = false
    var error: String? = nil
    /// Above the eyebrow (the privacy step's key sculpture).
    var header: AnyView? = nil
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let header { header }
                    ClText(eyebrow, Cl.Roles.sectionLabel, tone: .accent, uppercase: true)
                    ClText(title, Cl.Roles.spaceTitle).accessibilityAddTraits(.isHeader)
                    if let lede { ClText(lede, Cl.Roles.body, tone: .secondary) }
                    content()
                }.padding(.horizontal, 22).padding(.vertical, 14)
            }
            .scrollDismissesKeyboard(.interactively)
            VStack(alignment: .leading, spacing: 8) {
                if let error { ClText(error, Cl.Roles.fieldNote, tone: .careful) }
                HStack(spacing: 10) {
                    if let onBack { ClButton("Back", variant: .ghost, enabled: !loading, icon: .chevronLeft, action: onBack) }
                    ClButton(nextLabel, enabled: nextEnabled, loading: loading, fullWidth: true, action: onNext)
                }
            }
            .padding(.horizontal, 18).padding(.top, 8).padding(.bottom, 12)
            .background(Cl.Colors.abyss.opacity(0.95))
        }
    }
}

struct ObCard<Content: View>: View {
    let label: String?
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let label { ClText(label, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.bottom, 4) }
            content()
        }
        .padding(.horizontal, 14).padding(.vertical, 12).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 16).fill(Cl.Colors.deep.opacity(0.92)))
    }
}

private func foot(_ t: String) -> some View {
    HStack(alignment: .top, spacing: 8) { ClIconView(icon: .info, size: 13, color: Cl.Colors.faint).padding(.top, 3); ClText(t, Cl.Roles.caption, tone: .tertiary) }
}

// ── Step 1: Storage ───────────────────────────────────────────────────────────────────────

private let msgWindows = ["1wk", "1mo", "3mo", "6mo", "1y", "never"]
private let fileWindows = ["24h", "1wk", "1mo", "3mo", "6mo", "1y", "never"]
private let laneNames = ["dm": ("Direct messages", ClIcon.chat), "group": ("Group chats", ClIcon.users), "server": ("Servers", ClIcon.servers)]
private let windowPos = ["24h": 1, "1wk": 2, "1mo": 3, "3mo": 4, "6mo": 5, "1y": 6, "never": 7]

struct StorageStep: View {
    let onNext: () -> Void
    let onBack: (() -> Void)?
    @State private var lanes: [RetentionLaneFfi] = Core.shared.engine.storageChoiceMade() ? Core.shared.engine.currentStorageChoice() : storagePreset(id: "rec")
    @State private var error: String?
    var body: some View {
        let preset = detectStoragePreset(lanes: lanes)
        StepPage(eyebrow: "Storage", title: "Your history lives on this device.",
                 lede: "Your messages are encrypted before they leave, and your history is kept here, on this phone. So you decide how long it stays. Pick one, and fine-tune it whenever you like.",
                 onBack: onBack, onNext: save, error: error) {
            // Android StorageStep: where your history is (and is not), presets, a legend, then the lanes on a ruler.
            FlowLayoutV2(spacing: 8) {
                wherePill(.phone, "This phone", "keeps your history", server: false)
                wherePill(.offline, "Our servers", "can’t read a word", server: true)
            }
            FlowLayoutV2(spacing: 6) {
                ForEach([("rec", "Recommended"), ("all", "Keep everything"), ("less", "Keep less")], id: \.0) { p in presetChip(p.1, on: preset == p.0) { lanes = storagePreset(id: p.0); error = nil } }
                if preset == "custom" { presetChip("Custom", on: true) {} }
            }
            .padding(4).background(RoundedRectangle(cornerRadius: 15).fill(Cl.Colors.sink)).overlay(RoundedRectangle(cornerRadius: 15).stroke(Cl.Colors.border, lineWidth: 1))
            HStack(spacing: 16) { legend(Cl.Colors.lume, "Messages", 8); legend(Cl.Colors.glow, "Files & media", 6) }
            VStack(alignment: .leading, spacing: 14) {
                StorageRuler()
                ForEach(Array(lanes.enumerated()), id: \.element.lane) { i, l in
                    StorageLaneRow(lane: l) { file, w in
                        error = nil
                        if file { lanes[i].file = w } else { lanes[i].message = w }
                    }
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 12)
            .background(RoundedRectangle(cornerRadius: 20).fill(Cl.Colors.deep.opacity(0.72))).overlay(RoundedRectangle(cornerRadius: 20).stroke(Cl.Colors.border, lineWidth: 1))
            foot("This is for this device only: it doesn’t sync and isn’t in backups. Change it any time in Settings → Storage. “Forever” keeps things here until you delete them.")
        }
    }
    private func wherePill(_ icon: ClIcon, _ bold: String, _ rest: String, server: Bool) -> some View {
        let c = server ? Cl.Colors.flash : Cl.Colors.lume
        return HStack(spacing: 8) {
            RoundedRectangle(cornerRadius: 8).fill(c.opacity(server ? 0.10 : 0.12)).frame(width: 26, height: 26).overlay(ClIconView(icon: icon, size: 14, color: c))
            ClText(bold, Cl.Roles.labelSm)
            ClText(rest, Cl.Roles.bodySm, tone: .secondary)
        }
        .padding(.leading, 8).padding(.trailing, 12).padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.text.opacity(0.035))).overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.text.opacity(0.07), lineWidth: 1))
        .accessibilityElement(children: .combine)
    }
    private func presetChip(_ name: String, on: Bool, _ tap: @escaping () -> Void) -> some View {
        Button(action: tap) {
            ClText(name, Cl.Roles.segment, tone: on ? .body : .secondary, lines: 1).padding(.horizontal, 13).frame(minHeight: 40)
                .background(RoundedRectangle(cornerRadius: 11).fill(on ? Cl.Colors.surface : Cl.Colors.sink))
                .overlay(RoundedRectangle(cornerRadius: 11).stroke(on ? Cl.Colors.lume : .clear, lineWidth: 1.5))
        }.buttonStyle(.plain).accessibilityAddTraits(on ? [.isSelected, .isButton] : .isButton)
    }
    private func legend(_ c: Color, _ t: String, _ h: CGFloat) -> some View {
        HStack(spacing: 6) { RoundedRectangle(cornerRadius: 4).fill(c).frame(width: 16, height: h); ClText(t, Cl.Roles.caption, tone: .secondary) }
    }
    private func save() {
        do { try Core.shared.engine.applyStorageChoice(lanes: lanes); onNext() } catch { self.error = "Couldn’t save your storage settings. Try again." }
    }
}

private let storageStops: CGFloat = 7
/// The nearest real window for a fraction along the track (messages bottom out at 1 wk).
private func storageWindowAt(file: Bool, _ fraction: CGFloat) -> String {
    let list = file ? fileWindows : msgWindows
    let stop = Int((min(max(fraction, 0), 1) * storageStops).rounded())
    let want = max(stop, windowPos[list.first!] ?? 1)
    return list.first { windowPos[$0] == want } ?? list.last!
}

private struct StorageRuler: View {
    var body: some View {
        GeometryReader { g in
            ForEach([(0, "Today"), (3, "1 mo"), (5, "6 mo"), (7, "∞")], id: \.0) { i, t in
                let x = g.size.width * CGFloat(i) / storageStops + (i == 0 ? 0 : i == 7 ? -14 : -10)
                ClText(t, Cl.Roles.monoSm, tone: i == 7 ? .accent : .tertiary, lines: 1).fixedSize().offset(x: max(0, x))
            }
        }
        .frame(height: 14).accessibilityHidden(true)
    }
}

private struct StorageLaneRow: View {
    let lane: RetentionLaneFfi
    let onEdit: (Bool, String) -> Void
    @ClReduceMotion private var reduce
    @State private var shown = false
    @State private var dragFile = false
    @State private var dragging = false
    private func apply(_ frac: CGFloat) {
        let next = storageWindowAt(file: dragFile, frac)
        if next != (dragFile ? lane.file : lane.message) { UISelectionFeedbackGenerator().selectionChanged(); onEdit(dragFile, next) }
    }
    var body: some View {
        let meta = laneNames[lane.lane] ?? (lane.lane, ClIcon.chat)
        let m = CGFloat(windowPos[lane.message] ?? 7) / storageStops, f = CGFloat(windowPos[lane.file] ?? 7) / storageStops
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                RoundedRectangle(cornerRadius: 10).fill(Cl.Colors.lume.opacity(0.10)).frame(width: 30, height: 30)
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(Cl.Colors.lume.opacity(0.22), lineWidth: 1)).overlay(ClIconView(icon: meta.1, size: 15, color: Cl.Colors.lume))
                ClText(meta.0, Cl.Roles.rowTitle)
            }
            // The track: touch the upper half for messages, the lower half for files; tap or drag.
            GeometryReader { g in
                let w = g.size.width
                let mw = w * (shown ? m : 0), fw = w * (shown ? f : 0)
                ZStack(alignment: .topLeading) {
                    ForEach(0...7, id: \.self) { i in Rectangle().fill(Cl.Colors.muted.opacity(0.09)).frame(width: 1, height: 36).offset(x: w * CGFloat(i) / storageStops) }
                    RoundedRectangle(cornerRadius: 6).fill(LinearGradient(colors: [Cl.Colors.lume.opacity(0.28), Cl.Colors.lume], startPoint: .leading, endPoint: .trailing)).frame(width: max(mw, 1), height: 10).offset(y: 7)
                    RoundedRectangle(cornerRadius: 6).fill(LinearGradient(colors: [Cl.Colors.glow.opacity(0.2), Cl.Colors.glow], startPoint: .leading, endPoint: .trailing)).frame(width: max(fw, 1), height: 6).offset(y: 22)
                    Circle().fill(Cl.Colors.lume).frame(width: 14, height: 14).offset(x: min(max(mw, 7), w - 7) - 7, y: 5)
                    Circle().fill(Cl.Colors.glow).frame(width: 11, height: 11).offset(x: min(max(fw, 6), w - 6) - 5.5, y: 19.5)
                }
                .frame(width: w, height: 36, alignment: .topLeading)
                .contentShape(Rectangle())
                // A vertical swipe that starts on the track scrolls the page; a tap or a sideways drag edits (HScrub, a UIKit overlay).
                .overlay(HScrub(
                    onDrag: { p, ended in
                        if ended { dragging = false; return }
                        if !dragging { dragging = true; dragFile = p.y > 36 * 0.55 }   // the lane is the half the touch began in
                        apply(p.x / w)
                    },
                    onTap: { p in dragFile = p.y > 36 * 0.55; apply(p.x / w) }))
                .clNoPageSwipe()
            }
            .frame(height: 36)
            .accessibilityElement().accessibilityLabel("\(meta.0): messages \(retentionLabel(choice: lane.message)), files \(retentionLabel(choice: lane.file))")
            .accessibilityHint("Drag to change, or use the values below")
            HStack(spacing: 8) {
                valueMenu(lane.message, suffix: nil, color: Cl.Colors.lume, options: msgWindows, label: "\(meta.0): messages kept for \(retentionLabel(choice: lane.message))") { onEdit(false, $0) }
                valueMenu(lane.file, suffix: "files", color: Cl.Colors.glow, options: fileWindows, label: "\(meta.0): files kept for \(retentionLabel(choice: lane.file))") { onEdit(true, $0) }
            }
        }
        .animation(reduce ? nil : .cl(Cl.Easings.decelerate, shown ? 450 : 900), value: lane.message + lane.file + (shown ? "1" : "0"))
        .onAppear { if reduce { shown = true } else { DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { shown = true } } }
    }
    private func valueMenu(_ value: String, suffix: String?, color: Color, options: [String], label: String, pick: @escaping (String) -> Void) -> some View {
        Menu {
            ForEach(options.reversed(), id: \.self) { w in
                Button { pick(w) } label: { if w == value { Label(retentionLabel(choice: w), systemImage: "checkmark") } else { Text(retentionLabel(choice: w)) } }
            }
        } label: {
            HStack(spacing: 5) {
                ClText(retentionLabel(choice: value), Cl.Roles.labelSm, color: color)
                if let suffix { ClText(suffix, Cl.Roles.caption, tone: .tertiary) }
                ClIconView(icon: .chevronDown, size: 13, color: Cl.Colors.faint)
            }
            .padding(.horizontal, 10).frame(minHeight: 40).background(RoundedRectangle(cornerRadius: 10).fill(color.opacity(0.08)))
        }
        .accessibilityLabel(label)
    }
}

// ── Step 2: Privacy ───────────────────────────────────────────────────────────────────────

struct PrivacyStep: View {
    let onNext: () -> Void
    let onBack: (() -> Void)?
    @ObservedObject private var lock = ScreenLock.shared
    @State private var receipts = Core.shared.engine.pref(key: "read_receipts")
    @State private var mobile = Core.shared.engine.pref(key: "show_mobile_presence")
    @State private var capture = Core.shared.engine.setting(key: "privacy.screen_capture_protection") == "true"
    @State private var lockedBefore = ScreenLock.shared.settings.enabled
    @State private var flow: PinFlow?
    /// A PIN was set in THIS step: once its sheet has gone, offer Face ID / Touch ID (only when usable + enrolled + not already on).
    @State private var bioPending: BiometricOfferPlan.Kind?
    @State private var bioSheet: BiometricOfferPlan.Kind?
    var body: some View {
        StepPage(eyebrow: "Privacy", title: "Only you and your people can read it.",
                 lede: "Your keys were made on this phone, and they never leave it. Our servers pass along sealed messages they can’t open. What’s left is what you choose to show.",
                 onBack: onBack, onNext: onNext,
                 header: AnyView(VStack(spacing: 4) {
                     KeySculptureView(receipts: receipts, mobile: mobile)
                     // One line when it fits, stacked on a narrow / large-text screen.
                     ViewThatFits {
                         HStack(spacing: 12) { sculptureTag(Cl.Colors.glow, "Your keys · this phone only"); sculptureTag(Cl.Colors.lume, "Lit: friends can see it") }
                         VStack(spacing: 4) { sculptureTag(Cl.Colors.glow, "Your keys · this phone only"); sculptureTag(Cl.Colors.lume, "Lit: friends can see it") }
                     }
                 }.frame(maxWidth: .infinity)
                  .accessibilityElement(children: .ignore)
                  .accessibilityLabel("Your keys stay on this phone. Read receipts \(receipts ? "shared" : "just you"). On mobile \(mobile ? "shared" : "just you")."))) {
            ObCard(label: "What friends can see") {
                row("Send read receipts", "Friends see when you’ve read their messages. Turn it off and you won’t see theirs either.", $receipts) { v in Task { try? await Core.shared.engine.setPref(key: "read_receipts", on: v) } }
                row("Show when you’re on mobile", "A small phone instead of the dot, when your phone is the only place you’re online.", $mobile) { v in Task { try? await Core.shared.engine.setPref(key: "show_mobile_presence", on: v) } }
            }
            ObCard(label: "Lock it down") {
                row("Hide from screenshots & recordings", nil, $capture) { v in try? Core.shared.engine.setSetting(key: "privacy.screen_capture_protection", value: v ? "true" : "false") }
                let on = lock.settings.enabled
                row("Unlock Cipherline with a PIN", on ? (lockedBefore ? "On. Change it in Settings → Privacy & Safety." : "\(lock.settings.pinLength)-digit PIN set. It never leaves this phone.") : nil,
                    Binding(get: { on }, set: { v in flow = v ? .setup(step: "choose", length: 6, first: "") : .disable }), enabled: !(on && lockedBefore)) { _ in }
            }
            foot("You’ll find the rest in Settings → Privacy & Safety.")
        }
        .sheet(item: $flow, onDismiss: { if let k = bioPending { bioPending = nil; bioSheet = k } }) { f in ClPopupHost { PinFlowSheet(start: f) { didSetup in
            if didSetup, case .ready(let k) = ScreenLock.biometricCapability(), BiometricOfferPlan.shouldOffer(pinJustSet: true, capability: .ready(k), alreadyEnabled: lock.settings.biometric) { bioPending = k }
            flow = nil
        } } }
        .sheet(item: Binding(get: { bioSheet.map { BioKindBox(kind: $0) } }, set: { if $0 == nil { bioSheet = nil } })) { b in ClPopupHost { BiometricOfferSheet(kind: b.kind) { bioSheet = nil } } }
    }
    private func sculptureTag(_ c: Color, _ t: String) -> some View {
        HStack(spacing: 5) { RoundedRectangle(cornerRadius: 4).fill(c).frame(width: 7, height: 7); ClText(t, Cl.Roles.caption, tone: .tertiary) }
    }
    private func row(_ t: String, _ d: String?, _ b: Binding<Bool>, enabled: Bool = true, onChange: @escaping (Bool) -> Void) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) { ClText(t, Cl.Roles.rowTitle); if let d { ClText(d, Cl.Roles.caption, tone: .tertiary) } }
            Spacer(minLength: 8)
            ClToggle(isOn: Binding(get: { b.wrappedValue }, set: { b.wrappedValue = $0; onChange($0) }), enabled: enabled)
        }.padding(.vertical, 6)
    }
}

// ── Step 3: Profile ───────────────────────────────────────────────────────────────────────

struct ProfileStep: View {
    let deps: OnboardingDeps
    @ObservedObject var state: OnboardingState
    let onNext: () -> Void
    let onBack: (() -> Void)?
    @State private var name = ""
    @State private var saved: (String, Int?)?
    @State private var inFlight = false
    @State private var nameError: (String, String)?
    @State private var bio = ""
    @State private var avatar: Data?
    @State private var banner: Data?
    @State private var avatarItem: PhotosPickerItem?
    @State private var bannerItem: PhotosPickerItem?
    /// Whether the system picker is up. The tiles are plain Buttons that first take the keyboard away, then raise these:
    /// a `PhotosPicker` view cannot do the first part, and presenting it over an open keyboard looped (owner 2026-11-28).
    @State private var pickAvatar = false
    @State private var pickBanner = false
    /// A picked picture being positioned (Android i4c/i4d): (is banner, image).
    @State private var cropping: (Bool, UIImage)?
    @State private var busy = false
    @State private var saveError: String?
    @State private var line = "Nice to meet you! 👋"
    @FocusState private var nameFocused: Bool

    var body: some View {
        let v = name.trimmingCharacters(in: .whitespaces)
        let valid = v.range(of: "^[A-Za-z0-9_]{3,32}$", options: .regularExpression) != nil
        let confirmed = valid && saved?.0 == v
        let bad = (!v.isEmpty && !valid) || nameError?.0 == v
        let msg: String = !v.isEmpty && !valid ? "3–32 characters: letters, digits, and underscore only."
            : nameError?.0 == v ? nameError!.1
            : confirmed ? "Friends find you by your tag, \(v)#\(String(format: "%04d", saved?.1 ?? 0))."
            : valid ? "Friends find you by your tag, \(v)#····." : "Friends find you by name + #tag."
        StepPage(eyebrow: "Profile", title: "Make it yours.", lede: "This is your card, what people see when they tap your name. Add a photo and a banner, or keep it simple.",
                 onBack: onBack, onNext: { Task { await save(v) } }, nextEnabled: confirmed && !inFlight && !busy, loading: busy, error: saveError) {
            // Android ProfileStep: the mascot says hello, then a live preview of the card being made.
            HStack(spacing: 10) {
                Image("KeysMark").resizable().scaledToFit().frame(width: 26).accessibilityHidden(true)
                ClText(line, Cl.Roles.bodyStrong).padding(.horizontal, 12).padding(.vertical, 8).background(RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.surface))
            }
            ZStack(alignment: .bottomLeading) {
                Button { openPicker(banner: true) } label: {
                    Color.clear.aspectRatio(1200.0 / 480.0, contentMode: .fit).frame(maxWidth: .infinity)
                        .background {
                            ZStack {
                                LinearGradient(colors: [Cl.Colors.raise, Cl.Colors.surface], startPoint: .topLeading, endPoint: .bottomTrailing)
                                if let b = banner, let img = UIImage(data: b) { Image(uiImage: img).resizable().scaledToFill() }
                            }
                        }
                        .overlay { if banner == nil { HStack(spacing: 6) { ClIconView(icon: .image, size: 14, color: Cl.Colors.faint); ClText("Add a banner", Cl.Roles.label, tone: .tertiary) } } }
                        .overlay(alignment: .topTrailing) { Circle().fill(Color.black.opacity(0.45)).frame(width: 32, height: 32).overlay(ClIconView(icon: .camera, size: 14, color: .white)).padding(8) }
                        .clipShape(RoundedRectangle(cornerRadius: 14))
                }
                .buttonStyle(.plain).accessibilityLabel(banner == nil ? "Add a banner" : "Change banner")
                .padding(.bottom, 52)
                HStack(alignment: .bottom, spacing: 12) {
                    Button { openPicker(banner: false) } label: {
                        ZStack {
                            Circle().fill(Cl.Colors.surface)
                            if let a = avatar, let img = UIImage(data: a) { Image(uiImage: img).resizable().scaledToFill() } else { ClIconView(icon: .camera, size: 22, color: Cl.Colors.faint) }
                        }
                        .frame(width: 64, height: 64).clipShape(Circle())
                        .padding(4).background(Circle().fill(Cl.Colors.deep))
                        .overlay(alignment: .bottomTrailing) { Circle().fill(Cl.Colors.lume).frame(width: 22, height: 22).overlay(ClIconView(icon: .plus, size: 12, color: Cl.Colors.onLume)) }
                    }
                    .buttonStyle(.plain).accessibilityLabel(avatar == nil ? "Add a photo" : "Change photo")
                    ClText(v.isEmpty ? "Your name" : v, Cl.Roles.title, tone: v.isEmpty ? .tertiary : .body, lines: 1).padding(.bottom, 6)
                }
                .padding(.leading, 12)
            }
            .padding(10)
            .background(RoundedRectangle(cornerRadius: 18).fill(Cl.Colors.deep.opacity(0.85)))
            .overlay(RoundedRectangle(cornerRadius: 18).stroke(Cl.Colors.border, lineWidth: 1))
            HStack(spacing: 8) {
                Button { openPicker(banner: false) } label: { pill(avatar == nil ? "Add a photo" : "Change photo", .camera) }
                Button { openPicker(banner: true) } label: { pill(banner == nil ? "Add a banner" : "Change banner", .image) }
            }
            VStack(alignment: .leading, spacing: 6) {
                ClText("Your name · your username, sets your #tag", Cl.Roles.fieldLabel, tone: bad ? .careful : .secondary)
                TextField("Pick a name", text: $name).focused($nameFocused).textContentType(.username).textInputAutocapitalization(.never).autocorrectionDisabled().submitLabel(.next)
                    .padding(12).background(RoundedRectangle(cornerRadius: Cl.Controls.Input.radius).fill(Cl.Colors.surface)).overlay(RoundedRectangle(cornerRadius: Cl.Controls.Input.radius).stroke(bad ? Cl.Colors.flash : Cl.Colors.border, lineWidth: 1))
                ClText(msg, Cl.Roles.fieldNote, tone: bad ? .careful : confirmed ? .ok : .tertiary)
            }
            VStack(alignment: .leading, spacing: 6) {
                HStack { ClText("Bio · optional", Cl.Roles.fieldLabel, tone: .secondary); Spacer(); ClText("\(bio.count) / 160", Cl.Roles.fieldNote, tone: .tertiary) }
                TextField("A line about you — show up however you like.", text: Binding(get: { bio }, set: { bio = String($0.prefix(160)) }), axis: .vertical).lineLimit(1...4).submitLabel(.done)
                    .padding(12).background(RoundedRectangle(cornerRadius: Cl.Controls.Input.radius).fill(Cl.Colors.surface))
            }
            ClText("There’s a lot more later in Settings: themes, avatar decorations, links, a showcase, your own emojis and who sees what.", Cl.Roles.caption, tone: .tertiary)
        }
        .onAppear {
            if let me = deps.me, me.usernamePending != true, !isTempUsername(name: me.username) { name = me.username; saved = (me.username, me.discriminator.map(Int.init)) }
            if let u = state.username { name = u; saved = (u, state.discriminator) }
            bio = state.bio.isEmpty ? (deps.me?.bio ?? "") : state.bio
        }
        .task(id: v) {
            guard valid, saved?.0 != v, nameError?.0 != v else { return }
            try? await Task.sleep(nanoseconds: 750_000_000)
            if Task.isCancelled { return }
            inFlight = true; defer { inFlight = false }
            do {
                try await Core.shared.engine.updateProfile(username: v, bio: nil)
                let p = try await Core.shared.engine.myProfile()
                saved = (p.username, p.tag.flatMap { Int($0.split(separator: "#").last ?? "") }); nameError = nil
                line = ["Love it — \(p.username)!", "\(p.username) — great name!", "Nice to meet you, \(p.username)!"][p.username.count % 3]
            } catch { nameError = (v, errorText(error)) }
        }
        .photosPicker(isPresented: $pickAvatar, selection: $avatarItem, matching: .images)
        .photosPicker(isPresented: $pickBanner, selection: $bannerItem, matching: .images)
        .onChange(of: avatarItem) { item in Task { if let item, let d = try? await item.loadTransferable(type: Data.self), let img = UIImage(data: d) { cropping = (false, img) }; avatarItem = nil } }
        .onChange(of: bannerItem) { item in Task { if let item, let d = try? await item.loadTransferable(type: Data.self), let img = UIImage(data: d) { cropping = (true, img) }; bannerItem = nil } }
        .fullScreenCover(item: Binding(get: { cropping.map { CropItem(image: $0.1) } }, set: { if $0 == nil { cropping = nil } })) { ci in
            let isBanner = cropping?.0 ?? false
            PanZoomCrop(image: ci.image, circle: !isBanner, outW: isBanner ? 1200 : 512, outH: isBanner ? 480 : 512, title: isBanner ? "Position your banner" : "Position your avatar") { data in
                if isBanner { banner = data; line = "Ooh, nice banner! 🌄" } else { avatar = data; line = "Ooh, nice photo! 📸" }
                cropping = nil
            } onCancel: { cropping = nil }
        }
    }
    /// Keyboard first, picker second; and nothing while a picker or the crop is already up (presentation is idempotent).
    private func openPicker(banner isBanner: Bool) {
        guard !pickAvatar, !pickBanner, cropping == nil else { return }
        nameFocused = false
        KeyboardFocus.resign()
        if isBanner { pickBanner = true } else { pickAvatar = true }
    }
    private func pill(_ t: String, _ icon: ClIcon) -> some View {
        HStack(spacing: 6) { ClIconView(icon: icon, size: 14, color: Cl.Colors.text); ClText(t, Cl.Roles.label) }
            .padding(.horizontal, 12).frame(minHeight: 44).background(Capsule().fill(Cl.Colors.surface)).overlay(Capsule().stroke(Cl.Colors.border, lineWidth: 1))
    }
    private func save(_ v: String) async {
        busy = true; saveError = nil; defer { busy = false }
        do {
            if let a = avatar { _ = try await Core.shared.engine.setProfileImage(banner: false, bytes: a) }
            if let b = banner { _ = try await Core.shared.engine.setProfileImage(banner: true, bytes: b) }
            try await Core.shared.engine.updateProfile(username: nil, bio: bio.trimmingCharacters(in: .whitespacesAndNewlines))
            state.username = saved?.0; state.discriminator = saved?.1; state.bio = bio
            avatar = nil; banner = nil
            onNext()
        } catch { saveError = errorText(error) }
    }
}

// ── Step 4: Bring one friend ──────────────────────────────────────────────────────────────

struct InviteStep: View {
    let deps: OnboardingDeps
    @ObservedObject var state: OnboardingState
    let onNext: () -> Void
    let onBack: (() -> Void)?
    @State private var referral: MyReferralFfi?
    @State private var loaded = false
    @State private var copied = false
    @State private var reqState = "idle"
    @State private var inviteName: String?
    var body: some View {
        let r = deps.referrer
        let tag = r.map { formatTag($0.username, $0.discriminator.map(Int.init)) }
        StepPage(eyebrow: r != nil ? "You were referred" : "Bring your people",
                 title: r.map { "\($0.username) brought you in." } ?? "Bring one friend.",
                 lede: r != nil ? "You signed up with \(tag!)’s link. Add them so they’re in your friends list when you arrive." : "Cipherline is better with the people you actually talk to. When a friend signs up with your link, you both get 7 days of Pro. Up to 5 friends.",
                 onBack: onBack, onNext: onNext, nextLabel: "Open Cipherline") {
            if let r, let tag {
                ObCard(label: nil) {
                    if reqState == "sent" { ClText("Friend request sent to \(tag)", Cl.Roles.bodyStrong, tone: .ok) }
                    else if reqState == "failed" { ClText("Couldn’t send that one", Cl.Roles.bodyStrong); ClText("You can still add \(tag) from Friends.", Cl.Roles.caption, tone: .tertiary) }
                    else {
                        ClText("Add \(r.username) as a friend?", Cl.Roles.bodyStrong)
                        ClText("Nothing is sent until you tap.", Cl.Roles.caption, tone: .tertiary)
                        ClButton("Send friend request", variant: .ghost, loading: reqState == "sending", fullWidth: true, icon: .addFriend) {
                            reqState = "sending"
                            Task {
                                do { try await Core.shared.engine.sendFriendRequest(tag: tag); reqState = "sent"; state.friendRequestSentTo = tag }
                                catch { reqState = errorText(error).localizedCaseInsensitiveContains("already") ? "sent" : "failed" }
                                Core.shared.engine.clearReferrer()
                            }
                        }
                    }
                }
            } else {
                ObCard(label: "Your link") {
                    if loaded && referral == nil { ClText("We couldn’t load your link just now. It stays in Finish setting up and in Settings.", Cl.Roles.bodySm, tone: .secondary) }
                    else {
                        ClText(referral.map { $0.url.replacingOccurrences(of: "https://", with: "") } ?? "cipherline.chat/ref/…", Cl.Roles.mono, tone: .accent).textSelection(.enabled)
                        HStack(spacing: 8) {
                            ClButton(copied ? "Copied" : "Copy link", enabled: referral != nil, fullWidth: true, icon: copied ? .check : .copy) { UIPasteboard.general.string = referral?.url; copied = true; Core.shared.engine.recordNudgeRetired(kindName: "no_friends") }
                            if let url = referral.flatMap({ URL(string: $0.url) }) { ShareLink(item: url) { HStack { ClIconView(icon: .share, size: 14, color: Cl.Colors.text); ClText("Share", Cl.Roles.label) }.frame(minHeight: 44).padding(.horizontal, 12) } }
                        }
                    }
                }
            }
            if let code = deps.pendingInvite {
                ObCard(label: nil) {
                    ClText("You’re invited to \(inviteName ?? "a server")", Cl.Roles.bodyStrong)
                    ClText("We’ll ask if you want to join as soon as the app opens.", Cl.Roles.caption, tone: .tertiary)
                }.task { inviteName = try? await Core.shared.engine.invitePreview(code: code).name }
            }
            ObCard(label: nil) {
                HStack {
                    VStack(alignment: .leading, spacing: 2) { ClText("Also join the official Cipherline server", Cl.Roles.rowTitle); ClText("News, help and other people trying Cipherline.", Cl.Roles.caption, tone: .tertiary) }
                    Spacer(minLength: 8)
                    ClToggle(isOn: $state.joinOfficial)
                }
            }
        }
        .task { if deps.referrer == nil { referral = await Core.shared.engine.myReferral(); loaded = true } }
    }
}

// ── The ending ────────────────────────────────────────────────────────────────────────────

private let statements: [(ClIcon, String, String, Double)] = [
    (.lock, "Every message is end‑to‑end encrypted.", "DMs, group chats and servers. Not even we can read them.", 2.42),
    (.phone, "Your history lives on your device.", "And you decide how long it stays.", 2.2),
    (.key, "Your keys never leave this phone.", "Our servers only pass along sealed messages they can’t open.", 2.64),
]

struct OnboardingEnding: View {
    let deps: OnboardingDeps
    @ObservedObject var state: OnboardingState
    let onDone: () -> Void
    @ClReduceMotion private var reduce
    @State private var trial: TrialBeatFfi?
    @State private var ready = false
    @State private var index = 0
    @State private var finished = false
    @State private var finale: Double = 0
    @State private var handedOver = false
    @State private var motion = TiltMotion()
    @State private var calm = false
    var body: some View {
        ZStack(alignment: .topTrailing) {
            if reduce || !ready {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        ClText("Welcome to Cipherline", Cl.Roles.sectionLabel, tone: .accent, uppercase: true)
                        ForEach(statements, id: \.1) { s in
                            HStack(alignment: .top, spacing: 14) { ClIconView(icon: s.0, size: 20, color: Cl.Colors.lume); VStack(alignment: .leading) { ClText(s.1, Cl.Roles.bodyStrong); ClText(s.2, Cl.Roles.bodySm, tone: .secondary) } }
                        }
                        if let t = trial { VStack(alignment: .leading, spacing: 6) { ClText(t.title, Cl.Roles.bodyStrong); ClText(t.sub, Cl.Roles.bodySm, tone: .secondary) }.padding(16).background(RoundedRectangle(cornerRadius: 16).fill(Cl.Colors.glow.opacity(0.06))) }
                        ClButton("Open Cipherline", fullWidth: true, icon: .chevronRight) { finish() }
                    }.padding(22)
                }
            } else {
                let base: [(ClIcon, String, String, Bool)] = statements.map { ($0.0, $0.1, $0.2, false) }
                let extra: [(ClIcon, String, String, Bool)] = trial.map { [(ClIcon.crown, $0.title, $0.sub, true)] } ?? []
                let beats = base + extra
                let b = beats[min(index, beats.count - 1)]
                VStack(spacing: 14) {
                    let c = b.3 ? Cl.Colors.glow : Cl.Colors.lume
                    // Android OnboardingEnding: a lit disc with a soft halo, then the beat, the dots and the hint.
                    // Android BeatEmblem: dot ring, bouncy pop, tilt parallax; the keys beat shows the dot key.
                    let beatIcon: ClIcon = b.0
                    let beatIsKey: Bool = beatIcon.paths.first?.d == ClIcon.key.paths.first?.d  // ClIcon is not Equatable
                    BeatEmblem(icon: beatIcon, color: c, isKey: beatIsKey, motion: motion, calm: calm)
                    ClText(b.1, Cl.Roles.spaceTitle, align: .center)
                    ClText(b.2, Cl.Roles.body, tone: .secondary, align: .center)
                    StepDots(index: index, count: beats.count).padding(.top, 4)
                    ClText("Tap for the next one", Cl.Roles.caption, tone: .tertiary)
                }
                .padding(.horizontal, 28).frame(maxWidth: .infinity, maxHeight: .infinity)
                .id(index).transition(.opacity)
                .contentShape(Rectangle()).onTapGesture { advance(beats.count) }
                .task(id: index) {
                    let hold = index < statements.count ? statements[index].3 : 3.0
                    try? await Task.sleep(nanoseconds: UInt64((0.42 + hold) * 1e9))
                    if !Task.isCancelled { advance(beats.count) }
                }
                ClButton("Skip", variant: .ghost, size: .sm) { finish() }.padding(12)
            }
        }
        // The finale (Android FinaleBurst): the page fades and swells a touch under ripples + a dot burst.
        .opacity(1 - min(1, finale * 1.3))
        .scaleEffect(1 - 0.035 * sin(Double.pi * min(finale / 0.16, 1)) + 0.08 * (1 - pow(1 - min(max((finale - 0.12) / 0.88, 0), 1), 3)))
        .overlay(FinaleBurst(p: finale, origin: nil))
        .overlay(Group { if finished && !reduce { Color.clear.contentShape(Rectangle()).onTapGesture { handOver() } } })
        .onAppear { calm = keySculptureCalm(reduce: reduce); if !calm { motion.start() } }
        .onDisappear { motion.stop() }
        .task {
            let m = deps.marker
            trial = decideTrialBeat(trialGranted: m?.trialGranted, referralApplied: m?.referralApplied, bonusDays: m?.bonusDays, referrerName: deps.referrer?.username,
                                    subscriptionStatus: nil, trialEndsAtMs: nil, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
            ready = true
            if state.joinOfficial { _ = try? await Core.shared.engine.joinServer(input: await Core.shared.engine.officialServerInvite()) }
        }
    }
    private func advance(_ n: Int) { if index + 1 >= n { finish() } else { withAnimation(.easeInOut(duration: 0.35)) { index += 1 } } }
    private func finish() {
        if finished { return }
        finished = true
        if reduce { handOver(); return }
        // Same length as the old hand-over; one light haptic at the burst's peak; a tap goes straight in.
        withAnimation(.linear(duration: 0.72)) { finale = 1 }
        Task {
            try? await Task.sleep(nanoseconds: 115_000_000)
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            try? await Task.sleep(nanoseconds: 605_000_000)
            handOver()
        }
    }
    private func handOver() { if handedOver { return }; handedOver = true; onDone() }
}

// ── "Finish setting up" ───────────────────────────────────────────────────────────────────

/// Desktop OnboardingChecklist without the backups row (no backups on the phone yet).
struct FinishSettingUpCard: View {
    let onOpenSecurity: () -> Void
    @ObservedObject private var gate = OnboardingGate.shared
    @State private var visible = Core.shared.engine.checklistVisible()
    @State private var twoFa: Bool?
    @State private var referral: MyReferralFfi?
    @State private var copied = false
    var body: some View {
        Group {
            if visible && !gate.active {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(alignment: .top) {
                        VStack(alignment: .leading, spacing: 2) { ClText("Finish setting up", Cl.Roles.rowTitleDisplay); ClText("A few optional steps to keep your account safe.", Cl.Roles.caption, tone: .tertiary) }
                        Spacer()
                        ClIconButton(icon: .close, label: "Dismiss") { Core.shared.engine.dismissChecklist(); visible = false }
                    }
                    // Android Checklist: each item is its own bordered row with an icon disc and a chevron.
                    Button(action: onOpenSecurity) {
                        HStack(spacing: 12) {
                            disc(twoFa == true ? .check : .shieldCheck, twoFa == true ? Cl.Colors.ok : Cl.Colors.lume)
                            VStack(alignment: .leading, spacing: 2) { ClText("Add two-factor authentication", Cl.Roles.bodyStrong); ClText(twoFa == true ? "2FA is on." : "Protect sign-in with an authenticator app.", Cl.Roles.caption, tone: .tertiary) }
                            Spacer()
                            if twoFa != true { ClIconView(icon: .chevronRight, size: 16, color: Cl.Colors.faint) }
                        }
                        .padding(12).frame(minHeight: 56).background(item)
                    }.buttonStyle(.plain).disabled(twoFa == true)
                    if let r = referral {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack(spacing: 12) {
                                disc(.pro, Cl.Colors.lume)
                                VStack(alignment: .leading, spacing: 2) {
                                    ClText("Refer a friend", Cl.Roles.bodyStrong)
                                    ClText(r.count >= r.maxReferrals ? "\(r.maxReferrals) referrals done — +\(r.count * r.daysPerReferral) free trial days earned!" : "+7 free trial days for you and your friend. Up to \(r.maxReferrals) friends.", Cl.Roles.caption, tone: .tertiary)
                                }
                                Spacer()
                            }
                            HStack {
                                ClText(r.code, Cl.Roles.monoStrong, tone: .accent)
                                Spacer()
                                Button { UIPasteboard.general.string = r.code; copied = true } label: { HStack(spacing: 4) { ClIconView(icon: .copy, size: 13, color: Cl.Colors.lume); ClText(copied ? "Copied" : "Copy", Cl.Roles.labelSm, tone: .accent) } }.buttonStyle(.plain)
                            }
                            .padding(.horizontal, 10).padding(.vertical, 6).background(RoundedRectangle(cornerRadius: 8).fill(Cl.Colors.sink)).overlay(RoundedRectangle(cornerRadius: 8).stroke(Cl.Colors.border, lineWidth: 1))
                            HStack(spacing: 8) {
                                ClButton("Copy link", variant: .ghost, size: .sm, fullWidth: true, icon: .link) { UIPasteboard.general.string = r.url }
                                ShareLink(item: URL(string: r.url) ?? URL(string: "https://cipherline.chat")!) {
                                    HStack(spacing: 6) { ClIconView(icon: .share, size: 14, color: Cl.Colors.text); ClText("Share", Cl.Roles.label) }
                                        .frame(maxWidth: .infinity, minHeight: 40).background(RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.surface)).overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                                }
                            }
                            ClText("\(min(r.count, r.maxReferrals))/\(r.maxReferrals) referrals", Cl.Roles.caption, tone: .tertiary)
                            ProgressView(value: Double(min(r.count, r.maxReferrals)), total: Double(r.maxReferrals)).tint(Cl.Colors.lume)
                        }
                        .padding(12).background(item)
                    }
                }
                .padding(14).background(RoundedRectangle(cornerRadius: 18).fill(Cl.Colors.deep)).overlay(RoundedRectangle(cornerRadius: 18).stroke(Cl.Colors.border, lineWidth: 1))
                .padding(.horizontal, 12).padding(.bottom, 10)
                .task {
                    twoFa = try? await Core.shared.engine.totpEnabled()
                    referral = await Core.shared.engine.myReferral()
                    if twoFa == true { Core.shared.engine.dismissChecklist(); try? await Task.sleep(nanoseconds: 1_400_000_000); visible = false }
                }
            }
        }
        // Built while onboarding was still running: look again once it ends.
        .onChange(of: gate.active) { active in if !active { visible = Core.shared.engine.checklistVisible() } }
    }
    private var item: some View { RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.surface.opacity(0.4)).overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1)) }
    private func disc(_ icon: ClIcon, _ c: Color) -> some View {
        Circle().fill(c.opacity(0.10)).frame(width: 36, height: 36).overlay(Circle().stroke(c.opacity(0.25), lineWidth: 1)).overlay(ClIconView(icon: icon, size: 16, color: c))
    }
}

private struct BioKindBox: Identifiable { let kind: BiometricOfferPlan.Kind; var id: String { BiometricOfferPlan.name(kind) } }
