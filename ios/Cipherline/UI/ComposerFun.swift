import SwiftUI

/// Desktop's late-night idle placeholder (03:00-04:59 local, one line per night), else nil.
func lateNightPlaceholder() -> String? {
    let cal = Calendar.current, now = Date()
    let day = Int64(cal.startOfDay(for: now).timeIntervalSince1970 / 86_400)
    return Core.shared.engine.composerLateNightLine(localHour: UInt32(cal.component(.hour, from: now)), localDayNumber: day)
}

/// Desktop's channel key-wait composer state (A18): while this device holds no key for the channel
/// the composer is disabled with "Waiting for channel keys — they arrive automatically…" and a `?`
/// that explains why. The core decides (`channelKeyWait().waiting` reads the facts desktop reads, including the jittered
/// mint of the open never-keyed channel); this observes it on change events and every 1 s while waiting, so it opens the
/// moment the key lands. The first value is read synchronously: a keyed channel never flashes the gate on open.
struct KeyWaitGate<Content: View>: View {
    let conversationId: String
    let isChannel: Bool
    /// The thread's draft: text already typed stays and shows in the greyed box (desktop keeps the typed text).
    var draft: String = ""
    @ViewBuilder let content: () -> Content
    @ObservedObject private var core = Core.shared
    @State private var waiting = false
    @State private var help = false
    private func read() -> Bool { isChannel && core.engine.channelKeyWait(conversationId: conversationId).waiting }
    var body: some View {
        Group {
            if waiting { gated } else { content() }
        }
        .task(id: conversationId) {
            guard isChannel else { waiting = false; return }
            while !Task.isCancelled {
                waiting = read()
                try? await Task.sleep(nanoseconds: waiting ? 1_000_000_000 : 10_000_000_000)
            }
        }
        .onReceive(core.events) { e in
            guard isChannel else { return }
            switch e {
            case let .messagesChanged(ids): if ids.contains(conversationId) { waiting = read() }
            case let .channelKeysChanged(ids): if ids.contains(conversationId) { waiting = read() }
            case .serversChanged: waiting = read()
            default: break
            }
        }
    }

    private var gated: some View {
        let k = core.engine.channelKeyWait(conversationId: conversationId)
        return HStack(spacing: 10) {
            ClIconView(icon: .lock, size: 15, color: Cl.Colors.faint)
            if draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                ClText(k.placeholder, Cl.TypeRole(postScriptName: "Nunito-Italic", size: 14.5, lineHeight: 20, tracking: 0), tone: .tertiary)
            } else {
                ClText(draft, Cl.Roles.fieldInput, tone: .tertiary).lineLimit(2)
            }
            Spacer(minLength: 0)
            Button { help = true } label: { ClText("?", Cl.Roles.bodyStrong, tone: .secondary).frame(width: 40, height: 40).contentShape(Circle()) }
                .buttonStyle(.plain).accessibilityLabel("Why can't I send yet?")
        }
        .padding(.leading, 16).padding(.trailing, 4).padding(.vertical, 4)
        // Desktop's greyed look (ChatPane.tsx:8956, 9096-9101): the deep fill, dimmed to 70%.
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1.5))
        .opacity(0.7)
        .padding(.horizontal, 10).padding(.vertical, 8)
        .background(Cl.Colors.abyss)
        .popover(isPresented: $help) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) { ClIconView(icon: .lock, size: 14, color: Cl.Colors.lume); ClText(k.title, Cl.Roles.bodyStrong) }
                ClText(k.body, Cl.Roles.caption, tone: .secondary)
                ClText(k.note, Cl.Roles.caption, tone: .secondary)
            }
            .padding(16).frame(width: 300)
            .modifier(CompactPopoverIfAvailable())
        }
    }
}

/// Desktop's incoming-call trust badge (`callerTrust` + `TrustBadge`), from the core's safety-number
/// state. 1:1 calls only. Plain "Not verified" is the common case and stays calm.
struct CallerTrustBadge: View {
    let callerUserId: String
    let name: String
    var body: some View {
        let t = Core.shared.engine.contactTrust(userId: callerUserId, displayName: name)
        let (icon, tint): (ClIcon, Color) = t.level == "verified" ? (.verified, Cl.Colors.ok) : t.level == "partially_verified" ? (.shieldQuestion, Cl.Colors.glow) : (.shieldQuestion, Cl.Colors.muted)
        VStack(spacing: 6) {
            HStack(spacing: 6) { ClIconView(icon: icon, size: 17, color: tint); ClText(t.label, Cl.Roles.bodyStrong, color: tint) }
            ClText(t.explanation, Cl.Roles.caption, tone: .tertiary, align: .center)
        }
        .padding(.top, 10).padding(.horizontal, 12)
    }
}

private struct CompactPopoverIfAvailable: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 16.4, *) { content.presentationCompactAdaptation(.popover).presentationBackground(Cl.Colors.deep) } else { content }
    }
}


/// In-memory state for the composer's playful touches (desktop ChatPane refs). iOS twin of Android `ComposerEggs` — written blind.
@MainActor
final class ComposerEggs: ObservableObject {
    @Published var flash: String?
    @Published var chime = 0
    @Published var crashSeq = 0
    @Published var shrugDeg = 0.0
    private var emptySends = 0, emptyPool = 0, highWater = 0, erases = 0, removals = 0, chimeSeq = 0
    private var flashTask: Task<Void, Never>?

    private func flashLine(_ l: String) {
        flash = l; flashTask?.cancel()
        flashTask = Task { try? await Task.sleep(nanoseconds: 2_400_000_000); if !Task.isCancelled { flash = nil } }
    }
    func emptySend() {
        emptySends += 1
        if emptySends >= 3 {
            emptySends = 0; Eggs.found("plane-crash"); crashSeq += 1
            let p = eggPool(name: "empty_send"); flashLine(p[emptyPool % p.count]); emptyPool += 1
        }
    }
    func typedTo(_ text: String) {
        if text.isEmpty {
            if highWater >= 10 {
                erases += 1
                if erases >= 3 { Eggs.found("draft-erased"); let p = eggPool(name: "draft_erased"); flashLine(p[(erases - 3) % p.count]) }
            }
            highWater = 0
        } else if text.count > highWater { highWater = text.count }
    }
    func removedStaged() {
        removals += 1
        if removals == 3 {
            Eggs.found("paperclip-shrug")
            // desktop `.cmp-shrug`: rocks -16 / 14 / -6 degrees over ~0.7 s
            withAnimation(.easeInOut(duration: 0.14)) { shrugDeg = -16 }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.14) { withAnimation(.easeInOut(duration: 0.25)) { self.shrugDeg = 14 } }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { withAnimation(.easeInOut(duration: 0.15)) { self.shrugDeg = -6 } }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.55) { withAnimation(.easeInOut(duration: 0.15)) { self.shrugDeg = 0 } }
        }
    }
    func sent() { highWater = 0; erases = 0; removals = 0; emptySends = 0 }
    func afterSend() {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let cal = Calendar.current
        if cal.component(.minute, from: Date()) == 0, Core.shared.engine.eggClaim(id: "composer:on-the-hour", nowMs: now, maxTimes: nil, cooldownMs: 50 * 60_000) {
            Eggs.found("on-the-hour"); chimeSeq += 1; chime = chimeSeq
            let p = eggPool(name: "on_the_hour"); flashLine(p[cal.component(.hour, from: Date()) % p.count])
        }
    }
}

/// desktop `icocrash` (.85 s ease-in): tumbles right and down, fades out, then pops back.
struct PlaneCrash: ViewModifier {
    let seq: Int
    @State private var k = 1.0
    func body(content: Content) -> some View {
        let (x, y, rot, a) = frame(k)
        content.offset(x: x, y: y).rotationEffect(.degrees(rot)).opacity(a)
            .onChange(of: seq) { _ in k = 0; withAnimation(.linear(duration: 0.85)) { k = 1 } }
    }
    private func frame(_ k: Double) -> (Double, Double, Double, Double) {
        func l(_ a: Double, _ b: Double, _ t0: Double, _ t1: Double) -> Double { a + (b - a) * min(1, max(0, (k - t0) / (t1 - t0))) }
        if k >= 1 { return (0, 0, 0, 1) }
        if k < 0.2 { return (l(0, 3, 0, 0.2), l(0, -3, 0, 0.2), l(0, -8, 0, 0.2), 1) }
        if k < 0.45 { return (l(3, 5, 0.2, 0.45), l(-3, 2, 0.2, 0.45), l(-8, 40, 0.2, 0.45), 1) }
        if k < 0.75 { return (l(5, 3, 0.45, 0.75), l(2, 12, 0.45, 0.75), l(40, 110, 0.45, 0.75), 1) }
        if k < 0.88 { return (l(3, 2, 0.75, 0.88), l(12, 17, 0.75, 0.88), l(110, 125, 0.75, 0.88), l(1, 0, 0.75, 0.88)) }
        if k < 0.96 { return (0, 0, 0, 0) }
        return (0, 0, 0, l(0, 1, 0.96, 1))
    }
}

/// The hour chime: three rings spreading off the Send button (desktop `SendChime`, 1.3 s).
struct SendChime: View {
    let key: Int
    @State private var p = 0.0
    var body: some View {
        Canvas { ctx, size in
            for i in 0...2 {
                let k = min(1, max(0, p * 1.4 - Double(i) * 0.22))
                if k > 0 && k < 1 { ctx.stroke(Path(ellipseIn: CGRect(x: size.width / 2 - 22 * (1 + k * 1.6), y: size.height / 2 - 22 * (1 + k * 1.6), width: 44 * (1 + k * 1.6), height: 44 * (1 + k * 1.6))), with: .color(Cl.Colors.lume.opacity((1 - k) * 0.7)), lineWidth: 2) }
            }
        }
        .frame(width: 44, height: 44).allowsHitTesting(false)
        .onAppear { withAnimation(.linear(duration: 1.3)) { p = 1 } }
        .id(key)
    }
}
