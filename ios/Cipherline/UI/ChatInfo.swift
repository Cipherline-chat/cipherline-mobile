import SwiftUI

/// The retention countdown for a row (desktop's `· 23h` badge and "Deletes in …" line), or nil.
func expiry(_ m: MessageFfi) -> ExpiryLabelsFfi? {
    m.expiresAtMs.map { expiryLabels(remainingMs: $0 - Int64(Date().timeIntervalSince1970 * 1000)) }
}

/// Desktop shows the grouped-row countdown on HOVER only; a phone has no hover, so only an imminent (< 1 h) or due ("!") deletion earns a permanent mark.
func gutterExpiry(_ m: MessageFfi) -> ExpiryLabelsFfi? {
    guard let at = m.expiresAtMs, at - Int64(Date().timeIntervalSince1970 * 1000) < 3_600_000 else { return nil }
    return expiryLabels(remainingMs: at - Int64(Date().timeIntervalSince1970 * 1000))
}

let expiryRole = Cl.TypeRole(postScriptName: "JetBrainsMono-SemiBold", size: 10.5, lineHeight: 14, tracking: 0)

/// Retention choices as select options ("Forever" … "24 hours").
func retentionOptions(attachment: Bool) -> [SdOption<String>] {
    retentionChoices(attachment: attachment).map { SdOption(value: $0, label: retentionLabel(choice: $0)) }
}

/// A shorter retention window waiting for confirmation (desktop StorageSettings `pendingChange`).
struct RetentionChange {
    let title: String
    let count: UInt32
    let noun: String
    let apply: () -> Void
    let removeNow: () -> Void
}

/// Desktop's shorten-confirm card: how many items fall outside the new window, then
/// "Let Cleanup Handle It" (the sweep removes them within a few minutes) or "Remove N Now".
struct RetentionConfirm: View {
    let change: RetentionChange
    let onDone: () -> Void
    var body: some View {
        let n = Int(change.count)
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                ClText(change.title, Cl.Roles.bodyStrong)
                ClText(n > 0
                       ? "\(n.formatted()) \(change.noun) are outside this window right now. The automatic cleanup will remove them within a few minutes; or remove them immediately."
                       : "No existing \(change.noun) fall outside this window yet.", Cl.Roles.caption, tone: .secondary)
            }
            HStack(spacing: 8) {
                ClButton(n > 0 ? "Let Cleanup Handle It" : "Apply", variant: .ghost, size: .sm) { change.apply(); onDone() }
                if n > 0 { ClButton("Remove \(n.formatted()) Now", variant: .danger, size: .sm) { change.apply(); change.removeNow(); onDone() } }
            }
            ClButton("Cancel", variant: .ghost, size: .sm, action: onDone)
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
        .padding(.top, 10)
    }
}

/// The chat info page — desktop's right panel for a DM or group (Dashboard.tsx): the profile /
/// group card, Shared (Media · Files · Links), Members (groups), Local storage with this chat's
/// own "Keep for", and Options.
struct ChatInfoView: View {
    let conversation: ConversationFfi
    let version: Int
    let onBack: () -> Void
    let onJump: (String) -> Void
    let onGroupSettings: () -> Void
    let onCloseOrLeave: () -> Void
    @State private var shared: SharedFfi?
    @State private var members: [MemberFfi]?
    @State private var browse: String?
    @State private var confirmBlock = false
    @State private var search = ""
    /// In-chat search results. Computed off the main thread (the core scans the chat's rows: hundreds of ms in a long chat); it used to run
    /// inside `body`, i.e. on every state change of this page, not just when the query changed.
    @State private var hits: [PinnedFfi] = []
    @State private var notifMode = ""

    private var group: Bool { conversation.kind == "group" }

    var body: some View {
        let title = conversationTitle(conversation)
        VStack(spacing: 0) {
            ClTopBar(title: group ? "Group info" : "Chat info", onBack: onBack) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    // Desktop: the panel starts with "Search in chat".
                    HStack(spacing: 8) {
                        ClIconView(icon: .search, size: 15, color: Cl.Colors.muted)
                        TextField("Search in chat", text: $search).font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                        if !search.isEmpty { Button { search = "" } label: { ClIconView(icon: .close, size: 14, color: Cl.Colors.muted) }.buttonStyle(.plain).accessibilityLabel("Clear search") }
                    }
                    .padding(.horizontal, 12).padding(.vertical, 10)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 11))
                    .overlay(RoundedRectangle(cornerRadius: 11).stroke(Cl.Colors.border, lineWidth: 1))
                    .padding(.top, 8)
                    if !search.trimmingCharacters(in: .whitespaces).isEmpty {
                        VStack(alignment: .leading, spacing: 2) {
                            label(hits.isEmpty ? "No messages match" : "\(hits.count) result\(hits.count == 1 ? "" : "s")")
                            ForEach(hits, id: \.messageId) { h in
                                Button { onJump(h.messageId) } label: {
                                    VStack(alignment: .leading, spacing: 1) {
                                        ClText(h.authorName ?? "", Cl.Roles.caption, tone: .tertiary, lines: 1)
                                        ClText(h.snippet, Cl.Roles.body, lines: 2)
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 8).contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    } else {
                    // CHAT-129 / SOC-059: a DM shows desktop's DmProfileCard (banner, decoration, effect, badges, presence, status, activity, bio, local time); a group / the self chat keeps the avatar header.
                    if !group, !conversation.isSelf, let dm = conversation.otherUserId {
                        DmProfileCard(userId: dm, fallbackName: title, openProfile: { openProfile($0) }).id(dm).padding(.top, 8)
                    } else {
                    VStack(spacing: 6) {
                        Button { openProfile(conversation.otherUserId) } label: {
                            ClAvatar(id: conversation.otherUserId ?? conversation.id, name: title, size: 72)
                        }
                        .buttonStyle(.plain).disabled(conversation.otherUserId == nil)
                        .accessibilityLabel("\(title), open profile")
                        ClText(title, Cl.Roles.title, lines: 2)
                        ClText(group ? (members.map { "\($0.count) member\($0.count == 1 ? "" : "s")" } ?? "Group") : "Direct message", Cl.Roles.caption, tone: .tertiary)
                    }
                    .frame(maxWidth: .infinity).padding(.top, 8)
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        label("Shared")
                        HStack(spacing: 8) {
                            tile(.image, shared?.media.count, "Media") { browse = "media" }
                            tile(.folder, shared?.files.count, "Files") { browse = "files" }
                            tile(.link, shared?.links.count, "Links") { browse = "links" }
                        }
                    }

                    PinnedSection(conversationId: conversation.id, version: version, onJump: onJump)

                    // UT-N: mute lived only in the Messages long-press menu; chat info is where people look.
                    if !conversation.isSelf {
                        VStack(alignment: .leading, spacing: 8) {
                            label("Notifications")
                            ClSelect(value: notifMode.isEmpty ? "all" : notifMode, onChange: { v in
                                if (try? Core.shared.engine.setChatNotifMode(conversationId: conversation.id, mode: v)) != nil { notifMode = v }
                            }, options: [SdOption(value: "all", label: "All Messages"), SdOption(value: "mentions", label: "@Mentions Only")] + (notifMode == "none" ? [SdOption(value: "none", label: "Muted")] : []),
                            label: "Notifications for this chat", fill: true)
                            // Timed mute, same durations as channels; a live mute reads as "Muted" above and follows the account.
                            MuteRowsView(id: conversation.id, noun: group ? "Group" : "Conversation") { icon, title, enabled in
                                HStack(spacing: 10) { ClIconView(icon: icon, size: 18, color: Cl.Colors.muted); Text(title).font(.custom("Nunito-Bold", size: 15)); Spacer(minLength: 0) }
                                    .frame(minHeight: 44).opacity(enabled ? 1 : 0.5).contentShape(Rectangle())
                            }
                            .onReceive(Core.shared.events) { e in
                                if case .serversChanged = e { Task { notifMode = await engineIO { Core.shared.engine.chatNotifMode(conversationId: conversation.id) } } }
                            }
                        }
                    }

                    if group {
                        VStack(alignment: .leading, spacing: 4) {
                            label("Members\(members.map { " · \($0.count)" } ?? "")")
                            if let ms = members {
                                ForEach(ms, id: \.userId) { m in
                                    Button { openProfile(m.userId) } label: {
                                        HStack(spacing: 10) {
                                            ClAvatar(id: m.userId, name: m.username, size: 32)
                                            ClText(m.username, Cl.Roles.rowTitle, lines: 1)
                                            Spacer()
                                        }
                                        .padding(.vertical, 6).contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                }
                            } else {
                                ClText("Loading…", Cl.Roles.caption, tone: .tertiary)
                            }
                        }
                    }

                    LocalStorageCard(conversationId: conversation.id, outerVersion: version)

                    VStack(alignment: .leading, spacing: 2) {
                        label("Options")
                        if group {
                            option(.settings, "Group Settings", action: onGroupSettings)
                            option(.signOut, "Leave group", danger: true, action: onCloseOrLeave)
                        } else {
                            if let other = conversation.otherUserId { option(.verified, "Verify safety number") { SafetyNav.shared.open(other, name: title) } }
                            // Desktop's safety-code share: your own code into this DM, for them to compare.
                            option(.shield, "Share my safety code") { Task { if (try? await Core.shared.engine.shareSafetyCode(conversationId: conversation.id)) != nil { onBack() } } }
                            option(.close, "Close conversation", action: onCloseOrLeave)
                            if conversation.otherUserId != nil { option(.block, "Block contact", danger: true) { confirmBlock = true } }
                        }
                    }
                    }
                }
                .padding(.horizontal, 16).padding(.bottom, 24)
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task(id: version) {
            let id = conversation.id
            shared = await engineIO { Core.shared.engine.shared(conversationId: id) }
        }
        .task(id: "\(version)\u{1}\(search)") {
            let id = conversation.id, q = search
            if q.trimmingCharacters(in: .whitespaces).isEmpty { hits = []; return }
            let found = await engineIO { Core.shared.engine.searchMessages(conversationId: id, query: q) }
            if !Task.isCancelled { hits = found }
        }
        .task {
            let id = conversation.id
            if !conversation.isSelf { notifMode = await engineIO { Core.shared.engine.chatNotifMode(conversationId: id) } }
        }
        .task { if group { members = try? await Core.shared.engine.groupMembers(conversationId: conversation.id) } }
        .alert("Block \(conversationTitle(conversation))?", isPresented: $confirmBlock) {
            Button("Block", role: .destructive) { if let u = conversation.otherUserId { Task { try? await Core.shared.engine.setBlocked(userId: u, blocked: true) } } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("They won't be able to message you or send you friend requests, and they're removed from your friends.") }
        // CHAT-131: the Shared browser is a full page (thumbnail grid, file details, links), not a sheet.
        .fullScreenCover(item: Binding(get: { browse.map(TabBox.init) }, set: { browse = $0?.tab })) { box in
            SharedBrowserPage(title: title, initialTab: box.tab, shared: shared, onBack: { browse = nil }, onJump: { id in browse = nil; onJump(id) })
        }
    }

    private struct TabBox: Identifiable { let tab: String; var id: String { tab } }

    /// The profile presents from the app root, so this page steps aside first.
    private func openProfile(_ id: String?) {
        guard let id else { return }
        onBack()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { ProfileNav.shared.open(id) }
    }

    private func label(_ t: String) -> some View {
        ClText(t, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.leading, 2)
    }

    private func tile(_ icon: ClIcon, _ n: Int?, _ name: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 4) {
                ClIconView(icon: icon, size: 17, color: Cl.Colors.lume)
                ClText(n.map(String.init) ?? "…", Cl.Roles.monoStrong)
                ClText(name, Cl.Roles.caption, tone: .secondary)
            }
            .frame(maxWidth: .infinity).padding(.vertical, 12)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Browse shared \(name.lowercased()), \(n ?? 0)")
    }

    private func option(_ icon: ClIcon, _ text: String, danger: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                ClIconView(icon: icon, size: 16, color: danger ? Cl.Colors.flash : Cl.Colors.muted)
                ClText(text, Cl.Roles.bodyStrong, tone: danger ? .careful : .body)
                Spacer()
            }
            .frame(minHeight: 44).padding(.horizontal, 4).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// Desktop's collapsible "Pinned Messages" section (PinnedMessagesPanel.tsx): count, newest pin first, tap to
/// jump, a filter over the pins' text / file names ("No results"), and Unpin on every row. `canUnpin`: a DM /
/// group pin is a personal bookmark (always); a channel pin is shared server state gated on Manage Messages.
/// The body of one pinned row, per message type (desktop PinnedMessagesPanel). Written blind; no image/video thumbnail yet on iOS
/// (the Android twin decrypts one): an icon + name stands in.
struct PinPreviewLine: View {
    let pin: PinnedFfi
    var body: some View {
        switch pin.kind {
        case "text":
            HStack(alignment: .top, spacing: 6) {
                if pin.isReply { Image(systemName: "arrowshape.turn.up.left").font(.system(size: 12)).foregroundStyle(Cl.Colors.muted).padding(.top, 3).accessibilityLabel("Reply") }
                ClText(pin.snippet, Cl.Roles.body, lines: 2)
            }
        case "attachment":
            let voice = pin.mime.hasPrefix("audio/")
            let sym = voice ? "mic" : pin.mime.hasPrefix("video/") ? "video" : pin.mime.hasPrefix("image/") ? "photo" : "doc"
            HStack(spacing: 8) {
                Image(systemName: sym).foregroundStyle(Cl.Colors.lume).frame(width: 28, height: 28).background(Cl.Colors.lume.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
                VStack(alignment: .leading, spacing: 0) {
                    ClText(voice ? "Voice message" : pin.snippet, Cl.Roles.body, lines: 1)
                    if pin.byteSize > 0 { ClText(ByteCountFormatter.string(fromByteCount: Int64(pin.byteSize), countStyle: .file), Cl.Roles.caption, tone: .tertiary, lines: 1) }
                }
            }
        case "klipy_gif": ClText("GIF", Cl.Roles.body, tone: .secondary, lines: 1)
        case "server_invite": ClText("Server invite" + ((pin.inviteCode?.isEmpty == false) ? " · \(pin.inviteCode!)" : ""), Cl.Roles.body, tone: .secondary, lines: 1)
        default: ClText("Unsupported message", Cl.Roles.body, tone: .tertiary, lines: 1)
        }
    }
}

struct PinnedSection: View {
    let conversationId: String
    let version: Int
    let onJump: (String) -> Void
    var serverId: String? = nil
    var canUnpin = true
    @State private var open = false   // owner 2026-11-24: collapsed until tapped (desktop pinnedSidebarExpanded starts false)
    @State private var filter = ""
    @State private var local = 0
    @State private var notice: String?
    @State private var pins: [PinnedFfi] = []
    var body: some View {
        let shown = filter.trimmingCharacters(in: .whitespaces).isEmpty ? pins : pins.filter { $0.snippet.localizedCaseInsensitiveContains(filter.trimmingCharacters(in: .whitespaces)) }
        VStack(alignment: .leading, spacing: 0) {
            Button { open.toggle() } label: {
                HStack(spacing: 10) {
                    ClIconView(icon: .pin, size: 16, color: Cl.Colors.lume)
                    ClText("Pinned Messages", Cl.Roles.rowTitle)
                    Spacer()
                    ClText("\(pins.count)", Cl.Roles.monoSm, tone: .tertiary)
                    ClIconView(icon: open ? .chevronUp : .chevronDown, size: 16, color: Cl.Colors.muted)
                }
                .padding(.horizontal, 14).padding(.vertical, 12).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Pinned Messages, \(pins.count), \(open ? "expanded" : "collapsed")")
            if open {
                if pins.count > 1 || !filter.isEmpty {
                    HStack(spacing: 8) {
                        ClIconView(icon: .search, size: 14, color: Cl.Colors.muted)
                        TextField("Search pinned messages", text: $filter).font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text)
                            .accessibilityLabel("Search pinned messages")
                        if !filter.isEmpty { Button { filter = "" } label: { ClIconView(icon: .close, size: 14, color: Cl.Colors.muted) }.buttonStyle(.plain).accessibilityLabel("Clear search") }
                    }
                    .padding(.horizontal, 10).padding(.vertical, 8)
                    .background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 10)).overlay(RoundedRectangle(cornerRadius: 10).stroke(Cl.Colors.border, lineWidth: 1))
                    .padding(.horizontal, 12).padding(.bottom, 6)
                }
                if shown.isEmpty {
                    ClText(filter.isEmpty ? "No pinned messages" : "No results", Cl.Roles.bodyStrong, tone: .secondary).frame(maxWidth: .infinity).padding(.bottom, 16)
                }
                ForEach(shown, id: \.messageId) { p in
                    HStack(spacing: 0) {
                        Button { onJump(p.messageId) } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                ClText([p.authorName, pinDate(p.orderAt)].compactMap { $0 }.joined(separator: " · "), Cl.Roles.caption, tone: .tertiary, lines: 1)
                                PinPreviewLine(pin: p)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.leading, 14).padding(.trailing, canUnpin ? 0 : 14).padding(.vertical, 8).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        if canUnpin {
                            Button { Task { await unpin(p.messageId) } } label: { ClIconView(icon: .close, size: 16, color: Cl.Colors.muted).frame(width: 48, height: 48).contentShape(Rectangle()) }
                                .buttonStyle(.plain).accessibilityLabel("Unpin message")
                        }
                    }
                }
                if let notice { ClText(notice, Cl.Roles.caption, tone: .warm).padding(.horizontal, 14).padding(.vertical, 8) }
            }
        }
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
        .task(id: open) { if open { Task.detached { Core.shared.engine.ownSyncSurface(surface: "saves") } } }
        .task(id: "\(version)|\(local)") {
            let id = conversationId
            pins = await engineIO { Core.shared.engine.pinnedMessages(conversationId: id) }
        }
    }

    private func unpin(_ id: String) async {
        do {
            if serverId != nil { try await Core.shared.engine.pinChannelMessage(channelId: conversationId, messageId: id, pinned: false) }
            else { try Core.shared.engine.setPinned(id: id, pinned: false) }
            local += 1; notice = nil
        } catch { notice = "Couldn\u{2019}t unpin that message." }
    }

    private func pinDate(_ iso: String) -> String? {
        let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return nil }
        return d.formatted(.dateTime.month(.abbreviated).day().year())
    }
}

/// Desktop ConvRetentionSection: "Local storage", space used, Messages and Attachments each with
/// "Keep for", Reset when the chat has its own windows, and the shorten confirm
/// ("Going Forward" / "Purge Now").
private struct LocalStorageCard: View {
    let conversationId: String
    let outerVersion: Int
    @State private var version = 0
    @State private var confirm: (message: String, attachment: String, label: String)?

    @State private var snap: (ret: ChatRetentionFfi, stats: ChatStorageFfi)?

    /// The retention window and the space used are read off the main thread (a storage scan), then drawn.
    var body: some View {
        Group { if let s = snap { card(s.ret, s.stats) } }
            .task(id: version &* 7919 &+ outerVersion) {
                let id = conversationId
                snap = await engineIO { (Core.shared.engine.chatRetention(conversationId: id), Core.shared.engine.chatStorage(conversationId: id)) }
            }
    }

    private func card(_ ret: ChatRetentionFfi, _ stats: ChatStorageFfi) -> some View {
        let engine = Core.shared.engine
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ClText("Local storage", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                Spacer()
                if ret.isOverride {
                    ClButton("Reset", variant: .ghost, size: .sm, icon: .refresh) {
                        confirm = nil
                        try? engine.setChatRetention(conversationId: conversationId, message: nil, attachment: nil)
                        version += 1
                    }
                }
                ClText("\(formatBytes(Int64(stats.messageBytes + stats.attachmentBytes))) used", Cl.Roles.monoSm, tone: .secondary)
            }
            VStack(alignment: .leading, spacing: 12) {
                entry(.chat, "Messages", "\(Int(stats.messageCount).formatted()) · \(formatBytes(Int64(stats.messageBytes)))") {
                    ClSelect(value: ret.message, onChange: { v in
                        let order = retentionChoices(attachment: false)
                        propose(v, ret.attachment, retentionLabel(choice: v), shorter: (order.firstIndex(of: v) ?? 0) > (order.firstIndex(of: ret.message) ?? 0))
                    }, options: retentionOptions(attachment: false), label: "Keep messages for", fill: true)
                }
                Rectangle().fill(Cl.Colors.border).frame(height: 1)
                entry(.folder, "Attachments", "\(Int(stats.attachmentCount).formatted()) · \(formatBytes(Int64(stats.attachmentBytes)))") {
                    ClSelect(value: ret.attachment, onChange: { v in
                        let order = retentionChoices(attachment: true)
                        propose(ret.message, v, retentionLabel(choice: v), shorter: (order.firstIndex(of: v) ?? 0) > (order.firstIndex(of: ret.attachment) ?? 0))
                    }, options: retentionOptions(attachment: true), label: "Keep attachments for", fill: true)
                }
            }
            .padding(14)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
            if let c = confirm {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 8) {
                        ClIconView(icon: .clock, size: 14, color: Cl.Colors.lume)
                        ClText("Shortening to \(c.label)", Cl.Roles.bodyStrong)
                    }
                    ClText("Existing messages outside this window will be removed on the next sweep, or now.", Cl.Roles.caption, tone: .secondary)
                    HStack(spacing: 8) {
                        ClButton("Going Forward", variant: .ghost, size: .sm) {
                            try? engine.setChatRetention(conversationId: conversationId, message: c.message, attachment: c.attachment)
                            confirm = nil; version += 1
                        }
                        ClButton("Purge Now", variant: .danger, size: .sm) {
                            try? engine.setChatRetention(conversationId: conversationId, message: c.message, attachment: c.attachment)
                            confirm = nil
                            let id = conversationId
                            Task { _ = await engineIO { Core.shared.engine.sweepRetention(conversationId: id) }; version += 1 }
                        }
                    }
                    ClButton("Cancel", variant: .ghost, size: .sm) { confirm = nil }
                }
                .padding(14).frame(maxWidth: .infinity, alignment: .leading)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
            }
        }
    }

    private func propose(_ message: String, _ attachment: String, _ label: String, shorter: Bool) {
        if shorter { confirm = (message, attachment, label) } else {
            try? Core.shared.engine.setChatRetention(conversationId: conversationId, message: message, attachment: attachment)
            version += 1
        }
    }

    private func entry<S: View>(_ icon: ClIcon, _ title: String, _ sub: String, @ViewBuilder select: () -> S) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 11) {
                ClIconView(icon: icon, size: 15, color: Cl.Colors.lume)
                    .frame(width: 30, height: 30)
                    .background(Cl.Colors.lume.opacity(0.12), in: RoundedRectangle(cornerRadius: 9))
                VStack(alignment: .leading, spacing: 0) {
                    ClText(title, Cl.Roles.rowTitle)
                    ClText(sub, Cl.Roles.monoSm, tone: .tertiary)
                }
            }
            HStack(spacing: 8) {
                ClText("Keep for", Cl.Roles.caption, tone: .tertiary)
                select()
            }
        }
    }
}

/// Desktop openExternalLink (external-link-warning): the single validated way out of the app. A CONTENT link (message
/// text, a masked link's `label`, embeds, profiles, presence: all peer-controlled) is https / mailto only and goes through the
/// core's leaving-Cipherline check: trusted (cipherline.chat + the account's Trusted websites) opens now; anything else shows
/// "You're leaving Cipherline" unless Settings → Privacy turned the warning down. `app: true` is ONLY for destinations
/// Cipherline's own code wrote: scheme-checked, no sheet; never pass it anything from a message, embed, profile or presence.
func openExternalLink(_ s: String, app: Bool = false, label: String? = nil) {
    if app {
        guard let u = URL(string: s), let scheme = u.scheme?.lowercased(), ["http", "https"].contains(scheme), u.host?.isEmpty == false else { return }
        UIApplication.shared.open(u); return
    }
    let l = label.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty || $0 == s ? nil : $0 }
    guard let m = Core.shared.engine.leaveLinkCheck(url: LinkGuard.stripHidden(s), label: l) else {
        // Desktop: only https / mailto leave the app (plain http was removed: a downgrade anyone on the network can rewrite).
        if URL(string: s)?.scheme?.lowercased() == "http" { Task { @MainActor in Toasts.show("Only secure (https) links open from Cipherline.") } }
        return
    }
    if m.ask { LeavingCipherline.present(m) } else { sendToShell(m.href) }
}
