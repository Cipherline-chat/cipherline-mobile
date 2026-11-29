import SwiftUI

// The Servers space, as the mobile app laid it out (see Android ServersScreen.kt; cipherline-mobile
// `space/RailColumn.tsx` + `ServerColumn.tsx`): a 66 pt server rail on the left — the swaying mark,
// a sunken track of 46 pt tiles with ONE lume selection tile that springs between them, unread
// badges, a "+" to join — and the selected server's column: the name (Fredoka 600 21) over its
// channel list (desktop ServerChannelList.tsx: collapsible categories, #/emoji rows, badges).

private func initials(_ name: String) -> String {
    let parts = name.split(whereSeparator: { " -_".contains($0) }).prefix(2)
    let s = parts.compactMap { $0.first.map { String($0).uppercased() } }.joined()
    return s.isEmpty ? "?" : s
}

private let railWidth: CGFloat = 66, tile: CGFloat = 46, tileGap: CGFloat = 6, trackPad: CGFloat = 6
let lastServerKey = "servers.last_selected"
private let serverNameRole = Cl.TypeRole(postScriptName: "Fredoka-SemiBold", size: 21, lineHeight: 26, tracking: -0.3)
private let categoryRole = Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 11, lineHeight: 14, tracking: 0.99)

struct ServersView: View {
    let subtitle: String?
    let bottom: CGFloat
    let onOpenChannel: (ServerFfi, ChannelFfi) -> Void
    var onSettings: () -> Void = {}
    @ObservedObject private var core = Core.shared
    // perf wiring: first frame from the launch prefetch (no core call on main); `.task` re-reads on a worker. A miss shows the loading line
    // for the few ms that read takes.
    @State private var servers: [ServerFfi]? = HomePrefetch.shared.serversIfReady()?.servers
    @State private var failed = false
    @State private var selectedId: String? = HomePrefetch.shared.serversIfReady()?.selected
    @State private var joining = false
    @State private var creating = false
    @State private var plusMenu = false
    @State private var menuFor: ServerFfi?
    /// ui-3 #4: the title bar's Server Options button opens JUST Server Options (not the rail's long-press menu).
    @State private var optionsFor: ServerFfi?
    @State private var folderFor: String?
    @State private var rail: [RailItemFfi] = HomePrefetch.shared.serversIfReady()?.rail ?? []
    @State private var removedNote: String?
    @State private var membersFor: ServerFfi?
    /// The open server's header height (below the safe-area top): the banner's height.
    @Environment(\.verticalSizeClass) private var vSize

    var body: some View {
        let list = servers ?? []
        let selected = list.first { $0.serverId == selectedId } ?? list.first
        // rail-banner (owner 2026-11-16; twin of Android ServersScreen): the banner spans the WHOLE
        // width — over the rail too, where it fades into the rail — and fills the header behind the name.
        let banner = selected.flatMap { $0.bannerAttachment != nil ? $0 : nil }
        let m = Masthead.of(compact: vSize == .compact)
        // The rail's fade IS the header's (same start, end, curve, colour); its first tile sits level
        // with the title row (the header's bottom 48 pt) and emerges from under it.
        // The header's height is its minHeight (Masthead); the PreferenceKey measuring it never delivered on iOS 27.
        let hh = m.height
        let railTop = selected != nil ? RailTop(solid: hh * Masthead.rampStart, fade: hh * (1 - Masthead.rampStart), listTop: max(hh * Masthead.rampStart + 8, hh - 49) - 6, banner: true)
            : RailTop(solid: 0, fade: 8, listTop: 4, banner: false)
        ZStack(alignment: .top) {
        // The banner / dots layer runs from the top of the SCREEN to the header's bottom: GeometryReader reads the
        // status-bar inset natively (UIApplication.windows.safeAreaInsets inside body left AttributeGraph cycles
        // that froze this page's updates on the iOS 27 simulator).
        GeometryReader { g in
            Group {
                if let b = banner {
                    MastheadBannerView(server: b)
                } else if let s = selected {
                    // Owner 2026-11-16: no banner → softly drifting dots where the banner would be.
                    MastheadDotsView(serverId: s.serverId)
                }
            }
            .frame(width: g.size.width, height: hh + g.safeAreaInsets.top, alignment: .top)
            // Its bottom edge always ends in the page colour (landscape left a pale line under the header).
            // ui-4: eased like the masthead fade (a linear 14 pt ramp started with a step of its own: a second line).
            .overlay(alignment: .bottom) { LinearGradient(stops: Masthead.easedStops(Cl.Colors.abyss), startPoint: .top, endPoint: .bottom).frame(height: 14) }
            .clipped()
            .offset(y: -g.safeAreaInsets.top)
        }
        .ignoresSafeArea(edges: .horizontal)
        .allowsHitTesting(false)
        HStack(spacing: 0) {
            ServerRailPane(servers: list, items: rail, selectedId: selected?.serverId, bottom: bottom, top: railTop, onSelect: select, onPlus: { plusMenu = true }, onMenu: { menuFor = $0 }, onFolder: { folderFor = $0 },
                           onChanged: { rail = (try? core.engine.railLayout()) ?? rail }, onMenuCancel: { menuFor = nil; folderFor = nil })
            Group {
                if let s = selected {
                    ServerColumn(server: s, bottom: bottom, onSettings: onSettings, onOpenServer: select, onOpenChannel: { onOpenChannel(s, $0) }, onMenu: { optionsFor = s }).id(s.serverId)
                } else {
                    VStack(alignment: .leading, spacing: 0) {
                        HStack { ClText("Servers", serverNameRole); Spacer() }
                            .padding(.leading, 14).padding(.trailing, 8).padding(.top, 12).padding(.bottom, 6)
                        if servers == nil && failed { ClEmptyState(title: "Couldn't load your servers", body_: "We can't reach the server right now. We'll keep trying.") { EmptyView() } }
                        else if servers == nil { ClText("Loading your servers…", Cl.Roles.caption, tone: .tertiary).padding(20) }
                        // usertest3: the empty state offers both actions itself (Android twin).
                        else { ClEmptyState(title: "No servers yet", body_: "Join one with an invite link, or create your own.") {
                            VStack(spacing: 8) {
                                ClButton("Create a server", fullWidth: true) { creating = true }
                                ClButton("Join with an invite", variant: .ghost, fullWidth: true) { joining = true }
                            }.frame(maxWidth: 280)
                        } }
                        Spacer()
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
        }
        .environment(\.currentServerId, selected?.serverId)
        .task {
            // perf-d: warm every server's first read (selected first) off the main thread before the user ever swipes to Servers.
            #if DEBUG
            devServerHooks()
            #endif
            if servers == nil {
                // No prefetch yet (first-ever frame): read the three on a worker, not in an initializer.
                let engine = core.engine
                let snap = await engineIO { ServersSnapshot(servers: engine.servers(), rail: engine.railLayout(), selected: engine.setting(key: lastServerKey)) }
                if servers == nil { servers = snap.servers; rail = snap.rail; if selectedId == nil { selectedId = snap.selected } }
            }
            let ids = (servers ?? []).map(\.serverId), sel = selectedId ?? ids.first
            Task { await ServerOpenMemo.prefetch(ids, selected: sel) }
            do { let l = try await core.engine.refreshServers(); servers = l; failed = false; let eng = core.engine; rail = await engineIO { eng.railLayout() } } catch { failed = servers == nil }
            // What the server says is unread (and our own mention count), once at start.
            try? await core.engine.syncUnreadChannels()
        }
        .onReceive(ChatNav.shared.$selectServer) { id in
            guard let id else { return }
            select(id); ChatNav.shared.selectServer = nil   // notif-back: a channel opened from outside selects its server underneath
        }
        .onReceive(core.events) { e in
            switch e {
            case .serversChanged, .conversationsChanged:
                let engine = core.engine
                Task { let snap = await engineIO { ServersSnapshot(servers: engine.servers(), rail: engine.railLayout(), selected: nil) }; servers = snap.servers; rail = snap.rail }
            // Kicked / banned / deleted (desktop `server:removed` toast); the core already cleaned up.
            case let .serverRemoved(serverId, serverName, reason):
                let n = serverName.isEmpty ? "a server" : serverName
                removedNote = reason == "ban" ? "You were banned from \(n)" : reason == "deleted" ? "\(serverName.isEmpty ? "A server" : serverName) was deleted" : "You were removed from \(n)"
                if selectedId == serverId { selectedId = nil }
            default: break
            }
        }
        .alert(removedNote ?? "", isPresented: Binding(get: { removedNote != nil }, set: { if !$0 { removedNote = nil } })) { Button("OK", role: .cancel) {} }
        .sheet(item: $optionsFor) { s in ClPopupHost { ServerOptionsSheet(server: s) { optionsFor = nil; if selectedId == s.serverId { selectedId = nil } }.presentationDetents([.medium, .large]) } }
        .sheet(item: $menuFor) { s in ClPopupHost { ServerMenuSheet(server: s, rail: rail, onLeft: { if selectedId == s.serverId { selectedId = nil } }, onMembers: { membersFor = s }).presentationDetents([.medium, .large]) } }
        .sheet(isPresented: Binding(get: { folderFor != nil && rail.contains { $0.id == folderFor } }, set: { if !$0 { folderFor = nil } })) { ClPopupHost {
            if let f = rail.first(where: { $0.id == folderFor && $0.kind == "folder" }) {
                FolderSheet(folder: f, servers: list, onSelect: { id in folderFor = nil; select(id) }, onMenu: { s in folderFor = nil; menuFor = s }, onClose: { folderFor = nil }).presentationDetents([.medium, .large])
            }
        } }
        .sheet(isPresented: $plusMenu) { ClPopupHost {
            PlusSheet(onJoin: { plusMenu = false; joining = true }, onCreate: { plusMenu = false; creating = true }).clHugSheet()
        } }
        .sheet(isPresented: $creating) { ClPopupHost {
            CreateServerSheet { id in creating = false; if let id, !id.isEmpty { select(id) } }
        } }
        // Full-screen page, pushed at the app root (PageStack.swift ServerPageNav).
        .onChange(of: membersFor?.serverId) { _ in if let s = membersFor { ServerPageNav.shared.members = .init(id: s.serverId, name: s.name); membersFor = nil } }
        .sheet(isPresented: $joining) { ClPopupHost {
            JoinServerSheet(onDone: { id in joining = false; if let id, !id.isEmpty { select(id) } }, onCreate: { joining = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { creating = true } })
        } }
    }
    #if DEBUG
    /// DEV ONLY (perf measurement): `CL_DEV_SEED_SERVER=<channels>` seeds two big servers into the demo database (the core refuses an account
    /// database) and lists them; `<CL_DEV_PERFLOG>.srv` holding a server id then selects it exactly as a rail tap does (`select`).
    private func devServerHooks() {
        guard let n = DevHooks.env["CL_DEV_SEED_SERVER"].flatMap({ UInt32($0) }), DevPerf.path != nil else { return }
        let engine = core.engine
        for id in ["perf-srv-a", "perf-srv-b"] { try? engine.devSeedServer(serverId: id, channels: n) }
        // perf-f: local history in one channel (ids that never clash with the demo thread) and, with `-media`, a server icon.
        try? engine.devSeedChannelRows(channelId: "perf-srv-a-ch-2", rows: 300)
        DevMediaSeed.seedServerIcon(engine, serverId: "perf-srv-a")
        servers = engine.servers()
        let cmd = (DevPerf.path ?? "") + ".srv"
        Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { _ in
            guard let id = (try? String(contentsOfFile: cmd, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty else { return }
            try? FileManager.default.removeItem(atPath: cmd)
            DevPerfOnce.reset(); DevPerf.mark("tap server \(id)"); select(id)
        }
    }
    #endif

    /// perf-d: the tap only changes state; the "last server" write (it shares the sync engine's lock) goes to a serial utility queue.
    private func select(_ id: String) {
        selectedId = id
        #if DEBUG
        if ServerColumn.legacyPath { try? core.engine.setSetting(key: lastServerKey, value: id); return }
        #endif
        ServerOpenMemo.writeSetting(lastServerKey, id)
    }
}

extension ServerFfi: Identifiable { public var id: String { serverId } }

extension Notification.Name {
    /// Server menu → "Create Channel or Category": the open server's column shows its create menu.
    static let serverCreateRequest = Notification.Name("cl.serverCreateRequest")
    /// Server menu → "Organise Channels" (channel-flows' Organise page; was the header "+" menu line).
    static let serverOrganiseRequest = Notification.Name("cl.serverOrganiseRequest")
}

/// Twin of Android `Masthead`: header height under the status bar; over the rail the banner shows
/// for `railSolid` and fades into the rail over `railFade`.
struct Masthead {
    let height: CGFloat, railSolid: CGFloat, railFade: CGFloat
    /// Owner 2026-11-16: a compact strip (60 / 76 / 96; not picked yet — the engine setting
    /// `servers.masthead` is shared with Android, which cycles it on a hold of the server name).
    static let heights: [CGFloat] = [108, 84, 96, 60] // ui-3 #10 (owner 2026-11-17): taller again — 108 default (84 before)
    /// perf-d: the setting is read ONCE per process (it was a main-thread FFI read in every body of Servers, twice). iOS never writes it
    /// (Android cycles it); a value synced from another device shows after the next launch.
    private static let cache = NSLock()
    private static var cached: Int?
    private static func cachedIndex() -> Int {
        cache.lock(); defer { cache.unlock() }
        if let c = cached { return c }
        let i = Int(Core.shared.engine.setting(key: "servers.masthead") ?? "0") ?? 0
        cached = i
        return i
    }
    static func of(compact: Bool) -> Masthead {
        if compact { return Masthead(height: 64, railSolid: 0, railFade: 0) }
        let i = cachedIndex()
        return Masthead(height: heights[min(max(i, 0), heights.count - 1)], railSolid: 0, railFade: 0)
    }
    /// The one masthead fade (header AND rail), twin of Android `mastheadCover`. ui-4 (owner 2026-11-17: "it starts off
    /// too strong — there's a clear line from where it starts"): the ease-out began at full slope (a visible edge);
    /// now SMOOTHERSTEP (6t⁵ − 15t⁴ + 10t³): 0 with zero slope and curvature at the top, 1 the same way at the bottom,
    /// sampled in 17 stops so SwiftUI's linear interpolation between them stays smooth.
    static let rampStart: CGFloat = 0
    static func smoother(_ t: Double) -> Double { let x = min(max(t, 0), 1); return x * x * x * (x * (x * 6 - 15) + 10) }
    static func easedStops(_ color: Color, from a: Double = 0, to b: Double = 1, n: Int = 16) -> [Gradient.Stop] {
        (0...n).map { i in let t = Double(i) / Double(n); return .init(color: color.opacity(a + (b - a) * smoother(t)), location: CGFloat(t)) }
    }
    static var fadeStops: [Gradient.Stop] { easedStops(Cl.Colors.abyss) }
}

/// The open server's banner across the whole width, up under the status bar, with the status-bar
/// scrim. Animated banners animate (ClAnimatedPicture, priority).
private struct MastheadBannerView: View {
    let server: ServerFfi
    @State private var image: UIImage?
    @Environment(\.clPageCovered) private var covered
    private var light: Bool { image.map { BannerTone.topIsLight($0, key: server.bannerAttachment ?? "") } ?? false }
    var body: some View {
        ZStack(alignment: .top) {
            Color.clear.overlay { if let b = image { ClAnimatedPicture(key: server.bannerAttachment, still: b, priority: true, maxPx: ServerImages.bannerPx) } }.clipped()
            // ui-3 #9 (owner: NO scrim under the status bar) — ios-chrome-pass B: a light banner flips the status-bar icons dark
            // (StatusBarTone) instead of being darkened by a 76 pt black gradient, which muddied the top half of the banner's
            // colours on iOS only. The scrim stays only as the fallback when the icons cannot be tinted.
            if light && !StatusBarTone.shared.canTint {
                // ui-4: eased to exactly 0 with zero slope at its foot (the linear 0.55 → 0.28 → 0 ended in a visible edge).
                LinearGradient(stops: Masthead.easedStops(.black, from: 0.55, to: 0), startPoint: .top, endPoint: .bottom)
                    .frame(height: 76).frame(maxWidth: .infinity)
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onAppear { StatusBarTone.shared.lightBanner = light; StatusBarTone.shared.covered = covered }
        .onChange(of: light) { StatusBarTone.shared.lightBanner = $0 }
        .onChange(of: covered) { StatusBarTone.shared.covered = $0 }
        .onDisappear { StatusBarTone.shared.lightBanner = false }
        .task(id: server.bannerAttachment) {
            guard let att = server.bannerAttachment else { image = nil; return }
            image = ServerImages.shared.cached(att)
            if image == nil || AnimatedMedia.needsBytes(att) { image = await ServerImages.shared.load(serverId: server.serverId, att: att, banner: true) }
        }
    }
}

/// The relative luminance of a banner's top strip (what sits under the status bar), cached per attachment.
enum BannerTone {
    private static var cache: [String: Bool] = [:]
    static func topIsLight(_ img: UIImage, key: String) -> Bool {
        if let hit = cache[key] { return hit }
        guard let cg = img.cgImage else { return true }
        // The top 15 % of the picture, averaged down to 8 x 2 pixels.
        let h = max(1, Int(Double(cg.height) * 0.15))
        guard let strip = cg.cropping(to: CGRect(x: 0, y: 0, width: cg.width, height: h)) else { return true }
        var px = [UInt8](repeating: 0, count: 8 * 2 * 4)
        guard let ctx = CGContext(data: &px, width: 8, height: 2, bitsPerComponent: 8, bytesPerRow: 32, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return true }
        ctx.interpolationQuality = .medium
        ctx.draw(strip, in: CGRect(x: 0, y: 0, width: 8, height: 2))
        var sum = 0.0
        for i in stride(from: 0, to: px.count, by: 4) {
            func lin(_ v: UInt8) -> Double { let c = Double(v) / 255; return c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
            sum += 0.2126 * lin(px[i]) + 0.7152 * lin(px[i + 1]) + 0.0722 * lin(px[i + 2])
        }
        // White icons need ~3:1 against the strip: (1.05) / (L + 0.05) >= 3  ->  L <= 0.30.
        let light = sum / 16 > 0.30
        cache[key] = light
        return light
    }
}

/// Desktop's server context menu: Notifications, Mark as Read, Invite People, Server Options, rail
/// order / folders, Copy Server ID, Leave Server (the owner sees "Owner — cannot leave").
private struct ServerMenuSheet: View {
    let server: ServerFfi
    let rail: [RailItemFfi]
    let onLeft: () -> Void
    var onMembers: () -> Void = {}
    @Environment(\.dismiss) private var dismiss
    @State private var mode: String
    @State private var showSettings = false
    @State private var invite = false
    @State private var options = false
    @State private var leave = false
    init(server: ServerFfi, rail: [RailItemFfi], onLeft: @escaping () -> Void, onMembers: @escaping () -> Void = {}) {
        self.server = server; self.rail = rail; self.onLeft = onLeft; self.onMembers = onMembers; _mode = State(initialValue: server.notifMode)
    }

    var body: some View {
        // Raw unread, not the badge: a muted server's badge is hidden and must not disable this.
        let hasCounts = (Core.shared.engine.serverLayout(serverId: server.serverId)?.channels ?? []).contains { $0.kind == "text" && ($0.unread > 0 || $0.mentions > 0) }
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                ClText(server.name, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.leading, 8).padding(.bottom, 4)
                ClText("Notifications", Cl.Roles.caption, tone: .tertiary).padding(.leading, 8).padding(.top, 4)
                level("all", "All Messages", .bell)
                level("mentions", "@Mentions Only", .bell)
                level("none", "Mute", .bellOff)
                // Desktop: "Mute Server" ▸ durations, or "Unmute Server" + "Muted until 3:45 PM" (buildMuteItems).
                MuteRowsView(id: server.serverId, noun: "Server") { icon, label, enabled in
                    HStack(spacing: 14) {
                        ClIconView(icon: icon, size: 20, color: enabled ? Cl.Colors.muted : Cl.Colors.faint)
                        ClText(label, Cl.Roles.actionItem, tone: enabled ? .body : .tertiary)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 8).frame(minHeight: Cl.Geometry.ActionItem.minHeight).contentShape(Rectangle())
                }
                row(.check, "Mark as Read", enabled: hasCounts) { Core.shared.engine.markServerRead(serverId: server.serverId); dismiss() }
                let access = Core.shared.engine.srvAccess(serverId: server.serverId)
                let admin = Core.shared.engine.serverSettingsAccess(serverId: server.serverId)
                // Desktop's rail context-menu order from here on (ServerMenuExtras); Leave last.
                ServerMenuExtras(server: server, rail: rail, canInvite: access.canCreateInvite, canOpenSettings: admin.canOpen, canManageChannels: admin.canManageChannels,
                                 onInvite: { invite = true }, onOptions: { options = true }, onLeave: { leave = true }, onDismiss: { dismiss() },
                                 onSettings: { showSettings = true }, onMembers: { dismiss(); onMembers() }, onOwner: { options = true })
            }
            .padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onChange(of: showSettings) { on in if on { showSettings = false; ServerPageNav.shared.settings = server; dismiss() } }
        .sheet(isPresented: $invite) { ClPopupHost { InvitePeopleSheet(server: server).presentationDetents([.fraction(0.62), .large]) } }   // ui-3 #5
        .sheet(isPresented: $options) { ClPopupHost { ServerOptionsSheet(server: server) { options = false; onLeft(); dismiss() }.presentationDetents([.large]) } }
        .sheet(isPresented: $leave) { ClPopupHost { LeaveServerSheet(server: server) { left in leave = false; if left { onLeft(); dismiss() } }.clHugSheet() } }
    }

    private func level(_ id: String, _ label: String, _ icon: ClIcon) -> some View {
        row(icon, label, checked: mode == id, keepOpen: true) { mode = id; try? Core.shared.engine.setServerNotifMode(serverId: server.serverId, mode: id) }
    }

    private func row(_ icon: ClIcon, _ label: String, checked: Bool = false, enabled: Bool = true, keepOpen: Bool = false, _ f: @escaping () -> Void) -> some View {
        HStack(spacing: 14) {
            ClIconView(icon: icon, size: 20, color: enabled ? Cl.Colors.muted : Cl.Colors.faint)
            ClText(label, Cl.Roles.actionItem, tone: enabled ? .body : .tertiary)
            Spacer(minLength: 0)
            if checked { ClIconView(icon: .check, size: 18, color: Cl.Colors.lume) }
        }
        .padding(.horizontal, 8).frame(minHeight: Cl.Geometry.ActionItem.minHeight).contentShape(Rectangle())
        .onTapGesture { if enabled { f() } }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(checked ? [.isButton, .isSelected] : .isButton)
    }
}

private struct ServerColumn: View {
    let server: ServerFfi
    let bottom: CGFloat
    let onSettings: () -> Void
    var onOpenServer: (String) -> Void = { _ in }
    let onOpenChannel: (ChannelFfi) -> Void
    var onMenu: () -> Void = {}
    /// perf-d: the first body already holds the channel list when the core's one-call read (`serverOpen`) is memoised (prefetched at launch
    /// and on every earlier open of this server); a miss starts empty and `.task` reads it off the main thread. No FFI call on main here.
    init(server: ServerFfi, bottom: CGFloat, onSettings: @escaping () -> Void, onOpenServer: @escaping (String) -> Void = { _ in },
         onOpenChannel: @escaping (ChannelFfi) -> Void, onMenu: @escaping () -> Void = {}) {
        self.server = server; self.bottom = bottom; self.onSettings = onSettings; self.onOpenServer = onOpenServer
        self.onOpenChannel = onOpenChannel; self.onMenu = onMenu
        if !Self.legacyPath, let m = ServerOpenMemo.shared.get(server.serverId, engine: Core.shared.engine) {
            let o = m.open
            _layout = State(initialValue: o.layout); _collapsed = State(initialValue: m.collapsed)
            _mutedSets = State(initialValue: MutedSets(o.mute)); _tree = State(initialValue: o.tree)
            _rollups = State(initialValue: Dictionary(o.rollups.map { ($0.categoryId, $0.rollup) }, uniquingKeysWith: { a, _ in a }))
            _unread = State(initialValue: o.unread); _notifNone = State(initialValue: Set(o.notifNone))
            _access = State(initialValue: o.access); _canInvite = State(initialValue: o.canCreateInvite)
            DevPerf.mark("server.seeded")
        }
    }
    /// DEV ONLY (before/after timing, `CL_DEV_SERVER_OLD=1`; always false in Release): the pre-perf-d open — empty first body, then the
    /// main-thread reads of the old `.task` (~8 calls + one per text channel).
    static var legacyPath: Bool { DevHooks.env["CL_DEV_SERVER_OLD"] != nil }
    #if DEBUG
    private func legacyOpenOnMain() {
        DevPerf.time("server.legacy.mainReads") {
            let sid = server.serverId, e = core.engine
            collapsed = Set((e.setting(key: ServerOpenPlan.collapseKey(sid)) ?? "").split(separator: ",").map { $0 == "@calls" ? ServerOpenPlan.callsKey : String($0) })
            layout = e.serverLayout(serverId: sid)
            mutedSets = MutedSets(e.muteView(serverId: sid))
            tree = e.serverChannelTree(serverId: sid); createCache.clear()
            rollups = Dictionary(collapsed.compactMap { id in e.categoryHeaderRollup(serverId: sid, categoryId: id).map { (id, $0) } }, uniquingKeysWith: { a, _ in a })
            unread = e.channelUnreadModel(serverId: sid, collapsed: Array(collapsed))
            notifNone = Set((layout?.channels ?? []).filter { $0.kind == "text" && e.channelNotifOverride(channelId: $0.channelId) == "none" }.map(\.channelId))
            access = e.serverSettingsAccess(serverId: sid)
            canInvite = e.srvAccess(serverId: sid).canCreateInvite
        }
    }
    #endif
    @ObservedObject private var core = Core.shared
    @State private var layout: ServerLayoutFfi?
    @State private var failed = false
    @State private var collapsed: Set<String> = []
    /// Which rows are inside the lazy stack's window. A plain reference box, NOT @State: it changes on every row that scrolls
    /// in or out, and as @State each of those re-evaluated this whole column's body (order, unread map, every row closure).
    /// Only `OffscreenPillsOverlay` observes it.
    @StateObject private var visible = VisibleRowTracker()
    /// Landscape on a phone: a shorter masthead.
    @Environment(\.verticalSizeClass) private var vSize
    @State private var editDirty = false
    @State private var access: SettingsAccessFfi?
    @State private var showSettings = false
    @State private var canInvite = false
    @State private var inviting = false
    @State private var createMenuOpen = false
    @State private var jumpToCalls = 0
    @State private var editChannel: ChannelEditTarget?
    // Sub-categories + dividers (ChannelTree.swift; written blind).
    @State private var tree: ChannelTreeFfi?
    /// nav-ios: the "+" entries, kept until the tree is read again (CreateMenuCache).
    @State private var createCache = CreateMenuCache()
    /// Timed mute: channels / categories of this server that are muted now (core `mute_view`; follows `serversChanged`, so a lapse shows live).
    @State private var mutedSets = MutedSets()
    @State private var rollups: [String: HeaderRollupFfi] = [:]
    @State private var unread: [UnreadEntryFfi] = []
    /// Channels whose own (legacy) level is "none", read ONCE per reload instead of one settings query per row per body pass.
    @State private var notifNone: Set<String> = []
    @State private var editCategory: CategoryEditTarget?
    /// Channel flows (ChannelFlows.swift): the one Organise page for this server.
    @State private var organise = false
    @State private var editDivider: DividerEditTarget?
    @State private var moveKey: MoveKey?
    @State private var callsMoveKey: MoveKey?
    @State private var deleteCallChannel: ChannelFfi?
    @State private var deleteCat: CategoryFfi?
    @State private var deleteDiv: DividerFfi?
    struct MoveKey: Identifiable { let id: String }

    var body: some View {
        let _ = DevPerfOnce.once("server.body(first) tree=\(tree == nil ? "nil" : "set")")
        VStack(alignment: .leading, spacing: 0) {
            // The header. With a banner (rail-banner lane): ServersView draws the banner across the
            // whole width; the name block sits ON its lower part over a legibility ramp (the list's
            // colour, clear for the top 30 %, fully opaque at the bottom edge = the fade into the list).
            let hasBanner = server.bannerAttachment != nil
            // The title bar (owner 2026-11-16; twin of Android): the name (not a dropdown, no chevron, no
            // subtitle), then desktop's Invite People (Create Invite), Server Options (everyone: the
            // server menu) and Manage Server (canOpen). "Create…" moved into the server menu.
            HStack(spacing: 0) {
                // light-server-chrome (owner 2026-11-21: "don't like the shadow behind the server name"): no text shadow. On a
                // banner the name reads off the header's own ramp below (the page colour, ~0.85-1 opaque where the glyphs sit),
                // which is desktop's legibility treatment too (its masthead gradient; its light theme swaps the dark halo for a
                // light one, HC drops it). Twin of Android ServersScreen.
                ClText(server.name, serverNameRole, lines: 1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                // Desktop's header actions (Invite People, Server Options, Manage Server) as ONE family: the same round,
                // themed chip for all three (ServerHeaderAction), Invite the one tinted primary. No black discs on a banner.
                HStack(spacing: 0) {
                    if canInvite { ServerHeaderAction(icon: .addFriend, label: "Invite People", primary: true) { inviting = true } }
                    ServerHeaderAction(icon: .sliders, label: "Server Options", action: onMenu)
                    if access?.canOpen == true { ServerHeaderAction(icon: .settings, label: "Manage Server") { showSettings = true } }
                }
            }
            .padding(.leading, 14).padding(.trailing, 4).padding(.bottom, hasBanner ? 2 : 0)
            .frame(minHeight: Masthead.of(compact: vSize == .compact).height, alignment: .bottom)
            .background {
                Group {
                    // The list's own surface (abyss), so header and list read as ONE colour (it ended in deep: a band).
                    GeometryReader { g in
                        VStack(spacing: 0) {
                            Color.clear.frame(height: g.size.height * Masthead.rampStart)
                            LinearGradient(stops: Masthead.fadeStops, startPoint: .top, endPoint: .bottom)
                        }
                    }
                }
            }
            ServerStorageBannerView(serverId: server.serverId)
            if let tr = tree { ServerCallsSummary(channels: tr.calls) { jumpToCalls += 1 } }
            if layout != nil, let tr = tree {
                let order = Self.order(tr, collapsed)
                let subIds = Set(tr.categories.flatMap { $0.items.compactMap { $0.sub?.category.categoryId } })
                let entries = unread.map { e -> UnreadEntry in
                    let id = String(e.key.dropFirst(4))
                    return UnreadEntry(key: e.key.hasPrefix("cat:") && subIds.contains(id) ? "sub:" + id : e.key, kind: Int(e.kind), mentions: Int(e.mentions), expandCat: e.expand)
                }
                ScrollViewReader { proxy in
                    ZStack {
                        // The live-calls summary's jump (ServerCallsSummary above the list).
                        Color.clear.frame(width: 0, height: 0)
                            .onChange(of: jumpToCalls) { _ in withAnimation(.easeInOut(duration: 0.35)) { proxy.scrollTo("calls-anchor", anchor: .top) } }
                        ScrollView {
                            LazyVStack(alignment: .leading, spacing: 0) {
                                HappeningNowView(onOpenServer: onOpenServer, openServerId: server.serverId)
                                // The tree (core `server_channel_tree`): top → categories → sub-categories; every
                                // call channel stays in ONE block at the bottom (owner 2026-11-14).
                                ForEach(tr.top, id: \.key) { leaf in ClTracked { tracked(leaf.key) { leafRow(leaf, tr) } }}
                                ForEach(tr.categories, id: \.key) { sec in ClTracked {
                                    let cat = sec.category
                                    tracked(sec.key) { categoryHeader(cat.name, key: cat.categoryId, icon: nil, rollup: rollups[cat.categoryId], addWhere: tr.canManage ? "cat:\(cat.categoryId)" : nil, cat: cat) }
                                        .contextMenu { categoryMenu(serverId: server.serverId, tree: tr, cat: cat, act: treeActs) }
                                    if !collapsed.contains(cat.categoryId) {
                                        ForEach(Array(sec.items.enumerated()), id: \.offset) { _, item in
                                            if let leaf = item.leaf { tracked(leaf.key) { leafRow(leaf, tr) }.transition(.opacity) }
                                            if let sub = item.sub {
                                                let subCollapsed = collapsed.contains(sub.category.categoryId)
                                                tracked(sub.key) {
                                                    SubcategoryHeader(category: sub.category, collapsed: subCollapsed, rollup: rollups[sub.category.categoryId], canManage: tr.canManage,
                                                        onToggle: { toggle(sub.category.categoryId) }, serverId: server.serverId, act: treeActs)
                                                }
                                                .contextMenu { categoryMenu(serverId: server.serverId, tree: tr, cat: sub.category, act: treeActs) }
                                                if !subCollapsed { ForEach(sub.items, id: \.key) { leaf in tracked(leaf.key) { leafRow(leaf, tr).subGuide() }.transition(.opacity) } }
                                            }
                                        }
                                    }
                                }                          }
                                // SRV-019 (desktop ServerChannelList `isEmpty`): no channel and no category anywhere. Written blind.
                                if !tr.top.contains(where: { $0.channel != nil }) && tr.categories.isEmpty && tr.calls.isEmpty {
                                    ClEmptyState(title: "No channels yet", body_: tr.canManage ? "Every channel is end-to-end encrypted. Raise the first one." : "Wait for an admin to add some — they’ll be encrypted like everything else.") {
                                        if tr.canManage { ClButton("Create your first channel", size: .sm, icon: .plus) { editChannel = ChannelEditTarget(channel: nil, categoryId: nil, kind: "text") } }
                                    }
                                }
                                let calls = tr.calls
                                if !tr.callsRows.isEmpty || (tr.canManage && tr.layoutSupported && tr.channelCount > 0) {
                                    let callsCollapsed = collapsed.contains(Self.callsKey)
                                    categoryHeader("Calls", key: Self.callsKey, icon: .volume, rollup: nil, addWhere: tr.canManage ? "calls" : nil).id("calls-anchor")
                                        .contextMenu {
                                            // Managers: the Calls block's Add menu (the same entries as its +).
                                            if tr.canManage { CreateMenuItemsFor(serverId: server.serverId, where_: "calls", act: treeActs) }
                                        }
                                    // Calls categories (ordinary or divider look), Calls channels and Calls dividers, row by row
                                    // (core `callsRows`). Collapsed still shows the channel you are in.
                                    CompactCallsScope(channels: calls) {
                                        ForEach(tr.callsRows.filter { callsRowShown($0, tree: tr, collapsed: collapsed, blockCollapsed: callsCollapsed) }, id: \.key) { r in ClTracked {
                                            if let cat = r.header {
                                                tracked(r.key) {
                                                    // Owner 2026-11-20: "call categories are missing a plus button" — the text category's +.
                                                    HStack(alignment: .bottom, spacing: 0) {
                                                        CallsCategoryHeader(cat: cat, collapsed: collapsed.contains(cat.categoryId)) { toggle(cat.categoryId) }
                                                        if tr.canManage { CreatePlusButton(serverId: server.serverId, where_: "cat:\(cat.categoryId)", name: cat.name, act: treeActs, cache: createCache).padding(.trailing, 6) }
                                                    }
                                                }
                                                    .contextMenu { categoryMenu(serverId: server.serverId, tree: tr, cat: cat, act: treeActs) }
                                            } else if let d = r.divider {
                                                tracked(r.key) { CallsDividerRow(row: r) }
                                                    .contextMenu { if tr.canManage {
                                                        Button { treeActs.editDivider(d) } label: { Label("Edit divider", systemImage: "pencil") }
                                                        Button { callsMoveKey = MoveKey(id: r.key) } label: { Label("Move to…", systemImage: "arrow.up.arrow.down") }
                                                        Button(role: .destructive) { treeActs.deleteDivider(d) } label: { Label("Delete divider", systemImage: "trash") }
                                                    } }
                                            } else if let c = r.channel {
                                                tracked("call-" + c.channelId) { channelRow(c) }.padding(.bottom, 6).transition(.opacity)
                                                    // dividers-roles (owner 2026-11-19): a hold on a server call channel offers editing it.
                                                    .contextMenu { callsChannelMenu(serverId: server.serverId, c: c, canManage: tr.canManage, movable: c.kind == "huddle" && tr.layoutSupported,
                                                        onEdit: { editChannel = ChannelEditTarget(channel: c, categoryId: nil, kind: c.kind) },
                                                        onMove: { callsMoveKey = MoveKey(id: r.key) },
                                                        onDelete: { deleteCallChannel = c }) }
                                            }
                                        }}
                                    }
                                }
                            }
                            // usability2 #5: room for the pills at the end (constant while anything is unread).
                            .padding(.top, 2).padding(.bottom, bottom + (entries.isEmpty ? 0 : 52))
                        }
                        // G29: edge pills for unread channels scrolled out of view (desktop OffscreenUnreadPill).
                        OffscreenPillsOverlay(tracker: visible, entries: entries, order: order, bottom: bottom) { jump($0, proxy: proxy, order: order) }
                    }
                }
            } else {
                ClText(failed ? "Couldn't load channels" : "Loading channels…", Cl.Roles.caption, tone: .tertiary).padding(20)
                Spacer()
            }
        }
        // Server Settings: pushed at the app root (PageStack.swift ServerPageNav).
        .onChange(of: showSettings) { on in if on { showSettings = false; ServerPageNav.shared.settings = server } }
        .sheet(isPresented: $inviting) { ClPopupHost { InvitePeopleSheet(server: server).presentationDetents([.fraction(0.62), .large]) } }   // ui-3 #5: a partial sheet
        .onReceive(NotificationCenter.default.publisher(for: .serverCreateRequest)) { n in
            if (n.object as? String) == server.serverId, let t = tree, t.canManage { createMenuOpen = true }
        }
        .confirmationDialog("Create", isPresented: $createMenuOpen) {
            // The top-level Add entries (CreateMenu.swift), then Organise.
            ForEach(createEntries(server.serverId, "top"), id: \.action) { e in Button(e.label) { treeActs.run(e) } }
            Button("Organise channels") { organise = true }
        }
        .onReceive(NotificationCenter.default.publisher(for: .serverOrganiseRequest)) { n in
            if (n.object as? String) == server.serverId { organise = true }
        }
        // Channel flows (docs/design/channel-flows.md): create = one page; edit = a settings hub. Sub-pages push inside the sheet.
        .sheet(item: $editChannel) { t in ClPopupHost {
            NavigationStack {
                if let c = t.channel { ChannelSettingsView(server: server, channel: c, startOnAccess: t.banner) }
                else { ChannelCreateView(server: server, initialCategoryId: t.categoryId, initialKind: t.kind) { made in afterCreate(made) } }
            }.flowSnackHost()
        } }
        .sheet(item: $editCategory) { t in ClPopupHost {
            NavigationStack {
                if let c = t.category { CategorySettingsView(server: server, category: c, startOnAccess: t.permissions, onOrganise: { organise = true }) }
                else { CategoryCreateView(server: server, parentId: t.parentId, layoutSupported: tree?.layoutSupported == true, startCalls: t.calls) }
            }.flowSnackHost()
        } }
        .sheet(isPresented: $organise) { ClPopupHost { NavigationStack { OrganiseView(server: server) } } }
        .flowSnackHost()
        .sheet(item: $editDivider) { t in ClPopupHost { DividerEditorSheet(server: server, target: t) { editDivider = nil } } }
        .sheet(item: $callsMoveKey) { k in ClPopupHost { if let tr = tree { CallsMoveSheet(serverId: server.serverId, tree: tr, key: k.id) { callsMoveKey = nil } } } }
        .alert("Delete \"\(deleteCallChannel?.name ?? "")\"?", isPresented: Binding(get: { deleteCallChannel != nil }, set: { if !$0 { deleteCallChannel = nil } })) {
            Button("Delete", role: .destructive) {
                if let c = deleteCallChannel { flowWrite("Couldn't delete \(c.name). It's back in the list.") { try await Core.shared.engine.deleteChannel(serverId: server.serverId, channelId: c.channelId); FlowSnack.shared.show("Deleted \(c.name)") } }
                deleteCallChannel = nil
            }
            Button("Cancel", role: .cancel) { deleteCallChannel = nil }
        } message: { Text("This channel will be permanently removed.") }
        .sheet(item: $moveKey) { k in ClPopupHost { MoveSheet(serverId: server.serverId, key: k.id, title: tree.map { treeKeyLabel($0, k.id) } ?? "") { moveKey = nil } } }
        .modifier(CategoryDeleteGate(serverId: server.serverId, category: $deleteCat))
        .alert(deleteDiv?.label.map { "Delete the \"\($0)\" divider?" } ?? "Delete this divider?", isPresented: Binding(get: { deleteDiv != nil }, set: { if !$0 { deleteDiv = nil } })) {
            Button("Delete", role: .destructive) { if let d = deleteDiv { Task { try? await core.engine.deleteDivider(serverId: server.serverId, dividerId: d.dividerId) } }; deleteDiv = nil }
            Button("Cancel", role: .cancel) { deleteDiv = nil }
        } message: { Text("Only the divider goes; channels stay where they are.") }
        .onChange(of: collapsed) { c in
            ServerOpenMemo.shared.noteCollapsed(server.serverId, c)
            reloadCollapseDerived()
        }
        .task(id: server.serverId) {
            // perf-d: every read below is ONE core call on a worker (`serverOpen`), never main-thread SQLite. A memoised read that is a few
            // seconds old is not repeated; the events keep the open column current.
            let sid = server.serverId, engine = core.engine
            #if DEBUG
            if Self.legacyPath { legacyOpenOnMain(); return }
            #endif
            if !ServerOpenMemo.shared.isFresh(sid, engine: engine) || tree == nil { await applyOpen() }
            // The member's permissions and invite bit come from the network once; re-read when they land.
            _ = try? await core.engine.refreshServerPermissions(serverId: sid)
            // `srvAccess` (member/role based) is empty until something refreshes it: a member whose only grant is Create Invite never
            // saw the Invite button on a fresh install until they opened Members. Refresh it here too.
            _ = try? await core.engine.srvAccessRefresh(serverId: sid)
            await applyOpen()
            do { layout = try await core.engine.refreshServerLayout(serverId: sid); failed = false } catch { failed = layout == nil }
            await applyOpen()
            // Live calls of this server (voice + every Calls channel), like desktop on opening a server.
            try? await core.engine.serverCallsRefresh(serverId: sid)
        }
        .environment(\.mutedSets, mutedSets)
        .onReceive(core.events) { e in
            switch e {
            case .serversChanged, .conversationsChanged:
                reloadFromEvent()
            default: break
            }
        }
    }

    // G41: collapse state persists per server across restarts (desktop `cipherline_category_collapsed_*`); the rules live in ServerOpenPlan.
    private static let callsKey = ServerOpenPlan.callsKey
    /// The write is off the main thread (it shares the sync engine's lock; a tap could wait behind a draining transaction).
    private static func saveCollapsed(_ sid: String, _ v: Set<String>) {
        ServerOpenMemo.writeSetting(ServerOpenPlan.collapseKey(sid), ServerOpenPlan.encodeCollapsed(v))
    }

    /// Marks a row visible / not while it is in the lazy stack's window (for the offscreen pills).
    @ViewBuilder private func tracked<V: View>(_ key: String, @ViewBuilder _ v: () -> V) -> some View {
        v().onAppear { DevPerfOnce.once("server.rows.appear"); visible.keys.insert(key) }.onDisappear { visible.keys.remove(key) }
    }

    private static func order(_ tr: ChannelTreeFfi, _ collapsed: Set<String>) -> [String] {
        var out = ["happening-now"]
        out += tr.top.map(\.key)
        for sec in tr.categories {
            out.append(sec.key)
            guard !collapsed.contains(sec.category.categoryId) else { continue }
            for i in sec.items {
                if let l = i.leaf { out.append(l.key) }
                if let s = i.sub { out.append(s.key); if !collapsed.contains(s.category.categoryId) { out += s.items.map(\.key) } }
            }
        }
        // The Calls block closes the list: never unread, but on screen once the text channels scrolled away.
        if !tr.callsRows.isEmpty {
            out.append("calls-header")
            out += tr.callsRows.filter { callsRowShown($0, tree: tr, collapsed: collapsed, blockCollapsed: collapsed.contains(callsKey)) }.map { r in r.channel.map { "call-" + $0.channelId } ?? r.key }
        }
        return out
    }

    /// perf-d: the panel's whole read in ONE worker call (`serverOpen`): layout, mute view, tree, collapsed headers' rollups, unread anchors,
    /// per-channel "none" overrides, settings access and the invite bit (was ~8 statements plus one `channelNotifOverride` per text channel).
    /// A result for another server, or one made for a collapsed set that changed meanwhile, is dropped (and read again once).
    @MainActor private func applyOpen() async {
        let sid = server.serverId, engine = core.engine
        eventReload.gen &+= 1
        let mine = eventReload.gen
        for _ in 0..<2 {
            let coll = collapsed
            let e = await engineIO { ServerOpenMemo.read(engine, sid, collapsed: coll) }
            guard sid == server.serverId else { return }
            ServerOpenMemo.shared.put(sid, e)
            guard mine == eventReload.gen else { return }   // a newer read started meanwhile: its result is the one to show
            guard coll == collapsed else { continue }
            let o = e.open
            layout = o.layout; mutedSets = MutedSets(o.mute); tree = o.tree; createCache.clear()
            rollups = Dictionary(o.rollups.map { ($0.categoryId, $0.rollup) }, uniquingKeysWith: { a, _ in a })
            unread = o.unread; notifNone = Set(o.notifNone); access = o.access; canInvite = o.canCreateInvite
            return
        }
    }

    /// A collapse / expand changes only the headers' rollups and the unread anchors (the tree and the per-channel overrides do not depend on it).
    private func reloadCollapseDerived() {
        let sid = server.serverId, coll = collapsed, engine = core.engine
        eventReload.derivedGen &+= 1
        let gen = eventReload.derivedGen
        Task {
            let r = await engineIO { () -> ([String: HeaderRollupFfi], [UnreadEntryFfi]) in
                (Dictionary(coll.compactMap { id in engine.categoryHeaderRollup(serverId: sid, categoryId: id).map { (id, $0) } }, uniquingKeysWith: { a, _ in a }),
                 engine.channelUnreadModel(serverId: sid, collapsed: Array(coll)))
            }
            guard gen == eventReload.derivedGen, sid == server.serverId, coll == collapsed else { return }
            rollups = r.0; unread = r.1
        }
    }

    /// ios-jank: events (every incoming message) coalesce into one read per 250 ms, on a worker; a result for another server (or one that
    /// lost to a newer read) is dropped.
    private final class EventReload { var pending = false; var gen = 0; var derivedGen = 0 }
    @State private var eventReload = EventReload()
    private func reloadFromEvent() {
        if eventReload.pending { return }
        eventReload.pending = true
        Task {
            try? await Task.sleep(nanoseconds: 250_000_000)
            eventReload.pending = false
            await applyOpen()
        }
    }

    private func toggle(_ key: String) {
        withAnimation(.cl(Cl.Easings.standard, Cl.Timings.viewEnter)) { if collapsed.contains(key) { collapsed.remove(key) } else { collapsed.insert(key) } }
        Self.saveCollapsed(server.serverId, collapsed)
    }

    private var treeActs: TreeActions {
        TreeActions(
            createChannel: { cid in editChannel = ChannelEditTarget(channel: nil, categoryId: cid, kind: "text") },
            createCategory: { editCategory = CategoryEditTarget(category: nil) },
            createSub: { pid in editCategory = CategoryEditTarget(category: nil, parentId: pid) },
            addDivider: { cid in
                if let id = cid, let callsCat = tree?.callsRows.first(where: { $0.header?.categoryId == id })?.header {
                    editDivider = DividerEditTarget(container: cid, containerName: callsCat.name, divider: nil, calls: true)
                } else {
                    editDivider = DividerEditTarget(container: cid, containerName: cid.flatMap { id in tree.flatMap { treeCategory($0, id) }.map(subName) }, divider: nil)
                }
            },
            editCategory: { c, perms in editCategory = CategoryEditTarget(category: c, permissions: perms) },
            editDivider: { d in editDivider = DividerEditTarget(container: d.container, containerName: nil, divider: d, calls: d.listKind == "calls") },
            move: { k in moveKey = MoveKey(id: k) },
            delete: { c in deleteCat = c },
            deleteDivider: { d in deleteDiv = d },
            organise: { organise = true },
            createCallsChannel: { cid in editChannel = ChannelEditTarget(channel: nil, categoryId: cid, kind: "huddle") },
            createCallsCategory: { editCategory = CategoryEditTarget(category: nil, calls: true) },
            addCallsDivider: { cid in editDivider = DividerEditTarget(container: cid, containerName: cid.flatMap { id in tree?.callsRows.first(where: { $0.header?.categoryId == id })?.header?.name }, divider: nil, calls: true) })
    }

    /// After a create: a text channel opens; "Create another" re-opens the page with the same type and place.
    private func afterCreate(_ made: ChannelCreated) {
        Task { @MainActor in
            _ = try? await Core.shared.engine.refreshServerLayout(serverId: server.serverId)
            let ch = Core.shared.engine.serverLayout(serverId: server.serverId)?.channels.first { $0.channelId == made.id }
            if let msg = made.needsAccess, let ch { editChannel = ChannelEditTarget(channel: ch, categoryId: nil, kind: ch.kind, banner: msg); return }
            FlowSnack.shared.show("Created \(made.kind == "text" ? "#" : "")\(made.name)", action: "Create another") { editChannel = ChannelEditTarget(channel: nil, categoryId: made.categoryId, kind: made.kind) }
            if let ch, made.kind == "text" { onOpenChannel(ch) }
        }
    }

    /// A channel or a divider row of the tree.
    @ViewBuilder private func leafRow(_ leaf: LayoutLeafFfi, _ tr: ChannelTreeFfi) -> some View {
        if let c = leaf.channel { channelRow(c, moveKey: tr.canManage ? leaf.key : nil) }
        if let d = leaf.divider {
            DividerVisual(style: d.style, label: d.label, emoji: d.emoji, color: d.drawColor)
                .padding(.horizontal, 6)
                .overlay(alignment: .trailing) { if leaf.faded { Image(systemName: "eye.slash").font(.system(size: 11)).foregroundStyle(Cl.Colors.faint).padding(.trailing, 6) } }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(d.a11y + (leaf.faded ? ", members only see it next to a channel they can see" : ""))
                .contextMenu {
                    if tr.canManage {
                        Button { treeActs.editDivider(d) } label: { Label("Edit Divider", systemImage: "pencil") }
                        Button { treeActs.move(leaf.key) } label: { Label("Move…", systemImage: "arrow.up.arrow.down") }
                        Button(role: .destructive) { treeActs.deleteDivider(d) } label: { Label("Delete Divider", systemImage: "trash") }
                    }
                }
        }
    }

    private func jump(_ e: UnreadEntry?, proxy: ScrollViewProxy, order: [String]) {
        guard let e else { return }
        if let cat = e.expandCat { collapsed.remove(cat); Self.saveCollapsed(server.serverId, collapsed) }
        withAnimation(A11yStore.shared.reduced ? nil : .cl(Cl.Easings.standard, Cl.Timings.viewEnter)) { proxy.scrollTo(e.key, anchor: .center) }
    }

    /// A category header (and the "Calls" block's): uppercase faint label + a chevron that turns.
    private func categoryHeader(_ name: String, key: String, icon: ClIcon?, rollup: HeaderRollupFfi? = nil, addWhere: String? = nil, cat: CategoryFfi? = nil) -> some View {
        let isCollapsed = collapsed.contains(key)
        return HStack(alignment: .bottom, spacing: 0) {
        Button {
            // Collapse / expand: rows fade, the ones below glide, the chevron turns.
            withAnimation(.cl(Cl.Easings.standard, Cl.Timings.viewEnter)) { if isCollapsed { collapsed.remove(key) } else { collapsed.insert(key) } }
            Self.saveCollapsed(server.serverId, collapsed)
        } label: {
            Group {
                // A DIVIDER CATEGORY draws its header as the divider (desktop CategoryHeading).
                if let cat, cat.headerStyle != nil { CategoryHeading(cat: cat, collapsed: isCollapsed, rollup: isCollapsed ? rollup : nil) }
                else {
                    HStack(spacing: 5) {
                        if let icon { ClIconView(icon: icon, size: 12, color: Cl.Colors.faint) }
                        let muted = cat.map { mutedSets.categories.contains($0.categoryId) } ?? false
                        ClText(name, categoryRole, tone: .tertiary, lines: 1, uppercase: true).opacity(muted ? 0.6 : 1)
                        if muted { MutedGlyph(12) }
                        ClIconView(icon: .chevronDown, size: 12, color: Cl.Colors.faint).rotationEffect(.degrees(isCollapsed ? -90 : 0))
                        RollupMark(rollup: isCollapsed ? rollup : nil)
                    }
                }
            }
            .padding(.horizontal, cat?.headerStyle != nil ? 8 : 14).padding(.top, cat?.headerStyle != nil ? 8 : 14).padding(.bottom, 4).frame(maxWidth: .infinity, minHeight: 40, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(name), \(isCollapsed ? "collapsed" : "expanded")\(rollupWords(isCollapsed ? rollup : nil))")
            // Managers get a "+": the Add menu for this category / the Calls block (CreateMenu.swift).
            if let addWhere { CreatePlusButton(serverId: server.serverId, where_: addWhere, name: name, act: treeActs, cache: createCache).padding(.trailing, 6) }
        }
    }

    /// Calls channels and voice channels open the call UI, never a text thread (srv-calls).
    @ViewBuilder private func channelRow(_ c: ChannelFfi, moveKey: String? = nil) -> some View {
        if c.kind == "huddle" { CallsChannelRow(serverId: server.serverId, channel: c) }
        else if c.kind == "voice" { VoiceChannelRow(serverId: server.serverId, channel: c) }
        else { textChannelRow(c, moveKey: moveKey) }
    }

    private func textChannelRow(_ c: ChannelFfi, moveKey: String? = nil) -> some View {
        let unread = Int(c.badgeCount)
        return Button { onOpenChannel(c) } label: {
            TextChannelRowLabel(c: c, muted: mutedSets.channels.contains(c.channelId), dimmed: (mutedSets.channels.contains(c.channelId) || notifNone.contains(c.channelId)) && c.mentions == 0)
        }
        // perf wiring: same look as `.plain`; touch-down starts the channel's first-frame read on a worker (thread id == channel id).
        .buttonStyle(PressWarmStyle { ThreadPrefetch.warm(conversationId: c.channelId) })
        .padding(.horizontal, 6)
        // Desktop's channel context menu: Mark as Read (only with something to read) and Copy Channel ID.
        .contextMenu {
            if c.unread > 0 || c.mentions > 0 { Button("Mark as Read") { Core.shared.engine.markChannelRead(channelId: c.channelId) } }
            muteMenuItems(id: c.channelId, noun: "Channel")   // desktop "Mute Channel" ▸ durations / "Unmute Channel" + "Muted until …"
            Button("Copy Channel ID") { UIPasteboard.general.string = c.channelId }
            if access?.canManageChannels == true { Button("Edit Channel") { editChannel = ChannelEditTarget(channel: c, categoryId: nil, kind: c.kind) } }
            if let k = moveKey { Button("Move…") { treeActs.move(k) } }
        }
        .accessibilityLabel("\(c.name)\(c.ageRestricted ? ", age-restricted" : "")\(unread > 0 ? ", \(unread) unread" : "")")
    }
}

/// One of the server header's actions (light-server-chrome, owner 2026-11-21: "I don't like the way the buttons look").
/// Desktop's header actions are quiet `msgbar-btn`s: muted glyphs, Invite the one with a lume tint at rest, a lume wash +
/// lume-text glyph on hover. On the phone they take the shape of the chat header's icon buttons (a round 40 pt chip with a
/// hairline ring) so the family matches: every chip is the theme's `surface` with its `border` ring (High contrast: the
/// strong edge), so it reads the same over a banner (the header ramp sits under it) and on a plain page, in every theme.
/// Invite adds the lume tint + lume ring + accent glyph. Pressed: lume wash, lume ring, accent glyph, a small dip (none
/// with Reduce Motion). 48 pt target, VoiceOver label kept. Twin of Android `ServerHeaderAction` (ServersScreen.kt).
struct ServerHeaderAction: View {
    let icon: ClIcon
    let label: String
    var primary = false
    /// A visible word beside the glyph (light-server-settings: the Server Settings "Banner" / "Add banner" pill).
    var text: String? = nil
    var enabled = true
    let action: () -> Void
    var body: some View {
        Button(action: action) { Color.clear.frame(width: text == nil ? 48 : nil, height: 48) }
            .buttonStyle(ServerHeaderActionStyle(icon: icon, primary: primary, text: text))
            .disabled(!enabled).opacity(enabled ? 1 : 0.5)
            .accessibilityLabel(label)
    }
}

private struct ServerHeaderActionStyle: ButtonStyle {
    let icon: ClIcon
    let primary: Bool
    var text: String? = nil
    @ClReduceMotion private var reduce
    func makeBody(configuration: Configuration) -> some View {
        let held = configuration.isPressed
        let hc = ClTheme.palette.highContrast
        let ring: Color = held ? Cl.Colors.lume : (primary ? (hc ? Cl.Colors.lumeUi : Cl.Colors.lume.opacity(0.35)) : (hc ? Cl.Colors.borderStrong : Cl.Colors.border))
        let glyph = primary || held ? Cl.Colors.lume : Cl.Colors.muted
        return ZStack {
            Capsule().fill(Cl.Colors.surface)
            if primary { Capsule().fill(Cl.Colors.lumeTint) }
            if held { Capsule().fill(Cl.Colors.lume.opacity(0.14)) }
            Capsule().strokeBorder(ring, lineWidth: held || hc ? 1.5 : 1)
            if let text {
                HStack(spacing: 6) {
                    ClIconView(icon: icon, size: 16, color: glyph)
                    ClText(text, Cl.Roles.labelSm, color: Cl.Colors.text, lines: 1)
                }
                .padding(.leading, 12).padding(.trailing, 14).padding(.vertical, 6)
            } else {
                ClIconView(icon: icon, size: 18, color: glyph)
            }
        }
        // The labelled pill grows with Dynamic Type (never clips its word); the round chip stays 40.
        .frame(width: text == nil ? 40 : nil, height: text == nil ? 40 : nil)
        .frame(minHeight: 40)
        .fixedSize(horizontal: text != nil, vertical: text != nil)
        .scaleEffect(held && !reduce ? 0.94 : 1)
        .animation(reduce ? nil : .spring(response: 0.25, dampingFraction: 0.7), value: held)
        .frame(minWidth: 48, minHeight: 48)
        .contentShape(Rectangle())
        .clFocusRing(24)
    }
}

/// Desktop JoinServerModal: "Join a Server — Paste an invite link or code".
private struct JoinServerSheet: View {
    let onDone: (String?) -> Void
    var onCreate: () -> Void = {}
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @ObservedObject private var keyboard = KeyboardState.shared
    var body: some View {
        // ui-4 (owner: "feels too small"): the same family as CreateServerSheet — a labelled field with a helper
        // and the error under it, the same detent (twin of Android JoinServerDialog).
        // ios-verify-fixes (b): Cancel / Join server are the pinned footer (they ride on the keyboard in landscape); the
        // "Create a server instead" alternative steps aside while the keyboard is up (nobody switches mid-typing).
        ClHugSheetScaffold {
            VStack(alignment: .leading, spacing: 10) {
                ClText("Join a Server", Cl.Roles.modalTitle)
                ClText("Paste an invite link or code", Cl.Roles.bodySm, tone: .secondary)
                ClInput(text: $code, label: "Invite link or code", placeholder: "https://cipherline.chat/invite/AbCd1234",
                        helper: "Invites look like cipherline.chat/invite/AbCd1234 or just AbCd1234", error: error, plain: true).onChange(of: code) { _ in error = nil }
            }
            .padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 10)
        } footer: {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, size: .sm) { onDone(nil) }
                    ClButton("Join server", size: .sm, enabled: !code.trimmingCharacters(in: .whitespaces).isEmpty && !busy, loading: busy) {
                        Task {
                            busy = true
                            do { onDone(try await Core.shared.engine.joinServer(input: code)) } catch { self.error = errorText(error) }
                            busy = false
                        }
                    }
                }
                if !keyboard.visible {
                    ClText("or", Cl.Roles.caption, tone: .tertiary).frame(maxWidth: .infinity)
                    ClButton("Create a server instead", variant: .ghost, enabled: !busy, fullWidth: true, icon: .plus) { onCreate() }
                }
            }
            .padding(.horizontal, 20).padding(.bottom, 20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

// ── Offscreen-unread pill model (desktop offscreenUnread.ts, G29). kind: 0 quiet, 1 unread, 2 mention.
struct UnreadEntry { let key: String; let kind: Int; let mentions: Int; let expandCat: String? }
struct PillSummary {
    let kind: Int; let count: Int; let mentions: Int
    var label: String { kind != 2 ? "New unreads" : "\(mentions > 99 ? "99+" : String(mentions)) \(mentions == 1 ? "mention" : "mentions")" }
}
/// Row visibility, kept OUT of SwiftUI state: it is written from onAppear / onDisappear of every row while scrolling.
final class VisibleRowTracker: ObservableObject {
    /// Plain storage; writing it never invalidates a view. The overlay is told through `tick`.
    var keys: Set<String> = [] { didSet { if keys != oldValue { scheduleTick() } } }
    @Published private(set) var tick = 0
    private var pending = false
    /// Coalesced to one change per run-loop turn: a fling appears/disappears several rows per frame.
    private func scheduleTick() {
        guard !pending else { return }
        pending = true
        DispatchQueue.main.async { [weak self] in self?.pending = false; self?.tick &+= 1 }
    }
}

/// The edge pills for unread channels scrolled out of view. The ONLY view that observes the tracker, so scrolling
/// re-evaluates this small body, not the whole server column.
struct OffscreenPillsOverlay: View {
    @ObservedObject var tracker: VisibleRowTracker
    let entries: [UnreadEntry]
    let order: [String]
    let bottom: CGFloat
    let jump: (UnreadEntry?) -> Void
    var body: some View {
        let pills = UnreadPills.of(entries, order: order, visible: tracker.keys)
        VStack {
            Spacer()
            HStack(spacing: 8) {
                if let up = pills.above { unreadPill(up, up: true) { jump(pills.aboveNearest) } }
                if let down = pills.below { unreadPill(down, up: false) { jump(pills.belowNearest) } }
            }
            .padding(.bottom, max(0, bottom - 14))
        }
    }
}

func unreadPill(_ s: PillSummary, up: Bool, action: @escaping () -> Void) -> some View {
    let (bg, fg, edge): (Color, Color, Color) = s.kind == 2 ? (Cl.Colors.flash, Cl.Colors.onFlash, .white.opacity(0.22))
        : s.kind == 1 ? (Cl.Colors.deep, Cl.Colors.lume, Cl.Colors.lume.opacity(0.55)) : (Cl.Colors.surface, Cl.Colors.muted, Cl.Colors.border)
    return Button(action: action) {
        HStack(spacing: 4) {
            ClIconView(icon: up ? .chevronUp : .chevronDown, size: 14, color: fg)
            Text(s.label).font(.custom("Nunito-ExtraBold", fixedSize: 11)).foregroundStyle(fg)
        }
        .padding(.leading, 10).padding(.trailing, 14).frame(height: 36)
        .background(bg, in: Capsule()).overlay(Capsule().stroke(edge, lineWidth: 1))
        .frame(minHeight: 48).contentShape(Capsule())
    }
    .buttonStyle(.plain)
    .accessibilityLabel("Jump to next unread channel \(up ? "above" : "below")" + (s.kind == 2 ? ", \(s.label)" : ""))
}


struct UnreadPills {
    var above: PillSummary?; var below: PillSummary?; var aboveNearest: UnreadEntry?; var belowNearest: UnreadEntry?
    static func of(_ entries: [UnreadEntry], order: [String], visible: Set<String>) -> UnreadPills {
        var pos: [String: Int] = [:]; pos.reserveCapacity(order.count)
        for (i, k) in order.enumerated() where pos[k] == nil { pos[k] = i }
        let vis = visible.compactMap { pos[$0] }
        guard let lo = vis.min(), let hi = vis.max() else { return UnreadPills() }
        let idx = entries.compactMap { e in pos[e.key].map { (e, $0) } }
        let up = idx.filter { $0.1 < lo }.sorted { $0.1 > $1.1 }.map(\.0)
        let down = idx.filter { $0.1 > hi }.sorted { $0.1 < $1.1 }.map(\.0)
        func sum(_ l: [UnreadEntry]) -> PillSummary? { l.isEmpty ? nil : PillSummary(kind: l.map(\.kind).max() ?? 0, count: l.count, mentions: l.filter { $0.kind == 2 }.reduce(0) { $0 + $1.mentions }) }
        return UnreadPills(above: sum(up), below: sum(down), aboveNearest: up.first, belowNearest: down.first)
    }
}

/// A text channel row's content (extracted so the DEBUG gallery draws the real row): icon · name · 18+ shield · mute · badge.
struct TextChannelRowLabel: View {
    let c: ChannelFfi
    var muted = false
    var dimmed = false
    var body: some View {
        let unread = Int(c.badgeCount)
        HStack(spacing: 12) {
            Group {
                if let ic = ChannelIcons.all[c.iconName ?? ""] { ClIconView(icon: ic, size: 18, color: Cl.Colors.faint) }
                else if let e = c.iconEmoji { Text(e).font(.system(size: 17)) }
                else { ClIconView(icon: c.kind == "text" ? .hash : .volume, size: 18, color: Cl.Colors.faint) }
            }
            .frame(width: 30)
            ClText(c.name, Cl.TypeRole(postScriptName: unread > 0 ? "Nunito-ExtraBold" : "Nunito-SemiBold", size: 15, lineHeight: 20, tracking: 0),
                   color: unread > 0 ? Cl.Colors.text : Cl.Colors.muted, lines: 1)
                .frame(maxWidth: .infinity, alignment: .leading)
            // Desktop ServerChannelList: an age-restricted channel carries a shield after its name.
            if c.ageRestricted { ClIconView(icon: .shieldAlert, size: 14, color: Cl.Colors.glowText.opacity(0.8)).accessibilityHidden(true) }
            if muted { MutedGlyph(13) }
            if unread > 0 {
                // SRV-022 (blind): a mention is always the red badge, plain unread lume, mentions-only grey.
                let mention = c.mentions > 0
                Text(unread > 99 ? "99+" : "\(unread)").font(.custom("Nunito-ExtraBold", fixedSize: 10)).foregroundStyle(mention ? Cl.Colors.onFlash : (c.badgeQuiet ? Cl.Colors.text : Cl.Colors.onLume))
                    .padding(.horizontal, 4).frame(minWidth: 18, minHeight: 18).background(mention ? Cl.Colors.flash : (c.badgeQuiet ? Cl.Colors.faint : Cl.Colors.lume), in: Capsule())
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 11).frame(minHeight: 44).contentShape(Rectangle())   // ≥ 44 pt target
        // SRV-021 (blind): a channel muted on its own is dimmed (desktop opacity .55).
        .opacity(dimmed ? 0.55 : 1)
    }
}
