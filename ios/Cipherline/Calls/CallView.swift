import Combine
import LiveKit
import SwiftUI

/// The in-call page, desktop look adapted to touch. Mirrors Android `calls/CallScreen.kt`: the call
/// name with the E2EE line, the running timer, connection bars (tap for call stats) and head count
/// on top; a notices strip (reconnecting / listen only / who can't be decrypted); the stage — an
/// adaptive grid, or one focused / pinned / speaking tile with the others in a strip (tap a tile to
/// focus it, tap the stage tile to return, long-press for the tile menu); and the desktop
/// ControlBar console at the bottom — mic · deafen · speaker | camera (· flip) · More | Leave.
/// `canPublishVideo` mirrors the server entitlement for UX only; the LiveKit token enforces it.
struct CallView: View {
    @ObservedObject var call: CallRoom
    let title: String
    let canPublishVideo: Bool
    /// CALL-027: a PAID account whose channel lacks the VIDEO / SCREEN_SHARE bit (desktop ControlBar's "don't have permission" titles).
    var cameraNoPerm = false
    var shareNoPerm = false
    /// Screen-share entitlement + channel bit; defaults to `canPublishVideo` when nil.
    var canShare: Bool? = nil
    /// Desktop ControlBar renders Deafen unconditionally (DM, group and server calls alike).
    var showDeafen = true
    var onMinimize: (() -> Void)? = nil
    /// Server calls: where the roster (deafen / server mute per person) comes from.
    var source: CallManager.Source? = nil
    let onLeave: () -> Void
    @ObservedObject private var calls = CallManager.shared
    @StateObject private var roster = CallRosterModel()
    @State private var toast: String?
    private var paidVideo: Bool { canPublishVideo || cameraNoPerm }
    private var paidShare: Bool { (canShare ?? canPublishVideo) || shareNoPerm }
    private var camBlocked: String? {
        if call.ownMeta.serverMutedVideo { return "Your camera has been disabled by a moderator" }
        return cameraNoPerm ? "You don't have permission to enable video in this channel" : nil
    }
    private var shareBlocked: String? {
        if !paidShare { return nil }
        if call.ownMeta.serverMutedScreenShare { return "Screen sharing has been disabled by a moderator" }
        return shareNoPerm ? "You don't have permission to screen share in this channel" : nil
    }
    @State private var dizzyDeg = 0.0
    /// call-layouts: the Grid | Focus choice + what was tapped (StageLayout decides the rest).
    @StateObject private var choice = StageChoice()
    /// Call chrome (header + console) hides itself while you look at video in Focus / landscape; any tap brings it back.
    @State private var chromeShown = true
    @State private var chromeTouch = 0
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver
    @ClReduceMotion private var reduceMotion
    @State private var focus: String?
    @State private var pinned: String?
    @State private var layout: CallLayout = .grid
    @State private var sheet: CallSheet?
    @State private var canChangeNickname = false
    @Environment(\.scenePhase) private var scenePhase
    @State private var lastSpeaker: String?
    /// The console had no room for Speaker / Flip: they are in More.
    @State private var consoleTight = false
    @State private var pullDown: CGFloat = 0
    /// U9 "Report call quality…" → Report a problem, category preselected, trigger in_call.
    @State private var reportProblem = false
    @State private var server = ServerContext()
    @State private var fullscreen: FSItem?
    /// What the stage last asked to receive video for (nil = everyone); re-applied after fullscreen.
    @State private var stageVisible: Set<String>?
    /// The screen share you tapped back to the grid (it no longer takes the stage by itself).
    @State private var shareDismissed: String?
    /// Fullscreen: the person whose options sheet is open over the viewer.
    /// ios-round-4: a sheet asked for while a picture is full screen is presented FROM the cover (a sheet on the call page
    /// opened behind it: the ⋮ and audio-route sheets of the fullscreen controls were invisible).
    @State private var fsSheet: CallSheet?
    @State private var watchedBefore = Set<String>()

    private struct FSItem: Identifiable { let id: String }

    private enum CallSheet: Identifiable {
        case tile(String), more, stats, people, route, moderate(VoiceMemberFfi), report(String, String), nickname, cameraQuality, callOptions
        var id: String {
            switch self {
            case .cameraQuality: return "camq"
            case .callOptions: return "callopts"
            case let .tile(id): return "tile-\(id)"
            case .more: return "more"
            case .stats: return "stats"
            case .people: return "people"
            case .route: return "route"
            case let .moderate(m): return "mod-\(m.userId)"
            case let .report(uid, _): return "report-\(uid)"
            case .nickname: return "nickname"
            }
        }
    }

    private var remotes: [CallRoom.Tile] { call.tiles.filter { !$0.isLocal } }
    private var failing: Bool { remotes.contains { $0.e2ee == .failed } }
    // usability2 #6 (desktop CallEncryptionIndicator 'connected'): the call is end-to-end encrypted
    // once THIS device holds the room key — you are only ever in the call with one. Waiting for every
    // remote's first decrypted frame kept a big call (quiet, muted people send nothing) on
    // "Securing call…" for good. Only a remote whose frames fail to decrypt changes the line.
    private var secured: Bool { !remotes.isEmpty && call.hasKey && !failing }
    private var status: String {
        switch call.phaseShown {   // conn-stability: the "Reconnecting…" label waits out a blip
        case .connecting: return "Connecting…"
        case .reconnecting: return "Reconnecting…"
        default:
            if remotes.isEmpty { if let source, !{ if case .dm = source { return true }; return false }() { return "Waiting for others to join…" }; return "Calling…" }
            return failing ? "Not everyone is encrypted" : secured ? "Encrypted" : "Securing call…"
        }
    }
    private var stageId: String? { pinned ?? focus }

    /// call-audio: with a headset / Bluetooth around, the speaker control opens the route sheet;
    /// with only earpiece + loudspeaker a tap simply toggles the loudspeaker.
    private func routeOrToggle() {
        if callExternalRouteAvailable() { show(.route) } else { call.toggleSpeaker() }
    }
    private var fsSources: [CallRoom.Tile] { remotes.filter { $0.video != nil }.sorted { $0.isShare && !$1.isShare } + call.tiles.filter { $0.isLocal && $0.video != nil && !$0.isShare } }

    private func setStageVisible(_ s: Set<String>?) {
        stageVisible = s
        if fullscreen == nil { call.setVisibleVideo(s) }
    }

    var body: some View {
        GeometryReader { geo in
            let landscape = geo.size.width > geo.size.height
            let videoStage = choice.plan.map { $0.mode != .roster } ?? false
            // Only the landscape header hides (Android twin: hiding the console moved the filmstrip under the finger).
            let autoHide = !voiceOver && landscape && videoStage
            let show = chromeShown || !autoHide
            HStack(spacing: 0) {
            VStack(spacing: 0) {
                // calls-3 (#1): the swipe-down to minimise belongs to the WHOLE page now (see the simultaneousGesture below) — it was
                // the header only, which a thumb in the middle of the screen never reaches.
                if show { header(landscape: landscape).transition(reduceMotion ? .identity : .opacity) }
                CallNotices(reconnecting: call.phaseShown == .reconnecting, listenOnly: calls.listenOnly,
                            undecryptable: remotes.filter { $0.e2ee == .failed }.map(\.name),
                            speakDenied: server.speakDenied.hasSuffix(".") ? String(server.speakDenied.dropLast()) : server.speakDenied)
                // ios-call-pass: landscape keeps Android's 4 pt side margin (12 pt cost the stage width it needs there).
                stage(landscape: landscape).padding(.horizontal, landscape ? 4 : 12).padding(.vertical, 4)
                ScreenShareChip(room: call) // calls-os hook: "You're sharing your screen · Stop"
                if !landscape { console(landscape: false).padding(.horizontal, 12).padding(.vertical, 12) }
            }
            if landscape { console(landscape: true, rail: true).padding(.vertical, 8).padding(.trailing, 8) }
            }
            .task(id: "\(autoHide)-\(chromeShown)-\(chromeTouch)") {
                if !autoHide { chromeShown = true; return }
                if chromeShown { try? await Task.sleep(nanoseconds: 6_000_000_000); if !Task.isCancelled { withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { chromeShown = false } } }
            }
        }
        .offset(y: pullDown)
        // calls-3 (#1, Android CallGestures.kt twin): a mostly-vertical DOWNWARD drag anywhere on the page follows the finger; past
        // 96 pt, or a flick, it minimises. ios-round-4: a UIKit recognizer (PullToMinimize.swift) — a SwiftUI gesture here never saw a
        // drag that started on the video stage (its paging TabView takes the touch first), so only the header worked.
        .background(PullToMinimizeInstaller(
            onPull: onMinimize == nil ? nil : { y in pullDown = y },
            onRelease: { commit in
                if commit, pullDown > 0, let m = onMinimize { m() }
                withAnimation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.85)) { pullDown = 0 }
            }))
        .background(ClDark.Colors.abyss.ignoresSafeArea())
        // calls-3 (#6): no avatar decoration rings anywhere in a call (kept everywhere else in the app).
        .environment(\.avatarDecorations, false)
        // Picture-in-Picture's source view. WHO it shows is decided for the whole call (CallManager.updatePip, PipSelector).
        .background(CallPipAnchor())
        .onChange(of: scenePhase) { phase in
            if phase == .active { CallManager.shared.checkStaleOnResume() }
            // App in the background (not PiP): no remote video; audio continues (call-layouts).
            call.setBackground(phase == .background)
        }
        // Minimised to the pill: B2 grace (20 s at the low layer, then off) — coming back shows the pictures at once.
        .onDisappear { call.leavePage(); CallManager.shared.callPageVisible = false }
        .onAppear { call.returnToPage(); CallManager.shared.callPageVisible = true; CallPip.shared.stopIfOpen() }
        .onAppear { roster.source = source; server = ServerContext.build(source) }
        .task(id: server.ids?.serverId) {
            guard let sid = server.ids?.serverId else { return }
            canChangeNickname = (try? await Core.shared.engine.srvAccessRefresh(serverId: sid))?.canChangeOwnNickname ?? false
        }
        .onChange(of: source) { s in roster.source = s; server = ServerContext.build(s) }
        .onChange(of: call.watching) { now in
            // Watching a share puts it on the stage (Auto focus); the newest watch leads.
            if let added = now.subtracting(watchedBefore).first { choice.lastWatched = added; choice.focusKey = nil; if choice.userMode == .grid { choice.userMode = .auto } }
            watchedBefore = now
        }
        .onChange(of: call.tiles.map(\.id)) { ids in
            if let f = focus, !ids.contains(f) { focus = nil }
            if let p = pinned, !ids.contains(p) { pinned = nil }
        }
        // Speaker view follows whoever spoke last (sticky: silence keeps the last speaker up).
        .onChange(of: remotes.first(where: \.speaking)?.id) { id in if let id { lastSpeaker = id } }
        .overlay(alignment: .top) {
            if let t = toast {
                ClText(t, Cl.Roles.caption, align: .center).padding(10).background(ClDark.Colors.raise, in: RoundedRectangle(cornerRadius: 10)).padding(.top, 60).padding(.horizontal, 24)
                    .task { try? await Task.sleep(nanoseconds: 3_000_000_000); toast = nil }
            }
        }
        .sheet(item: $sheet) { s in ClPopupHost { sheetContent(s) }.clIslandPresentation() }   // call-popups-dark: every call sheet is a dark island
        .fullScreenCover(isPresented: $reportProblem) { ReportProblemView(onClose: { reportProblem = false }, trigger: "in_call", initialCategory: call.screenOn ? "screen_share" : "call_audio").background(Cl.Colors.abyss.ignoresSafeArea()).clLeaveIsland() }   // call-popups-dark: the app's own Report page (also in Settings) follows the theme
        .fullScreenCover(item: $fullscreen) { f in
            FullscreenViewer(call: call, sources: fsSources, startId: f.id, extras: extras,
                             onCurrent: { id in if fullscreen?.id != id { fullscreen = FSItem(id: id) } },
                             onOptions: { show(.tile($0.id)) },
                             // calls-3 (#7): the call's own controls on the fullscreen picture (bottom; a rail in landscape).
                             controlsBar: { vertical in AnyView(console(landscape: vertical, rail: vertical).frame(width: vertical ? 64 : nil, height: vertical ? nil : 72)) }) { fullscreen = nil }
                // ios-calls-3 #1 (owner 2026-11-21): swipe down on a full-screen picture leaves FULL SCREEN only (back to the call
                // page); minimising is the call page's own pull (PullToMinimizeInstaller). Reverses ios-call-2 #1's onSwipeDown.
                // The tile menu over the viewer (a sheet on the call page can't show above its cover).
                .sheet(item: $fsSheet) { s in ClPopupHost { sheetContent(s) }.clIslandPresentation() }
                .clIslandPresentation()   // call-popups-dark: the full-screen viewer (and the keyboard / sheets over it) stay dark
        }
        // Minimised / left with a video full screen: close it with the page (an orphaned cover traps the user).
        .onDisappear { fullscreen = nil }
        .onChange(of: fullscreen?.id) { id in
            // Only the one on screen and its swipe neighbours receive video.
            // call-layouts: the shown item HIGH, its swipe neighbours LOW, the rest off; back to the stage's plan on close.
            func k(_ t: CallRoom.Tile) -> String { StageLayout.key(t.id, t.isShare ? .share : .camera) }
            choice.holdsPlan = id != nil
            if let id {
                let src = fsSources
                let i = src.firstIndex { $0.id == id } ?? 0
                let near = Set(src[max(0, i - 1) ..< min(src.count, i + 2)].map(k))
                let cur = src.indices.contains(i) ? k(src[i]) : id
                call.setVideoPlan(StageLayout.quality(choice.plan ?? StageLayout.plan([]), fullscreen: cur, neighbours: near.subtracting([cur])))
            } else { call.setVideoPlan(choice.wants) } // back to what the stage asked for (it does not republish an unchanged plan)
        }
        .onChange(of: call.tiles.map { "\($0.id):\($0.video != nil)" }) { _ in
            if let f = fullscreen, !call.tiles.contains(where: { $0.id == f.id && $0.video != nil }) { fullscreen = nil }
        }
    }

    // MARK: header

    private func header(landscape: Bool) -> some View {
        let myQ = call.tiles.first { $0.isLocal }?.quality ?? .unknown
        return HStack(spacing: 4) {
            if let onMinimize { ClIconButton(icon: .chevronDown, label: "Minimize call", action: onMinimize) }
            // ios-call-pass (Android twin): the connection bars ride the status line and the title block opens the call stats — their
            // own 44 pt button left "Encry…" and a cut timer on a 375 pt phone once the Grid | Focus switch joined the header.
            Button { show(.stats) } label: {
                VStack(alignment: .leading, spacing: 2) {
                    ClText(title, Cl.Roles.topBarTitle, lines: 1)
                    HStack(spacing: 4) {
                        SignalBars(q: myQ, size: 12).padding(.trailing, 2)
                        // Desktop shows the padlock only for a key this device really holds; never a
                        // padlock while someone is in the clear.
                        if failing { ClIconView(icon: .shieldAlert, size: 11, color: ClDark.Colors.danger) }
                        else if secured || (remotes.isEmpty && call.phase == .connected) {
                            ClIconView(icon: .lock, size: 11, color: secured ? ClDark.Colors.lume : ClDark.Colors.faint)
                        }
                        ClText(status, Cl.Roles.rowSub, color: failing ? ClDark.Colors.danger : secured ? ClDark.Colors.lume : ClDark.Colors.faint, lines: 1)
                            .layoutPriority(1)
                        if let at = call.connectedAtMs { CallTimerText(sinceMs: at, prefix: "  ·  ").fixedSize() }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(title). \(status). Connection \(qualityLabel(myQ)). Call stats")
            .accessibilityAddTraits(.isButton)
            // Grid | Focus on the call page itself whenever there is video to arrange (it was buried in More).
            if let plan = choice.plan, plan.mode != .roster, plan.items.count + plan.audio.count >= 2 {
                LayoutSwitchView(mode: plan.mode,
                                 onGrid: { choice.userMode = .grid; choice.focusKey = nil; pinned = nil; chromeTouch += 1 },
                                 onFocus: { choice.userMode = .focus; chromeTouch += 1 })
            }
            Button { show(.people) } label: {
                HStack(spacing: 5) {
                    ClIconView(icon: .users, size: 13, color: ClDark.Colors.muted)
                    ClText("\(call.tiles.count)", CallLook.timer, color: ClDark.Colors.muted)
                }
                .padding(.horizontal, 10).padding(.vertical, 5).frame(minHeight: 32)
                .background(Color.white.opacity(0.06), in: Capsule())
                .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(call.tiles.count) in call. Show everyone")
        }
        .padding(.leading, onMinimize == nil ? 16 : 4).padding(.trailing, 12).padding(.top, landscape ? 0 : 6).padding(.bottom, landscape ? 2 : 8)
    }

    // MARK: stage

    private func extras(_ t: CallRoom.Tile) -> TileExtras {
        TileExtras(member: roster.members[t.id], nameColor: server.colors[t.id], pinned: pinned == t.id)
    }

    @ViewBuilder private func stage(landscape: Bool) -> some View {
        // ios-call-2 (owner 2026-11-20): no floating self-view — your camera is a tile like everyone else's (StageLayout).
        let ringing: Bool = { if case .dm = source { return remotes.isEmpty && call.phase == .connected }; return false }()
        ZStack {
            if ringing, case let .dm(cid) = source {
                let callee = Core.shared.engine.conversation(conversationId: cid)
                RingingTile(userId: callee?.otherUserId ?? cid, name: callee?.title ?? title)
                    .onAppear { call.setVideoPlan([:]) }
            } else {
                // call-layouts: Roster (no video) / paged Grid / Focus — StageLayout decides; CallLayouts.swift draws.
                CallStageView(call: call, choice: choice, extras: extras, landscape: landscape, inPip: false,
                              onItemTap: { t, kind in
                                  chromeTouch += 1
                                  if t.isLocal { if t.camera != nil { openFullscreen(t.id) } }
                                  // calls-3 #5 (Android twin): someone's picture in the GRID opens full screen in one tap (a 1:1 call is a
                                  // one-item grid where "focus" looked identical, so a tap did nothing). In the Focus strip a tap swaps who is big.
                                  else if choice.plan?.mode == .grid, let src = fsSources.first(where: { $0.id == t.id && $0.isShare == (kind == .share) }) { openFullscreen(src.id) }
                                  else { choice.focusKey = StageLayout.key(t.id, kind); if pinned != nil { pinned = t.id } }
                              },
                              onMenu: { show(.tile($0.id)) },
                              onFullscreen: { t, _ in openFullscreen(t.id) },
                              onPeople: { show(.people) },
                              onChrome: {
                                  // Landscape: show / hide the header. Portrait: tap the focused item to see it full screen.
                                  if landscape { chromeShown.toggle(); chromeTouch += 1 } else if let m = choice.plan?.main, m.kind != .shareGate { openFullscreen(m.id) }
                              })
            }
        }
    }

    // MARK: sheets

    @ViewBuilder private func sheetContent(_ s: CallSheet) -> some View {
        switch s {
        case let .tile(id):
            if let t = call.tiles.first(where: { $0.id == id }) {
                TileMenuSheet(
                    tile: t, focused: choice.plan?.mode == .focus && choice.plan?.main?.id == id, pinned: pinned == id,
                    canModerate: server.canModerate && roster.members[id] != nil,
                    onFocus: {
                        if choice.plan?.mode == .focus && choice.plan?.main?.id == id { choice.focusKey = nil; choice.userMode = .grid; if pinned == id { pinned = nil } }
                        else { choice.focusKey = StageLayout.key(id, t.screen != nil ? .share : .camera) }
                    },
                    // Pin = a focus that stays, whoever talks.
                    onPin: { if pinned == id { pinned = nil; choice.focusKey = nil } else { pinned = id; choice.focusKey = StageLayout.key(id, t.screen != nil ? .share : .camera) } },
                    onHideVideo: { call.setVideoHidden(id: id, hidden: $0) },
                    onProfile: { onMinimize?(); ProfileNav.shared.open(t.isLocal ? Core.shared.me : id) },
                    onModerate: { if let m = roster.members[id] { present(.moderate(m)) } },
                    onWatch: { call.watchShare(id) },
                    onStopWatching: { call.stopWatching(id); if choice.focusKey == StageLayout.key(id, .share) { choice.focusKey = nil } },
                    onReport: { present(.report(id, t.name)) },
                    onFill: { call.setFill(id: id, fill: $0) },
                    onNickname: t.isLocal && canChangeNickname ? { present(.nickname) } : nil,
                    // calls-3 (#9): moderation inline, same gating as the old "Moderation…" entry.
                    moderation: server.ids.flatMap { ids in roster.members[id].map { TileMenuSheet.Moderation(serverId: ids.serverId, member: $0, callId: ids.callId, channelId: ids.channelId) } }
                )
                .presentationDetents([.medium, .large])
            }
        case .nickname:
            if let ids = server.ids { CallNicknameSheet(serverId: ids.serverId) }
        case let .report(uid, uname):
            ReportSheet(userId: uid, username: uname, onDone: { sheet = nil; fsSheet = nil })
        case .more:
            CallMoreSheet(onStats: { present(.stats) }, onRoute: { present(.route) },
                          onCameraQuality: paidVideo ? { present(.cameraQuality) } : nil,
                          onCallOptions: server.ids != nil ? { present(.callOptions) } : nil,
                          onReport: {
                              // A full-screen report page can't open over the fullscreen picture: close the picture first.
                              fullscreen = nil
                              DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { reportProblem = true }
                          })
                .clFitSheet(extra: 30)
        case .cameraQuality:
            CameraQualitySheet(call: call).clFitSheet(extra: 30)
        case .callOptions:
            if let ids = server.ids { InCallOptionsSheet(serverId: ids.serverId, channelId: ids.channelId, callId: ids.callId).clFitSheet(extra: 30) }   // as tall as its rows: the first row no longer sits under the grabber (ios-compile-2)
        case .stats:
            CallStatsSheet(call: call).presentationDetents([.medium, .large])
        case .people:
            ParticipantListSheet(tiles: call.tiles, extras: extras, onPick: { present(.tile($0.id)) }).presentationDetents([.medium, .large])
        case .route:
            AudioRouteSheet(call: call).presentationDetents([.height(300)])
        case let .moderate(m):
            if let ids = server.ids {
                MemberCallSheet(serverId: ids.serverId, member: m, callId: ids.callId, channelId: ids.channelId).presentationDetents([.medium, .large])
            }
        }
    }

    /// A sheet opened from inside another: wait for the first to finish dismissing.
    private func present(_ next: CallSheet) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { show(next) }
    }

    /// calls-3 #5 (iOS): the picture goes full screen AT ONCE — no cover slide-up (the call page under it slid away first and the
    /// picture arrived ~0.4 s after the tap); the new renderer draws from the track's next frame.
    private func openFullscreen(_ id: String) {
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) { fullscreen = FSItem(id: id) }
    }

    /// Presents on the call page, or over the fullscreen picture when one is up.
    private func show(_ next: CallSheet) {
        if fullscreen != nil { fsSheet = next } else { sheet = next }
    }

    // MARK: console

    /// Desktop ControlBar `.cl-console`: one glass capsule, bottom-reachable.
    /// calls-ux-2: in landscape the console is a vertical RAIL on the trailing side (the stage keeps the full height).
    private func console(landscape: Bool, rail: Bool = false) -> some View {
        GeometryReader { geo in
            let geoLen = rail ? geo.size.height : geo.size.width
            // Narrow phones (Android CallScreen): when every control cannot keep a 48 pt target, Speaker
            // and Flip move into More — the console must never clip Leave (seen live: 393 pt, 7 controls).
            // calls-ux-2 L11: mic · audio | camera · share · ⋮ | leave — six, always (flip lives on your own tile).
            let tight = false
            let count: CGFloat = 6
            let size = min(landscape ? 52 : 58, max(40, (geoLen * 0.9 - 44) / (count + 0.8)))
            let roomForLabel = !rail && geo.size.width > size * (count + 2.2) + 60
            let lay = rail ? AnyLayout(VStackLayout(spacing: 6)) : AnyLayout(HStackLayout(spacing: 6))
            lay {
                if CallAudio.pttEnabled && !calls.listenOnly {
                    // Hold-to-talk replaces the mic button (Settings > Voice & Video > Push to talk).
                    PushToTalkButton(micOn: call.micOn).scaleEffect(size / 56).frame(width: size, height: size)
                } else {
                    ConsoleButton(icon: call.micOn ? .mic : .micOff,
                                  label: calls.listenOnly ? server.speakDenied : calls.serverMuted ? "Your microphone has been muted by a moderator" : (call.micOn ? "Mute" : "Unmute"),
                                  tone: call.micOn ? .neutral : .off, size: size, enabled: !calls.listenOnly) {
                        if calls.serverMuted && !call.micOn { toast = "You've been server muted — you can't override this" } else { CallEggs.shared.micToggled(); calls.setMic(!call.micOn) }
                    }
                    .rotationEffect(.degrees(dizzyDeg))
                    .onChange(of: CallEggs.shared.dizzySeq) { _ in
                        // Egg (desktop mute-dizzy): five mic toggles in 2.5 s and the mic spins dizzy (`icodizzy`, 0.8 s).
                        withAnimation(.easeOut(duration: 0.44)) { dizzyDeg = 380 }
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.44) { withAnimation(.easeInOut(duration: 0.16)) { dizzyDeg = 350 } }
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { withAnimation(.easeInOut(duration: 0.2)) { dizzyDeg = 360 } }
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.85) { dizzyDeg = 0 }
                    }
                }
                // calls-ux-2 L5/L11: ONE audio button — tap = deafen (server calls; a DM toggles the speaker),
                // long-press = the output picker; the badge shows the current route.
                ConsoleButton(icon: calls.deafened ? .headphonesOff : (call.speaker ? .speaker : .headphones),
                              label: showDeafen ? (calls.serverDeafened ? "You've been server deafened — you can't override this" : (calls.deafened ? "Undeafen" : "Deafen")) : (call.speaker ? "Speaker on" : "Speaker off"),
                              tone: calls.deafened ? .off : .neutral, size: size,
                              onLongPress: { show(.route) },
                              badge: calls.deafened ? nil : (call.speaker ? .speaker : .headphones)) {
                    if !showDeafen { routeOrToggle() }
                    else if calls.serverDeafened { toast = "You've been server deafened — you can't override this" } else { calls.setDeafened(!calls.deafened) }
                }
                ConsoleSep(controlSize: size, vertical: rail)
                ConsoleButton(icon: call.cameraOn ? .video : .videoOff,
                              label: !paidVideo ? callVideoLockedCopy(screen: false) : (camBlocked ?? (call.cameraOn ? "Turn camera off" : "Turn camera on")),
                              tone: call.cameraOn ? .live : .neutral, size: size) {
                    // Desktop precedence: plan upsell > moderator-disabled > no channel permission; say why instead of failing silently.
                    if !paidVideo { Billing.shared.promptUpgrade("video") }
                    else if let b = camBlocked, !call.cameraOn { toast = b }
                    else { calls.setCamera(!call.cameraOn) }
                }
                ScreenShareButton(room: call, canShare: paidShare, size: size, blocked: shareBlocked, onBlocked: { toast = $0 }) // calls-os hook: share your screen
                ConsoleButton(icon: .moreVertical, label: "More options", tone: .neutral, size: size) { show(.more) }
                ConsoleSep(controlSize: size, wide: true, vertical: rail)
                ConsoleButton(icon: .phoneHangUp, label: "Leave Call", tone: .danger, size: size, title: roomForLabel ? "Leave" : nil) { onLeave() }
            }
            .padding(6)
            .background(Color.white.opacity(0.05), in: Capsule())
            .overlay(Capsule().strokeBorder(Color.white.opacity(0.10), lineWidth: 1))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onAppear { consoleTight = tight }
            .onChange(of: tight) { consoleTight = $0 }
        }
        .frame(width: rail ? 70 : nil, height: rail ? nil : 70)
    }
}

/// Server-call context for the page: role colours, moderation rights, SPEAK copy.
private struct ServerContext {
    var colors: [String: Color] = [:]
    var canModerate = false
    var speakDenied = "You don't have permission to speak in this channel"
    var ids: (serverId: String, callId: String?, channelId: String)?

    static func build(_ source: CallManager.Source?) -> ServerContext {
        var sid: String?, callId: String?, channelId: String?
        switch source {
        case let .huddle(s, h, c): sid = s; callId = c; channelId = h
        case let .voice(s, ch, _): sid = s; channelId = ch
        default: break
        }
        guard let sid, let channelId else { return ServerContext() }
        let e = Core.shared.engine
        let info = e.callsChannelInfo(serverId: sid, channelId: channelId)
        var c = ServerContext()
        for (uid, hex) in e.memberRoleColors(serverId: sid) { if let col = Color(hex: hex) { c.colors[uid] = col } }
        c.canModerate = info?.canModerateMedia == true || info?.canManageMembers == true
        if let m = info?.speakDeniedMessage, !m.isEmpty { c.speakDenied = m }
        c.ids = (sid, callId, channelId)
        return c
    }
}

/// Per-person server-call state (deafened, server mute…) keyed by user id; empty for DMs.
@MainActor
final class CallRosterModel: ObservableObject {
    @Published private(set) var members: [String: VoiceMemberFfi] = [:]
    var source: CallManager.Source? { didSet { reload() } }
    private var bag = Set<AnyCancellable>()
    init() {
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in
            switch e { case .voiceStateChanged, .callMediaState: self?.reload(); default: break }
        }.store(in: &bag)
    }
    private func reload() {
        let e = Core.shared.engine
        let list: [VoiceMemberFfi]
        switch source {
        case let .huddle(_, hid, cid): list = e.huddleCalls(huddleId: hid).first { $0.callId == cid }?.members ?? []
        case let .voice(_, ch, _): list = e.voiceMembers(channelId: ch)
        default: list = []
        }
        members = Dictionary(list.map { ($0.userId, $0) }, uniquingKeysWith: { a, _ in a })
    }
}
