import SwiftUI
import AVFoundation
import AVKit

/// CHAT-131 (iOS twin of SharedBrowser.kt — written blind): desktop's SharedContentModal as a pushed
/// page — a thumbnail grid for Media (photos and videos, decrypted lazily per item), a details list for
/// Files (type icon, name, size, date, sender, Download, a "couldn't decrypt" marker), a link list for
/// Links; "Show in chat" on every item. Same caps as desktop: 60 most recent media, 200 files / links.
struct SharedBrowserPage: View {
    let title: String
    let initialTab: String
    let shared: SharedFfi?
    let onBack: () -> Void
    let onJump: (String) -> Void
    @State private var tab: String
    @State private var saving: SharedItemFfi?
    @State private var exportDoc: ExportedFile?
    @State private var confirmExec: SharedItemFfi?
    @State private var failedIds = Set<String>()
    @State private var notice: String?
    @State private var viewer: ViewerItem?
    private let mediaCap = 60, listCap = 200
    private struct ViewerItem: Identifiable { let item: SharedItemFfi; var id: String { item.messageId } }
    private struct ExportedFile: Identifiable { let url: URL; var id: URL { url } }

    init(title: String, initialTab: String, shared: SharedFfi?, onBack: @escaping () -> Void, onJump: @escaping (String) -> Void) {
        self.title = title; self.initialTab = initialTab; self.shared = shared; self.onBack = onBack; self.onJump = onJump
        _tab = State(initialValue: initialTab)
    }

    var body: some View {
        let media = shared?.media ?? [], files = shared?.files ?? [], links = shared?.links ?? []
        VStack(spacing: 0) {
            ClTopBar(title: "Shared in \(title)", subtitle: "Media, files and links from this chat.", onBack: onBack) { EmptyView() }
            HStack(spacing: 6) {
                tabButton("media", "Media", media.count, .image); tabButton("files", "Files", files.count, .folder); tabButton("links", "Links", links.count, .link)
            }.padding(.horizontal, 16).padding(.vertical, 10)
            Group {
                if shared == nil { ClText("Loading\u{2026}", Cl.Roles.caption, tone: .tertiary).padding(24).frame(maxWidth: .infinity, alignment: .leading) }
                else if tab == "media" { mediaTab(media) }
                else if tab == "files" { filesTab(files) }
                else { linksTab(links) }
            }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .overlay(alignment: .bottom) {
            if let notice { ClText(notice, Cl.Roles.caption).padding(.horizontal, 14).padding(.vertical, 10).background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 12)).swipeAwayNotice { self.notice = nil }.padding(16)
                .task(id: notice) { try? await Task.sleep(nanoseconds: 2_600_000_000); if self.notice == notice { self.notice = nil } } }
        }
        .fullScreenCover(item: $viewer) { v in SharedMediaViewer(item: v.item, onClose: { viewer = nil }, onSave: { save($0) }) }
        .sheet(item: $exportDoc) { d in ClPopupHost { SaveExporter(url: d.url, onDone: { exportDoc = nil }) } }
        .alert("Save \u{201C}\(confirmExec?.label ?? "file")\u{201D}?", isPresented: Binding(get: { confirmExec != nil }, set: { if !$0 { confirmExec = nil } })) {
            Button("Save anyway", role: .destructive) { if let it = confirmExec { confirmExec = nil; save(it, confirmed: true) } }
            Button("Cancel", role: .cancel) { confirmExec = nil }
        } message: { Text("This file can run a program on your device. Only save it if you trust the sender and were expecting it.") }
    }

    private func tabButton(_ key: String, _ label: String, _ n: Int, _ icon: ClIcon) -> some View {
        let on = tab == key
        return Button { tab = key } label: {
            HStack(spacing: 5) {
                ClIconView(icon: icon, size: 14, color: on ? Cl.Colors.lume : Cl.Colors.muted)
                ClText(label, Cl.Roles.bodyStrong, tone: on ? .accent : .secondary)
                ClText("\(n)", Cl.Roles.monoSm, tone: .tertiary)
            }
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(on ? Cl.Colors.lume.opacity(0.14) : Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 11))
            .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(on ? Cl.Colors.lume.opacity(0.5) : Cl.Colors.border, lineWidth: 1))
        }.buttonStyle(.plain).accessibilityLabel("\(label), \(n)")
    }

    @ViewBuilder private func mediaTab(_ media: [SharedItemFfi]) -> some View {
        if media.isEmpty { empty("Nothing shared yet", "Photos and videos from this chat collect here \u{2014} decrypted only on your devices.", .image) }
        else {
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 4), count: 3), spacing: 4) {
                    ForEach(media.prefix(mediaCap), id: \.messageId) { it in ClTracked {
                        MediaCell(item: it, onOpen: { viewer = ViewerItem(item: it) }, onJump: { onJump(it.messageId) })
                    }}
                }.padding(.horizontal, 12).padding(.vertical, 4)
                if media.count > mediaCap { ClText("Showing the \(mediaCap) most recent of \(media.count).", Cl.Roles.caption, tone: .tertiary, align: .center).padding(.vertical, 12) }
            }
        }
    }

    @ViewBuilder private func filesTab(_ files: [SharedItemFfi]) -> some View {
        if files.isEmpty { empty("No files yet", "Anything attached to this chat shows up here.", .folder) }
        else {
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(files.prefix(listCap), id: \.messageId) { f in ClTracked {
                        HStack(spacing: 12) {
                            ClIconView(icon: icon(for: f), size: 17, color: Cl.Colors.lume).frame(width: 38, height: 38).background(Cl.Colors.lume.opacity(0.10), in: RoundedRectangle(cornerRadius: 10))
                            VStack(alignment: .leading, spacing: 0) {
                                HStack(spacing: 0) {
                                    ClText(f.label, Cl.Roles.rowTitle, lines: 1)
                                    if f.failed || failedIds.contains(f.messageId) { ClText(" \u{2014} couldn\u{2019}t decrypt", Cl.Roles.caption, tone: .warm) }
                                }
                                ClText(meta(f), Cl.Roles.caption, tone: .tertiary, lines: 1)
                            }
                            Spacer(minLength: 0)
                            Button { save(f) } label: { ClIconView(icon: .download, size: 18, color: Cl.Colors.muted).frame(width: 48, height: 48).contentShape(Rectangle()) }
                                .buttonStyle(.plain).accessibilityLabel("Download \(f.label)")
                        }
                        .padding(.vertical, 8).contentShape(Rectangle()).onTapGesture { onJump(f.messageId) }
                    }}
                    if files.count > listCap { ClText("Showing the \(listCap) most recent of \(files.count).", Cl.Roles.caption, tone: .tertiary, align: .center).padding(.vertical, 12) }
                }.padding(.horizontal, 16)
            }
        }
    }

    @ViewBuilder private func linksTab(_ links: [SharedItemFfi]) -> some View {
        if links.isEmpty { empty("No links yet", "Links posted in this chat collect here.", .link) }
        else {
            ScrollView {
                LazyVStack(spacing: 6) {
                    ForEach(Array(links.prefix(listCap).enumerated()), id: \.offset) { _, l in ClTracked {
                        HStack(spacing: 12) {
                            ClIconView(icon: .link, size: 15, color: Cl.Colors.lume).frame(width: 36, height: 36).background(Cl.Colors.lume.opacity(0.10), in: RoundedRectangle(cornerRadius: 9))
                            VStack(alignment: .leading, spacing: 0) {
                                ClText(l.label.replacingOccurrences(of: "^https?://", with: "", options: [.regularExpression, .caseInsensitive]), Cl.Roles.rowTitle, lines: 1)
                                ClText([shortDate(l.orderAt), l.authorName.map { "from \($0)" }].compactMap { $0 }.joined(separator: " \u{00B7} "), Cl.Roles.caption, tone: .tertiary, lines: 1)
                            }
                            Spacer(minLength: 0)
                            Button { onJump(l.messageId) } label: { ClIconView(icon: .chat, size: 16, color: Cl.Colors.muted).frame(width: 48, height: 48).contentShape(Rectangle()) }
                                .buttonStyle(.plain).accessibilityLabel("Show in chat")
                        }
                        .padding(.leading, 12).padding(.vertical, 8)
                        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12)).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
                        .contentShape(Rectangle()).onTapGesture { openLink(l.label) }   // through LinkGuard (ios-round-3)
                    }}
                }.padding(.horizontal, 16)
            }
        }
    }

    private func empty(_ t: String, _ sub: String, _ icon: ClIcon) -> some View {
        ClEmptyState(title: t, body_: sub) { EmptyView() }.padding(.top, 40)
    }

    private func icon(for f: SharedItemFfi) -> ClIcon {
        let ext = (f.label as NSString).pathExtension.lowercased()
        if f.mime.hasPrefix("audio/") { return .mic }
        if f.mime.hasPrefix("video/") { return .video }
        if f.mime.hasPrefix("image/") { return .image }
        if f.mime == "application/pdf" || ["doc", "docx", "txt", "md", "rtf", "odt"].contains(ext) { return .fileText }
        if ["xls", "xlsx", "csv", "tsv", "ods"].contains(ext) { return .fileSpreadsheet }
        return .folder
    }

    private func meta(_ f: SharedItemFfi) -> String {
        let ext = (f.label as NSString).pathExtension.uppercased()
        let kind = ext.isEmpty ? (f.mime.hasPrefix("audio/") ? "Audio" : f.mime.hasPrefix("video/") ? "Video" : f.mime.hasPrefix("image/") ? "Image" : "File") : String(ext.prefix(5))
        let size = f.byteSize > 0 ? ByteCountFormatter.string(fromByteCount: f.byteSize, countStyle: .file) : nil
        return [kind, size, shortDate(f.orderAt), f.authorName.map { "from \($0)" }].compactMap { $0 }.joined(separator: " \u{00B7} ")
    }

    private func shortDate(_ iso: String) -> String? {
        let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return nil }
        let sameYear = Calendar.current.component(.year, from: d) == Calendar.current.component(.year, from: Date())
        return sameYear ? d.formatted(.dateTime.month(.abbreviated).day()) : d.formatted(.dateTime.month(.abbreviated).day().year())
    }

    /// Decrypt, then hand the file to the system share / save sheet under its sanitized name.
    private func save(_ it: SharedItemFfi, confirmed: Bool = false) {
        if it.executable && !confirmed { confirmExec = it; return }
        Task {
            do {
                let bytes = try await Core.shared.engine.fetchMedia(messageId: it.messageId)
                let url = FileManager.default.temporaryDirectory.appendingPathComponent(it.label)
                try bytes.write(to: url, options: .atomic)
                exportDoc = ExportedFile(url: url)
            } catch {
                failedIds.insert(it.messageId)
                notice = "Couldn\u{2019}t decrypt \(it.label)."
            }
        }
    }
}

private struct MediaCell: View {
    let item: SharedItemFfi
    let onOpen: () -> Void
    let onJump: () -> Void
    @State private var thumb: UIImage?
    @State private var state: Int = 0 // 0 loading, 1 ready, 2 failed
    private var isVideo: Bool { item.mime.hasPrefix("video/") }
    var body: some View {
        ZStack {
            Cl.Colors.bright.opacity(0.04)
            switch state {
            case 1: if let thumb { Image(uiImage: thumb).resizable().scaledToFill() }
            case 2:
                VStack(spacing: 4) {
                    ClIconView(icon: isVideo ? .video : .image, size: 18, color: Cl.Colors.faint)
                    ClText(isVideo ? "No preview" : "Unavailable", Cl.Roles.caption, tone: .tertiary)
                }
            default: EmptyView()
            }
            if isVideo && state == 1 { ClIconView(icon: .play, size: 16, color: .white).frame(width: 34, height: 34).background(Color(hexLoose: "#050812").opacity(0.68), in: Circle()) }
        }
        .aspectRatio(1, contentMode: .fit).clipShape(RoundedRectangle(cornerRadius: 8)).contentShape(Rectangle())
        .onTapGesture { if isVideo || state == 1 { onOpen() } else { onJump() } }
        .overlay(alignment: .topTrailing) {
            Button(action: onJump) { ClIconView(icon: .chat, size: 13, color: Cl.Colors.muted).frame(width: 26, height: 26).background(Color(hexLoose: "#050812").opacity(0.72), in: Circle()).frame(width: 44, height: 44) }
                .buttonStyle(.plain).accessibilityLabel("Show in chat")
        }
        .accessibilityLabel((isVideo ? "Video " : "Photo ") + item.label)
        .task(id: item.messageId) { await load() }
    }
    private func load() async {
        if item.failed { state = 2; return }
        guard let bytes = try? await Core.shared.engine.fetchMedia(messageId: item.messageId) else { state = 2; return }
        if isVideo {
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("thumb-\(item.messageId).\((item.label as NSString).pathExtension)")
            try? bytes.write(to: tmp)
            let gen = AVAssetImageGenerator(asset: AVURLAsset(url: tmp)); gen.appliesPreferredTrackTransform = true; gen.maximumSize = CGSize(width: 360, height: 360)
            if let cg = try? gen.copyCGImage(at: .zero, actualTime: nil) { thumb = UIImage(cgImage: cg); state = 1 } else { state = 2 }
            try? FileManager.default.removeItem(at: tmp)
        } else if let img = ImageGuard.image(bytes) {
            thumb = img.preparingThumbnail(of: CGSize(width: 360, height: 360)) ?? img; state = 1
        } else { state = 2 }
    }
}

/// Desktop opens a shared photo / video in a lightbox: full-screen, tap to close, Save.
private struct SharedMediaViewer: View {
    let item: SharedItemFfi
    let onClose: () -> Void
    let onSave: (SharedItemFfi) -> Void
    @State private var image: UIImage?
    @State private var player: AVPlayer?
    @State private var session: PlayerSessionTracker?
    @State private var failed = false
    var body: some View {
        ZStack(alignment: .topTrailing) {
            Color.black.opacity(0.94).ignoresSafeArea()
            if let player { VideoPlayer(player: player) }
            else if let image { Image(uiImage: image).resizable().scaledToFit().padding(12) }
            else if failed { ClText("Couldn\u{2019}t decrypt this file.", Cl.Roles.body, tone: .warm).frame(maxWidth: .infinity, maxHeight: .infinity) }
            else { ClText("Decrypting\u{2026}", Cl.Roles.caption, tone: .tertiary).frame(maxWidth: .infinity, maxHeight: .infinity) }
            HStack(spacing: 8) {
                ClButton(variant: .ghost, size: .sm, icon: .download, iconOnly: true, accessibilityLabel: "Save") { onSave(item) }
                ClButton(variant: .ghost, size: .sm, icon: .close, iconOnly: true, accessibilityLabel: "Close", action: onClose)
            }.padding(16)
        }
        .task {
            guard let bytes = try? await Core.shared.engine.fetchMedia(messageId: item.messageId) else { failed = true; return }
            if item.mime.hasPrefix("video/") {
                let url = FileManager.default.temporaryDirectory.appendingPathComponent("view-\(item.messageId).\((item.label as NSString).pathExtension)")
                try? bytes.write(to: url)
                let p = AVPlayer(url: url); player = p; session = PlayerSessionTracker(p); p.play()
            } else if let img = ImageGuard.image(bytes) { image = img } else { failed = true }
        }
    }
}

