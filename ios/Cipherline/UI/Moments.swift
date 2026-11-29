import SwiftUI

// Full-screen easter-egg moments (desktop `utils/moments.ts` + `components/moments/MomentHost.tsx`). iOS twin of Android ui/Moments.kt —
// WRITTEN BLIND (never compiled). The core owns what each moment SAYS, how long its phases last, how rare it is (ledger, dice,
// once-a-day / once-ever) and which clock triggers are due; this file is the host: it asks the core, waits for a quiet moment when the
// moment is ambient, plays the scene, honours Reduce Motion (a still card) and lets any tap skip. One at a time: a moment asked for
// while another plays is dropped, an ambient one waits (up to 15 min) for a quiet moment.

struct MomentDef {
    let id: String, stage: Bool, tl: [Double], shown: String, headline: String, line: String, waitForIdle: Bool, actionLabel: String?, actionStays: Bool
    var duration: Double { tl.reduce(0, +) }
    var readAt: Double { tl[0] + tl[1] }
    var exitAt: Double { tl[0] + tl[1] + tl[2] + tl[3] }
    var stays: Bool { stage && actionLabel != nil && actionStays }
    /// Reduced motion: reading time for both lines + the 1 s hold (desktop `stillMs`).
    var stillMs: Double { max(2500, 1200 + 60 * Double("\(headline) \(line)".trimmingCharacters(in: .whitespaces).count)) + 1000 }
}

@MainActor
final class Moments: ObservableObject {
    static let shared = Moments()
    struct Playing: Identifiable { let id = UUID(); let def: MomentDef; let serverId: String?; let serverName: String? }

    @Published var playing: Playing?
    /// "Invite friends" pressed on the echo moment: the sheet the host opens for that server.
    @Published var inviteFor: (id: String, name: String)?

    private var pending: (id: String, since: Date, serverId: String?, serverName: String?)?
    private var lastTypedAt = Date.distantPast
    lazy var catalog: [String: MomentDef] = {
        guard let a = try? JSONSerialization.jsonObject(with: Data(momentCatalog().utf8)) as? [[String: Any]] else { return [:] }
        var out: [String: MomentDef] = [:]
        for o in a {
            guard let id = o["id"] as? String, let tl = o["timeline"] as? [Double] else { continue }
            out[id] = MomentDef(id: id, stage: (o["mode"] as? String) == "stage", tl: tl, shown: o["shown"] as? String ?? "", headline: o["headline"] as? String ?? "", line: o["line"] as? String ?? "",
                                waitForIdle: o["wait_for_idle"] as? Bool ?? false, actionLabel: o["action_label"] as? String, actionStays: o["action_stays"] as? Bool ?? false)
        }
        return out
    }()

    private var tz: Int32 { Int32(TimeZone.current.secondsFromGMT() / 60) }
    private var nowMs: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    /// The composer calls this on every edit: "is someone typing right now?" (timing only, never the text).
    func typed() { lastTypedAt = Date() }
    private func quiet() -> Bool { CallManager.shared.isIdle && Date().timeIntervalSince(lastTypedAt) >= 8 }

    /// Ask for a moment. Fire-and-forget: the core decides (ledger, dice), the host decides when.
    func request(_ id: String, serverId: String? = nil, serverName: String? = nil) {
        guard Core.shared.engine.isSignedIn(), let def = catalog[id] else { return }
        guard Core.shared.engine.momentDue(id: id, nowMs: nowMs, tzOffsetMin: tz, roll: Double.random(in: 0..<1)) else { return }
        let r = tryStart(def, serverId, serverName)
        // Only ambient moments queue; a reaction to a tap is now or never.
        if r == .wait && def.waitForIdle && pending == nil { pending = (id, Date(), serverId, serverName) }
    }

    enum Outcome { case played, wait, drop }
    private func tryStart(_ def: MomentDef, _ serverId: String?, _ serverName: String?) -> Outcome {
        if playing != nil { return .wait }
        if def.waitForIdle && !quiet() { return .wait }
        guard Core.shared.engine.momentClaim(id: def.id, nowMs: nowMs, tzOffsetMin: tz) else { return .drop }
        playing = Playing(def: def, serverId: serverId, serverName: serverName)
        LevelUp.shared.arm(); AchState.shared.reload()
        return .played
    }

    /// Re-check the queued ambient moment (host calls this every 2 s).
    func pollPending() {
        guard let p = pending else { return }
        if Date().timeIntervalSince(p.since) > 15 * 60 { pending = nil; return }
        guard let def = catalog[p.id] else { pending = nil; return }
        if tryStart(def, p.serverId, p.serverName) != .wait { pending = nil }
    }

    func done() { playing = nil }
}

/// Mounted once, signed in (next to AchievementsHost): the stage, the clock-driven moments, the count watchers.
struct MomentHost: View {
    @ObservedObject private var moments = Moments.shared
    @ObservedObject private var calls = CallManager.shared
    private let openSince = Date()

    var body: some View { islandBody.clIsland() }   // app themes: a dark island (spec §4)
    @ViewBuilder private var islandBody: some View {
        ZStack {
            Color.clear.allowsHitTesting(false)
            if let p = moments.playing { MomentStage(playing: p).id(p.id) }
            CallEggsHost()
        }
        .sheet(isPresented: Binding(get: { moments.inviteFor != nil }, set: { if !$0 { moments.inviteFor = nil } })) { ClPopupHost {
            if let i = moments.inviteFor, let srv = Core.shared.engine.servers()?.first(where: { $0.id == i.id }) { InvitePeopleSheet(server: srv).presentationDetents([.large]) }
        } }
        .task { while !Task.isCancelled { try? await Task.sleep(nanoseconds: 2_000_000_000); moments.pollPending() } }
        .task { await clockLoop() }
        .task { await EggWatchers.run() }
    }

    /// The clock-driven moments (desktop `MomentClock`): New Year's Day, account anniversary, Feb 29, Pi Day, 12 hours open, New Year's midnight in a call.
    private func clockLoop() async {
        while !Task.isCancelled {
            let now = Int64(Date().timeIntervalSince1970 * 1000), tz = Int32(TimeZone.current.secondsFromGMT() / 60)
            for id in Core.shared.engine.momentClockDue(nowMs: now, tzOffsetMin: tz, openSinceMs: Int64(openSince.timeIntervalSince1970 * 1000)) { moments.request(id) }
            if momentNyeCallDue(nowMs: now, inCall: !calls.isIdle, tzOffsetMin: tz) { moments.request("nye-call") }
            let ms = momentMsUntilNewYear(nowMs: now, tzOffsetMin: tz)
            if ms > 0 && ms <= 120_000 {
                try? await Task.sleep(nanoseconds: UInt64(ms + 50) * 1_000_000)
                let n = Int64(Date().timeIntervalSince1970 * 1000)
                if momentNyeCallDue(nowMs: n, inCall: !calls.isIdle, tzOffsetMin: tz) { moments.request("nye-call") }
                continue
            }
            try? await Task.sleep(nanoseconds: 60_000_000_000)
        }
    }
}

private let stageW: Double = 480

private struct MomentStage: View {
    let playing: Moments.Playing
    @ClCelebrationReduced private var reduce
    @Environment(\.scenePhase) private var phase
    @State private var t: Double = 0
    @State private var last: Date?

    var body: some View {
        let def = playing.def
        let total = reduce ? def.stillMs : def.duration
        ZStack {
            TimelineView(.animation(paused: phase != .active)) { tl in
                Canvas { ctx, size in
                    let k = size.width / stageW
                    let inK = reduce ? 1 : min(1, t / max(1, max(def.tl[1], def.tl[0])))
                    let outK = reduce ? 0 : eInOut(seg(t, def.exitAt, def.exitAt + def.tl[4]))
                    let sa = def.stays ? inK : inK * (1 - outK)
                    ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .color(Color(red: 5 / 255, green: 8 / 255, blue: 20 / 255).opacity(0.78 * sa)))
                    ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .radialGradient(Gradient(colors: [Color(red: 5 / 255, green: 8 / 255, blue: 20 / 255).opacity(0.5 * sa), .clear]), center: CGPoint(x: size.width / 2, y: size.height * 0.47), startRadius: 0, endRadius: size.width * 0.58))
                    if reduce { return }
                    var c = ctx
                    c.translateBy(x: size.width / 2, y: size.height * 0.47)
                    c.scaleBy(x: k, y: k)
                    momentScene(def.id, Pen(ctx: c), MStage(t: t, W: stageW, H: size.height / k, exitAt: def.stays ? 86_400_000 : def.exitAt, exitDur: def.tl[4]))
                }
                .onChange(of: tl.date) { now in
                    guard phase == .active else { last = nil; return }
                    if let l = last { t += now.timeIntervalSince(l) * 1000 }
                    last = now
                    if !def.stays && t >= total { Moments.shared.done() }
                }
            }
            if reduce { stillCard(def) }
            if def.stage, let label = def.actionLabel, reduce || t >= def.readAt {
                VStack { Spacer()
                    ClButton(label, size: .lg) {
                        if let sid = playing.serverId { Moments.shared.inviteFor = (sid, playing.serverName ?? "this server") }
                        Moments.shared.done()
                    }.padding(.bottom, 96)
                }
            }
        }
        .ignoresSafeArea()
        .contentShape(Rectangle())
        // Stage: the scrim catches the tap (a skip can never land on a button hidden behind it). Passive: the touch skips AND still reaches the app.
        .allowsHitTesting(def.stage)
        .onTapGesture { Moments.shared.done() }
        .simultaneousGesture(def.stage ? nil : TapGesture().onEnded { Moments.shared.done() })
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(def.headline) \(def.line)")
        .accessibilityAddTraits(.updatesFrequently)
    }

    private func stillCard(_ def: MomentDef) -> some View {
        VStack(spacing: 4) {
            Text(def.headline).font(.custom("Nunito-Bold", size: 13)).foregroundColor(MC_MUTED)
            Text(def.line).font(.custom("Fredoka-SemiBold", size: 22)).foregroundColor(MC_LUME).multilineTextAlignment(.center)
        }
        .padding(.horizontal, 22).padding(.vertical, 16)
        .background(RoundedRectangle(cornerRadius: 18).fill(MC_DEEP))
        .overlay(RoundedRectangle(cornerRadius: 18).stroke(MC_BORDER, lineWidth: 1))
        .padding(.horizontal, 24)
    }
}

/// Count watchers (desktop `useCountMilestone`, first-friend effect, `serverRejoined`): a milestone is only SEEN when the count crosses it
/// while the app is open — the first reading after a load never counts, and a jump of more than two is a resync.
@MainActor
enum EggWatchers {
    private static var left: [String: (at: Date, gone: Bool)] = [:]
    static func serverLeft(_ id: String) { left[id] = (Date(), false) }
    static func serverRejoined(_ current: [String]) -> Bool {
        var hit = false
        for (id, e) in left {
            if Date().timeIntervalSince(e.at) > 60 { left[id] = nil; continue }
            if !current.contains(id) { left[id]?.gone = true } else if e.gone { hit = true; left[id] = nil }
        }
        return hit
    }

    static func run() async {
        var friends: Int? = Core.shared.engine.friends()?.accepted.count
        var servers: Int? = Core.shared.engine.servers()?.count
        Task { try? await Task.sleep(nanoseconds: 8_000_000_000); await KeepsakeShare.refresh() }
        for await ev in Core.shared.events.values {
            switch ev {
            case .friendsChanged:
                Task { await KeepsakeShare.refresh() }
                let cur = Core.shared.engine.friends()?.accepted.count
                let prev = friends
                if let c = cur { friends = c }
                if prev == 0, let c = cur, c >= 1 { Moments.shared.request("first-friend") }
                if momentCrossedMilestone(prev: prev.map(Int64.init), cur: cur.map(Int64.init), n: 100) { Moments.shared.request("friends-100") }
            case .serversChanged:
                let list = Core.shared.engine.servers()
                let cur = list?.count
                let prev = servers
                if let c = cur { servers = c }
                if momentCrossedMilestone(prev: prev.map(Int64.init), cur: cur.map(Int64.init), n: 10) { Moments.shared.request("servers-10") }
                if let l = list, serverRejoined(l.map { $0.serverId }) { Moments.shared.request("revolving-door") }
            default: break
            }
        }
    }
}

/// Desktop `ceilingPush`: three pushes past a volume slider's 200 % ceiling inside six seconds ask for the moment.
@MainActor
enum VolumeCeiling {
    private static var times: [Date] = []
    static func push() {
        let now = Date()
        let next = times.filter { now.timeIntervalSince($0) < 6 } + [now]
        if next.count >= 3 { times = []; Moments.shared.request("volume-ceiling") } else { times = next }
    }
}

/// Call-side egg state (desktop `ControlBar` mute-dizzy ref, `AloneEcho`, the 100th call, the 11:11 wish).
@MainActor
final class CallEggs: ObservableObject {
    static let shared = CallEggs()
    @Published var dizzySeq = 0
    private var mic: [Int64] = []
    private var dizzied = false
    func reset() { mic = []; dizzied = false }
    /// The mic button was toggled: the 5th toggle inside 2.5 s spins it dizzy (once per call).
    func micToggled() {
        let r = eggMicStep(times: mic, nowMs: Int64(Date().timeIntervalSince1970 * 1000)); mic = r.times
        if r.fire && !dizzied { dizzied = true; Eggs.found("mute-dizzy"); dizzySeq += 1 }
    }
    /// The media room connected (once per call): the 100th connected call; an 11:11 voice-channel join.
    func connected(isVoiceChannel: Bool) {
        if let id = Core.shared.engine.momentCallConnected() { Moments.shared.request(id) }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        if isVoiceChannel && momentIsWishTime(nowMs: now, tzOffsetMin: Int32(TimeZone.current.secondsFromGMT() / 60)) { Moments.shared.request("wish") }
    }
}

/// Keys' "echo" line after four minutes alone in a call (once per call, at most every six hours, dismissable).
struct AloneEchoPill: View {
    let alone: Bool
    let callId: String?
    @State private var step = -1
    @State private var dismissed = false
    @State private var usedFor: String?

    var body: some View {
        let pool = eggPool(name: "alone_echo")
        Group {
            if !dismissed, alone, step >= 0, step < pool.count {
                HStack(spacing: 8) {
                    Canvas { ctx, size in
                        var c = ctx; c.translateBy(x: size.width / 2, y: size.height / 2); c.scaleBy(x: size.width / 120, y: size.width / 120)
                        Pen(ctx: c).keys(MStage(t: 0, W: 120, H: 120, exitAt: 1e9, exitDur: 1), 0, 0, 110, sway: false)
                    }.frame(width: 34, height: 34)
                    Text(pool[step]).font(.custom("Nunito-SemiBold", size: 12)).italic().foregroundColor(ClDark.Colors.muted)
                    Button { dismissed = true } label: { Image(systemName: "xmark").font(.system(size: 12)).foregroundColor(ClDark.Colors.faint).frame(width: 44, height: 44) }
                        .accessibilityLabel("Dismiss")
                }
                .padding(.leading, 10).padding(.trailing, 4).padding(.vertical, 4)
                .background(RoundedRectangle(cornerRadius: 14).fill(MC_DEEP))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(MC_LUME.opacity(0.25), lineWidth: 1))
                .padding(.top, 64)
            }
        }
        .task(id: "\(alone)-\(callId ?? "")") {
            step = -1
            guard alone, let id = callId, usedFor != id else { return }
            try? await Task.sleep(nanoseconds: 4 * 60 * 1_000_000_000)
            guard !Task.isCancelled, Core.shared.engine.eggClaim(id: "alone-echo", nowMs: Int64(Date().timeIntervalSince1970 * 1000), maxTimes: nil, cooldownMs: 6 * 3_600_000) else { return }
            usedFor = id; Eggs.found("alone-echo"); dismissed = false; step = 0
            for i in 1...4 { try? await Task.sleep(nanoseconds: 6_500_000_000); if Task.isCancelled { return }; step = i }
        }
    }
}


extension CallManager {
    /// Not in a call and not ringing / securing one (desktop `getHasActiveCall` false).
    var isIdle: Bool { if case .idle = state { return true }; return false }
}

/// Call eggs (desktop): the 100th connected call and the 11:11 wish when you JOIN a voice channel (once per call, when the media room connects),
/// and Keys' alone-in-a-call echo. Reads the call state; draws only the echo pill.
struct CallEggsHost: View {
    @ObservedObject private var calls = CallManager.shared
    var body: some View {
        if case let .inCall(room, _, callId, source) = calls.state { InCallEggs(room: room, callId: callId, source: source) }
        else { Color.clear.frame(width: 0, height: 0).onAppear { CallEggs.shared.reset() } }
    }
}
private struct InCallEggs: View {
    @ObservedObject var room: CallRoom
    let callId: String
    let source: CallManager.Source
    var body: some View {
        let connected = room.phase == .connected
        let alone = connected && room.tiles.filter { !$0.isShare }.count <= 1
        VStack { AloneEchoPill(alone: alone, callId: callId); Spacer() }
            .task(id: "\(callId)-\(connected)") {
                guard connected else { return }
                var voice = false; if case .voice = source { voice = true }
                CallEggs.shared.connected(isVoiceChannel: voice)
            }
    }
}

/// keepsake-rain with one of your My Emojis: hand the image to your accepted friends, end-to-end encrypted (desktop `useStatusEmojiShare`).
@MainActor
enum KeepsakeShare {
    /// Reads the profile as the server holds it; shares when the effect is keepsake-rain on a `p_<id>` emoji. Idempotent (the core's ledger skips friends who have it).
    static func refresh() async {
        guard let raw = try? await Core.shared.engine.apiJson(method: "GET", path: "/auth/me", bodyJson: nil),
              let me = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any],
              me["profile_effect"] as? String == "keepsake-rain",
              let m = ((me["cosmetic_options"] as? [String: Any])?["e"] as? [String: Any])?["m"] as? String, m.hasPrefix("p_") else { return }
        _ = Core.shared.engine.shareKeepsakeEmoji(emojiId: m)
    }
}
