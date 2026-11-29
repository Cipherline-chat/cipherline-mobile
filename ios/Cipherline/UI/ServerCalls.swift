import Combine
import SwiftUI

/// Server calls UI (docs/handoff/srv-calls.md), mirroring Android `ui/ServerCalls.kt`: Calls
/// ("huddle") channel rows with their running calls (desktop HuddleButton + HuddleCallCard), legacy
/// voice rows with the inline roster, the Calls-channel sheet, the member moderation sheet, and
/// "Happening now". Every gate is a UX mirror — the server decides.
@MainActor
final class ServerCallNav: ObservableObject {
    static let shared = ServerCallNav()
    struct Target: Identifiable { let serverId: String; let channelId: String; var id: String { channelId } }
    @Published var sheet: Target?

    /// Tap on a non-text channel anywhere (pill, banner): voice joins, Calls opens the sheet.
    func open(serverId: String, channel: ChannelFfi) {
        if channel.kind == "voice" { CallManager.shared.joinVoice(serverId: serverId, channelId: channel.channelId, name: channel.name) }
        else { sheet = Target(serverId: serverId, channelId: channel.channelId) }
    }
}

/// Re-reads rosters on voice / media events; the rail's live-call set.
@MainActor
final class CallPresenceModel: ObservableObject {
    @Published private(set) var tick = 0
    @Published private(set) var liveServers: Set<String> = []
    private var bag = Set<AnyCancellable>()
    init() {
        liveServers = Set(Core.shared.engine.serverCallPresence().map(\.serverId))
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in
            switch e {
            case .voiceStateChanged, .callMediaState, .serversChanged:
                self?.tick += 1
                self?.liveServers = Set(Core.shared.engine.serverCallPresence().map(\.serverId))
            default: break
            }
        }.store(in: &bag)
    }
}

/// User ids speaking right now in the call this device is in.
@MainActor private func speakingIds() -> Set<String> {
    guard case let .inCall(room, _, _, _) = CallManager.shared.state else { return [] }
    return Set(room.tiles.filter(\.speaking).map(\.id))
}

/// Top-role colour by user id (desktop roster names are role-coloured).
private func roleColors(_ serverId: String) -> [String: Color] {
    var out: [String: Color] = [:]
    for (uid, hex) in Core.shared.engine.memberRoleColors(serverId: serverId) { if let c = ClTheme.nameColor(hex) { out[uid] = c } }
    return out
}

/// Desktop CallEncryptionIndicator on the channel row for MY call: a spinner while the call is
/// being secured, a padlock once in (this device never connects without the room key), a red
/// ShieldAlert when someone's media cannot be decrypted. Nothing for someone else's call.
private struct MyCallLockView: View {
    let channelId: String
    @ObservedObject private var calls = CallManager.shared

    private func isMine(_ src: CallManager.Source?) -> Bool {
        switch src {
        case let .huddle(_, hid, _): return hid == channelId
        case let .voice(_, ch, _): return ch == channelId
        default: return false
        }
    }

    var body: some View {
        switch calls.state {
        case let .securing(_, _, src):
            if isMine(src) {
                ProgressView().progressViewStyle(.circular).tint(Cl.Colors.lume).scaleEffect(0.55)
                    .frame(width: 10, height: 10).accessibilityLabel("Setting up encryption")
            }
        case let .inCall(room, _, _, src):
            if isMine(src) { InRoom(room: room) }
        default: EmptyView()
        }
    }

    private struct InRoom: View {
        @ObservedObject var room: CallRoom
        var body: some View {
            if room.tiles.contains(where: { !$0.isLocal && $0.e2ee == .failed }) {
                ClIconView(icon: .shieldAlert, size: 12, color: Cl.Colors.danger).accessibilityLabel("Someone's media can't be decrypted")
            } else {
                ClIconView(icon: .lock, size: 11, color: Cl.Colors.faint).accessibilityLabel("End-to-end encrypted")
            }
        }
    }
}

private let channelNameRole = Cl.TypeRole(postScriptName: "Nunito-Bold", size: 15, lineHeight: 19, tracking: 0)
private let subRole = Cl.Roles.rowSub
private let callNameRole = Cl.TypeRole(postScriptName: "Nunito-Bold", size: 14, lineHeight: 18, tracking: 0)
private let personRole = Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 14.5, lineHeight: 19, tracking: 0)

/// A Calls channel in the channel list — desktop HuddleButton (mirrors Android `CallsChannelRow`):
/// a card with the channel icon on a lume tile, "N calls · M in voice", "+" to start a call, and
/// the running calls (HuddleCallCard). While you are in one of its calls the row and its calls
/// merge into one lume-rimmed card. Touch: a tap on a busy channel shows / hides its calls ("+"
/// starts a new one); on an idle one it starts a call.
/// A Calls-channel row's core reads, taken once per voice / media / servers event instead of on every body pass.
@MainActor
final class CallsRowModel: ObservableObject {
    struct Snap { var info: CallsChannelInfoFfi?; var running: [HuddleCallFfi] }
    @Published private(set) var snap: Snap
    private let serverId: String, channelId: String
    private var bag = Set<AnyCancellable>()
    init(serverId: String, channelId: String) {
        self.serverId = serverId; self.channelId = channelId
        snap = Self.load(serverId, channelId)
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in
            switch e {
            case .voiceStateChanged, .callMediaState, .serversChanged:
                guard let self else { return }
                self.snap = Self.load(self.serverId, self.channelId)
            default: break
            }
        }.store(in: &bag)
    }
    private static func load(_ serverId: String, _ channelId: String) -> Snap {
        let e = Core.shared.engine
        return Snap(info: e.callsChannelInfo(serverId: serverId, channelId: channelId),
                    running: e.huddleCalls(huddleId: channelId).sorted { ($0.spawnedAtMs ?? 0) < ($1.spawnedAtMs ?? 0) })
    }
}

struct CallsChannelRow: View {
    let serverId: String
    let channel: ChannelFfi
    @StateObject private var model: CallsRowModel
    init(serverId: String, channel: ChannelFfi) {
        self.serverId = serverId; self.channel = channel
        _model = StateObject(wrappedValue: CallsRowModel(serverId: serverId, channelId: channel.channelId))
    }
    @ObservedObject private var calls = CallManager.shared
    @State private var toast: String?
    @State private var expanded = true

    var body: some View {
        let info = model.snap.info
        let running = model.snap.running
        let canJoin = info?.canJoin ?? true
        let atLimit = info?.atCallLimit ?? false
        let canSpawn = canJoin && (info?.canStart ?? true) && !atLimit
        let startBlocked = canJoin && info?.canStart == false
        let myCallId: String? = { if case .inCall = calls.state, case let .huddle(_, _, c) = calls.activeSource { return c }; return nil }()
        let mine = myCallId.map { id in running.contains { $0.callId == id } } ?? false
        let live = !running.isEmpty
        let neutral = live && !mine
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                if live {
                    ClIconView(icon: .chevronDown, size: 14, color: Cl.Colors.faint).rotationEffect(.degrees(expanded ? 0 : -90))
                }
                Group {
                    if let em = channel.iconEmoji { Text(em).font(.system(size: 17)) }
                    else { ClIconView(icon: .volume, size: 18, color: neutral ? Cl.Colors.muted : Cl.Colors.lume) }
                }
                .frame(width: 36, height: 36)
                .background(neutral ? Cl.Colors.bright.opacity(0.12) : Cl.Colors.lume.opacity(0.15), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 5) {
                        ClText(channel.name, channelNameRole, color: Cl.Colors.text.opacity(0.85), lines: 1)
                        if !canJoin { ClIconView(icon: .lock, size: 12, color: Cl.Colors.faint) }
                    }
                    HStack(spacing: 5) {
                        ClText(info?.statusLine ?? "", subRole, color: Cl.Colors.faint, lines: 1)
                        // Only your own call may show a lock state; someone else's call shows nothing (desktop).
                        MyCallLockView(channelId: channel.channelId)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if !mine && (canSpawn || (startBlocked && !atLimit)) {
                    Button { start(info, canJoin: canJoin) } label: {
                        ClIconView(icon: .plus, size: 16, color: canSpawn ? Cl.Colors.lume : Cl.Colors.faint.opacity(0.6))
                            .frame(width: 34, height: 34)
                            .background(canSpawn ? Cl.Colors.lume.opacity(0.15) : Cl.Colors.bright.opacity(0.06), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                            .frame(width: 48, height: 48).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(canSpawn ? "Start a call in \(channel.name)" : "Start a call (not allowed)")
                }
            }
            .padding(.leading, live ? 6 : 12).padding(.trailing, 6).padding(.vertical, 8)
            .frame(minHeight: 56)
            .contentShape(Rectangle())
            .onTapGesture {
                if live { withAnimation(.cl(Cl.Easings.standard, Cl.Timings.viewEnter)) { expanded.toggle() } } else { start(info, canJoin: canJoin) }
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel("\(channel.name), Calls channel, \(info?.statusLine ?? "")" + (live ? (expanded ? ", calls shown" : ", calls hidden") : ""))
            if live && expanded {
                VStack(alignment: .leading, spacing: 6) {
                    let colors = roleColors(serverId)
                    ForEach(running, id: \.callId) { c in
                        CallCard(serverId: serverId, huddle: channel, call: c, mine: c.callId == myCallId, canConnect: canJoin,
                                 canModerate: (info?.canManageMembers ?? false) || (info?.canModerateMedia ?? false), colors: colors)
                    }
                }
                .padding(.leading, mine ? 0 : 14).padding(.trailing, mine ? 0 : 8).padding(.bottom, mine ? 4 : 8)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
            if let toast {
                ClText(toast, Cl.Roles.caption, color: Cl.Colors.flash).padding(.horizontal, 14).padding(.bottom, 8)
                    .task { try? await Task.sleep(nanoseconds: 3_000_000_000); self.toast = nil }
            }
        }
        .background(mine ? Cl.Colors.lume.opacity(0.05) : live ? Cl.Colors.surface : Cl.Colors.deep, in: shape)
        .overlay(shape.strokeBorder(mine ? Cl.Colors.lume.opacity(0.35) : live ? Cl.Colors.bright.opacity(0.15) : Cl.Colors.bright.opacity(0.12), lineWidth: 1))
        .clipShape(shape)
        .opacity(canJoin ? 1 : 0.5)
        .padding(.horizontal, 12)
    }

    private func start(_ info: CallsChannelInfoFfi?, canJoin: Bool) {
        if !canJoin { toast = "You don't have permission to connect" }
        else if let info, info.atCallLimit { toast = info.limitMessage }
        else if let info, !info.canStart { toast = info.startDeniedMessage }
        else { CallManager.shared.startHuddle(serverId: serverId, huddleId: channel.channelId, channelName: channel.name) }
    }
}

/// One running call (desktop HuddleCallCard): live dot, name, "N in call" (or "N/M" with a limit),
/// the "ends when…" note, the duration timer and a Join / Full pill, a More button, then the people
/// in it. Yours sits borderless inside the merged card; a tap opens the call page, a long press (or
/// More) its options sheet.
private struct CallCard: View {
    let serverId: String
    let huddle: ChannelFfi
    let call: HuddleCallFfi
    let mine: Bool
    let canConnect: Bool
    let canModerate: Bool
    var colors: [String: Color] = [:]
    @ObservedObject private var calls = CallManager.shared
    @Environment(\.clCompactCalls) private var compact
    @State private var peopleOpen = false
    @State private var showAll = false
    @State private var modFor: VoiceMemberFfi?
    @State private var moreOpen = false
    @State private var renaming = false
    @State private var ending = false
    @State private var draft = ""

    var body: some View {
        let speaking = speakingIds()
        let e = Core.shared.engine
        let me = e.userId()
        let name = call.name.isEmpty ? huddle.name : call.name
        let card = e.huddleCallCard(serverId: serverId, channelId: huddle.channelId, callId: call.callId)
        let full = card?.full == true && !mine
        var fallbackLine: String = "\(call.members.count) in call"
        if call.spawnerUserId == me { fallbackLine += " · you started this" }
        let countLine: String = card?.countLine ?? fallbackLine
        let inner = RoundedRectangle(cornerRadius: 8, style: .continuous)
        let outer = RoundedRectangle(cornerRadius: 10, style: .continuous) // desktop rounded-t-lg rounded-b-xl (iOS 16 has no uneven corners)
        let stack = VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                HStack(spacing: 10) {
                    if !mine { Circle().fill(Cl.Colors.speakingRing.opacity(0.6)).frame(width: 7, height: 7) }
                    VStack(alignment: .leading, spacing: 1) {
                        ClText(name, callNameRole, color: mine ? Cl.Colors.lume : Cl.Colors.bright.opacity(0.8), lines: 1)
                        ClText(countLine, subRole, color: Cl.Colors.faint, lines: 1)
                        if let note = card?.endsNote {
                            // Desktop: a quiet, always-visible line so the call ending is never a surprise.
                            HStack(spacing: 5) {
                                Circle().fill(Cl.Colors.flash.opacity(0.7)).frame(width: 4, height: 4)
                                ClText(note, subRole, color: Cl.Colors.faint, lines: 2)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if let at = call.spawnedAtMs { CallTimerText(sinceMs: at) }
                    if !mine && canConnect {
                        ClText(full ? "FULL" : "JOIN", CallLook.joinPill, color: full ? Cl.Colors.faint : Cl.Colors.lume).padding(.horizontal, 8).padding(.vertical, 4)
                            .background(full ? Cl.Colors.bright.opacity(0.06) : Cl.Colors.lume.opacity(0.15), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    }
                }
                .padding(.leading, 12).padding(.vertical, 7).frame(minHeight: 52)
                .contentShape(Rectangle())
                .onTapGesture { open(full: full, card: card, name: name) }
                .onLongPressGesture(minimumDuration: 0.4) { moreOpen = true }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(callA11yLabel(name, countLine, card?.endsNote, mine: mine, full: full, canConnect: canConnect))
                .accessibilityAddTraits(.isButton)
                .accessibilityAction(named: "Call options") { moreOpen = true }
                // Desktop's "More" dot → the call's options sheet (rename / copy id / end).
                Button { moreOpen = true } label: {
                    ClIconView(icon: .moreVertical, size: 16, color: Cl.Colors.faint).frame(width: 40, height: 48).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("More options for \(name)")
            }
            .background(mine ? Color.clear : Cl.Colors.deep, in: inner)
            .overlay(inner.strokeBorder(mine ? Color.clear : Cl.Colors.bright.opacity(0.11), lineWidth: 1))
            // Speakers first (Android / desktop roster order).
            let ordered = call.members.sorted { speaking.contains($0.userId) && !speaking.contains($1.userId) }
            if compact && !mine && !peopleOpen && !ordered.isEmpty {
                // rail-banner D: with 3+ live calls each card is an avatar stack + count until tapped open.
                Button { peopleOpen = true } label: {
                    HStack(spacing: 8) {
                        CallsAvatarStack(people: ordered.map { (id: $0.userId, name: $0.name ?? "Someone") }, size: 24)
                        ClText(ordered.count == 1 ? "1 person" : "\(ordered.count) people", subRole, color: Cl.Colors.muted, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                        ClIconView(icon: .chevronDown, size: 14, color: Cl.Colors.faint)
                    }
                    .padding(.horizontal, 12).padding(.vertical, 6).frame(minHeight: 48).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(ordered.count) in this call: " + ordered.prefix(4).map { $0.name ?? "Someone" }.joined(separator: ", "))
                .accessibilityHint("Double tap to list everyone")
            } else {
                // Big calls: the first few (speakers first) and a "Show all N" row.
                let cap = 6
                ForEach(showAll || ordered.count <= cap + 1 ? ordered : Array(ordered.prefix(cap)), id: \.userId) { m in
                    MemberRow(member: m, speaking: speaking.contains(m.userId), isMe: m.userId == me, nameColor: colors[m.userId])
                        .onLongPressGesture { if canModerate || m.userId != me { modFor = m } }
                }
                if ordered.count > cap + 1 {
                    Button { showAll.toggle() } label: {
                        HStack(spacing: 8) {
                            ClIconView(icon: .chevronDown, size: 14, color: Cl.Colors.faint).rotationEffect(.degrees(showAll ? 180 : 0))
                            ClText(showAll ? "Show fewer" : "Show all \(ordered.count)", subRole, color: Cl.Colors.muted)
                            Spacer()
                        }
                        .padding(.horizontal, 14).padding(.vertical, 8).frame(minHeight: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(showAll ? "Show fewer people" : "Show all \(ordered.count) people in this call")
                }
            }
        }
        .background(mine || call.members.isEmpty ? Color.clear : Cl.Colors.bright.opacity(0.04), in: outer)
        .overlay(outer.strokeBorder(mine || call.members.isEmpty ? Color.clear : Cl.Colors.bright.opacity(0.07), lineWidth: 1))
        return dialogs(stack, e: e, name: name, countLine: countLine, card: card, full: full)
    }

    private func dialogs<V: View>(_ stack: V, e: ClEngine, name: String, countLine: String, card: HuddleCallCardFfi?, full: Bool) -> some View {
        stack
        .sheet(item: $modFor) { m in ClPopupHost { MemberCallSheet(serverId: serverId, member: m, callId: call.callId, channelId: huddle.channelId).presentationDetents([.medium, .large]) } }
        .background(Color.clear.sheet(isPresented: $moreOpen) { ClPopupHost {
            CallCardSheet(name: name, sub: "\(huddle.name) · \(countLine)", mine: mine, canJoin: canConnect && !full, canRename: card?.canRename == true, canEnd: card?.canEnd == true,
                          onLeave: { calls.leave() },
                          onJoin: { open(full: full, card: card, name: name) },
                          onRename: { draft = call.name; later { renaming = true } },
                          onCopy: { UIPasteboard.general.string = call.callId; calls.notice = "Call ID copied" },
                          onEnd: { later { ending = true } })
                .presentationDetents([.medium])
        } })
        .background(Color.clear.alert("Rename call", isPresented: $renaming) {
            TextField("Call name", text: $draft)
            Button("Rename") {
                let t = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                if !t.isEmpty && t != call.name { run("Call renamed") { try await e.huddleRename(callId: call.callId, name: t) } }
            }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Everyone in the call sees the new name.") })
        .onChange(of: draft) { v in if v.count > 60 { draft = String(v.prefix(60)) } }
        .background(Color.clear.alert("End call for everyone?", isPresented: $ending) {
            Button("End Call", role: .destructive) { run("Call ended") { try await e.huddleEnd(callId: call.callId); await MainActor.run { CallManager.shared.endedForEveryone(call.callId, byMe: true) } } } // calls-3: the ender leaves too
            Button("Cancel", role: .cancel) {}
        } message: { Text("Everyone in \(name) will be disconnected.") })
    }

    private func open(full: Bool, card: HuddleCallCardFfi?, name: String) {
        if mine { calls.minimized = false }
        else if full { calls.notice = card?.fullMessage ?? "This call is full" }
        else if canConnect { calls.joinHuddle(serverId: serverId, huddleId: huddle.channelId, callId: call.callId, title: name) }
    }

    /// Let the options sheet finish dismissing before an alert appears.
    private func later(_ f: @escaping () -> Void) { DispatchQueue.main.asyncAfter(deadline: .now() + 0.45, execute: f) }

    private func run(_ ok: String, _ f: @escaping () async throws -> Void) {
        let hid = huddle.channelId
        Task { @MainActor in
            do { try await f(); calls.notice = ok; try? await Core.shared.engine.huddleRefresh(huddleId: hid) }
            catch { calls.notice = errorText(error) }
        }
    }
}

/// A running call's options — desktop HuddleCallCard context / "More" menu as a sheet: Join or
/// Leave, Rename (the starter when the channel allows it, or MANAGE_CHANNELS), Copy Call ID, and
/// End call for everyone (the starter or MANAGE_CHANNELS; destructive, so it confirms).
private struct CallCardSheet: View {
    let name: String
    let sub: String
    let mine: Bool
    let canJoin: Bool
    let canRename: Bool
    let canEnd: Bool
    let onLeave: () -> Void
    let onJoin: () -> Void
    let onRename: () -> Void
    let onCopy: () -> Void
    let onEnd: () -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 1) {
                    ClText(name, Cl.Roles.rowTitle, lines: 1)
                    ClText(sub, Cl.Roles.caption, tone: .tertiary, lines: 1)
                }
                .padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 8)
                if mine { CallMenuItem(icon: .signOut, label: "Leave call") { dismiss(); onLeave() } }
                else if canJoin { CallMenuItem(icon: .phoneCall, label: "Join call") { dismiss(); onJoin() } }
                if canRename { CallMenuItem(icon: .edit, label: "Rename") { dismiss(); onRename() } }
                CallMenuItem(icon: .link, label: "Copy Call ID") { dismiss(); onCopy() }
                if canEnd { CallMenuItem(icon: .phoneHangUp, label: "End call for everyone", danger: true) { dismiss(); onEnd() } }
            }
            .padding(.bottom, 12)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
    }
}

extension VoiceMemberFfi: Identifiable { public var id: String { userId } }

/// A person in a call (desktop roster row): 32 pt avatar in the speaking ring, the name
/// (+ " (you)"), the status glyphs. Tap = profile, long-press = the call menu.
struct MemberRow: View {
    let member: VoiceMemberFfi
    let speaking: Bool
    var isMe = false
    var nameColor: Color? = nil
    var body: some View {
        let m = member
        let name = m.name ?? "Someone"
        HStack(spacing: 10) {
            SpeakingAvatar(userId: m.userId, name: name, size: 32, speaking: speaking, dimmed: m.deafened || m.serverDeafened)
            ClText(name + (isMe ? " (you)" : ""), personRole, color: nameColor ?? Cl.Colors.bright.opacity(0.8), lines: 1).frame(maxWidth: .infinity, alignment: .leading)
            MemberStatusGlyphs(m: m)
        }
        .padding(.horizontal, 10).padding(.vertical, 6).frame(minHeight: 48)
        .contentShape(Rectangle())
        .onTapGesture { ProfileNav.shared.open(m.userId) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name + (isMe ? " (you)" : "") + (speaking ? ", speaking" : "") + (m.serverMuted ? ", server muted" : m.muted ? ", muted" : "")
                            + (m.serverDeafened ? ", server deafened" : m.deafened ? ", deafened" : "") + (m.camera ? ", camera on" : "") + (m.screenShare ? ", sharing screen" : ""))
    }
}

/// A legacy voice channel — desktop "Voice Channels" card: green wash while live (stronger when
/// yours), "● Live" / the head count / "Join" on the right, the people under it.
/// What a voice-channel row shows, read from the core ONCE per voice / media / servers event (not on every SwiftUI body pass,
/// which a scroll or a speaking-tile change triggers many times a second). Equatable, so an unchanged roster publishes nothing.
struct VoiceRowSnap: Equatable {
    var members: [VoiceMemberFfi]
    var canJoin: Bool
    var me: String?
    var colors: [String: Color]
}

@MainActor
final class VoiceRowModel: ObservableObject {
    @Published private(set) var snap: VoiceRowSnap
    private let serverId: String, channelId: String
    private var bag = Set<AnyCancellable>()
    init(serverId: String, channelId: String) {
        self.serverId = serverId; self.channelId = channelId
        snap = Self.load(serverId, channelId)
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in
            switch e {
            case .voiceStateChanged, .callMediaState, .serversChanged:
                guard let self else { return }
                let n = Self.load(self.serverId, self.channelId)
                if n != self.snap { self.snap = n }
            default: break
            }
        }.store(in: &bag)
    }
    private static func load(_ serverId: String, _ channelId: String) -> VoiceRowSnap {
        let e = Core.shared.engine
        return VoiceRowSnap(members: e.voiceMembers(channelId: channelId),
                            canJoin: e.callsChannelInfo(serverId: serverId, channelId: channelId)?.canJoin ?? true,
                            me: e.userId(), colors: roleColors(serverId))
    }
}

struct VoiceChannelRow: View {
    let serverId: String
    let channel: ChannelFfi
    @StateObject private var model: VoiceRowModel
    init(serverId: String, channel: ChannelFfi) {
        self.serverId = serverId; self.channel = channel
        _model = StateObject(wrappedValue: VoiceRowModel(serverId: serverId, channelId: channel.channelId))
    }
    @ObservedObject private var calls = CallManager.shared
    @State private var modFor: VoiceMemberFfi?
    @State private var toast: String?
    var body: some View {
        let members = model.snap.members
        let canJoin = model.snap.canJoin
        let speaking = speakingIds()
        let me = model.snap.me
        let mine = calls.isMyCallChannel(channel.channelId)
        let active = !members.isEmpty
        let green = Cl.Colors.ok
        VStack(alignment: .leading, spacing: 0) {
            Button {
                if mine { calls.minimized = false }
                else if canJoin { calls.joinVoice(serverId: serverId, channelId: channel.channelId, name: channel.name) }
                else { toast = "You don't have permission to connect" }
            } label: {
                HStack(spacing: 10) {
                    Group {
                        if let em = channel.iconEmoji { Text(em).font(.system(size: 17)) }
                        else { ClIconView(icon: .volume, size: 18, color: mine ? green : active ? green.opacity(0.7) : Cl.Colors.faint) }
                    }.frame(width: 24)
                    ClText(channel.name, channelNameRole, color: mine ? green : active ? green.opacity(0.85) : Cl.Colors.muted, lines: 1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if mine { ClText("● Live", Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 12.5, lineHeight: 16, tracking: 0), color: green) }
                    else if active { ClText("\(members.count)", subRole, color: green.opacity(0.6)) }
                    else if canJoin { ClText("Join", subRole, color: Cl.Colors.faint) }
                    else { ClIconView(icon: .lock, size: 12, color: Cl.Colors.faint) }
                }
                .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: 52).contentShape(Rectangle())
                .opacity(canJoin ? 1 : 0.4)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(channel.name), voice channel\(active ? ", \(members.count) in voice" : "")\(mine ? ", you are connected" : "")")
            let colors = model.snap.colors
            ForEach(members, id: \.userId) { m in
                MemberRow(member: m, speaking: speaking.contains(m.userId), isMe: m.userId == me, nameColor: colors[m.userId])
                    .onLongPressGesture { modFor = m }
            }
            if let toast {
                ClText(toast, Cl.Roles.caption, color: Cl.Colors.flash).padding(.horizontal, 14).padding(.bottom, 8)
                    .task { try? await Task.sleep(nanoseconds: 3_000_000_000); self.toast = nil }
            }
        }
        .background(mine ? green.opacity(0.08) : active ? green.opacity(0.04) : Color.clear, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal, 12)
        .sheet(item: $modFor) { m in ClPopupHost { MemberCallSheet(serverId: serverId, member: m, callId: nil, channelId: channel.channelId).presentationDetents([.medium, .large]) } }
    }
}

/// The sheet of a Calls channel (from a pill, a banner, a busy row). Drawn by the call overlay.
struct CallsChannelSheetHost: View {
    @ObservedObject private var nav = ServerCallNav.shared
    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .sheet(item: $nav.sheet) { t in ClPopupHost {
                let e = Core.shared.engine
                ScrollView {
                    VStack(alignment: .leading, spacing: 4) {
                        ClText((e.servers() ?? []).first { $0.serverId == t.serverId }?.name ?? "", Cl.Roles.caption, tone: .tertiary, uppercase: true).padding(.horizontal, 20).padding(.top, 20)
                        if let ch = e.serverLayout(serverId: t.serverId)?.channels.first(where: { $0.channelId == t.channelId }) {
                            if ch.kind == "huddle" { CallsChannelRow(serverId: t.serverId, channel: ch) } else { VoiceChannelRow(serverId: t.serverId, channel: ch) }
                        }
                    }
                }
                .background(Cl.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
                .presentationDetents([.medium, .large])
                .task { try? await e.huddleRefresh(huddleId: t.channelId) }
            } }
    }
}

/// Long-press on someone in a call: the moderator menu, gated by MANAGE_CALL_MEMBERS /
/// MODERATE_CALL_MEDIA. The server refuses anything not allowed.
struct MemberCallSheet: View {
    let serverId: String
    let member: VoiceMemberFfi
    let callId: String?
    let channelId: String
    @Environment(\.dismiss) private var dismiss
    @State private var confirm = false
    @State private var moveOpen = false
    @State private var status: String?

    var body: some View {
        let e = Core.shared.engine
        let info = e.callsChannelInfo(serverId: serverId, channelId: channelId)
        let me = e.userId()
        let m = member
        let name = m.name ?? "Someone"
        let room: String? = callId ?? { if case let .voice(_, ch, sid) = CallManager.shared.activeSource, ch == channelId { return sid }; return nil }()
        let copy = callDisconnectCopy(name: name)
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 12) {
                    ClAvatar(id: m.userId, name: name, size: 36)
                    VStack(alignment: .leading) {
                        ClText(name, Cl.Roles.rowTitle)
                        let line = moderationLine(e, m)
                        if !line.isEmpty { ClText(line, Cl.Roles.caption, color: Cl.Colors.flash) }
                    }
                }
                .padding(20)
                if let status { ClText(status, Cl.Roles.caption, tone: .secondary).padding(.horizontal, 20) }
                item(.you, "Profile") { dismiss(); ProfileNav.shared.open(m.userId) }
                // ui-3 #12: the same role list as the member card.
                if MemberCardNav.canManageRoles(serverId) { item(.shield, "Roles") { dismiss(); MemberCardNav.shared.roles(serverId: serverId, userId: m.userId) } }
                if m.userId != me, info?.canModerateMedia == true {
                    // member-card 1b: on/off moderation states are CHECKBOX rows (desktop's checked menu items), toggled in
                    // place with an optimistic tick and a rollback if the server refuses; the sheet stays open.
                    let mod = e.voiceModerationOf(serverId: serverId, userId: m.userId)
                    ModCheckRow(icon: .micOff, label: "Server Mute", initial: m.serverMuted || (mod?.mutedUntilMs ?? 0) > 0) { on in try await e.serverCallMute(serverId: serverId, userId: m.userId, trackType: "audio", muted: on, roomName: room) } onError: { status = $0 }
                    ModCheckRow(icon: .headphonesOff, label: "Server Deafen", initial: m.serverDeafened || (mod?.deafenedUntilMs ?? 0) > 0) { on in try await e.serverCallMute(serverId: serverId, userId: m.userId, trackType: "deafen", muted: on, roomName: room) } onError: { status = $0 }
                    // Video / screen: the phone has no server-side "disabled" state for them — they start unticked and show only while published.
                    if m.camera { ModCheckRow(icon: .videoOff, label: "Disable Video", initial: false) { on in try await e.serverCallMute(serverId: serverId, userId: m.userId, trackType: "video", muted: on, roomName: room) } onError: { status = $0 } }
                    if m.screenShare { ModCheckRow(icon: .screenShareOff, label: "Disable Screen Share", initial: false) { on in try await e.serverCallMute(serverId: serverId, userId: m.userId, trackType: "screenshare", muted: on, roomName: room) } onError: { status = $0 } }
                }
                if m.userId != me, info?.canManageMembers == true {
                    if let callId {
                        item(.forward, "Move to…") { moveOpen.toggle() }
                        if moveOpen { moveList(e, callId: callId, userId: m.userId, name: name) }
                    }
                    item(.phoneHangUp, "Disconnect", danger: true) { confirm = true }
                }
            }
        }
        .background(Cl.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
        .task { if info?.canModerateMedia == true { _ = try? await e.voiceModerationRefresh(serverId: serverId) } }
        .alert(copy[0], isPresented: $confirm) {
            Button(copy[2], role: .destructive) { run("Disconnected \(name)") { try await e.callDisconnectMember(userId: m.userId, callId: callId, channelId: callId == nil ? channelId : nil) } }
            Button("Cancel", role: .cancel) {}
        } message: { Text(copy[1]) }
    }

    private func moderationLine(_ e: ClEngine, _ m: VoiceMemberFfi) -> String {
        let mod = e.voiceModerationOf(serverId: serverId, userId: m.userId)
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        var parts: [String] = []
        if let u = mod?.mutedUntilMs, u > 0 { parts.append(describeVoiceModeration(deafen: false, untilMs: u, nowMs: now)) } else if m.serverMuted { parts.append("Server muted") }
        if let u = mod?.deafenedUntilMs, u > 0 { parts.append(describeVoiceModeration(deafen: true, untilMs: u, nowMs: now)) } else if m.serverDeafened { parts.append("Server deafened") }
        return parts.joined(separator: " · ")
    }

    /// desktop callMoveDestinations: other running calls in the server, then "New call in <Calls channel>".
    @ViewBuilder private func moveList(_ e: ClEngine, callId: String, userId: String, name: String) -> some View {
        let huddles = (e.serverLayout(serverId: serverId)?.channels ?? []).filter { $0.kind == "huddle" }
        ForEach(huddles, id: \.channelId) { h in
            ForEach(e.huddleCalls(huddleId: h.channelId).filter { $0.callId != callId }, id: \.callId) { c in
                item(.volume, "\(c.name.isEmpty ? h.name : c.name) (\(c.members.count))") { run("Moved \(name)") { try await e.callMoveMember(userId: userId, toCallId: c.callId, toHuddleId: nil) } }.padding(.leading, 40)
            }
            item(.plus, "New call in \(h.name)") { run("Moved \(name)") { try await e.callMoveMember(userId: userId, toCallId: nil, toHuddleId: h.channelId) } }.padding(.leading, 40)
        }
    }

    private func run(_ ok: String, _ f: @escaping () async throws -> Void) {
        Task {
            do { try await f(); CallManager.shared.notice = ok; dismiss() } catch { status = errorText(error) }
        }
    }

    private func item(_ icon: ClIcon, _ label: String, danger: Bool = false, _ f: @escaping () -> Void) -> some View {
        Button(action: f) {
            HStack(spacing: 14) {
                ClIconView(icon: icon, size: 18, color: danger ? Cl.Colors.flash : Cl.Colors.muted)
                ClText(label, Cl.Roles.body, color: danger ? Cl.Colors.flash : nil)
                Spacer()
            }
            .padding(.horizontal, 20).padding(.vertical, 13).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// A moderation state as a checkbox row: optimistic tick, rolled back with the server's words on a refusal.
struct ModCheckRow: View { // calls-3: also used inline by the call person sheet (CallMenus.swift)
    let icon: ClIcon
    let label: String
    let initial: Bool
    let apply: (Bool) async throws -> Void
    let onError: (String) -> Void
    @State private var on: Bool?
    @State private var busy = false
    var body: some View {
        let checked = on ?? initial
        Button {
            guard !busy else { return }
            let next = !checked
            on = next; busy = true
            UISelectionFeedbackGenerator().selectionChanged()
            Task {
                do { try await apply(next) } catch { on = !next; onError(errorText(error)) }
                busy = false
            }
        } label: {
            HStack(spacing: 14) {
                ClIconView(icon: icon, size: 18, color: Cl.Colors.muted)
                ClText(label, Cl.Roles.body).frame(maxWidth: .infinity, alignment: .leading)
                ClCheckbox(checked: .constant(checked)).allowsHitTesting(false)
            }
            .padding(.horizontal, 20).padding(.vertical, 4).frame(minHeight: 48).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label).accessibilityValue(checked ? "Checked" : "Unchecked")
    }
}

/// "Happening now" at the top of the channel list: live calls in the OPEN server only (HappeningNowScope).
/// `summarised` = the open server's calls are summed up in ServerCallsSummary (3+ calls) and not listed here.
/// ios-chrome-2 item 3: the "Happening now" rows, loaded by a model that lives outside the list. The rows used to be loaded by the row
/// view's own `.task`; the view is the first item of the channel list's LazyVStack and is 0 pt tall while nothing is live, and a list
/// that was on screen before a call started never ran that task again (seen on the simulator: a call started while Rail Charlie was
/// open — rail badge on, Calls block of the other server live, no "Happening now" until the server was switched). Reloaded on every
/// call event (off the main thread: the store lock), whoever is looking. Used on the main thread only.
final class HappeningNowModel: ObservableObject {
    static let shared = HappeningNowModel()
    @Published private(set) var all: [HappeningNowFfi] = []
    /// Calls this member can SEE but not CONNECT to (CallsChannelInfo.canJoin, a UX mirror): a lock instead of Join.
    @Published private(set) var locked: Set<String> = []
    private var bag = Set<AnyCancellable>()
    private var generation = 0

    private init() {
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in
            switch e {
            case .voiceStateChanged, .callMediaState, .serversChanged: self?.reload()
            default: break
            }
        }.store(in: &bag)
        reload()
    }

    func reload() {
        generation += 1
        let g = generation
        Task { @MainActor in
            let (rows, lk) = await Task.detached { () -> ([HappeningNowFfi], Set<String>) in
                let e = Core.shared.engine
                let r = e.happeningNow()
                return (r, Set(r.filter { e.callsChannelInfo(serverId: $0.serverId, channelId: $0.channelId)?.canJoin == false }.map(\.channelId)))
            }.value
            guard g == generation else { return }   // a newer reload owns the rows
            all = rows; locked = lk
        }
    }
}

struct HappeningNowView: View {
    let onOpenServer: (String) -> Void
    let openServerId: String
    @ObservedObject private var model = HappeningNowModel.shared
    @State private var lockNote = false
    private var all: [HappeningNowFfi] { model.all }
    private var locked: Set<String> { model.locked }
    var body: some View {
        // Only the open server's calls; when 3+ are summed up in ServerCallsSummary its rows would just repeat the summary.
        let mine = HappeningNowScope.indices(serverIds: all.map(\.serverId), open: openServerId, summarised: false)
        let rows = mine.count >= callsSummaryMin ? [] : mine.map { all[$0] }
        // ios-chrome-2 item 3 ("On iOS I don't see the active calls in the top of the server channel list like I do on Android"): this
        // was `Group { if !rows.isEmpty { … } }.task { load }`. A Group's modifiers apply to its CHILDREN — with no rows yet there were
        // none, so the `.task` that loaded the rows never ran and the section stayed empty for good. Now a VStack (0 pt tall when empty)
        // shows what HappeningNowModel holds.
        VStack(spacing: 0) { if !rows.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                ClText("Happening now", Cl.Roles.caption, tone: .tertiary, uppercase: true).padding(.leading, 4)
                ForEach(Array(rows.enumerated()), id: \.offset) { _, r in
                    HStack(spacing: 10) {
                        Circle().fill(Cl.Colors.ok).frame(width: 8, height: 8)
                        VStack(alignment: .leading, spacing: 1) {
                            ClText(r.title, Cl.Roles.rowTitle, lines: 1)
                            ClText("\(r.serverName) · \(r.members.count) in call", Cl.Roles.caption, tone: .tertiary, lines: 1)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        HStack(spacing: -6) { ForEach(Array(r.members.prefix(3)), id: \.userId) { m in ClAvatar(id: m.userId, name: m.name ?? "Someone", size: 22) } }
                        if !r.mine && locked.contains(r.channelId) {
                            Button { lockNote = true } label: { ClIconView(icon: .lock, size: 16, color: Cl.Colors.faint).frame(width: 48, height: 48).contentShape(Rectangle()) }
                                .buttonStyle(.plain).accessibilityLabel("You don't have permission to connect")
                        } else {
                            ClButton(r.mine ? "Return" : "Join", variant: r.mine ? .ghost : .primary, size: .sm) {
                                if r.mine { CallManager.shared.minimized = false }
                                else if r.kind == "huddle", let cid = r.callId { CallManager.shared.joinHuddle(serverId: r.serverId, huddleId: r.channelId, callId: cid, title: r.title) }
                                else { CallManager.shared.joinVoice(serverId: r.serverId, channelId: r.channelId, name: r.channelName) }
                            }
                        }
                    }
                    .padding(10)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                    .contentShape(Rectangle())
                    .onTapGesture { onOpenServer(r.serverId) }
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
        } }
        // The model reloads on every call event; a list that appears re-reads once more (a server switch, back from a chat).
        .onAppear { model.reload() }
        .alert("You don't have permission to connect", isPresented: $lockNote) { Button("OK", role: .cancel) {} }
    }
}

private struct ClCompactCallsKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
    /// rail-banner D: 3+ live calls in the open server → compact call cards.
    var clCompactCalls: Bool { get { self[ClCompactCallsKey.self] } set { self[ClCompactCallsKey.self] = newValue } }
}

/// Provides `clCompactCalls` to the Calls block from the live call count (its own small observer, so the
/// channel list itself does not re-render on every call event).
struct CompactCallsScope<Content: View>: View {
    let channels: [ChannelFfi]
    @ViewBuilder let content: () -> Content
    @StateObject private var model = CallPresenceModel()
    var body: some View {
        let _ = model.tick
        content().environment(\.clCompactCalls, serverCallStats(channels).calls >= callsSummaryMin)
    }
}


/// Split out of the row: the one-line concatenation was too much for the type-checker.
private func callA11yLabel(_ name: String, _ countLine: String, _ endsNote: String?, mine: Bool, full: Bool, canConnect: Bool) -> String {
    var out = "\(name), \(countLine)"
    if let n = endsNote { out += ", \(n)" }
    if mine { out += ", your call, open" } else if full { out += ", full" } else if canConnect { out += ", join" }
    return out
}

// ── Live-calls summary (rail-banner lane, twin of Android ServerCalls.kt; written blind) ──────────
// 3+ live calls → ONE row at the top of the channel list: live dot, avatar stack, "5 in calls · 3 calls";
// a tap jumps to the Calls block. Presentation over data the server already filtered by VIEW_CHANNEL:
// a hidden channel is not in the tree and its calls never reach this device — no mirror check here.
struct ServerCallStats { var calls = 0; var people: [(id: String, name: String)] = [] }

let callsSummaryMin = 3

func serverCallStats(_ channels: [ChannelFfi]) -> ServerCallStats {
    let e = Core.shared.engine
    var s = ServerCallStats(); var seen = Set<String>()
    for c in channels {
        let groups: [[VoiceMemberFfi]] = c.kind == "voice" ? [e.voiceMembers(channelId: c.channelId)] : e.huddleCalls(huddleId: c.channelId).map(\.members)
        for g in groups where !g.isEmpty {
            s.calls += 1
            for m in g where !seen.contains(m.userId) { seen.insert(m.userId); s.people.append((m.userId, m.name ?? "Someone")) }
        }
    }
    return s
}

struct CallsAvatarStack: View {
    let people: [(id: String, name: String)]
    var size: CGFloat = 26
    var body: some View {
        HStack(spacing: 4) {
            HStack(spacing: -size / 3) {
                ForEach(Array(people.prefix(4).enumerated()), id: \.offset) { _, p in
                    ClAvatar(id: p.id, name: p.name, size: size).padding(2).background(Circle().fill(Cl.Colors.abyss))
                }
            }
            if people.count > 4 { ClText("+\(people.count - 4)", Cl.Roles.caption, tone: .secondary) }
        }
    }
}

struct ServerCallsSummary: View {
    let channels: [ChannelFfi]
    let onJump: () -> Void
    @Environment(\.dynamicTypeSize) private var dynamicType
    @StateObject private var model = CallPresenceModel()
    var body: some View {
        let _ = model.tick
        let s = serverCallStats(channels)
        if s.calls >= callsSummaryMin {
            let people = s.people.count == 1 ? "1 person" : "\(s.people.count) people"
            Button(action: onJump) {
                HStack(spacing: 10) {
                    Circle().fill(Cl.Colors.speakingRing).frame(width: 8, height: 8)
                    CallsAvatarStack(people: Array(s.people.prefix(dynamicType >= .xLarge ? 2 : 3)), size: 22)
                    // One line always (round 3): the people count, the call count as a chip unless equal.
                    ClText("\(s.people.count) in calls", Cl.Roles.rowTitle, lines: 1)
                    if s.calls != s.people.count {
                        ClText(s.calls == 1 ? "1 call" : "\(s.calls) calls", Cl.Roles.caption, tone: .secondary, lines: 1)
                            .padding(.horizontal, 7).padding(.vertical, 2).background(Cl.Colors.bright.opacity(0.08), in: Capsule())
                    }
                    Spacer(minLength: 0)
                    ClIconView(icon: .chevronDown, size: 16, color: Cl.Colors.muted)
                }
                .padding(.horizontal, 12).frame(minHeight: 52)
                .background(Cl.Colors.ok.opacity(0.06), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.ok.opacity(0.22), lineWidth: 1))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.horizontal, 12).padding(.vertical, 4)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(people) in \(s.calls) calls")
            .accessibilityHint("Double tap to jump to calls")
            .transition(.opacity)
        }
    }
}

/// The masthead of a server without a banner (twin of Android MastheadDots): a handful of slow,
/// low-contrast dots; static under Reduce Motion.
/// DEV ONLY (`CL_DEV_SERVER_OLD=1`): the dots keep running unconditionally, as before perf-d. False in Release.
enum ServerColumnDevOld { static var dots: Bool { DevHooks.env["CL_DEV_SERVER_OLD"] != nil } }
struct MastheadDotsView: View {
    let serverId: String
    @ClReduceMotion private var reduce
    /// perf-d: ambient motion only while the app is active, nothing covers this page (`AmbientActive`: also off under Reduce Motion) and
    /// Servers is a Home pager page that is on screen. Otherwise the TimelineView is PAUSED: zero ticks, zero Canvas redraws (it ran forever
    /// behind the pager, under pushed pages and after the app went inactive).
    @AmbientActive private var ambient
    @Environment(\.clHomePage) private var homePage
    @ObservedObject private var pages = HomePageVisibility.shared
    private var running: Bool { (ServerColumnDevOld.dots || (ambient && (homePage.map { pages.isVisible($0) } ?? true))) }
    /// `serverId.hashValue` is seeded per process; a stable hash keeps one server's dots in the same places on every launch.
    private static func seeds(_ serverId: String) -> [[Double]] {
        var h: UInt64 = 0xcbf29ce484222325
        for b in serverId.utf8 { h = (h ^ UInt64(b)) &* 0x100000001b3 }
        var g = SeededGenerator(seed: h)
        return (0..<18).map { _ in (0..<7).map { _ in Double.random(in: 0...1, using: &g) } }
    }
    @State private var seedsFor: String?
    @State private var seedCache: [[Double]] = []
    var body: some View {
        let seeds = seedsFor == serverId ? seedCache : Self.seeds(serverId)
        // ios-120-all: display rate (was 30 fps); perf-d: paused unless ambient motion is allowed and this page is on screen.
        TimelineView(.animation(minimumInterval: ClFrameRate.ambientInterval(legacy: 1.0 / 30), paused: !running)) { tl in
            let t = reduce ? 0 : tl.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 10_000)
            let lume = Cl.Colors.lume   // read here, on the main thread (the theme's colour), not in the off-main renderer
            // nav-ios: drawn off the main thread (ambient dots: one frame of latency is invisible; same pixels).
            Canvas(rendersAsynchronously: true) { ctx, size in
                DevPerf.mark("masthead.tick")
                for s in seeds {
                    // Round 3 ("too faint"): ~2.5x opacity; one dot in four is big with a soft glow.
                    let big = s[6] < 0.25
                    let sp = 0.6 + s[5], ph = s[4] * 6.28, r = big ? 3.2 + s[2] * 1.6 : 1.4 + s[2] * 1.6, a = 0.28 + s[3] * 0.40
                    var x = s[0] * size.width + sin(t * 0.13 * sp + ph) * 22 + t * 3 * sp
                    x = x.truncatingRemainder(dividingBy: max(size.width, 1))
                    let y = s[1] * size.height + cos(t * 0.11 * sp + ph) * 10
                    let tw = 0.75 + 0.25 * sin(t * 0.5 * sp + ph)
                    if big {
                        for (k, f) in [(3.0, 0.10), (1.9, 0.20)] { let R = r * k; ctx.fill(Path(ellipseIn: CGRect(x: x - R, y: y - R, width: R * 2, height: R * 2)), with: .color(lume.opacity(a * tw * f))) }
                    }
                    ctx.fill(Path(ellipseIn: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2)), with: .color(lume.opacity(min(a * tw, 1))))
                }
            }
        }
        .onAppear { if seedsFor != serverId { seedCache = Self.seeds(serverId); seedsFor = serverId } }
        .allowsHitTesting(false).accessibilityHidden(true)
    }
}

/// Deterministic per-server dot layout.
struct SeededGenerator: RandomNumberGenerator {
    var state: UInt64
    init(seed: UInt64) { state = seed == 0 ? 0x9E3779B97F4A7C15 : seed }
    mutating func next() -> UInt64 { state ^= state << 13; state ^= state >> 7; state ^= state << 17; return state }
}
