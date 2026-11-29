import PhotosUI
import SwiftUI
import Combine
import UIKit

private enum Mode: Equatable {
    case none
    case reply(MessageFfi)
    case edit(MessageFfi, draftBefore: String)
    static func == (a: Mode, b: Mode) -> Bool {
        switch (a, b) {
        case (.none, .none): return true
        case let (.reply(x), .reply(y)): return x.id == y.id
        case let (.edit(x, _), .edit(y, _)): return x.id == y.id
        default: return false
        }
    }
}

private let page = UInt32(ThreadWindow.pageRows)
private let quickReactions = ["👍", "❤️", "😂", "🎉"]
private func canToggleSave(_ m: MessageFfi) -> Bool { !m.placeholder && ["text", "attachment", "klipy_gif", "server_invite"].contains(m.kind) && m.status != "failed" && m.status != "pending" }
// Imported history is never editable, not even by the importer (the server refuses it too).
private func canEdit(_ m: MessageFfi) -> Bool { m.isMine && m.imported == nil && m.kind == "text" && m.status == "sent" && !m.placeholder && stickerOf(m) == nil }

/// The DM / group thread — docs/inventory/chat-thread.md is the checklist; desktop is the
/// reference. Reads come straight from the local database; the feed is bottom-anchored (a
/// flipped scroll view) and follows new messages only while you are at the bottom.
struct ThreadView: View {
    @Environment(\.dynamicTypeSize) private var dynamicType
    let conversation: ConversationFfi
    var serverId: String? = nil
    var serverName: String? = nil
    let onBack: () -> Void
    @ObservedObject private var core = Core.shared
    @ClReduceMotion private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    /// perf-f: built off screen on a press, before the tap (PageStack `prepared`). While true the page only DRAWS: nothing that acts for the user
    /// (mark read, network refreshes, the open-chat banner state, typing, draft writes) runs until the tap makes it the real open page.
    @Environment(\.pagePrebuilt) private var prebuilt
    /// The page has been the real open page (so its leaving hooks run); a dropped pre-build never was.
    @State private var wentLive = false
    private var live: Bool { !prebuilt }
    private struct LiveKey: Hashable { let id: String; let live: Bool }
    private struct DraftKey: Hashable { let draft: String; let live: Bool }
    @State private var messages: [MessageFfi] = []
    /// perf-2 (written blind): remembers each shown row's stamp so a reload reads only what changed.
    @State private var messagePage = MessagePage()
    /// SRV-089: the channel's first key pull + history fetch is in flight (the key-wait pane holds off while it heals cached placeholders).
    @State private var keyWaitLoading = true
    /// ios-swipe-hitch: the local read has landed (before it `messages` is [] only because it is not read yet: no empty copy then).
    @State private var firstReadDone = false
    /// perf-b: the chat opened on its newest `ThreadWindow.firstRows`; grows to `page` once the push has settled (`growWindow`).
    @State private var windowed = false
    /// perf-b: bumped by every read that replaces `messages` from an event, so a window growth that raced it is dropped.
    @State private var readGen = 0
    /// Messages that arrived (or were sent) while the thread is open: they drift in.
    @State private var arriving: Set<String> = []
    /// Channel "Save for me" (desktop handlePersonalChannelSave / withPersonalChannelSaves): a save
    /// made on another of your devices reads as saved here; toggling records the synced bookmark
    /// (which is also the keep-forever retention save).
    @State private var chanSaved: Set<String> = []
    @State private var reachedStart = false
    @State private var mode: Mode = .none
    @State private var draft = ""
    /// The composer's "^" panel (formatting + attach actions, FormattedText.swift) and the field's selection (UTF-16).
    @StateObject private var fmtPanel = ComposerFormatState()
    @State private var selection = NSRange(location: 0, length: 0)
    @State private var forcedSelection: NSRange?
    @State private var selecting: MessageFfi?
    /// msg-styles: the style picker, for the message being written ("") or to restyle a sent message (its id).
    @State private var cardPickerFor: String?
    /// May a card style be put on a message here (desktop cardStylePostingGate; the server enforces it too)?
    @State private var canStyle = false
    @State private var sheetFor: MessageFfi?
    @State private var confirmDelete: MessageFfi?
    @State private var confirmRemoveEmbed: RemoveEmbedAsk?
    @State private var undelivered: MessageFfi?
    @State private var highlight: String?
    @State private var atBottom = true
    @State private var stickPending = false
    /// "User holds": once a finger has dragged the feed, nothing programmatic may move it (new
    /// messages, read updates, sync, older-page loads) until the user is back at the bottom, taps
    /// jump-to-latest or sends. Mirrors Android's `userHold` (ThreadScreen.kt).
    @State private var userHold = false
    @State private var newestSeen: String?
    @State private var composerFocused = false
    @State private var caret = 0
    @State private var spam: SpamReactionFfi? = nil
    @State private var pasteChip: String? = nil
    /// Playful touches (desktop ChatPane eggs): empty-send crash, write-then-erase, paperclip shrug, hour chime; the one owned placeholder slot.
    @StateObject private var egg = ComposerEggs()
    @State private var selfReacts: [Int64] = []
    @State private var lastDraftCount = 0
    @State private var forcedCaret: Int? = nil
    @State private var groupSettings = false
    @State private var info = false
    @State private var emojiPicker = false
    /// A DM with someone who is no longer a friend (re-checked when friends change).
    @State private var frozen = false
    @State private var peer: PersonFfi?
    @State private var reactPicker: MessageFfi?
    @State private var infoVersion = 0
    @State private var jumpTarget: String?
    @ObservedObject private var pushJump = Push.shared
    @State private var leaving = false
    @State private var staged: [StagedFile] = []
    /// Link previews being built for the message in the composer (docs/handoff/embeds-send.md).
    @StateObject private var linkPreviews = LinkPreviewState()
    @State private var mentionPicks: [MentionableFfi] = []
    /// Who can be @-mentioned here: the other person, the group's members (never you), or in a
    /// server channel @everyone / @here (with the permission), mentionable roles, then members.
    @State private var mentionable: [MentionableFfi] = []
    /// Server channels: the viewer's permission bits (0 = unknown, treated as allowed) and the
    /// messages saved to the server.
    @State private var perms: UInt64 = 0
    @State private var serverSaved: Set<String> = []
    @State private var photoItems: [PhotosPickerItem] = []
    @State private var showPhotos = false
    @State private var showFiles = false
    @State private var showCamera = false
    @State private var lightbox: LightboxItem?
    /// A long message open in the full-screen reader. Hoisted here (like `lightbox`): a cover attached to the lazily built, flipped row is torn down whenever the row is rebuilt.
    @State private var longReader: LongReaderItem?
    @State private var confirmExecutable: MessageFfi?
    @State private var exportItem: ExportItem?
    @State private var notice: String?
    @State private var loadingOlder = false
    // Channel permissions / composer gates (docs/handoff/chat-channel-perms.md).
    @State private var gates = ComposerGatesFfi(canSend: true, canAttach: true, canReact: true, canEmbed: true, canMentionEveryone: false, canManageMessages: false)
    @State private var cooldown = 0
    @State private var everyoneAsk: EveryoneAskFfi?
    @State private var reportFor: MessageFfi?
    @State private var importedSheetFor: MessageFfi?   // discord-claims: "About this author" from the message menu
    @State private var gaps: [HistoryGapFfi] = []
    @State private var channelInfo = false
    @State private var topicOpen = false
    @State private var colors = ChannelColors()
    // desktop-gaps: slowmode / 18+ state and the composer clock (the server enforces it; this holds Send back and counts down).
    @State private var moderation: ChannelModerationFfi?
    @State private var slowLeft: UInt64 = 0
    /// ios-jank: a plain box, NOT @State: this counted every 0.25 s and a @State write re-ran the whole 2 000-line body (and every visible row) four times a second in a server channel.
    private final class TickCounter { var n = 0 }
    @State private var slowTicks = TickCounter()
    private let slowTick = Timer.publish(every: 0.25, on: .main, in: .common).autoconnect()
    private func readSlowmode() { let v = serverId != nil ? core.engine.slowmodeLeftMs(channelId: conversation.id) : 0; if v != slowLeft { slowLeft = v } }
    private func refreshModeration() { moderation = serverId != nil ? core.engine.channelModeration(channelId: conversation.id) : nil; readSlowmode() }
    private let cooldownTick = Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()
    private var topic: String? { serverId.flatMap { sid in core.engine.serverLayout(serverId: sid)?.channels.first { $0.channelId == conversation.id }?.topic } }
    private func refreshGates() { gates = core.engine.composerGates(conversationId: conversation.id); canStyle = core.engine.canStyleMessages(conversationId: conversation.id) }
    private func refreshColors() { if let sid = serverId { colors = ChannelColors(member: core.engine.memberRoleColors(serverId: sid), role: core.engine.roleColors(serverId: sid), secondary: core.engine.memberRoleSecondaryColors(serverId: sid)) } }

    private struct LightboxItem: Identifiable { let m: MessageFfi; let image: UIImage; var id: String { m.id } }
    private struct ExportItem: Identifiable { let url: URL; var id: URL { url } }

    /// perf-b: the first body already has the chat's rows (and the gates that decide the page's shape) when `ThreadPrefetch` has a seed:
    /// the page that slides in is finished, and nothing is read between the tap and its first frame. A miss reads on a worker in `.task`.
    init(conversation: ConversationFfi, serverId: String? = nil, serverName: String? = nil, onBack: @escaping () -> Void) {
        self.conversation = conversation
        self.serverId = serverId
        self.serverName = serverName
        self.onBack = onBack
        if let s = ThreadPrefetch.seed(conversation.id) {
            _messages = State(initialValue: s.rows)
            _firstReadDone = State(initialValue: true)
            _windowed = State(initialValue: true)
            // join-history: a server channel's start is the core's to say (refreshChannelStart), never a local row count.
            _reachedStart = State(initialValue: serverId == nil && ThreadWindow.reachedStart(rows: s.rows.count, asked: ThreadWindow.firstRows))
            _newestSeen = State(initialValue: s.rows.last?.id)
            _gates = State(initialValue: s.gates)
            _canStyle = State(initialValue: s.canStyle)
            _frozen = State(initialValue: s.frozen)
            _peer = State(initialValue: s.peer)
            if let d = s.draft, !d.isEmpty { _draft = State(initialValue: d) }
        }
        // perf-b: a channel's loading flag from what is already here (seeded rows / fetched before), never after the key pull + fetch.
        if serverId != nil, let s = ThreadPrefetch.seed(conversation.id) {
            _keyWaitLoading = State(initialValue: channelOpensLoading(isChannel: true, hasLocalRows: !s.rows.isEmpty))
        }
    }

    /// What this thread leaves behind for its next open (ThreadPrefetch.closed).
    private var leaveSeed: ThreadSeed {
        let kept: String = { if case let .edit(_, before) = mode { return before }; return draft }()
        return ThreadSeed(rows: Array(messages.suffix(ThreadWindow.firstRows)), gates: gates, canStyle: canStyle, frozen: frozen, peer: peer,
                          draft: kept, failedReactions: [])
    }

    /// scroll-perf: memoised (see `FeedMemo`): it was rebuilt, with a date parse per message, on every read, including each row's `onAppear`.
    @State private var feedMemo = FeedMemo()
    private var feed: [FeedItem] { feedMemo.feed(messages: messages, saved: chanSaved, gaps: gaps) }

    private var canAttach: Bool { gates.canAttach }
    private var canPinHere: Bool { serverId != nil && perms & (1 << 18) != 0 }
    private var canSaveToServer: Bool { serverId != nil && perms & (1 << 30) != 0 }
    private func refreshServerSaved() {
        if serverId != nil { serverSaved = Set(core.engine.channelServerSavedIds(channelId: conversation.id)) }
    }
    /// A server-side channel action (pin / save to server): errors show in the notice line.
    private func serverAction(_ f: @escaping () async throws -> Void) {
        Task {
            do { try await f() } catch { notice = errorText(error) }
            refreshServerSaved()
        }
    }

    private func refreshChanSaved() {
        if serverId != nil { chanSaved = Set(core.engine.channelSavedIds(channelId: conversation.id)) }
    }

    private func toggleSave(_ m: MessageFfi) {
        if serverId != nil {
            try? core.engine.setChannelSaved(channelId: conversation.id, messageId: m.id, saved: !m.saved)
            refreshChanSaved()
        } else {
            try? core.engine.setSaved(id: m.id, saved: !m.saved)
        }
    }

    private func execMessage(_ m: MessageFfi) -> String {
        let ext = ((m.attachment?.filename ?? "") as NSString).pathExtension.lowercased()
        return "This is a .\(ext) file: opening it can run a program on your device. Only save it if you trust the sender and were expecting it."
    }

    private var execTitle: String { confirmExecutable.map { "Save “\($0.attachment?.filename ?? "file")”?" } ?? "" }

    private var emptyTitle: String {
        guard serverId != nil else { return "No messages yet" }
        let t = conversation.title ?? ""
        return "#\(t.hasPrefix("#") ? String(t.dropFirst()) : t) is empty"
    }
    private var emptyBody: String {
        if serverId != nil { return "First message sets the tone. It\u{2019}s encrypted either way." }
        if conversation.kind == "group" { return "Everyone here has their own keys. Nothing leaves this phone readable." }
        return "Whatever you send \(conversation.title ?? "them") is encrypted on this phone before it leaves."
    }

    @ViewBuilder private var headerButtons: some View {
                // ios-chrome-pass D (owner 2026-11-20): no lock button in any top bar (it only cycled the "still encrypted." quips).
                // The safety number stays in the header shield (wide headers) and in the profile panel ("Verify safety number").
                if serverId != nil {
                    ClButton(variant: .ghost, size: .sm, icon: .users, iconOnly: true, accessibilityLabel: "Members") { channelInfo = true } // owner 2026-11-17: members icon, not (i)
                } else if conversation.kind == "group" || conversation.kind == "dm" {
                    // Desktop's right panel (chat info).
                    // Desktop's header call buttons: voice, then video. Joins the live call if there is one.
                    // usertest3 (Android twin): on a narrow phone or a large text size four header buttons left
                    // the chat's NAME as "…". Then the header keeps voice + info: video starts from the call's
                    // camera button and the safety shield lives in chat info (and the trust strip).
                    let narrowHeader = isNarrowLayout(dynamicType)
                    if !frozen && !conversation.isSelf {
                        ClButton(variant: .ghost, size: .sm, icon: .phoneCall, iconOnly: true, accessibilityLabel: "Start Voice Call") {
                            CallManager.shared.start(conversationId: conversation.id, title: conversationTitle(conversation), video: false)
                        }
                        if !narrowHeader {
                            ClButton(variant: .ghost, size: .sm, icon: .video, iconOnly: true, accessibilityLabel: "Start Video Call") {
                                // Desktop ChatPane: a free account gets the Pro explainer instead (the server still enforces it at the LiveKit token).
                                if Billing.shared.statusJson != nil && !Core.shared.engine.isPaid() { Billing.shared.promptUpgrade("video_call"); return }
                                CallManager.shared.start(conversationId: conversation.id, title: conversationTitle(conversation), video: true)
                            }
                        }
                    }
                    // The info button is gone (the title opens the panel), so a narrow header has room for the shield again: voice + shield.
                    // dm-status: the header avatar takes ~42 pt; below 400 pt (iPhone X / 13 mini, 375) the shield goes so a DM name keeps
                    // ~13 characters instead of 9. The safety number stays in the profile panel ("Verify safety number") and the trust strip.
                    if !conversation.isSelf && isRoomyHeader(dynamicType) { TrustShield(conversation: conversation, name: conversationTitle(conversation)) }
                    // ios-chrome-pass D: no person / (i) button: the title (with its chevron) opens the same panel.
                }
    }

    /// A DM or group chat: the title opens the side panel (chat info: the profile card / the group's details).
    private var opensPanel: Bool { serverId == nil && (conversation.kind == "group" || conversation.kind == "dm") }

    private var headerTitle: String {
        if conversation.kind == "channel" { return "# \(conversation.title ?? "")" }
        return conversationTitle(conversation)
    }
    private var headerSubtitle: String? {
        if let line = connectionLabel(core.connection) { return line }
        if let serverName { return serverName }
        // Desktop's DM / group header line (ChatPane): "Playing X" for a DM peer who is not offline, "Group Chat" for a group.
        if let p = peer, !p.onMobile, p.status != "offline", let g = p.game { return "Playing \(g)" }
        if serverId == nil && conversation.kind == "group" { return "Group Chat" }
        return nil
    }

    /// dm-status: the other person in a 1:1 DM (not the self chat), whose presence the header avatar shows.
    private var dmPeerId: String? { conversation.kind == "dm" && !conversation.isSelf ? conversation.otherUserId : nil }
    /// Same source as the DM list row (HomeView: friends() with the core's live presence merged in), re-read on every
    /// `.friendsChanged` — the core emits it for user:status_changed and presence snapshots.
    private func readPeer() {
        guard let id = dmPeerId else { peer = nil; return }
        peer = core.engine.friends()?.accepted.first { $0.userId == id }
    }

    /// dm-status (owner 2026-11-20): the header avatar, with the DM list's presence badge (dot / phone / controller) on a DM.
    private var headerAvatar: AnyView? {
        guard serverId == nil, conversation.kind == "dm" || conversation.kind == "group" else { return nil }
        let id = conversation.otherUserId ?? conversation.id
        let name = conversationTitle(conversation)
        if dmPeerId != nil {
            let status = peer?.status ?? "offline"
            return AnyView(ClAvatar(id: id, name: name, size: Cl.Geometry.TopBar.avatar, status: clPresenceOf(status), surface: Cl.Colors.abyss,
                                    onMobile: peer?.onMobile == true, playing: peer?.game != nil && status != "offline"))   // no rings in the DM title bar: ClPresenceStyle.noRings is the default
        }
        return AnyView(ClAvatar(id: id, name: name.replacingOccurrences(of: " (You)", with: ""), size: Cl.Geometry.TopBar.avatar, surface: Cl.Colors.abyss))
    }
    /// Spoken with the title (VoiceOver): the badge is the only place the header shows it. Wording = the DM profile card.
    private var headerStatusLabel: String? {
        guard dmPeerId != nil else { return nil }
        let status = peer?.status ?? "offline"
        switch status {
        case "online", "away", "dnd": return clPresenceOf(status).label + (peer?.onMobile == true ? " · on mobile" : "")
        default: return "Offline"
        }
    }

    private var content1a: some View {
        VStack(spacing: 0) {
            ClTopBar(title: headerTitle, subtitle: headerSubtitle, onBack: onBack,
                     // ui-3 #11: a channel's title shows its topic; no topic = the channel panel.
                     // ios-chrome-pass D: a DM's / group's title (with a chevron) opens its side panel (profile / details).
                     onTitleTap: serverId != nil ? { if let t = topic, !t.isEmpty { topicOpen = true } else { channelInfo = true } }
                        : opensPanel ? { info = true } : nil,
                     titleChevron: opensPanel,
                     titleTapHint: opensPanel ? (conversation.kind == "group" ? "opens details" : "opens profile") : nil,
                     titleLeading: headerAvatar, titleStatus: headerStatusLabel,
                     titleTrailing: moderation.flatMap { m in m.ageRestricted || m.slowmodeSeconds > 0 ? AnyView(ModerationChips(m: m)) : nil }) { headerButtons }
            TrustStrip(conversation: conversation, name: conversationTitle(conversation))
            // ui-3 #11: the topic is NOT in the chat any more — the channel panel has it and the title shows it.
            ScrollViewReader { proxy in
                ZStack(alignment: .bottomTrailing) {
                    // UT-N: a brand-new DM or group was a blank page. Desktop's empty-conversation copy.
                    // CHAT-034: an empty server channel says so too (desktop `emptyChatCopy`), once its first fetch settled.
                    // channel-blank: the first fetch of a channel with nothing on the phone yet shows desktop's spinner (ChatPane), never
                    // a blank page; a device with no key for it gets the key-wait layer instead (the core holds the list, key_wait_pane.rs).
                    // (The key-wait overlay hides this whole feed while it holds the list, so `held` is false here.)
                    let fill = feedFill(empty: messages.isEmpty, isChannel: serverId != nil, loading: keyWaitLoading && !ChannelSyncMemo.has(conversation.id), held: false, firstReadDone: firstReadDone)
                    if fill == .spinner {
                        ProgressView().progressViewStyle(.circular).tint(Cl.Colors.lume)
                            .frame(maxWidth: .infinity, maxHeight: .infinity).accessibilityLabel("Loading messages")
                    }
                    if fill == .empty {
                        ClEmptyState(title: emptyTitle, body_: emptyBody) { EmptyView() }
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            Color.clear.frame(height: 8).id("bottom")
                                .onAppear { atBottom = true; userHold = false }.onDisappear { atBottom = false }
                            ForEach(feed) { item in ClTracked {
                                Group {
                                    switch item {
                                    case let .divider(label, _): DateDivider(label: label)
                                    case let .row(m, header, run): row(m, header: header, run: run, proxy: proxy)
                                    case let .gap(g): if let sid = serverId { HistoryGapRowView(serverId: sid, channelId: conversation.id, gap: g) }
                                    }
                                }
                                .modifier(ArrivalDrift(active: arriving.contains(item.id)))
                                .scaleEffect(x: 1, y: -1)
                                .onAppear { FeedActivity.noteRowAppeared(); if item.id == feed.last?.id { loadOlder() } }
                            }}
                            if reachedStart, serverId != nil, !messages.isEmpty { StartOfChatNote(title: conversation.title).scaleEffect(x: 1, y: -1) }
                        }
                    }
                    .scaleEffect(x: 1, y: -1)
                    .scrollDismissesKeyboard(.interactively)
                    // The "^" panel open: a tap on the feed closes it (like a tap outside any popup).
                    .simultaneousGesture(TapGesture().onEnded { if fmtPanel.open { fmtPanel.close() } })
                    // A finger on the feed takes it away from every programmatic scroll below.
                    // smooth-ios: only a drag that moves the FEED (more vertical than sideways). A swipe-back / swipe-to-info also starts on the feed;
                    // its first 6 pt wrote this `@State` and re-evaluated this whole view's body in the first frame of the page swipe (the
                    // start hitch), and an aborted swipe-back left the feed "held" (new messages stopped following). Written once per hold.
                    .simultaneousGesture(DragGesture(minimumDistance: 6).onChanged { v in
                        if !userHold && abs(v.translation.height) > abs(v.translation.width) { userHold = true }
                    })
                    // Owner rule O2: swipe right-to-left anywhere in the chat opens its info page — the
                    // `opener` pushes below: the page follows the finger in (PageStack.swift).
                    // From chat info's Shared browser: scroll to that message and flash it.
                    // A tapped banner lands on the message it announced (waits a beat for the feed to lay out).
                    .onReceive(pushJump.$jumpRequest) { req in
                        guard let req, req.0 == conversation.id else { return }
                        pushJump.jumpRequest = nil
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { jumpTarget = req.1 }
                    }
                    .onChange(of: jumpTarget) { target in
                        guard let target else { return }
                        jumpTarget = nil
                        // Older than what is loaded (a pin, a search hit): load back to it first.
                        if !messages.contains(where: { $0.id == target }) {
                            guard let depth = core.engine.messageDepth(conversationId: conversation.id, messageId: target) else {
                                notice = "That message is no longer on this phone."
                                return
                            }
                            messages = core.engine.messages(conversationId: conversation.id, beforeOrderAt: nil, limit: depth + 10)
                            readGen &+= 1; windowed = false   // perf-b: deeper than the open window; a pending growth must not cut it back
                            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { jumpTarget = target }
                            return
                        }
                        FrameRateBoost.shared.pulse(Double(Cl.Timings.glide) / 1000); withAnimation(reduceMotion ? nil : .cl(Cl.Easings.glide, Cl.Timings.glide)) { proxy.scrollTo(target, anchor: .center) }
                        highlight = target
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.8) { if highlight == target { highlight = nil } }
                    }
                    // ios-120-all: the programmatic glides below (follow a new message, jump to a message / latest) pulse the full-rate booster
                    // for their length: no finger is down, so nothing else asks ProMotion for 120 Hz while they run.
                    .onChange(of: messages.map(\.id)) { _ in
                        // Only a NEWER message may follow; an older page prepended above must never move the feed.
                        let newest = messages.last?.id
                        let hasNew = newest != newestSeen
                        newestSeen = newest
                        if hasNew && ((atBottom && !userHold) || stickPending) {
                            // Read only while the user can see it (desktop gates on window focus); in the background a chat left
                            // open counts its new messages as unread (ios-verify-fixes #8, BadgePlan.readsOnArrival).
                            if live, BadgePlan.readsOnArrival(appActive: UIApplication.shared.applicationState == .active, sceneActive: scenePhase == .active, followingLatest: true) { core.engine.markRead(conversationId: conversation.id) }
                            stickPending = false
                            FrameRateBoost.shared.pulse(Double(Cl.Timings.glide) / 1000); withAnimation(reduceMotion ? nil : .cl(Cl.Easings.glide, Cl.Timings.glide)) { proxy.scrollTo("bottom", anchor: .top) }
                        }
                    }
                    if !atBottom {
                        JumpToLatest { userHold = false; FrameRateBoost.shared.pulse(Double(Cl.Timings.glide) / 1000); withAnimation(reduceMotion ? nil : .cl(Cl.Easings.glide, Cl.Timings.glide)) { proxy.scrollTo("bottom", anchor: .top) } }
                            // Just above the composer (the feed's bottom edge), as on desktop.
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom).padding(.bottom, 12)
                            .transition(.scale(scale: 0.92, anchor: .bottom).combined(with: .opacity))
                    }
                }
                .animation(.cl(Cl.Easings.decelerate, Cl.Timings.menuIn), value: atBottom)
            }
            // SRV-089: the staged "getting this channel's keys" layer replaces the feed while it waits; one banner once it gives up.
            .modifier(KeyWaitPaneOverlay(serverId: serverId, channelId: conversation.id, loading: keyWaitLoading))
            TypingLine(conversationId: conversation.id)
            if frozen {
                // Desktop: a DM with someone who is no longer your friend keeps its history but
                // cannot be written in — the composer becomes this note.
                HStack(spacing: 10) {
                    ClIconView(icon: .removeFriend, size: 16, color: Cl.Colors.faint)
                    (Text("You are no longer friends with ") + Text(conversationTitle(conversation)).foregroundColor(Cl.Colors.muted).fontWeight(.semibold) + Text(". Send a friend request to message again."))
                        .font(.custom("Nunito-Regular", size: 13)).foregroundStyle(Cl.Colors.faint)
                }
                .padding(.horizontal, 18).padding(.vertical, 14)
                .frame(maxWidth: .infinity)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.bright.opacity(0.06), lineWidth: 1))
                .padding(12)
            } else {
                MentionAutocomplete(conversationId: conversation.id, draft: draft, caret: caret, offered: mentionable) { pick, text, newCaret in
                    forcedCaret = newCaret; draft = text
                    if ["user", "role"].contains(pick.kind) && !mentionPicks.contains(where: { $0.kind == pick.kind && $0.id == pick.id }) { mentionPicks.append(pick) }
                }
                if let serverId {
                    ChannelRefPicker(draft: String(draft.utf16Prefix(caret)), serverId: serverId) { name, id, start in
                        let ins = "#" + name + " "
                        forcedCaret = start + ins.utf16.count
                        draft = String(draft.utf16Prefix(start)) + ins + String(draft.utf16Suffix(from: caret))
                        core.engine.noteChannelPick(conversationId: conversation.id, name: name, channelId: id)
                    }
                }
                EmojiSuggestions(draft: String(draft.utf16Prefix(caret)), serverId: serverId, serverName: serverName) { start, id, glyph in
                    // A picked custom emoji resolves to the picked id at send (not by name).
                    if glyph.hasPrefix(":") { core.engine.noteEmojiPick(conversationId: conversation.id, name: glyph.trimmingCharacters(in: CharacterSet(charactersIn: ": ")), emojiId: id) }
                    forcedCaret = start + glyph.utf16.count
                    draft = String(draft.utf16Prefix(start)) + glyph + String(draft.utf16Suffix(from: caret))
                }
                ReactionFailureWatcher(conversationId: conversation.id)
                SlowmodeStrip(leftMs: slowLeft)
                ComposerStrips(draft: draft, canEmbed: gates.canEmbed, cooldown: cooldown)
                if !gates.canSend { ReadOnlyComposer() } else { KeyWaitGate(conversationId: conversation.id, isChannel: serverId != nil, draft: draft) { composer } }
            }
        }
        .abyssSnow()
        .environment(\.channelColors, colors)
        .onReceive(cooldownTick) { _ in let c = Int(core.engine.sendCooldownSecs()); if c != cooldown { cooldown = c } }
        .task(id: conversation.id) { await openGates() }
        // Slowmode clock: every tick while it runs, once a second while the channel has a slowmode that applies to you.
        .onReceive(slowTick) { _ in
            guard serverId != nil else { return }
            slowTicks.n &+= 1
            if slowLeft > 0 || ((moderation?.effectiveSeconds ?? 0) > 0 && slowTicks.n % 4 == 0) { readSlowmode() }
        }
        .onReceive(core.events) { e in if case .serversChanged = e { refreshModeration() } }
        .alert(everyoneAsk?.title ?? "", isPresented: Binding(get: { everyoneAsk != nil }, set: { if !$0 { everyoneAsk = nil } }), presenting: everyoneAsk) { a in
            Button("Cancel", role: .cancel) {}
            Button(a.confirm) { send(everyoneConfirmed: true) }
        } message: { a in Text(a.message) }
        .sheet(item: Binding(get: { importedSheetFor.map(IdBox.init) }, set: { importedSheetFor = $0?.m })) { box in ClPopupHost {
            if let imp = box.m.imported { ImportedAuthorSheet(v: imp, serverId: serverId) { importedSheetFor = nil } }
        } }
        .sheet(item: Binding(get: { reportFor.map(IdBox.init) }, set: { reportFor = $0?.m })) { box in ClPopupHost {
            let m = box.m
            let snippet = m.klipy != nil ? "[KLIPY GIF\(m.klipy?.title.map { ": \($0)" } ?? "")]" : reportSnippet(kind: m.kind, text: m.bodyText, filename: m.attachment?.filename, sentAt: m.sentAt)
            // An imported message is reported against the person who imported it (the server stamps the report with the import).
            let target = m.imported?.importerUserId ?? m.authorUserId ?? ""
            ReportSheet(userId: target, username: m.imported != nil ? (core.engine.userName(userId: target) ?? "the person who imported this") : (m.authorName ?? "this user"), snippet: snippet, messageId: m.id, onDone: { reportFor = nil })
        } }
        .clPush(isPresented: $channelInfo, opener: serverId != nil) {
            if let sid = serverId {
                ChannelInfoView(conversation: conversation, serverId: sid, serverName: serverName, topic: topic, version: infoVersion,
                                onBack: { channelInfo = false },
                                onJump: { id in channelInfo = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { jumpTarget = id } })
            }
        }
        .sheet(isPresented: $topicOpen) { ClPopupHost { ChannelTopicSheet(name: conversation.title ?? "", topic: topic ?? "") { topicOpen = false }.presentationDetents([.medium]) } }
        .sheet(isPresented: $emojiPicker) { ClPopupHost {
            EmojiPickerSheet(serverId: serverId, onGif: !(canAttach && gates.canSend) ? nil : { g in _ = try? core.engine.sendKlipyGif(conversationId: conversation.id, gif: g); emojiPicker = false },
                             onGifFile: !(canAttach && gates.canSend) ? nil : { data, name, mime in
                // A saved GIF file goes out as an attachment (desktop GifPicker handleSelectSaved).
                emojiPicker = false; stickPending = true; userHold = false
                let dst = Staging.outgoing.appendingPathComponent(UUID().uuidString)
                do { try data.write(to: dst); _ = try core.engine.queueAttachment(conversationId: conversation.id, localPath: dst.path, filename: name, mime: mime) }
                catch { notice = "Couldn’t attach \(name)." }
            }, onSticker: !(gates.canSend && !frozen) ? nil : { t in
                // Desktop handleSendSticker: one tap sends; a reply in progress carries it as a reply.
                let replyTo: String? = { if case .reply(let r) = mode { return r.id }; return nil }()
                emojiPicker = false
                Task {
                    do { _ = try await core.engine.sendSticker(conversationId: conversation.id, source: t.kind, id: t.id, serverId: t.serverId, name: t.name, replyToId: replyTo); if replyTo != nil { mode = .none } }
                    catch { notice = errorText(error) }
                }
            }) { _, glyph in
                if let (n, id) = PersonalEmojis.parseToken(glyph) { core.engine.noteEmojiPick(conversationId: conversation.id, name: n, emojiId: id) }
                let ins = PersonalEmojis.composerInsert(glyph)
                let p = min(caret, draft.utf16.count)
                forcedCaret = p + ins.utf16.count
                draft = String(draft.utf16Prefix(p)) + ins + String(draft.utf16Suffix(from: p)); emojiPicker = false
            }
                .presentationDetents([.medium, .large])
        } }
        .sheet(item: Binding(get: { selecting.map(IdBox.init) }, set: { selecting = $0?.m })) { box in ClPopupHost {
            SelectTextSheet(text: box.m.bodyText ?? "").presentationDetents([.medium, .large])
        } }
        .sheet(item: Binding(get: { cardPickerFor.map(StringBox.init) }, set: { cardPickerFor = $0?.s })) { box in ClPopupHost {
            let restyle = box.s.isEmpty ? nil : messages.first { $0.id == box.s }
            CardStylePickerSheet(conversationId: conversation.id, current: restyle != nil ? restyle?.cardStyle : fmtPanel.card.style,
                                 title: restyle == nil ? "Style this message" : (restyle?.cardStyle != nil ? "Edit style" : "Add a style"),
                                 // The tiles preview your own words: the draft, or the message being restyled.
                                 sample: restyle.map { $0.bodyRaw ?? $0.bodyText ?? "" } ?? draft,
                                 onPick: { json in
                                     if let r = restyle {
                                         // Restyle: an edit carrying the new card style and the message's own text, font and size.
                                         let st = messageStyle(contentJson: r.contentJson)
                                         if json != r.cardStyle { do { try core.engine.editMessageCarded(id: r.id, text: r.bodyRaw ?? "", font: st.font, size: st.size, cardTouched: true, cardStyleJson: json) } catch { notice = errorText(error) } }
                                     } else {
                                         fmtPanel.card.set(json, conversationId: conversation.id)
                                         // ios-chrome-pass F: picking a style for the message being written goes straight to typing it
                                         // (keyboard up) once the sheet has gone; a cleared style (nil) leaves the keyboard alone.
                                         if json != nil { DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { focusComposer() } }
                                     }
                                 }, onDismiss: { cardPickerFor = nil })
        } }
        .sheet(item: Binding(get: { reactPicker.map(IdBox.init) }, set: { reactPicker = $0?.m })) { box in ClPopupHost {
            EmojiPickerSheet(serverId: serverId) { _, glyph in
                let mine = box.m.reactions.contains { $0.emoji == glyph && $0.mine }
                react(box.m.id, glyph, !mine); reactPicker = nil
            }.presentationDetents([.medium, .large])
        } }
        .task(id: LiveKey(id: conversation.id, live: live)) {
            guard live else { return }
            FeedActivity.arm()
            let engine = core.engine, cid = conversation.id
            // perf-b: nothing in here runs on the main thread any more: this task starts in the push's first frames.
            if !firstReadDone {
                // ThreadPrefetch had no seed: the first window from a running warm or a worker read (the feed draws nothing until then).
                let rows = await ThreadPrefetch.firstRows(cid)
                if !firstReadDone {
                    messages = rows
                    firstReadDone = true
                    windowed = true
                    reachedStart = serverId == nil && ThreadWindow.reachedStart(rows: rows.count, asked: ThreadWindow.firstRows)
                }
            }
            // perf-b: local rows are the final state now; the pull + fetch below only refresh it.
            if keyWaitLoading, serverId != nil, !channelOpensLoading(isChannel: true, hasLocalRows: !messages.isEmpty) { keyWaitLoading = false }
            if serverId != nil { let ids = Set(await engineIO { engine.channelSavedIds(channelId: cid) }); if ids != chanSaved { chanSaved = ids } }
            // A thread rebuilt while the app is in the background must not read it; the scene-phase handler reads on return.
            if BadgePlan.readsOnOpen(appActive: UIApplication.shared.applicationState == .active) { Task.detached(priority: .userInitiated) { engine.markRead(conversationId: cid) } }
            if let sid = serverId {
                // A server channel: keys first (they may have arrived while away), then history. channel-blank: but never more than
                // keyFirstSeconds behind the key pull. A fresh sign-in's pull can take a minute (hundreds of envelopes, or another pull
                // holding the server's pull lock) and the thread sat blank until it ended; the page that lands first heals by itself when
                // the keys install (heal_channel_placeholders + the channelKeysChanged re-sync).
                // perf-b: the last page is already on screen (seed or the read above) before any of this waits on the network.
                let (pm, mn) = await engineIO { (engine.channelPermissions(serverId: sid, channelId: cid), engine.mentionables(serverId: sid, channelId: cid)) }
                perms = pm; mentionable = mn
                let pull = Task { _ = try? await engine.pullChannelKeys(serverId: sid) }
                await awaitAtMost(keyFirstSeconds, pull)   // stops waiting; the pull itself runs on
                _ = try? await core.engine.syncChannel(serverId: sid, channelId: conversation.id, beforeId: nil)
                // Read what the fetch stored BEFORE the loading flag drops, so the empty-channel copy never flashes over a page that just arrived.
                if messages.isEmpty {
                    let rows = await messagePage.readAsync(engine, conversationId: cid, before: nil, limit: page, held: [])
                    if messages.isEmpty { messages = rows; windowed = false }
                }
                refreshChannelStart()
                keyWaitLoading = false
                if let stored = ChannelSyncMemo.remember(conversation.id) { Task.detached(priority: .utility) { try? engine.setSetting(key: ChannelSyncMemo.settingKey, value: stored) } }
                try? await core.engine.refreshRoster(serverId: sid)
                refreshColors()
                mentionable = core.engine.mentionables(serverId: sid, channelId: conversation.id)
                try? await core.engine.refreshChannelPins(channelId: conversation.id)
                refreshServerSaved()
            } else {
                try? await core.engine.refreshMembers(conversationId: conversation.id)
                let me = core.me
                if conversation.kind == "group" {
                    mentionable = ((try? await core.engine.groupMembers(conversationId: conversation.id)) ?? [])
                        .filter { $0.userId != me }.map { MentionableFfi(kind: "user", id: $0.userId, label: $0.username, color: nil) }
                } else if let other = conversation.otherUserId {
                    mentionable = [MentionableFfi(kind: "user", id: other, label: core.engine.userName(userId: other) ?? conversation.title ?? "them", color: nil)]
                }
            }
        }
        .onChange(of: scenePhase) { p in if live, p == .active { core.engine.markRead(conversationId: conversation.id) } }
        // Desktop's typing signal: start while composing (throttled in the core), stop after
        // 3 s idle, on send (the draft empties) and on leaving. DMs, groups and server channels.
        .task(id: DraftKey(draft: draft, live: live)) {
            guard live else { return }
            if draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { core.engine.setTyping(conversationId: conversation.id, active: false); return }
            core.engine.setTyping(conversationId: conversation.id, active: true)
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            if !Task.isCancelled { core.engine.setTyping(conversationId: conversation.id, active: false) }
        }
        .onDisappear { if wentLive { core.engine.setTyping(conversationId: conversation.id, active: false) } }
        // No banner for the conversation on screen; the one already up goes away.
        .onAppear { if live { goLive() } }
        .onChange(of: live) { now in if now { goLive() } }
        .onDisappear { if wentLive, Push.shared.activeConversation == conversation.id { Push.shared.activeConversation = nil } }
        .task(id: conversation.id) {
            // perf-b: off the main thread (it ran in the push's first frames); the seed already decided the shape when there was one.
            let engine = core.engine, cid = conversation.id, peerId = dmPeerId
            let (f, p) = await engineIO { (engine.dmFrozen(conversationId: cid), peerId.flatMap { id in engine.friends()?.accepted.first { $0.userId == id } }) }
            if f != frozen { frozen = f }
            if p?.userId != peer?.userId || p?.status != peer?.status || p?.onMobile != peer?.onMobile || (p?.game == nil) != (peer?.game == nil) { peer = p }
        }
        // perf-b: the first window (newest `ThreadWindow.firstRows`) grows to the full page once the push has settled, read off the main
        // thread; the rows land ABOVE the reader in the bottom-anchored feed, so nothing on screen moves.
        .task(id: LiveKey(id: conversation.id, live: live)) { if live { await growWindow() } }
        .onDisappear { if wentLive { ThreadPrefetch.closed(conversation.id, seed: leaveSeed) } }
        .onReceive(core.events) { e in
            if case .friendsChanged = e { frozen = core.engine.dmFrozen(conversationId: conversation.id); readPeer() }
            if case .serversChanged = e { refreshGates() }
            if case let .channelKeysChanged(ids) = e, live, ids.contains(conversation.id), let sid = serverId {
                Task { _ = try? await core.engine.syncChannel(serverId: sid, channelId: conversation.id, beforeId: nil) }
            }
            if case let .ownDataChanged(slot) = e, slot == "personal_saves" { refreshChanSaved() }
            if case let .messagesChanged(ids) = e, ids.contains(conversation.id) {
                refreshChanSaved(); refreshServerSaved()
                let known = Set(messages.map(\.id))
                let fresh = messagePage.readWindow(core.engine, conversationId: conversation.id, held: messages)
                if !known.isEmpty { for m in fresh where !known.contains(m.id) { arriving.insert(m.id) } }
                messages = fresh; messagePage.retain(fresh)
                // readWindow reads at least a full page: the open window has grown (a growth read that raced this one is dropped).
                readGen &+= 1; windowed = false; if !firstReadDone { firstReadDone = true }
                if serverId != nil { gaps = core.engine.channelGaps(channelId: conversation.id); refreshChannelStart() }
                infoVersion += 1
            }
        }
    }

    private var content0: some View {
        content1a
        .sheet(item: Binding(get: { sheetFor.map(IdBox.init) }, set: { sheetFor = $0?.m })) { box in ClPopupHost {
            MessageSheet(m: box.m, canReact: !frozen && gates.canReact, canReply: !frozen && gates.canSend, canDelete: !frozen && (box.m.isMine || gates.canManageMessages),
                         canReport: !box.m.isMine && (box.m.imported?.importerUserId ?? box.m.authorUserId) != nil && !box.m.placeholder && ["text", "attachment", "klipy_gif", "server_invite"].contains(box.m.kind),
                         aboutImported: box.m.imported.flatMap { $0.claimedUserId == nil ? { sheetFor = nil; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { importedSheetFor = box.m } } : nil },
                         close: { sheetFor = nil }, actions: actions(for: box.m))
                .presentationDetents([.medium, .large])
        } }
        .alert("Remove embed?", isPresented: Binding(get: { confirmRemoveEmbed != nil }, set: { if !$0 { confirmRemoveEmbed = nil } }), presenting: confirmRemoveEmbed) { ask in
            Button("Remove", role: .destructive) {
                do { try core.engine.removeEmbed(messageId: ask.m.id, url: ask.url) } catch { notice = errorText(error) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("The preview of this link is removed for everyone. The link stays in your message.") }
        .alert(deleteConfirm(isOwn: confirmDelete?.isMine ?? true).title, isPresented: Binding(get: { confirmDelete != nil }, set: { if !$0 { confirmDelete = nil } }), presenting: confirmDelete) { m in
            Button(deleteConfirm(isOwn: m.isMine).confirm, role: .destructive) {
                do { try core.engine.deleteMessage(id: m.id) } catch { notice = errorText(error) }
                if case let .edit(e, before) = mode, e.id == m.id { draft = before; mode = .none }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("It will be removed for everyone in this chat.") }
        .confirmationDialog("Message not delivered", isPresented: Binding(get: { undelivered != nil }, set: { if !$0 { undelivered = nil } }), titleVisibility: .visible, presenting: undelivered) { m in
            Button("Retry") { try? core.engine.retryMessage(id: m.id) }
            Button("Discard", role: .destructive) { try? core.engine.discardMessage(id: m.id) }
            // CHAT-026 (desktop undeliveredSend.ts): Retry / Discard / Copy Text. iOS twin, written blind.
            if let t = m.bodyText, !t.isEmpty { Button("Copy Text") { UIPasteboard.general.string = t } }
        } message: { m in
            // calls-polish #4: the action sheet covers the bottom of the thread — where a failed
            // message usually is — so it quotes the message it is about.
            let quote = (m.bodyText.map { formatPlain(text: $0) } ?? m.attachment?.filename).map { $0.count > 120 ? String($0.prefix(120)) + "\u{2026}" : $0 }
            Text((quote.map { "\u{201C}\($0)\u{201D}\n" } ?? "") + (core.engine.sendFailureReason(id: m.id) ?? "Couldn\u{2019}t send"))
        }
        .alert(execTitle, isPresented: Binding(get: { confirmExecutable != nil }, set: { if !$0 { confirmExecutable = nil } }), presenting: confirmExecutable) { m in
            Button("Cancel", role: .cancel) {}
            Button("Save anyway") { startSave(m, confirmed: true) }
        } message: { m in
            Text(execMessage(m))
        }
    }

    private var content1: some View { content0 }

    private var content: some View {
        content1
        .environment(\.openLongReader) { longReader = $0 }
        .fullScreenCover(item: $longReader) { it in
            LongMessageReader(raw: it.raw, sender: it.sender, subtitle: it.subtitle, contentJson: it.contentJson) { longReader = nil }.environment(\.cardInk, nil)
        }
        .fullScreenCover(item: $lightbox) { item in
            ImageLightbox(preview: item.image, messageId: item.m.id, filename: item.m.attachment?.filename ?? "image", onClose: { lightbox = nil }, onSave: { startSave(item.m) })
                .background(ClearBackground())
        }
        #if DEBUG
        // nav-ios: scripted measurement (DevFrameMeter `nav emoji|emoji-close|lightbox|lightbox-close`), the same state a tap writes.
        .onReceive(NotificationCenter.default.publisher(for: DevFrameMeter.threadAction)) { n in
            switch n.object as? String {
            case "emoji": emojiPicker = true
            case "emoji-close": emojiPicker = false
            case "lightbox": if let m = messages.last(where: { $0.attachment?.mime.hasPrefix("image/") == true }) { lightbox = LightboxItem(m: m, image: DevFrameMeter.previewImage) }
            case "lightbox-close": lightbox = nil
            default: break
            }
        }
        #endif
        .sheet(item: $exportItem) { item in ClPopupHost {
            SaveExporter(url: item.url) { try? FileManager.default.removeItem(at: item.url.deletingLastPathComponent()); exportItem = nil }
        } }
        .clPush(isPresented: $info, opener: conversation.kind == "dm" || conversation.kind == "group") {
            ChatInfoView(conversation: conversation, version: infoVersion,
                         onBack: { info = false },
                         onJump: { id in info = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { jumpTarget = id } },
                         onGroupSettings: { info = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { groupSettings = true } },
                         onCloseOrLeave: { info = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { leaving = true } })
        }
        .sheet(isPresented: $groupSettings) { ClPopupHost {
            GroupSettingsSheet(conversation: conversation, onDismiss: { groupSettings = false }, onLeave: { groupSettings = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { leaving = true } })
        } }
        .sheet(isPresented: $leaving) { ClPopupHost {
            CloseChatSheet(conversation: conversation, onDismiss: { leaving = false }, onDone: { leaving = false; onBack() }).clHugSheet()
        } }
    }

    var body: some View {
        content
        .photosPicker(isPresented: $showPhotos, selection: $photoItems, matching: .any(of: [.images, .videos]))
        .onChange(of: photoItems) { items in
            guard !items.isEmpty else { return }
            photoItems = []
            Task { var got: [StagedFile] = []; for i in items { if let f = await Staging.fromPhoto(i), let p = await Staging.prepared(f, onRefuse: { notice = $0 }) { got.append(p) } }; stageFiltered(got) }
        }
        .fullScreenCover(isPresented: $showCamera) {
            CameraPicker { img in if let f = stageImage(img, prefix: "photo") { Task { if let p = await Staging.prepared(f, onRefuse: { notice = $0 }) { staged.append(p) } } } }.ignoresSafeArea()
        }
        .modifier(DraftSync(conversationId: conversation.id, draft: $draft, editing: isEditing, draftBefore: { if case let .edit(_, before) = mode { return before }; return "" }(), live: live))
        .modifier(CallRowsRefresh(conversationId: conversation.id, hasActive: messages.contains { $0.call?.state == "active" }, live: live))
        .onAppear {
        }
        .fileImporter(isPresented: $showFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case let .success(urls) = result {
                let files: [StagedFile] = urls.compactMap { Staging.fromFile($0) }
                Task { var done: [StagedFile] = []; for f in files { if let p = await Staging.prepared(f, onRefuse: { notice = $0 }) { done.append(p) } }; stageFiltered(done) }
            }
        }
        .overlay(alignment: .bottom) {
            // The notice toast rises in and fades away (tokens toastIn / toastOut).
            ZStack {
                if let notice {
                    ClText(notice, Cl.Roles.rowSub)
                        .padding(.horizontal, 14).padding(.vertical, 10)
                        .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
                        .swipeAwayNotice { self.notice = nil }
                        .padding(.bottom, 96)
                        .transition(.asymmetric(insertion: .move(edge: .bottom).combined(with: .opacity).animation(.cl(Cl.Easings.decelerate, Cl.Timings.toastIn)),
                                                removal: .opacity.animation(.cl(Cl.Easings.standard, Cl.Timings.toastOut))))
                        .task(id: notice) { try? await Task.sleep(nanoseconds: 2_600_000_000); if self.notice == notice { self.notice = nil } }
                }
            }
            .animation(.cl(Cl.Easings.decelerate, Cl.Timings.toastIn), value: notice)
        }
    }

    /// A20: decrypt into a temp file named with the sanitized filename, hand it to the save sheet,
    /// delete it when the sheet closes. Executables ask first (mobile security review F1).
    private func startSave(_ m: MessageFfi, confirmed: Bool = false) {
        guard let a = m.attachment else { return }
        if a.executable && !confirmed { confirmExecutable = m; return }
        Task {
            do {
                let dir = FileManager.default.temporaryDirectory.appendingPathComponent("export-\(UUID().uuidString)")
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let url = dir.appendingPathComponent(a.filename)
                try await core.engine.exportMedia(messageId: m.id, destPath: url.path)
                lightbox = nil
                exportItem = ExportItem(url: url)
            } catch { notice = "Couldn’t save the file. \(errorText(error))" }
        }
    }

    private func copyImage(_ m: MessageFfi) {
        Task {
            if let d = try? await core.engine.fetchMedia(messageId: m.id), let img = ImageGuard.image(d, maxSide: 8192) { UIPasteboard.general.image = img }   // security-3: a received picture can declare any size
            else { notice = "Couldn’t copy the image." }
        }
    }

    private struct IdBox: Identifiable { let m: MessageFfi; var id: String { m.id } }
    private struct StringBox: Identifiable { let s: String; var id: String { s } }

    /// Tap on the quote above a reply (desktop: jumpToMessage). The reply's reference can be an alias of the
    /// original's row id (a channel server id, a client_msg_id), so the core resolves it (`replyToTargetId`).
    /// Not on the phone: a server channel pages older history in from the relay until the original turns up;
    /// a DM keeps nothing server-side, so it is simply gone. Never silent.
    private func jumpToReply(_ m: MessageFfi) {
        guard let ref = m.replyToId else { return }
        if m.replyToState == "deleted" { notice = "That message was deleted."; return }
        if let t = m.replyToTargetId { jumpTarget = t; return }
        guard let sid = serverId else { notice = "The original message is no longer on this phone."; return }
        Task {
            var target: String?
            var pages = 0
            while target == nil, pages < 40 {
                guard let got = try? await core.engine.syncChannelOlder(serverId: sid, channelId: conversation.id) else { break }
                pages += 1
                target = core.engine.replyTargetId(conversationId: conversation.id, reference: ref)
                if got == 0 { break }
            }
            if let target { jumpTarget = target } else { notice = "That message is no longer available in this channel." }
        }
    }

    /// perf-b: see `ThreadWindow`. Waits for the push to settle (never delays it), then reads the page on a worker.
    /// What the page did on appear, now on becoming the real open page (at once for a normal open, at the tap for a pre-built one).
    private func goLive() {
        guard !wentLive else { return }
        wentLive = true
        Push.shared.activeConversation = conversation.id; Push.shared.dismiss(conversation.id)
        ThreadPrefetch.opened(conversation.id)
    }

    private func growWindow() async {
        try? await Task.sleep(nanoseconds: UInt64((ClPageMotion.pushSeconds + 0.12) * 1_000_000_000))
        while !firstReadDone && !Task.isCancelled { try? await Task.sleep(nanoseconds: 30_000_000) }
        guard windowed, !Task.isCancelled else { return }
        let gen = readGen
        let rows = await messagePage.readAsync(core.engine, conversationId: conversation.id, before: nil, limit: page, held: messages)
        guard !Task.isCancelled, windowed, ThreadWindow.applyGrowth(startedAt: gen, now: readGen) else { windowed = false; return }
        messages = rows
        if serverId == nil { reachedStart = ThreadWindow.reachedStart(rows: rows.count, asked: Int(page)) } else { refreshChannelStart() }
        windowed = false
    }

    /// perf-b: the open's gates off the main thread (they ran synchronously in the push's first frames); writes only what changed.
    private func openGates() async {
        let engine = core.engine, cid = conversation.id, sid = serverId
        let (g, st, mod, slow, col) = await engineIO { () -> (ComposerGatesFfi, Bool, ChannelModerationFfi?, UInt64, ChannelColors?) in
            (engine.composerGates(conversationId: cid), engine.canStyleMessages(conversationId: cid),
             sid != nil ? engine.channelModeration(channelId: cid) : nil, sid != nil ? engine.slowmodeLeftMs(channelId: cid) : 0,
             sid.map { s in ChannelColors(member: engine.memberRoleColors(serverId: s), role: engine.roleColors(serverId: s), secondary: engine.memberRoleSecondaryColors(serverId: s)) })
        }
        if !sameGates(g, gates) { gates = g }
        if st != canStyle { canStyle = st }
        if let col { colors = col }
        if sid != nil { moderation = mod }
        if slow != slowLeft { slowLeft = slow }
    }
    private func sameGates(_ a: ComposerGatesFfi, _ b: ComposerGatesFfi) -> Bool {
        a.canSend == b.canSend && a.canAttach == b.canAttach && a.canReact == b.canReact && a.canEmbed == b.canEmbed
            && a.canMentionEveryone == b.canMentionEveryone && a.canManageMessages == b.canManageMessages
    }

    /// join-history (owner 2026-11-28: "the first channel I opened doesn't have any of the past messages in it and they don't load"): a server
    /// channel keeps only a page or two on the phone, so "fewer rows than a page" never meant "the start of the channel". A channel opened for
    /// the first time (no rows yet) said "This is the beginning of #channel" over its first page, and the same flag stopped the scroll-up
    /// loader. The core's history coverage is the one that knows (`channelReachesStart`: a page came back shorter than asked).
    private func refreshChannelStart() {
        guard serverId != nil else { return }
        let v = core.engine.channelReachesStart(channelId: conversation.id)
        if v != reachedStart { reachedStart = v }
    }

    private func loadOlder() {
        guard ThreadWindow.mayLoadOlder(windowed: windowed, reachedStart: reachedStart, loading: loadingOlder), let oldest = messages.first else { return }
        loadingOlder = true
        let engine = core.engine, cid = conversation.id, pageSize = page, sid = serverId
        Task {
            defer { loadingOlder = false }
            // scroll-perf: the page is read and shaped off the main thread (it was a synchronous read of a whole page on the UI thread, once per page, mid-scroll).
            let older = await Task.detached(priority: .userInitiated) { engine.messages(conversationId: cid, beforeOrderAt: oldest.orderAt, limit: pageSize) }.value
            if older.isEmpty, let sid {
                // A server channel keeps only a page or two on the phone: the rest is on the server
                // (50 a time, verified + decrypted by the core). 0 rows = the top of history.
                guard let got = try? await engine.syncChannelOlder(serverId: sid, channelId: cid) else { return } // offline: retry on the next scroll
                if got == 0 { reachedStart = true }
                let before = messages.first?.orderAt ?? oldest.orderAt
                let more = await Task.detached(priority: .userInitiated) { engine.messages(conversationId: cid, beforeOrderAt: before, limit: pageSize) }.value
                messages.insert(contentsOf: more, at: 0)
                return
            }
            if older.count < Int(pageSize) && sid == nil { reachedStart = true }
            messages.insert(contentsOf: older, at: 0)
        }
    }

    private func startEdit(_ m: MessageFfi) {
        let before: String
        if case let .edit(_, b) = mode { before = b } else { before = draft }
        mode = .edit(m, draftBefore: before)
        // The message's font goes into the picker; its `size` field becomes spans over its text (desktop applyMessageSize).
        let st = messageStyle(contentJson: m.contentJson)
        fmtPanel.font = st.font
        // The edit shows (and keeps, unless changed) the message's own card style (desktop startEdit).
        fmtPanel.card.startEdit(own: m.cardStyle, conversationId: conversation.id)
        draft = formatApplyMessageSize(text: m.bodyText ?? "", size: st.size)
        // Keep the message's mentions when it is saved again.
        mentionPicks = textSegments(text: m.bodyRaw ?? "", me: nil).compactMap {
            if case let .userMention(id, label, _) = $0, let id { return MentionableFfi(kind: "user", id: id, label: label, color: nil) }
            if case let .roleMention(id, label) = $0 { return MentionableFfi(kind: "role", id: id, label: label, color: nil) }
            return nil
        }
        composerFocused = true
    }

    /// Per-tier upload limit with desktop's copy (free 100 MB, paid 2 GB).
    private func stageFiltered(_ files: [StagedFile]) {
        let sizes = files.map { f in UInt64((try? FileManager.default.attributesOfItem(atPath: f.url.path)[.size] as? NSNumber)?.uint64Value ?? 0) }
        let v = filterUploads(names: files.map(\.name), sizes: sizes, paid: core.engine.isPaid())
        if let m = v.message { notice = m; if !core.engine.isPaid() { Billing.shared.promptUpgrade("upload") } }
        let ok = Set(v.ok.map(Int.init))
        for (i, f) in files.enumerated() { if ok.contains(i) { staged.append(f) } else { try? FileManager.default.removeItem(at: f.url) } }
    }

    private func react(_ id: String, _ emoji: String, _ on: Bool) {
        do { try core.engine.react(id: id, emoji: emoji, add: on) } catch { notice = errorText(error); return }
        // Egg (desktop selfReact): ten reactions to your OWN messages inside two minutes.
        if on, messages.first(where: { $0.id == id })?.authorUserId == core.me {
            let r = eggSelfReact(times: selfReacts, nowMs: Int64(Date().timeIntervalSince1970 * 1000)); selfReacts = r.times
            if r.fire { Moments.shared.request("self-fan") }
        }
    }

    private func send(everyoneConfirmed: Bool = false, previewsStaged: Bool = false) {
        guard gates.canSend else { return }
        // `@Name` picked from the list → the wire token desktop sends (`<@u:id:Name>`).
        let composed = encodeMentionables(text: draft.trimmingCharacters(in: .whitespacesAndNewlines), picked: mentionPicks)
        // What desktop's composer sends for the same formatting (format::wire); a uniform size goes as the `size` field.
        let outgoing = formatOutgoing(markup: composed)
        let text = outgoing.text
        let sendFont = fmtPanel.font
        // The card style for THIS message (only where styling is allowed; the core re-checks and normalises).
        let sendCard = canStyle ? fmtPanel.card.style : nil
        // Link previews: the core waits (at most 1.5 s) for previews still building, attaches the pictures and stages the list; then this same send runs.
        if !previewsStaged && LinkPreviewsGate.available && text.range(of: "http", options: .caseInsensitive) != nil {
            if linkPreviews.finalizing { return }
            linkPreviews.finalizing = true
            var editId: String? = nil
            if case let .edit(m, _) = mode { editId = m.id }
            let (engine, cid, state) = (core.engine, conversation.id, linkPreviews)
            Task { @MainActor in
                await state.finalize(engine: engine, conversationId: cid, text: text, editMessageId: editId)
                state.finalizing = false
                send(everyoneConfirmed: everyoneConfirmed, previewsStaged: true)
            }
            return
        }
        switch mode {
        case let .edit(m, before):
            if text.isEmpty { return } // desktop: an empty edit does nothing
            // The card style rides only when changed during the edit (desktop cardStyleEditField).
            do { try core.engine.editMessageCarded(id: m.id, text: text, font: sendFont, size: outgoing.size, cardTouched: fmtPanel.card.touched, cardStyleJson: fmtPanel.card.style) } catch { notice = errorText(error); return }
            fmtPanel.font = nil
            fmtPanel.card.clear()
            mentionPicks = []
            draft = before
        case .reply, .none:
            guard !text.isEmpty || !staged.isEmpty else { return }
            if core.engine.sendCooldownSecs() > 0 { return }
            // Slowmode: not yet (an edit is not a new message and goes through). The draft stays editable.
            if serverId != nil { readSlowmode(); if slowLeft > 0 { return } }
            if !gates.canEmbed && textHasUrl(text: text) { notice = noEmbedStrip()[0] + ": remove the URL to send."; return }
            // Big room @everyone / @here: ask first; the draft stays exactly as typed.
            if !everyoneConfirmed && !text.isEmpty, let ask = core.engine.everyoneAsk(conversationId: conversation.id, wireText: text) { everyoneAsk = ask; return }
            var replyTo: String? = nil
            if case let .reply(m) = mode { replyTo = m.id }
            stickPending = true; userHold = false
            egg.sent()
            if staged.isEmpty {
                // A refused send (no permission, slow down, not signed in) keeps the draft and says why.
                do { let sentId = try core.engine.sendTextCarded(conversationId: conversation.id, text: text, replyToId: replyTo, font: sendFont, size: outgoing.size, cardStyleJson: sendCard); LinkPreviewState.attachLate(engine: core.engine, conversationId: conversation.id, messageId: sentId, text: text, late: linkPreviews.takeLate()) } catch { notice = errorText(error); return }
            } else if ExplicitStore.shared.sendBlocks(serverId: serverId, channelId: conversation.id), staged.contains(where: { explicitIsCheckableMime(mime: $0.mime) }) {
                // Explicit images, a server whose rule is Block (desktop gateBlockedUploads): the sender's device checks the staged pictures
                // FIRST; a picture it labels explicit is refused, the draft and the other files stay exactly as they were.
                let files = staged, cid = conversation.id, copy = ExplicitStore.shared.copy, rt = replyTo
                stickPending = false
                Task { @MainActor in
                    let refused = (try? await core.engine.explicitBlockedStaged(conversationId: cid, paths: files.map { $0.url.path }, names: files.map { $0.name }, mimes: files.map { $0.mime })) ?? []
                    if !refused.isEmpty {
                        staged.removeAll { refused.contains($0.name) }
                        notice = "\(copy.notSentTitle): \(explicitBlockedMessage(names: refused))"
                        return
                    }
                    for f in files {
                        do { _ = try core.engine.queueAttachment(conversationId: cid, localPath: f.url.path, filename: f.name, mime: f.mime) }
                        catch { notice = "Couldn’t attach \(f.name)." }
                    }
                    staged = []
                    if !text.isEmpty { do { _ = try core.engine.sendTextCarded(conversationId: cid, text: text, replyToId: rt, font: sendFont, size: outgoing.size, cardStyleJson: sendCard) } catch { notice = errorText(error) } }
                    mentionPicks = []
                    draft = ""
                }
                return
            } else {
                // Desktop order: one message per file, then the text as its own message.
                for f in staged {
                    do { _ = try core.engine.queueAttachment(conversationId: conversation.id, localPath: f.url.path, filename: f.name, mime: f.mime) }
                    catch { notice = "Couldn’t attach \(f.name)." }
                }
                staged = []
                if !text.isEmpty {
                    do { let sentId = try core.engine.sendTextCarded(conversationId: conversation.id, text: text, replyToId: replyTo, font: sendFont, size: outgoing.size, cardStyleJson: sendCard); LinkPreviewState.attachLate(engine: core.engine, conversationId: conversation.id, messageId: sentId, text: text, late: linkPreviews.takeLate()) } catch { notice = errorText(error); return }
                }
            }
            // share-redo: iOS share-sheet suggestions (the chat's name only, never the text).
            ShareSuggestions.donate(id: conversation.id, kind: conversation.kind, title: conversation.kind == "channel" ? (conversation.title ?? "channel") : conversationTitle(conversation), avatarKey: conversation.otherUserId ?? serverId ?? conversation.id, enabled: ShareSuggestionPref.isOn(core.engine.setting(key: ShareSuggestionPref.key)))
            // Moments (desktop ChatPane): structural facts only, never the text.
            egg.afterSend()
            if conversation.isSelf { Moments.shared.request("note-to-self") }
            if !text.isEmpty {
                let me = core.me
                let everyone = text.range(of: "(^|\\s)@(everyone|here)\\b", options: .regularExpression) != nil
                if serverId != nil && everyone && !mentionable.contains(where: { $0.kind == "user" && $0.id != me }) { Moments.shared.request("echo-everyone", serverId: serverId, serverName: serverName) }
                else if mentionPicks.contains(where: { $0.kind == "user" && $0.id == me }) || (me != nil && text.contains("<@u:\(me!):")) { Moments.shared.request("self-ping") }
            }
            mentionPicks = []
            draft = ""
            readSlowmode()   // the send opened the slowmode window
            ReviewPrompt.afterMessage()   // rate-the-app: a good moment is the 20th message overall (the core counts and decides; ReviewPrompt.swift)
            // Desktop: font, size and card style are per message (reset after a send).
            fmtPanel.font = nil
            fmtPanel.card.clear()
        }
        mode = .none
        linkPreviews.reset()
    }

    private func actions(for m: MessageFfi) -> SheetActions {
        SheetActions(
            react: { e, on in react(m.id, e, on) },
            moreReactions: { reactPicker = m },
            reply: { mode = .reply(m); composerFocused = true },
            edit: { startEdit(m) },
            copy: { UIPasteboard.general.string = m.bodyText ?? "" },
            selectText: { DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { selecting = m } },
            copyId: { UIPasteboard.general.string = m.id },
            save: { toggleSave(m) },
            // Personal pins in DMs and groups; a channel's pins are server state (Manage Messages).
            pin: (conversation.kind == "dm" || conversation.kind == "group") ? { if (try? core.engine.setPinned(id: m.id, pinned: !m.pinned)) != nil, !m.pinned { CallSounds.play(.pinned) } }
                : canPinHere ? { serverAction { try await core.engine.pinChannelMessage(channelId: conversation.id, messageId: m.id, pinned: !m.pinned) } } : nil,
            // "Save to server" (Save Messages): its own action; a pinned message is always saved.
            serverSave: serverId == nil || !canSaveToServer ? .hidden : m.pinned ? .pinned : serverSaved.contains(m.id) ? .remove : .save,
            onServerSave: { serverAction { try await core.engine.saveChannelMessageToServer(channelId: conversation.id, messageId: m.id, saved: !serverSaved.contains(m.id)) } },
            report: { reportFor = m },
            delete: { confirmDelete = m },
            retry: { try? core.engine.retryMessage(id: m.id) },
            discard: { try? core.engine.discardMessage(id: m.id) },
            download: { startSave(m) },
            copyImage: { copyImage(m) },
            roles: serverId.flatMap { sid in m.authorUserId.flatMap { uid in MemberCardNav.canManageRoles(sid) ? { MemberCardNav.shared.roles(serverId: sid, userId: uid) } : nil } },
            // Desktop "Add a style" / "Edit style" on your own sent text message (sent as an edit, same text).
            style: canEdit(m) && canStyle && !frozen ? { DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { cardPickerFor = m.id } } : nil,
            // Desktop "Show plain" / "Show style": only when the message has a card this reader would otherwise see.
            showPlain: (m.card != nil || ShownPlain.shared.ids.contains(m.id)) ? { ShownPlain.shared.set(m.id, !ShownPlain.shared.ids.contains(m.id)) } : nil,
            // embeds-render: desktop's "Remove embed" on a sender-built preview of your own sent message (confirmed).
            removeEmbed: canEdit(m) && !frozen ? { url in DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { confirmRemoveEmbed = RemoveEmbedAsk(m: m, url: url) } } : nil
        )
    }

    @ViewBuilder private func row(_ m: MessageFfi, header: Bool, run: Int, proxy: ScrollViewProxy) -> some View {
        if m.placeholder {
            PlaceholderRow(m: m, run: run, inChannel: serverId != nil)
        } else if m.kind == "call_key" {
            CallBarRow(m: m)
        } else if m.kind == "system" {
            SystemRow(m: m)
        } else {
            MessageRow(m: m, header: header, highlighted: highlight == m.id,
                       onTap: {
                           if composerFocused { composerFocused = false; return } // keyboard open: dismiss only
                           if canToggleSave(m) { UIImpactFeedbackGenerator(style: .light).impactOccurred(); toggleSave(m) }
                       },
                       onDoubleTap: { if canEdit(m) { UIImpactFeedbackGenerator(style: .medium).impactOccurred(); startEdit(m) } },
                       onLongPress: {
                           UIImpactFeedbackGenerator(style: .medium).impactOccurred(); sheetFor = m
                           // The actions sheet rises over the lower part of the feed: a message in the newest few rows
                           // (the lower ~40 %) is scrolled up above it. The feed is flipped, so anchor.y counts from the
                           // visual bottom: 0.62 puts the row's centre in the upper half. Mirrors Android's sheet-reveal.
                           if let idx = feed.firstIndex(where: { $0.id == m.id }), idx < 6 {
                               userHold = true
                               DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                                   FrameRateBoost.shared.pulse(Double(Cl.Timings.glide) / 1000); withAnimation(reduceMotion ? nil : .cl(Cl.Easings.glide, Cl.Timings.glide)) { proxy.scrollTo(m.id, anchor: UnitPoint(x: 0.5, y: 0.62)) }
                               }
                           }
                       },
                       onReaction: { e, mine in if !frozen { react(m.id, e, !mine) } },
                       onQuote: { jumpToReply(m) },
                       onUndelivered: { undelivered = m },
                       onSaveFile: { startSave(m) },
                       onOpenImage: { lightbox = LightboxItem(m: m, image: $0) },
                       onDiscard: { try? core.engine.discardMessage(id: m.id) }, serverId: serverId, archived: serverSaved.contains(m.id))
        }
    }

    /// Desktop: the late-night line only replaces the plain idle "Message…".
    private var idlePlaceholder: String {
        let base = composerPlaceholder(canSend: true, stagedFiles: !staged.isEmpty, selfChat: conversation.otherUserId != nil && conversation.otherUserId == core.me)
        return base == "Message…" && staged.isEmpty ? (lateNightPlaceholder() ?? base) : base
    }

    private var loud: Bool { core.engine.composerIsLoud(draft: draft) }

    /// Raise the keyboard on the composer. A stale `true` (the field was swapped for the card's own, or the keyboard went
    /// away without the flag following) would make a plain `= true` a no-op, so it goes false → true.
    private func focusComposer() {
        if PasteTextView.anyEditing { return }   // already typing: nothing to do (no keyboard flicker)
        if !composerFocused { composerFocused = true; return }
        composerFocused = false
        DispatchQueue.main.async { composerFocused = true }
    }

    private var isEditing: Bool { if case .edit = mode { return true }; return false }


    /// The composer's text field, shared by the plain pill and the styled card (msg-styles).
    @ViewBuilder private func composerField(inCard: Bool, ink: CardInk?) -> some View {
        ComposerTextView(text: $draft, caret: $caret, forcedCaret: $forcedCaret, focused: $composerFocused,
                         selection: $selection, forcedSelection: $forcedSelection, styleFont: fmtPanel.font, cardInk: ink, inCard: inCard,
                         onPasteImages: { imgs in for img in imgs { if let f = stageImage(img, prefix: "pasted") { Task { if let p = await Staging.prepared(f, onRefuse: { notice = $0 }) { staged.append(p) } } } } },
                         onSend: { send() })
            // Desktop's 100 000-character cap: the field simply stops growing.
            .onChange(of: loud) { l in if l { Eggs.found("caps-inflate") } }
            .onChange(of: draft) { d in
                // A typed `:name:` becomes the glyph as its closing colon lands (desktop live shortcodes).
                if d.hasSuffix(":"), let c = core.engine.emojiConvertTypedFor(serverId: serverId, draft: d) { draft = c; return }
                let max = Int(maxTextLength())
                if d.utf16.count > max {
                    draft = d.utf16Prefix(max)
                    if d.utf16.count > max + 1 { notice = "Paste truncated: only the first \(max) characters were kept." }
                } else if d.utf16.count - lastDraftCount >= 2000, let line = core.engine.composerBigPasteLine(pastedLen: UInt32(d.utf16.count - lastDraftCount), nowSecs: Int64(Date().timeIntervalSince1970)) {
                    pasteChip = line
                }
                lastDraftCount = d.utf16.count
                Moments.shared.typed(); egg.typedTo(d)
                if !d.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { core.engine.composerSendSpamReset(); spam = nil }
            }
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 6) {
            switch mode {
            case let .reply(m): Banner(icon: .reply, title: "Replying to", snippet: stickerOf(m).map { "Sticker: \($0.name)" } ?? m.bodyRaw.map { formatPlain(text: $0) } ?? m.attachment?.filename ?? "message") { mode = .none }
            case .edit: Banner(icon: .edit, title: "Editing Message", snippet: nil) {
                    if case let .edit(_, before) = mode { draft = before; fmtPanel.font = nil; fmtPanel.card.cancelEdit(conversationId: conversation.id) }
                    mode = .none
                }
            case .none: EmptyView()
            }
            if let line = spam?.line ?? pasteChip {
                ClText(line, Cl.Roles.caption, tone: .secondary).frame(maxWidth: .infinity, alignment: .trailing).padding(.trailing, 8)
                    .task(id: line) { try? await Task.sleep(nanoseconds: UInt64((spam?.ms ?? 2700)) * 1_000_000); spam = nil; pasteChip = nil }
            }
            LinkPreviewStrip(state: linkPreviews, draft: draft, canEmbed: gates.canEmbed, engine: core.engine, conversationId: conversation.id)
            if !staged.isEmpty && !isEditing {
                StagedStrip(files: staged) { id in
                    if let f = staged.first(where: { $0.id == id }) { try? FileManager.default.removeItem(at: f.url) }
                    staged.removeAll { $0.id == id }
                    egg.removedStaged()
                }
            }
            // Owner 2026-11-17: the paperclip became a small up arrow; its panel holds desktop's formatting tools and the
            // attach actions the paperclip menu had (photo library, files, camera, paste image).
            if fmtPanel.open {
                ComposerPanelView(state: fmtPanel, text: draft, selection: selection, onEdit: { t, r in forcedSelection = r; draft = t },
                                  onStyles: canStyle ? { cardPickerFor = "" } : nil,
                                  attach: (!isEditing && canAttach) ? AttachActionsIOS(photos: { showPhotos = true }, files: { showFiles = true }, camera: { showCamera = true },
                                                                                       pasteImage: UIPasteboard.general.hasImages ? { if let img = UIPasteboard.general.image, let f = stageImage(img, prefix: "pasted") { Task { if let p = await Staging.prepared(f, onRefuse: { notice = $0 }) { staged.append(p) } } } } : nil) : nil)
            }
            HStack(alignment: .bottom, spacing: 8) {
                ComposerArrowButton(state: fmtPanel, shrugDeg: egg.shrugDeg)
                // msg-styles (owner 2026-11-18, "1:1"): with a card style set, the message being written is drawn by the SAME card
                // renderer as the posted row, live as you type. ios-chrome-pass F (owner 2026-11-20, "a lot of blank space below
                // the message style"): the card used to sit on its own line ABOVE a row holding only the arrow, a spacer, emoji
                // and send. It now takes the field's place in this row ([^] [card] [emoji] [send]): nothing blank under it, and
                // the arrow sits in the avatar gutter (10 + 44 + 8 + 2 = the posted row's 64 pt message column).
                if let card = fmtPanel.card.preview, canStyle {
                    HStack(spacing: 0) {
                        MessageCardView(card: card) {
                            ZStack(alignment: .topLeading) {
                                if draft.isEmpty { CardPlaceholder(text: egg.flash ?? idlePlaceholder) }
                                composerField(inCard: true, ink: cardInk(card))
                            }
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(.leading, 2)
                    // ios-chrome-pass F: an EMPTY styled draft's text view is fit-content (about 4 pt wide) and the placeholder
                    // takes no touches, so with the keyboard down a tap on the card hit nothing and you could not start typing.
                    // The whole card (and the free space beside it) now focuses the field.
                    .contentShape(Rectangle())
                    .onTapGesture { focusComposer() }
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel("Message with a card style")
                    .accessibilityAction(named: Text("Type message")) { focusComposer() }
                } else {
                ZStack(alignment: .leading) {
                    if draft.isEmpty { ClText(egg.flash ?? idlePlaceholder, A11yStore.shared.messageRole(Cl.TypeRole(postScriptName: "Nunito-Regular", size: 14.5, lineHeight: 20, tracking: 0), dts: dynamicType, bold: false), tone: .tertiary, lines: 1).accessibilityHidden(true) }
                    composerField(inCard: false, ink: nil)
                }
                .padding(.horizontal, 16).padding(.vertical, 11)
                .frame(minHeight: 44)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(loud ? Cl.Colors.glow : composerFocused ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1.5))
                .scaleEffect(loud ? 1.012 : 1)
                .animation(.easeOut(duration: 0.15), value: loud)
                }
                // Desktop's composer: attach · field · emoji · send.
                Button { emojiPicker = true } label: { ClIconView(icon: .emoji, size: 20, color: Cl.Colors.muted).frame(width: 44, height: 44) }
                    .buttonStyle(.plain).accessibilityLabel("Emoji")
                VStack(spacing: 4) {
                    // Desktop's near-limit counter ("10,000 left" from 90 % of the cap).
                    if let c = charCounter(length: UInt32(draft.utf16.count)) {
                        ClText(c.text, Cl.Roles.monoSm, tone: c.full ? .careful : c.near ? .warm : .tertiary, lines: 1)
                            .accessibilityLabel(c.full ? "Character limit reached" : c.text)
                    }
                    // Desktop: a countdown replaces Send during the cooldown; a blocked link disables it.
                    if slowLeft > 0, mode == .none || { if case .reply = mode { return true }; return false }() {
                        SlowmodeSendChip(leftMs: slowLeft)
                    } else if cooldown > 0 {
                        ClText("\(cooldown)", Cl.Roles.monoSm, tone: .warm).frame(width: 44, height: 44)
                            .accessibilityLabel("You can send again in \(cooldown) seconds")
                    } else {
                        let sendOk = !(!gates.canEmbed && textHasUrl(text: draft)) && !(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && staged.isEmpty && mode == .none)
                        // The crashing paper plane (desktop `icocrash`): the whole icon tumbles off and comes back.
                        ClButton(enabled: sendOk, icon: .send, iconOnly: true, accessibilityLabel: { if case .edit = mode { return "Save edit" }; return "Send" }(), action: { send() })
                            .modifier(PlaneCrash(seq: egg.crashSeq))
                            .overlay { if egg.chime > 0 { SendChime(key: egg.chime) } }
                            // Taps on the greyed-out Send count toward desktop's tap-spam reaction (and the empty-send crash).
                            .overlay { if !sendOk && draft.isEmpty { Color.clear.contentShape(Rectangle()).onTapGesture { spam = core.engine.composerSendSpamTap(nowMs: Int64(Date().timeIntervalSince1970 * 1000)); if spam?.stage == "keys" { Eggs.found("send-spam") }; egg.emptySend() }.accessibilityHidden(true) } }   // no unlabelled element over Send (the audit found one)
                    }
                }
            }
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
        .background(Cl.Colors.abyss)
    }
}

private struct DateDivider: View {
    let label: String
    var body: some View {
        HStack(spacing: 12) {
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
            ClText(label, Cl.Roles.rowMeta, tone: .tertiary).fixedSize()
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
    }
}

// Desktop row metrics (ChatPane.tsx:7775, 7895-7915, 8020).
private let bodyRole = Cl.TypeRole(postScriptName: "Nunito-Regular", size: 15, lineHeight: 20.5, tracking: 0)
private let nameRole = Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 14, lineHeight: 17.5, tracking: 0)
private let timeRole = Cl.TypeRole(postScriptName: "Nunito-Regular", size: 11, lineHeight: 15, tracking: 0)
private let editedRole = Cl.TypeRole(postScriptName: "Nunito-Regular", size: 10, lineHeight: 14, tracking: 0)

private struct MessageRow: View {
    let m: MessageFfi
    let header: Bool
    let highlighted: Bool
    let onTap: () -> Void
    let onDoubleTap: () -> Void
    let onLongPress: () -> Void
    let onReaction: (String, Bool) -> Void
    let onQuote: () -> Void
    let onUndelivered: () -> Void
    let onSaveFile: () -> Void
    let onOpenImage: (UIImage) -> Void
    let onDiscard: () -> Void
    var serverId: String? = nil
    /// Saved to the server (desktop's amber Archive glyph, after the pin).
    var archived = false
    @Environment(\.channelColors) private var channelColors
    @ObservedObject private var rxStore = ReactionFailures.shared
    @ObservedObject private var shownPlain = ShownPlain.shared
    /// UT-N: desktop's 10 s "flags itself if it isn't" clock for a send that stays pending.
    @State private var pendingDue = false
    /// A bare media link whose picture really rendered (EmbedRendered): only then is its text hidden.
    @State private var mediaShown = false
    /// Discord import: an UNCLAIMED imported author is never a profile link; tapping the name or picture opens "Not on Cipherline yet".
    @State private var importedCard = false
    private var importedUnclaimed: ImportedAuthorFfi? { m.imported.flatMap { $0.claimedUserId == nil ? $0 : nil } }
    /// Settings → Accessibility: message text size / font / spacing, Compact, the gap between groups (A11y.swift).
    @ObservedObject private var a11y = A11yStore.shared
    @Environment(\.dynamicTypeSize) private var dts
    @Environment(\.legibilityWeight) private var weight
    private var avatarSize: CGFloat { a11y.compact ? 24 : 40 }

    private var undelivered: Bool { m.status == "failed" || (m.status == "pending" && m.isMine && pendingDue) }

    @ViewBuilder private func avatarButton(_ name: String) -> some View {
        if let imp = importedUnclaimed {
            ImportedAvatarView(v: imp, size: avatarSize)
                .contentShape(Circle())
                .onTapGesture { importedCard = true }
                .padding(.top, 2)
                .accessibilityElement(children: .ignore)
                .accessibilityAddTraits(.isButton)
                .accessibilityLabel("About \(imp.name)")
        } else {
            profileAvatarButton(name)
        }
    }

    private func profileAvatarButton(_ name: String) -> some View {
        // Tap = profile; ui-3 #12: hold a person in a server = their member card (Roles, nickname, moderation), as in the
        // member list. Tap and hold are exclusive gestures (a Button + simultaneous long-press opened BOTH on a hold).
        // sheets-avatars (owner 2026-11-20): in chat an animated picture is its still first frame and no decoration / halo is drawn.
        ClAvatar(id: m.authorUserId ?? m.id, name: name, size: avatarSize)
            .clChatAvatarContext()
            .contentShape(Circle())
            .gesture(authorGesture)
            .padding(.top, 2)
            .accessibilityElement(children: .ignore)
            .accessibilityAddTraits(.isButton)
            .accessibilityLabel("\(name), open profile")
            .accessibilityAction { ProfileNav.shared.open(m.authorUserId) }
    }

    /// Tap = profile; in a server a hold = the member card, exclusively (a hold never also opens the profile). Outside a server
    /// there is no hold here, so the row's own long-press (the message sheet) still works on the avatar.
    private var authorGesture: AnyGesture<Void> {
        let tap = TapGesture().onEnded { ProfileNav.shared.open(m.authorUserId) }
        if serverId == nil { return AnyGesture(tap.map { _ in () }) }
        return AnyGesture(LongPressGesture(minimumDuration: 0.45).onEnded { _ in holdAuthor() }.exclusively(before: tap).map { _ in () })
    }

    /// Server channels only: the author's member card (desktop: right-click a name). Elsewhere a hold does nothing extra.
    private func holdAuthor() {
        guard let sid = serverId, let uid = m.authorUserId else { return }
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        MemberCardNav.shared.card(serverId: sid, userId: uid)
    }

    /// A grouped row's status glyph, centred in the avatar gutter.
    @ViewBuilder private var gutterGlyph: some View {
        if m.pinned { ClIconView(icon: .pin, size: 12, color: Cl.Colors.muted).frame(maxHeight: .infinity) }
        else if archived { ClIconView(icon: .archive, size: 12, color: Cl.Semantic.warm).frame(maxHeight: .infinity) }
        else if m.saveGlyph { ClIconView(icon: .saveFloppy, size: 12, color: Cl.Colors.muted).frame(maxHeight: .infinity) }
        else if let x = gutterExpiry(m) { ClText(x.compact, expiryRole, tone: .tertiary, lines: 1).frame(maxHeight: .infinity) }
    }

    @ViewBuilder private func headerName(_ name: String, lines: Int?) -> some View {
        if let imp = importedUnclaimed {
            // Never a profile link: the name opens the "Not on Cipherline yet" card; a handle in muted text only on a collision.
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                ClText(name, nameRole, lines: lines)
                    .contentShape(Rectangle())
                    .onTapGesture { importedCard = true }
                    .accessibilityAddTraits(.isButton)
                    .accessibilityLabel("\(name), not on Cipherline yet")
                if let suffix = imp.suffix { ClText("· \(suffix)", timeRole, tone: .tertiary, lines: 1) }
            }
        } else {
            // Role colour, readable on this theme (desktop readableNameColor); a gradient role fades it into its second colour.
            RoleNameText(text: name, role: nameRole, solid: m.authorUserId.flatMap { channelColors.member[$0] }.flatMap { ClTheme.nameColor($0) },
                         primary: m.authorUserId.flatMap { channelColors.member[$0] }, secondary: m.authorUserId.flatMap { channelColors.secondary[$0] }, lines: lines)
                // The name does what the avatar does (tap = profile; hold in a server = the member card).
                .contentShape(Rectangle())
                .gesture(authorGesture)
        }
    }

    /// Time, (edited), the pin / save glyph or the retention countdown beside the author's name.
    @ViewBuilder private var headerMeta: some View {
        // No line limit: at the largest text sizes the time wraps instead of being clipped (the audit's "Text clipped").
        ClText(headerTime(m.shownAt), timeRole, tone: .tertiary)   // (Discord import: the time it was sent on the source app; else orderAt)
        if m.edited || m.imported?.edited == true { ClText("(edited)", editedRole, tone: .tertiary).italic() }
        if m.pinned { ClIconView(icon: .pin, size: 12, color: Cl.Colors.muted) }
        else if archived { ClIconView(icon: .archive, size: 12, color: Cl.Semantic.warm) }
        else if m.saveGlyph { ClIconView(icon: .saveFloppy, size: 12, color: Cl.Colors.muted) }
        // Desktop's header badge: time left before the retention sweep removes it.
        // Desktop's header badge (time left before the retention sweep). On a phone there is
        // no hover tooltip, and a bare "12mo" beside the time read as "12 months ago"
        // (usability2 #9): the clock says it is a countdown.
        else if let x = expiry(m) {
            HStack(spacing: 3) { ClIconView(icon: .clock, size: 10, color: Cl.Colors.faint); ClText(x.compact, expiryRole, tone: .tertiary, lines: 1) }
                .accessibilityElement(children: .ignore).accessibilityLabel(x.verbose)
        }
    }

    var body: some View {
        let name = m.authorName ?? (m.isMine ? "You" : "Unknown User")
        // Desktop `--cl-msg-text-px` + readability: the chosen face, size × Dynamic Type (≤ 2.6×), line + letter spacing.
        let msgRole = a11y.messageRole(bodyRole, dts: dts, bold: weight == .bold)
        HStack(alignment: .top, spacing: a11y.compact ? 8 : 12) {
            ZStack(alignment: header ? .top : .trailing) {
                // Tap anyone's avatar, including your own, to open their profile (owner rule O1).
                if header { avatarButton(name) } else { gutterGlyph }
            }
            .frame(width: avatarSize)
            VStack(alignment: .leading, spacing: 0) {
                if header {
                    // At a large text size the name and time wrap onto two lines instead of cutting the name to "…" (Android's
                    // header failure, fixed the same way): the one-line header when it fits, else name over time.
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) { headerName(name, lines: 1).fixedSize(); headerMeta }
                        VStack(alignment: .leading, spacing: 1) { headerName(name, lines: nil); HStack(spacing: 8) { headerMeta } }
                    }
                    .padding(.bottom, 2)
                }
                if m.replyToId != nil {
                    // A server channel can still fetch an original that is not on the phone: plain "Original message" (desktop).
                    let pageable = serverId != nil
                    let gone = m.replyToState == "deleted" || (m.replyToState == "missing" && !pageable)
                    let line = m.replyToState == "deleted" ? "Original message was deleted"
                        : m.replyToState == "missing" ? (pageable ? "Original message" : "Original message unavailable")
                        : (m.replyToSnippet.flatMap { $0.isEmpty ? nil : $0 } ?? "Original message")
                    let who = gone ? nil : m.replyToAuthor.flatMap { $0.isEmpty ? nil : $0 }
                    VStack(alignment: .leading, spacing: 1) {
                        if let who { ClText(who, a11y.messageRole(Cl.TypeRole(postScriptName: "Nunito-Bold", size: 11, lineHeight: 14, tracking: 0), dts: dts, bold: false, sizeOnly: true), color: Cl.Colors.lume, lines: 1) }
                        ClText(line, a11y.messageRole(Cl.TypeRole(postScriptName: gone ? "Nunito-Italic" : "Nunito-Regular", size: 12, lineHeight: 16, tracking: 0), dts: dts, bold: false, sizeOnly: true), lines: 1)
                    }
                    .padding(.horizontal, 8).padding(.vertical, 6)
                    .frame(minHeight: 48, alignment: .leading)  // text centred vertically via the frame's default
                    .overlay(alignment: .leading) { Rectangle().fill(Cl.Colors.lume.opacity(0.5)).frame(width: 2) }
                    .background(Cl.Colors.bright.opacity(0.03), in: RoundedRectangle(cornerRadius: 8))
                    .opacity(gone ? 0.55 : 0.8)
                    .padding(.bottom, 4)
                    .contentShape(Rectangle())
                    .onTapGesture(perform: onQuote)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Reply to \(who ?? "a message"): \(line)")
                    .accessibilityHint("Jumps to the original message")
                    .accessibilityAddTraits(.isButton)
                }
                if let sticker = stickerOf(m) {
                    // A sticker (desktop StickerMessage): the image at 160, no text, no card chrome. Its text is only the fallback older clients show.
                    HStack(alignment: .bottom, spacing: 8) {
                        // Explicit images (D3a): the sender's label decides; a blurred / blocked sticker is inert.
                        ExplicitGuard(contentJson: m.contentJson, serverId: serverId, channelId: m.conversationId, key: m.id, noun: "sticker", onLongPress: onLongPress) { StickerMessageView(sticker: sticker, onLongPress: onLongPress) }
                        if undelivered { UndeliveredDisc(onTap: onUndelivered) }
                    }
                } else if m.kind == "text" {
                    let text = m.bodyText ?? ""
                    let raw = m.bodyRaw ?? text
                    // Past 3 000 characters: desktop's collapsed preview + footer (LongMessage).
                    let long = RowFacts.longOf(raw)   // scroll-perf: cached (see RowFacts); this body runs on every change in the thread
                    let s = long == nil ? CGFloat(RowFacts.jumboScale(raw)) : 1
                    // A message that is only an invite link shows just the card; one that is only a media link hides its text ONLY while the
                    // picture really rendered (desktop 2026-11-24 "never an invisible message").
                    if !m.hideText && !(m.bareMedia && mediaShown) {
                        HStack(alignment: .lastTextBaseline, spacing: 0) {
                            // The sender's card style around the BODY only (desktop MessageCard); "Show plain" draws it plain.
                            MessageCardView(card: shownPlain.ids.contains(m.id) ? nil : m.card) {
                                if let long { LongMessageBody(id: m.id, raw: raw, long: long, sender: name, time: headerTime(m.shownAt), contentJson: m.contentJson) }
                                else { MessageText(raw: raw, role: s > 1 ? Cl.TypeRole(postScriptName: msgRole.postScriptName, size: msgRole.size * s, lineHeight: msgRole.size * s * (s == 3 ? 1.1 : s == 2 ? 1.15 : 1.2), tracking: 0) : msgRole, contentJson: m.contentJson) }
                            }
                            if !header && m.edited { ClText("(edited)", editedRole, color: Cl.Colors.text.opacity(0.4)).italic().padding(.leading, 8) }
                            if undelivered { UndeliveredDisc(onTap: onUndelivered).padding(.leading, 8) }
                        }
                    }
                    MessageEmbeds(embeds: m.embeds, onLongPress: onLongPress)
                        .environment(\.embedRow, m.id)
                        // (a published change touches only rows that are bare media links: no re-render of the others)
                        .onReceive(EmbedRendered.shared.$urls) { set in
                            guard m.bareMedia else { return }
                            let v = set.contains("\(m.id)|\((m.bodyText ?? "").trimmingCharacters(in: .whitespacesAndNewlines))")
                            if v != mediaShown { mediaShown = v }
                        }
                } else if m.kind == "server_invite" {
                    // Desktop ServerInviteEmbed for a `server_invite` message.
                    if let code = m.inviteCode { InviteCard(code: code) } else { ClText("This invite couldn’t be shown.", Cl.Roles.body, tone: .tertiary) }
                } else if m.kind == "pro_gift" {
                    // Gift Pro card (desktop GiftCardEmbed): the gift id only; state is read from the server (GiftCard.swift).
                    if let gid = giftIdFromContent(contentJson: m.contentJson) { GiftCard(giftId: gid, isMine: m.isMine, senderName: name) } else { ClText("This gift couldn’t be shown.", Cl.Roles.body, tone: .tertiary) }
                } else if m.kind == "safety_number" {
                    // Desktop SafetyNumberEmbed.
                    SafetyCard(m: m, senderName: name)
                } else if m.kind == "klipy_gif" {
                    // A KLIPY GIF reference (desktop KlipyGifEmbed).
                    HStack(alignment: .bottom, spacing: 8) {
                        ExplicitGuard(contentJson: m.contentJson, serverId: serverId, channelId: m.conversationId, key: m.id, noun: "GIF", onLongPress: onLongPress) { KlipyGifMessage(gif: m.klipy, onLongPress: onLongPress) }
                        if undelivered { UndeliveredDisc(onTap: onUndelivered) }
                    }
                } else if m.kind == "attachment", let a = m.attachment {
                    HStack(alignment: .bottom, spacing: 8) {
                        ExplicitGuard(contentJson: m.contentJson, serverId: serverId, channelId: m.conversationId, key: m.id, noun: "image", onLongPress: onLongPress) {
                            AttachmentBody(m: m, a: a, onLongPress: onLongPress, onSave: onSaveFile, onOpenImage: onOpenImage, onDiscard: onDiscard)
                        }
                        if undelivered { UndeliveredDisc(onTap: onUndelivered) }
                    }
                } else {
                    if let t = m.bodyText { ClText(t, bodyRole, color: Cl.Colors.text.opacity(0.9)) }
                    ClText("This message needs a newer version of Cipherline.", Cl.Roles.caption, tone: .tertiary)
                }
                if m.status == "pending" { PendingCaption(m: m, onTap: onUndelivered) }
                let rxFailures = rxStore.forMessage(m.id)
                if !m.reactions.isEmpty || !rxFailures.isEmpty {
                    FlowLayout(spacing: 6) {
                        ForEach(m.reactions, id: \.emoji) { r in
                            Group {
                                if let bad = rxFailures.first(where: { $0.emoji == r.emoji }) { FailedReactionChip(conversationId: m.conversationId, f: bad, count: Int(r.count)) }
                                else { ReactionPill(emoji: r.emoji, count: Int(r.count), mine: r.mine, names: r.names) { onReaction(r.emoji, r.mine) } }
                            }
                            // A reaction added / removed while the row is on screen pops in / shrinks away.
                            .transition(.scale(scale: 0.6).combined(with: .opacity))
                        }
                        ForEach(rxFailures.filter { f in !m.reactions.contains { $0.emoji == f.emoji } }, id: \.emoji) { f in FailedReactionChip(conversationId: m.conversationId, f: f, count: 1) }
                    }
                    .padding(.top, 6)
                    .animation(.interpolatingSpring(mass: Double(Cl.Springs.Bouncy.mass), stiffness: Double(Cl.Springs.Bouncy.stiffness), damping: Double(Cl.Springs.Bouncy.damping)), value: m.reactions.map { "\($0.emoji)\($0.count)" })
                }
                // Desktop's read receipt: under your newest message the other person has read (DMs).
                if m.seen {
                    ClText("Seen", Cl.TypeRole(postScriptName: "Nunito-Regular", size: 11, lineHeight: 14, tracking: 0), tone: .tertiary).padding(.top, 2)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        // Cozy: 12 pt gap above a new author + 2 pt row padding (desktop 12 / Compact 4, or the chosen gap); Compact rows 1 pt.
        .padding(.leading, 12).padding(.trailing, 8).padding(.top, header ? a11y.groupGap + (a11y.compact ? 1 : 2) : (a11y.compact ? 1 : 2)).padding(.bottom, a11y.compact ? 1 : 2)
        // Desktop's `mentionsMe`: a message that pings you gets a soft glow wash, inset.
        .background {
            if m.kind == "text", m.imported == nil, let me = Core.shared.me,
               RowFacts.pinged(id: m.id, raw: m.bodyRaw ?? "", serverId: serverId, me: me, compute: { Core.shared.engine.channelPingsMe(serverId: serverId ?? "", text: m.bodyRaw ?? "") }) {
                RoundedRectangle(cornerRadius: 6).fill(Cl.Colors.glow.opacity(0.08)).padding(.horizontal, 4)
            }
        }
        .background(Cl.Colors.lume.opacity(highlighted ? 0.12 : 0))
        .animation(.easeOut(duration: 0.7), value: highlighted)
        .contentShape(Rectangle())
        .onTapGesture(count: 2, perform: onDoubleTap)
        .onTapGesture(perform: onTap)
        .onLongPressGesture(minimumDuration: 0.34, perform: onLongPress)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(name), \(headerTime(m.shownAt)). \(m.bodyText.map { formatPlain(text: $0) } ?? m.attachment.map { "Attachment \($0.filename)" } ?? "")\(m.pinned ? ". Pinned" : m.saveGlyph ? ". Saved" : expiry(m).map { ". \($0.verbose)" } ?? "")\(undelivered ? ". Message not delivered" : "")")
        .accessibilityAction(named: "Message actions", onLongPress)
        .accessibilityAction(named: m.saved ? "Unsave message" : "Save message") { if canToggleSave(m) { onTap() } }
        .accessibilityAction(named: "View profile") { ProfileNav.shared.open(m.authorUserId) }
        .sheet(isPresented: $importedCard) { if let imp = importedUnclaimed { ClPopupHost { ImportedAuthorSheet(v: imp, serverId: serverId) { importedCard = false } } } }
        .accessibilityAction(named: "Edit") { if canEdit(m) { onDoubleTap() } }
        .task(id: m.status) {
            pendingDue = false
            guard m.status == "pending", m.isMine else { return }
            try? await Task.sleep(nanoseconds: 10_000_000_000)
            if !Task.isCancelled { pendingDue = true }
        }
    }
}

/// A message still in the outbox: "Sending…" while the link is up, "Waiting for connection" while it is down,
/// and after 10 s of an UP link without a confirmation desktop's red "!" (Retry / Discard) — same states as the Android twin.
private struct PendingCaption: View {
    let m: MessageFfi
    let onTap: () -> Void
    @ObservedObject private var core = Core.shared
    @State private var overdue = false
    private var born: Date { ISO8601DateFormatter().date(from: m.orderAt) ?? Date() }
    var body: some View {
        let offline = connectionIsOutage(core.connection)
        HStack(spacing: 5) {
            if overdue && !offline {
                UndeliveredDisc(onTap: onTap)
                ClText("Not delivered yet", Cl.Roles.caption, tone: .careful)
            } else {
                ClIconView(icon: .clock, size: 11, color: Cl.Colors.faint)
                ClText(offline ? "Waiting for connection — sends when you’re back online" : "Sending…", Cl.Roles.caption, tone: .tertiary)
            }
        }
        .padding(.top, 3)
        .task(id: m.id) {
            let left = 10 - Date().timeIntervalSince(born)
            if left > 0 { try? await Task.sleep(nanoseconds: UInt64(left * 1_000_000_000)) }
            overdue = true
        }
    }
}

/// Desktop's `UndeliveredIndicator`: a 16 pt flash disc with "!" after the text.
private struct UndeliveredDisc: View {
    let onTap: () -> Void
    var body: some View {
        Text("!").font(.custom("Nunito-ExtraBold", fixedSize: 11)).foregroundStyle(Cl.Colors.onFlash)
            .frame(width: 16, height: 16).background(Cl.Colors.flash, in: Circle())
            .onTapGesture(perform: onTap)
            .accessibilityLabel("Message not delivered").accessibilityAddTraits(.isButton)
    }
}

extension String {
    /// Everything from UTF-16 offset `n` on (the text after the caret).
    func utf16Suffix(from n: Int) -> String { String(dropFirst(utf16Prefix(n).count)) }
    /// The longest prefix of at most `n` UTF-16 units that does not split a character.
    func utf16Prefix(_ n: Int) -> String {
        var out = ""
        var units = 0
        for ch in self {
            let w = String(ch).utf16.count
            if units + w > n { break }
            out.append(ch); units += w
        }
        return out
    }
}

/// Long messages the user expanded inline, for this session (desktop longMessageExpansion, capped).
final class LongExpansion: ObservableObject {
    static let shared = LongExpansion()
    @Published private(set) var ids: [String] = []
    func set(_ id: String, _ open: Bool) {
        ids.removeAll { $0 == id }
        if open { ids.append(id); if ids.count > 500 { ids.removeFirst() } }
    }
}

/// Desktop LongMessage: the preview, then "Long message · N characters · ~M min read" with
/// Expand / Collapse and Open full screen. The full text is only laid out when asked for.
private struct LongMessageBody: View {
    let id: String
    let raw: String
    let long: LongMessageFfi
    let sender: String
    let time: String
    /// ux-polish: so the `#channel` links in a long message resolve (they were plain text here).
    var contentJson: String? = nil
    @ObservedObject private var expansion = LongExpansion.shared
    @Environment(\.openLongReader) private var openReader
    var body: some View {
        let open = expansion.ids.contains(id)
        VStack(alignment: .leading, spacing: 6) {
            MessageText(raw: open ? raw : long.preview + "…", role: Cl.TypeRole(postScriptName: "Nunito-Regular", size: 15, lineHeight: 22, tracking: 0), contentJson: contentJson, truncated: !open)
            VStack(alignment: .leading, spacing: 4) {
                ClText(long.label, Cl.Roles.caption, tone: .tertiary)
                // Plain Buttons: inside a row, ClButton's press gesture loses to the row's own
                // tap / double-tap / long-press; a Button always wins over its parent's gestures.
                HStack(spacing: 6) {
                    InRowButton(title: open ? "Collapse" : "Expand", icon: nil) { expansion.set(id, !open) }
                    InRowButton(title: "Open full screen", icon: .expand) { openReader(LongReaderItem(id: id, raw: raw, sender: sender, subtitle: "\(time) · \(long.stats)", contentJson: contentJson)) }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(long.label)
        }
    }
}

/// A long message handed to the thread's full-screen reader (which shows it plain: desktop's cards draw only in the chat row).
struct LongReaderItem: Identifiable { let id: String; let raw: String; let sender: String; let subtitle: String; let contentJson: String? }
private struct OpenLongReaderKey: EnvironmentKey { static let defaultValue: (LongReaderItem) -> Void = { _ in } }
private extension EnvironmentValues { var openLongReader: (LongReaderItem) -> Void { get { self[OpenLongReaderKey.self] } set { self[OpenLongReaderKey.self] = newValue } } }

/// A small ghost button for use inside a message row (see LongMessageBody).
private struct InRowButton: View {
    let title: String
    let icon: ClIcon?
    let action: () -> Void
    var body: some View {
        HStack(spacing: 6) {
            if let icon { ClIconView(icon: icon, size: 14, color: Cl.Colors.text) }
            ClText(title, Cl.TypeRole(postScriptName: "Nunito-Bold", size: 13, lineHeight: 17, tracking: 0), lines: 1)
        }
        .padding(.horizontal, 12).frame(minHeight: 32)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        // The row around this owns a double-tap, a tap and a long-press. A plain Button only wins that arbitration by convention (and
        // owner 2026-11-28: Expand / Open full screen "don't work" on a real iPhone); a high-priority tap on the control itself is
        // decided first and cannot be taken over by the row. The row's own tap / long-press do not fire on this control.
        .highPriorityGesture(TapGesture().onEnded { action() })
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { action() }
    }
}

/// Desktop's full-screen reader: sender, time and stats, the whole text, Copy and Close.
private struct LongMessageReader: View {
    let raw: String
    let sender: String
    let subtitle: String
    var contentJson: String? = nil
    let onClose: () -> Void
    @State private var copied = false
    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .center) {
                VStack(alignment: .leading, spacing: 2) {
                    ClText(sender, Cl.Roles.modalTitle, lines: 1)
                    ClText(subtitle, Cl.Roles.caption, tone: .tertiary, lines: 2)
                }
                Spacer()
                ClButton(variant: .ghost, size: .sm, icon: .close, iconOnly: true, accessibilityLabel: "Close full message", action: onClose)
            }
            .padding(.horizontal, 16).padding(.vertical, 12)
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
            ScrollView {
                MessageText(raw: raw, role: Cl.TypeRole(postScriptName: "Nunito-Regular", size: 15, lineHeight: 22, tracking: 0), contentJson: contentJson)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(16)
                    .accessibilityLabel("Full message text")
            }
            HStack(spacing: 8) {
                ClText(copied ? "Copied to clipboard" : "", Cl.Roles.caption, tone: .tertiary)
                Spacer()
                ClButton("Copy", variant: .ghost, size: .sm, icon: .copy) {
                    UIPasteboard.general.string = textSegments(text: raw, me: nil).map { seg -> String in
                        switch seg {
                        case let .text(t): return t
                        case let .userMention(_, label, _), let .roleMention(_, label): return "@" + label
                        case let .emoji(name, _): return ":" + name + ":"
                        }
                    }.joined()
                    copied = true
                }
                ClButton("Close", size: .sm, action: onClose)
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        // A container: its label names the dialog without replacing its controls' own labels.
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Message from \(sender)")
    }
}

private struct ReactionPill: View {
    let emoji: String
    let count: Int
    let mine: Bool
    let names: [String]
    let onTap: () -> Void
    @State private var who = false
    var body: some View {
        HStack(spacing: 5) {
            EmojiGlyph(emoji: emoji, size: 20)
            Text("\(count)").font(.custom("Nunito-Bold", size: 12.5)).foregroundStyle(mine ? Cl.Colors.lumeText : Cl.Colors.muted)
                .contentTransition(.numericText())
        }
        .padding(.horizontal, 8)
        .frame(minWidth: 48, minHeight: 28)
        .background(mine ? Cl.Colors.lume.opacity(0.15) : Cl.Colors.bright.opacity(0.04), in: Capsule())
        .overlay(Capsule().strokeBorder(mine ? Cl.Colors.lume.opacity(0.3) : Cl.Colors.border.opacity(0.4), lineWidth: 1))
        // Tap toggles yours; long-press lists who reacted (desktop's hover "Reacted" card).
        .onTapGesture(perform: onTap)
        .onLongPressGesture { UIImpactFeedbackGenerator(style: .light).impactOccurred(); who = true }
        .popover(isPresented: $who) {
            VStack(spacing: 0) {
                EmojiGlyph(emoji: emoji, size: 26).padding(.bottom, 4)
                ClText("Reacted", Cl.TypeRole(postScriptName: "Nunito-Regular", size: 11, lineHeight: 14, tracking: 0.55), tone: .tertiary, uppercase: true).padding(.bottom, 4)
                ForEach(Array(names.enumerated()), id: \.offset) { _, n in
                    ClText(n, Cl.TypeRole(postScriptName: "Nunito-Regular", size: 13, lineHeight: 17, tracking: 0))
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .frame(minWidth: 120, maxWidth: 220)
            .compactPopover()
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(emoji), \(count)\(mine ? ", including you" : "")")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction(named: "Who reacted") { who = true }
    }
}

private extension View {
    /// A real popover on iPhone too (iOS 16.4+); older versions show it as a sheet.
    @ViewBuilder func compactPopover() -> some View {
        if #available(iOS 16.4, *) { self.presentationCompactAdaptation(.popover).presentationBackground(Cl.Colors.deep) } else { self }
    }
}

/// Desktop's centred amber pill for a message that could not be shown (V7).
private struct PlaceholderPill: View {
    let m: MessageFfi
    var body: some View {
        let undecryptable = m.contentJson.contains("\"undecryptable\"")
        HStack(spacing: 6) {
            ClIconView(icon: .encrypted, size: 13, color: Cl.Colors.glow)
            ClText(m.contentJson.contains("\"waiting_key\"") ? "Couldn't decrypt — waiting on this channel's key"
                   : undecryptable ? "A message couldn’t be decrypted on this device" : "A message couldn’t be shown", Cl.Roles.rowMeta, tone: .warm)
        }
        .padding(.horizontal, 12).padding(.vertical, 5)
        .background(Cl.Colors.glow.opacity(0.10), in: Capsule())
        .overlay(Capsule().strokeBorder(Cl.Colors.glow.opacity(0.3), lineWidth: 1))
        .frame(maxWidth: .infinity).padding(.vertical, 8)
    }
}

private struct Banner: View {
    let icon: ClIcon
    let title: String
    let snippet: String?
    let onCancel: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            ClIconView(icon: icon, size: 14, color: Cl.Colors.lume)
            ClText([title, snippet.map { String($0.prefix(60)) }].compactMap { $0 }.joined(separator: " · "), Cl.Roles.rowSub, tone: .secondary, lines: 1)
                .frame(maxWidth: .infinity, alignment: .leading)
            ClButton("Cancel", variant: .link, size: .sm, icon: .close, action: onCancel)
        }
        .padding(.leading, 6)
    }
}

enum ServerSave { case hidden, save, remove, pinned }

struct SheetActions {
    let react: (String, Bool) -> Void
    /// Desktop's "More": the full picker.
    let moreReactions: () -> Void
    let reply: () -> Void
    let edit: () -> Void
    let copy: () -> Void
    /// T16: the text in a sheet where any part of it can be selected and copied.
    let selectText: () -> Void
    let copyId: () -> Void
    let save: () -> Void
    /// Pin / Unpin (personal; DMs and groups only — nil in a channel).
    let pin: (() -> Void)?
    let serverSave: ServerSave
    let onServerSave: () -> Void
    let report: () -> Void
    let delete: () -> Void
    let retry: () -> Void
    let discard: () -> Void
    let download: () -> Void
    let copyImage: () -> Void
    /// ui-3 #12: the author's roles (server channels, MANAGE_ROLES).
    var roles: (() -> Void)? = nil
    /// msg-styles: "Add a style" / "Edit style".
    var style: (() -> Void)? = nil
    /// msg-styles: "Show plain" / "Show style" for this message, this session.
    var showPlain: (() -> Void)? = nil
    /// embeds-render: "Remove embed" (a link's URL) on your own sent message.
    var removeEmbed: ((String) -> Void)? = nil
}

/// A pending "Remove embed?" confirmation.
struct RemoveEmbedAsk: Identifiable { let m: MessageFfi; let url: String; var id: String { m.id + url } }

/// The long-press sheet — desktop's right-click menu, with desktop's labels.
private struct MessageSheet: View {
    let m: MessageFfi
    var canReact = true
    var canReply = true
    var canDelete = false
    var canReport = false
    /// Discord import: "About this author" (no profile to open for an unclaimed imported author).
    var aboutImported: (() -> Void)? = nil
    let close: () -> Void
    let actions: SheetActions
    /// One tap = one action (usability U4): taps while the sheet slides away are ignored.
    @State private var fired = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                VStack(alignment: .leading, spacing: 2) {
                    ClText(m.authorName ?? "Message", Cl.Roles.previewAuthor, tone: .secondary)
                    ClText(stickerOf(m).map { "Sticker: \($0.name)" } ?? m.bodyText.map { formatPlain(text: $0) } ?? m.attachment?.filename ?? "", Cl.Roles.previewBody, lines: 2) // desktop toPlainText (spoilers never shown)
                    if m.pinned { ClText("Pinned", Cl.Roles.rowMeta, tone: .tertiary) }
                    else if actions.serverSave == .remove { ClText("Saved to the server", Cl.Roles.rowMeta, tone: .tertiary) }
                    else if m.saveGlyph { ClText("Saved", Cl.Roles.rowMeta, tone: .tertiary) }
                    else if let x = expiry(m) { ClText(x.verbose, Cl.Roles.rowMeta, tone: x.compact == "!" ? .careful : .tertiary) }
                }
                .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
                if m.status == "failed" {
                    ClText("Message not delivered", Cl.Roles.sectionLabel, tone: .careful, uppercase: true).padding(.leading, 8).padding(.top, 6)
                    ClText(Core.shared.engine.sendFailureReason(id: m.id) ?? "Couldn\u{2019}t send", Cl.Roles.caption, tone: .tertiary).padding(.leading, 8).padding(.bottom, 4)
                    item(.refresh, "Retry send", actions.retry)
                    item(.delete, "Discard", actions.discard, careful: true)
                    if !(m.bodyText ?? "").isEmpty && stickerOf(m) == nil { item(.copy, "Copy Text", actions.copy) }
                } else {
                    if canReact { HStack {
                        ForEach(quickReactions, id: \.self) { e in
                            let mine = m.reactions.contains { $0.emoji == e && $0.mine }
                            Text(e).font(.system(size: 22))
                                .frame(width: Cl.Geometry.ReactionKey.size, height: Cl.Geometry.ReactionKey.size)
                                .background(mine ? Cl.Colors.lume.opacity(0.15) : Cl.Colors.surface, in: Circle())
                                .onTapGesture { guard !fired else { return }; fired = true; actions.react(e, !mine); close() }
                                .accessibilityLabel("React \(e)").accessibilityAddTraits(.isButton)
                                .frame(maxWidth: .infinity)
                        }
                        // A real Button: ClIconView hides itself from VoiceOver, label and all.
                        Button { guard !fired else { return }; fired = true; close(); DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { actions.moreReactions() } } label: {
                            ClIconView(icon: .react, size: 20, color: Cl.Colors.muted)
                                .frame(width: Cl.Geometry.ReactionKey.size, height: Cl.Geometry.ReactionKey.size)
                                .background(Cl.Colors.surface, in: Circle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("More reactions")
                        .frame(maxWidth: .infinity)
                    }
                    .padding(.vertical, 6) }
                    if canReply { item(.reply, "Reply", actions.reply) }
                    if canEdit(m) { item(.edit, "Edit", actions.edit) }
                    // Desktop: each sender-built preview on your own message has "Remove embed" (an edit that leaves it out).
                    if let remove = actions.removeEmbed {
                        let sent: [LinkEmbedFfi] = m.embeds.compactMap { if case let .sender(e) = $0, !e.local { return e } else { return nil } }   // a local card is not the sender's
                        ForEach(sent, id: \.url) { e in
                            item(.close, sent.count == 1 ? "Remove embed" : "Remove embed: \(e.site ?? e.host)", { remove(e.url) }, careful: true)
                        }
                    }
                    if let st = actions.style { item(.edit, m.cardStyle != nil ? "Edit style" : "Add a style", st) }
                    // A sticker has no text to copy (its body is only the fallback); desktop offers "Add to My stickers" instead.
                    if let stk = stickerOf(m) {
                        if Core.shared.engine.isMySticker(id: stk.id) { item(.stickerGlyph, "In My stickers", {}) }
                        else { item(.stickerGlyph, "Add to My stickers", { Task { let r = await Core.shared.engine.saveToMyStickers(source: stk.source, id: stk.id, serverId: stk.serverId, name: stk.name); Toasts.show(r.message) } }, now: true) }
                    } else if !(m.bodyText ?? "").isEmpty { item(.copy, "Copy Text", actions.copy, now: true); item(.fileText, "Select Text", actions.selectText) }
                    if let a = m.attachment, a.state != "uploading" {
                        item(.download, "Download", actions.download)
                        if case .image = a.kind { item(.image, "Copy image", actions.copyImage) }
                        if case .gif = a.kind { item(.image, "Copy image", actions.copyImage) }
                    }
                    // Desktop's KLIPY items (ChatPane `klipyRef`): the public CDN link, and a reference-only favourite.
                    if let g = m.klipy {
                        item(.link, "Copy GIF link", { UIPasteboard.general.string = g.media.url }, now: true)
                        let fav = Core.shared.engine.isGifSaved(slug: g.slug)
                        item(.star, fav ? "Remove from favorites" : "Favorite GIF", { try? Core.shared.engine.setGifSaved(gif: g, saved: !fav) }, now: true)
                    }
                    if let sp = actions.showPlain { item(.eye, ShownPlain.shared.ids.contains(m.id) ? "Show style" : "Show plain", sp, now: true) }
                    item(.copy, "Copy Message ID", actions.copyId, now: true)
                    if let uid = m.authorUserId { item(.you, "View Profile") { ProfileNav.shared.open(uid) } }
                    if let about = aboutImported { item(.you, "About this author") { about() } }
                    if let roles = actions.roles { item(.shield, "Roles", roles) }
                    // Desktop's Pin / Save group: Pin first, then Save.
                    if canToggleSave(m), let pin = actions.pin { item(.pin, m.pinned ? "Unpin" : "Pin", pin, now: true) }
                    // Server save sits next to Pin (desktop: Save to server / Remove from server / "Saved (pinned)").
                    if canToggleSave(m) {
                        switch actions.serverSave {
                        case .save: item(.archive, "Save to server", actions.onServerSave)
                        case .remove: item(.archive, "Remove from server", actions.onServerSave)
                        case .pinned: item(.archive, "Saved (pinned): Unpin first", {})
                        case .hidden: EmptyView()
                        }
                    }
                    if canToggleSave(m) && !m.pinned { item(.saveFloppy, m.saved ? "Remove from my saves" : "Save for me", actions.save, now: true) }
                    if canReport { item(.report, "Report Message", actions.report, careful: true) }
                    if canDelete { item(.delete, m.isMine ? "Delete" : "Delete (moderator)", actions.delete, careful: true) }
                }
            }
            .padding(16)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }

    /// `now`: a state-only action (copy, save, pin) runs at once, so its result is already there
    /// behind the sliding sheet; the rest (focus, another sheet, a dialog) run once it has gone.
    private func item(_ icon: ClIcon, _ label: String, _ f: @escaping () -> Void, careful: Bool = false, now: Bool = false) -> some View {
        HStack(spacing: 14) {
            ClIconView(icon: icon, size: 20, color: careful ? Cl.Colors.flash : Cl.Colors.muted)
            ClText(label, Cl.Roles.actionItem, tone: careful ? .careful : .body)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .frame(minHeight: Cl.Geometry.ActionItem.minHeight)
        .contentShape(Rectangle())
        .onTapGesture {
            guard !fired else { return }
            fired = true
            if now { f(); close() } else { close(); DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { f() } }
        }
        .accessibilityAddTraits(.isButton)
    }
}

/// Lets a full-screen cover show what is behind it (the lightbox's 92 % black is its own layer).
private struct ClearBackground: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let v = UIView()
        DispatchQueue.main.async { v.superview?.superview?.backgroundColor = .clear }
        return v
    }
    func updateUIView(_ v: UIView, context: Context) {}
}


/// "Ada is typing…" above the composer, with the hopping dots (desktop ChatPane).
private struct TypingLine: View {
    let conversationId: String
    @ObservedObject private var core = Core.shared
    @State private var label: String?
    /// The core is asked off the main thread (the typing set changes on every keystroke of a peer).
    private func refreshLabel() {
        let id = conversationId
        Task { label = await engineIO { Core.shared.engine.typingLabel(conversationId: id) } }
    }
    var body: some View {
        Group {
            if let label {
                HStack(spacing: 8) {
                    ClTypingDots(color: Cl.Colors.lume, dot: 5, gap: 3)
                    ClText(label, Cl.Roles.caption, tone: .secondary).lineLimit(1)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 18).padding(.vertical, 2)
                .transition(.opacity)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.updatesFrequently)
            }
        }
        .animation(.easeOut(duration: 0.18), value: label)
        .onAppear { refreshLabel() }
        .onReceive(core.events) { e in
            switch e {
            case let .typing(id) where id == conversationId: refreshLabel()
            case let .messagesChanged(ids) where ids.contains(conversationId): refreshLabel()
            default: break
            }
        }
    }
}


/// Message text with desktop's mention pills (`.mention`: lume 12 % wash, lume, 700).
private struct MessageText: View {
    @Environment(\.channelColors) private var channelColors
    @Environment(\.cardInk) private var cardInk
    let raw: String
    let role: Cl.TypeRole
    /// The message's content (its `channel_refs` become `#channel` links in a server channel).
    var contentJson: String? = nil
    @Environment(\.emojiServerId) private var serverId
    @ObservedObject private var serverEmojis = ServerEmojis.shared
    /// Bumped when an emoji list or the channel list may have changed (links show the CURRENT name).
    @State private var tick = 0
    /// A long message's cut-down preview (close a dangling fence).
    var truncated = false
    var body: some View {
        let fmt = FormattedCache.shared.get(raw, truncated: truncated)
        let style = contentJson.map { RowFacts.styleOf($0) }
        if !fmt.plain {
            // Desktop's formatting (FormattedText.swift); each text run through the same leaf renderer as before.
            // ios-round-4: the leaf is built here, outside PlainMessageText's own environment, so the channel's role colours are
            // handed over explicitly (role mentions kept the default pill colour); custom emoji become inline images (they were
            // drawn as `:name:`). An animated emoji draws its still frame inside formatting.
            let side = role.size * 1.375
            FormattedMessageView(fmt: fmt, role: withMessageStyle(role, style), baseSize: role.size) { t in
                var out: [FmtLeafPiece] = []
                var run = AttributedString()
                let leafView = PlainMessageText(raw: t, role: role, contentJson: contentJson, colors: channelColors, detached: true, ink: cardInk)
                for seg in ChatSegmentCache.shared.get(text: t, me: Core.shared.me, serverId: serverId, contentJson: contentJson, version: serverEmojis.version &+ tick &* 1_000_003) {
                    guard case let .emoji(name, id) = seg else { run += leafView.attributedSegment(seg); continue }
                    if !run.characters.isEmpty { out.append(.text(run)); run = AttributedString() }
                    if id.hasPrefix("p_") {
                        if let img = PersonalEmojis.still(id, side: side) { out.append(.image(img, side)) } else { out.append(.text(AttributedString(":" + name + ":"))) }
                    } else if let sid = serverId, let img = serverEmojis.still(sid, id, side: side) {
                        out.append(.image(img, side))
                    } else {
                        let state = serverEmojis.state(serverId, id)
                        if let sid = serverId, state == "resolved" { DispatchQueue.main.async { serverEmojis.request(sid, id) } }
                        out.append(.symbol(state == "unavailable" ? "questionmark.square.dashed" : "face.smiling"))
                    }
                }
                if !run.characters.isEmpty { out.append(.text(run)) }
                return out
            }
        } else {
            PlainMessageText(raw: fmt.plainText, role: RowFacts.jumboScale(fmt.plainText) > 1 ? role : withMessageStyle(role, style), contentJson: contentJson)
        }
    }
}

/// The unformatted path (as before formatting): one Text with mention pills, emoji and links.
private struct PlainMessageText: View {
    @Environment(\.channelColors) private var envColors
    let raw: String
    let role: Cl.TypeRole
    var contentJson: String? = nil
    /// Set when this renderer is used as a leaf outside the view tree (formatted messages): the environment is not there.
    var colors: ChannelColors? = nil
    private var channelColors: ChannelColors { colors ?? envColors }
    /// ios-jank: true when built as a leaf OUTSIDE the view tree (formatted messages): reading `@Environment` there is a SwiftUI runtime-issue fault (logged with a backtrace on every call) that only ever yields the default.
    var detached = false
    /// A card's ink (msg-styles), handed over like `colors` when used as a leaf outside the view tree.
    var ink: CardInk? = nil
    @Environment(\.cardInk) private var envInk
    private var cardInkNow: CardInk? { detached ? ink : (ink ?? envInk) }
    @Environment(\.emojiServerId) private var serverId
    @ObservedObject private var serverEmojis = ServerEmojis.shared
    @State private var tick = 0
    var body: some View {
        let _ = (serverEmojis.version, tick)
        let ui = UIFont(name: role.postScriptName, size: role.size) ?? .systemFont(ofSize: role.size)
        let extra = max(0, role.lineHeight - ui.lineHeight)
        mixedOrComposed(emojiSide: emojiOnly ? role.size : role.size * 1.375)
            .font(.custom(role.postScriptName, size: role.size, relativeTo: .body))
            .tracking(role.tracking)   // Settings → Accessibility → Letter spacing (the role carries it)
            .lineSpacing(extra)
            .padding(.vertical, extra / 2)
            .foregroundStyle(cardInkNow?.color ?? Cl.Colors.text.opacity(0.9))
            .tint(Cl.Colors.lumeText)   // app themes: links draw in the tint; the readable accent shade (Dark: unchanged)
            .cardTextEffects(cardInkNow)
            // Desktop's validated external open: http(s) only, never another scheme.
            .environment(\.openURL, OpenURLAction { url in
                // A mention pill opens that person's profile; anything else is a web link.
                if url.scheme == "cipherline-profile" { ProfileNav.shared.open(url.host); return .handled }
                if url.scheme == "cipherline-channel" { ChannelNav.open(url.lastPathComponent); return .handled }
                openLink(url.absoluteString); return .handled
            })
            .onReceive(Core.shared.events) { e in if case .ownDataChanged = e { tick += 1 } else if case .serversChanged = e { tick += 1 } }
    }

    @ClReduceMotion private var reduceMotion

    /// G14: a message with an animated personal / server emoji draws its emoji as live animated
    /// views (honouring "Automatically play GIFs" and Reduce Motion) in a flow with the text
    /// chunks; otherwise the single `Text` with still frames (it wraps and selects best).
    @ViewBuilder private func mixedOrComposed(emojiSide: CGFloat) -> some View {
        let segs = ChatSegmentCache.shared.get(text: raw, me: Core.shared.me, serverId: serverId, contentJson: contentJson, version: serverEmojis.version &+ tick &* 1_000_003)
        // Animated emoji: desktop `useImageMode('emoji')` (reduced motion / "Only when tapped" / "Never" keep them still).
        if !reduceMotion, A11yStore.shared.imageMode("emoji") == "always", segs.contains(where: { seg in
            if case let .emoji(_, id) = seg { return AnimatedEmojiProbe.isAnimated(id, serverId: serverId) }
            return false
        }) {
            InlineFlow {
                ForEach(Array(mixedItems(segs).enumerated()), id: \.offset) { _, it in
                    switch it {
                    case let .text(a): Text(a)
                    case let .emoji(name, id):
                        if id.hasPrefix("p_") { PersonalEmojiImage(id: id, name: name, size: emojiSide) }
                        else { ServerEmojiImage(serverId: serverId, id: id, name: name, size: emojiSide) }
                    }
                }
            }
        } else {
            composed(emojiSide: emojiSide)
        }
    }

    private enum MixedItem { case text(AttributedString), emoji(String, String) }
    private func mixedItems(_ segs: [ChatSegmentFfi]) -> [MixedItem] {
        var out: [MixedItem] = []
        var run = AttributedString()
        for seg in segs {
            if case let .emoji(name, id) = seg {
                if !run.characters.isEmpty { out.append(.text(run)); run = AttributedString() }
                out.append(.emoji(name, id))
            } else { run += attributedSegment(seg) }
        }
        if !run.characters.isEmpty { out.append(.text(run)) }
        return out
    }

    /// Desktop's jumbo rule, token-aware: only emoji (native and/or custom) and spaces. The role
    /// is already scaled for it, so custom images are exactly 1em here.
    private var emojiOnly: Bool { RowFacts.jumboScale(raw) > 1 }

    /// The text with each personal emoji (`<:name:p_…>`) drawn inline as its image (desktop
    /// PersonalEmojiImage; a still frame inside text) — or the unavailable glyph's `:name:`.
    private func composed(emojiSide: CGFloat) -> Text {
        var out = Text("")
        var run = AttributedString()
        for seg in ChatSegmentCache.shared.get(text: raw, me: Core.shared.me, serverId: serverId, contentJson: contentJson, version: serverEmojis.version &+ tick &* 1_000_003) {
            if case let .emoji(name, id) = seg {
                out = out + Text(run); run = AttributedString()
                if id.hasPrefix("p_") {
                    if let img = PersonalEmojis.still(id, side: emojiSide) { out = out + Text(Image(uiImage: img)).baselineOffset(-emojiSide * 0.2) }
                    else { out = out + Text(":" + name + ":").foregroundColor(Cl.Colors.faint) }
                } else if let sid = serverId, let img = serverEmojis.still(sid, id, side: emojiSide) {
                    out = out + Text(Image(uiImage: img)).baselineOffset(-emojiSide * 0.2)
                } else {
                    // Loading (the list or the image) or gone: a small muted glyph, never the raw `:name:`.
                    let state = serverEmojis.state(serverId, id)
                    if let sid = serverId, state == "resolved" { DispatchQueue.main.async { serverEmojis.request(sid, id) } }
                    out = out + Text(Image(systemName: state == "unavailable" ? "questionmark.square.dashed" : "face.smiling")).foregroundColor(Cl.Colors.faint)
                }
            } else {
                run += attributedSegment(seg)
            }
        }
        return out + Text(run)
    }

    fileprivate func attributedSegment(_ seg: ChatSegmentFfi) -> AttributedString {
        var out = attributedSegmentPlain(seg)
        // Inside a card with its own text colour, links and mentions take that colour (desktop message-card.css, data-card-fg).
        if let c = cardInkNow?.color {
            for run in out.runs where run.link != nil { out[run.range].foregroundColor = c; out[run.range].underlineStyle = .single }
            if case .userMention = seg { out.foregroundColor = c; out.backgroundColor = c.opacity(0.16) }
            if case .roleMention = seg { out.foregroundColor = c; out.backgroundColor = c.opacity(0.16) }
        }
        return out
    }

    private func attributedSegmentPlain(_ seg: ChatSegmentFfi) -> AttributedString {
        var out = AttributedString()
        for seg in [seg] {
            switch seg {
            case let .text(t): out += Self.inlineEmoji(withLinks(t), plain: t, role: role, jumbo: emojiOnly)
            case let .userMention(id, label, me):
                // Tap a mention to open that person's profile (desktop handleMentionClick).
                // @everyone / @here: a stronger pill, not clickable. Your own mention: amber.
                var p = id == nil ? pill("@" + label, tint: Cl.Colors.lume, wash: 0.20) : me ? pill("@" + label, tint: Cl.Colors.glow, wash: 0.25) : pill("@" + label)
                // M-01: tappable only when the id is a person this device knows (desktop isUserKnown).
                if let id, Core.shared.engine.userKnown(userId: id), let u = profileURL(id) { p.link = u }
                out += p
            case let .roleMention(rid, label):
                if let hex = channelColors.role[rid], let c = Color(hex: hex) { out += pill("@" + label, tint: c, wash: 0.20, ink: ClTheme.nameColor(hex) ?? c) } else { out += pill("@" + label) }
            case let .emoji(name, _): out += AttributedString(":" + name + ":")
            // Desktop ChannelRefPill: a tappable link to a channel you can see, else inert.
            case let .channelRef(channelId, label, _, kind):
                var p = AttributedString("\u{2009}" + (kind == "call" ? "\u{1F50A} " : "#") + label + "\u{2009}")
                // ux-polish (Android twin): desktop's white/7 wash alone was 1.17:1 against the row and the
                // owner couldn't see the chip; a stronger wash plus an underline in white/45 (≥ 4.2:1
                // against every row) marks a link. Text stays ≥ 9:1. SwiftUI text can't frame a run.
                p.foregroundColor = channelId == nil ? Cl.Colors.muted : Cl.Colors.text
                p.backgroundColor = Cl.Colors.bright.opacity(channelId == nil ? 0.06 : 0.14)
                if channelId != nil { p.underlineStyle = Text.LineStyle(pattern: .solid, color: Cl.Colors.bright.opacity(0.45)) }
                p.font = .custom("Nunito-Bold", size: role.size, relativeTo: .body)
                if let channelId, let u = URL(string: "cipherline-channel:///\(channelId)") { p.link = u }
                out += p
            }
        }
        return out
    }

    /// T9: native emoji inside text at 1.25em (desktop renderTextWithEmoji); a jumbo
    /// (emoji-only) message is already scaled as a whole.
    private static func inlineEmoji(_ a: AttributedString, plain: String, role: Cl.TypeRole, jumbo: Bool) -> AttributedString {
        guard !jumbo else { return a }
        var out = a
        let u16 = Array(plain.utf16)
        for r in RowFacts.spansIn(plain) {
            let s = Int(r.start), e = Int(r.end)
            guard s < e, e <= u16.count,
                  let lo = String(utf16CodeUnits: Array(u16[..<s]), count: s).count as Int?,
                  let len = String(utf16CodeUnits: Array(u16[s..<e]), count: e - s).count as Int? else { continue }
            let start = out.characters.index(out.startIndex, offsetBy: lo)
            let end = out.characters.index(start, offsetBy: len)
            out[start..<end].font = .custom(role.postScriptName, size: role.size * 1.25)
        }
        return out
    }

    /// Desktop renderTextWithLinks: each `https?://` link in lume and tappable.
    private func withLinks(_ t: String) -> AttributedString {
        var out = AttributedString()
        let u16 = Array(t.utf16)
        var at = 0
        for l in RowFacts.linksIn(t) {
            let s = Int(l.start), e = Int(l.end)
            guard s >= at, e <= u16.count, let url = URL(string: l.url) else { continue }
            out += AttributedString(String(utf16CodeUnits: Array(u16[at..<s]), count: s - at))
            var link = AttributedString(String(utf16CodeUnits: Array(u16[s..<e]), count: e - s))
            link.link = url
            link.foregroundColor = Cl.Colors.lumeText   // app themes: the readable accent shade (Dark: unchanged)
            // Settings → Accessibility → Underline links (or iOS Differentiate Without Colour): not colour alone.
            if A11yStore.shared.underlineLinks { link.underlineStyle = .single }
            out += link
            at = e
        }
        out += AttributedString(String(utf16CodeUnits: Array(u16[at...]), count: u16.count - at))
        return out
    }

    /// Desktop ChatPane pills: accent / own-mention pills draw in the theme's own `-text` token (`text-cl-lume-text`,
    /// `text-cl-glow-text`), a role pill in `readableNameColor(roleColor)` (`ink`). The extra phone-only lift toward white
    /// until 4.5:1 is GONE (owner 2026-11-26: no automatic contrast adjustments of anyone's colours).
    private func pill(_ label: String, tint: Color = Cl.Colors.lume, wash: Double = 0.16, ink: Color? = nil) -> AttributedString {
        // Thin spaces stand in for the pill's 6 px side padding.
        var p = AttributedString("\u{2009}" + label + "\u{2009}")
        p.foregroundColor = ink ?? ClTheme.readableText(tint)
        p.backgroundColor = tint.opacity(wash)
        p.font = .custom(A11yStore.shared.face("Nunito-Bold", bold: false).name, size: role.size, relativeTo: .body)
        return p
    }
}



/// T16 (desktop: drag-select any part of a message). Touch can't drag-select inside a row whose
/// long-press opens the menu, so "Select Text" shows the text here, selectable like any text view.
private struct SelectTextSheet: View {
    let text: String
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ClText("Select Text", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
            SelectableText(text: text)
        }
        .padding(16)
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

private struct SelectableText: UIViewRepresentable {
    let text: String
    func makeUIView(context: Context) -> UITextView {
        let v = UITextView()
        v.isEditable = false
        v.isSelectable = true
        v.backgroundColor = .clear
        v.textColor = UIColor(Cl.Colors.text)
        v.font = UIFont(name: Cl.Roles.body.postScriptName, size: Cl.Roles.body.size) ?? .systemFont(ofSize: 15)
        v.dataDetectorTypes = []
        v.accessibilityIdentifier = "select-text"
        return v
    }
    func updateUIView(_ v: UITextView, context: Context) { if v.text != text { v.text = text } }
}


/// Whether a personal / server emoji's image is animated (decoded once per id).
enum AnimatedEmojiProbe {
    private static var cache: [String: Bool] = [:]
    @MainActor static func isAnimated(_ id: String, serverId: String?) -> Bool {
        if let c = cache[id] { return c }
        let data: Data? = id.hasPrefix("p_") ? PersonalEmojis.bytes(id) : ServerEmojis.shared.bytes(serverId, id)
        guard let data else { return false }   // not downloaded yet: probe again next render
        let v = PersonalEmojis.animated(data)?.images != nil
        cache[id] = v
        return v
    }
}

/// Text chunks and emoji views on shared lines: a chunk that fits the rest of the line stays on
/// it, otherwise it wraps to full width on the next line.
struct InlineFlow: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? 320
        return layout(w, subviews).size
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (i, f) in layout(bounds.width, subviews).frames.enumerated() {
            subviews[i].place(at: CGPoint(x: bounds.minX + f.minX, y: bounds.minY + f.minY), proposal: ProposedViewSize(width: f.width, height: f.height))
        }
    }
    private func layout(_ w: CGFloat, _ subviews: Subviews) -> (size: CGSize, frames: [CGRect]) {
        var frames: [CGRect] = []
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0, maxX: CGFloat = 0
        for s in subviews {
            var sz = s.sizeThatFits(.unspecified)
            if sz.width > w { sz = s.sizeThatFits(ProposedViewSize(width: w, height: nil)) }
            if x > 0, x + sz.width > w { x = 0; y += rowH; rowH = 0 }
            frames.append(CGRect(x: x, y: y, width: min(sz.width, w), height: sz.height))
            x += sz.width; rowH = max(rowH, sz.height); maxX = max(maxX, x)
        }
        return (CGSize(width: min(maxX, w), height: y + rowH), frames)
    }
}


/// Arrival drift: a message that arrives (or that you send) while the thread is open fades in and
/// rises 10 pt over 450 ms (desktop / Android). Rows already there when the thread opened don't.
private struct ArrivalDrift: ViewModifier {
    let active: Bool
    @State private var shown = false
    @ClReduceMotion private var reduce
    func body(content: Content) -> some View {
        let settled = !active || reduce || shown
        content
            .opacity(settled ? 1 : 0)
            .offset(y: settled ? 0 : 10)
            .onAppear {
                guard active, !reduce, !shown else { return }
                withAnimation(.cl(Cl.Easings.decelerate, 450)) { shown = true }
            }
    }
}


#if DEBUG
/// DEBUG gallery only (UI/DiscordClaims.swift): one real message row from a canned message.
func discordGalleryMessageRow(_ m: MessageFfi, header: Bool) -> some View {
    MessageRow(m: m, header: header, highlighted: false, onTap: {}, onDoubleTap: {}, onLongPress: {}, onReaction: { _, _ in }, onQuote: {}, onUndelivered: {}, onSaveFile: {}, onOpenImage: { _ in }, onDiscard: {}, serverId: "srv")
}
#endif

