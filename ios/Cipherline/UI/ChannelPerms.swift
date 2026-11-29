import SwiftUI

/// Role colours for the thread's server: author names (by user id) and role pills (by role id).
struct ChannelColors { var member: [String: String] = [:]; var role: [String: String] = [:]; var secondary: [String: String] = [:] }
private struct ChannelColorsKey: EnvironmentKey { static let defaultValue = ChannelColors() }
extension EnvironmentValues {
    var channelColors: ChannelColors {
        get { self[ChannelColorsKey.self] }
        set { self[ChannelColorsKey.self] = newValue }
    }
}

/// Desktop: no SEND_MESSAGES = the composer is replaced by the italic reason.
struct ReadOnlyComposer: View {
    var body: some View {
        HStack(spacing: 10) {
            ClIconView(icon: .lock, size: 15, color: Cl.Colors.faint)
            ClText(composerPlaceholder(canSend: false, stagedFiles: false, selfChat: false), Cl.Roles.fieldInput, tone: .tertiary).italic()
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 16).padding(.vertical, 13)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1.5))
        .padding(.horizontal, 10).padding(.vertical, 8)
        .background(Cl.Colors.abyss)
    }
}

/// The amber strips above the composer: rate-limit cooldown, and the EMBED_LINKS warning.
struct ComposerStrips: View {
    let draft: String
    let canEmbed: Bool
    let cooldown: Int
    var body: some View {
        VStack(spacing: 4) {
            if cooldown > 0 {
                HStack(spacing: 6) {
                    ClText("⚡ Slow down", Cl.Roles.caption, tone: .warm)
                    ClText("— you can send again in \(cooldown)s", Cl.Roles.caption, color: Cl.Colors.glow.opacity(0.7))
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12).padding(.vertical, 6)
                .background(Cl.Colors.glow.opacity(0.10), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.glow.opacity(0.2), lineWidth: 1))
                .accessibilityElement(children: .combine)
            }
            if !canEmbed && textHasUrl(text: draft) {
                let copy = noEmbedStrip()
                HStack(spacing: 10) {
                    ClIconView(icon: .lock, size: 14, color: Cl.Colors.glow)
                    VStack(alignment: .leading, spacing: 0) {
                        ClText(copy[0], Cl.Roles.caption, tone: .warm)
                        ClText(copy[1], Cl.Roles.caption, color: Cl.Colors.glow.opacity(0.6))
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12).padding(.vertical, 8)
                .background(Cl.Colors.glow.opacity(0.08), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.glow.opacity(0.2), lineWidth: 1))
            }
        }
        .padding(.horizontal, 10)
    }
}

/// Reactions the server refused or that could not be sent (desktop's red chip + popover).
struct FailedReactionsStrip: View {
    let conversationId: String
    @ObservedObject private var core = Core.shared
    @State private var list: [FailedReactionFfi] = []
    var body: some View {
        VStack(spacing: 4) {
            ForEach(list, id: \.messageId) { f in
                VStack(alignment: .leading, spacing: 4) {
                    ClText("\(f.emoji)  \(f.title)", Cl.Roles.bodyStrong, tone: .careful)
                    if !f.reason.isEmpty { ClText(f.reason, Cl.Roles.caption, tone: .secondary) }
                    HStack(spacing: 8) {
                        ClButton("Retry", size: .sm) { let (m, e) = (f.messageId, f.emoji); Task { await engineIO { try? Core.shared.engine.retryFailedReaction(messageId: m, emoji: e) }; await reload() } }
                        ClButton(f.add ? "Remove" : "Keep", variant: .ghost, size: .sm) { let (m, e) = (f.messageId, f.emoji); Task { await engineIO { Core.shared.engine.discardFailedReaction(messageId: m, emoji: e) }; await reload() } }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12).padding(.vertical, 8)
                .background(Cl.Colors.flash.opacity(0.10), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.flash.opacity(0.35), lineWidth: 1))
            }
        }
        .padding(.horizontal, 10)
        .task(id: conversationId) { await reload() }
        .onReceive(core.events) { e in
            if case let .messagesChanged(ids) = e, ids.contains(conversationId) { Task { await reload() } }
        }
    }

    /// Off the main thread: the core reads the outbox.
    private func reload() async {
        let id = conversationId
        list = await engineIO { Core.shared.engine.failedReactions(conversationId: id) }
    }
}

/// Owner bug 2026-11-17 (Android twin ComposerGates.kt SuggestionGate): after a pick (@mention, #channel, :emoji) the
/// list stayed up because the completed token still matched its own trigger. A pick records the token it wrote (UTF-16);
/// every list stays closed while the trigger at that start is still exactly that token.
enum SuggestionGate {
    private static var start = -1
    private static var token: [UInt16] = []
    static func picked(_ draftAfter: String, at: Int, end: Int) {
        let u = Array(draftAfter.utf16); let a = max(0, min(at, u.count)); let b = max(a, min(end, u.count))
        start = a; token = Array(u[a..<b])
    }
    static func closed(_ draft: String, at: Int) -> Bool {
        guard at == start, !token.isEmpty else { return false }
        let u = Array(draft.utf16)
        return u.count >= at + token.count && Array(u[at..<(at + token.count)]) == token
    }
}

/// The composer's @ list (desktop trigger + ranking, in the core): spaces allowed (32 chars),
/// 10 rows, matches username or server nickname, look-alikes told apart. The trigger is read at the caret (UITextView composer).
struct MentionAutocomplete: View {
    let conversationId: String
    let draft: String
    let caret: Int
    let offered: [MentionableFfi]
    let onPick: (MentionableFfi, String, Int) -> Void
    var body: some View {
        if let trig = mentionTrigger(text: draft, caret: UInt32(min(caret, draft.utf16.count))), !SuggestionGate.closed(draft, at: Int(trig.start)) {
            let rows = Core.shared.engine.mentionRows(conversationId: conversationId, offered: offered, query: trig.query)
            if !rows.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ClText("MEMBERS", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 14).padding(.vertical, 4)
                        ForEach(rows, id: \.pickKey) { r in
                            Button {
                                let token = r.kind == "everyone" ? "@everyone" : r.kind == "here" ? "@here" : "@" + r.label
                                let ins = mentionInsert(text: draft, start: trig.start, end: trig.end, token: token)
                                SuggestionGate.picked(ins.text, at: Int(trig.start), end: Int(ins.caret))
                                onPick(MentionableFfi(kind: r.kind, id: r.id, label: r.label, color: r.color), ins.text, Int(ins.caret))
                            } label: {
                                HStack(spacing: 10) {
                                    if r.kind == "user" { ClAvatar(id: r.id, name: r.primary, size: 26) }
                                    else { ClText("@", Cl.Roles.caption, color: ClTheme.nameColor(r.color) ?? Cl.Colors.lume).frame(width: 26, height: 26).background((Color(hex: r.color ?? "") ?? Cl.Colors.lume).opacity(0.15), in: Circle()) }
                                    VStack(alignment: .leading, spacing: 0) {
                                        ClText(r.kind == "user" ? r.primary : "@" + r.primary, Cl.Roles.body, color: ClTheme.nameColor(r.color) ?? Cl.Colors.text, lines: 1)
                                        if let sub = r.secondary ?? r.hint { ClText(sub, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                                    }
                                    Spacer(minLength: 0)
                                    if r.secondary != nil, let h = r.hint { ClText(h, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                                }
                                .padding(.horizontal, 14).padding(.vertical, 8).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, 6)
                }
                .frame(maxHeight: 240).fixedSize(horizontal: false, vertical: true)
                .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                .padding(.horizontal, 12).padding(.vertical, 4)
            }
        }
    }
}

private extension MentionRowFfi { var pickKey: String { kind + ":" + id + ":" + label } }

/// The full topic (desktop ChannelTopicDialog).
struct ChannelTopicSheet: View {
    let name: String
    let topic: String
    let onClose: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) { ClIconView(icon: .hash, size: 16, color: Cl.Colors.lume); ClText(name, Cl.Roles.modalTitle, lines: 1) }
            ScrollView { Text(topic).font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
            ClButton("Close", variant: .ghost, action: onClose)
        }
        .padding(Cl.Spacing.modalCard)
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

/// The channel's info page (desktop ServerContextPanel + ChannelMessageSearch): topic, search in
/// channel, shared Pinned Messages, and the server's members.
struct ChannelInfoView: View {
    let conversation: ConversationFfi
    let serverId: String
    let serverName: String?
    let topic: String?
    let version: Int
    let onBack: () -> Void
    let onJump: (String) -> Void
    @State private var search = ""
    @State private var topicOpen = false
    // Desktop: search runs over what is loaded on this device; "Search older messages" pulls in the next older page.
    @State private var olderBump = 0
    @State private var loadingOlder = false
    /// Search results and how much of the channel they cover: read off the main thread (the core scans the channel's rows; reaches-start and
    /// gaps are two more queries). They used to run inside `body`, on every state change of this page.
    @State private var hits: [PinnedFfi] = []
    @State private var reachesStart = true
    @State private var noGaps = false
    /// smooth-ios: MANAGE_MESSAGES (Unpin), read on a worker. It was a synchronous core read in `body`: on the main thread in the first frame
    /// of the channel-info swipe-in (the page mounts when the finger starts) and again on every keystroke of the search field. The pins
    /// list starts collapsed and loads its pins off the main thread too, so the answer is in long before a row can show Unpin.
    @State private var canUnpin = false
    var body: some View {
        let _ = version
        let _ = olderBump
        VStack(spacing: 0) {
            ClTopBar(title: "# \(conversation.title ?? "")", subtitle: serverName, onBack: onBack) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    HStack(spacing: 8) {
                        ClIconView(icon: .search, size: 15, color: Cl.Colors.muted)
                        TextField("", text: $search, prompt: Text("Search in channel").foregroundColor(Cl.Colors.faint))
                            .font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                            .accessibilityLabel("Search in channel")
                        if !search.isEmpty { Button { search = "" } label: { ClIconView(icon: .close, size: 14, color: Cl.Colors.muted) }.buttonStyle(.plain).accessibilityLabel("Clear search") }
                    }
                    .padding(.horizontal, 12).padding(.vertical, 10)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 11))
                    .overlay(RoundedRectangle(cornerRadius: 11).stroke(Cl.Colors.border, lineWidth: 1))
                    if !search.trimmingCharacters(in: .whitespaces).isEmpty {
                        HStack(spacing: 8) {
                            ClText(reachesStart && noGaps ? "Searched the whole channel." : "Searching loaded messages only.", Cl.Roles.caption, tone: .tertiary)
                            Spacer()
                            if !reachesStart {
                                ClButton(loadingOlder ? "Loading\u{2026}" : "Search older messages", variant: .ghost, size: .sm, enabled: !loadingOlder) {
                                    loadingOlder = true
                                    Task { _ = try? await Core.shared.engine.syncChannelOlder(serverId: serverId, channelId: conversation.id); olderBump += 1; loadingOlder = false }
                                }
                            }
                        }
                        ClText(hits.isEmpty ? "No messages match" : "\(hits.count) result\(hits.count == 1 ? "" : "s")", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                        ForEach(hits, id: \.messageId) { h in
                            Button { onJump(h.messageId) } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    ClText(h.authorName ?? "", Cl.Roles.caption, tone: .tertiary, lines: 1)
                                    ClText(h.snippet, Cl.Roles.body, lines: 2)
                                }.frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 6).contentShape(Rectangle())
                            }.buttonStyle(.plain)
                        }
                    } else {
                        Button { if !(topic ?? "").isEmpty { topicOpen = true } } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                ClText("Topic", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                                ClText((topic ?? "").isEmpty ? "No topic set" : topic!, Cl.Roles.body, tone: (topic ?? "").isEmpty ? .tertiary : .body, lines: 4)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading).padding(14)
                            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                        }.buttonStyle(.plain)
                        // Desktop "rules in this channel": members are told when the server asks their app to blur / block explicit images here.
                        if let line = ExplicitStore.shared.ruleLine(serverId: serverId, channelId: conversation.id) {
                            VStack(alignment: .leading, spacing: 4) {
                                ClText("Rules in this channel", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                                ClText(line, Cl.Roles.body, tone: .body)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading).padding(14)
                            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                        }
                        PinnedSection(conversationId: conversation.id, version: version, onJump: onJump, serverId: serverId, canUnpin: canUnpin)
                        // The real member list (MemberList.swift): online by hoisted role, Online, Offline; a private channel lists only its viewers.
                        MemberListPanel(serverId: serverId, channelId: conversation.id)
                    }
                }
                .padding(16)
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task(id: "\(version)\u{1}\(olderBump)\u{1}\(search)") {
            let id = conversation.id, q = search
            let blank = q.trimmingCharacters(in: .whitespaces).isEmpty
            let r = await engineIO { () -> ([PinnedFfi], Bool, Bool) in
                let e = Core.shared.engine
                let rs = e.channelReachesStart(channelId: id)
                return (blank ? [] : Array(e.searchMessages(conversationId: id, query: q).prefix(8)), rs, e.channelGaps(channelId: id).isEmpty)
            }
            if Task.isCancelled { return }
            hits = r.0; reachesStart = r.1; noGaps = r.2
        }
        .task(id: version) {
            let sid = serverId, cid = conversation.id
            let can = await engineIO { (Core.shared.engine.channelPermissions(serverId: sid, channelId: cid) & 262_144) != 0 }
            if !Task.isCancelled { canUnpin = can }
        }
        .sheet(isPresented: $topicOpen) { ClPopupHost { ChannelTopicSheet(name: conversation.title ?? "", topic: topic ?? "") { topicOpen = false }.presentationDetents([.medium]) } }
    }
}
