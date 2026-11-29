import SwiftUI

/// The page the app opens on (the mobile app's `DEFAULT_PAGE`).
/// DEV: `SIMCTL_CHILD_CL_DEV_PAGE=friends` opens on that page (unattended simulator screenshots).
let homeDefaultPage = navPages.firstIndex { $0.id == (DevHooks.env["CL_DEV_PAGE"] ?? navDefaultPage) } ?? 0

/// The pager's state, hoisted so the page survives opening and closing a thread.
final class HomePager: ObservableObject {
    @Published var position = CGFloat(homeDefaultPage) {
        // ios-chrome-2 item 2: animated pictures on a page that is not on screen stay still (HomePageVisibility changes only when a
        // page boundary is crossed, not per frame).
        didSet { HomePageVisibility.shared.update(position); HomePageBuild.shared.near(position) }
    }
    @Published var committed = homeDefaultPage
    @Published var dragging = false
    let membrane = Membrane(page: homeDefaultPage)
    #if DEBUG
    /// nav-ios: the live pager, for scripted pill-tab switches (DevFrameMeter `nav page:<i>`).
    static weak var dev: HomePager?
    init() { Self.dev = self }
    #endif

    /// ios-chrome-pass A: the settle runs here, one written position per display frame (PagerEase), not as a SwiftUI animation.
    private var link: CADisplayLink?
    private var settleFrom: CGFloat = 0
    private var settleTo: CGFloat = 0
    private var settleStart: CFTimeInterval = 0

    /// Commit to page `i` and glide there (Reduce Motion: at once). Replaces any settle in flight.
    func settle(to i: Int, reduce: Bool) {
        let page = PagerSettle.clamp(i, navPages.count)
        stopSettle()
        HomePageBuild.shared.ensure(page)   // perf-a: the page is built before the glide starts, not when it arrives
        committed = page
        dragging = false
        let target = CGFloat(page)
        if reduce || abs(position - target) < 0.001 || !position.isFinite { write(target); return }
        settleFrom = position; settleTo = target; settleStart = CACurrentMediaTime()
        // ios-120-all: 80 - 120 Hz (ClFrameRate.interactive); weak trampoline, the pager is not retained by its own link.
        link = ClFrameRate.link("pager-settle") { [weak self] l in self?.step(l) }
    }

    /// A finger caught the strip (or the app moved it): the glide stops where it is.
    func stopSettle() { link?.invalidate(); link = nil }

    private func step(_ l: CADisplayLink) {
        // smooth-ios: the position for the frame being drawn (`targetTimestamp`, as PageAnimator does), not the instant this callback ran: a
        // callback that runs a little late (main-thread work) then still lands on the curve, instead of a step too short and the next too long.
        let p = PagerEase.position(from: settleFrom, to: settleTo, elapsed: l.targetTimestamp - settleStart)
        write(p)
        if p == settleTo { stopSettle() }
    }

    private func write(_ p: CGFloat) {
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) { position = p }
    }

    /// ios-chrome-pass A: land on page `i` NOW, from anywhere (a notification tap, "Go to Server", a pager that was interrupted):
    /// stops a drag in flight (its later samples are dropped, so it cannot pull the page back), clears `dragging`, and puts the
    /// pill on the same page. The root view used to set `position` / `committed` directly: the pill kept the old page and a
    /// drag still in progress dragged the strip off again.
    func jump(to i: Int) {
        let page = PagerSettle.clamp(i, navPages.count)
        SwipeCenter.shared.cancelPagerDrag()
        stopSettle()
        HomePageBuild.shared.ensure(page)
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) {
            committed = page
            dragging = false
            position = CGFloat(page)
        }
        membrane.update(frac: nil, page: page, reduce: A11yStore.shared.reduced)
    }

    /// A drag that never reported its end (the pager left the screen mid-swipe, the app went to the background): settle on the
    /// nearest whole page. No-op when already at rest.
    func settleIfInterrupted() {
        guard link == nil, !PagerSettle.isSettled(position, dragging: dragging) else { return }
        jump(to: PagerSettle.nearest(position, count: navPages.count))
    }
}

/// Home: a horizontal pager over Servers · Messages · Group chats · Friends with the nav pill
/// floating over it (the mobile app's shell). Gestures follow the mobile pager (`math/pager.ts`):
/// an axis lock after 8 pt, 0.3 resistance past the ends, and a commit past halfway or on a
/// flick over 0.4 pt/ms — the same rule as the pill's pop, so bubble and page change together.
struct HomeView: View {
    /// NOT observed by HomeView: the position changes on every touch sample, and re-running this body re-ran every page's body each frame.
    /// Only `PagerStrip`, `PagerTopBar` and `PagerPill` below observe it.
    let pager: HomePager
    var onOpenChannel: (ServerFfi, ChannelFfi) -> Void = { _, _ in }
    var onOpenSettings: () -> Void = {}
    let onOpen: (ConversationFfi) -> Void
    @ObservedObject private var core = Core.shared
    @ClReduceMotion private var reduce
    @Environment(\.scenePhase) private var scenePhase
    /// ios-home-async: the list lives in `HomeListModel.shared` (read off the main thread; the LAST list is kept in memory so Home
    /// reappears with it at once). `list` is empty until a read has completed or an earlier list is remembered.
    @ObservedObject private var listModel = HomeListModel.shared
    private var list: [ConversationFfi] { listModel.items }
    /// perf-1: a reload of the list is already scheduled (events coalesce into one read, off the main thread).
    @State private var listReloadPending = false
    /// perf-a F2: seeded from the launch prefetch (no core call in this initializer); `.task` below reads it when the prefetch had not landed.
    @State private var friends: FriendsFfi? = HomePrefetch.shared.friendsIfReady()
    @State private var typing: Set<String> = []
    @State private var modeTick = 0
    /// The drag's bookkeeping lives in a plain object, NOT @State: writing @State on every touch sample re-ran this body (and every page's) per frame.
    private final class DragBook { var dragStart = CGFloat(0) }
    @State private var book = DragBook()
    @State private var sheet: NewSheet?
    private enum NewSheet: String, Identifiable { case dm, group; var id: String { rawValue } }

    // nav-ios: split once per list version (was two filters of the whole list on every body).
    private var dms: [ConversationFfi] { listModel.rows(groups: false).rows }
    private var groups: [ConversationFfi] { listModel.rows(groups: true).rows }

    /// Muted chats stay out of the badge totals unless something pings you (desktop unreadBadges).
    private func badge(_ l: [ConversationFfi]) -> Int {
        let _ = modeTick
        return l.reduce(0) { $0 + ($1.notifMode == "none" && $1.mentionCount == 0 ? 0 : Int($1.unread)) }
    }

    var body: some View {
        GeometryReader { g in
            let w = g.size.width
            let pillBottom = max(18, g.safeAreaInsets.bottom + 8)
            ZStack(alignment: .bottom) {
                PagerStrip(pager: pager, width: w, content: HStack(spacing: 0) {
                    ForEach(Array(navPages.enumerated()), id: \.element.id) { i, page in
                        // perf-a F2: only the visible page is built in the first frame; the others when a swipe / tap nears them or at idle
                        // (HomePageBuild), and once built a page stays built, so its state (scroll, search, selected server) is kept.
                        LazyHomePage(index: i) { pageView(page, listBottom: pillBottom + NavMetrics.height + 16) }
                            .frame(width: w)
                            .environment(\.clHomePage, i)
                    }
                })
                // Landscape: the pages are laid out at the safe-area width, so the next page showed in the right
                // inset (and the masthead banner spilled into the left one). Clip sideways only — the banner still
                // runs up under the status bar in portrait.
                // ios-120-all: a rectangular CLIP (the frame grown 2000 pt up and down, clipped, then shrunk back: same layout, same
                // sideways-only clip) instead of `.mask(Rectangle()…)`. A mask is an offscreen render pass over all four pages on every
                // frame the Home moves (pager drag, the parallax under a page swipe); a rectangle clip is free in the compositor.
                .padding(.vertical, 2000).clipped().padding(.vertical, -2000)
                // Empty parts of a page (an empty list's blank area) are hit-testable too, so a swipe there pages like on a row.
                .contentShape(Rectangle())
                // The page drag is the window recogniser's (SwipeCenter, below in `.onAppear`), NOT a SwiftUI gesture here. A
                // `.highPriorityGesture` drag on the pager claimed every touch past the slop, vertical ones too, and a vertical scroll that
                // started on a row never reached the page's ScrollView (seen on the simulator: a 30-channel server list did not scroll at all).
                // The UIKit pan FAILS on a vertical start, so the list's own pan scrolls; once it is horizontal it cancels every other
                // recogniser on the touch (SwipeCenter.claimTouch, ios-chrome-2 item 1) so the row it started on never opens.
                // ui-3 #13: Messages / Group chats / Friends share ONE bar that stays put; only the title cross-fades.
                PagerTopBar(pager: pager,
                           titles: navPages.enumerated().compactMap { (i, p) in p.id == "direct" ? (i, "Messages") : p.id == "groups" ? (i, "Group chats") : p.id == "friends" ? (i, "Friends") : nil },
                           friendsIndex: navPages.firstIndex { $0.id == "friends" } ?? -1,
                           subtitle: connectionLabel(core.connection), width: w, onSettings: onOpenSettings)
                    .frame(maxHeight: .infinity, alignment: .top)
                PagerPill(pager: pager, membrane: pager.membrane,
                        badges: ["direct": badge(dms), "groups": badge(groups), "friends": friends?.incoming.count ?? 0],
                        onPick: { pager.membrane.muteTicks = true; go(to: $0); pager.membrane.muteTicks = false },
                        // gestures #166: slide along the pill to pick the page under the finger (the pill ticks itself).
                        onScrub: { pager.membrane.muteTicks = true; go(to: $0); pager.membrane.muteTicks = false })
                    .modifier(PillStay())   // ios-swipe-hitch: a page sliding over Home must not drag the pill along (Home's parallax is cancelled here)
                    .clNoPageSwipe()   // the pill scrubs sideways itself
                    .padding(.bottom, pillBottom)
            }
            .ignoresSafeArea(edges: .bottom)
            .onAppear { installPagerDrag(width: w); pager.settleIfInterrupted() }
            // Rotation / a new width mid-swipe: the drag's numbers were in the old width; land on a page, then re-arm.
            .onChange(of: w) { installPagerDrag(width: $0); pager.settleIfInterrupted() }
            .onDisappear { SwipeCenter.shared.pager = nil; pager.settleIfInterrupted() }
        }
        // The app leaving the foreground mid-swipe (Control Centre, a call, the home gesture): UIKit cancels the touch and the pan
        // reports it, but if that report is lost the strip must still not stay between pages.
        .onChange(of: scenePhase) { p in if p != .active { pager.settleIfInterrupted() } }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .onAppear { listModel.homeAppeared(); HomePageBuild.shared.buildRestAtIdle(); syncPill() }
        .sheet(item: $sheet) { which in ClPopupHost {
            switch which {
            case .dm:
                NewMessageSheet(onDismiss: { sheet = nil }, onOpen: onOpen,
                                onNewGroup: { sheet = nil; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { sheet = .group } },
                                onAddFriend: { sheet = nil; go(to: navPages.firstIndex { $0.id == "friends" } ?? 0) })
            case .group:
                CreateGroupSheet(onDismiss: { sheet = nil }, onOpen: onOpen)
            }
        } }
        .task { if let f = await engineIO({ Core.shared.engine.friends() }) { friends = f } }   // the prefetch is a launch-time snapshot: re-read once, off the main thread
        .task { await AvatarDecorStore.shared.refreshOwn(); await AvatarDecorStore.shared.refreshFriends(); await FriendActivityStore.shared.seed() }
        .onReceive(core.events) { e in
            switch e {
            case .conversationsChanged, .messagesChanged:
                scheduleListReload()
                if case .conversationsChanged = e { Avatars.shared.refreshGroupsSoon() }
            case .friendsChanged: friends = core.engine.friends()
            case .typing:
                // One typingLabel per conversation: off the main thread.
                let ids = list.map(\.id)
                Task { let t = await engineIO { Set(ids.filter { Core.shared.engine.typingLabel(conversationId: $0) != nil }) }; if t != typing { typing = t } }   // ios-jank: an unchanged set must not re-run every page's body
            default: break
            }
        }
    }

    /// perf-1 (twin of Android HomeScreen's `sample(350)`): every incoming message used to re-read the whole conversation list on the main
    /// thread (~8 statements per conversation). Now at most one read per 350 ms, on a worker, ending on the latest state.
    private func scheduleListReload() {
        if listReloadPending { return }
        listReloadPending = true
        Task {
            try? await Task.sleep(nanoseconds: 350_000_000)
            listReloadPending = false
            listModel.reload()
        }
    }

    @ViewBuilder private func pageView(_ page: NavPage, listBottom: CGFloat) -> some View {
        let sub = connectionLabel(core.connection)
        switch page.id {
        case "direct":
            ConversationList(title: "Messages", subtitle: sub, rowsBox: listModel.rows(groups: false), display: listModel.display, bottom: listBottom, groups: false, friends: friends, typing: typing, modeTick: modeTick, onModeChanged: { modeTick += 1 }, onFriendsChanged: { friends = core.engine.friends() }, onOpen: onOpen, onNew: { sheet = .dm }, onSettings: onOpenSettings)
        case "groups":
            ConversationList(title: "Group chats", subtitle: sub, rowsBox: listModel.rows(groups: true), display: listModel.display, bottom: listBottom, groups: true, friends: friends, typing: typing, modeTick: modeTick, onModeChanged: { modeTick += 1 }, onFriendsChanged: { friends = core.engine.friends() }, onOpen: onOpen, onNew: { sheet = .group }, onSettings: onOpenSettings)
        case "servers":
            ServersView(subtitle: sub, bottom: listBottom, onOpenChannel: onOpenChannel, onSettings: onOpenSettings)
        default:
            FriendsView(subtitle: sub, bottom: listBottom, onOpenChat: onOpen)
        }
    }

    private func placeholder(_ title: String, _ sub: String?, _ t: String, _ b: String) -> some View {
        VStack(spacing: 0) {
            ClTopBar(title: title, subtitle: sub) { EmptyView() }
            ClEmptyState(title: t, body_: b) { EmptyView() }
            Spacer()
        }
    }

    private func syncPill() {
        pager.membrane.update(frac: pager.dragging ? min(max(pager.position, 0), CGFloat(navPages.count - 1)) : nil, page: pager.committed, reduce: reduce)
    }

    private func go(to i: Int) {
        pager.settle(to: i, reduce: reduce)
        syncPill()
    }

    /// Hands the sideways drag to the window recogniser (`SwipeCenter`), which calls these while nothing covers the pager. Rules are the
    /// mobile pager's (`math/pager.ts`): 0.3 resistance past the ends; commit past halfway or on a flick over 0.4 pt/ms in the drag's
    /// direction. The axis lock (horizontal while |dy| <= 1.2 * |dx|, as Android's AxisRule) is the recogniser's `ShouldBegin`.
    private func installPagerDrag(width w: CGFloat) {
        SwipeCenter.shared.pager = PagerHooks(
            began: { pager.stopSettle(); book.dragStart = CGFloat(pager.committed) },
            changed: { dx in
                // No animation on a finger sample: one left over from the last settle must not keep pulling the strip (and
                // the bar, which is animated separately) toward the old page while the finger moves it.
                var t = Transaction(); t.disablesAnimations = true
                withTransaction(t) {
                    pager.position = PagerSettle.rubberBand(book.dragStart - dx / w, count: navPages.count)
                    pager.dragging = true
                }
                syncPill()
            },
            ended: { velocityPtPerSec in
                go(to: PagerSettle.target(start: Int(book.dragStart), position: pager.position, velocity: velocityPtPerSec, width: w, count: navPages.count))
            })
    }
}

/// The moving part of the pager: the pages, offset by the position. Takes the pages as an already-built value and is the only view
/// (with the top bar and the pill) that observes the pager, so a drag frame re-runs THIS body (one offset) and not the pages'.
private struct PagerStrip<Content: View>: View {
    @ObservedObject var pager: HomePager
    let width: CGFloat
    let content: Content
    var body: some View {
        content
            .frame(width: width, alignment: .leading)
            .offset(x: -pager.position * width)
    }
}

private struct PagerTopBar: View {
    @ObservedObject var pager: HomePager
    let titles: [(Int, String)]
    let friendsIndex: Int
    let subtitle: String?
    let width: CGFloat
    let onSettings: () -> Void
    var body: some View {
        // ios-chrome-pass A: the position is written every frame (HomePager.settle), never animated by SwiftUI, so the bar computes
        // its offset (PagerBar.offset) from the same number the strip uses, at every frame.
        HomeTopBar(position: pager.position, titles: titles, friendsIndex: friendsIndex, subtitle: subtitle, width: width, onSettings: onSettings)
    }
}

private struct PagerPill: View {
    @ObservedObject var pager: HomePager
    let membrane: Membrane
    let badges: [String: Int]
    let onPick: (Int) -> Void
    let onScrub: (Int) -> Void
    var body: some View {
        let lit = pager.dragging ? min(max(Int(pager.position.rounded()), 0), navPages.count - 1) : pager.committed
        NavPill(membrane: membrane, lit: lit,
                selected: pager.committed, badges: badges, onPick: onPick, onScrub: onScrub)
            // The status-bar tone over a light server banner applies while Servers is the page on screen (StatusBarTone).
            .onAppear { StatusBarTone.shared.serversShown = navPages.indices.contains(lit) && navPages[lit].id == "servers" }
            .onChange(of: lit) { StatusBarTone.shared.serversShown = navPages.indices.contains($0) && navPages[$0].id == "servers" }
    }
}

/// Desktop `chatBucket` / `chatBucketLabel` (utils/chatListDividers.ts).
private func bucketOf(_ ms: Double, now: Date) -> Int {
    let today = Calendar.current.startOfDay(for: now).timeIntervalSince1970 * 1000
    let day = 86_400_000.0
    if ms >= today { return 0 }
    if ms >= today - day { return 1 }
    if ms >= today - 6 * day { return 2 }
    if ms >= today - 29 * day { return 3 }
    if ms >= today - 364 * day { return 4 }
    return 5
}
private let ancient = ["Over a year ago", "Way back when", "Long, long ago", "Ancient history"]
private func bucketLabel(_ b: Int, now: Date) -> String {
    switch b {
    case 0: return "Today"
    case 1: return "Yesterday"
    case 2: return "This week"
    case 3: return "This month"
    case 4: return "Months ago"
    default: return ancient[Int(Calendar.current.startOfDay(for: now).timeIntervalSince1970 / 86_400) % ancient.count]
    }
}
private let isoParser: ISO8601DateFormatter = { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f }()
private let isoPlain: ISO8601DateFormatter = { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime]; return f }()
/// ios-jank: the list body parses every row's `activityAt` (twice: its bucket and its neighbour's) each time it runs, and a stamp without
/// fractional seconds used to allocate a fresh `ISO8601DateFormatter` per call. Parsed once per distinct string now (main thread only, bounded).
private var isoMsCache: [String: Double] = [:]
private func isoMs(_ s: String) -> Double {
    if let v = isoMsCache[s] { return v }
    let v = (isoParser.date(from: s) ?? isoPlain.date(from: s)).map { $0.timeIntervalSince1970 * 1000 } ?? 0
    if isoMsCache.count > 2048 { isoMsCache.removeAll(keepingCapacity: true) }
    isoMsCache[s] = v
    return v
}

/// Desktop's pane 2 (Dashboard.tsx ~15095): search + a 38 pt "+" tile, rows sorted by last
/// activity with time-bucket dividers (a leading "Today" suppressed), the preview line in
/// desktop's wording, and the flash unread pill. Long-press = desktop's row context menu.
private struct ConversationList: View {
    let title: String
    let subtitle: String?
    /// nav-ios: the rows with the list's version: SwiftUI compares a re-created list by the version (O(1)), not row by row through every
    /// field of every conversation (that compare ran on each Home body after an open / back, for each list).
    let rowsBox: HomeRows
    private var items: [ConversationFfi] { rowsBox.rows }
    /// ios-home-async: what the load is doing; "no chats" only after a read completed (`.empty`) or once there are rows to filter.
    let display: HomeListPlan<ConversationFfi>.Display
    let bottom: CGFloat
    let groups: Bool
    let friends: FriendsFfi?
    let typing: Set<String>
    let modeTick: Int
    let onModeChanged: () -> Void
    let onFriendsChanged: () -> Void
    let onOpen: (ConversationFfi) -> Void
    let onNew: () -> Void
    var onSettings: () -> Void = {}
    @State private var addToGroupFor: IdConv?
    @State private var inviteFor: IdConv?
    @State private var reportFor: IdConv?
    @State private var confirmFor: (IdConv, Bool)?   // block (true) / unfriend (false)
    @State private var notice: String?
    @State private var query = ""
    @State private var settingsFor: IdConv?
    @State private var closeFor: IdConv?
    /// conversation id → one-line draft preview (read when the list appears; the open chat is not on screen then).
    @State private var drafts: [String: String] = [:]

    var body: some View {
        let now = Date()
        let shown = items.map { ($0, conversationTitle($0)) }.filter { query.trimmingCharacters(in: .whitespaces).isEmpty || $0.1.localizedCaseInsensitiveContains(query.trimmingCharacters(in: .whitespaces)) }
        VStack(spacing: 0) {
            HomeBarSpace()   // ui-3 #13: the shared HomeTopBar is drawn by HomeView over the pager
            HStack(spacing: 8) {
                ClSearchField(text: $query, placeholder: groups ? "Search groups" : "Search DMs")
                Button(action: onNew) {
                    ClIconView(icon: .plus, size: 16, color: Cl.Colors.lume, strokeWidth: 2.4)
                        .frame(width: 38, height: 38)
                        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1.5))
                }
                .accessibilityLabel(groups ? "Create Group Chat" : "New Direct Message")
            }
            .padding(.horizontal, 12).padding(.top, 12).padding(.bottom, 10)
            // "Finish setting up" (desktop OnboardingChecklist), for a freshly onboarded account.
            if !groups { FinishSettingUpCard(onOpenSecurity: onSettings) }
            if let me = Core.shared.me, !groups, !query.trimmingCharacters(in: .whitespaces).isEmpty,
               let myName = Core.shared.engine.userName(userId: me), myName.localizedCaseInsensitiveContains(query.trimmingCharacters(in: .whitespaces)),
               !items.contains(where: { $0.isSelf }) {
                // "Message yourself" (desktop selfMatchesQuery): offered while searching for your own name.
                Button {
                    Task { if let c = try? await Core.shared.engine.openDm(userId: me) { query = ""; onOpen(c) } }
                } label: {
                    HStack(spacing: 11) {
                        ClAvatar(id: me, name: myName, size: 36)
                        VStack(alignment: .leading, spacing: 0) {
                            ClText("\(myName) (You)", Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 14, lineHeight: 17.5, tracking: 0), color: Cl.Colors.muted, lines: 1)
                            ClText("Message yourself", Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 12, lineHeight: 15, tracking: 0), color: Cl.Colors.faint, lines: 1)
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }.padding(.horizontal, 18).padding(.vertical, 9).contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
            if display == .skeleton { HomeSkeletonRows() }
            if shown.isEmpty && display != .blank && display != .skeleton {
                ClEmptyState(title: groups ? "No group chats" : "No direct messages",
                             body_: groups ? "Create or join a group from Friends." : "Add a friend to start messaging. It’s all encrypted before it leaves this phone.") {
                    ClButton(groups ? "New group" : "New message", size: .sm, action: onNew)
                }
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    ForEach(Array(shown.enumerated()), id: \.element.0.id) { i, pair in ClTracked {
                        let (c, name) = pair
                        let b = bucketOf(isoMs(c.activityAt), now: now)
                        let prev = i > 0 ? bucketOf(isoMs(shown[i - 1].0.activityAt), now: now) : nil
                        if b != prev && !(i == 0 && b == 0) {
                            ClText(bucketLabel(b, now: now), Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 10.5, lineHeight: 13, tracking: 0.84), tone: .tertiary, uppercase: true)
                                .padding(.horizontal, 6).padding(.top, 10).padding(.bottom, 4)
                                // Egg (desktop EggSeen): the "ancient" divider scrolled into the chat list.
                                .onAppear { if b == 5 { Eggs.found("ancient-chats") } }
                        }
                        ConversationRow(c: c, name: name, draft: drafts[c.id], person: c.otherUserId.flatMap { id in friends?.accepted.first { $0.userId == id } },
                                        isFriend: c.otherUserId.map { id in friends?.accepted.contains { $0.userId == id } ?? false } ?? false,
                                        isBlocked: c.otherUserId.map { id in friends?.blocked.contains { $0.userId == id } ?? false } ?? false,
                                        typing: typing.contains(c.id), modeTick: modeTick, onModeChanged: onModeChanged,
                                        onOpen: { onOpen(c) }, onManage: { settingsFor = IdConv(c: c) }, onClose: { closeFor = IdConv(c: c) },
                                        onAddToGroup: { addToGroupFor = IdConv(c: c) }, onInvite: { inviteFor = IdConv(c: c) }, onReport: { reportFor = IdConv(c: c) },
                                        onBlock: { confirmFor = (IdConv(c: c), true) }, onUnfriend: { confirmFor = (IdConv(c: c), false) },
                                        onUnblock: { if let u = c.otherUserId { Task { do { try await Core.shared.engine.setBlocked(userId: u, blocked: false) } catch { notice = "Unblock Failed" }; onFriendsChanged() } } })
                            .transition(.opacity)
                    }}
                }
                // perf wiring: once the list has been idle a moment, warm the first rows' chats on a worker (ThreadPrefetch is memory-only and
                // coalesces repeats), so even the first tap of a launch finds the page's rows ready. Nothing here waits on or animates with it.
                .task {
                    let ids = shown.prefix(6).map { $0.0.id }
                    let top = groups ? nil : shown.first?.0
                    try? await Task.sleep(nanoseconds: 1_200_000_000)
                    for id in ids { if Task.isCancelled { return }; ThreadPrefetch.warm(conversationId: id) }
                    // perf-f: once per launch, a moment later, the top chat's page is built off screen and dropped (Swift / SwiftUI's one-time setup
                    // for a chat page is paid here, at idle, instead of inside the first tap of the launch). Never while a finger is down.
                    try? await Task.sleep(nanoseconds: 600_000_000)
                    if !Task.isCancelled, let top { ThreadNav.shared.idleWarm(top) }
                }
                // A chat that gets a message glides to the top; new chats fade in, closed ones out.
                .animation(ClPageMotion.settle(velocity: 0), value: shown.map { $0.0.id })
                // smooth-ios: that glide is a SwiftUI spring, which asks the display for no particular rate; hold 120 Hz for its length (the
                // same pulse ThreadView's programmatic glides use). With no finger down it would otherwise run at whatever rate the panel idles at.
                .onChange(of: shown.map { $0.0.id }) { _ in FrameRateBoost.shared.pulse(ClPageMotion.settleSeconds) }
                .padding(.horizontal, 8).padding(.top, 2)
                .padding(.bottom, bottom)
                // ios-jank: off the main thread (it was a synchronous core read on every appear of each of the two chat pages).
                .task { let d = await engineIO { Dictionary(Core.shared.engine.draftPreviews().map { ($0.conversationId, $0.text) }, uniquingKeysWith: { a, _ in a }) }; if d != drafts { drafts = d } }
            }
        }
        .sheet(item: $settingsFor) { x in ClPopupHost {
            GroupSettingsSheet(conversation: x.c, onDismiss: { settingsFor = nil }, onLeave: { settingsFor = nil; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { closeFor = x } })
        } }
        .sheet(item: $addToGroupFor) { x in ClPopupHost { AddToGroupSheet(userId: x.c.otherUserId ?? "", name: conversationTitle(x.c), onDismiss: { addToGroupFor = nil }).presentationDetents([.medium, .large]) } }
        .sheet(item: $inviteFor) { x in ClPopupHost { InviteToServerSheet(userId: x.c.otherUserId ?? "", name: conversationTitle(x.c), onDismiss: { inviteFor = nil }).presentationDetents([.medium, .large]) } }
        .sheet(item: $reportFor) { x in ClPopupHost { ReportSheet(userId: x.c.otherUserId ?? "", username: conversationTitle(x.c), onDone: { reportFor = nil }) } }
        .alert(confirmFor.map { $0.1 ? "Block \(conversationTitle($0.0.c))?" : "Remove \(conversationTitle($0.0.c)) as a friend?" } ?? "", isPresented: Binding(get: { confirmFor != nil }, set: { if !$0 { confirmFor = nil } })) {
            Button("Cancel", role: .cancel) {}
            Button(confirmFor?.1 == true ? "Block" : "Remove", role: .destructive) {
                if let (x, block) = confirmFor, let u = x.c.otherUserId {
                    Task {
                        do { if block { try await Core.shared.engine.setBlocked(userId: u, blocked: true) } else { try await Core.shared.engine.removeFriend(userId: u) } }
                        catch { notice = block ? "Block Failed" : "Remove Failed" }
                        onFriendsChanged()
                    }
                }
            }
        } message: {
            Text(confirmFor?.1 == true ? "They are removed from your friends and cut off from you.\n\n• Can’t message you or send friend requests, even in shared groups\n• They aren’t notified that you blocked them" : "They stay in your chat history, but you stop being friends.")
        }
        .overlay(alignment: .bottom) { if let n = notice { ClText(n, Cl.Roles.rowSub).padding(.horizontal, 14).padding(.vertical, 10).background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 12)).padding(.bottom, bottom).task { try? await Task.sleep(nanoseconds: 3_000_000_000); notice = nil } } }
        .sheet(item: $closeFor) { x in ClPopupHost {
            CloseChatSheet(conversation: x.c, onDismiss: { closeFor = nil }, onDone: { closeFor = nil }).clHugSheet()
        } }
    }
}

struct IdConv: Identifiable { let c: ConversationFfi; var id: String { c.id } }

private struct ConversationRow: View {
    let c: ConversationFfi
    let name: String
    var draft: String? = nil
    var person: PersonFfi? = nil
    var isFriend = false
    var isBlocked = false
    var typing = false
    var modeTick = 0
    var onModeChanged: () -> Void = {}
    @State private var notifMode = ""
    let onOpen: () -> Void
    let onManage: () -> Void
    let onClose: () -> Void
    var onAddToGroup: () -> Void = {}
    var onInvite: () -> Void = {}
    var onReport: () -> Void = {}
    var onBlock: () -> Void = {}
    var onUnfriend: () -> Void = {}
    var onUnblock: () -> Void = {}

    private func presence(_ s: String) -> ClPresence { clPresenceOf(s) }

    var body: some View {
        let _ = DevPerfOnce.once("home.row.body(first)")
        let unread = Int(c.unread)
        let mentions = Int(c.mentionCount)
        let _ = modeTick
        let mode = notifMode.isEmpty ? c.notifMode : notifMode
        let muted = mode == "none"
        let isDm = c.kind != "group" && c.otherUserId != nil && !c.isSelf
        let other: String? = isDm ? c.otherUserId : nil
        let bright = (unread > 0 && !muted) || mentions > 0
        let custom = StatusEmoji.plain(person?.customEmoji, person?.customText) ?? ""
        let statusLine: String? = {
            guard isDm else { return nil }
            if !custom.isEmpty { return custom }
            if let g = person?.game, person?.onMobile == false, person?.status != "offline" { return "Playing \(g)" }
            if person?.status != "offline" { return FriendActivityStore.shared.get(c.otherUserId)?.line }
            return nil
        }()
        Button(action: onOpen) {
            HStack(spacing: 11) {
                ClAvatar(id: c.otherUserId ?? c.id, name: name, size: 36, status: isDm ? presence(person?.status ?? "offline") : nil, surface: Cl.Colors.abyss, onMobile: isDm && person?.onMobile == true, playing: isDm && person?.game != nil && person?.status != "offline")
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 4) {
                        ClText(name, Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 14, lineHeight: 17.5, tracking: 0), color: Cl.Colors.muted, lines: 1)
                        if isDm { StatusLine(emoji: person?.customEmoji, text: person?.customText, fallback: statusLine, size: 13) { ClText($0, Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 11, lineHeight: 14, tracking: 0), color: Cl.Colors.faint, lines: 1) }.frame(maxWidth: 120, alignment: .leading) }
                        if c.unverified { ClIconView(icon: .warning, size: 12, color: Cl.Colors.flash, strokeWidth: 2.5) }
                    }
                    if typing {
                        ClText("Typing...", Cl.TypeRole(postScriptName: "Nunito-Italic", size: 12, lineHeight: 15, tracking: 0), color: Cl.Colors.lume, lines: 1)
                    } else {
                        if c.lastStatus == "failed" && draft == nil {
                            // Desktop's red "!" for a message that never went out, on the row.
                            HStack(spacing: 5) {
                                Text("!").font(.custom("Nunito-ExtraBold", fixedSize: 10)).foregroundStyle(Cl.Colors.onFlash).frame(width: 14, height: 14).background(Cl.Colors.flash, in: Circle())
                                ClText("Not delivered", Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 12, lineHeight: 15, tracking: 0), color: Cl.Colors.flash, lines: 1)
                            }
                        } else {
                            PreviewOrDraft(draft: draft, preview: c.preview ?? (c.kind == "group" ? "Group Chat" : "Direct Message"), role: Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 12, lineHeight: 15, tracking: 0), color: bright ? Cl.Colors.muted : Cl.Colors.faint)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.trailing, 4)
                if mentions > 0 {
                    ClIconView(icon: .mention, size: 11, color: Cl.Colors.onGlow, strokeWidth: 2.6)
                        .frame(width: 20, height: 20).background(Cl.Colors.glow, in: Circle())
                } else if unread > 0 && !muted {
                    Text(unread > 99 ? "99+" : "\(unread)")
                        .font(.custom("Nunito-ExtraBold", fixedSize: 10.5)).foregroundStyle(Cl.Colors.onFlash)
                        .padding(.horizontal, 5).frame(minWidth: 19, minHeight: 19)
                        .background(Cl.Colors.flash, in: Capsule())
                }
            }
            .padding(.horizontal, 10).padding(.vertical, 9)
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        // perf wiring: same look as `.plain`; touch-down (not tap-up) starts the chat's first-frame read on a worker, and (perf-f) builds its page
        // off screen while the finger is down, so the tap only slides a finished page in. A press that does not open drops it.
        .buttonStyle(PressWarmStyle(onPress: { ThreadNav.shared.pressBegan(c) }, onRelease: { ThreadNav.shared.pressEnded(c.id) }))
        // perf-f: the press above only begins ~150 ms into a hold (the scroll view waits to rule out a scroll), i.e. at touch-up for a normal tap;
        // the real touch-down comes from `PressAhead`, which finds this row by the frame it reports here.
        .modifier(ChatRowFrame(c: c))
        .contextMenu {
            if let other { Button { ProfileNav.shared.open(other) } label: { Label("View Profile", systemImage: "person") } }
            if other != nil { Button(action: onAddToGroup) { Label("Add to Group Chat", systemImage: "person.2") } }
            if isFriend { Button(action: onInvite) { Label("Invite to Server", systemImage: "person.badge.plus") } }
            Button { Core.shared.engine.markRead(conversationId: c.id) } label: { Label("Mark as Read", systemImage: "checkmark") }.disabled(unread == 0 && mentions == 0)
            Button { UIPasteboard.general.string = c.id } label: { Label("Copy ID", systemImage: "link") }
            // Per-chat notification level (desktop: All Messages / @Mentions Only / Mute); hidden for the self chat.
            if !c.isSelf {
                Menu {
                    ForEach([("all", "All Messages"), ("mentions", "@Mentions Only")], id: \.0) { m, label in
                        // Picking a level while muted also ends the mute (the saved level was kept underneath it).
                        Button { try? Core.shared.engine.setChatNotifMode(conversationId: c.id, mode: m); notifMode = m; onModeChanged() } label: {
                            if mode == m { Label(label, systemImage: "checkmark") } else { Text(label) }
                        }
                    }
                    // Timed mute: the same durations and wording as channels, one shared record that follows the account to
                    // the other devices (docs/specs/mute-sync.md). Muted -> "Unmute <noun>" + "Muted until 3:45 PM".
                    muteMenuItems(id: c.id, noun: c.kind == "group" ? "Group" : "Conversation", onChange: { notifMode = ""; onModeChanged() })
                } label: { Label("Notifications", systemImage: "bell") }
            }
            if c.kind == "group" { Button(action: onManage) { Label("Manage Group", systemImage: "gearshape") } }
            if isFriend && other != nil { Button(role: .destructive, action: onUnfriend) { Label("Remove Friend", systemImage: "person.badge.minus") } }
            if other != nil && !isBlocked { Button(role: .destructive, action: onBlock) { Label("Block", systemImage: "nosign") } }
            if other != nil && isBlocked { Button(action: onUnblock) { Label("Unblock", systemImage: "nosign") } }
            if other != nil { Button(role: .destructive, action: onReport) { Label("Report User", systemImage: "flag") } }
            Button(role: .destructive, action: onClose) { Label(c.kind == "group" ? "Leave Group" : "Close / Delete", systemImage: c.kind == "group" ? "rectangle.portrait.and.arrow.right" : "trash") }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(name)\(c.unverified ? ", identity key unverified" : "")\(c.lastStatus == "failed" ? ". Last message not delivered" : "")\(typing ? ". Typing" : (c.preview.map { ". " + $0 } ?? ""))\(mentions > 0 ? ". You were mentioned" : (unread > 0 && !muted ? ". \(unread) unread" : ""))")
    }
}


/// ios-home-async: placeholder chat rows for a cold launch whose first read takes longer than the grace (built from the same tokens as the
/// rows). They pulse like `GifSkeleton`; Reduce Motion / still mode = no animation.
private struct HomeSkeletonRows: View {
    @ClReduceMotion private var reduce
    @State private var on = false
    var body: some View {
        VStack(spacing: 2) {
            ForEach(0..<7, id: \.self) { i in
                HStack(spacing: 11) {
                    Circle().fill(Cl.Colors.surface).frame(width: 44, height: 44)
                    VStack(alignment: .leading, spacing: 7) {
                        RoundedRectangle(cornerRadius: 5).fill(Cl.Colors.surface).frame(width: [150, 120, 170, 105][i % 4], height: 11)
                        RoundedRectangle(cornerRadius: 4).fill(Cl.Colors.surface).frame(width: [220, 190, 160, 240][i % 4], height: 9)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 18).padding(.vertical, 9)
                .opacity(reduce || ClStill.on ? 1 : (on ? 1 : 0.55))
            }
        }
        .frame(maxWidth: .infinity, alignment: .top)
        .onAppear { if !reduce && !ClStill.on { withAnimation(.easeInOut(duration: 0.8).repeatForever(autoreverses: true)) { on = true } } }
        .accessibilityElement(children: .ignore).accessibilityLabel("Loading chats")
    }
}

/// perf-a F1: what Home needs for its FIRST body, read on a worker the instant the engine is open (`Core.init`), in parallel with
/// SwiftUI building the app root. The chat list and the friends list land here under a lock; `HomeListModel` / `HomeView` pick them up
/// synchronously in their first body (no main-thread core call, nothing to wait for), so the first frame already has rows.
/// Read-only copy in memory; nothing is written anywhere. A result for another account is never used.
struct ServersSnapshot: @unchecked Sendable { let servers: [ServerFfi]?; let rail: [RailItemFfi]; let selected: String? }

final class HomePrefetch: @unchecked Sendable {
    static let shared = HomePrefetch()
    private let lock = NSLock()
    private var account: String?
    private var chats: [ConversationFfi]?
    private var friendList: FriendsFfi?
    private var marker: String??          // onboarding marker step (.some(nil) = read, no marker)
    private var setupVerified: Bool?
    private var serversSnap: ServersSnapshot?
    private var started = false

    /// Called once from `Core.init` with the real engine. Returns at once.
    func start(engine: ClEngine) {
        lock.lock(); if started { lock.unlock(); return }; started = true; lock.unlock()
        Task.detached(priority: .userInitiated) { [self] in
            #if DEBUG
            DevPerf.mark("home.prefetch.start")
            #endif
            guard let uid = engine.userId() else { return }   // not signed in: nothing for Home to show
            let c = engine.conversations()
            let f = engine.friends()
            let m = engine.onboardingMarker()?.step
            let v = engine.setting(key: SetupGatePlan.verifiedKey(uid)) != nil
            // perf wiring: the Servers page's first frame (list, rail, last selected) is read here too, on this worker, so its @State
            // initializers do no core call on the main thread.
            let snap = ServersSnapshot(servers: engine.servers(), rail: engine.railLayout(), selected: engine.setting(key: lastServerKey))
            lock.lock(); account = uid; chats = c; friendList = f; marker = .some(m); setupVerified = v; serversSnap = snap; lock.unlock()
            #if DEBUG
            DevPerf.mark("home.prefetch.done")
            #endif
        }
    }

    /// The chat list, once: taken (and forgotten) by `HomeListModel`.
    func takeChats() -> (account: String, items: [ConversationFfi])? {
        lock.lock(); defer { lock.unlock() }
        guard let a = account, let c = chats else { return nil }
        chats = nil
        return (a, c)
    }

    /// The Servers page's first-frame data when the prefetch has it for this account (kept; the page's `.task` re-reads on a worker).
    func serversIfReady() -> ServersSnapshot? {
        lock.lock(); defer { lock.unlock() }
        guard let a = account, a == Core.shared.me else { return nil }
        return serversSnap
    }

    /// The friends list when the prefetch has it (kept: Home and the Friends page both seed from it).
    func friendsIfReady() -> FriendsFfi? { lock.lock(); defer { lock.unlock() }; return friendList }

    /// The first-run gate's two local facts for `uid`, when the prefetch has them for that account: (marker step, setup verified).
    func setupFacts(for uid: String?) -> (marker: String?, verified: Bool)? {
        lock.lock(); defer { lock.unlock() }
        guard let uid, account == uid, let m = marker, let v = setupVerified else { return nil }
        return (m, v)
    }
}

/// perf-a F2: which of Home's four pages are built. Only the page Home opens on is built in the first frame; a page is built when a drag or
/// a tap gets within one page of it, or at idle shortly after the first frame, whichever comes first. Once built it stays built (the page
/// keeps its scroll position, search text and selection). `@Published` only changes when a page is added (at most three times).
final class HomePageBuild: ObservableObject {
    static let shared = HomePageBuild()
    @Published private(set) var built: Set<Int> = [homeDefaultPage]
    private var idleScheduled = false

    func ensure(_ i: Int) {
        guard i >= 0, i < navPages.count, !built.contains(i) else { return }
        built.insert(i)
    }

    /// Called per position write: the two pages the strip is between (and a settle's target) are built before they come on screen.
    func near(_ position: CGFloat) {
        guard position.isFinite else { return }
        let lo = Int(position.rounded(.down))
        ensure(lo); if CGFloat(lo) != position { ensure(lo + 1) }
    }

    /// After the first frame: build the rest one per run-loop turn, staggered, so no single frame pays for all of them.
    func buildRestAtIdle() {
        guard !idleScheduled else { return }
        idleScheduled = true
        let rest = (0..<navPages.count).filter { !built.contains($0) }.sorted { abs($0 - homeDefaultPage) < abs($1 - homeDefaultPage) }
        for (n, i) in rest.enumerated() {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6 + 0.3 * Double(n)) { [weak self] in self?.ensure(i) }
        }
    }
}

/// A page slot: empty until `HomePageBuild` says the page is built, then the real page for good.
private struct LazyHomePage<Content: View>: View {
    let index: Int
    @ObservedObject private var build = HomePageBuild.shared
    @ViewBuilder let content: () -> Content
    var body: some View {
        if build.built.contains(index) { content() } else { Color.clear }
    }
}

/// ios-home-async: Home's chat list, read off the main thread. One instance for the app session, so the last list survives Home
/// disappearing and reappearing (a thread opened over it, a settings page); it is NEVER written to disk. `HomeListPlan` holds the rules.
/// perf-a F1: the first list comes from `HomePrefetch` (read at engine open), so Home's first body already has rows.
@MainActor final class HomeListModel: ObservableObject {
    static let shared = HomeListModel()
    private var plan = HomeListPlan<ConversationFfi>()
    /// nav-ios: bumped whenever the rows on screen change (a read that landed with a different list, the prefetch, a reset).
    private(set) var version = 0
    private var split: (v: Int, dms: HomeRows, groups: HomeRows)?
    /// DMs or groups of the current list, split once per version.
    func rows(groups g: Bool) -> HomeRows {
        let it = items
        if split?.v != version {
            split = (version, HomeRows(version: version, rows: it.filter { $0.kind != "group" }), HomeRows(version: version, rows: it.filter { $0.kind == "group" }))
        }
        return g ? split!.groups : split!.dms
    }
    var items: [ConversationFfi] { validate(); adoptPrefetch(); return plan.items ?? [] }
    var display: HomeListPlan<ConversationFfi>.Display { validate(); adoptPrefetch(); return plan.display }
    /// The list on screen came from the launch prefetch and has not been confirmed by a read of its own yet.
    private var primed = false

    /// A remembered list belongs to one account: after a sign-out / account switch it is dropped, never shown to the next account.
    private func validate() {
        if let o = plan.owner, o != Core.shared.me { plan.reset(); graceRunning = false; primed = false; version += 1 }
    }

    /// Cold start: take the list the prefetch already read (once). No core call here; the account check uses the cached id.
    private func adoptPrefetch() {
        guard plan.items == nil, !plan.inFlight, let p = HomePrefetch.shared.takeChats(), p.account == Core.shared.me else { return }
        let t = plan.begin()
        _ = plan.finish(token: t, result: p.items, account: p.account)
        version += 1
        primed = true
        #if DEBUG
        DevPerf.mark("home.list.primed rows=\(p.items.count)")
        #endif
    }

    /// Home appeared. A primed list is confirmed by a read AFTER the first frames (it can only differ if an event slipped in before Home
    /// listened); anything else reads now, as before.
    func homeAppeared() {
        adoptPrefetch()
        if plan.items == nil { reload(); startGraceIfCold(); return }
        if primed {
            primed = false
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in self?.reload() }
        } else { reload() }
    }

    /// Ask for a fresh list: starts a read on a worker now, or folds into the one already running.
    func reload() {
        guard plan.request() else { return }
        start()
    }

    private func start() {
        let token = plan.begin()
        let account = Core.shared.me
        Task { [weak self] in
            #if DEBUG
            // DEV ONLY: `SIMCTL_CHILD_CL_DEV_HOME_LOAD_MS=3000` makes each read take that much longer (screenshots of the skeleton / warm-while-loading).
            if let ms = ProcessInfo.processInfo.environment["CL_DEV_HOME_LOAD_MS"].flatMap({ UInt64($0) }) { try? await Task.sleep(nanoseconds: ms * 1_000_000) }
            #endif
            let old = self?.plan.items
            let oldSplit = self?.split, oldVersion = self?.version
            // nav-ios: the compare with the list on screen, and the DM / group split, run on the worker too (the compare walked every field
            // of every row on the main thread). A list whose rows did not change keeps its HomeRows, so SwiftUI skips it.
            let r = await engineIO { () -> HomeRead in
                let r = Core.shared.engine.conversations()
                let d = r.filter { $0.kind != "group" }, g = r.filter { $0.kind == "group" }
                return HomeRead(rows: r, equal: old == r, dms: d, groups: g, dmsSame: oldSplit.map { $0.dms.rows == d } ?? false, groupsSame: oldSplit.map { $0.groups.rows == g } ?? false)
            }
            guard let self else { return }
            let result = r.rows
            // An identical list changes nothing on screen: skip the publish (every page's body re-runs on it).
            let same = r.equal && self.plan.items == old && self.plan.owner == account
            let out = self.plan.finish(token: token, result: result, account: account)
            if out.shown && !same {
                self.version += 1
                if let os = oldSplit, oldVersion.map({ $0 + 1 }) == self.version {
                    self.split = (self.version, r.dmsSame ? os.dms : HomeRows(version: self.version, rows: r.dms), r.groupsSame ? os.groups : HomeRows(version: self.version, rows: r.groups))
                }
                self.objectWillChange.send()
            }
            if out.readAgain { self.start() }
        }
    }

    /// Cold start (nothing remembered): blank for ~150 ms, then skeleton rows if the read is still running.
    func startGraceIfCold() {
        guard plan.items == nil, !plan.graceElapsed, !graceRunning else { return }
        graceRunning = true
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(HomeListPlan<ConversationFfi>.graceSeconds * 1_000_000_000))
            guard let self else { return }
            self.graceRunning = false
            if self.plan.items == nil { self.plan.graceDone(); self.objectWillChange.send() }
        }
    }
    private var graceRunning = false

    /// Sign-out / account end: forget the list (reads in flight can no longer land).
    func reset() { plan.reset(); graceRunning = false; primed = false; version += 1; objectWillChange.send() }
}

/// nav-ios: one Home list's rows tagged with the list version. Equal when the version is: every change to the rows bumps it (HomeListModel).
struct HomeRows: Equatable {
    let version: Int
    let rows: [ConversationFfi]
    static func == (a: HomeRows, b: HomeRows) -> Bool { a.version == b.version && a.rows.count == b.rows.count }
}

/// nav-ios: one Home read, split and compared off the main thread (HomeListModel.start).
struct HomeRead: Sendable {
    let rows: [ConversationFfi]
    let equal: Bool
    let dms: [ConversationFfi]
    let groups: [ConversationFfi]
    let dmsSame: Bool
    let groupsSame: Bool
}
