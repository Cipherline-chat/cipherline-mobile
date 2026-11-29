import SwiftUI

// Desktop `ProfileFullView`'s tabs on iOS — twin of Android `ProfileTabsView.kt`:
// Overview · Achievements · Mutual friends · Mutual servers · Integrations. Which tabs show:
//   Achievements  your own profile, or anyone with unlocks or a level
//   Mutual …      anyone but you (counts once loaded)
//   Integrations  your own profile, or anyone with a connected account / Steam / Spotify showcase
// Data comes through the Rust core (cl_sync::profile_tabs; validated there).
// iOS: written blind — it has not been built or run (the Mac was unreachable).

enum ProfileTab: String, CaseIterable, Identifiable {
    case overview = "Overview", achievements = "Achievements", friends = "Mutual friends", servers = "Mutual servers", integrations = "Integrations"
    var id: String { rawValue }
}

/// A tab's data: still loading, loaded, or the read failed (with a retry).
enum ProfileLoad<T> {
    case loading
    case ready(T)
    case failed(String)
    var value: T? { if case let .ready(v) = self { return v }; return nil }
}

/// The scrollable tab row: 48 pt targets, counts like desktop's `pfp-tab-n`, VoiceOver tabs.
/// ios-profile item 2: the row has NO fill of its own — it sits on the profile page (the theme gradient or the plain abyss),
/// like desktop's `.pfp-tabs` (transparent, a hairline under it) and Android's `profileBackdrop`. It used to paint a flat
/// `ClDark.Colors.abyss`, a dark band across every themed profile. Chips and the hairline use the profile's own tokens
/// (`profileCardFill` / `profileBorder`). Where it must be opaque (pinned over scrolled content) the caller puts
/// `ProfileBackdropSlice` behind it. ios-profile item 3: ONE underline slides with the pager's fractional `position`.
/// profile-swipe: the row observes the pager's tab (`nearest` changes at the halfway point only); the underline alone observes the
/// per-frame position (`ProfileTabUnderline`), so a swipe frame re-runs one small view, not the row.
struct ProfileSectionTabBar: View {
    let tabs: [ProfileTab]
    @ObservedObject var pager: ProfilePager
    let counts: [ProfileTab: Int]
    let onTab: (ProfileTab) -> Void
    @Environment(\.profileLook) private var look
    @ClReduceMotion private var reduceMotion
    @State private var spans: [ProfileTab: CGRect] = [:]

    private var shown: ProfileTab { tabs.isEmpty ? .overview : tabs[PagerSettle.clamp(pager.nearest, tabs.count)] }

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 2) {
                        ForEach(tabs) { t in
                            let on = t == shown
                            Button { onTab(t) } label: {
                                HStack(spacing: 6) {
                                    ClText(t.rawValue, Cl.Roles.label, tone: on ? .accent : .secondary, lines: 1)
                                    if let n = counts[t] {
                                        ClText("\(n)", Cl.Roles.caption, tone: on ? .accent : .tertiary, lines: 1)
                                            .padding(.horizontal, 7).padding(.vertical, 1)
                                            .background(on ? ClDark.Colors.lume.opacity(0.18) : profileCardFill(look), in: Capsule())
                                    }
                                }
                                .padding(.vertical, 12).padding(.bottom, 2)
                                .padding(.horizontal, 12)
                                .frame(minHeight: 48)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .background(GeometryReader { g in Color.clear.preference(key: TabSpanKey.self, value: [t: g.frame(in: .named("pfTabRow"))]) })
                            .id(t)
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(t.rawValue + (counts[t].map { ", \($0)" } ?? ""))
                            .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
                            .accessibilityHint("Tab")
                        }
                    }
                    .padding(.horizontal, 10)
                    .coordinateSpace(name: "pfTabRow")
                    .onPreferenceChange(TabSpanKey.self) { spans = $0 }
                    .overlay(alignment: .bottomLeading) {
                        // The selected tab's underline: one bar that moves between tabs with the pager (not one per tab).
                        let s = tabs.compactMap { spans[$0] }.map { (x: $0.minX + 12, w: max($0.width - 24, 0)) }
                        if s.count == tabs.count { ProfileTabUnderline(motion: pager.motion, spans: s) }
                    }
                }
                .onChange(of: shown) { t in
                    if reduceMotion { proxy.scrollTo(t, anchor: .center) } else { withAnimation(.easeOut(duration: 0.25)) { proxy.scrollTo(t, anchor: .center) } }
                }
            }
            Rectangle().fill(profileBorder(look)).frame(height: 1)
        }
    }
}

/// The underline at the pager's fractional position (per frame: one rectangle's frame and offset).
private struct ProfileTabUnderline: View {
    @ObservedObject var motion: ProfilePagerMotion
    let spans: [(x: CGFloat, w: CGFloat)]
    var body: some View {
        if let u = ProfileTabMath.indicator(spans: spans, position: motion.position) {
            RoundedRectangle(cornerRadius: 1).fill(ClDark.Colors.lume)
                .frame(width: u.w, height: 2)
                .offset(x: u.x)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

private struct TabSpanKey: PreferenceKey {
    static var defaultValue: [ProfileTab: CGRect] = [:]
    static func reduce(value: inout [ProfileTab: CGRect], nextValue: () -> [ProfileTab: CGRect]) { value.merge(nextValue()) { $1 } }
}

/// The profile page's backdrop behind an opaque bar (the pinned name + tab row): the slice of the SAME full-screen gradient
/// that lies behind it, so the bar has no seam against the page (Android `profileBackdrop`). No theme: the plain abyss.
struct ProfileBackdropSlice: View {
    let look: ProfileLook?
    var body: some View {
        if let look {
            GeometryReader { g in
                let f = g.frame(in: .global)
                let screen = UIScreen.main.bounds
                let w = max(f.width, 1), h = max(f.height, 1)
                // The page gradient is drawn over the whole screen (it ignores the safe areas): this box is `f.minY` down it.
                let l = profileGradientLine(w: Double(screen.width), h: Double(screen.height), offsetY: Double(f.minY))
                LinearGradient(colors: [look.from, look.to],
                               startPoint: UnitPoint(x: (l[0] - Double(f.minX)) / Double(w), y: l[1] / Double(h)),
                               endPoint: UnitPoint(x: (l[2] - Double(f.minX)) / Double(w), y: l[3] / Double(h)))
            }
        } else {
            ClDark.Colors.abyss
        }
    }
}

/// A hairline on a profile: a faint white line over a theme, else the plain border.
func profileBorder(_ look: ProfileLook?) -> Color { look != nil ? Color.white.opacity(0.12) : ClDark.Colors.border }

/// profile-swipe: the profile's tab panels as a horizontal pager driven by the ONE window pan (`SwipeCenter`), like the Home pager.
/// Owner (2026-11-26): "when swiping left and right through the tabs on someone's profile on ios it is broken". It was a page-style
/// `TabView` inside the profile's vertical ScrollView, and on the simulator (docs/handoff/profile-swipe.md):
/// - every page carried a GeometryReader that wrote its x offset into @State on every frame, which re-ran the WHOLE ProfileView body
///   (header, effect layer, every panel — `MutualServersPanel` reads the core's server list in its body) per frame of a swipe;
/// - the pager's height followed that fractional position, so the TabView was resized mid-drag and re-snapped to its page;
/// - its paging scroll view raced the window pan: swipe-back had to special-case it, and edge swipes on a later tab paged instead
///   of going back.
/// Now the window pan decides (axis lock, then `ProfileTabMath.swipeOwner`): sideways on the pages = the tabs follow the finger 1:1 and
/// settle on a page (`PagerSettle`, the Home pager's commit rule and glide); rightward on the FIRST tab or from the screen edge = the
/// page's swipe-back. Vertical drags never start the pan, so the profile's ScrollView keeps them.
/// - Per frame only `ProfilePagerMotion.position` changes; it is observed by the strip (one offset) and the tab row's underline. The
///   pages are built by ProfileView and passed in as a value, so their bodies do not re-run during a swipe. No geometry readers:
///   the pager's width comes from the profile's existing GeometryReader, its height from `ProfilePagerLayout` (measured at layout).
/// - Reduce Motion: the panel cross-fades (`ClPageMotion.fade`); a sideways swipe changes tab on release by the same rule.
final class ProfilePagerMotion: ObservableObject {
    /// The fractional page on screen (1.4 = 40 % of the way from the second tab to the third).
    @Published fileprivate(set) var position: CGFloat = 0
}

final class ProfilePager: ObservableObject {
    /// The committed tab (the row's selection). Changes once per tap / release, never per frame.
    @Published private(set) var index = 0
    /// The page nearest the strip: the row's highlighted tab while a finger is between two (changes at the halfway point only).
    @Published private(set) var nearest = 0
    let motion = ProfilePagerMotion()
    private(set) var tabs: [ProfileTab] = [.overview]
    /// One page's width (set by the profile from its layout; not observed).
    var width: CGFloat = 1
    var reduce = false
    var position: CGFloat { motion.position }
    var current: ProfileTab { tabs[PagerSettle.clamp(index, tabs.count)] }

    private var dragStart: CGFloat = 0
    private var dragDx: CGFloat = 0
    private var link: CADisplayLink?
    private var settleFrom: CGFloat = 0
    private var settleTo: CGFloat = 0
    private var settleStart: CFTimeInterval = 0

    /// The profile's tabs (they grow as its data loads): the tab on screen stays on screen.
    func setTabs(_ t: [ProfileTab]) {
        let now = t.isEmpty ? [ProfileTab.overview] : t
        guard now != tabs else { return }
        let keep = current
        tabs = now
        jump(to: now.firstIndex(of: keep) ?? 0)
    }

    /// A tab tap or a link inside a panel: glide there (Reduce Motion: cross-fade).
    func go(_ t: ProfileTab) { if let i = tabs.firstIndex(of: t) { settle(to: i) } }

    // MARK: the window pan (SwipeCenter → TabPagerRegion hooks)
    func dragBegan() { stopSettle(); dragStart = position; dragDx = 0 }
    func dragChanged(_ dx: CGFloat) {
        dragDx = dx
        guard !reduce else { return }   // Reduce Motion: nothing moves under the finger; the release decides
        write(PagerSettle.rubberBand(dragStart - dx / max(width, 1), count: tabs.count))
    }
    func dragEnded(_ velocity: CGFloat) {
        let to = ProfileTabMath.release(start: dragStart, dx: dragDx, velocity: velocity, width: width, count: tabs.count)
        #if DEBUG
        if DevHooks.env["CL_DEV_TOUCHLOG"] != nil { NSLog("CL_PROFILETABS end start=%.3f dx=%.1f v=%.1f w=%.1f n=%d reduce=%d index=%d -> %d", dragStart, dragDx, velocity, width, tabs.count, reduce ? 1 : 0, index, to) }
        #endif
        settle(to: to)
    }

    /// Commit to page `i` and glide there at 80-120 Hz (one written position per display frame, as HomePager). Reduce Motion: at once,
    /// inside the cross-fade.
    func settle(to i: Int) {
        let page = PagerSettle.clamp(i, tabs.count)
        stopSettle()
        let target = CGFloat(page)
        if reduce {
            withAnimation(ClPageMotion.fade) { if index != page { index = page } }
            write(target)
            return
        }
        if index != page { index = page }
        if abs(position - target) < 0.001 || !position.isFinite { write(target); return }
        settleFrom = position; settleTo = target; settleStart = CACurrentMediaTime()
        link = ClFrameRate.link("profile-tabs") { [weak self] l in self?.step(l) }
    }

    private func jump(to i: Int) {
        stopSettle()
        let page = PagerSettle.clamp(i, tabs.count)
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) { index = page }
        write(CGFloat(page))
    }

    private func step(_ l: CADisplayLink) {
        let p = PagerEase.position(from: settleFrom, to: settleTo, elapsed: l.targetTimestamp - settleStart)
        write(p)
        if p == settleTo { stopSettle() }
    }

    func stopSettle() { link?.invalidate(); link = nil }

    private func write(_ p: CGFloat) {
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) {
            if motion.position != p { motion.position = p }
            let n = ProfileTabMath.nearest(p, count: tabs.count)
            if n != nearest { nearest = n }
        }
    }

    deinit { link?.invalidate() }
}

/// The pages side by side, one page wide; its height is the page on screen (the taller of two while between them), never below
/// `minHeight`. Measured here at layout time, so no page needs a geometry reader; `visible` changes only when a page boundary is crossed.
struct ProfilePagerLayout: Layout {
    let width: CGFloat
    let visible: ClosedRange<Int>
    let minHeight: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = max(width, 1)
        var h = minHeight
        for i in visible where subviews.indices.contains(i) {
            h = max(h, subviews[i].sizeThatFits(ProposedViewSize(width: w, height: nil)).height)
        }
        return CGSize(width: w, height: h)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let w = max(width, 1)
        for (i, s) in subviews.enumerated() {
            s.place(at: CGPoint(x: bounds.minX + CGFloat(i) * w, y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: w, height: nil))
        }
    }
}

struct ProfileTabPager<Page: View>: View {
    let pager: ProfilePager
    let tabs: [ProfileTab]
    let width: CGFloat
    let minHeight: CGFloat
    @ViewBuilder let page: (ProfileTab) -> Page
    @ClReduceMotion private var reduceMotion
    @Environment(\.pageMotion) private var enclosing

    var body: some View {
        Group {
            if reduceMotion {
                ProfilePagerFaded(pager: pager, minHeight: minHeight, page: page)
            } else {
                ProfilePagerStrip(motion: pager.motion, width: width, count: tabs.count, minHeight: minHeight) {
                    ForEach(Array(tabs.enumerated()), id: \.element) { i, t in page(t).modifier(ProfilePageOnScreen(pager: pager, index: i)) }
                }
            }
        }
        .frame(width: width, alignment: .topLeading)
        .clipped()
        .contentShape(Rectangle())
        // The region SwipeCenter pages: a plain UIView behind the pager, read only when a drag begins (no per-frame geometry).
        .background(TabPagerAnchor(page: enclosing, pager: pager))
        .onAppear { pager.width = width; pager.reduce = reduceMotion; pager.setTabs(tabs) }
        .onChange(of: width) { pager.width = $0 }
        .onChange(of: reduceMotion) { pager.reduce = $0 }
        .onChange(of: tabs) { pager.setTabs($0) }
    }
}

/// The moving part: one offset per frame. `content` is built by the profile and passed in, so a frame re-runs only this body.
private struct ProfilePagerStrip<Content: View>: View {
    @ObservedObject var motion: ProfilePagerMotion
    let width: CGFloat
    let count: Int
    let minHeight: CGFloat
    @ViewBuilder let content: Content
    var body: some View {
        ProfilePagerLayout(width: width, visible: PagerVisible.range(motion.position, count: count), minHeight: minHeight) { content }
            .offset(x: -motion.position * width)
    }
}

/// Only the committed page is reachable by touch and VoiceOver (the others sit off to the side, clipped).
/// The VoiceOver half only while VoiceOver runs: toggling `accessibilityHidden` on whole pages under an active accessibility client
/// cost 80-160 ms main-thread frames at the tab change on the simulator (XCUITest's AX), and without VoiceOver nothing reads it.
private struct ProfilePageOnScreen: ViewModifier {
    @ObservedObject var pager: ProfilePager
    let index: Int
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver
    func body(content: Content) -> some View {
        let on = pager.index == index
        content.allowsHitTesting(on).accessibilityHidden(voiceOver && !on)
    }
}

/// Reduce Motion: the committed panel alone, cross-faded on change.
private struct ProfilePagerFaded<Page: View>: View {
    @ObservedObject var pager: ProfilePager
    let minHeight: CGFloat
    let page: (ProfileTab) -> Page
    var body: some View {
        page(pager.current)
            .frame(maxWidth: .infinity, minHeight: minHeight, alignment: .topLeading)
            .id(pager.current)
            .transition(.opacity)
    }
}

/// A zero-cost UIKit marker for the pager's on-screen rect: SwipeCenter converts its bounds to the window when a drag begins.
private struct TabPagerAnchor: UIViewRepresentable {
    let page: PageMotion?
    let pager: ProfilePager
    func makeUIView(context: Context) -> UIView {
        let v = UIView(); v.isUserInteractionEnabled = false; v.backgroundColor = .clear
        context.coordinator.region.anchor = v
        update(context.coordinator.region)
        SwipeCenter.shared.addTabPager(context.coordinator.region)
        return v
    }
    func updateUIView(_ v: UIView, context: Context) { update(context.coordinator.region) }
    static func dismantleUIView(_ v: UIView, coordinator: Coordinator) { SwipeCenter.shared.removeTabPager(coordinator.region) }
    func makeCoordinator() -> Coordinator { Coordinator() }
    final class Coordinator { let region = TabPagerRegion() }
    private func update(_ r: TabPagerRegion) {
        r.page = page
        let p = pager
        r.takes = { rightward, startX in ProfileTabMath.swipeOwner(rightward: rightward, startX: startX, position: p.position) == .tabs }
        r.hooks = PagerHooks(began: { p.dragBegan() }, changed: { p.dragChanged($0) }, ended: { p.dragEnded($0) })
    }
}

/// Loading / error / empty lines shared by every tab (desktop `pfp-empty` / `pcd-error`).
struct ProfilePanelLoading: View {
    let text: String
    var body: some View {
        HStack(spacing: 10) { ProgressView().tint(ClDark.Colors.lume); ClText(text, Cl.Roles.body, tone: .tertiary) }
            .frame(maxWidth: .infinity).padding(.vertical, 24).accessibilityElement(children: .combine)
    }
}

struct ProfilePanelError: View {
    let text: String
    let onRetry: () -> Void
    var body: some View {
        VStack(spacing: 8) {
            ClIconView(icon: .warning, size: 22, color: ClDark.Colors.muted)
            ClText(text, Cl.Roles.body, tone: .secondary)
            ClButton("Try again", variant: .ghost, size: .sm, action: onRetry)
        }
        .frame(maxWidth: .infinity).padding(.vertical, 20)
    }
}

struct ProfilePanelEmpty: View {
    let text: String
    var body: some View { ClText(text, Cl.Roles.body, tone: .tertiary, align: .center).frame(maxWidth: .infinity).padding(.vertical, 24) }
}

// ── Mutual friends / servers (desktop `MutualsPanel`) ───────────────────────────────────────

private struct MutualRow<Leading: View>: View {
    let title: String
    let subtitle: String?
    let label: String
    @ViewBuilder let leading: () -> Leading
    let onTap: () -> Void
    var body: some View {
        Button(action: onTap) {
            HStack(spacing: 12) {
                leading()
                HStack(spacing: 6) {
                    ClText(title, Cl.Roles.rowTitle, lines: 1)
                    if let subtitle { ClText(subtitle, Cl.Roles.monoSm, tone: .tertiary, lines: 1) }
                }
                Spacer(minLength: 0)
                ClIconView(icon: .chevronRight, size: 18, color: ClDark.Colors.faint)
            }
            .padding(.horizontal, 6).padding(.vertical, 8)
            .frame(minHeight: 56)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isButton)
    }
}

struct MutualFriendsPanel: View {
    let state: ProfileLoad<MutualsFfi>
    let onRetry: () -> Void
    let onOpen: (String) -> Void
    var body: some View {
        switch state {
        case .loading: ProfilePanelLoading(text: "Loading…")
        case .failed: ProfilePanelError(text: "Couldn’t load mutual friends.", onRetry: onRetry)
        case let .ready(m):
            if m.friends.isEmpty { ProfilePanelEmpty(text: "No mutual friends yet.") } else {
                VStack(spacing: 0) {
                    ForEach(m.friends, id: \.userId) { f in
                        MutualRow(title: f.username, subtitle: f.discriminator.map { "#" + String(format: "%04d", $0) }, label: "\(f.username): open profile",
                                  leading: { ClAvatar(id: f.userId, name: f.username, size: 40) }, onTap: { onOpen(f.userId) })
                    }
                }
            }
        }
    }
}

struct MutualServersPanel: View {
    let state: ProfileLoad<MutualsFfi>
    let onRetry: () -> Void
    let onOpen: (String) -> Void
    var body: some View {
        switch state {
        case .loading: ProfilePanelLoading(text: "Loading…")
        case .failed: ProfilePanelError(text: "Couldn’t load mutual servers.", onRetry: onRetry)
        case let .ready(m):
            if m.servers.isEmpty { ProfilePanelEmpty(text: "No servers in common yet.") } else {
                let mine = Dictionary((Core.shared.engine.servers() ?? []).map { ($0.serverId, $0) }, uniquingKeysWith: { a, _ in a })
                VStack(spacing: 0) {
                    ForEach(m.servers, id: \.serverId) { s in
                        MutualRow(title: s.name, subtitle: nil, label: "\(s.name): go to server",
                                  leading: { ServerIconView(serverId: s.serverId, name: s.name, attachment: mine[s.serverId]?.iconAttachment, size: 40, radius: 12) },
                                  onTap: { onOpen(s.serverId) })
                    }
                }
            }
        }
    }
}

// ── Achievements (desktop `LevelProgress` + `AchievementsSheet`, embedded) ─────────────────

struct ProfileAchievementsPanel: View {
    let name: String
    let isSelf: Bool
    let level: Int?
    let serverPoints: Int?
    let eggCount: Int?
    let state: ProfileLoad<[(String, String?)]>
    let onRetry: () -> Void
    @State private var filter = ""

    private func tierLabel(_ t: String) -> String { t == "gold" ? "Gold" : t == "silver" ? "Silver" : "Bronze" }
    private func rank(_ t: String) -> Int { t == "gold" ? 3 : t == "silver" ? 2 : 1 }

    var body: some View {
        let unlocked = state.value
        let months = Dictionary((unlocked ?? []).map { ($0.0, $0.1) }, uniquingKeysWith: { a, _ in a })
        VStack(alignment: .leading, spacing: 14) {
            if let level {
                let m = profileLevelProgress(level: UInt64(level), serverPoints: serverPoints.map { UInt64($0) }, unlockedIds: unlocked?.map { $0.0 }, eggCount: UInt64(eggCount ?? 0))
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 10) {
                        ClText("\(m.level)", Cl.Roles.rowTitle).frame(width: 40, height: 40).overlay(Circle().stroke(ClDark.Colors.lume, lineWidth: 3))
                        ClText("Level \(m.level)" + (m.max ? " · Max" : ""), Cl.Roles.rowTitle).accessibilityAddTraits(.isHeader)
                        Spacer()
                        if let t = m.toGo { ClText(t, Cl.Roles.caption, tone: .accent) }
                    }
                    ClText(m.line, Cl.Roles.body, tone: .secondary)
                    GeometryReader { g in ZStack(alignment: .leading) { Capsule().fill(ClDark.Colors.deep); Capsule().fill(ClDark.Colors.lume).frame(width: g.size.width * m.fraction) } }.frame(height: 6)
                    let src = [unlocked.map { "\($0.count) achievement\($0.count == 1 ? "" : "s")" }, eggCount.flatMap { $0 > 0 ? "\($0) easter egg\($0 == 1 ? "" : "s") found" : nil }].compactMap { $0 }
                    if !src.isEmpty { ClText(src.joined(separator: "  ·  "), Cl.Roles.caption, tone: .secondary) }
                    ClText(m.how, Cl.Roles.caption, tone: .tertiary)
                }
                .padding(14).frame(maxWidth: .infinity, alignment: .leading)
                .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
                .accessibilityElement(children: .combine)
            } else {
                HStack(spacing: 12) {
                    ClIconView(icon: .lock, size: 18, color: ClDark.Colors.muted)
                    VStack(alignment: .leading) { ClText("Level not shared", Cl.Roles.rowTitle); ClText("\(name) doesn’t share their level with you.", Cl.Roles.caption, tone: .tertiary) }
                }
                .padding(14).frame(maxWidth: .infinity, alignment: .leading).background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            }
            HStack {
                ClText("Achievements", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).accessibilityAddTraits(.isHeader)
                Spacer()
                ClText("\(months.count) of \(achievements.count)", Cl.Roles.caption, tone: .tertiary)
            }
            switch state {
            case .loading: ProfilePanelLoading(text: "Loading achievements…")
            case .failed: ProfilePanelError(text: "Couldn’t load achievements right now.", onRetry: onRetry)
            case .ready:
                let f = filter.isEmpty ? (months.isEmpty && isSelf ? "locked" : "unlocked") : filter
                HStack(spacing: 0) {
                    ForEach([("unlocked", "Unlocked · \(months.count)"), ("locked", "Locked · \(achievements.count - months.count)")], id: \.0) { k, label in
                        Button { filter = k } label: {
                            ClText(label, Cl.Roles.label, tone: f == k ? .body : .tertiary, lines: 1)
                                .frame(maxWidth: .infinity, minHeight: 48)
                                .background(f == k ? ClDark.Colors.surface : .clear, in: RoundedRectangle(cornerRadius: 10))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(f == k ? [.isButton, .isSelected] : .isButton)
                    }
                }
                .padding(3).background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 12))
                let list = f == "unlocked"
                    ? achievements.filter { months[$0.id] != nil }.sorted { rank($0.tier) != rank($1.tier) ? rank($0.tier) > rank($1.tier) : ((months[$0.id] ?? nil) ?? "") > ((months[$1.id] ?? nil) ?? "") }
                    : achievements.filter { months[$0.id] == nil }.sorted { !$0.secret && $1.secret }
                if list.isEmpty {
                    ProfilePanelEmpty(text: f == "unlocked" ? (isSelf ? "Nothing unlocked yet. Check Locked to see what to aim for." : "Nothing unlocked yet.") : "Every achievement is unlocked.")
                } else {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(list) { a in
                            let on = months[a.id] != nil
                            let month = (months[a.id] ?? nil).map { formatYearMonth(ym: $0) }
                            let hidden = a.secret && !on
                            HStack(spacing: 12) {
                                Image(systemName: on ? "medal.fill" : "lock.fill").foregroundStyle(on ? ClDark.Colors.glow : ClDark.Colors.faint).frame(width: 40, height: 40)
                                VStack(alignment: .leading, spacing: 0) {
                                    ClText(hidden ? "???" : a.name, Cl.Roles.rowTitle, tone: on ? .body : .tertiary, lines: 1)
                                    ClText(hidden ? "A secret achievement." : a.description, Cl.Roles.caption, tone: .tertiary)
                                    ClText(tierLabel(a.tier) + (on ? (month.map { " · Unlocked \($0)" } ?? "") : " · Locked"), Cl.Roles.caption, tone: .tertiary)
                                }
                            }
                            .frame(minHeight: 52)
                            .accessibilityElement(children: .combine)
                        }
                    }
                }
            }
        }
    }
}

// ── Integrations (desktop `ProfileIntegrationsSection` + `ProfileIntegrationsPanels`) ──────

struct ProfileConnection: Identifiable {
    let platform: String; let name: String; let verified: Bool; let url: URL?
    var id: String { platform + ":" + name }
}

/// Pictures by art ref, fetched once per session THROUGH our API (never Steam / Spotify).
@MainActor final class IntegrationArtCache: ObservableObject {
    static let shared = IntegrationArtCache()
    @Published private(set) var images: [String: UIImage?] = [:]
    func load(_ refs: [String]) async {
        for r in refs {
            if let have = images[r] { if have != nil { return } else { continue } }
            let bytes = try? await Core.shared.engine.integrationArt(artRef: r)
            let img = bytes.flatMap { $0 }.flatMap { ImageGuard.image($0, maxSide: 1024) }   // security-3: server-supplied art, decoded bounded
            images[r] = img
            if img != nil { return }
        }
    }
    func first(_ refs: [String]) -> UIImage? { refs.lazy.compactMap { self.images[$0] ?? nil }.first }
}

struct IntegrationArtView: View {
    let refs: [String]
    let size: CGFloat
    let radius: CGFloat
    let fallback: String
    @ObservedObject private var cache = IntegrationArtCache.shared
    var body: some View {
        ZStack {
            ClDark.Colors.deep
            if let img = cache.first(refs) { Image(uiImage: img).resizable().scaledToFill() }
            else { Image(systemName: fallback).foregroundStyle(ClDark.Colors.muted) }
        }
        .frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: radius))
        .task(id: refs.joined(separator: "|")) { await cache.load(refs) }
        .accessibilityHidden(true)
    }
}

struct ProfileIntegrationsPanel: View {
    let isSelf: Bool
    let connections: [ProfileConnection]
    let steam: ProfileLoad<SteamCardFfi?>
    let spotify: ProfileLoad<[SpotifyItemFfi]>
    let onRetry: () -> Void
    let onConnect: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if connections.isEmpty { ProfilePanelEmpty(text: isSelf ? "You have not connected any accounts yet." : "No connected accounts to show.") }
            ForEach(connections) { c in
                let label = linkRules[c.platform]?.label ?? (c.platform == "steam" ? "Steam" : c.platform.capitalized)
                Button { if let u = c.url { openExternalLink(u.absoluteString) } } label: {
                    HStack(spacing: 12) {
                        Image(systemName: c.platform == "steam" ? "gamecontroller.fill" : "globe").foregroundStyle(ClDark.Colors.lume)
                        VStack(alignment: .leading, spacing: 2) {
                            ClText(c.name, Cl.Roles.rowTitle, lines: 1)
                            HStack(spacing: 4) {
                                ClText(label, Cl.Roles.caption, tone: .tertiary)
                                if c.verified { ClIconView(icon: .verified, size: 12, color: ClDark.Colors.ok); ClText("Verified", Cl.Roles.caption, tone: .tertiary) }
                            }
                        }
                        Spacer(minLength: 0)
                        if c.url != nil { ClIconView(icon: .external, size: 16, color: ClDark.Colors.faint) }
                    }
                    .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 56)
                    .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
                }
                .buttonStyle(.plain)
                .disabled(c.url == nil)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(c.name) on \(label)" + (c.verified ? ", verified" : "") + (c.url != nil ? ". Opens in your browser." : ""))
            }
            switch steam {
            case .loading: EmptyView()
            case .failed: ProfilePanelError(text: "Couldn’t load the Steam showcase.", onRetry: onRetry)
            case let .ready(card): if let card, let a = card.activity { SteamShowcaseView(card: card, a: a) }
            }
            if let items = spotify.value, !items.isEmpty { SpotifyShowcaseView(items: items) }
            if isSelf { ClButton("Connect accounts", variant: .ghost, icon: .plus, action: onConnect) }
        }
    }
}

private struct ProfileSectionCard<C: View>: View {
    let title: String
    @ViewBuilder let content: () -> C
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText(title, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).accessibilityAddTraits(.isHeader)
            content()
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
    }
}

private struct Meter: View {
    let fraction: Double
    var height: CGFloat = 4
    var color: Color = ClDark.Colors.lume
    var body: some View {
        GeometryReader { g in ZStack(alignment: .leading) { Capsule().fill(ClDark.Colors.deep); Capsule().fill(color).frame(width: g.size.width * max(0.02, min(1, fraction))) } }.frame(height: height)
    }
}

/// Desktop `SteamShowcase`.
struct SteamShowcaseView: View {
    let card: SteamCardFfi
    let a: SteamActivityFfi
    var body: some View {
        ProfileSectionCard(title: "Steam") {
            HStack(spacing: 12) {
                ZStack {
                    ClDark.Colors.deep
                    if let b = card.avatar, let img = ImageGuard.image(Data(b), maxSide: 256) { Image(uiImage: img).resizable().scaledToFill() } else { Image(systemName: "gamecontroller.fill").foregroundStyle(ClDark.Colors.muted) }
                }
                .frame(width: 44, height: 44).clipShape(RoundedRectangle(cornerRadius: 10))
                VStack(alignment: .leading, spacing: 0) { ClText(card.personaName ?? "Steam", Cl.Roles.rowTitle, lines: 1); ClText(a.memberLine, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                Spacer(minLength: 0)
                if let lvl = a.level {
                    ClText("\(lvl)", Cl.Roles.label).frame(width: 36, height: 36)
                        .overlay(Circle().stroke(a.levelColor.flatMap(Color.init(hex:)) ?? ClDark.Colors.muted, lineWidth: 2))
                        .accessibilityLabel("Steam level \(lvl)")
                }
            }
            if let lvl = a.level, let into = a.xpIntoLevel, let span = a.xpLevelSpan, let next = a.xpToNext, span > 0 {
                HStack(spacing: 8) {
                    Meter(fraction: Double(into) / Double(span), height: 5)
                    ClText("\(next.formatted()) XP to \(lvl + 1)", Cl.Roles.caption, tone: .tertiary)
                }
                .accessibilityElement(children: .ignore).accessibilityLabel("\(next.formatted()) XP to level \(lvl + 1)")
            }
            if !a.stats.isEmpty {
                WrapLayout(spacing: 8) {
                    ForEach(a.stats, id: \.key) { s in
                        VStack(alignment: .leading, spacing: 0) { ClText(s.value, Cl.Roles.rowTitle); ClText(s.label, Cl.Roles.caption, tone: .tertiary) }
                            .padding(.horizontal, 12).padding(.vertical, 8).background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 10))
                            .accessibilityElement(children: .combine)
                    }
                }
            }
            if let t = a.privacyText { HStack(alignment: .top, spacing: 8) { ClIconView(icon: .hide, size: 14, color: ClDark.Colors.muted); ClText(t, Cl.Roles.caption, tone: .secondary) } }
            if let g = a.nowPlaying {
                HStack(spacing: 10) {
                    IntegrationArtView(refs: g.artRefs, size: 44, radius: 8, fallback: "gamecontroller")
                    VStack(alignment: .leading, spacing: 0) { ClText("Playing now", Cl.Roles.caption, tone: .accent); ClText(g.name, Cl.Roles.rowTitle, lines: 1) }
                }
            }
            if !a.topGames.isEmpty {
                ClText("Most played", Cl.Roles.caption, tone: .tertiary)
                let peak = max(1, a.topGames.map(\.minutesTotal).max() ?? 1)
                ForEach(a.topGames, id: \.appId) { g in
                    let h = formatSteamHours(minutes: g.minutesTotal)
                    gameRow(g, big: h, small: "all time", meter: Double(g.minutesTotal) / Double(peak), label: "\(h) played in total")
                }
            }
            if !a.recent.isEmpty {
                ClText("Last two weeks", Cl.Roles.caption, tone: .tertiary)
                let peak = max(1, a.recent.map(\.minutes2w).max() ?? 1)
                ForEach(a.recent, id: \.appId) { g in
                    let two = formatSteamPlaytime(minutes: g.minutes2w), all = formatSteamPlaytime(minutes: g.minutesTotal)
                    gameRow(g, big: two, small: "\(all) total", meter: Double(g.minutes2w) / Double(peak), label: "\(two) in the last two weeks, \(all) in total")
                }
            }
            if let ach = a.achievements {
                ClText("Achievements in \(ach.game)", Cl.Roles.caption, tone: .tertiary)
                HStack(spacing: 8) { Meter(fraction: Double(ach.unlocked) / Double(max(1, ach.total)), height: 5, color: ClDark.Colors.glow); ClText("\(ach.unlocked) / \(ach.total)", Cl.Roles.caption, tone: .secondary) }
                    .accessibilityElement(children: .ignore).accessibilityLabel("\(ach.unlocked) of \(ach.total) achievements")
                ForEach(Array(ach.recent.enumerated()), id: \.offset) { _, r in
                    HStack(spacing: 10) {
                        IntegrationArtView(refs: r.iconRef.map { [$0] } ?? [], size: 32, radius: 6, fallback: "trophy")
                        VStack(alignment: .leading, spacing: 0) { ClText(r.name, Cl.Roles.body, lines: 1); if let d = r.description { ClText(d, Cl.Roles.caption, tone: .tertiary, lines: 2) } }
                        Spacer(minLength: 0)
                        if let on = r.unlockedOn { ClText(on, Cl.Roles.caption, tone: .tertiary) }
                    }
                }
            }
            if let t = a.nothingText { ClText(t, Cl.Roles.caption, tone: .secondary) }
        }
    }

    private func gameRow(_ g: SteamGameFfi, big: String, small: String, meter: Double, label: String) -> some View {
        Button { openExternalLink(g.storeUrl) } label: {
            HStack(spacing: 10) {
                IntegrationArtView(refs: g.artRefs, size: 64, radius: 6, fallback: "gamecontroller")
                VStack(alignment: .leading, spacing: 4) { ClText(g.name, Cl.Roles.body, lines: 1); Meter(fraction: meter, height: 3) }
                VStack(alignment: .trailing, spacing: 0) { ClText(big, Cl.Roles.label); ClText(small, Cl.Roles.caption, tone: .tertiary) }
            }
            .frame(minHeight: 52).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(g.name): \(label). Opens the Steam store page.")
    }
}

/// Desktop `SpotifyShowcase`: a row per playlist / album; tapping one opens it out with "Open in Spotify".
struct SpotifyShowcaseView: View {
    let items: [SpotifyItemFfi]
    @State private var open: String?
    var body: some View {
        ProfileSectionCard(title: "Spotify") {
            ForEach(items, id: \.id) { it in
                let kind = it.kind == "album" ? "Album" : "Playlist"
                let isOpen = open == it.id
                Button { open = isOpen ? nil : it.id } label: {
                    HStack(spacing: 10) {
                        IntegrationArtView(refs: it.coverRef.map { [$0] } ?? [], size: 44, radius: 6, fallback: "music.note.list")
                        VStack(alignment: .leading, spacing: 0) { ClText(it.title, Cl.Roles.rowTitle, lines: 1); ClText("\(kind) on Spotify", Cl.Roles.caption, tone: .tertiary) }
                        Spacer(minLength: 0)
                        ClIconView(icon: isOpen ? .chevronUp : .chevronDown, size: 16, color: ClDark.Colors.faint)
                    }
                    .frame(minHeight: 56).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
                if isOpen {
                    HStack(spacing: 14) {
                        IntegrationArtView(refs: it.coverRef.map { [$0] } ?? [], size: 112, radius: 10, fallback: "music.note.list")
                        VStack(alignment: .leading, spacing: 6) {
                            ClText(kind, Cl.Roles.caption, tone: .accent); ClText(it.title, Cl.Roles.rowTitle)
                            ClButton("Open in Spotify", variant: .ghost, size: .sm, icon: .external) { openExternalLink(it.url) }
                        }
                    }
                }
            }
        }
    }
}

/// The overview's one-row Steam summary (desktop `SteamHighlight`); tapping opens Integrations.
struct SteamHighlightRowView: View {
    let a: SteamActivityFfi
    let onOpen: (() -> Void)?
    var body: some View {
        if let title = a.highlightTitle {
            Button { onOpen?() } label: {
                HStack(spacing: 10) {
                    if let lvl = a.level {
                        ClText("\(lvl)", Cl.Roles.caption).frame(width: 28, height: 28)
                            .overlay(Circle().stroke(a.levelColor.flatMap(Color.init(hex:)) ?? ClDark.Colors.muted, lineWidth: 2))
                            .accessibilityLabel("Steam level \(lvl)")
                    }
                    Image(systemName: "gamecontroller.fill").foregroundStyle(ClDark.Colors.lume)
                    VStack(alignment: .leading, spacing: 0) {
                        ClText((a.highlightLive ? "Playing " : "") + title, Cl.Roles.body, tone: a.highlightLive ? .accent : .body, lines: 1)
                        if let s = a.highlightSubtitle, !s.isEmpty { ClText(s, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                    }
                    Spacer(minLength: 0)
                    if onOpen != nil { ClIconView(icon: .chevronRight, size: 16, color: ClDark.Colors.faint) }
                }
                .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: 52)
                .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)
            .disabled(onOpen == nil)
        }
    }
}

/// Desktop `MostPlayedPanel`: the week's top three as quiet bars.
struct MostPlayedView: View {
    let games: [PlayedGameFfi]
    var body: some View {
        if !games.isEmpty {
            let top = max(1, games.map(\.minutes).max() ?? 1)
            VStack(alignment: .leading, spacing: 8) {
                ClText("Most played this week", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).accessibilityAddTraits(.isHeader)
                ForEach(games, id: \.game) { g in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack { ClText(g.game, Cl.Roles.body, lines: 1); Spacer(); ClText(g.label, Cl.Roles.caption, tone: .tertiary) }
                        Meter(fraction: g.minutes / top)
                    }
                    .accessibilityElement(children: .ignore).accessibilityLabel("\(g.game): \(g.label) this week")
                }
            }
        }
    }
}
