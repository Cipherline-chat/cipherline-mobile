import SwiftUI
import UIKit

/// share-redo: the share sheet (iOS Share Extension, and the app's own "Open in Cipherline"). Twin of Android `share/ShareSheet.kt`:
/// what is being shared on top, an optional message, then every place you can send to (Recent · Chats · each server's channels) with
/// search and up to five picks, and Send at the bottom within thumb reach. Sending swaps the list for each destination's progress; when
/// everything is out the card says so and closes by itself, back to the app you shared from.
struct ShareSheetView: View {
    @ObservedObject var m: ShareModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focus: Field?
    enum Field { case message, search }

    var body: some View {
        VStack(spacing: 0) {
            header
            switch m.gate {
            case .loading: Spacer(); ClText("Opening Cipherline…", Cl.Roles.bodySm, tone: .secondary); Spacer()
            case .signedOut: gate(.lock, ShareCopy.signedOutTitle, ShareCopy.signedOutBody)
            case .storage: gate(.storage, ShareCopy.storageTitle, ShareCopy.storageBody)
            case .setup: gate(.settings, ShareCopy.setupTitle, ShareCopy.setupBody)
            case .nothing: gate(.warning, ShareCopy.nothing, "", action: false)
            case let .locked(bio): gate(.lock, ShareCopy.lockedTitle, bio ? ShareCopy.lockedBody : ShareCopy.lockedOpenBody, unlock: bio)
            case .ready: if m.sends.isEmpty { picking } else { sending }
            }
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onChange(of: m.sent) { done in
            guard done else { return }
            UIAccessibility.post(notification: .announcement, argument: ShareCopy.sentTitle(m.sends.map { ShareCopy.place($0.target.title, channel: $0.target.kind == "channel") }))
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.7) { if m.sent { m.onFinish() } }
        }
    }

    // MARK: header

    private var header: some View {
        HStack(spacing: 6) {
            Button { if !m.busy { m.onFinish() } } label: {
                ClIconView(icon: .close, size: 20, color: Cl.Colors.text).frame(width: 44, height: 44)
            }
            .disabled(m.busy)
            .accessibilityLabel(m.sent ? "Done" : "Cancel")
            ClText(ShareCopy.title, Cl.Roles.modalTitle, lines: 1).frame(maxWidth: .infinity, alignment: .leading).accessibilityAddTraits(.isHeader)
            if m.gate == .ready && m.sends.isEmpty && !m.picked.isEmpty {
                ClText("\(m.picked.count)/\(m.maxPicks)", Cl.Roles.rowMeta, tone: .secondary).accessibilityLabel("\(m.picked.count) of \(m.maxPicks) picked")
            }
        }
        .padding(.leading, 6).padding(.trailing, 16).padding(.top, 8)
    }

    // MARK: gates

    @ViewBuilder
    private func gate(_ icon: ClIcon, _ title: String, _ body: String, action: Bool = true, unlock: Bool = false) -> some View {
        VStack(spacing: 0) {
            Spacer()
            ZStack { Circle().fill(Cl.Colors.surface).frame(width: 64, height: 64); ClIconView(icon: icon, size: 28, color: Cl.Colors.lume) }
            ClText(title, Cl.Roles.title, align: .center).padding(.top, 16)
            if !body.isEmpty { ClText(body, Cl.Roles.body, tone: .secondary, align: .center).padding(.top, 8) }
            Spacer()
            VStack(spacing: 8) {
                if unlock { ClButton("Unlock", fullWidth: true, icon: .biometric) { m.onUnlock() } }
                if action { ClButton(unlock ? "Open Cipherline" : "Open Cipherline", variant: unlock ? .ghost : .primary, fullWidth: true) { m.onOpen(nil) } }
                ClButton("Not now", variant: .ghost, fullWidth: true) { m.onFinish() }
            }
            .padding(16)
        }
        .padding(.horizontal, 12)
    }

    // MARK: picking

    private var picking: some View {
        VStack(spacing: 0) {
            VStack(spacing: 10) {
                preview(compact: false)
                messageField
            }
            .padding(.horizontal, 16)
            searchField.padding(.horizontal, 16).padding(.top, 12)
            if !m.picked.isEmpty { pickedRow }
            if let n = m.notice {
                ClText(n, Cl.Roles.caption, tone: .careful).padding(.horizontal, 20).padding(.top, 4)
                    .task(id: n) { try? await Task.sleep(nanoseconds: 3_200_000_000); if m.notice == n { m.notice = nil } }
                    .accessibilityAddTraits(.updatesFrequently)
            }
            destinations
            bottomBar {
                ClButton(ShareCopy.sendLabel(m.picked.count), enabled: m.canSend, fullWidth: true, icon: .send) { focus = nil; m.send() }
            }
        }
        .onChange(of: m.query) { _ in m.reload() }
    }

    private func bottomBar<C: View>(@ViewBuilder _ c: () -> C) -> some View {
        VStack(spacing: 6) { c() }
            .padding(.horizontal, 16).padding(.top, 12).padding(.bottom, 8)
            .background(Cl.Colors.deep.overlay(alignment: .top) { Rectangle().fill(Cl.Colors.border.opacity(0.6)).frame(height: 0.5) })
    }

    // MARK: preview

    @ViewBuilder
    private func preview(compact: Bool) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if m.hasFiles {
                let media = m.items.filter { $0.kind != .file }
                if !media.isEmpty && !compact {
                    HStack(spacing: 8) {
                        let shown = Array(media.prefix(4))
                        ForEach(Array(shown.enumerated()), id: \.element.id) { i, it in thumb(it, more: i == shown.count - 1 ? media.count - shown.count : 0) }
                    }
                }
                HStack(spacing: 10) {
                    if media.isEmpty || compact { tile(media.isEmpty ? .file : .image) }
                    ClText(ShareCopy.summary(m.items.map { ($0.kind, $0.size) }, singleName: m.items.count == 1 ? m.items[0].name : nil), Cl.Roles.bodyStrong, lines: 2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                if let n = m.limitNote {
                    HStack(alignment: .top, spacing: 8) {
                        ClIconView(icon: .warning, size: 16, color: Cl.Colors.flash)
                        VStack(alignment: .leading, spacing: 2) {
                            ClText(n, Cl.Roles.bodySm, tone: .careful)
                            if m.upgrade { ClText("Files up to 100 MB.", Cl.Roles.caption, tone: .secondary) }   // the limit that applies (core FREE_UPLOAD_BYTES); no upsell here (App Store 3.1.1)
                        }
                    }
                    .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Cl.Colors.flashTint, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
            } else {
                let link = ShareCopy.firstLink(m.text)
                HStack(spacing: 10) {
                    tile(link != nil ? .link : .fileText)
                    VStack(alignment: .leading, spacing: 0) {
                        if let link {
                            ClText(ShareCopy.host(link), Cl.Roles.bodyStrong, lines: 1)
                            ClText(link, Cl.Roles.caption, tone: .secondary, lines: compact ? 1 : 2)
                        } else {
                            ClText("Text", Cl.Roles.bodyStrong, lines: 1)
                            ClText(m.text ?? "", Cl.Roles.caption, tone: .secondary, lines: compact ? 1 : 2)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.lg, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Cl.Radii.lg, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        .accessibilityElement(children: .combine)
    }

    private func tile(_ icon: ClIcon) -> some View {
        ZStack { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Cl.Colors.raise); ClIconView(icon: icon, size: 18, color: Cl.Colors.lume) }
            .frame(width: 36, height: 36)
    }

    private func thumb(_ it: ShareItem, more: Int) -> some View {
        ZStack {
            Cl.Colors.raise
            if let t = it.thumb { Image(uiImage: t).resizable().scaledToFill() }
            if it.kind == .video { ZStack { Circle().fill(.black.opacity(0.55)); ClIconView(icon: .video, size: 13, color: .white) }.frame(width: 24, height: 24) }
            if more > 0 { Color.black.opacity(0.55); ClText("+\(more)", Cl.Roles.labelLg, color: .white) }
        }
        .frame(width: 64, height: 64)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityLabel(it.name)
    }

    // MARK: fields

    private var messageField: some View {
        let hint = m.textOnly ? "Message" : ShareCopy.messageHint
        return TextField("", text: $m.message, prompt: Text(hint).foregroundColor(Cl.Colors.faint), axis: .vertical)
            .lineLimit(1...4)
            .font(.custom("Nunito-Regular", size: 14, relativeTo: .body))
            .foregroundStyle(Cl.Colors.text)
            .tint(Cl.Colors.lume)
            .focused($focus, equals: .message)
            .padding(.horizontal, 14).padding(.vertical, 12)
            .frame(minHeight: 46)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.input, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Cl.Radii.input, style: .continuous).strokeBorder(focus == .message ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1.5))
            .accessibilityLabel(hint)
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            ClIconView(icon: .search, size: 16, color: Cl.Colors.faint)
            TextField("", text: $m.query, prompt: Text(ShareCopy.searchHint).foregroundColor(Cl.Colors.faint))
                .font(.custom("Nunito-SemiBold", size: 14.5, relativeTo: .body))
                .foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                .autocorrectionDisabled().textInputAutocapitalization(.never)
                .focused($focus, equals: .search)
                .accessibilityLabel(ShareCopy.searchHint)
            if !m.query.isEmpty {
                Button { m.query = "" } label: { ClIconView(icon: .close, size: 14, color: Cl.Colors.faint).frame(width: 32, height: 32) }
                    .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, 13)
        .frame(minHeight: 44)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.search, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Cl.Radii.search, style: .continuous).strokeBorder(focus == .search ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1.5))
    }

    // MARK: destinations

    private var pickedRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(m.picked, id: \.id) { t in
                    let label = ShareCopy.place(t.title, channel: t.kind == "channel")
                    Button { withAnimation(reduceMotion ? nil : .clSpring) { m.toggle(t) } } label: {
                        HStack(spacing: 6) {
                            ShareAvatar(target: t, size: 24)
                            ClText(label, Cl.Roles.labelSm, tone: .accent, lines: 1)
                            ClIconView(icon: .close, size: 12, color: Cl.Colors.lume)
                        }
                        .padding(.leading, 4).padding(.trailing, 10).padding(.vertical, 4).frame(minHeight: 32)
                        .background(Cl.Colors.lumeTint, in: Capsule())
                        .overlay(Capsule().strokeBorder(Cl.Colors.lume.opacity(0.5), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Remove \(label)")
                }
            }
            .padding(.horizontal, 16)
        }
        .padding(.top, 10)
    }

    private var destinations: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let t = m.targets {
                    let empty = t.recent.isEmpty && t.chats.isEmpty && t.servers.isEmpty
                    if empty {
                        ClText(!m.query.trimmingCharacters(in: .whitespaces).isEmpty ? ShareCopy.noMatch(m.query) : (m.refreshing ? "Loading your chats…" : ShareCopy.noPlaces),
                               Cl.Roles.bodySm, tone: .secondary, align: .center)
                            .frame(maxWidth: .infinity).padding(28)
                    } else {
                        if !t.recent.isEmpty {
                            section("Recent")
                            ForEach(t.recent, id: \.id) { row($0, showServer: true) }
                        }
                        if !t.chats.isEmpty {
                            section("Chats")
                            ForEach(t.chats, id: \.id) { row($0, showServer: false) }
                        }
                        ForEach(t.servers, id: \.serverId) { s in
                            HStack(spacing: 8) {
                                ShareServerTile(id: s.serverId, name: s.name, size: 20, radius: 6)
                                ClText(s.name, Cl.Roles.sectionLabel, tone: .tertiary, lines: 1, uppercase: true)
                            }
                            .padding(.horizontal, 12).padding(.top, 18).padding(.bottom, 6)
                            .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
                            ForEach(s.channels, id: \.id) { row($0, showServer: false) }
                        }
                        if m.refreshing && t.servers.isEmpty && m.query.isEmpty {
                            ClText("Loading your servers…", Cl.Roles.caption, tone: .tertiary).padding(16)
                        }
                    }
                } else {
                    ClText("Loading your chats…", Cl.Roles.bodySm, tone: .tertiary).padding(16)
                }
            }
            .padding(.horizontal, 8).padding(.top, 6).padding(.bottom, 12)
        }
        .scrollDismissesKeyboard(.interactively)
    }

    private func section(_ title: String) -> some View {
        ClText(title, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
            .padding(.leading, 12).padding(.top, 14).padding(.bottom, 6)
            .accessibilityAddTraits(.isHeader)
    }

    private func row(_ t: ShareTargetFfi, showServer: Bool) -> some View {
        let on = m.isPicked(t)
        let channel = t.kind == "channel"
        let title = ShareCopy.place(t.title, channel: channel)
        let sub: String? = {
            switch t.kind {
            case "channel": return showServer ? t.serverName : nil
            case "group": return "Group"
            case "self": return "Notes to self"
            default: return nil
            }
        }()
        let full = m.picked.count >= m.maxPicks && !on
        return Button { withAnimation(reduceMotion ? nil : .clSpring) { m.toggle(t) } } label: {
            HStack(spacing: 12) {
                ShareAvatar(target: t, size: 40)
                VStack(alignment: .leading, spacing: 2) {
                    ClText(title, Cl.Roles.rowTitle, tone: on ? .accent : .body, lines: 1)
                    if let sub { ClText(sub, Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                ZStack {
                    Circle().fill(on ? Cl.Colors.lume : .clear)
                    Circle().strokeBorder(on ? Cl.Colors.lume : Cl.Colors.faint, lineWidth: 2)
                    if on { ClIconView(icon: .check, size: 14, color: Cl.Colors.onLume, strokeWidth: 3) }
                }
                .frame(width: 24, height: 24)
            }
            .padding(.horizontal, 10).padding(.vertical, 8).frame(minHeight: 60)
            .background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: Cl.Radii.row, style: .continuous))
            .contentShape(Rectangle())
            .opacity(full ? 0.55 : 1)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([title, sub].compactMap { $0 }.joined(separator: ", "))
        .accessibilityValue(on ? "Picked" : (full ? "Limit reached" : "Not picked"))
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }

    // MARK: sending

    private var sending: some View {
        VStack(spacing: 0) {
            preview(compact: true).padding(.horizontal, 16)
            ScrollView {
                VStack(spacing: 6) {
                    if m.sent {
                        VStack(spacing: 0) {
                            ZStack { Circle().fill(Cl.Colors.lume); ClIconView(icon: .check, size: 32, color: Cl.Colors.onLume, strokeWidth: 3.2) }.frame(width: 64, height: 64)
                            ClText(ShareCopy.sentTitle(m.sends.map { ShareCopy.place($0.target.title, channel: $0.target.kind == "channel") }), Cl.Roles.title, align: .center).padding(.top, 12)
                            ClText("End-to-end encrypted", Cl.Roles.caption, tone: .secondary)
                        }
                        .padding(.vertical, 18).frame(maxWidth: .infinity)
                        .transition(.opacity)
                        .accessibilityElement(children: .combine)
                    }
                    if m.background {
                        VStack(alignment: .leading, spacing: 4) {
                            ClText(ShareCopy.backgroundTitle, Cl.Roles.bodyStrong, tone: .warm)
                            ClText(ShareCopy.backgroundBody, Cl.Roles.bodySm, tone: .secondary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, 6)
                    } else if m.overall == .waiting {
                        ClText(ShareCopy.offline, Cl.Roles.bodySm, tone: .warm).frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, 6)
                    }
                    ForEach(m.sends) { s in sendRow(s) }
                }
                .padding(.horizontal, 16).padding(.vertical, 12)
            }
            sendingBar
        }
    }

    private func sendRow(_ s: ShareSendRow) -> some View {
        let line = m.background && !s.failed ? "Queued" : ShareCopy.rowStatus(s.statuses, progress: s.progress, error: s.queueError)
        let detail = s.failed ? (s.reason ?? s.queueError ?? line) : line
        return HStack(spacing: 12) {
            ShareAvatar(target: s.target, size: 36)
            VStack(alignment: .leading, spacing: 2) {
                ClText(ShareCopy.place(s.target.title, channel: s.target.kind == "channel"), Cl.Roles.rowTitle, lines: 1)
                ClText(detail, Cl.Roles.rowSub, tone: s.failed ? .careful : (s.done ? .accent : .tertiary), lines: 2)
                if !s.done && !s.failed && !m.background, let p = s.progress, p < 1 {
                    GeometryReader { g in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Cl.Colors.raise)
                            Capsule().fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(min(max(p, 0.02), 1)))
                        }
                    }
                    .frame(height: 3).padding(.top, 4)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if s.done { ClIconView(icon: .check, size: 20, color: Cl.Colors.lume, strokeWidth: 3) }
            else if s.failed { ClIconView(icon: .error, size: 20, color: Cl.Colors.flash) }
            else if !m.background { ClTypingDots(color: Cl.Colors.faint, dot: 5, gap: 3) }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.row, style: .continuous))
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var sendingBar: some View {
        bottomBar {
            let first = m.sends.first?.target.id
            if m.sent {
                HStack(spacing: 10) {
                    if let first { ClButton("Open chat", variant: .ghost, fullWidth: true) { m.onOpen(first) } }
                    ClButton("Done", fullWidth: true) { m.onFinish() }
                }
            } else if m.background {
                HStack(spacing: 10) {
                    ClButton("Open Cipherline", variant: .ghost, fullWidth: true) { m.onOpen(first) }
                    ClButton("Done", fullWidth: true) { m.onFinish() }
                }
            } else if m.overall == .someFailed {
                HStack(spacing: 10) {
                    ClButton("Close", variant: .ghost, fullWidth: true) { m.onFinish() }
                    ClButton("Retry", fullWidth: true, icon: .refresh) { m.retryFailed() }
                }
            } else if m.overall == .waiting {
                ClButton("Send when I’m back online", variant: .ghost, fullWidth: true) { m.onFinish() }
            } else if !m.inExtension {
                ClButton(ShareCopy.background, variant: .ghost, fullWidth: true) { m.onFinish() }
            } else {
                ClButton("Sending…", enabled: false, loading: true, fullWidth: true) {}
            }
        }
    }
}

/// A destination's picture: initials on the person's / chat's palette colour; a channel is its server's tile with a `#` badge.
/// (Initials only: the extension never fetches pictures; the app's own sheet looks the same.)
struct ShareAvatar: View {
    let target: ShareTargetFfi
    let size: CGFloat
    var body: some View {
        if target.kind == "channel" {
            ZStack(alignment: .bottomTrailing) {
                ShareServerTile(id: target.serverId ?? target.id, name: target.serverName ?? target.title, size: size, radius: size * 0.28)
                ZStack {
                    Circle().fill(Cl.Colors.deep)
                    Circle().fill(Cl.Colors.raise).padding(1.5)
                    ClIconView(icon: .hash, size: size * 0.3, color: Cl.Colors.text)
                }
                .frame(width: size * 0.5, height: size * 0.5)
                .offset(x: 3, y: 3)
            }
            .frame(width: size, height: size)
        } else {
            let key = target.otherUserId ?? target.id
            ZStack {
                Circle().fill(avatarColor(key))
                Text(initialsFor(target.title)).font(.custom("Nunito-ExtraBold", fixedSize: size * 0.38)).foregroundStyle(Color(red: 0.043, green: 0.059, blue: 0.118))
            }
            .frame(width: size, height: size)
            .accessibilityHidden(true)
        }
    }
}

/// A server's fallback tile (desktop `ServerIcon` without a picture): its colour, dark initials.
struct ShareServerTile: View {
    let id: String
    let name: String
    let size: CGFloat
    let radius: CGFloat
    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: radius, style: .continuous).fill(avatarColor(id))
            Text(initialsFor(name)).font(.custom("Fredoka-SemiBold", fixedSize: size * 0.34)).foregroundStyle(Color(red: 0.043, green: 0.059, blue: 0.118))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
