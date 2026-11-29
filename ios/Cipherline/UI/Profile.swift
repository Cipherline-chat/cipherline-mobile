import PhotosUI
import SwiftUI

/// Open anyone's profile from anywhere: a tapped avatar, a mention, a sheet, chat info.
final class ProfileNav: ObservableObject {
    static let shared = ProfileNav()
    @Published var userId: String?
    /// The server this profile was opened from (member list / sheet): enables role chips.
    @Published var serverId: String?
    func open(_ id: String?, serverId: String? = nil) { if let id, !id.isEmpty { self.serverId = serverId; userId = id } }
}

/// The URL a mention pill carries so a tap can open that person's profile.
func profileURL(_ userId: String) -> URL? { URL(string: "cipherline-profile://\(userId)") }

/// Someone's profile — desktop's full profile (`ProfileFullView`) as one pushed page: the header
/// (banner with their theme / picture and profile effect, picture with presence, name and tag,
/// badges, custom status, then the actions — or Edit profile on your own), a tab row (it sticks
/// under the compact bar once the header scrolls away), and the tabs: Overview · Achievements ·
/// Mutual friends · Mutual servers · Integrations (see `ProfileTab`). A mutual friend opens THEIR
/// profile on top of this one; a mutual server closes the profile and opens the server.
/// Twin of Android `Profile.kt` / `ProfileTabsView.kt`. iOS: written blind.
struct ProfileView: View {
    let userId: String
    let onClose: () -> Void
    let onEditOwn: () -> Void
    var onCloseAll: (() -> Void)? = nil
    @State private var profile: UserProfileFfi?
    @State private var confirmUnfriend = false
    @State private var mutuals: ProfileLoad<MutualsFfi> = .loading
    @State private var failed = false
    @State private var banner: UIImage?
    @State private var busy = false
    @State private var notice: String?
    @State private var confirmBlock = false
    @State private var reporting = false
    @State private var sharing = false
    @State private var extra: [String: Any]?
    @State private var myInterests: [String] = []
    @State private var unlocked: ProfileLoad<[(String, String?)]> = .loading
    @State private var steam: ProfileLoad<SteamCardFfi?> = .loading
    @State private var spotify: ProfileLoad<[SpotifyItemFfi]> = .loading
    @State private var mostPlayed: [PlayedGameFfi] = []
    @State private var anniv = 0
    @State private var highFived = false
    @State private var highFives = 0
    /// The server's 24 h window (`high_fived_today` / `high_five_again_at`): survives closing and reopening the profile.
    @State private var highFiveAgainAt: Date?
    @State private var addingToGroup = false
    @State private var invitingToServer = false
    /// profile-swipe: the tab pager (committed tab + its per-frame position). A reference in @State, NOT observed here: a swipe frame
    /// must not re-run this body (only the strip, the tab row and its underline observe it).
    @State private var pager = ProfilePager()
    @State private var tabBarY: CGFloat = 1_000
    @Environment(\.verticalSizeClass) private var vClass
    @State private var nested: NestedProfile?
    /// profile-polish #4: the picture, full size.
    @State private var viewingAvatar = false
    private struct NestedProfile: Identifiable { let id: String }

    @ObservedObject private var nav = ProfileNav.shared
    private var engine: ClEngine { Core.shared.engine }
    private func closeAll() { (onCloseAll ?? onClose)() }

    // ── Which tabs (desktop ProfileFullView) ──
    private var steamId: String? { ((extra?["steam"] as? [String: Any])?["steam_id"] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    private var connections: [ProfileConnection] {
        var out: [ProfileConnection] = []
        if let s = steamId {
            let persona = steam.value??.personaName ?? ((extra?["steam"] as? [String: Any])?["persona_name"] as? String) ?? "Steam account"
            out.append(ProfileConnection(platform: "steam", name: persona, verified: true, url: steamProfileUrl(s)))
        }
        for l in profile?.links ?? [] {
            let h = displayHandle(l.platform, l.handle)
            out.append(ProfileConnection(platform: l.platform, name: h.isEmpty ? (linkRules[l.platform]?.label ?? l.platform) : h, verified: false, url: profileLinkUrl(l.platform, l.handle)))
        }
        return out
    }
    private var tabs: [ProfileTab] {
        guard let p = profile else { return [.overview] }
        let achN = Int(p.achievementCount ?? 0)
        let hasLevel = (p.level ?? 0) > 0
        let hasExtras = steamId != nil || !(spotify.value ?? []).isEmpty
        var t: [ProfileTab] = [.overview]
        if p.isMe || achN > 0 || hasLevel { t.append(.achievements) }
        if !p.isMe { t += [.friends, .servers] }
        if p.isMe || !connections.isEmpty || hasExtras { t.append(.integrations) }
        return t
    }
    private var counts: [ProfileTab: Int] {
        var c: [ProfileTab: Int] = [:]
        if let p = profile { c[.achievements] = max(Int(p.achievementCount ?? 0), unlocked.value?.count ?? 0) }
        if let m = mutuals.value { c[.friends] = m.friends.count; c[.servers] = m.servers.count }
        if !connections.isEmpty { c[.integrations] = connections.count }
        return c
    }
    /// A tab tap (or a link inside a panel): the pager slides there (a cross-fade with Reduce Motion — ProfileTabPager).
    private func go(_ t: ProfileTab) { if tabs.contains(t) { pager.go(t) } }

    /// The banner and the header (avatar, identity, actions): the top of the scrolling page in portrait, the left column in landscape.
    @ViewBuilder private func headerBlock(top: CGFloat, compactH: Bool, bannerH: CGFloat, avatarSize: CGFloat, look: ProfileLook?) -> some View {
        bannerView(height: bannerH + top, look: look)
            .overlay(alignment: .top) {
                // Their profile effect: over the banner, running on below it under the avatar and header
                // (drawn before them), radiating from the avatar. Effects only ever draw inside the card.
                let l = CosmeticLook(extra)
                ProfileEffectLayer(effect: l.effect, opts: l.effectOpts, tintHex: l.tintHex, anchor: FxAnchor(x: compactH ? 102 : 64, y: bannerH + 4 + top, r: avatarSize / 2, banner: bannerH + top), keepsake: keepsakeImage(effect: l.effect, opts: l.effectOpts, fallback: Avatars.shared.cached(userId)))
                    .frame(height: bannerH + 320 + top).frame(height: bannerH + top, alignment: .top)
            }
        VStack(alignment: .leading, spacing: 8) {
            DecoratedAvatar(id: userId, name: profile?.username ?? "", size: avatarSize, look: CosmeticLook(extra), status: profile.flatMap { presence($0.status) }, onMobile: profile?.onMobile == true, ring: look?.ring ?? ClDark.Colors.abyss)
                .padding(4).background(look?.ring ?? ClDark.Colors.abyss, in: Circle())
                .padding(.leading, compactH ? 40 : 0)
                .onTapGesture { if profile?.avatarId != nil { viewingAvatar = true } }
                .accessibilityAddTraits(profile?.avatarId != nil ? .isButton : [])
                .accessibilityLabel(profile?.avatarId != nil ? "View \(profile?.username ?? "their") profile picture full size" : "")
            if failed {
                HStack {
                    ClText("Couldn't load this profile.", Cl.Roles.body, tone: .secondary)
                    ClButton("Try again", variant: .link, size: .sm) { Task { await load() } }
                }
            } else if let p = profile {
                ProfileIdentity(p: p, extra: extra, onLevel: tabs.contains(.achievements) ? { go(.achievements) } : nil, backing: look?.ring ?? ClDark.Colors.abyss)
                if let notice { ClText(notice, Cl.Roles.caption, tone: .secondary).padding(.top, 4) }
                actions(p).padding(.top, 12)
            } else {
                ClText("Loading profile…", Cl.Roles.body, tone: .tertiary)
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, compactH ? -(avatarSize / 2 + 4) : -44)
    }

    var body: some View { islandBody.clIsland() }   // app themes: a dark island (spec §4)
    @ViewBuilder private var islandBody: some View {
        // The banner runs up under the status bar / Dynamic Island and is 150 pt BELOW it, so the
        // floating close button never sits on the avatar (usability2 #2, Android N36's twin).
        GeometryReader { g in
        let top = g.safeAreaInsets.top
        // ios-verify-fixes #5 (landscape: "banner and header take nearly the whole height, about one row of tab content"): in
        // compact height the banner, the avatar and the pinned bar are shorter, and the avatar steps right of the Close button
        // (which the tall banner otherwise keeps clear of it), so the tab content gets most of the screen.
        let compactH = vClass == .compact
        let bannerH: CGFloat = compactH ? 56 : profileBannerH
        let avatarSize: CGFloat = compactH ? 60 : 88
        let barH: CGFloat = compactH ? 44 : 60
        let pinned = tabBarY <= top + (compactH ? 40 : 56)
        // The tab pager's page width: the whole width in portrait, the column beside the header in landscape (same arithmetic as below).
        let headerColumn = min(max(g.size.width * 0.42, 280), 380)
        let pageWidth = max(compactH ? g.size.width - headerColumn : g.size.width, 1)
        // profile-polish #5: the theme paints the whole page (desktop themeCardStyle).
        let look = ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent)
        ZStack(alignment: .topLeading) {
            if compactH {
                // Landscape: the header is a column of its own (scrolls by itself) and the tabs + their content take the rest of
                // the width at full height, instead of one row of tab content under a header as tall as the screen.
                HStack(alignment: .top, spacing: 0) {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) { headerBlock(top: top, compactH: true, bannerH: bannerH, avatarSize: avatarSize, look: look) }
                            .padding(.bottom, 16)
                    }
                    .frame(width: headerColumn)
                    .ignoresSafeArea(edges: .top)
                    if profile != nil {
                        VStack(spacing: 0) {
                            ProfileSectionTabBar(tabs: tabs, pager: pager, counts: counts, onTab: go)
                                .padding(.trailing, 52).padding(.top, 4)
                            ScrollView {
                                ProfileTabPager(pager: pager, tabs: tabs, width: pageWidth, minHeight: max(g.size.height - 56, 0)) { t in
                                    panel(t)
                                        .padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 32)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                            }
                        }
                    }
                }
            } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    headerBlock(top: top, compactH: compactH, bannerH: bannerH, avatarSize: avatarSize, look: look)
                    if profile != nil {
                        ProfileSectionTabBar(tabs: tabs, pager: pager, counts: counts, onTab: go)
                            .padding(.top, 16)
                            .background(GeometryReader { b in Color.clear.preference(key: TabBarYKey.self, value: b.frame(in: .global).minY) })
                            .opacity(pinned ? 0 : 1)
                        // ios-profile item 3: the panels are a real horizontal pager (was a cross-fading `switch`). Its minimum height keeps
                        // a short tab filling the screen under the pinned tab row, so the header stays folded when you swipe to it: the
                        // visible height (the scroll view runs under the home indicator) − the 56 pt pin line − the ~46 pt row, rounded
                        // up (measured: g.size.height − 109 left the row 26 pt short of pinning on a 13 mini).
                        ProfileTabPager(pager: pager, tabs: tabs, width: pageWidth, minHeight: max(g.size.height + g.safeAreaInsets.bottom - (compactH ? 74 : 90), 0)) { t in
                            panel(t)
                                .padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 32)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
            }
            .onPreferenceChange(TabBarYKey.self) { tabBarY = $0 }
            .ignoresSafeArea(edges: .top)
            }
            if pinned && !compactH, let p = profile {
                // The header has scrolled away: a compact bar with the name, and the tab row stuck under it.
                VStack(spacing: 0) {
                    ClText(p.username, Cl.Roles.rowTitle, lines: 1)
                        .frame(maxWidth: .infinity, minHeight: barH, alignment: .leading).padding(.leading, 64).padding(.trailing, 16)
                    ProfileSectionTabBar(tabs: tabs, pager: pager, counts: counts, onTab: go)
                }
                .padding(.top, top)
                // ios-profile item 2: the slice of the page gradient behind the bar (was the flat top stop: a seam on themes).
                .background(ProfileBackdropSlice(look: look))
                .ignoresSafeArea(edges: .top)
            }
            // profile-polish #2/#6: Close at the start; Share (own) or ⋮ (someone else's, an anchored Menu) at the end.
            HStack {
                ProfileBarButton(icon: .close, label: "Close profile", action: onClose)
                Spacer()
                if let p = profile {
                    if p.isMe { ProfileBarButton(icon: .share, label: "Share your profile") { sharing = true } }
                    else {
                        Menu { menuItems(p) } label: { ProfileBarDisc(icon: .moreVertical) }
                            .accessibilityLabel("More actions").frame(width: 48, height: 48)
                    }
                }
            }
            .padding(.horizontal, 4).padding(.top, 2)
        }
        }
        .background((ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent).map { AnyView(ProfileGradient(top: $0.from, bottom: $0.to)) } ?? AnyView(ClDark.Colors.abyss)).ignoresSafeArea())
        .environment(\.profileLook, ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent))
        .fullScreenCover(isPresented: $viewingAvatar) { AvatarViewer(userId: userId, name: profile?.username ?? "") { viewingAvatar = false } }
        .task(id: userId) { await load() }
        .onChange(of: tabs) { pager.setTabs($0) }
        .alert("Remove \(profile?.username ?? "") as a friend?", isPresented: $confirmUnfriend) {
            Button("Remove", role: .destructive) { Task { do { try await engine.removeFriend(userId: userId); notice = "Removed from your friends."; await load() } catch { notice = errorText(error) } } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("They stay in your chat history, but you stop being friends.") }
        .alert("Block \(profile?.username ?? "")?", isPresented: $confirmBlock) {
            Button("Block", role: .destructive) { Task { try? await engine.setBlocked(userId: userId, blocked: true); notice = "Blocked."; await load() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("They won't be able to message you or send you friend requests, and they're removed from your friends.")
        }
        // Sheets from the profile are ordinary themed sheets (clThemed): only the card itself is the island.
        .sheet(isPresented: $sharing) { ClPopupHost {
            if let p = profile { ShareProfileSheet(userId: userId, username: p.username, discriminator: p.discriminator, themePrimary: p.themePrimary, themeAccent: p.themeAccent, banner: banner) { sharing = false }.clThemed() }
        } }
        .sheet(isPresented: $addingToGroup) { ClPopupHost {
            AddToGroupSheet(userId: userId, name: profile?.username ?? "", onDismiss: { addingToGroup = false }).clThemed().presentationDetents([.medium, .large])
        } }
        .sheet(isPresented: $invitingToServer) { ClPopupHost {
            InviteToServerSheet(userId: userId, name: profile?.username ?? "", onDismiss: { invitingToServer = false }).clThemed().presentationDetents([.medium, .large])
        } }
        .sheet(isPresented: $reporting) { ClPopupHost {
            ReportSheet(userId: userId, username: profile?.username ?? "") { reporting = false }.clThemed()
        } }
        // A mutual friend's profile, pushed over this one (swipe back returns here).
        .clPush(item: $nested) { n in
            ProfileView(userId: n.id, onClose: { nested = nil }, onEditOwn: onEditOwn, onCloseAll: { closeAll() }).id(n.id)
        }
    }

    @ViewBuilder private func panel(_ tab: ProfileTab) -> some View {
        if let p = profile {
            switch tab {
            case .overview:
                ProfileOverview(p: p, extra: extra, myInterests: myInterests, anniv: anniv, highFives: highFives, mostPlayed: mostPlayed,
                                steam: steam.value ?? nil, serverId: nav.serverId,
                                onAchievements: tabs.contains(.achievements) ? { go(.achievements) } : nil,
                                onIntegrations: tabs.contains(.integrations) ? { go(.integrations) } : nil)
            case .achievements:
                let badges = extra?["badges"] as? [[String: Any]] ?? []
                ProfileAchievementsPanel(name: p.username, isSelf: p.isMe, level: p.level.map { Int($0) },
                                         serverPoints: extra?["level_points"] as? Int,
                                         eggCount: badges.first { ($0["badge_id"] as? String) == "egg-hunter" }?["count"] as? Int,
                                         state: unlocked, onRetry: { unlocked = .loading; Task { await loadAchievements(p.isMe) } })
            case .friends:
                MutualFriendsPanel(state: mutuals, onRetry: { mutuals = .loading; Task { await loadMutuals() } }, onOpen: { nested = NestedProfile(id: $0) })
            case .servers:
                MutualServersPanel(state: mutuals, onRetry: { mutuals = .loading; Task { await loadMutuals() } }, onOpen: { sid in ChatNav.shared.openServer = sid; closeAll() })
            case .integrations:
                ProfileIntegrationsPanel(isSelf: p.isMe, connections: connections, steam: steam, spotify: spotify,
                                         onRetry: { steam = .loading; spotify = .loading; Task { await loadIntegrations(p.isMe) } }, onConnect: onEditOwn)
            }
        }
    }

    private func bannerView(height: CGFloat, look: ProfileLook?) -> some View {
        ZStack {
            // ios-profile item 1: the shared banner view (also the DM card and the member card): theme fill, then the picture.
            ProfileBannerArt(bannerId: profile?.bannerId, themePrimary: profile?.themePrimary, themeAccent: profile?.themeAccent, priority: true)
            // Desktop Banner fadeToColor: the picture melts into the page colour at its foot.
            if let look { LinearGradient(stops: [.init(color: .clear, location: 0.55), .init(color: look.from.opacity(0.85), location: 1)], startPoint: .top, endPoint: .bottom) }
        }
        .frame(height: height).frame(maxWidth: .infinity).clipped()
    }

    /// profile-polish #1/#6: your own card has only Edit profile (status is set at the top of Settings; Share is
    /// the top-right icon); someone else's keeps ONLY High five inline — everything else is in the ⋮ menu.
    @ViewBuilder private func actions(_ p: UserProfileFfi) -> some View {
        if p.isMe {
            ClButton("Edit profile", icon: .edit, action: onEditOwn)
        } else if !p.blocked {
            // Stays tappable once pressed: it says when the 24 h window reopens (desktop tooltip).
            ClButton(highFived ? "High-fived today" : highFives > 0 ? "High five · \(highFives)" : "High five", variant: highFived ? .ghost : .primary, icon: .hand) {
                if highFived { notice = highFiveAgainLabel(highFiveAgainAt); return }
                Task {
                    do { _ = try await apiObj("POST", "/users/\(userId)/high-five"); highFived = true; highFives += 1; highFiveAgainAt = Date().addingTimeInterval(86_400); notice = "High five sent." }
                    catch { let m = errorText(error); if m.localizedCaseInsensitiveContains("high-fived") || m.localizedCaseInsensitiveContains("already") { highFived = true; notice = highFiveAgainLabel(highFiveAgainAt) } else { notice = m } }
                }
            }
        }
    }

    /// The ⋮ menu (desktop ProfileModal openMenu order): talk first, invites, safety, copy, then the destructive ones.
    @ViewBuilder private func menuItems(_ p: UserProfileFfi) -> some View {
        let friend = p.isFriend && !p.blocked
        let tag = p.username + (p.discriminator.map { "#" + String(format: "%04d", $0) } ?? "")
        if !p.blocked && p.isFriend {
            Button { Task { do { let c = try await engine.openDm(userId: userId); Push.shared.openRequest = c.id; closeAll() } catch { notice = errorText(error) } } } label: { Label("Message", systemImage: "bubble.left") }
        } else if !p.blocked && !p.requestSent {
            Button { Task { do { try await engine.sendFriendRequest(tag: tag); notice = "Friend request sent."; await load() } catch { notice = errorText(error) } } } label: { Label("Add friend", systemImage: "person.badge.plus") }
        }
        if friend {
            Button { Task { do { let c = try await engine.openDm(userId: userId); CallManager.shared.start(conversationId: c.id, title: p.username, video: false) } catch { notice = errorText(error) } } } label: { Label("Call", systemImage: "phone") }
            Button { addingToGroup = true } label: { Label("Add to Group Chat", systemImage: "person.3") }
            Button { invitingToServer = true } label: { Label("Invite to Server", systemImage: "server.rack") }
        }
        Button { SafetyNav.shared.open(userId, name: p.username) } label: { Label("Verify safety number", systemImage: "checkmark.shield") }
        Button { UIPasteboard.general.string = tag; notice = "Copied \(tag)." } label: { Label("Copy username", systemImage: "doc.on.doc") }
        Divider()
        if friend { Button(role: .destructive) { confirmUnfriend = true } label: { Label("Remove friend", systemImage: "person.badge.minus") } }
        if p.blocked { Button(role: .destructive) { Task { try? await engine.setBlocked(userId: userId, blocked: false); notice = "Unblocked."; await load() } } label: { Label("Unblock", systemImage: "nosign") } }
        else { Button(role: .destructive) { confirmBlock = true } label: { Label("Block", systemImage: "nosign") } }
        Button(role: .destructive) { reporting = true } label: { Label("Report", systemImage: "flag") }
    }

    private func load() async {
        failed = false
        do {
            // SOC-058: a re-open paints from the session cache at once (stale-while-revalidate, see ProfileCache).
            let cache = ProfileCache.shared
            if profile == nil, let c = cache.peek(userId) { profile = c.profile; extra = c.extra }
            let p = try await engine.profile(userId: userId)
            cache.put(userId, p, nil)
            profile = p
            // The still for the share card; ProfileBannerArt shares this fetch (ProfileBannerStore).
            if let b = p.bannerId { banner = await ProfileBannerStore.shared.load(b) } else { banner = nil }
            Task { await loadMutuals() }
            Task { await loadAchievements(p.isMe) }
            Task { await loadIntegrations(p.isMe) }
            Task { if let m = try? await engine.mostPlayed(userId: userId) { mostPlayed = m } }
            Task { await loadExtras(p) }
        } catch { failed = true }
    }

    private func loadMutuals() async {
        guard profile?.isMe == false else { return }
        do { mutuals = .ready(try await engine.mutuals(userId: userId)) }
        catch { if mutuals.value == nil { mutuals = .failed(errorText(error)) } }
    }

    private func loadAchievements(_ isMe: Bool) async {
        do {
            var list = try await engine.userAchievements(userId: userId).map { ($0.id, $0.month) }
            // Your own card: what this phone's core knows (desktop unlocks synced in) shows at once, before the server has it.
            if isMe, let data = engine.achSnapshot().data(using: .utf8), let o = try? JSONSerialization.jsonObject(with: data) as? [String: Any], let items = o["items"] as? [[String: Any]] {
                let have = Set(list.map { $0.0 })
                for i in items { if let id = i["id"] as? String, let m = i["unlocked_month"] as? String, !have.contains(id) { list.append((id, m)) } }
            }
            unlocked = .ready(list)
        } catch { if unlocked.value == nil { unlocked = .failed(errorText(error)) } }
    }

    private func loadIntegrations(_ isMe: Bool) async {
        do { steam = .ready(try await engine.steamCard(userId: userId, isSelf: isMe)) } catch { if steam.value == nil { steam = .failed(errorText(error)) } }
        do { spotify = .ready(try await engine.userIntegrations(userId: userId)) } catch { if spotify.value == nil { spotify = .failed(errorText(error)) } }
    }

    /// Profile v2 extras: the raw card (badge icons/colours, cosmetics, links, games, showcase, level points), shared interests, anniversary.
    private func loadExtras(_ p: UserProfileFfi) async {
        if let x = try? await apiObj("GET", "/auth/users/\(userId)") {
            extra = x; ProfileCache.shared.put(userId, p, x); highFives = x["high_five_count"] as? Int ?? 0
            if x["high_fived_today"] as? Bool == true { highFived = true; highFiveAgainAt = (x["high_five_again_at"] as? String).flatMap { parseIsoDate($0) } }
        }
        if !p.isMe {
            if let me = try? await apiObj("GET", "/auth/me") { myInterests = me["interests"] as? [String] ?? [] }
            if let f = try? await apiObj("GET", "/friends"), let acc = f["accepted"] as? [[String: Any]], let row = acc.first(where: { ($0["user_id"] as? String) == userId }) { anniv = anniversaryYears(row["friends_since"] as? String) }
        }
    }

    private func presence(_ s: String) -> ClPresence? {
        clPresenceOf(s)
    }
}

private struct TabBarYKey: PreferenceKey {
    static var defaultValue: CGFloat = 1_000
    /// profile-swipe: the tab row is the only writer, but every sibling after it in the page's VStack (the tab pager) reports the
    /// default too, and "last wins" then reset it to 1 000: the compact bar never pinned. The smallest is the row's.
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = min(value, nextValue()) }
}

/// Name and tag, presence, badges (the level opens Achievements), custom status.
struct ProfileIdentity: View {
    let p: UserProfileFfi
    let extra: [String: Any]?
    let onLevel: (() -> Void)?
    /// The avatar ring's colour (desktop `--status-backing: var(--pcd-ring)`) for the presence line's dot.
    var backing: Color? = nil
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                ClText(p.username, Cl.Roles.display, lines: 1).accessibilityAddTraits(.isHeader)
                if let d = p.discriminator { ClText("#" + String(format: "%04d", d), Cl.Roles.monoStrong, tone: .tertiary) }
            }
            // Desktop ProfilePresence: shaped dot + bold coloured label, or "Last seen …" when offline.
            ClPresenceLine(status: clPresenceOf(p.status), onMobile: p.onMobile, lastSeen: lastSeenLine, backing: backing)
            // profile-polish #3: ONE pill for every badge (level, Pro, legacy, admin) — same height, one row.
            let rich = extra?["badges"] as? [[String: Any]] ?? []
            let plain = rich.isEmpty ? p.badges : []
            // ui-3 #1: small badge icons only; a tap says what each one is.
            BadgeMedallionRow(level: p.level.map { Int($0) }, isPro: p.isPro, proSince: p.proSince, plain: plain, rich: rich, onLevel: onLevel)
                .padding(.leading, -7)
            if p.customStatusText != nil || p.customStatusEmoji != nil {
                // A "My Emojis" status draws its image when this device holds it; the raw `cl:p_…` reference is never shown.
                StatusLine(emoji: p.customStatusEmoji, text: p.customStatusText, fallback: nil, size: 20) { ClText($0, Cl.Roles.body) }
                .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .padding(.top, 8)
            }
        }
    }

    /// "Last seen …" for an offline profile, else nil (the presence line shows the shaped dot + label).
    private var lastSeenLine: String? {
        ["online", "away", "dnd"].contains(p.status) ? nil : p.lastSeenAt.flatMap(lastSeen)
    }

    private func lastSeen(_ iso: String) -> String? {
        let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return nil }
        let mins = Int(Date().timeIntervalSince(d) / 60)
        if mins < 1 { return "Last seen just now" }
        if mins < 60 { return "Last seen \(mins)m ago" }
        if mins < 24 * 60 { return "Last seen \(mins / 60)h ago" }
        if mins < 7 * 24 * 60 { return "Last seen \(mins / (24 * 60))d ago" }
        return "Last seen " + d.formatted(.dateTime.month(.abbreviated).day())
    }
}

/// The Overview tab (desktop `pfp-overview`): About me and the showcase, then the rail (right now,
/// facts, server context, your private note, the safety-number tick).
private struct ProfileOverview: View {
    let p: UserProfileFfi
    let extra: [String: Any]?
    let myInterests: [String]
    let anniv: Int
    let highFives: Int
    let mostPlayed: [PlayedGameFfi]
    let steam: SteamCardFfi?
    let serverId: String?
    let onAchievements: (() -> Void)?
    let onIntegrations: (() -> Void)?

    var body: some View {
        let games = (extra?["widgets"] as? [String: Any])?["games"] as? [String] ?? []
        let steamId = (extra?["steam"] as? [String: Any])?["steam_id"] as? String
        let top = (extra?["showcase"] as? [String: Any])?["top_achievements"] as? [String] ?? []
        let highlight = steam?.activity.flatMap { $0.highlightTitle != nil ? $0 : nil }
        let empty = p.bio == nil && highlight == nil && p.interests.isEmpty && games.isEmpty && p.links.isEmpty && steamId == nil && top.isEmpty && mostPlayed.isEmpty
        VStack(alignment: .leading, spacing: 14) {
            // SOC-037: Playing (presence game, else verified Steam), Listening to / Watching — art, logo, progress, link.
            RightNowRows(userId: p.userId, offline: p.status == "offline", steamNow: steam?.activity?.nowPlaying) { rows in section("Right now") { rows } }
            if let bio = p.bio { section("About me", locked: p.friendsOnly.contains("bio")) { ClText(bio, Cl.Roles.body) } }
            if let a = highlight { section("Steam", locked: p.friendsOnly.contains("links")) { SteamHighlightRowView(a: a, onOpen: onIntegrations) } }
            if !p.interests.isEmpty {
                let shared = p.interests.filter { myInterests.contains($0) }
                section("Interests") {
                    if !p.isMe && !shared.isEmpty { ClText("You both like: " + shared.map(interestLabel).joined(separator: ", "), Cl.Roles.caption, tone: .accent) }
                    FlowChips(items: p.interests.map(interestLabel), accentFirst: false)
                }
            }
            if !games.isEmpty { section("Favorite games", locked: p.friendsOnly.contains("widgets")) { FlowChips(items: games, accentFirst: false) } }
            if !p.links.isEmpty || steamId != nil {
                section("Links", locked: p.friendsOnly.contains("links")) {
                    LinkChips(links: p.links.map { ($0.platform, $0.handle) }, steamId: steamId)
                    ClText("Ownership of these accounts isn’t verified.", Cl.Roles.caption, tone: .tertiary)
                }
            }
            if !top.isEmpty {
                section("Top achievements") {
                    ForEach(top.compactMap(achievementById)) { a in
                        HStack(spacing: 10) { Image(systemName: "medal.fill").foregroundStyle(ClDark.Colors.glow); VStack(alignment: .leading, spacing: 0) { ClText(a.name, Cl.Roles.rowTitle, lines: 1); ClText(a.description, Cl.Roles.caption, tone: .tertiary) } }
                    }
                    if let onAchievements { ClButton("View all achievements", variant: .link, size: .sm, action: onAchievements) }
                }
            }
            MostPlayedView(games: mostPlayed)
            if empty { ClText(p.isMe ? "Your showcase is empty. Add games, links and achievements in Settings > Profile." : "Nothing in this showcase yet.", Cl.Roles.body, tone: .tertiary) }
            if anniv > 0 { HStack(spacing: 8) { Image(systemName: "birthday.cake.fill").foregroundStyle(ClDark.Colors.glow); ClText(anniv == 1 ? "One year of friendship today" : "\(anniv) years of friendship today", Cl.Roles.body) }.padding(12).frame(maxWidth: .infinity, alignment: .leading).background(ClDark.Colors.glow.opacity(0.12), in: RoundedRectangle(cornerRadius: 12)) }
            let facts = factList
            if !facts.isEmpty {
                section("About") {
                    ForEach(Array(facts.enumerated()), id: \.offset) { _, f in
                        HStack(spacing: 8) { ClIconView(icon: f.0, size: 14, color: ClDark.Colors.muted); ClText(f.1, Cl.Roles.body, tone: .secondary) }
                    }
                }
            }
            if let serverId { ProfileServerContext(serverId: serverId, userId: p.userId, username: p.username, isMe: p.isMe) }
            if !p.isMe { ProfileNoteField(userId: p.userId) }
        }
    }

    private var factList: [(ClIcon, String)] {
        var out: [(ClIcon, String)] = []
        if let tz = p.timeZone, let zone = TimeZone(identifier: tz) {
            out.append((.clock, "\(A11yClock.time(Date(), zone: zone)) local time"))   // Settings → Accessibility → Time format
        }
        if let s = p.friendsSince { out.append((.friends, "Friends since \(monthLabel(s))")) }
        if p.isMe && highFives > 0 { out.append((.hand, "\(highFives) high-five\(highFives == 1 ? "" : "s") received")) }
        return out
    }

    private func section<C: View>(_ title: String, locked: Bool = false, @ViewBuilder content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                ClText(title, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).accessibilityAddTraits(.isHeader)
                if locked { ClIconView(icon: .lock, size: 11, color: ClDark.Colors.faint) }
            }
            content()
        }
    }
}

private func monthLabel(_ ym: String) -> String {
    let f = DateFormatter(); f.dateFormat = "yyyy-MM"; f.timeZone = TimeZone(identifier: "UTC")
    guard let d = f.date(from: ym) else { return ym }
    let o = DateFormatter(); o.dateFormat = "MMM yyyy"; o.timeZone = TimeZone(identifier: "UTC")
    return o.string(from: d)
}

/// Chips that wrap onto more lines.
private struct FlowChips: View {
    let items: [String]
    let accentFirst: Bool
    var body: some View {
        WrapLayout(spacing: 6) {
            ForEach(Array(items.enumerated()), id: \.offset) { i, t in
                let accent = accentFirst && i == 0
                ClText(t, Cl.Roles.caption, tone: accent ? .accent : .secondary)
                    .padding(.horizontal, 10).padding(.vertical, 4)
                    .background(accent ? ClDark.Colors.lume.opacity(0.14) : ClDark.Colors.surface, in: Capsule())
                    .overlay(Capsule().stroke(accent ? ClDark.Colors.lume.opacity(0.35) : ClDark.Colors.border, lineWidth: 1))
            }
        }
    }
}

/// A minimal wrapping layout (iOS 16 Layout).
struct WrapLayout: Layout {
    var spacing: CGFloat = 6
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxW = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0, width: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > 0 && x + sz.width > maxW { x = 0; y += rowH + spacing; rowH = 0 }
            x += sz.width + spacing; rowH = max(rowH, sz.height); width = max(width, x - spacing)
        }
        return CGSize(width: width, height: y + rowH)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, rowH: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > bounds.minX && x + sz.width > bounds.maxX { x = bounds.minX; y += rowH + spacing; rowH = 0 }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(sz))
            x += sz.width + spacing; rowH = max(rowH, sz.height)
        }
    }
}

extension Color {
    /// `#rrggbb` (the core has already validated it).
    init?(hex: String) {
        guard hex.count == 7, hex.hasPrefix("#"), let v = UInt32(hex.dropFirst(), radix: 16) else { return nil }
        self.init(red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255)
    }
}

/// One screenshot picked for a report (kept in memory only until sent).
private struct ReportShot: Identifiable {
    let id = UUID()
    let bytes: Data
    let image: UIImage?
}

/// Desktop ReportModal for a person: Reason (required), Description, the verified message (with "Also send the image"),
/// an excerpt when it cannot be verified, and up to 4 screenshots. A child-safety (CSAM) report takes NO images: the
/// sheet says so and never offers the picker. Everything sent was chosen by the reporter on this device.
/// (Evidence upload written blind, Mac unreachable; mirrors Android `ReportSheet`.)
struct ReportSheet: View {
    let userId: String
    let username: String
    var snippet: String? = nil
    /// The reported message's id: with it the report carries a franking proof (desktop buildFrankedReport).
    var messageId: String? = nil
    let onDone: () -> Void
    @State private var type = ""
    @State private var description = ""
    @State private var excerpt = ""
    @State private var busy = false
    @State private var error: String?
    @State private var sent = false
    @State private var sentNote: String?
    @State private var shots: [ReportShot] = []
    @State private var shotProblems: [String] = []
    @State private var picks: [PhotosPickerItem] = []
    @State private var includeFile = true
    private var isCsam: Bool { type == "csam" }
    /// What goes to the team as the message: the verified body, or the excerpt as edited.
    private var sentText: String { proof?.verified == true ? (proof?.preview ?? "") : excerpt }
    /// Stickers / custom emoji of the reported message that go with the report (desktop ReportEmojiList). Local read.
    private var emojiItems: [ReportEmojiItemFfi] { messageId.map { Core.shared.engine.reportEmojiItems(messageId: $0, sentText: sentText) } ?? [] }
    private var proof: ReportProofFfi? { messageId.map { Core.shared.engine.reportProof(messageId: $0) } }
    /// "ok" = the verified message's image can go too; "type" / "size" = only its name, type and size reach the team.
    private var fileState: String {
        guard let messageId, proof?.verified == true else { return "" }
        return Core.shared.engine.reportFileState(messageId: messageId)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                if sent {
                    ClText("Report sent", Cl.Roles.modalTitle)
                    ClText("Thank you for helping keep Cipherline safe.", Cl.Roles.body, tone: .secondary)
                    ClText("Your report has been received. Our team will review it and take appropriate action.", Cl.Roles.body, tone: .secondary)
                    if let sentNote { ClText(sentNote, Cl.Roles.bodySm, tone: .secondary) }
                    ClButton("Done", action: onDone)
                } else {
                    ClText("Report \(username)", Cl.Roles.modalTitle)
                    ClText("Tell our team what happened.", Cl.Roles.body, tone: .secondary)
                    HStack(alignment: .top, spacing: 8) {
                        ClIconView(icon: .shieldCheck, size: 15, color: Cl.Colors.muted).padding(.top, 2)
                        ClText("Because messages are end-to-end encrypted, only you can see their content. The information you include here is what our team will have to review. False reports may result in action against your account.", Cl.Roles.bodySm, tone: .secondary)
                    }
                    SubLabel(text: "Reason · Required")
                    ClSelect(value: type, onChange: { type = $0; error = nil },
                             options: [SdOption(value: "", label: "Select a reason…")] + reportTypes().map { SdOption(value: $0.value, label: $0.label) },
                             label: "Reason", fill: true)
                    ClInput(text: $description, label: "Description · Optional", placeholder: "Briefly describe the violation…")
                    if let p = proof, p.verified {
                        // A verified message replaces the typed excerpt (which is not trusted).
                        SubLabel(text: "The message · Verified")
                        ClText("This message is sent with a cryptographic proof that \(username) sent exactly this, so it cannot be changed or faked. Our team sees it as verified.", Cl.Roles.bodySm, tone: .secondary)
                        ClText(p.preview, Cl.Roles.body)
                            .padding(.horizontal, 10).padding(.vertical, 8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.white.opacity(0.04), in: RoundedRectangle(cornerRadius: 8))
                        if fileState == "ok" && !isCsam {
                            ClCheckbox(checked: $includeFile, label: "Also send the image from this message (checked against what was sent)")
                        }
                        if (fileState == "type" || fileState == "size") && !isCsam {
                            ClText((fileState == "size" ? "This image is too large to send with a report (over 8 MB), so our team will see only its name, type and size."
                                    : "This file can’t be sent with a report, so our team will see only its name, type and size.") + " Add a screenshot below if it helps show what’s in it.",
                                   Cl.Roles.bodySm, tone: .secondary)
                        }
                    } else {
                        if let p = proof { ClText(p.why, Cl.Roles.bodySm, tone: .careful) }
                        ClInput(text: $excerpt, label: "Content excerpt · " + (proof != nil ? "Unverified" : "Optional — paste what you saw"), placeholder: "Paste a message or describe content you received…")
                    }
                    if !emojiItems.isEmpty {
                        SubLabel(text: "Stickers and emoji in this message")
                        ForEach(emojiItems, id: \.id) { item in
                            VStack(alignment: .leading, spacing: 2) {
                                ClText(":\(item.name):", Cl.Roles.body)
                                ClText(reportEmojiNote(source: item.source, state: item.state, isCsam: isCsam), Cl.Roles.bodySm, tone: .secondary)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    if isCsam {
                        HStack(alignment: .top, spacing: 8) {
                            ClIconView(icon: .shieldAlert, size: 15, color: Cl.Colors.flash).padding(.top, 2)
                            ClText("Do not capture or upload images for a child-safety report. Our team gets what it needs from the report itself.", Cl.Roles.bodySm, tone: .careful)
                        }
                    } else {
                        SubLabel(text: "Screenshots · Optional — up to 4")
                        if !shots.isEmpty {
                            HStack(spacing: 10) {
                                ForEach(shots) { sh in
                                    ZStack(alignment: .topTrailing) {
                                        Group {
                                            if let img = sh.image { Image(uiImage: img).resizable().scaledToFill() } else { Cl.Colors.surface }
                                        }
                                        .frame(width: 72, height: 72).clipShape(RoundedRectangle(cornerRadius: 8))
                                        Button { shots.removeAll { $0.id == sh.id }; shotProblems = [] } label: {
                                            ClIconView(icon: .close, size: 12, color: Cl.Colors.text)
                                                .frame(width: 28, height: 28).background(Cl.Colors.abyss, in: Circle())
                                                .overlay(Circle().stroke(Cl.Colors.border, lineWidth: 1))
                                        }
                                        .buttonStyle(.plain).offset(x: 6, y: -6)
                                        .accessibilityLabel("Remove screenshot")
                                    }
                                }
                            }
                        }
                        PhotosPicker(selection: $picks, maxSelectionCount: max(1, 4 - shots.count), matching: .images) {
                            ClText("Add a screenshot", Cl.Roles.body, tone: .accent)
                                .padding(.horizontal, 12).padding(.vertical, 8)
                                .overlay(RoundedRectangle(cornerRadius: 10).stroke(Cl.Colors.border, lineWidth: 1))
                        }
                        .disabled(shots.count >= 4 || busy)
                        .onChange(of: picks) { items in
                            guard !items.isEmpty else { return }
                            Task { await addShots(items) }
                        }
                        ForEach(shotProblems, id: \.self) { ClText($0, Cl.Roles.bodySm, tone: .careful) }
                    }
                    if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                    HStack(spacing: 8) {
                        ClText(busy ? "Sending…" : "Only what you include is sent", Cl.Roles.caption, tone: .tertiary)
                        Spacer()
                        ClButton("Cancel", variant: .ghost, size: .sm, enabled: !busy, action: onDone)
                        ClButton(busy ? "Submitting…" : "Submit report", variant: .danger, size: .sm, enabled: !busy) {
                            guard !type.isEmpty else { error = "Please select a reason for the report."; return }
                            Task { await submit() }
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
            .padding(.top, 8)
            .background(GeometryReader { g in Color.clear.onAppear { fit = g.size.height }.onChange(of: g.size.height) { fit = $0 } })
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        // Android: the sheet is as tall as its content (it grows to full height only if it must).
        .presentationDetents(fit > 0 ? [.height(fit + 24), .large] : [.large])
        .presentationDragIndicator(.visible)
        .onAppear { excerpt = snippet ?? "" }
    }
    @State private var fit: CGFloat = 0

    /// Desktop `pickReportImages`: PNG / JPEG / WebP by magic bytes (the core decides), up to 4, each up to 8 MB.
    private func addShots(_ items: [PhotosPickerItem]) async {
        var problems: [String] = []
        for item in items {
            guard let data = try? await item.loadTransferable(type: Data.self) else { problems.append("A photo could not be read."); continue }
            if shots.count >= 4 { problems.append("You can attach up to 4 images; one was not added."); continue }
            if data.count > 8 * 1024 * 1024 { problems.append("An image is larger than 8 MB."); continue }
            if Core.shared.engine.reportImageKind(head: data.prefix(16)).isEmpty { problems.append("A photo is not a PNG, JPEG or WebP image."); continue }
            shots.append(ReportShot(bytes: data, image: UIImage(data: data)))
        }
        shotProblems = problems
        picks = []
    }

    private func submit() async {
        busy = true
        error = nil
        do {
            let v: ReportVerdictFfi
            if let messageId {
                v = try await Core.shared.engine.reportMessage(userId: userId, reportType: type, description: description.isEmpty ? nil : description,
                                                               messageId: messageId, snippet: excerpt.isEmpty ? nil : excerpt)
            } else {
                v = try await Core.shared.engine.reportUser(userId: userId, reportType: type, description: description.isEmpty ? nil : description,
                                                            snippet: excerpt.isEmpty ? nil : excerpt)
            }
            // Images go up AFTER the report exists; a failure never undoes the report.
            var failed = 0, total = 0
            var emojiNote: String?
            if let rid = v.reportId, !isCsam {
                // The reported message's personal sticker / emoji pictures (only this device has their bytes; the API checks each
                // against its content-addressed id). Never undoes the report.
                if let messageId, emojiItems.contains(where: { $0.state == "included" }) {
                    let r = await Core.shared.engine.reportAttachEmoji(reportId: rid, messageId: messageId, sentText: sentText)
                    if r.failed > 0 {
                        let n = r.attached + r.failed
                        emojiNote = "\(r.failed) of \(n) sticker or emoji picture\(n == 1 ? "" : "s") could not be attached; our team will see \(r.failed == 1 ? "its name" : "their names")."
                    }
                }
                for sh in shots { total += 1; if await !Core.shared.engine.reportAttachScreenshot(reportId: rid, bytes: sh.bytes) { failed += 1 } }
                if fileState == "ok", includeFile, let messageId, v.evidence == "verified" {
                    total += 1
                    if await !Core.shared.engine.reportAttachMessageFile(reportId: rid, messageId: messageId) { failed += 1 }
                }
            }
            var notes: [String] = []
            if proof?.verified == true && v.evidence == "unverified" { notes.append("The message could not be verified by the server, so it was filed as unverified text.") }
            if failed > 0 { notes.append("\(failed) of \(total) image\(total == 1 ? "" : "s") could not be attached.") }
            if let emojiNote { notes.append(emojiNote) }
            sentNote = notes.isEmpty ? nil : notes.joined(separator: " ")
            shots = []
            sent = true
        } catch { self.error = errorText(error) }
        busy = false
    }
}

private let noteMax = 256

/// Desktop ProfileNoteField: "Add a private note" → a note only you can see, saved when the field
/// loses focus (or the profile closes), encrypted and synced between your own devices.
struct ProfileNoteField: View {
    let userId: String
    @ObservedObject private var core = Core.shared
    @State private var saved = ""
    @State private var draft = ""
    @State private var open = false
    @FocusState private var focused: Bool

    var body: some View {
        Group {
            if !open && saved.isEmpty {
                Button { open = true; DispatchQueue.main.async { focused = true } } label: {
                    HStack(spacing: 6) {
                        ClIconView(icon: .edit, size: 13, color: ClDark.Colors.muted)
                        ClText("Add a private note", Cl.Roles.caption, tone: .secondary)
                    }
                    .padding(.horizontal, 10).padding(.vertical, 6)
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(ClDark.Colors.border, style: StrokeStyle(lineWidth: 1, dash: [3, 2])))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("profile-note-add")
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        ClText("Private note", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                        ClIconView(icon: .lock, size: 11, color: ClDark.Colors.faint).accessibilityLabel("Only you can see this")
                    }
                    TextField("Only you can see this", text: Binding(get: { draft }, set: { draft = String($0.prefix(noteMax)) }), axis: .vertical)
                        .lineLimit(3...8)
                        .focused($focused)
                        .font(.custom(Cl.Roles.body.postScriptName, size: Cl.Roles.body.size, relativeTo: .body))
                        .foregroundStyle(ClDark.Colors.text)
                        .tint(ClDark.Colors.lume)
                        .padding(.horizontal, 10).padding(.vertical, 8)
                        .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 10))
                        .overlay(RoundedRectangle(cornerRadius: 10).stroke(focused ? ClDark.Colors.lume : ClDark.Colors.border, lineWidth: 1))
                        .accessibilityLabel("Private note. Only you can see this.")
                        .accessibilityIdentifier("profile-note-input")
                    ClText("\(draft.count)/\(noteMax) · encrypted on your devices, never on our servers", Cl.Roles.caption, tone: .tertiary)
                }
            }
        }
        .onAppear { saved = core.engine.note(userId: userId); draft = saved }
        .onChange(of: focused) { now in if !now { commit() } }
        .onDisappear { commit() }
        .onReceive(core.events) { e in
            // Follow the stored note when another device syncs a change (unless it is being edited).
            guard case let .ownDataChanged(slot) = e, slot == "profile_notes" else { return }
            let now = core.engine.note(userId: userId)
            if now != saved { if !focused || draft == saved { draft = now }; saved = now }
        }
    }

    private func commit() {
        guard draft != saved else { return }
        if (try? core.engine.setNote(userId: userId, text: draft)) == true {
            saved = core.engine.note(userId: userId); draft = saved
        } else { draft = saved }
    }
}


/// Server context on a profile opened from a server — desktop `ProfileModal` with `roleCtx` (see
/// Android `ProfileServerContext`): the server nickname (editable by MANAGE_NICKNAMES, or yourself
/// with CHANGE_NICKNAME; blank = their username) and the roles. Managers (MANAGE_ROLES) toggle role
/// chips; everyone else sees them read-only.
struct ProfileServerContext: View {
    let serverId: String
    let userId: String
    let username: String
    let isMe: Bool
    @State private var mine: Set<String> = []
    @State private var error: String?
    @State private var nickname: String?
    @State private var editing = false
    @State private var draft = ""
    @State private var saving = false
    @State private var nickError: String?
    @State private var roleQuery = ""
    /// smooth-ios: the four reads below (access, roles, the WHOLE member list to find one member, every server) ran on the main thread on
    /// every body of this section: each role-search keystroke, each role chip toggled. The first body still reads them (same first frame
    /// as before); later bodies reuse that answer. Nothing here changes them: a role toggle only edits `mine`, a nickname `nickname`.
    @StateObject private var ctx = Ctx()
    @State private var seeded = false
    final class Ctx: ObservableObject {
        struct Snap { let access: ServerAccessFfi; let roles: [SrvRoleFfi]; let member: SrvMemberFfi?; let name: String }
        private var snap: Snap?
        private var key = ""
        func get(_ serverId: String, _ userId: String) -> Snap {
            if let snap, key == serverId + "\u{1}" + userId { return snap }
            let engine = Core.shared.engine
            let s = Snap(access: engine.srvAccess(serverId: serverId), roles: engine.srvRoles(serverId: serverId),
                         member: engine.srvMembersFlat(serverId: serverId, query: "").first { $0.userId == userId },
                         name: engine.servers()?.first { $0.serverId == serverId }?.name ?? "this server")
            snap = s; key = serverId + "\u{1}" + userId
            return s
        }
    }

    var body: some View {
        let engine = Core.shared.engine
        let snap = ctx.get(serverId, userId)
        let access = snap.access
        let roles = snap.roles
        let member = snap.member
        let name = snap.name
        let held = roles.filter { mine.contains($0.roleId) }
        let canNick = isMe ? access.canChangeOwnNickname : access.canManageNicknames
        Group {
            if member != nil {
                VStack(alignment: .leading, spacing: 12) {
                    ClText(name, Cl.Roles.caption, tone: .tertiary, lines: 1)
                    VStack(alignment: .leading, spacing: 6) {
                        ClText("Server nickname", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                        if editing {
                            ClInput(text: Binding(get: { draft }, set: { draft = String($0.prefix(32)) }), placeholder: username).accessibilityLabel("Server nickname")
                            if let nickError { ClText(nickError, Cl.Roles.caption, tone: .careful) }
                            ClText("Leave blank to use their username.", Cl.Roles.caption, tone: .tertiary)
                            HStack(spacing: 8) {
                                ClButton("Cancel", variant: .ghost, size: .sm, enabled: !saving) { editing = false; nickError = nil }
                                ClButton("Save", size: .sm, loading: saving) {
                                    Task {
                                        saving = true; nickError = nil
                                        let t = draft.trimmingCharacters(in: .whitespaces)
                                        do { try await engine.srvSetNickname(serverId: serverId, userId: userId, nickname: t); nickname = t.isEmpty ? nil : t; editing = false }
                                        catch { nickError = errorText(error) }
                                        saving = false
                                    }
                                }
                            }
                        } else {
                            HStack(spacing: 8) {
                                ClText(nickname ?? "None", Cl.Roles.body, tone: nickname == nil ? .tertiary : .secondary)
                                Spacer()
                                if canNick {
                                    Button { draft = nickname ?? ""; nickError = nil; editing = true } label: {
                                        ClIconView(icon: .edit, size: 16, color: ClDark.Colors.muted).frame(width: 48, height: 48).contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain).accessibilityLabel("Edit nickname")
                                }
                            }
                        }
                    }
                    if !roles.isEmpty && (!held.isEmpty || access.canManageRoles) {
                        VStack(alignment: .leading, spacing: 6) {
                            ClText(access.canManageRoles ? "Roles in \(name)" : "Roles · \(held.count)", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                            // Role search (RoleSearchRule): assigning, over the threshold; held roles stay listed.
                            let pick = RoleSearchRule.filter(roles, roleQuery, name: { $0.name }, keep: { mine.contains($0.roleId) })
                            if access.canManageRoles && RoleSearchRule.show(roles.count) { RoleSearchField(count: roles.count, query: $roleQuery) }
                            if access.canManageRoles && pick.isEmpty { NoRolesMatch(query: roleQuery) }
                            SrvFlow {
                                if access.canManageRoles {
                                    ForEach(pick, id: \.roleId) { r in
                                        SrvChoiceChip(label: r.name, selected: mine.contains(r.roleId), leading: r.icon.map { AnyView(RoleIconBadge(serverId: serverId, icon: $0, size: 13, decorative: true)) }) {
                                            let on = mine.contains(r.roleId); let prev = mine
                                            if on { mine.remove(r.roleId) } else { mine.insert(r.roleId) }
                                            error = nil
                                            Task { do { try await engine.srvSetRole(serverId: serverId, userId: userId, roleId: r.roleId, assigned: !on) } catch { mine = prev; self.error = errorText(error) } }
                                        }
                                    }
                                } else {
                                    ForEach(held, id: \.roleId) { r in
                                        let c = r.color.flatMap(Color.init(hex:))
                                        HStack(spacing: 6) {
                                            Circle().fill(roleSwatch(c, r.secondaryColor, fallback: Color.white.opacity(0.35))).frame(width: 8, height: 8)
                                            // Desktop `pcd-role`: the role's own icon (13 px) between the swatch and the name; decorative, the name is adjacent.
                                            if let ic = r.icon { RoleIconBadge(serverId: serverId, icon: ic, size: 13, decorative: true) }
                                            ClText(r.name, Cl.Roles.caption, color: c ?? ClDark.Colors.text.opacity(0.8))
                                        }
                                        .padding(.horizontal, 10).padding(.vertical, 5)
                                        .background((c ?? .white).opacity(c != nil ? 0.12 : 0.06), in: Capsule())
                                    }
                                }
                            }
                            if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
                        }
                    }
                }
                .padding(14).frame(maxWidth: .infinity, alignment: .leading)
                .background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            }
        }
        .onAppear {
            // smooth-ios: the first appear takes the member the first body just read (it was a second full member-list read on the main
            // thread, in the profile's push frame). A later appear re-reads the server's current answer, as before, on a worker.
            if !seeded {
                seeded = true
                let m = ctx.get(serverId, userId).member
                mine = Set(m?.roleIds ?? []); nickname = m?.nickname
            } else {
                let sid = serverId, uid = userId
                Task { @MainActor in
                    let m = await engineIO { Core.shared.engine.srvMembersFlat(serverId: sid, query: "").first { $0.userId == uid } }
                    mine = Set(m?.roleIds ?? []); nickname = m?.nickname
                }
            }
        }
    }
}


/// ISO-8601 with or without fractional seconds.
func parseIsoDate(_ s: String) -> Date? {
    if let d = ISO8601DateFormatter().date(from: s) { return d }
    let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f.date(from: s)
}
