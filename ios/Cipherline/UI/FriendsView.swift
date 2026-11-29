import SwiftUI
import UIKit

// Desktop `components/FriendsPane.tsx` + AddFriendModal + FriendActionDialog (see the Android
// FriendsScreen for the same rules): All friends grouped Online / Offline with presence,
// Pending (Incoming Accept / Decline, Sent "Waiting"), Blocked (Unblock), desktop's copy.

private enum FriendsTab: Hashable { case all, activity, pending, blocked }

/// utils/userStatusModel.ts STATUS_CONFIG.
private func statusColor(_ s: String) -> Color {
    presenceOfStatus(s).color
}
private func statusLabel(_ s: String) -> String? {
    switch s { case "online": return "Online"; case "away": return "Idle"; case "dnd": return "Do Not Disturb"; default: return nil }
}

private let dayMs = 86_400_000.0
private let iso: ISO8601DateFormatter = { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f }()
private func ms(_ s: String?) -> Double? {
    guard let s, let d = iso.date(from: s) ?? ISO8601DateFormatter().date(from: s) else { return nil }
    return d.timeIntervalSince1970 * 1000
}
/// utils/friendRequestTiming.ts.
private func daysAgo(_ s: String?) -> String? {
    guard let t = ms(s) else { return nil }
    let d = max(0, Int((Date().timeIntervalSince1970 * 1000 - t) / dayMs))
    return d == 0 ? "today" : d == 1 ? "yesterday" : "\(d) days ago"
}
private func expiry(_ s: String?) -> String? {
    guard let t = ms(s) else { return nil }
    let left = max(0, Int((((t + 30 * dayMs) - Date().timeIntervalSince1970 * 1000) / dayMs).rounded(.up)))
    if left > 7 { return nil }
    return left <= 0 ? "Expires soon" : left == 1 ? "Expires tomorrow" : "Expires in \(left) days"
}

private let nameRole = Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 14.5, lineHeight: 18, tracking: 0)
private let subRole = Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 12, lineHeight: 15, tracking: 0)
private let groupRole = Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 11, lineHeight: 14, tracking: 0.88)

private enum FriendConfirm: Identifiable {
    case block(PersonFfi), unfriend(PersonFfi)
    var id: String { switch self { case let .block(p): return "b" + p.userId; case let .unfriend(p): return "u" + p.userId } }
}

struct FriendsView: View {
    @Environment(\.dynamicTypeSize) private var dynamicType
    /// avatar-rings: the friends rows follow the one ring switch (default `.noRings`).
    @Environment(\.presenceStyle) private var presenceStyle
    let subtitle: String?
    let bottom: CGFloat
    let onOpenChat: (ConversationFfi) -> Void
    @ObservedObject private var core = Core.shared
    @State private var friends: FriendsFfi? = HomePrefetch.shared.friendsIfReady()   // perf-a F2: no core call in an initializer; `.task` reads it if the prefetch had not landed
    @State private var error = false
    @State private var refreshing = false
    @State private var tab: FriendsTab = .all
    @State private var search = ""
    @State private var adding = false
    @State private var menuFor: PersonFfi?
    @State private var addToGroupFor: PersonFfi?
    @State private var inviteFor: PersonFfi?
    @State private var confirm: FriendConfirm?
    @State private var busy: Set<String> = []
    @State private var notice: String?

    private var accepted: [PersonFfi] { (friends?.accepted ?? []).sorted { $0.username.lowercased() < $1.username.lowercased() } }

    var body: some View {
        let online = accepted.filter { $0.status != "offline" }
        let summary: String = friends == nil ? " " : accepted.isEmpty ? "No friends yet"
            : online.isEmpty ? "\(accepted.count) friend\(accepted.count != 1 ? "s" : ""), nobody online right now"
            : "\(online.count) online of \(accepted.count) friend\(accepted.count != 1 ? "s" : "")"
        let incoming = friends?.incoming.count ?? 0
        VStack(spacing: 0) {
            // ui-3 #13/#15: title, summary, refresh and Add Friend live in the shared HomeTopBar.
            HomeBarSpace()
                .onAppear { FriendsBarState.shared.onRefresh = { refresh() }; FriendsBarState.shared.onAdd = { adding = true } }
                .onChange(of: summary) { FriendsBarState.shared.summary = $0 }
                .onChange(of: refreshing) { FriendsBarState.shared.refreshing = $0 }
                .task { FriendsBarState.shared.summary = summary }
            ClSegmented(value: $tab, options: [
                ClOption(value: .all, label: "All", count: accepted.isEmpty ? nil : accepted.count),
                // SOC-079: desktop's Friends activity panel, as a tab on the phone.
                ClOption(value: .activity, label: "Activity", count: nil),
                ClOption(value: .pending, label: "Pending", count: incoming + (friends?.outgoing.count ?? 0) > 0 ? incoming + (friends?.outgoing.count ?? 0) : nil, attention: incoming > 0),
                ClOption(value: .blocked, label: "Blocked", count: (friends?.blocked.count ?? 0) > 0 ? friends?.blocked.count : nil),
            ])
            .padding(.horizontal, 12).padding(.top, 12).padding(.bottom, 10)   // ui-3 #15: same gap under the bar as Messages
            if tab == .all && !accepted.isEmpty { ClSearchField(text: $search, placeholder: "Search friends").padding(.horizontal, 12).padding(.bottom, 8) }
            if tab == .activity && !(friends == nil && error) {
                FriendsActivityList(friendsLoaded: friends != nil, onAdd: { adding = true })
            } else if friends == nil && error {
                ClEmptyState(title: "Couldn't load your friends", body_: "We can't reach the server right now. Your friends are fine - we'll keep trying.") {
                    ClButton("Try again", size: .sm, enabled: !refreshing, icon: .refresh) { refresh() }
                }
                Spacer()
            } else if friends == nil {
                ClText("Loading your friends…", Cl.Roles.caption, tone: .tertiary).padding(20)
                Spacer()
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        if error { ClText("Couldn’t refresh your friends - showing the last list we have. Retrying…", Cl.Roles.caption, tone: .tertiary).padding(8) }
                        switch tab {
                        case .all: allTab
                        case .pending: pendingTab
                        case .blocked: blockedTab
                        case .activity: EmptyView()
                        }
                    }
                    .padding(.horizontal, 8).padding(.bottom, bottom)
                }
            }
        }
        .task { if let f = await engineIO({ Core.shared.engine.friends() }) { friends = f }; refresh() }   // the prefetch is a launch-time snapshot: re-read once, off the main thread
        .onReceive(core.events) { e in if case .friendsChanged = e { friends = core.engine.friends() } }
        .confirmationDialog(menuFor?.tag ?? "", isPresented: Binding(get: { menuFor != nil }, set: { if !$0 { menuFor = nil } }), titleVisibility: .visible, presenting: menuFor) { p in
            Button("Profile") { ProfileNav.shared.open(p.userId) }
            Button("Message") { message(p) }
            Button("Call") { call(p) }
            Button("Add to Group Chat") { addToGroupFor = p }
            Button("Invite to Server") { inviteFor = p }
            Button("Remove Friend", role: .destructive) { confirm = .unfriend(p) }
            Button("Block", role: .destructive) { confirm = .block(p) }
        }
        .alert(confirmTitle, isPresented: Binding(get: { confirm != nil }, set: { if !$0 { confirm = nil } }), presenting: confirm) { c in
            Button("Cancel", role: .cancel) {}
            switch c {
            case let .block(p): Button("Block", role: .destructive) { act(p.userId, "Block Failed") { try await core.engine.setBlocked(userId: p.userId, blocked: true) } }
            case let .unfriend(p): Button("Remove", role: .destructive) { act(p.userId, "Remove Failed") { try await core.engine.removeFriend(userId: p.userId) } }
            }
        } message: { c in
            switch c {
            case .block: Text("They are removed from your friends and cut off from you.\n\n• Removed from your friends\n• Can’t message you or send friend requests, even in shared groups\n• They aren’t notified that you blocked them\n\nUnblock in Friends → Blocked")
            case .unfriend: Text("They stay in your chat history, but you stop being friends.\n\n• Removed from your friends list\n• You’ll no longer be able to send messages\n• Your chat history stays visible\n\nYou can send a new request later")
            }
        }
        .sheet(item: $addToGroupFor) { p in ClPopupHost { AddToGroupSheet(userId: p.userId, name: p.username, onDismiss: { addToGroupFor = nil }).presentationDetents([.medium, .large]) } }
        .sheet(item: $inviteFor) { p in ClPopupHost { InviteToServerSheet(userId: p.userId, name: p.username, onDismiss: { inviteFor = nil }).presentationDetents([.medium, .large]) } }
        .sheet(isPresented: $adding, onDismiss: refresh) { ClPopupHost { AddFriendSheet { adding = false } } }
        .overlay(alignment: .bottom) {
            if let notice {
                ClText(notice, Cl.Roles.rowSub)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                    .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
                    .swipeAwayNotice { self.notice = nil }
                    .padding(.bottom, bottom)
                    .task(id: notice) { try? await Task.sleep(nanoseconds: 3_000_000_000); if self.notice == notice { self.notice = nil } }
            }
        }
    }

    private var confirmTitle: String {
        switch confirm { case let .block(p)?: return "Block \(p.tag)?"; case let .unfriend(p)?: return "Remove \(p.tag) as a friend?"; default: return "" }
    }

    private func refresh() {
        Task {
            refreshing = true
            do { friends = try await core.engine.refreshFriends(); error = false } catch { self.error = true }
            refreshing = false
        }
    }

    private func act(_ id: String, _ failTitle: String, _ op: @escaping () async throws -> Void) {
        Task {
            busy.insert(id)
            do { try await op() } catch { notice = "\(failTitle): \(errorText(error))" }
            friends = core.engine.friends()
            busy.remove(id)
        }
    }

    private func call(_ p: PersonFfi) {
        Task {
            do {
                let conv = try await core.engine.openDm(userId: p.userId)
                CallManager.shared.start(conversationId: conv.id, title: p.username, video: false)
            } catch { notice = "Call Failed: \(errorText(error))" }
        }
    }

    private func message(_ p: PersonFfi) {
        Task {
            do { onOpenChat(try await core.engine.openDm(userId: p.userId)) } catch { notice = "DM Failed: \(errorText(error))" }
        }
    }

    @ViewBuilder private func group(_ title: String, _ count: Int, hint: String? = nil) -> some View {
        HStack(spacing: 6) {
            ClText(title, groupRole, tone: .tertiary, uppercase: true)
            ClText("\(count)", Cl.Roles.monoSm, tone: .tertiary)
            if let hint { ClText("· \(hint)", subRole, tone: .tertiary, lines: 1) }
        }
        .padding(.horizontal, 8).padding(.top, 14).padding(.bottom, 6)
    }

    @ViewBuilder private var allTab: some View {
        let incoming = friends?.incoming ?? []
        if !incoming.isEmpty && search.isEmpty {
            let names = incoming.map(\.username)
            let who = names.count == 1 ? "\(names[0]) wants to be friends"
                : names.count == 2 ? "\(names[0]) and \(names[1]) want to be friends"
                : "\(names[0]), \(names[1]) and \(names.count - 2) more want to be friends"
            HStack(spacing: 12) {
                ClIconView(icon: .addFriend, size: 17, color: Cl.Colors.lume)
                VStack(alignment: .leading, spacing: 0) {
                    ClText(incoming.count == 1 ? "1 friend request" : "\(incoming.count) friend requests", nameRole)
                    ClText(who, subRole, tone: .secondary, lines: 2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                ClButton("Review", variant: .ghost, size: .sm) { tab = .pending }
            }
            .padding(12)
            .background(Cl.Colors.lumeTint, in: RoundedRectangle(cornerRadius: 14))
            .padding(.vertical, 6)
        }
        let shown = accepted.filter { search.isEmpty || $0.username.localizedCaseInsensitiveContains(search) }
        if accepted.isEmpty {
            ClEmptyState(title: "Your circle is quiet for now", body_: "Add people you trust. Every message is end-to-end encrypted — just you and them.") {
                ClButton("Add a Friend", size: .sm, icon: .addFriend) { adding = true }
            }
        } else if shown.isEmpty {
            ClEmptyState(title: "No friends match “\(search)”", body_: "Search looks at usernames.") {
                ClButton("Clear search", variant: .ghost, size: .sm) { search = "" }
            }
        } else {
            let on = shown.filter { $0.status != "offline" }, off = shown.filter { $0.status == "offline" }
            // status-parity: the row's identity carries its presence. `ClTracked` holds only a closure, which SwiftUI cannot diff, so a
            // live status change regrouped the row (Online / Offline) but left its dot and status line on the old value.
            if !on.isEmpty { group("Online", on.count); ForEach(on, id: \.friendTableId) { p in ClTracked { friendRow(p) }.id(presenceKey(p)) } }
            if !off.isEmpty { group("Offline", off.count); ForEach(off, id: \.friendTableId) { p in ClTracked { friendRow(p) }.id(presenceKey(p)) } }
        }
    }

    @ViewBuilder private var pendingTab: some View {
        let f = friends
        if let inc = f?.incoming, !inc.isEmpty {
            group("Incoming", inc.count)
            ForEach(inc, id: \.friendTableId) { p in ClTracked {
                requestRow(p, daysAgo(p.at).map { "Sent you a request \($0)" } ?? "Sent you a friend request", expiry(p.at)) {
                    // Desktop's compact width: the labels collapse to icons (with spoken labels).
                    ClButton(variant: .ok, size: .sm, loading: busy.contains(p.friendTableId), icon: .check, iconOnly: true, accessibilityLabel: "Accept") {
                        act(p.friendTableId, "Accept Failed") { try await core.engine.acceptFriend(friendTableId: p.friendTableId) }
                    }
                    ClButton(variant: .ghost, size: .sm, enabled: !busy.contains(p.friendTableId), icon: .close, iconOnly: true, accessibilityLabel: "Decline") {
                        act(p.friendTableId, "Request Failed") { try await core.engine.removeFriend(userId: p.userId) }
                    }
                }
            }}
        }
        if let out = f?.outgoing, !out.isEmpty {
            group("Sent", out.count, hint: "Requests expire after 30 days")
            ForEach(out, id: \.friendTableId) { p in ClTracked {
                requestRow(p, daysAgo(p.at).map { "Request sent \($0)" } ?? "Waiting for a reply", expiry(p.at)) {
                    HStack(spacing: 4) {
                        ClIconView(icon: .clock, size: 13, color: Cl.Colors.faint)
                        ClText("Waiting", subRole, tone: .tertiary)
                    }
                    .accessibilityElement(children: .ignore).accessibilityLabel("Waiting for a reply")
                }
            }}
        }
        if (f?.incoming.isEmpty ?? true) && (f?.outgoing.isEmpty ?? true) {
            ClEmptyState(title: "No pending requests", body_: "Requests you send or receive wait here for up to 30 days.") {
                ClButton("Add Friend", variant: .ghost, size: .sm, icon: .addFriend) { adding = true }
            }
        }
    }

    @ViewBuilder private var blockedTab: some View {
        let blocked = friends?.blocked ?? []
        if blocked.isEmpty {
            ClEmptyState(title: "You haven't blocked anyone", body_: "Blocked people can't message you or send you friend requests, and they aren't told.") { EmptyView() }
        } else {
            group("Blocked", blocked.count, hint: "They can't message you or send you requests")
            ForEach(blocked, id: \.friendTableId) { p in ClTracked {
                requestRow(p, daysAgo(p.at).map { "Blocked \($0)" } ?? "Blocked", nil, blockedMark: true) {
                    ClButton("Unblock", variant: .ghost, size: .sm, loading: busy.contains(p.userId)) {
                        act(p.userId, "Unblock Failed") { try await core.engine.setBlocked(userId: p.userId, blocked: false) }
                    }
                }
            }}
        }
    }

    private func presenceKey(_ p: PersonFfi) -> String {
        "\(p.friendTableId)|\(p.status)|\(p.onMobile)|\(p.game ?? "")|\(p.customText ?? "")|\(p.customEmoji ?? "")"
    }

    private func avatar(_ p: PersonFfi, status: Bool, blockedMark: Bool = false) -> some View {
        ClAvatar(id: p.userId, name: p.username, size: 40)
            .opacity(blockedMark ? 0.6 : 1)
            .overlay(alignment: .bottomTrailing) {
                // avatar-rings: a list, so it follows `ClPresenceStyle` (default `.noRings`): no backing ring, nothing for offline.
                if blockedMark || (status && (p.status != "offline" || presenceStyle.showOffline)) {
                    // Desktop MobileStatusGlyph on mobile: the round ring becomes a pill around the taller phone.
                    let mobile = !blockedMark && p.onMobile && p.status != "offline"
                    let g = ClMobileGlyphGeometry.of(10)
                    ZStack {
                        if blockedMark || presenceStyle.halo { Capsule().fill(Cl.Colors.abyss).frame(width: mobile ? g.w + 6 : 16, height: mobile ? g.h + 6 : 16) }
                        else { Color.clear.frame(width: mobile ? g.w + 6 : 16, height: mobile ? g.h + 6 : 16) }   // same place, no ring
                        if blockedMark { ClIconView(icon: .block, size: 10, color: Cl.Colors.flash, strokeWidth: 2.5) }
                        else if mobile { ClMobileGlyph(status: presenceOfStatus(p.status), size: 10) }
                        else { ClStatusDot(status: presenceOfStatus(p.status), size: 10, backing: Cl.Colors.abyss) }
                    }
                    .offset(x: 2, y: 2)
                }
            }
    }

    private func friendRow(_ p: PersonFfi) -> some View {
        let quiet: String? = p.status == "offline" ? nil : p.onMobile ? "On mobile" : statusLabel(p.status)
        // A "My Emojis" status draws its image (SOC-064); the raw `cl:p_…` reference is never shown.
        let custom = StatusEmoji.plain(p.customEmoji, p.customText) ?? ""
        let fallbackLine: String? = (p.game != nil && !p.onMobile && p.status != "offline") ? "Playing \(p.game!)" : (p.status != "offline" ? FriendActivityStore.shared.get(p.userId)?.line : nil) ?? quiet
        let line: String? = !custom.isEmpty ? custom : fallbackLine
        return HStack(spacing: 12) {
            Button { ProfileNav.shared.open(p.userId) } label: { avatar(p, status: true) }.buttonStyle(.plain).accessibilityLabel("Open profile")
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 6) {
                    ClText(p.username, nameRole, color: p.status == "offline" ? Cl.Colors.muted : Cl.Colors.text, lines: 1)
                    // SOC-035 (desktop `ProfileBadgeRow size="sm"` on the friend row).
                    FriendBadgeRow(badges: p.badges)
                }
                HStack(spacing: 4) {
                    // Desktop StatusLine's mark: the controller for a game, the platform logo for listening.
                    if custom.isEmpty, p.game != nil, !p.onMobile, p.status != "offline" { ControllerGlyph(size: 12, color: Cl.Colors.faint) }
                    else if custom.isEmpty, p.status != "offline", let h = FriendActivityStore.shared.get(p.userId) { ActivitySourceIcon(kind: h.kind, source: h.source, size: 11, tint: Cl.Colors.faint) }
                    StatusLine(emoji: p.customEmoji, text: p.customText, fallback: fallbackLine, size: 14) { ClText($0, subRole, tone: .tertiary, lines: 1) }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            rowAction(.chat, "Message") { message(p) }
            // usertest3 (Android twin): narrow / large text left the NAME as "ut3…"; Call is in the row's menu too.
            if !isNarrowLayout(dynamicType) { rowAction(.phoneCall, "Call") { call(p) } }
            rowAction(.moreVertical, "More") { menuFor = p }
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
        .contentShape(Rectangle())
        .onTapGesture { menuFor = p }
        .accessibilityElement(children: .combine)
        .accessibilityLabel([p.tag, line].compactMap { $0 }.joined(separator: ", "))
    }

    private func rowAction(_ icon: ClIcon, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ClIconView(icon: icon, size: 16, color: Cl.Colors.muted).frame(width: 38, height: 38).background(Cl.Colors.surface, in: Circle())
        }
        .buttonStyle(.plain).accessibilityLabel(label)
    }

    private func requestRow<A: View>(_ p: PersonFfi, _ sub: String, _ exp: String?, blockedMark: Bool = false, @ViewBuilder actions: () -> A) -> some View {
        HStack(spacing: 12) {
            avatar(p, status: false, blockedMark: blockedMark)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 4) {
                    ClText(p.username, nameRole, lines: 1)
                    if p.tag != p.username { ClText("#" + (p.tag.split(separator: "#").last.map(String.init) ?? ""), subRole, tone: .tertiary) }
                }
                ClText(sub, subRole, tone: .tertiary, lines: 1)
                if let exp {
                    HStack(spacing: 3) {
                        ClIconView(icon: .clock, size: 11, color: Cl.Colors.glow)
                        ClText(exp, Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 11, lineHeight: 14, tracking: 0), tone: .warm)
                    }
                    .padding(.top, 2)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) { actions() }
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
    }
}

/// Desktop AddFriendModal: "Their tag", Username#1234, desktop's errors, success then close.
private struct AddFriendSheet: View {
    let onDone: () -> Void
    @State private var tag = ""
    @State private var sending = false
    @State private var error: String?
    @State private var success: String?

    var body: some View {
        // ios-verify-fixes (b): the buttons are the pinned footer of the hug sheet, so in landscape with the keyboard up the
        // field AND Send request both stay on screen (the footer rides on the keyboard).
        ClHugSheetScaffold {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 10) {
                    ClIconView(icon: success != nil ? .success : .addFriend, size: 19, color: success != nil ? Cl.Colors.ok : Cl.Colors.lume)
                    VStack(alignment: .leading, spacing: 0) {
                        ClText("Add a friend", Cl.Roles.modalTitle)
                        ClText("Send a request using their full tag.", Cl.Roles.bodySm, tone: .secondary)
                    }
                }
                ClInput(text: $tag, label: "Their tag", placeholder: "Username#1234", note: "Looks like Username#1234", enabled: !sending && success == nil)
                    .onChange(of: tag) { _ in error = nil }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                if let success { ClText(success, Cl.Roles.bodySm, tone: .ok) }
            }
            .padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 12)
        } footer: {
            HStack {
                HStack(spacing: 5) {
                    ClIconView(icon: .bell, size: 13, color: Cl.Colors.faint)
                    ClText("They’ll be notified", Cl.Roles.caption, tone: .tertiary)
                }
                Spacer()
                ClButton("Cancel", variant: .ghost, size: .sm, enabled: !sending, action: onDone)
                ClButton("Send request", size: .sm, enabled: !sending && !tag.trimmingCharacters(in: .whitespaces).isEmpty && success == nil, loading: sending) { send() }
            }
            .padding(.horizontal, 20).padding(.bottom, 20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }

    @State private var selfTries = 0
    private func send() {
        let input = tag.trimmingCharacters(in: .whitespaces)
        Task {
            // Your own tag is never sent (desktop AddFriendModal): the error slot says so, and the full-screen moment is the joke.
            if let r = input.range(of: "#"), let disc = Int(input[r.upperBound...]), let me = try? await Core.shared.engine.profile(userId: Core.shared.me ?? ""),
               me.username == String(input[..<r.lowerBound]), me.discriminator.map({ Int($0) }) == disc {
                let lines = eggPool(name: "self_friend")
                error = lines.isEmpty ? "That’s your own tag. Request not sent." : lines[selfTries % lines.count]; selfTries += 1
                Moments.shared.request("self-friend")
                return
            }
            sending = true; error = nil
            do {
                try await Core.shared.engine.sendFriendRequest(tag: input)
                success = "Friend request sent to \(input)!"; tag = ""
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                onDone()
            } catch { self.error = errorText(error) }
            sending = false
        }
    }
}


/// Desktop `ProfileBadgeRow size="sm"` on a Friends row: the admin / egg-hunter badges as small icon-only medallions (label = accessibility).
struct FriendBadgeRow: View {
    let badges: [FriendBadgeFfi]
    var body: some View {
        if !badges.isEmpty {
            HStack(spacing: 3) {
                ForEach(badges, id: \.id) { b in
                    let c = badgeColor(b.color)
                    Image(systemName: sfIcon[b.icon] ?? "seal.fill").font(.system(size: 9, weight: .semibold)).foregroundStyle(c)
                        .frame(width: 16, height: 16).background(c.opacity(0.16), in: Circle()).overlay(Circle().stroke(c.opacity(0.35), lineWidth: 1))
                        .accessibilityLabel("Badge: \(b.label)")
                }
            }
        }
    }
}
