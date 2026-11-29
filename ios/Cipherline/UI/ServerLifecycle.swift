import SwiftUI

// Server lifecycle UI (docs/handoff/srv-lifecycle.md): server icons, Create Server, Leave, Invite
// people (limits + friends), Server Options (Notifications · Identity · Storage + owner Danger
// zone), rail folders, the storage banner. Core: `cl-sync/src/server_life.rs`. Mirrors Android's
// `ServerLifecycle.kt`.

/// Decoded server icons, keyed by attachment id (a new upload is a new id).
@MainActor
final class ServerImages {
    static let shared = ServerImages()
    // Bounded by decoded bytes (a 1024 px banner is ~4 MB): it had no limit and relied on the system purging it under memory pressure.
    private let cache: NSCache<NSString, UIImage> = { let c = NSCache<NSString, UIImage>(); c.totalCostLimit = DeviceClass.cacheBytes(32 * 1024 * 1024); return c }()
    func cached(_ att: String?) -> UIImage? { att.flatMap { cache.object(forKey: $0 as NSString) } }
    /// The decode sizes of a server banner (MastheadBannerView's `maxPx`) and of an icon's still.
    static let bannerPx: CGFloat = 1024
    static let iconPx: CGFloat = 256
    func load(serverId: String, att: String, inline: (String, String, String)? = nil, banner: Bool = false) async -> UIImage? {
        if let c = cache.object(forKey: att as NSString), !AnimatedMedia.needsBytes(att) { return c }
        // perf-c: a STILL icon / banner is kept on disk as a small encrypted thumbnail (core media_thumb.rs): no full decrypt + decode on the next launch.
        // Animated pictures never get one (they need their bytes to play), so they keep the full path below.
        let thumbPx = UInt32(banner ? Self.bannerPx : Self.iconPx)
        if inline == nil, !AnimatedMedia.needsBytes(att),
           let t = await Task.detached(priority: .userInitiated, operation: { () -> UIImage? in
               Core.shared.engine.serverThumbGet(serverId: serverId, banner: banner, maxPx: thumbPx).flatMap { ImageGuard.image($0, maxSide: Int(thumbPx)) }
           }).value {
            cache.setObject(t, forKey: att as NSString, cost: Int(t.size.width * t.scale * t.size.height * t.scale * 4))
            return t
        }
        let data: Data?
        if let i = inline { data = await Core.shared.engine.inlineImage(attachmentId: i.0, keyB64: i.1, nonceB64: i.2) }
        else { data = await Core.shared.engine.serverImage(serverId: serverId, banner: banner) }
        guard let d = data, var img = ImageGuard.image(d) else { return cached(att) }
        // An animated picture (GIF / animated WebP / APNG) keeps its bytes for ClAnimatedPicture.
        let animatedKept = AnimatedMedia.offer(att, d, pin: banner)
        if animatedKept, let a = await AnimatedMedia.animation(att, maxPx: banner ? Self.bannerPx : Self.iconPx, priority: banner) {
            // ios-chrome-2 item 2: its still is frame 0 of the SAME decode the animation plays (the core's compositing decoder), not
            // ImageIO's own first frame: the owner's banner was yellow whenever it stood still (after every return to the rail) and
            // right while it played. For a banner this also leaves the decoded frames cached, so it moves the moment it is shown.
            if let p = a.poster { img = p }
            #if DEBUG
            AnimatedMedia.devDump(att, d, imageIO: ImageGuard.image(d), core: a)
            #endif
        }
        cache.setObject(img, forKey: att as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4))
        if inline == nil, !animatedKept {
            let shown = img
            Task.detached(priority: .utility) {
                let small = Self.fitted(shown, max: CGFloat(thumbPx))
                if let d = Avatars.thumbData(small) { _ = Core.shared.engine.serverThumbPut(serverId: serverId, banner: banner, maxPx: thumbPx, bytes: d) }
            }
        }
        return img
    }

    /// `img` scaled down so its long side is at most `max` pixels (a thumbnail is never larger than it is drawn).
    nonisolated private static func fitted(_ img: UIImage, max m: CGFloat) -> UIImage {
        let w = img.size.width * img.scale, h = img.size.height * img.scale
        let k = min(1, m / Swift.max(w, h))
        if k >= 1 { return img }
        let size = CGSize(width: (w * k).rounded(), height: (h * k).rounded())
        let f = UIGraphicsImageRendererFormat(); f.scale = 1
        return UIGraphicsImageRenderer(size: size, format: f).image { _ in img.draw(in: CGRect(origin: .zero, size: size)) }
    }
}

private func lifeInitials(_ name: String) -> String {
    let parts = name.split(whereSeparator: { " -_".contains($0) }).prefix(2).compactMap { $0.first }.map { String($0).uppercased() }.joined()
    return parts.isEmpty ? "?" : parts
}

/// Desktop `ServerIcon`: the decrypted icon, else a solid colour from the id with dark initials.
struct ServerIconView: View {
    let serverId: String
    let name: String
    let attachment: String?
    var size: CGFloat
    var radius: CGFloat = Cl.Radii.sm
    var inline: (String, String, String)? = nil
    @State private var img: UIImage?
    @Environment(\.currentServerId) private var currentServerId
    @ClReduceMotion private var reduceMotion
    /// Server icons stop only for Animated images "Never" (desktop: avatars / icons react to `never` alone).
    private var autoplay: Bool { A11yStore.shared.avatarsMayAnimate }
    var body: some View {
        Group {
            if let img = img ?? ServerImages.shared.cached(attachment) {
                // Owner 2026-11-19: only the server you are in animates; every other icon is its still first frame.
                ClAnimatedPicture(key: attachment, still: img, allowed: shouldAnimateServerIcon(isCurrentServer: serverId == currentServerId, reducedMotion: reduceMotion, autoplayGifs: autoplay), maxPx: max(ServerImages.iconPx, min(512, size * 3))).frame(width: size, height: size).clipShape(RoundedRectangle(cornerRadius: radius))
            } else {
                Text(lifeInitials(name)).font(.custom("Fredoka-SemiBold", fixedSize: size * 0.28)).foregroundStyle(ClDark.Colors.abyss).lineLimit(1)
                    .frame(width: size, height: size).background(avatarColor(serverId), in: RoundedRectangle(cornerRadius: radius))
            }
        }
        .task(id: attachment) {
            if (img == nil || AnimatedMedia.needsBytes(attachment)), let a = attachment { img = await ServerImages.shared.load(serverId: serverId, att: a, inline: inline) }
        }
    }
}

private struct ChipRow: View {
    let labels: [String]
    let selected: Int
    let onPick: (Int) -> Void
    var body: some View {
        // A wrapping row (a fixed-width grid squeezed "NOTIFICATIONS" onto two lines).
        FlowLayout(spacing: 6) {
            ForEach(Array(labels.enumerated()), id: \.offset) { i, l in
                ClChip(label: l, tone: i == selected ? .accent : .neutral).fixedSize().onTapGesture { onPick(i) }.accessibilityAddTraits(.isButton)
            }
        }
    }
}

private struct MenuRow: View {
    let icon: ClIcon
    let label: String
    var checked = false
    var enabled = true
    let action: () -> Void
    var body: some View {
        HStack(spacing: 14) {
            ClIconView(icon: icon, size: 20, color: enabled ? Cl.Colors.muted : Cl.Colors.faint)
            ClText(label, Cl.Roles.actionItem, tone: enabled ? .body : .tertiary)
            Spacer(minLength: 0)
            if checked { ClIconView(icon: .check, size: 18, color: Cl.Colors.lume) }
        }
        .padding(.horizontal, 8).frame(minHeight: Cl.Geometry.ActionItem.minHeight).contentShape(Rectangle())
        .onTapGesture { if enabled { action() } }
        .accessibilityAddTraits(.isButton)
    }
}

// MARK: - Plus / Create / Leave

/// The rail's "+": Join a Server | Create a Server.
struct PlusSheet: View {
    let onJoin: () -> Void
    let onCreate: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            MenuRow(icon: .link, label: "Join a Server", action: onJoin)
            MenuRow(icon: .plus, label: "Create a Server", action: onCreate)
            Spacer(minLength: 0)
        }
        .padding(16).background(Cl.Colors.deep.ignoresSafeArea())
    }
}

/// Desktop CreateServerModal: "Invite-only. Share an invite link after you create it."
struct CreateServerSheet: View {
    let onDone: (String?) -> Void
    @State private var name = ""
    @State private var busy = false
    @State private var error: String?
    @State private var importing = false
    var body: some View {
        if importing { DiscordTemplateImportSheet(onBack: { importing = false }, onCreated: { onDone($0) }).clHugSheet() } else { createBody }
    }
    @ObservedObject private var keyboard = KeyboardState.shared
    // ios-verify-fixes (b): Cancel / Create server are the hug sheet's pinned footer (they ride on the keyboard in landscape);
    // the Discord-template alternative steps aside while the keyboard is up.
    private var createBody: some View {
        ClHugSheetScaffold {
            VStack(alignment: .leading, spacing: 10) {
                ClText("Create a Server", Cl.Roles.modalTitle)
                ClText("Invite-only. Share an invite link after you create it.", Cl.Roles.bodySm, tone: .secondary)
                ClInput(text: $name, label: "Server name", placeholder: "My Awesome Server", helper: "Letters, numbers, spaces and . - _ '  ·  \(name.count)/50", error: error)
                    .onChange(of: name) { v in
                        let f = Core.shared.engine.filterServerName(raw: v)
                        if f != v { name = f }
                        error = nil
                    }
            }
            .padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 10)
        } footer: {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, size: .sm) { onDone(nil) }
                    ClButton("Create server", size: .sm, enabled: !name.trimmingCharacters(in: .whitespaces).isEmpty && !busy, loading: busy) {
                        Task {
                            busy = true; error = nil
                            // Egg (desktop noteServerCreated): your FIRST server, judged against the loaded list (nil = not loaded: say nothing).
                            let me = Core.shared.me
                            let ownedBefore = Core.shared.engine.servers().map { UInt32($0.filter { $0.ownerUserId == me }.count) }
                            do {
                                let created = try await Core.shared.engine.createServer(name: name)
                                onDone(created)
                                if let id = Core.shared.engine.momentServerCreated(ownedBefore: ownedBefore) { Moments.shared.request(id) }
                            } catch { self.error = errorText(error) }
                            busy = false
                        }
                    }
                }
                if !keyboard.visible {
                    ClText("or", Cl.Roles.caption, tone: .tertiary).frame(maxWidth: .infinity)
                    ClButton("Import from a Discord template", variant: .ghost, enabled: !busy, fullWidth: true, icon: .download) { importing = true }
                }
            }
            .padding(.horizontal, 20).padding(.bottom, 20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

/// Desktop leave confirm.
struct LeaveServerSheet: View {
    let server: ServerFfi
    let onDone: (Bool) -> Void
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("Leave “\(server.name)”?", Cl.Roles.modalTitle)
            ClText("You'll need a new invite to rejoin. Your messages will remain visible to other members.", Cl.Roles.bodySm, tone: .secondary)
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            HStack(spacing: 10) {
                ClButton("Cancel", variant: .ghost, size: .sm) { onDone(false) }
                ClButton("Leave Server", variant: .danger, size: .sm, enabled: !busy, loading: busy) {
                    Task {
                        busy = true; error = nil
                        do { try await Core.shared.engine.leaveServer(serverId: server.serverId); EggWatchers.serverLeft(server.serverId); onDone(true) } catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .padding(20).background(Cl.Colors.deep.ignoresSafeArea())
    }
}

// MARK: - Invite people (desktop ServerInviteModal)

private let expiryChoices: [(String, Int64?)] = [("30 minutes", 1800), ("1 hour", 3600), ("6 hours", 21600), ("12 hours", 43200), ("1 day", 86400), ("7 days", 604800), ("30 days", 2592000), ("Never", nil)]
private let usesChoices: [(String, Int64?)] = [("1", 1), ("5", 5), ("10", 10), ("25", 25), ("50", 50), ("100", 100), ("No limit", nil)]

struct InvitePeopleSheet: View {
    let server: ServerFfi
    @State private var link: InviteLinkFfi?
    @State private var error: String?
    @State private var busy = false
    // Desktop's chip rows + "Custom…" fields. A chip makes ONE invite at once; a custom value waits for "Create with these limits".
    @State private var expiry: Int64 = 604800
    @State private var uses: Int64 = -1
    @State private var customExpiry = "2"
    @State private var customUnit = "hours"
    @State private var customUses = "3"
    @State private var made: String?
    @State private var shared = false
    @State private var copied = false
    @State private var query = ""
    @State private var sent: Set<String> = []
    private let friends = (Core.shared.engine.friends()?.accepted ?? []).sorted { $0.username.lowercased() < $1.username.lowercased() }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                ClText("Invite people to \(server.name)", Cl.Roles.modalTitle)
                HStack(spacing: 10) {
                    ClText(link?.url ?? (busy ? "Making a link…" : "—"), Cl.Roles.bodySm, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                    ClButton(copied ? "Copied" : "Copy", size: .sm, enabled: link != nil && !busy, icon: .copy) {
                        if let l = link { UIPasteboard.general.string = l.url; copied = true; shared = true }
                    }
                }
                .padding(12).background(Cl.Colors.sink, in: RoundedRectangle(cornerRadius: Cl.Radii.md))
                // UT-N: share through the phone's other apps, not only Copy.
                if let url = link.flatMap({ URL(string: $0.url) }) {
                    ShareLink(item: url) {
                        HStack(spacing: 6) { ClIconView(icon: .share, size: 14, color: Cl.Colors.text); ClText("Share link…", Cl.Roles.label) }
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.md))
                    }
                    .simultaneousGesture(TapGesture().onEnded { shared = true })
                }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                InviteLimitPickers(expiry: $expiry, uses: $uses, customExpiry: $customExpiry, customUnit: $customUnit, customUses: $customUses)
                    .onChange(of: expiry) { if $0 != -2 && uses != -2 { remake() } }
                    .onChange(of: uses) { if $0 != -2 && expiry != -2 { remake() } }
                if expiry == -2 || uses == -2 { ClButton("Create with these limits", size: .sm, enabled: !busy, loading: busy) { remake() } }
                ClText("Send to a friend", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.top, 6)
                ClInput(text: $query, placeholder: "Search friends")
                if friends.isEmpty { ClText("Add friends to send them invites directly.", Cl.Roles.caption, tone: .tertiary) }
                let shown = friends.filter { query.trimmingCharacters(in: .whitespaces).isEmpty || $0.username.localizedCaseInsensitiveContains(query.trimmingCharacters(in: .whitespaces)) }.prefix(query.isEmpty ? 8 : 30)
                ForEach(Array(shown), id: \.userId) { f in
                    HStack(spacing: 10) {
                        ClAvatar(id: f.userId, name: f.username, size: 34)
                        ClText(f.username, Cl.Roles.rowTitle, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                        let done = sent.contains(f.userId)
                        ClButton(done ? "Sent" : "Invite", variant: .ghost, size: .sm, enabled: !done && link != nil && !busy) {
                            guard let url = link?.url else { return }
                            Task {
                                do { _ = try await Core.shared.engine.sendInviteToFriend(friendUserId: f.userId, url: url); sent.insert(f.userId); shared = true }
                                catch { self.error = errorText(error) }
                            }
                        }
                    }
                    .frame(minHeight: 48)
                }
            }
            .padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task {
            busy = true
            do {
                if let l = try await Core.shared.engine.reusableInvite(serverId: server.serverId) { link = l }
                else { let l = try await Core.shared.engine.createInviteWith(serverId: server.serverId, expiresInSeconds: 604800, maxUses: nil); link = l; made = l.code }
            } catch { self.error = errorText(error) }
            busy = false
        }
    }

    private func remake() {
        Task {
            busy = true; error = nil; copied = false
            let old = shared ? nil : made
            do {
                let l = try await Core.shared.engine.createInviteWith(serverId: server.serverId, expiresInSeconds: srvResolveExpiry(expiry, customExpiry, customUnit), maxUses: srvResolveUses(uses, customUses))
                link = l; made = l.code; shared = false; sent = []
                if let old { Task { try? await Core.shared.engine.revokeInviteCode(serverId: server.serverId, code: old) } }
            } catch { self.error = errorText(error) }
            busy = false
        }
    }
}

// MARK: - Server Options (desktop ServerMemberOptionsModal) + owner Danger zone

struct ServerOptionsSheet: View {
    let server: ServerFfi
    let onGone: () -> Void
    @State private var tab = 0
    @State private var danger: String?
    var body: some View {
        let owner = Core.shared.engine.isServerOwner(serverId: server.serverId)
        let tabs = ["Notifications", "Identity", "Storage"] + (owner ? ["Owner"] : [])
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) {
                    ServerIconView(serverId: server.serverId, name: server.name, attachment: server.iconAttachment, size: 40, radius: 12)
                    VStack(alignment: .leading, spacing: 0) {
                        ClText(server.name, Cl.Roles.modalTitle, lines: 1)
                        ClText("Your settings — only you see these", Cl.Roles.caption, tone: .tertiary)
                    }
                }
                ChipRow(labels: tabs, selected: tab) { tab = $0 }
                switch tab {
                case 0: NotificationsTab(server: server)
                case 1: IdentityTab(server: server)
                case 2: StorageTab(server: server)
                default:
                    ClText("You own this server. Transferring is permanent; deleting removes it for every member.", Cl.Roles.caption, tone: .tertiary)
                    ClButton("Transfer ownership…", variant: .ghost, size: .sm, icon: .owner) { danger = "transfer" }
                    ClButton("Delete server…", variant: .danger, size: .sm, icon: .delete) { danger = "delete" }
                }
            }
            .padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .sheet(isPresented: Binding(get: { danger == "delete" }, set: { if !$0 { danger = nil } })) { ClPopupHost {
            DeleteServerSheet(server: server) { gone in danger = nil; if gone { onGone() } }.clHugSheet()
        } }
        .sheet(isPresented: Binding(get: { danger == "transfer" }, set: { if !$0 { danger = nil } })) { ClPopupHost {
            TransferServerSheet(server: server) { danger = nil }.presentationDetents([.large])
        } }
    }
}

private struct NotificationsTab: View {
    let server: ServerFfi
    @State private var mode: String
    init(server: ServerFfi) { self.server = server; _mode = State(initialValue: server.notifMode) }
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            // Timed mute of the whole server (desktop "Mute Server"), above the levels.
            MuteRowsView(id: server.serverId, noun: "Server") { icon, label, enabled in
                HStack(spacing: 12) {
                    ClIconView(icon: icon, size: 20, color: enabled ? Cl.Colors.muted : Cl.Colors.faint)
                    ClText(label, Cl.Roles.rowTitle, tone: enabled ? .body : .tertiary)
                    Spacer(minLength: 0)
                }
                .padding(8).frame(minHeight: 48).contentShape(Rectangle())
            }
            ForEach([("all", "All Notifications", ""), ("mentions", "Mentions Only", ""), ("none", "Muted", "@mention badges still show")], id: \.0) { id, label, sub in
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 0) { ClText(label, Cl.Roles.rowTitle); if !sub.isEmpty { ClText(sub, Cl.Roles.caption, tone: .tertiary) } }
                    Spacer(minLength: 0)
                    if mode == id { ClIconView(icon: .check, size: 18, color: Cl.Colors.lume) }
                }
                .padding(8).contentShape(Rectangle())
                .onTapGesture { mode = id; try? Core.shared.engine.setServerNotifMode(serverId: server.serverId, mode: id) }
            }
        }
    }
}

private struct IdentityTab: View {
    let server: ServerFfi
    @State private var nick: String
    @State private var loading = true
    @State private var saving = false
    @State private var saved = false
    @State private var error: String?
    init(server: ServerFfi) { self.server = server; _nick = State(initialValue: server.nickname ?? "") }
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClInput(text: $nick, label: "Nickname", placeholder: loading ? "Loading…" : "Your username",
                    helper: "\(nick.count)/32 · Leave empty to go back to your username. Only applies to this server.", error: error, enabled: !loading)
                .onChange(of: nick) { v in if v.count > 32 { nick = String(v.prefix(32)) }; saved = false; error = nil }
            HStack(spacing: 10) {
                ClButton(saved ? "Saved" : "Save", size: .sm, enabled: !saving && !loading, loading: saving) { save(nick.trimmingCharacters(in: .whitespaces).isEmpty ? nil : nick) }
                if !nick.isEmpty { ClButton("Reset", variant: .ghost, size: .sm, enabled: !saving && !loading) { save(nil) } }
            }
        }
        .task {
            if let n = try? await Core.shared.engine.myNickname(serverId: server.serverId) { nick = n } else { nick = "" }
            loading = false
        }
    }
    private func save(_ v: String?) {
        Task {
            saving = true; error = nil; saved = false
            do { try await Core.shared.engine.setMyNickname(serverId: server.serverId, nickname: v); saved = true; if v == nil { nick = "" } }
            catch { self.error = errorText(error) }
            saving = false
        }
    }
}

private struct StorageTab: View {
    let server: ServerFfi
    @State private var ret: ServerRetentionFfi?
    @State private var purge: (String, String, Int)?
    var body: some View {
        let usage = Core.shared.engine.serverLocalUsageFull(serverId: server.serverId)
        let msgs = retentionChoices(attachment: false), atts = retentionChoices(attachment: true)
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 0) {
                ClText("Retention", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                SdInfoButton(about: "Retention", text: "How long this server is cached on this device. Server-saved messages are unaffected; it doesn’t sync.")
            }
            if let r = ret {
                ClText("Messages", Cl.Roles.caption, tone: .tertiary)
                ChipRow(labels: msgs.map { retentionLabel(choice: $0) }, selected: msgs.firstIndex(of: r.message) ?? 0) { propose(msgs[$0], r.attachment, r) }
                ClText("Attachments", Cl.Roles.caption, tone: .tertiary).padding(.top, 6)
                ChipRow(labels: atts.map { retentionLabel(choice: $0) }, selected: atts.firstIndex(of: r.attachment) ?? 0) { propose(r.message, atts[$0], r) }
                if r.custom { ClButton("Use the defaults for servers", variant: .ghost, size: .sm) { try? Core.shared.engine.setServerRetention(serverId: server.serverId, message: nil, attachment: nil); reload() } }
                if let p = purge {
                    VStack(alignment: .leading, spacing: 8) {
                        ClText("Shortening removes \(p.2) message\(p.2 == 1 ? "" : "s") from this server's local cache.", Cl.Roles.bodySm)
                        HStack(spacing: 8) {
                            ClButton("Going forward", variant: .ghost, size: .sm) { try? Core.shared.engine.setServerRetention(serverId: server.serverId, message: p.0, attachment: p.1); purge = nil; reload() }
                            ClButton("Purge now", variant: .danger, size: .sm) { try? Core.shared.engine.setServerRetention(serverId: server.serverId, message: p.0, attachment: p.1); _ = Core.shared.engine.sweepServer(serverId: server.serverId); purge = nil; reload() }
                        }
                    }
                    .padding(12).background(Cl.Colors.lumeTint, in: RoundedRectangle(cornerRadius: Cl.Radii.md))
                }
            } else {
                ClText("Open the server once to load its channels.", Cl.Roles.caption, tone: .tertiary)
            }
            ClText("Usage", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.top, 8)
            let combined = usage.messageBytes + usage.attachmentBytes
            if combined == 0 { ClText("Nothing cached from this server yet.", Cl.Roles.bodySm, tone: .secondary) }
            else {
                VStack(alignment: .leading, spacing: 8) {
                    HStack { ClText(Core.shared.engine.formatBytes(bytes: combined), Cl.Roles.bodyStrong); Spacer(); ClText("on this device", Cl.Roles.caption, tone: .tertiary) }
                    GeometryReader { g in
                        HStack(spacing: 0) {
                            Rectangle().fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(usage.messageBytes) / CGFloat(combined))
                            Rectangle().fill(Cl.Colors.muted)
                        }.clipShape(Capsule())
                    }.frame(height: 6)
                    HStack(spacing: 8) { ClText("Messages", Cl.Roles.bodySm, tone: .secondary); Spacer(); ClText("\(usage.messages) cached", Cl.Roles.caption, tone: .tertiary); ClText(Core.shared.engine.formatBytes(bytes: usage.messageBytes), Cl.Roles.bodySm, tone: .secondary) }
                    HStack(spacing: 8) { ClText("Attachments", Cl.Roles.bodySm, tone: .secondary); Spacer(); ClText("\(usage.attachments) file\(usage.attachments == 1 ? "" : "s")", Cl.Roles.caption, tone: .tertiary); ClText(Core.shared.engine.formatBytes(bytes: usage.attachmentBytes), Cl.Roles.bodySm, tone: .secondary) }
                }
                .padding(12).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.md))
            }
        }
        .onAppear { reload() }
    }
    private func reload() { ret = Core.shared.engine.serverRetention(serverId: server.serverId) }
    private func propose(_ m: String, _ a: String, _ r: ServerRetentionFfi) {
        let msgs = retentionChoices(attachment: false), atts = retentionChoices(attachment: true)
        let n = Int(Core.shared.engine.serverRetentionPreview(serverId: server.serverId, message: m, attachment: a))
        let shorter = (msgs.firstIndex(of: m) ?? 0) > (msgs.firstIndex(of: r.message) ?? 0) || (atts.firstIndex(of: a) ?? 0) > (atts.firstIndex(of: r.attachment) ?? 0)
        if shorter && n > 0 { purge = (m, a, n) } else { try? Core.shared.engine.setServerRetention(serverId: server.serverId, message: m, attachment: a); reload() }
    }
}

private struct DeleteServerSheet: View {
    let server: ServerFfi
    let onDone: (Bool) -> Void
    @State private var pw = ""
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("Delete “\(server.name)”?", Cl.Roles.modalTitle)
            ClText("This permanently deletes the server, its channels and roles for every member. It can’t be undone. Enter your password to confirm.", Cl.Roles.bodySm, tone: .secondary)
            ClInput(text: $pw, label: "Password", error: error, secure: true).onChange(of: pw) { _ in error = nil }
            HStack(spacing: 10) {
                ClButton("Cancel", variant: .ghost, size: .sm) { onDone(false) }
                ClButton("Delete server", variant: .danger, size: .sm, enabled: !pw.isEmpty && !busy, loading: busy) {
                    Task {
                        busy = true; error = nil
                        do { try await Core.shared.engine.deleteServerOwned(serverId: server.serverId, password: pw); onDone(true) } catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .padding(20).background(Cl.Colors.deep.ignoresSafeArea())
    }
}

struct TransferServerSheet: View {
    let server: ServerFfi
    let onDone: () -> Void
    @State private var members: [MemberPickFfi] = []
    @State private var pick: String?
    @State private var pro: Set<String> = []
    @State private var proOnly = false
    @State private var pw = ""
    @State private var query = ""
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("Transfer ownership", Cl.Roles.modalTitle)
            ClText("The new owner gets full control and you lose owner access. This can’t be undone.", Cl.Roles.bodySm, tone: .secondary)
            ClInput(text: $query, placeholder: "Search members")
            // SRV-052 (blind): "Pro" chip + "Show Pro members only" from the storage status' pro_member_ids.
            if !pro.isEmpty { HStack { ClText("Show Pro members only", Cl.Roles.bodySm); Spacer(); ClToggle(isOn: $proOnly) } }
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(members.filter { (query.isEmpty || $0.label.localizedCaseInsensitiveContains(query)) && (!proOnly || pro.contains($0.userId)) }.prefix(60), id: \.userId) { m in
                        HStack { ClText(m.label, Cl.Roles.rowTitle, lines: 1); if pro.contains(m.userId) { SdChip(text: "Pro", tone: .lume) }; Spacer(); if pick == m.userId { ClIconView(icon: .check, size: 18, color: Cl.Colors.lume) } }
                            .padding(.vertical, 8).contentShape(Rectangle()).onTapGesture { pick = m.userId }
                    }
                    if members.isEmpty { ClText("No other members yet.", Cl.Roles.caption, tone: .tertiary) }
                }
            }
            .frame(maxHeight: 220)
            ClInput(text: $pw, label: "Your password", error: error, secure: true).onChange(of: pw) { _ in error = nil }
            HStack(spacing: 10) {
                ClButton("Cancel", variant: .ghost, size: .sm) { onDone() }
                ClButton("Transfer", variant: .danger, size: .sm, enabled: pick != nil && !pw.isEmpty && !busy, loading: busy) {
                    guard let who = pick else { return }
                    Task {
                        busy = true; error = nil
                        do { try await Core.shared.engine.transferServerOwner(serverId: server.serverId, newOwnerUserId: who, password: pw); onDone() } catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .padding(20).background(Cl.Colors.deep.ignoresSafeArea())
        .task {
            pro = Set(Core.shared.engine.proMemberIds(serverId: server.serverId))
            members = Core.shared.engine.transferCandidates(serverId: server.serverId)
            try? await Core.shared.engine.refreshRoster(serverId: server.serverId)
            members = Core.shared.engine.transferCandidates(serverId: server.serverId)
        }
    }
}

// MARK: - Storage banner (desktop ServerStorageBanner)

struct ServerStorageBannerView: View {
    let serverId: String
    @ObservedObject private var core = Core.shared
    @State private var banner: StorageBannerFfi?
    @State private var info = false
    @State private var transfer = false
    var body: some View {
        Group {
            if let b = banner {
                let tone: Color = b.tone == "red" ? Cl.Colors.flash : b.tone == "amber" ? Cl.Colors.glow : b.tone == "ok" ? Cl.Colors.ok : Cl.Colors.lume
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .top, spacing: 8) {
                        ClIconView(icon: .storage, size: 16, color: tone)
                        VStack(alignment: .leading, spacing: 0) {
                            if !b.lead.isEmpty { ClText(b.lead, Cl.Roles.bodyStrong) }
                            ClText(b.text, Cl.Roles.caption, tone: .secondary)
                        }
                        Spacer(minLength: 0)
                        if b.dismissible {
                            ClIconView(icon: .close, size: 14, color: Cl.Colors.faint).frame(width: 28, height: 28).contentShape(Rectangle())
                                .onTapGesture { try? core.engine.dismissStorageNotice(noticeId: b.noticeId); banner = nil }.accessibilityLabel("Dismiss")
                        }
                    }
                    HStack(spacing: 8) {
                        ForEach(b.actions.filter { StorePolicy.allowsAction($0) }, id: \.self) { a in
                            if a == "transfer" && b.noProMembers { ClText("No members have Pro yet", Cl.Roles.caption, tone: .tertiary) }
                            else {
                                ClButton(a == "keep_pro" ? "Keep Pro" : a == "resubscribe" ? "Subscribe again" : a == "transfer" ? "Transfer ownership" : "Learn more",
                                         variant: a == b.actions.first && a != "learn_more" ? .primary : .ghost, size: .sm) {
                                    if a == "transfer" { transfer = true } else if a == "learn_more" { info.toggle() } else { openExternalLink("https://cipherline.chat/account") }
                                }
                            }
                        }
                    }
                    if info { ClText("A server's saved storage is capped by its owner's plan: 25 MB for a free owner. Over that, the server has 60 days to move to a Pro owner, have its owner resubscribe, or free space — nothing is removed or added during that time. At the deadline the oldest custom emojis go first, then the oldest saved messages, until it is back to 25 MB. Ordinary messages aren't affected.", Cl.Roles.caption, tone: .tertiary) }
                }
                .padding(12).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.md))
                .overlay(RoundedRectangle(cornerRadius: Cl.Radii.md).strokeBorder(tone.opacity(0.5), lineWidth: 1))
                .padding(.horizontal, 10).padding(.vertical, 4)
                .sheet(isPresented: $transfer) { ClPopupHost {
                    if let s = core.engine.servers()?.first(where: { $0.serverId == serverId }) { TransferServerSheet(server: s) { transfer = false }.presentationDetents([.large]) }
                } }
            }
        }
        .task(id: serverId) {
            try? await core.engine.refreshStorageStatus(serverId: serverId)
            banner = core.engine.storageBanner(serverId: serverId)
        }
        .onReceive(core.events) { e in if case .serversChanged = e { banner = core.engine.storageBanner(serverId: serverId) } }
    }
}

// MARK: - Folder sheet

private func folderTint(_ c: String?) -> Color {
    switch c { case "lume": return Cl.Colors.lume; case "glow": return Cl.Colors.glow; case "flash": return Cl.Colors.flash; case "ok": return Cl.Colors.ok; default: return Cl.Colors.muted }
}
func railFolderTint(_ c: String?) -> Color { folderTint(c) }

struct FolderSheet: View {
    let folder: RailItemFfi
    let servers: [ServerFfi]
    let onSelect: (String) -> Void
    let onMenu: (ServerFfi) -> Void
    let onClose: () -> Void
    @State private var name: String
    init(folder: RailItemFfi, servers: [ServerFfi], onSelect: @escaping (String) -> Void, onMenu: @escaping (ServerFfi) -> Void, onClose: @escaping () -> Void) {
        self.folder = folder; self.servers = servers; self.onSelect = onSelect; self.onMenu = onMenu; self.onClose = onClose
        _name = State(initialValue: folder.name)
    }
    var body: some View {
        let byId = Dictionary(uniqueKeysWithValues: servers.map { ($0.serverId, $0) })
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                ClInput(text: $name, label: "Folder name", helper: "\(name.count)/32").onChange(of: name) { v in if v.count > 32 { name = String(v.prefix(32)) } }
                HStack(spacing: 6) {
                    ClButton("Save name", size: .sm, enabled: name.trimmingCharacters(in: .whitespaces) != folder.name) { try? Core.shared.engine.railRenameFolder(folderId: folder.id, name: name) }
                    ForEach(["lume", "glow", "flash", "ok", "slate"], id: \.self) { c in
                        Circle().fill(folderTint(c)).frame(width: 28, height: 28)
                            .overlay(Circle().strokeBorder(Cl.Colors.text, lineWidth: folder.color == c ? 2 : 0))
                            .onTapGesture { try? Core.shared.engine.railSetFolderColor(folderId: folder.id, color: folder.color == c ? nil : c) }
                            .accessibilityLabel("Folder colour \(c)")
                    }
                }
                ForEach(folder.serverIds, id: \.self) { id in
                    if let s = byId[id] {
                        HStack(spacing: 12) {
                            ServerIconView(serverId: s.serverId, name: s.name, attachment: s.iconAttachment, size: 36, radius: 10)
                            ClText(s.name, Cl.Roles.rowTitle, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
                            if s.badgeCount > 0 { ClText("\(s.badgeCount)", Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 10, lineHeight: 12, tracking: 0), tone: s.badgeQuiet ? .tertiary : .careful) }
                        }
                        .frame(minHeight: 52).contentShape(Rectangle())
                        .onTapGesture { onSelect(id) }
                        .onLongPressGesture(minimumDuration: 0.45) { onMenu(s) }
                    }
                }
                MenuRow(icon: .check, label: "Mark folder as read", enabled: folder.badgeCount > 0) { Core.shared.engine.markFolderRead(folderId: folder.id); onClose() }
                MenuRow(icon: .chevronUp, label: "Move folder up") { try? Core.shared.engine.railMoveBy(key: folder.key, delta: -1) }
                MenuRow(icon: .chevronDown, label: "Move folder down") { try? Core.shared.engine.railMoveBy(key: folder.key, delta: 1) }
                MenuRow(icon: .close, label: "Ungroup") { try? Core.shared.engine.railUngroup(folderId: folder.id); onClose() }
                ClText("Long-press a server for its menu (move, remove from folder, leave).", Cl.Roles.caption, tone: .tertiary).padding(.leading, 8)
            }
            .padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

/// The server menu's extra rows (everything past Notifications / Mark as Read) — shared by ServersView.
/// Everything after Notifications / Mark as Read in the server menu, in desktop's rail context-menu
/// order (Dashboard.tsx openServerRailMenu): folder item · ── · Invite people · Server Settings · Copy
/// Server ID · ── · then the phone's extras · ── · Leave (owner: opens the owner tab, not a dead row).
/// Owner 2026-11-17; written blind (twin of Android ServerMenuSheet).
struct ServerMenuExtras: View {
    let server: ServerFfi
    let rail: [RailItemFfi]
    /// CREATE_INSTANT_INVITE (server permissions, Lane B `srvAccess`).
    var canInvite = true
    var canOpenSettings = false
    var canManageChannels = false
    let onInvite: () -> Void
    let onOptions: () -> Void
    let onLeave: () -> Void
    let onDismiss: () -> Void
    var onSettings: () -> Void = {}
    var onMembers: () -> Void = {}
    var onOwner: () -> Void = {}
    @State private var sub: String?
    var body: some View {
        let owner = Core.shared.engine.isServerOwner(serverId: server.serverId)
        let folder = rail.first { $0.kind == "folder" && $0.serverIds.contains(server.serverId) }
        let folders = rail.filter { $0.kind == "folder" }
        let all = Core.shared.engine.servers() ?? []
        let at = rail.firstIndex { $0.kind != "folder" && $0.id == server.serverId }
        let next: ServerFfi? = at.flatMap { i in i + 1 < rail.count && rail[i + 1].kind != "folder" ? all.first { $0.serverId == rail[i + 1].id } : nil }
        VStack(alignment: .leading, spacing: 6) {
            if sub == "folder" {
                ClText("Add to folder", Cl.Roles.caption, tone: .tertiary).padding(.leading, 8)
                ForEach(folders, id: \.id) { f in MenuRow(icon: .dsFolder, label: f.name) { try? Core.shared.engine.railAddToFolder(folderId: f.id, serverId: server.serverId); onDismiss() } }
                if let n = next {
                    MenuRow(icon: .dsFolder, label: "New folder with \(n.name)") { try? Core.shared.engine.railGroup(targetServerId: n.serverId, draggedServerId: server.serverId); onDismiss() }
                }
                MenuRow(icon: .back, label: "Back") { sub = nil }
            } else {
                if let f = folder { MenuRow(icon: .dsFolder, label: "Remove from \(f.name)") { try? Core.shared.engine.railRemoveFromFolder(serverId: server.serverId); onDismiss() } }
                else if !folders.isEmpty || next != nil { MenuRow(icon: .dsFolder, label: "Add to folder…") { sub = "folder" } }
                Divider().padding(.vertical, 4)
                if canInvite { MenuRow(icon: .addFriend, label: "Invite people", action: onInvite) }
                if canOpenSettings { MenuRow(icon: .settings, label: "Server Settings", action: onSettings) }
                MenuRow(icon: .copy, label: "Copy Server ID") { UIPasteboard.general.string = server.serverId; onDismiss() }
                Divider().padding(.vertical, 4)
                MenuRow(icon: .users, label: "Members", action: onMembers)
                MenuRow(icon: .sliders, label: "Server Options", action: onOptions)
                if canManageChannels {
                    MenuRow(icon: .plus, label: "Create Channel or Category") { onDismiss(); NotificationCenter.default.post(name: .serverCreateRequest, object: server.serverId) }
                    MenuRow(icon: .expand, label: "Organise Channels") { onDismiss(); NotificationCenter.default.post(name: .serverOrganiseRequest, object: server.serverId) }
                }
                MenuRow(icon: .chevronUp, label: "Move up in the rail") { move(-1, folder) }
                MenuRow(icon: .chevronDown, label: "Move down in the rail") { move(1, folder) }
                Divider().padding(.vertical, 4)
                if owner { MenuRow(icon: .signOut, label: "Owner — cannot leave · transfer or delete…", action: onOwner) }
                else { MenuRow(icon: .signOut, label: "Leave Server", action: onLeave) }
            }
        }
    }
    private func move(_ d: Int32, _ folder: RailItemFfi?) {
        if let f = folder { try? Core.shared.engine.railMoveInFolder(folderId: f.id, serverId: server.serverId, delta: d) }
        else { try? Core.shared.engine.railMoveBy(key: "srv:" + server.serverId, delta: d) }
    }
}
