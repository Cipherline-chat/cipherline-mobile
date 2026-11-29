import SwiftUI
import UIKit

// New chat-row views and helpers for the chat-rows-drafts lane (docs/handoff/chat-rows-drafts.md).
// Kept out of ThreadView.swift so concurrent lanes do not collide in that file.

// MARK: call bar (desktop CP:7474-7520)

private func fmtSecs(_ s: Int) -> String {
    let x = max(0, s), h = x / 3600, m = (x % 3600) / 60, sec = x % 60
    return h > 0 ? String(format: "%d:%02d:%02d", h, m, sec) : String(format: "%02d:%02d", m, sec)
}

/// A full-width pill: green "X started a call · mm:ss" (ticking) while active, grey "Call ended · mm:ss".
struct CallBarRow: View {
    let m: MessageFfi
    var body: some View {
        let call = m.call
        let active = call?.state == "active"
        let name = m.authorName ?? (m.isMine ? "You" : "Unknown User")
        let text = call?.state == "ended" ? "Call ended" : "\(name) started a call"
        let tint = active ? Cl.Colors.ok : Cl.Colors.faint
        HStack(spacing: 10) {
            Rectangle().fill(Cl.Colors.bright.opacity(0.05)).frame(height: 1)
            HStack(spacing: 8) {
                ClIconView(icon: .phoneCall, size: 12, color: tint)
                ClText(text, Cl.Roles.rowMeta, color: tint)
                if active, let started = call?.startedAtMs {
                    TimelineView(.periodic(from: .now, by: 1)) { ctx in
                        let secs = Int(ctx.date.timeIntervalSince1970 * 1000 - Double(started)) / 1000
                        HStack(spacing: 8) {
                            ClText("·", Cl.Roles.rowMeta, color: tint.opacity(0.5))
                            Text(fmtSecs(secs)).font(.system(size: 11, weight: .bold, design: .monospaced)).foregroundStyle(tint)
                        }
                    }
                } else if let label = call?.durationLabel, active || call?.state == "ended" {
                    ClText("·", Cl.Roles.rowMeta, color: tint.opacity(0.5))
                    Text(label).font(.system(size: 11, weight: .bold, design: .monospaced)).foregroundStyle(tint)
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 5)
            .background(active ? Cl.Colors.ok.opacity(0.08) : Cl.Colors.bright.opacity(0.03), in: Capsule())
            .overlay(Capsule().strokeBorder(active ? Cl.Colors.ok.opacity(0.2) : Cl.Colors.bright.opacity(0.06), lineWidth: 1))
            .accessibilityElement(children: .combine)
            .layoutPriority(1)   // the hairlines flex; without this they squeeze the pill into a blob
            if active { CallBarJoin(conversationId: m.conversationId) }
            Rectangle().fill(Cl.Colors.bright.opacity(0.05)).frame(height: 1)
        }
        .padding(.vertical, 8).padding(.horizontal, 12)
    }
}

/// The live call bar's action (desktop ChatPane call bar "Join Call" / return when in it): Join
/// merges into the running call (`CallManager.start` joins a live call instead of ringing again).
/// Mirrors Android `CallBarJoin`.
private struct CallBarJoin: View {
    let conversationId: String
    @ObservedObject private var calls = CallManager.shared
    var body: some View {
        let inIt: Bool = {
            if case let .inCall(_, _, _, src) = calls.state, case let .dm(cid) = src { return cid == conversationId }
            return false
        }()
        ClButton(inIt ? "Return" : "Join", variant: inIt ? .ghost : .primary, size: .sm, icon: .phoneCall, accessibilityLabel: inIt ? "Return to call" : "Join call") {
            if inIt { calls.minimized = false }
            else {
                let title = Core.shared.engine.conversation(conversationId: conversationId)?.title ?? "Call"
                calls.start(conversationId: conversationId, title: title, video: false)
            }
        }
    }
}

/// Refresh the thread's call bars when it opens and about every 30 s while an active one is on screen.
struct CallRowsRefresh: ViewModifier {
    let conversationId: String
    let hasActive: Bool
    /// perf-f: false while the thread is only pre-built off screen (a press, before the tap): no network until it opens.
    var live = true
    private struct Key: Hashable { let id: String; let live: Bool }
    private struct ActiveKey: Hashable { let active: Bool; let live: Bool }
    func body(content: Content) -> some View {
        content
            .task(id: Key(id: conversationId, live: live)) { if live { try? await Core.shared.engine.callRowsRefresh(conversationId: conversationId) } }
            .task(id: ActiveKey(active: hasActive, live: live)) {
                while live, hasActive, !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 30_000_000_000)
                    if Task.isCancelled { break }
                    try? await Core.shared.engine.callRowsRefresh(conversationId: conversationId)
                }
            }
    }
}

// MARK: system rows, placeholders

/// A member event / legacy system line: a centred quiet pill; long-press offers "Remove from my view".
struct SystemRow: View {
    let m: MessageFfi
    @State private var confirm = false
    /// Settings → Accessibility → Message text size reaches system rows too (desktop `--cl-msg-text-px`).
    @ObservedObject private var a11y = A11yStore.shared
    @Environment(\.dynamicTypeSize) private var dts
    /// `server` = a stored member-event row (delete for everyone, needs MANAGE_MESSAGES); `local` = hide here; `none` = no control.
    private var mode: String { Core.shared.engine.systemRowDeleteMode(messageId: m.id) }
    var body: some View {
        if let text = m.systemText {
            HStack(spacing: 6) {
                switch m.systemTint {
                case "join": ClIconView(icon: .plus, size: 12, color: Cl.Colors.ok)
                case "leave": ClIconView(icon: .close, size: 12, color: Cl.Colors.flash)
                default: EmptyView()
                }
                ClText(text, a11y.messageRole(Cl.Roles.rowMeta, dts: dts, bold: false, sizeOnly: true), tone: .tertiary, align: .center)
            }
            .padding(.horizontal, 12).padding(.vertical, 5)
            .background(Cl.Colors.bright.opacity(0.03), in: Capsule())
            .overlay(Capsule().strokeBorder(Cl.Colors.bright.opacity(0.06), lineWidth: 1))
            .frame(maxWidth: .infinity).padding(.vertical, 6)
            .contentShape(Rectangle())
            .onLongPressGesture(minimumDuration: 0.4) { if mode != "none" { confirm = true } }
            .accessibilityElement(children: .combine)
            // Desktop buildDeleteConfirmCopy: stored row = moderator delete for everyone, client-only line = hide here.
            .confirmationDialog(mode == "server" ? "Delete this message as a moderator?" : "Remove this message from your view?", isPresented: $confirm, titleVisibility: .visible) {
                Button(mode == "server" ? "Delete" : "Remove", role: .destructive) { try? Core.shared.engine.deleteSystemRow(messageId: m.id) }
            } message: {
                if mode == "server" { Text("It is removed for everyone in this channel.") }
            }
        }
    }
}

/// An amber placeholder pill. `run` ≥ 2 = that many consecutive "waiting on the channel key" rows in one.
struct PlaceholderRow: View {
    let m: MessageFfi
    let run: Int
    let inChannel: Bool
    var body: some View {
        let reason = placeholderReason(m.contentJson)
        let text = run >= 2 ? keyRunLabel(count: UInt32(run)) : placeholderLabel(reason: reason, inChannel: inChannel)
        HStack(spacing: 6) {
            ClIconView(icon: .encrypted, size: 13, color: Cl.Colors.glow)
            ClText(text, Cl.Roles.rowMeta, tone: .warm)
        }
        .padding(.horizontal, 12).padding(.vertical, 5)
        .background(Cl.Colors.glow.opacity(0.10), in: Capsule())
        .overlay(Capsule().strokeBorder(Cl.Colors.glow.opacity(0.3), lineWidth: 1))
        .frame(maxWidth: .infinity).padding(.vertical, 8)
    }
}

func placeholderReason(_ contentJson: String) -> String {
    guard let d = contentJson.data(using: .utf8), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { return "" }
    return (o["reason"] as? String) ?? ""
}

/// "This is the beginning of #name." once a channel is loaded to its start.
struct StartOfChatNote: View {
    let title: String?
    var body: some View {
        let t = title.flatMap { $0.isEmpty ? nil : ($0.hasPrefix("#") ? $0 : "#\($0)") } ?? "this channel"
        ClText("This is the beginning of \(t).", Cl.Roles.caption, tone: .tertiary, align: .center)
            .frame(maxWidth: .infinity).padding(.top, 4).padding(.bottom, 14)
    }
}

/// Desktop's floating "Jump to latest" pill.
struct JumpToLatest: View {
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                ClIconView(icon: .chevronDown, size: 16, color: Cl.Colors.text)
                ClText("Jump to latest", Cl.Roles.caption)
            }
            .padding(.horizontal, 14).padding(.vertical, 8)
            .background(Cl.Colors.raise, in: Capsule())
            .overlay(Capsule().strokeBorder(Cl.Colors.border, lineWidth: 1.5))
        }
        .buttonStyle(.plain).accessibilityLabel("Jump to latest")
    }
}

// MARK: reactions wrap (Android FlowRow)

/// Lays children out left to right and wraps to the next line, like Compose's FlowRow.
struct FlowLayout: Layout {
    var spacing: CGFloat = 6
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0, maxX: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > 0, x + sz.width > w { x = 0; y += rowH + spacing; rowH = 0 }
            x += sz.width + spacing; rowH = max(rowH, sz.height); maxX = max(maxX, x - spacing)
        }
        return CGSize(width: maxX, height: y + rowH)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, rowH: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > bounds.minX, x + sz.width > bounds.maxX { x = bounds.minX; y += rowH + spacing; rowH = 0 }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(sz))
            x += sz.width + spacing; rowH = max(rowH, sz.height)
        }
    }
}

// MARK: links, invites, navigation requests

/// Cross-screen requests from message rows (invite card "Go to Server", an invite link in text).
final class ChatNav: ObservableObject {
    static let shared = ChatNav()
    @Published var openServer: String?
    /// notif-back: select this server on the (live) Servers tab, as a rail tap does. ServersView consumes and clears it.
    @Published var selectServer: String?
    @Published var invite: String?
    /// A gentle one-line alert (a friend link that matched nobody).
    @Published var notice: String?
}

/// Open a tapped link: a Cipherline invite URL opens the invite flow in-app (desktop onInviteClick), anything else the browser.
func openLink(_ url: String, label: String? = nil) {
    if let code = inviteCodeOf(url: url) { ChatNav.shared.invite = code }
    else if let code = FriendLink.codeOf(url) { FriendLink.handle(code: code) }   // a friend's profile-share link: their profile (we are signed in to tap in a chat)
    else if ThemeLinks.shared.open(url) {}   // app themes: the preview page in the app (never the browser, never fetched)
    // Everything else: the leaving-Cipherline check (look-alike / punycode / user@ addresses are "suspicious" there and shown raw).
    else { openExternalLink(url, label: label) }
}

struct InviteSheet: View {
    let code: String
    let onClose: () -> Void
    var body: some View {
        VStack(spacing: 12) {
            InviteCard(code: code)
            ClButton("Close", variant: .ghost, size: .sm, fullWidth: true, action: onClose)
        }
        .padding(16).frame(maxWidth: .infinity, alignment: .top)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .clHugSheet()
    }
}

// MARK: drafts (desktop composerDrafts.ts)

/// Restores the saved draft when the composer opens, saves 400 ms after the last keystroke, removes a blank draft at once,
/// and flushes on leaving. While an edit is open the pre-edit draft is what is kept.
struct DraftSync: ViewModifier {
    let conversationId: String
    @Binding var draft: String
    let editing: Bool
    let draftBefore: String
    /// perf-f: false while the thread is only pre-built off screen: it may read the draft, but writes nothing (a dropped pre-build must never
    /// overwrite the saved draft, e.g. with "" before its read came back).
    var live = true
    @State private var wentLive = false
    @State private var saving: Task<Void, Never>?
    private var kept: String { editing ? draftBefore : draft }
    func body(content: Content) -> some View {
        content
            .onAppear {
                // perf wiring: ThreadPrefetch seeds the draft, so this is normally a no-op; a miss reads it on a worker (not main), and never
                // overwrites what was typed in the meantime.
                guard draft.isEmpty else { return }
                let engine = Core.shared.engine, id = conversationId
                Task { let d = await engineIO { engine.draftGet(conversationId: id) }; if draft.isEmpty && !d.isEmpty { draft = d } }
            }
            .onAppear { if live { wentLive = true } }
            .onChange(of: live) { if $0 { wentLive = true } }
            .onChange(of: kept) { text in
                guard live else { return }
                saving?.cancel()
                if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Core.shared.engine.draftSet(conversationId: conversationId, text: "")
                } else {
                    saving = Task {
                        try? await Task.sleep(nanoseconds: 400_000_000)
                        if !Task.isCancelled { Core.shared.engine.draftSet(conversationId: conversationId, text: text) }
                    }
                }
            }
            .onDisappear { saving?.cancel(); if wentLive { Core.shared.engine.draftSet(conversationId: conversationId, text: kept) } }
    }
}

/// A list row's second line: italic "Draft: …" when there is a draft, else the normal preview.
struct PreviewOrDraft: View {
    let draft: String?
    let preview: String
    let role: Cl.TypeRole
    let color: Color
    var body: some View {
        if let draft {
            HStack(spacing: 0) {
                ClText("Draft: ", role, tone: .warm, lines: 1).italic()
                ClText(draft, role, color: color, lines: 1).italic()
            }
        } else {
            ClText(preview, role, color: color, lines: 1)
        }
    }
}

// MARK: share into the app ("Open in Cipherline")

/// share-redo: a file another app opens in Cipherline ("Open in…", a document handed over) goes into the same share sheet as the
/// Share Extension's (Share/ShareSheetView.swift): any chats / channels, a message, Send. Replaces the old 20-chat "Share to…" list.
@MainActor
final class InAppShare: ObservableObject {
    static let shared = InAppShare()
    @Published var model: ShareModel?

    func offer(_ url: URL) {
        // Copy at once: the security-scoped original goes away when the handler returns.
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        // A second file while the sheet is still picking joins it.
        if let m = model, m.sends.isEmpty, let batch = m.batch {
            if let it = ShareItem.adopt(url, into: batch, move: false) { m.setContent(items: m.items + [it], text: m.text) }
            return
        }
        guard let batch = ShareStore.newBatch(), let it = ShareItem.adopt(url, into: batch, move: false) else { return }
        let m = ShareModel(inExtension: false)
        m.batch = batch
        m.setContent(items: [it], text: nil)
        m.onFinish = { [weak self] in self?.close() }
        m.onOpen = { [weak self] id in self?.close(); if let id, !id.isEmpty { Push.shared.openRequest = id } }
        model = m
        m.ready(Core.shared.engine)
    }

    func close() {
        model?.teardown()
        model = nil
    }
}

// MARK: camera

/// The system camera for the paperclip menu. NSCameraUsageDescription is already in Info.plist.
struct CameraPicker: UIViewControllerRepresentable {
    let onPhoto: (UIImage) -> Void
    @Environment(\.dismiss) private var dismiss
    func makeUIViewController(context: Context) -> UIImagePickerController {
        let p = UIImagePickerController()
        p.sourceType = UIImagePickerController.isSourceTypeAvailable(.camera) ? .camera : .photoLibrary
        p.delegate = context.coordinator
        return p
    }
    func updateUIViewController(_ vc: UIImagePickerController, context: Context) {}
    func makeCoordinator() -> Coordinator { Coordinator(self) }
    final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let parent: CameraPicker
        init(_ p: CameraPicker) { parent = p }
        func imagePickerController(_ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
            if let img = info[.originalImage] as? UIImage { parent.onPhoto(img) }
            parent.dismiss()
        }
        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { parent.dismiss() }
    }
}

/// A camera / pasteboard image → a staged file (JPEG, like a photo picked from the library).
func stageImage(_ img: UIImage, prefix: String) -> StagedFile? {
    guard let data = img.jpegData(compressionQuality: 0.9) else { return nil }
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(prefix)-\(Int(Date().timeIntervalSince1970)).jpg")
    guard (try? data.write(to: url)) != nil else { return nil }
    defer { try? FileManager.default.removeItem(at: url) }
    return Staging.fromFile(url)
}

/// "Automatically play GIFs" (Settings → Appearance); on by default.
/// GIFs play by themselves only for Settings → Accessibility → Animated images "Play automatically" (desktop `useImageMode('gif')`:
/// unset follows the legacy "Automatically play GIFs"; reduced motion turns it into "Only when tapped"). Otherwise: first frame +
/// play badge, a tap plays.
func autoplayGifs() -> Bool { A11yStore.shared.imageMode("gif") == "always" }

/// Full-screen viewer for media that is not a stored attachment (linked image, KLIPY GIF): an opaque
/// black stage (ux-polish #3), tap outside or swipe down closes; a star favourites a GIF (desktop
/// bookmark). `favourite` nil = no star.
struct MediaLightbox<Content: View>: View {
    let favourite: Bool?
    let onFavourite: () -> Void
    let onClose: () -> Void
    @ViewBuilder let content: () -> Content
    @ClReduceMotion private var reduce
    @State private var drag: CGFloat = 0
    var body: some View {
        GeometryReader { geo in
            let progress = min(1, abs(drag) / max(geo.size.height / 3, 1))
            ZStack(alignment: .top) {
                Color.black.opacity(1 - 0.7 * progress).ignoresSafeArea().onTapGesture(perform: onClose)
                content().padding(12)
                    .scaleEffect(1 - 0.15 * progress).offset(y: drag)
                    .frame(width: geo.size.width, height: geo.size.height)
                    .gesture(DragGesture(minimumDistance: 10)
                        .onChanged { drag = $0.translation.height }
                        .onEnded { _ in if abs(drag) > geo.size.height / 6 { onClose() } else { withAnimation(reduce ? nil : .easeOut(duration: 0.2)) { drag = 0 } } })
                HStack(spacing: 8) {
                    ClButton(variant: .ghost, icon: .close, iconOnly: true, accessibilityLabel: "Close", action: onClose)
                    Spacer()
                    if let favourite {
                        ClButton(variant: .ghost, icon: .star, iconOnly: true, accessibilityLabel: favourite ? "Remove from favorites" : "Add to favorites", action: onFavourite)
                    }
                }
                .padding(.top, 4).padding(.horizontal, 8)
                .opacity(1 - progress)
            }
        }
    }
}


/// A hole between two stretches of a server channel's loaded history (desktop `HistoryGapRow`,
/// variant `missing`): says messages are missing and offers "Load". It also fills itself as soon
/// as it appears (the lazy stack only builds it near the viewport). A failed fill stalls it
/// until tapped.
struct HistoryGapRowView: View {
    let serverId: String
    let channelId: String
    let gap: HistoryGapFfi
    @State private var loading = false
    @State private var stalled = false

    private func fill() {
        guard !loading else { return }
        loading = true
        Task {
            let moved = try? await Core.shared.engine.fillChannelGap(serverId: serverId, channelId: channelId, key: gap.key, fromAbove: false)
            stalled = moved == nil
            loading = false
        }
    }

    var body: some View {
        HStack(spacing: 6) {
            if loading {
                ProgressView().controlSize(.small)
                ClText("Loading messages\u{2026}", Cl.Roles.caption, tone: .tertiary)
            } else {
                ClText("Some messages here aren\u{2019}t loaded", Cl.Roles.caption, tone: .tertiary)
                ClButton(stalled ? "Couldn\u{2019}t load \u{2014} retry" : "Load", variant: .ghost, size: .sm) { stalled = false; fill() }
            }
        }
        .frame(maxWidth: .infinity).padding(.vertical, 8)
        .accessibilityElement(children: .combine)
        .task(id: gap.key) { fill() }
    }
}
