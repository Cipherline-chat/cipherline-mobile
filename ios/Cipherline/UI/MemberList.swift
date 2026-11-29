import SwiftUI
import UIKit

// The real member list (desktop ServerContextPanel): ONLINE members grouped by their highest
// hoisted role, then "Online — N", then a flat "Offline — N"; presence dots, a phone mark, the
// game, an owner crown and role-coloured names. A private channel lists only its viewers
// (`GET channels/:cid/viewers`). Tap a member for the sheet (profile, roles, nickname, kick, ban).

func srvPresence(_ s: String) -> ClPresence {
    clPresenceOf(s)
}

func srvLocalDate(_ iso: String, time: Bool = false) -> String {
    let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    let g = ISO8601DateFormatter()
    guard let d = f.date(from: iso) ?? g.date(from: iso) else { return iso }
    let o = DateFormatter(); o.dateStyle = time ? .none : .medium; o.timeStyle = time ? .short : .none
    return o.string(from: d)
}
func srvLocalDateTime(_ iso: String) -> String {
    let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    let g = ISO8601DateFormatter()
    guard let d = f.date(from: iso) ?? g.date(from: iso) else { return iso }
    let o = DateFormatter(); o.dateStyle = .medium; o.timeStyle = .short
    return o.string(from: d)
}

/// One row of the flattened roster (ui-4, twin of Android `RosterRow`): a group header or a member with its slab position.
enum RosterRow: Identifiable {
    case header(key: String, title: String, first: Bool)
    case member(SrvMemberFfi, slab: SlabPos?)
    enum SlabPos { case single, first, middle, last }
    var id: String { switch self { case .header(let k, _, _): return "g:" + k; case .member(let m, _): return "m:" + m.userId } }
    static func flatten(_ groups: [SrvMemberGroupFfi]) -> [RosterRow] {
        var out: [RosterRow] = []
        for (gi, g) in groups.enumerated() {
            out.append(.header(key: g.key, title: g.title, first: gi == 0))
            let slab = g.key.hasPrefix("role:"), n = g.members.count
            for (i, m) in g.members.enumerated() {
                out.append(.member(m, slab: !slab ? nil : n <= 1 ? .single : i == 0 ? .first : i == n - 1 ? .last : .middle))
            }
        }
        return out
    }
}

/// A roster row's clip: a slab's outer corners rounded 8 (desktop getGroupRowRoundingClass); flat rows fully rounded.
/// iOS 16-safe (UnevenRoundedRectangle is 17+).
struct SlabShape: Shape {
    let slab: RosterRow.SlabPos?
    func path(in r: CGRect) -> Path {
        var c: UIRectCorner = []
        switch slab {
        case nil, .some(.single): c = .allCorners
        case .some(.first): c = [.topLeft, .topRight]
        case .some(.last): c = [.bottomLeft, .bottomRight]
        case .some(.middle): c = []
        }
        return Path(UIBezierPath(roundedRect: r, byRoundingCorners: c, cornerRadii: CGSize(width: 8, height: 8)).cgPath)
    }
}

/// The grouped list. `channelId` narrows it to a restricted channel's viewers.
/// ui-4 (owner 2026-11-17: "only a few members loaded and then as you scroll it loads more"): the roster is read,
/// grouped and FLATTENED off the main thread; the view renders a window of it — the first 30 rows, then 40 more each
/// time the footer scrolls into view. Group headers keep the core's full counts; search asks the core over everyone.
struct MemberListPanel: View {
    let serverId: String
    var channelId: String? = nil
    var query = ""
    @ObservedObject private var core = Core.shared
    @State private var version = 0
    @State private var loaded = false
    @State private var sheetFor: String?
    @State private var rows: [RosterRow] = []
    @State private var loading = true
    @State private var shown = 30
    @State private var lastQuery: String?
    @State private var accessState: ServerAccessFfi?

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            if loading || (rows.isEmpty && !loaded) { ClText("Loading…", Cl.Roles.caption, tone: .tertiary) }
            else if rows.isEmpty { ClText("No members found", Cl.Roles.caption, tone: .tertiary) }
            ForEach(rows.prefix(shown)) { row in ClTracked {
                switch row {
                case .header(_, let title, let first):
                    ClText(title, memberGroupHeaderRole, tone: .tertiary, lines: 2, uppercase: true)
                        .padding(.horizontal, 4).padding(.bottom, 6).padding(.top, first ? 0 : 12)
                        .accessibilityAddTraits(.isHeader)
                case .member(let m, let slab):
                    // Role groups (rail-banner lane #4): a hoisted role's rows sit on one darker slab, outer corners 8.
                    SrvMemberRow(serverId: serverId, m: m) { sheetFor = m.userId }
                        .background(slab == nil ? Color.clear : ClTheme.palette.isLight ? (ClTheme.palette.highContrast ? Cl.Colors.raise : Cl.Colors.surface) : Color.black.opacity(0.30))   // item 4 (owner: "this dark border around them, too dark, make it just the cream color"): light themes take the cream panel colour (HC light: its raise, so the group still shows on white)
                        .clipShape(SlabShape(slab: slab))
                        .padding(.bottom, slab == nil ? 2 : 0)
                }
            }}
            if rows.count > shown {
                HStack(spacing: 8) { ProgressView().controlSize(.small); ClText("Loading more", Cl.Roles.caption, tone: .tertiary) }
                    .frame(maxWidth: .infinity).padding(.vertical, 10)
                    .onAppear { shown += 40 }
            }
        }
        .task(id: "\(serverId)/\(channelId ?? "")/\(query)/\(version)") {
            let engine = core.engine
            let (r, isLoading, a) = await Task.detached { () -> ([RosterRow], Bool, ServerAccessFfi) in
                let l = engine.srvMemberList(serverId: serverId, channelId: channelId, query: query)
                return (RosterRow.flatten(l.groups), l.loading, engine.srvAccess(serverId: serverId))
            }.value
            if lastQuery != query { shown = 30; lastQuery = query }
            rows = r; loading = isLoading; accessState = a
        }
        .task(id: "\(serverId)/\(channelId ?? "")") {
            try? await core.engine.srvMembersRefresh(serverId: serverId, channelId: channelId)
            _ = try? await core.engine.srvAccessRefresh(serverId: serverId)
            loaded = true; version += 1
        }
        .onReceive(core.events) { e in
            switch e {
            case .friendsChanged, .serversChanged: version += 1
            case .ownDataChanged(let slot) where slot == "server_members": version += 1
            default: break
            }
        }
        .sheet(item: Binding(get: { sheetFor.flatMap { id in rows.lazy.compactMap { r -> SrvMemberFfi? in if case .member(let m, _) = r, m.userId == id { return m }; return nil }.first }.map { SrvSheetItem(id: $0.userId, member: $0) } }, set: { if $0 == nil { sheetFor = nil } })) { item in ClPopupHost {
            // smooth-ios: read when the sheet opens, not in the panel's body. They were two synchronous core reads (`servers()` is every
            // server) on the main thread on EVERY body of the member list, the first one included: built in the channel-info swipe-in's
            // first frame and in the members page's push frame.
            let access = accessState ?? core.engine.srvAccess(serverId: serverId)
            let serverName = core.engine.servers()?.first { $0.serverId == serverId }?.name ?? "this server"
            MemberSheet(serverId: serverId, serverName: serverName, m: item.member, access: access, tab: false).clFitSheet()   // content-sized (Android wraps)
        } }
    }
}

struct SrvSheetItem: Identifiable { let id: String; let member: SrvMemberFfi }

/// Desktop's member-group header: 10 px JetBrains Mono semibold, tracking-widest (0.1 em).
let memberGroupHeaderRole = Cl.TypeRole(postScriptName: "JetBrainsMono-SemiBold", size: 10.5, lineHeight: 15, tracking: 1.05)

struct SrvMemberRow: View {
    let serverId: String
    let m: SrvMemberFfi
    let onTap: () -> Void
    var body: some View {
        let offline = m.status == "offline"
        Button(action: onTap) {
            HStack(spacing: 10) {
                // Desktop: offline = the avatar at 35 % and the name at white/30, whatever the role colour.
                // The ring and the dot's backing disc are the page under the row (desktop ServerContextPanel `--status-backing`).
                ClAvatar(id: m.userId, name: m.username, size: 32, status: srvPresence(m.status), surface: Cl.Colors.abyss, onMobile: m.onMobile).opacity(offline ? 0.35 : 1)
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 5) {
                        // Gradient role colours on the NAME only (desktop: offline rows stay the dimmed solid).
                        RoleNameText(text: m.displayName, solid: offline ? Cl.Colors.bright.opacity(ClTheme.palette.isLight ? 0.45 : 0.30) : ClTheme.nameColor(m.color),
                                     primary: offline ? nil : m.color, secondary: offline ? nil : m.secondaryColor)
                        // Desktop member row: the icon of their highest role that has one, right after the name (dimmed with the row when offline).
                        if let icon = m.icon { RoleIconBadge(serverId: serverId, icon: icon, size: m.game != nil ? 14 : 16).opacity(offline ? 0.4 : 1) }
                        if m.isOwner { ClIconView(icon: .crown, size: 12, color: Cl.Colors.glow).accessibilityLabel("Server Owner") }
                        if m.isMe { ClText("(you)", Cl.Roles.caption, tone: .tertiary) }
                    }
                    if let g = m.game {
                        HStack(spacing: 4) { ControllerGlyph(size: 12, color: Cl.Colors.faint); ClText("Playing \(g)", Cl.Roles.caption, tone: .tertiary, lines: 1) }
                    } else if m.status != "offline", let h = FriendActivityStore.shared.get(m.userId) {
                        HStack(spacing: 4) { ActivitySourceIcon(kind: h.kind, source: h.source, size: 11, tint: Cl.Colors.faint); ClText(h.line, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                    }
                    if m.isMuted { ClText("Timed out", Cl.Roles.caption, tone: .warm) }
                }
                Spacer(minLength: 0)
            }.padding(.horizontal, 8).padding(.vertical, 6).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }
}

/// Full-screen member list (server menu → Members).
struct ServerMembersScreen: View {
    let serverId: String
    let serverName: String
    let onBack: () -> Void
    @State private var query = ""
    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Members", subtitle: serverName, onBack: onBack) { EmptyView() }
            ScrollView {
                // Lazy: only the rows on screen exist.
                LazyVStack(alignment: .leading, spacing: 12) {
                    ClInput(text: $query, placeholder: "Search members")
                    MemberListPanel(serverId: serverId, query: query)
                }.padding(16)
            }
        }.background(Cl.Colors.abyss.ignoresSafeArea())
    }
}

/// A titled card sheet with a content area (the dialogs below).
struct SrvSheet<Content: View>: View {
    let title: String
    var subtitle: String? = nil
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText(title, Cl.Roles.modalTitle)
            if let subtitle { ClText(subtitle, Cl.Roles.bodySm, tone: .secondary) }
            content()
            Spacer(minLength: 0)
        }.padding(Cl.Spacing.modalCard).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.deep.ignoresSafeArea())
    }
}

struct SrvChoiceChip: View {
    let label: String
    let selected: Bool
    /// A role's own icon, drawn before the label (desktop profile role pill); decorative: the label is right there.
    var leading: AnyView? = nil
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) { leading; ClText(label, Cl.Roles.chip, tone: selected ? .accent : .secondary, uppercase: true) }
                .padding(.horizontal, 13).padding(.vertical, 5)
                .background(selected ? Cl.Colors.lume.opacity(0.14) : Color.clear, in: Capsule())
                .overlay(Capsule().stroke(selected ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1))
        }.buttonStyle(.plain)
    }
}

/// Wrapping row of views.
struct SrvFlow<Content: View>: View {
    var spacing: CGFloat = 6
    @ViewBuilder var content: () -> Content
    var body: some View { SrvFlowLayout(spacing: spacing) { content() } }
}
struct SrvFlowLayout: Layout {
    var spacing: CGFloat
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? 320
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0
        for v in subviews { let s = v.sizeThatFits(.unspecified); if x + s.width > w, x > 0 { x = 0; y += rowH + spacing; rowH = 0 }; x += s.width + spacing; rowH = max(rowH, s.height) }
        return CGSize(width: w, height: y + rowH)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, rowH: CGFloat = 0
        for v in subviews { let s = v.sizeThatFits(.unspecified); if x + s.width > bounds.maxX, x > bounds.minX { x = bounds.minX; y += rowH + spacing; rowH = 0 }; v.place(at: CGPoint(x: x, y: y), proposal: .unspecified); x += s.width + spacing; rowH = max(rowH, s.height) }
    }
}

/// The member's sheet: View Profile, role toggles (MANAGE_ROLES), Change Nickname (own:
/// CHANGE_NICKNAME, other: MANAGE_NICKNAMES), and — never on yourself or the owner — Mute (tab),
/// Kick, Ban with desktop's confirmation copy; owner-only Transfer ownership (tab).
struct MemberSheet: View {
    let serverId: String
    let serverName: String
    let m: SrvMemberFfi
    let access: ServerAccessFfi
    let tab: Bool
    @Environment(\.dismiss) private var dismiss
    @State private var mine: Set<String>
    @State private var error: String?
    @State private var confirm: String?
    @State private var nick: String?
    @State private var rolesOpen = false
    @State private var muting = false
    @State private var minutes = "10"
    @State private var transferring = false
    @State private var password = ""
    @State private var prof: UserProfileFfi?
    @State private var reporting = false
    @State private var blockAsk = false
    @State private var note: String?
    @State private var inviteOpen = false
    @State private var badges: [[String: Any]] = []

    init(serverId: String, serverName: String, m: SrvMemberFfi, access: ServerAccessFfi, tab: Bool) {
        self.serverId = serverId; self.serverName = serverName; self.m = m; self.access = access; self.tab = tab
        _mine = State(initialValue: Set(m.roleIds))
    }

    private func reloadProf() async {
        // ui-4: paint from the cached / stored card at once, then ONE request for the profile and its badges.
        if prof == nil, let c = ProfileCache.shared.peek(m.userId) { prof = c.profile; badges = (c.extra?["badges"] as? [[String: Any]]) ?? badges }
        if let e = await ProfileCache.shared.fetch(m.userId) { prof = e.profile; badges = (e.extra?["badges"] as? [[String: Any]]) ?? [] }
    }

    private func run(_ block: @escaping () async throws -> Void, done: @escaping () -> Void = {}) {
        Task { do { try await block(); done() } catch { self.error = errorText(error) } }
    }

    private func memberTile(_ label: String, _ sf: String, _ go: @escaping () -> Void) -> some View {
        Button(action: go) {
            VStack(spacing: 4) { Image(systemName: sf).foregroundStyle(Cl.Colors.lume); ClText(label, Cl.Roles.caption, tone: .secondary, lines: 1) }
                .frame(maxWidth: .infinity, minHeight: 56).contentShape(Rectangle())
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        }.buttonStyle(.plain).accessibilityLabel(label)
    }

    /// Android MemberCard: server actions as half-width OUTLINED pills (no bright fills — member-card 1b);
    /// Kick / Ban are red-outlined.
    private func outlinePill(_ label: String, _ icon: ClIcon, danger: Bool = false, on: Bool = false, _ go: @escaping () -> Void) -> some View {
        let c = danger ? Cl.Colors.flash : on ? Cl.Colors.lume : Cl.Colors.text
        return Button(action: go) {
            HStack(spacing: 8) { ClIconView(icon: icon, size: 16, color: danger ? Cl.Colors.flash : on ? Cl.Colors.lume : Cl.Colors.muted); ClText(label, Cl.Roles.label, color: c, lines: 1) }
                .frame(maxWidth: .infinity, minHeight: 48).contentShape(Rectangle())
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(danger ? Cl.Colors.flash.opacity(0.55) : on ? Cl.Colors.lume.opacity(0.6) : Cl.Colors.border, lineWidth: 1))
        }.buttonStyle(.plain).accessibilityLabel(label)
    }

    var body: some View {
        let roles = Core.shared.engine.srvRoles(serverId: serverId)
        let canAct = !m.isMe && !m.isOwner
        let canNick = m.isMe ? access.canChangeOwnNickname : access.canManageNicknames
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                // member-card lane: the compact card — a mini profile (tap = full profile) with a ⋮ menu for the personal
                // items, one row of primary actions, then the server actions this viewer may use. iOS: written blind.
                let held = roles.filter { mine.contains($0.roleId) }
                ZStack(alignment: .topTrailing) {
                    MemberMiniProfile(serverId: serverId, m: m, p: prof, roles: held, badges: badges) { dismiss(); ProfileNav.shared.open(m.userId, serverId: serverId) }
                    Menu {
                        if !m.isMe, let p = prof {
                            if p.isFriend && !p.blocked { Button { inviteOpen.toggle() } label: { Label(inviteOpen ? "Hide servers" : "Invite to Server", systemImage: "server.rack") } }
                            if !p.blocked && !p.isFriend && !p.requestSent {
                                Button {
                                    let tag = p.username + (p.discriminator.map { "#" + String(format: "%04d", $0) } ?? "")
                                    Task { do { try await Core.shared.engine.sendFriendRequest(tag: tag); note = "Friend request sent."; await reloadProf() } catch { self.error = errorText(error) } }
                                } label: { Label("Add Friend", systemImage: "person.badge.plus") }
                            }
                        }
                        Button { UIPasteboard.general.string = m.userId; note = "User ID copied." } label: { Label("Copy User ID", systemImage: "doc.on.doc") }
                        if !m.isMe, let p = prof {
                            Divider()
                            if p.isFriend && !p.blocked {
                                Button(role: .destructive) { Task { do { try await Core.shared.engine.removeFriend(userId: m.userId); note = "Removed from your friends."; await reloadProf() } catch { self.error = errorText(error) } } } label: { Label("Remove Friend", systemImage: "person.badge.minus") }
                            }
                            Button(role: .destructive) { if p.blocked { Task { try? await Core.shared.engine.setBlocked(userId: m.userId, blocked: false); note = "Unblocked."; await reloadProf() } } else { blockAsk = true } } label: { Label(p.blocked ? "Unblock" : "Block", systemImage: "nosign") }
                            Button(role: .destructive) { reporting = true } label: { Label("Report User", systemImage: "flag") }
                        }
                    } label: { ProfileBarDisc(icon: .moreVertical) }.accessibilityLabel("More actions for \(m.displayName)").padding(4)
                }
                HStack(spacing: 8) {
                    if !m.isMe, let p = prof, p.isFriend && !p.blocked {
                        memberTile("Message", "bubble.left") { Task { do { let c = try await Core.shared.engine.openDm(userId: m.userId); Push.shared.openRequest = c.id; dismiss() } catch { self.error = errorText(error) } } }
                        memberTile("Call", "phone") { Task { do { let c = try await Core.shared.engine.openDm(userId: m.userId); dismiss(); CallManager.shared.start(conversationId: c.id, title: m.displayName, video: false) } catch { self.error = errorText(error) } } }
                    }
                    if !m.isMe, let p = prof, !p.blocked {
                        memberTile("High five", "hand.raised") { Task { do { _ = try await apiObj("POST", "/users/\(m.userId)/high-five"); note = "High five sent." } catch { self.error = errorText(error) } } }
                    }
                    // ui-3 #3: no Profile tile — tapping the mini profile above opens it.
                }
                if inviteOpen, let p = prof, p.isFriend && !p.blocked {
                    let mine = (Core.shared.engine.servers() ?? []).filter { Core.shared.engine.srvAccess(serverId: $0.serverId).canCreateInvite }
                    if mine.isEmpty { ClText("You can't invite people to any server.", Cl.Roles.caption, tone: .tertiary) }
                    SrvFlow {
                        ForEach(mine, id: \.serverId) { sv in
                            Button {
                                Task {
                                    do {
                                        let inv: InviteLinkFfi
                                        if let r = try await Core.shared.engine.reusableInvite(serverId: sv.serverId) { inv = r } else { inv = try await Core.shared.engine.createInviteWith(serverId: sv.serverId, expiresInSeconds: 604800, maxUses: nil) }
                                        _ = try await Core.shared.engine.sendInviteToFriend(friendUserId: m.userId, url: inv.url)
                                        note = "Invite to \(sv.name) sent."
                                    } catch { self.error = errorText(error) }
                                }
                            } label: { ClChip(label: sv.name) }.buttonStyle(.plain)
                        }
                    }
                }
                if let note { ClText(note, Cl.Roles.caption, tone: .ok) }
                if canNick || (access.canManageRoles && !roles.isEmpty) {
                    HStack(spacing: 8) {
                        if canNick { outlinePill("Nickname", .edit) { nick = m.nickname ?? "" } }
                        if access.canManageRoles && !roles.isEmpty { outlinePill("Roles", .shield) { rolesOpen = true } }
                    }
                }
                if canAct && access.canMute && tab {
                    ClButton(m.isMuted ? "End timeout" : "Mute", variant: .ghost, size: .sm, fullWidth: true, icon: .bellOff) {
                        if m.isMuted { run({ try await Core.shared.engine.srvMute(serverId: serverId, userId: m.userId, minutes: 0) }, done: { dismiss() }) } else { muting = true }
                    }
                }
                if canAct && (access.canKick || access.canBan) {
                    HStack(spacing: 8) {
                        if access.canKick { outlinePill("Kick", .removeFriend, danger: true) { confirm = "kick" } }
                        if access.canBan { outlinePill("Ban", .ban, danger: true) { confirm = "ban" } }
                    }
                }
                if tab && access.isOwner && canAct { ClButton("Transfer ownership", variant: .ghost, size: .sm, fullWidth: true, icon: .crown) { transferring = true } }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            }.padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        // ios-profile item 1: your own card loads too (theme, badges, banner — Android MemberCard loads it for everyone).
        .task(id: m.userId) { await reloadProf() }
        .alert("Block \(m.displayName)?", isPresented: $blockAsk) {
            Button("Block", role: .destructive) { Task { do { try await Core.shared.engine.setBlocked(userId: m.userId, blocked: true); note = "Blocked."; await reloadProf() } catch { self.error = errorText(error) } } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("They won't be able to message you or send you friend requests, and they're removed from your friends.") }
        .sheet(isPresented: $reporting) { ClPopupHost { ReportSheet(userId: m.userId, username: m.username) { reporting = false } } }
        // ui-3 #2: roles as a proper list (search + a checkbox per role); each tap applies at once like desktop,
        // the server enforces the hierarchy exactly as before.
        .sheet(isPresented: $rolesOpen) { ClPopupHost {
            RoleAssignSheet(who: m.displayName, roles: Core.shared.engine.srvRoles(serverId: serverId), held: mine, error: error, onToggle: { r, on in
                let prev = mine
                if on { mine.insert(r.roleId) } else { mine.remove(r.roleId) }
                Task { do { try await Core.shared.engine.srvSetRole(serverId: serverId, userId: m.userId, roleId: r.roleId, assigned: on) } catch { mine = prev; self.error = errorText(error) } }
            }) { rolesOpen = false }
        } }
        .sheet(isPresented: Binding(get: { confirm != nil }, set: { if !$0 { confirm = nil } })) { ClPopupHost {
            let kind = confirm ?? "kick"
            let c = srvMemberActionCopy(kind: kind, member: m.displayName, server: serverName)
            SrvSheet(title: c.title, subtitle: c.subtitle) {
                ForEach(c.consequences, id: \.self) { ClText("• \($0)", Cl.Roles.body, tone: .secondary) }
                ClText(c.hint, Cl.Roles.caption, tone: .tertiary)
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, size: .sm) { confirm = nil }
                    ClButton(c.verb, variant: .danger, size: .sm) {
                        confirm = nil
                        run({ if kind == "ban" { try await Core.shared.engine.srvBan(serverId: serverId, userId: m.userId); Moments.shared.request("first-ban") } else { try await Core.shared.engine.srvKick(serverId: serverId, userId: m.userId) } }, done: { dismiss() })
                    }
                }
            }.clHugSheet()
        } }
        .sheet(isPresented: Binding(get: { nick != nil }, set: { if !$0 { nick = nil } })) { ClPopupHost {
            SrvSheet(title: "Change Nickname", subtitle: "Shown instead of \(m.username) in this server. Up to 32 characters; empty clears it.") {
                ClInput(text: Binding(get: { nick ?? "" }, set: { nick = String($0.prefix(32)) }), placeholder: m.username)
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, size: .sm) { nick = nil }
                    ClButton("Save", size: .sm) { let v = nick ?? ""; nick = nil; run({ try await Core.shared.engine.srvSetNickname(serverId: serverId, userId: m.userId, nickname: v) }, done: { dismiss() }) }
                }
            }.clHugSheet()
        } }
        .sheet(isPresented: $muting) { ClPopupHost {
            SrvSheet(title: "Mute \(m.displayName)", subtitle: "They can't send messages or speak until the time is up (1–10080 minutes).") {
                ClInput(text: $minutes, label: "Minutes", keyboard: .numberPad)
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, size: .sm) { muting = false }
                    ClButton("Mute", size: .sm) { muting = false; let n = srvClampMuteMinutes(m: UInt32(minutes) ?? 10); run({ try await Core.shared.engine.srvMute(serverId: serverId, userId: m.userId, minutes: n) }, done: { dismiss() }) }
                }
            }.clHugSheet()
        } }
        .sheet(isPresented: $transferring) { ClPopupHost {
            SrvSheet(title: "Transfer ownership to \(m.username)?", subtitle: "You become a regular member of \(serverName). Only they can transfer it back. Enter your password to confirm.") {
                ClInput(text: $password, label: "Password", secure: true)
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, size: .sm) { transferring = false }
                    ClButton("Transfer ownership", size: .sm, enabled: !password.isEmpty) { transferring = false; let p = password; password = ""; run({ try await Core.shared.engine.srvTransferOwnership(serverId: serverId, newOwner: m.userId, password: p) }, done: { dismiss() }) }
                }
            }.clHugSheet()
        } }
    }
}

// MARK: Invite People

private let expiryOptions: [(String, Int64)] = [("30 min", 1800), ("1 hour", 3600), ("6 hours", 21600), ("12 hours", 43200), ("1 day", 86400), ("7 days", 604800), ("30 days", 2592000), ("Never", -1), ("Custom…", -2)]
private let usesOptions: [(String, Int64)] = [("1", 1), ("5", 5), ("10", 10), ("25", 25), ("50", 50), ("100", 100), ("∞", -1), ("Custom…", -2)]

func srvResolveExpiry(_ choice: Int64, _ custom: String, _ unit: String) -> Int64? {
    switch choice { case -1: return nil
    case -2: return srvExpirySeconds(value: Double(custom) ?? 0, unit: unit)
    default: return srvExpirySeconds(value: Double(choice) / 60.0, unit: "minutes") }
}
func srvResolveUses(_ choice: Int64, _ custom: String) -> Int64? {
    switch choice { case -1: return nil
    case -2: return srvClampUses(n: Int64(custom) ?? 1)
    default: return choice }
}

/// Desktop's two chip rows (Expire after / Max uses) with their custom fields.
struct InviteLimitPickers: View {
    @Binding var expiry: Int64
    @Binding var uses: Int64
    @Binding var customExpiry: String
    @Binding var customUnit: String
    @Binding var customUses: String
    var body: some View {
        ClText("Expire after", Cl.Roles.caption, tone: .secondary)
        SrvFlow { ForEach(expiryOptions, id: \.1) { o in SrvChoiceChip(label: o.0, selected: expiry == o.1) { expiry = o.1 } } }
        if expiry == -2 {
            HStack(spacing: 8) {
                ClInput(text: $customExpiry, label: "Custom expiry", helper: "Between 1 minute and 30 days.", keyboard: .decimalPad)
                ForEach(["minutes", "hours", "days"], id: \.self) { u in SrvChoiceChip(label: u, selected: customUnit == u) { customUnit = u } }
            }
        }
        ClText("Max uses", Cl.Roles.caption, tone: .secondary)
        SrvFlow { ForEach(usesOptions, id: \.1) { o in SrvChoiceChip(label: o.0, selected: uses == o.1) { uses = o.1 } } }
        if uses == -2 { ClInput(text: $customUses, label: "Custom uses", helper: "Between 1 and 1000 uses.", keyboard: .numberPad) }
    }
}

/// Desktop ServerInviteModal: a working link is already there (newest usable invite, or a new
/// 7-day one), Copy, "Edit link settings" (the link remakes itself after a pause and the
/// superseded one is revoked unless shared), and recent friends / search with Invite (DMs it).
struct MemberInvitePeopleSheet: View {
    let serverId: String
    let serverName: String
    @State private var invite: SrvInviteFfi?
    @State private var ownCode: String?
    @State private var shared = false
    @State private var error: String?
    @State private var working = true
    @State private var copied = false
    @State private var showOptions = false
    @State private var expiry: Int64 = 604800
    @State private var uses: Int64 = -1
    @State private var customExpiry = "1"
    @State private var customUnit = "days"
    @State private var customUses = "10"
    @State private var appliedKey: String?
    @State private var query = ""
    @State private var sent: [String: String] = [:]
    @State private var sendingTo: String?

    private var key: String { "\(srvResolveExpiry(expiry, customExpiry, customUnit).map(String.init) ?? "never")|\(srvResolveUses(uses, customUses).map(String.init) ?? "unlimited")" }

    var body: some View {
        let ready = invite != nil && !working && appliedKey == key
        let friends = Core.shared.engine.srvInviteFriends(serverId: serverId, query: query)
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                ClText("Invite People", Cl.Roles.modalTitle)
                ClText("to \(serverName)", Cl.Roles.caption, tone: .tertiary)
                VStack(alignment: .leading, spacing: 4) {
                    ClText("Invite link", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                    ClText(working ? (invite == nil ? "Creating a link…" : "Updating link…") : !ready ? "Link out of date" : (invite?.link ?? "No link available"), Cl.Roles.body, tone: ready ? .accent : .tertiary)
                    if ready, let s = invite?.summary, !s.isEmpty { ClText(s, Cl.Roles.caption, tone: .tertiary) }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(12)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12)).overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                ClButton(showOptions ? "Hide link settings" : "Edit link settings", variant: .link, size: .sm) { showOptions.toggle() }
                if showOptions {
                    InviteLimitPickers(expiry: $expiry, uses: $uses, customExpiry: $customExpiry, customUnit: $customUnit, customUses: $customUses)
                    ClText("Changes update the link automatically.", Cl.Roles.caption, tone: .tertiary)
                }
                ClButton(copied ? "Copied!" : "Copy link", variant: copied ? .ok : .primary, enabled: ready, fullWidth: true, icon: copied ? .check : .copy) {
                    if let l = invite?.link { UIPasteboard.general.string = l; copied = true; shared = true }
                }
                ClText("Friends", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.top, 8)
                ClInput(text: $query, placeholder: "Search friends by name")
                if friends.isEmpty { ClText(query.trimmingCharacters(in: .whitespaces).isEmpty ? "Friends you chat with or add show up here." : "No friends match “\(query.trimmingCharacters(in: .whitespaces))”.", Cl.Roles.caption, tone: .tertiary) }
                ForEach(friends, id: \.userId) { f in
                    HStack(spacing: 10) {
                        ClAvatar(id: f.userId, name: f.name, size: 32)
                        VStack(alignment: .leading, spacing: 0) {
                            ClText(f.name + (f.tag.isEmpty ? "" : " \(f.tag)"), Cl.Roles.rowTitle, lines: 1)
                            if f.inServer { ClText("Already in this server", Cl.Roles.caption, tone: .tertiary) } else if !f.sub.isEmpty { ClText(f.sub, Cl.Roles.caption, tone: .tertiary) }
                        }
                        Spacer(minLength: 0)
                        if f.inServer {
                        } else if ready, sent[f.userId] == invite?.code {
                            ClText("Sent ✓", Cl.Roles.caption, tone: .ok)
                        } else {
                            ClButton("Invite", variant: .ghost, size: .sm, enabled: ready && sendingTo == nil, loading: sendingTo == f.userId, icon: .send) {
                                guard let code = invite?.code else { return }
                                if ownCode == code { shared = true }
                                sendingTo = f.userId
                                Task {
                                    do { try await Core.shared.engine.srvInviteSend(userId: f.userId, code: code); sent[f.userId] = code } catch { self.error = errorText(error) }
                                    sendingTo = nil
                                }
                            }
                        }
                    }.padding(.vertical, 4)
                }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            }.padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task {
            try? await Core.shared.engine.srvMembersRefresh(serverId: serverId, channelId: nil)
            do { invite = try await Core.shared.engine.srvInviteOpen(serverId: serverId); appliedKey = key } catch { self.error = errorText(error) }
            working = false
        }
        .task(id: "\(key)|\(working)") {
            if working || appliedKey == nil || key == appliedKey { return }
            try? await Task.sleep(nanoseconds: 700_000_000)
            if Task.isCancelled { return }
            working = true; error = nil
            do {
                let made = try await Core.shared.engine.srvInviteCreate(serverId: serverId, expiresInSeconds: srvResolveExpiry(expiry, customExpiry, customUnit), maxUses: srvResolveUses(uses, customUses))
                let prev = ownCode, prevShared = shared
                ownCode = made.code; shared = false; invite = made; copied = false; appliedKey = key
                if let p = prev, !prevShared, p != made.code { Task { try? await Core.shared.engine.srvInviteRevoke(serverId: serverId, code: p) } }
            } catch { self.error = errorText(error) }
            working = false
        }
    }
}


/// member-card lane: the member card's mini profile — their theme (core profile_theme), banner strip, avatar
/// with presence, name (role colour) + #tag, Pro / level badges, custom status, roles on one line (+N). iOS: written blind.
struct MemberMiniProfile: View {
    let serverId: String
    let m: SrvMemberFfi
    let p: UserProfileFfi?
    let roles: [SrvRoleFfi]
    var badges: [[String: Any]] = []
    let onOpen: () -> Void
    /// The member card's profile preview is a dark island like desktop's popout (`.ppo`, spec §4): a profile theme's gradient
    /// is designed on navy, so the themed text it used to carry was unreadable on it in Light.
    var body: some View { card.clIsland() }
    @ViewBuilder private var card: some View {
        let look = ProfileLook(primary: p?.themePrimary, accent: p?.themeAccent)
        Button(action: onOpen) {
            VStack(alignment: .leading, spacing: 0) {
                // ios-profile item 1: their banner picture (static or animated) — the card only ever painted the theme strip, so the
                // preview never showed the banner the full profile did. Placeholder: the same theme strip while it loads / when none.
                ProfileBannerArt(bannerId: p?.bannerId, themePrimary: p?.themePrimary, themeAccent: p?.themeAccent).frame(height: 52)
                ClAvatar(id: m.userId, name: m.username, size: 58, status: srvPresence(m.status), surface: look?.ring ?? ClDark.Colors.surface, onMobile: m.onMobile)
                    .environment(\.presenceStyle, .ringed)   // avatar-rings: the member card keeps its rings (decoration, ringed dot)
                    .padding(3).background(look?.ring ?? ClDark.Colors.surface, in: Circle()).padding(.leading, 12).padding(.top, -26)
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        ClText(m.displayName, Cl.Roles.title, color: Color(hex: m.color ?? ""), lines: 1)
                        if let d = m.discriminator { ClText("#" + String(format: "%04d", d), Cl.Roles.monoSm, tone: .tertiary) }
                        if m.isOwner { Image(systemName: "crown.fill").foregroundStyle(ClDark.Colors.glow).font(.system(size: 12)) }
                    }
                    if m.nickname != nil { ClText(m.username, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                    // ui-3 #1: small badge icons only; a tap says what each one is.
                    if let p { BadgeMedallionRow(level: p.level.map { Int($0) }, isPro: p.isPro, proSince: p.proSince, rich: badges, size: 22, hit: 36).padding(.leading, -7) }
                    if let p, p.customStatusText != nil || p.customStatusEmoji != nil {
                        StatusLine(emoji: p.customStatusEmoji, text: p.customStatusText, fallback: nil, size: 16) { ClText($0, Cl.Roles.bodySm, tone: .secondary, lines: 1) }
                    }
                    if !roles.isEmpty {
                        ViewThatFits(in: .horizontal) {
                            ForEach((0...roles.count).reversed(), id: \.self) { n in
                                HStack(spacing: 6) {
                                    ForEach(roles.prefix(n), id: \.roleId) { r in HStack(spacing: 5) { Circle().fill(roleSwatch(Color(hex: r.color ?? ""), r.secondaryColor, fallback: ClDark.Colors.faint)).frame(width: 8, height: 8); if let ic = r.icon { RoleIconBadge(serverId: serverId, icon: ic, size: 13, decorative: true) }; ClText(r.name, Cl.Roles.caption, tone: .secondary, lines: 1) }.padding(.horizontal, 10).padding(.vertical, 5).background(Color.white.opacity(0.08), in: Capsule()) }
                                    if n < roles.count { ClText("+\(roles.count - n)", Cl.Roles.caption, tone: .secondary).padding(.horizontal, 8).padding(.vertical, 3).background(Color.white.opacity(0.08), in: Capsule()) }
                                }
                            }
                        }
                    }
                }.padding(.horizontal, 12).padding(.top, 6).padding(.bottom, 12)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background { if let l = look { ProfileGradient(top: l.from, bottom: l.to) } else { ClDark.Colors.surface } }
            .clipShape(RoundedRectangle(cornerRadius: 16))
            .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(look.map { AnyShapeStyle(LinearGradient(colors: [$0.primary, $0.accent], startPoint: .topLeading, endPoint: .bottomTrailing)) } ?? AnyShapeStyle(ClDark.Colors.border), lineWidth: look != nil ? 2 : 1))
        }.buttonStyle(.plain).accessibilityLabel("\(m.displayName). Open profile")
    }
}


/// ui-3 #2: assign / remove a member's roles — every role except @everyone, highest first, a colour dot +
/// name + checkbox each, with a search field once there are more than six. WRITTEN BLIND (not compiled).
struct RoleAssignSheet: View {
    let who: String
    let roles: [SrvRoleFfi]
    let held: Set<String>
    let error: String?
    let onToggle: (SrvRoleFfi, Bool) -> Void
    let onDone: () -> Void
    @State private var query = ""
    var body: some View {
        let sorted = roles.sorted { $0.position > $1.position }
        // Role search: one rule app-wide (RoleSearchRule / desktop ROLE_SEARCH_THRESHOLD); assigned roles stay listed.
        let shown = RoleSearchRule.filter(sorted, query, name: { $0.name }, keep: { held.contains($0.roleId) })
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    ClText("Roles", Cl.Roles.modalTitle)
                    ClText("\(roles.filter { held.contains($0.roleId) }.count) of \(roles.count) · \(who)", Cl.Roles.caption, tone: .tertiary, lines: 1)
                }
                Spacer()
                ClButton("Done", variant: .ghost, size: .sm) { onDone() }
            }
            if RoleSearchRule.show(roles.count) { RoleSearchField(count: roles.count, query: $query) }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            if shown.isEmpty { NoRolesMatch(query: query) }
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(shown, id: \.roleId) { r in ClTracked {
                        let on = held.contains(r.roleId)
                        Button { onToggle(r, !on) } label: {
                            HStack(spacing: 12) {
                                Circle().fill(Color(hex: r.color ?? "") ?? Cl.Colors.muted).frame(width: 12, height: 12)
                                ClText(r.name, Cl.Roles.rowTitle, color: Color(hex: r.color ?? ""), lines: 1)
                                Spacer()
                                ClCheckbox(checked: Binding(get: { on }, set: { onToggle(r, $0) }))
                            }.frame(minHeight: 52).padding(.horizontal, 8).contentShape(Rectangle())
                        }.buttonStyle(.plain)
                        .accessibilityLabel(r.name + (on ? ", assigned" : "")).accessibilityAddTraits(on ? .isSelected : [])
                    }}
                }
            }
        }
        .padding(16)
        .presentationDetents([.medium, .large])
    }
}


/// ui-3 #12 (twin of android MemberCardNav): a person held anywhere in a server opens the SAME member card as the
/// member list; the message sheet's "Roles" opens the role list directly. Gated like the card (MANAGE_ROLES and
/// at least one role); the server enforces the hierarchy. WRITTEN BLIND (not compiled).
final class MemberCardNav: ObservableObject {
    static let shared = MemberCardNav()
    struct Req: Identifiable { let id = UUID(); let serverId: String; let userId: String; let rolesOnly: Bool }
    @Published var req: Req?
    func card(serverId: String, userId: String) { req = Req(serverId: serverId, userId: userId, rolesOnly: false) }
    func roles(serverId: String, userId: String) { req = Req(serverId: serverId, userId: userId, rolesOnly: true) }
    static func canManageRoles(_ serverId: String) -> Bool {
        Core.shared.engine.srvAccess(serverId: serverId).canManageRoles && !Core.shared.engine.srvRoles(serverId: serverId).isEmpty
    }
}

struct MemberCardNavHost: ViewModifier {
    @ObservedObject private var nav = MemberCardNav.shared
    func body(content: Content) -> some View {
        content.sheet(item: $nav.req) { q in ClPopupHost { MemberForView(req: q) { nav.req = nil } } }
    }
}

private struct MemberForView: View {
    let req: MemberCardNav.Req
    let onDone: () -> Void
    @State private var member: SrvMemberFfi?
    @State private var mine: Set<String> = []
    @State private var error: String?
    private func find() -> SrvMemberFfi? {
        Core.shared.engine.srvMemberList(serverId: req.serverId, channelId: nil, query: "").groups.flatMap { $0.members }.first { $0.userId == req.userId }
    }
    var body: some View {
        Group {
            if let m = member {
                let access = Core.shared.engine.srvAccess(serverId: req.serverId)
                if req.rolesOnly {
                    RoleAssignSheet(who: m.displayName, roles: Core.shared.engine.srvRoles(serverId: req.serverId), held: mine, error: error, onToggle: { r, on in
                        let prev = mine
                        if on { mine.insert(r.roleId) } else { mine.remove(r.roleId) }
                        Task { do { try await Core.shared.engine.srvSetRole(serverId: req.serverId, userId: m.userId, roleId: r.roleId, assigned: on) } catch { mine = prev; self.error = errorText(error) } }
                    }, onDone: onDone)
                } else {
                    let name = Core.shared.engine.servers()?.first { $0.serverId == req.serverId }?.name ?? ""
                    MemberSheet(serverId: req.serverId, serverName: name, m: m, access: access, tab: false).clFitSheet()
                }
            } else {
                ProgressView().padding(40)
            }
        }
        .task {
            if let m = find() { member = m; mine = Set(m.roleIds); return }
            try? await Core.shared.engine.srvMembersRefresh(serverId: req.serverId, channelId: nil)
            if let m = find() { member = m; mine = Set(m.roleIds) } else { onDone() }
        }
    }
}
