import Foundation
import Intents
import QuickLookThumbnailing
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// share-redo: one shared file — what the preview shows and the private copy that is sent.
struct ShareItem: Identifiable {
    let id = UUID()
    let url: URL
    let name: String
    let size: Int64
    let mime: String
    var thumb: UIImage?
    var kind: ShareCopy.Kind { ShareCopy.kind(ofMime: mime) }

    /// Copy (or move, for a temporary file we own) `src` into `batch` and describe it.
    static func adopt(_ src: URL, into batch: URL, move: Bool) -> ShareItem? {
        let fm = FileManager.default
        let name = src.lastPathComponent.isEmpty ? "file" : src.lastPathComponent
        let dst = batch.appendingPathComponent("\(UUID().uuidString)-\(name)")
        do { if move { try fm.moveItem(at: src, to: dst) } else { try fm.copyItem(at: src, to: dst) } } catch {
            guard (try? fm.copyItem(at: src, to: dst)) != nil else { return nil }
        }
        let size = (try? fm.attributesOfItem(atPath: dst.path)[.size] as? NSNumber)??.int64Value ?? 0
        let mime = UTType(filenameExtension: src.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
        return ShareItem(url: dst, name: name, size: size, mime: mime, thumb: nil)
    }

    /// A small preview image (QuickLook: no full decode, extension-safe).
    static func thumbnail(_ url: URL) async -> UIImage? {
        let req = QLThumbnailGenerator.Request(fileAt: url, size: CGSize(width: 128, height: 128), scale: 2, representationTypes: .thumbnail)
        return await withCheckedContinuation { k in
            QLThumbnailGenerator.shared.generateBestRepresentation(for: req) { rep, _ in k.resume(returning: rep?.uiImage) }
        }
    }
}

/// One destination's send.
struct ShareSendRow: Identifiable {
    let target: ShareTargetFfi
    var ids: [String] = []
    var statuses: [String] = []
    var reason: String?
    var queueError: String?
    var progress: Float?
    var id: String { target.id }
    var failed: Bool { statuses.contains("failed") || (queueError != nil && ids.isEmpty) }
    var done: Bool { !failed && !statuses.isEmpty && statuses.allSatisfy { $0 == "sent" } && queueError == nil }
}

/// The share sheet's state and work. Everything goes through the core's normal E2EE send paths (`shareQueue` → outbox → encrypt +
/// upload); in the Share Extension (`inExtension`) the items are HELD for that process and sent by it (`shareTransmit`), and handed
/// to the app when the extension cannot finish them (big files, offline, time).
@MainActor
final class ShareModel: ObservableObject {
    enum Gate: Equatable { case loading, signedOut, storage, setup, locked(biometric: Bool), nothing, ready }

    @Published var gate: Gate = .loading
    @Published var items: [ShareItem] = []
    @Published var itemsLoaded = false
    @Published var text: String?
    @Published var limitNote: String?
    @Published var upgrade = false
    @Published var message = ""
    @Published var query = ""
    @Published var targets: ShareTargetsFfi?
    @Published var refreshing = false
    @Published var picked: [ShareTargetFfi] = []
    @Published var notice: String?
    @Published var sends: [ShareSendRow] = []
    @Published var sent = false
    /// The extension handed the share to the app (big files).
    @Published var background = false

    let inExtension: Bool
    var engine: ClEngine?
    var batch: URL?
    var preselect: String?
    let maxPicks = Int(shareMaxDestinations())
    /// Set by the host: close the sheet / open Cipherline at a chat (nil = just the app).
    var onFinish: () -> Void = {}
    var onOpen: (String?) -> Void = { _ in }
    /// The Screen Lock's Face ID / Touch ID prompt (extension).
    var onUnlock: () -> Void = {}
    private var poll: Task<Void, Never>?

    init(inExtension: Bool) { self.inExtension = inExtension }

    var hasFiles: Bool { !items.isEmpty }
    var textOnly: Bool { items.isEmpty }
    var hasLink: Bool { items.isEmpty && ShareCopy.firstLink(text) != nil }
    var overall: ShareCopy.Overall { ShareCopy.overall(sends.flatMap(\.statuses), queueErrors: sends.filter { $0.queueError != nil && $0.ids.isEmpty }.count) }
    var busy: Bool { !sends.isEmpty && !sent && !background && overall == .sending }
    var canSend: Bool {
        gate == .ready && !picked.isEmpty && limitNote == nil && sends.isEmpty && itemsLoaded &&
            (textOnly ? !message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty : !items.isEmpty)
    }

    /// What was shared is known (copied into the batch); a text share puts its text in the message field.
    func setContent(items: [ShareItem], text: String?) {
        self.items = items
        self.text = text
        if items.isEmpty { message = text ?? "" } else if let t = text, !t.isEmpty { message = t }
        itemsLoaded = true
        for (i, it) in items.enumerated() where it.thumb == nil && (it.kind != .file || items.count == 1) {
            Task { if let img = await ShareItem.thumbnail(it.url), i < self.items.count, self.items[i].id == it.id { self.items[i].thumb = img } }
        }
        recheckLimit()
    }

    /// The engine is open and signed in.
    func ready(_ e: ClEngine) {
        engine = e
        gate = .ready
        recheckLimit()
        reload()
        refreshing = true
        Task {
            if let p = preselect {
                let (f, l) = (hasFiles, hasLink)
                if let t = await shareIO({ e.shareTarget(id: p, hasFiles: f, hasLink: l) }), !picked.contains(where: { $0.id == t.id }) { picked.append(t) }
            }
            try? await e.shareRefreshTargets(budgetMs: 6_000)
            refreshing = false
            recheckLimit()
            reload()
        }
    }

    func recheckLimit() {
        guard let e = engine, !items.isEmpty else { limitNote = nil; return }
        let v = filterUploads(names: items.map(\.name), sizes: items.map { UInt64(max(0, $0.size)) }, paid: e.isPaid())
        limitNote = v.message
        upgrade = v.upgrade
    }

    func reload() {
        guard let e = engine else { return }
        let (q, f, l) = (query, hasFiles, hasLink)
        Task { let t = await shareIO { e.shareTargets(query: q, hasFiles: f, hasLink: l) }; if self.query == q { self.targets = t } }
    }

    func toggle(_ t: ShareTargetFfi) {
        if let i = picked.firstIndex(where: { $0.id == t.id }) { picked.remove(at: i); return }
        guard picked.count < maxPicks else { notice = ShareCopy.tooMany(maxPicks); return }
        picked.append(t)
    }

    func isPicked(_ t: ShareTargetFfi) -> Bool { picked.contains { $0.id == t.id } }

    // ── sending ──

    func send() {
        guard canSend, let e = engine else { return }
        sends = picked.map { ShareSendRow(target: $0) }
        Task { await queue(e, rows: sends.map(\.target.id)) }
    }

    private func queue(_ e: ClEngine, rows: [String]) async {
        // A9, FAIL CLOSED: every shared file is cleaned here by CONTENT (an extensionless JPEG too): HEIC / TIFF / AVIF / RAW become a metadata-free JPEG, the core cleans the
        // rest again inside `shareQueue`. A file that cannot be cleaned stops the whole share; nothing is sent and the staged copies are deleted.
        let snapshot = items
        let cleaned: [Result<MediaClean.Cleaned, MediaClean.Refused>] = await shareIO {
            snapshot.map { it in
                do { return .success(try MediaClean.clean(url: it.url, name: it.name, mime: it.mime, core: { try preparePhotoForSend(path: $0, mime: $1) })) }
                catch let e as MediaClean.Refused { return .failure(e) }
                catch { return .failure(MediaClean.Refused(message: MediaClean.refusal(it.name))) }
            }
        }
        if let bad = cleaned.compactMap({ r -> String? in if case .failure(let e) = r { return e.message }; return nil }).first {
            for id in rows { if let i = sends.firstIndex(where: { $0.id == id }) { sends[i].queueError = bad } }
            await shareIO { for it in snapshot { try? FileManager.default.removeItem(at: it.url) } }
            refresh()
            return
        }
        let ok = cleaned.compactMap { r -> MediaClean.Cleaned? in if case .success(let c) = r { return c }; return nil }
        let files = zip(snapshot, ok).map { it, c in
            ShareFileFfi(path: c.url.path, name: c.name, mime: c.mime, size: UInt64(max(0, (try? FileManager.default.attributesOfItem(atPath: c.url.path)[.size] as? NSNumber)??.int64Value ?? it.size)))
        }
        let msg = message.trimmingCharacters(in: .whitespacesAndNewlines)
        let staging = ShareStore.outDir.map { ShareStore.ensure($0) ? $0.path : $0.path } ?? FileManager.default.temporaryDirectory.path
        let hold = inExtension
        let res: Result<[ShareQueuedFfi], Error> = await shareIO { Result { try e.shareQueue(targetIds: rows, files: files, text: msg.isEmpty ? nil : msg, stagingDir: staging, hold: hold) } }
        switch res {
        case .success(let list):
            for q in list { if let i = sends.firstIndex(where: { $0.id == q.targetId }) { sends[i].ids = q.messageIds; sends[i].queueError = q.error } }
        case .failure(let error):
            for id in rows { if let i = sends.firstIndex(where: { $0.id == id }) { sends[i].queueError = shareErrorText(error) } }
        }
        refresh()
        await deliver(e)
    }

    /// Extension: send the held items from here (or hand big files to the app). App: the outbox flush sends them; watch.
    private func deliver(_ e: ClEngine) async {
        let ids = sends.flatMap(\.ids)
        if inExtension {
            if ShareCopy.needsApp(items.map(\.size)) {
                e.shareRelease(messageIds: ids)
                background = true
                return
            }
            startPolling()
            _ = await e.shareTransmit(messageIds: ids, budgetMs: 50_000)
            stopPolling()
            refresh()
            settle()
        } else {
            startPolling(untilSettled: true)
        }
    }

    private func startPolling(untilSettled: Bool = false) {
        poll?.cancel()
        poll = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.refreshAsync()
                if untilSettled { self.settle(); if self.sent || (self.overall == .someFailed) { return } }
                try? await Task.sleep(nanoseconds: 350_000_000)
            }
        }
    }

    private func stopPolling() { poll?.cancel(); poll = nil }

    private func settle() {
        if overall == .sent && !sent {
            sent = true
            let on = ShareSuggestionPref.isOn(engine?.setting(key: ShareSuggestionPref.key))
            for s in sends { ShareSuggestions.donate(s.target, enabled: on) }
        }
    }

    func refresh() {
        guard let e = engine else { return }
        let all = sends.flatMap(\.ids)
        apply(e.shareStatus(messageIds: all))
    }

    private func refreshAsync() async {
        guard let e = engine else { return }
        let all = sends.flatMap(\.ids)
        apply(await shareIO { e.shareStatus(messageIds: all) })
    }

    private func apply(_ list: [ShareStatusFfi]) {
        let st = Dictionary(list.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        for i in sends.indices {
            sends[i].statuses = sends[i].ids.map { st[$0]?.status ?? "pending" }
            sends[i].reason = sends[i].ids.compactMap { st[$0]?.reason }.first
        }
    }

    /// Upload progress from the engine's media events.
    func progress(messageId: String, _ p: Float) {
        if let i = sends.firstIndex(where: { $0.ids.contains(messageId) }) { sends[i].progress = p }
    }

    func retryFailed() {
        guard let e = engine else { return }
        let failed = sends.flatMap { s in zip(s.ids, s.statuses).filter { $0.1 == "failed" }.map(\.0) }
        if !failed.isEmpty { try? e.shareRetry(messageIds: failed, hold: inExtension) }
        let refused = sends.filter { $0.ids.isEmpty && $0.queueError != nil }.map(\.id)
        for id in refused { if let i = sends.firstIndex(where: { $0.id == id }) { sends[i].queueError = nil } }
        sent = false
        Task {
            if !refused.isEmpty {
                let files = items.map { ShareFileFfi(path: $0.url.path, name: $0.name, mime: $0.mime, size: UInt64(max(0, $0.size))) }
                let msg = message.trimmingCharacters(in: .whitespacesAndNewlines)
                if let res = try? e.shareQueue(targetIds: refused, files: files, text: msg.isEmpty ? nil : msg, stagingDir: ShareStore.outDir?.path ?? NSTemporaryDirectory(), hold: inExtension) {
                    for q in res { if let i = sends.firstIndex(where: { $0.id == q.targetId }) { sends[i].ids = q.messageIds; sends[i].queueError = q.error } }
                }
            }
            if inExtension {
                startPolling()
                _ = await e.shareTransmit(messageIds: failed + sends.filter { refused.contains($0.id) }.flatMap(\.ids), budgetMs: 50_000)
                stopPolling(); refresh(); settle()
            } else { startPolling(untilSettled: true) }
        }
    }

    /// The sheet is going away: what is still queued is the app's now; the shared files' own copies go.
    func teardown() {
        stopPolling()
        if inExtension, let e = engine { e.shareRelease(messageIds: sends.flatMap(\.ids)) }
        if let b = batch { try? FileManager.default.removeItem(at: b) }
    }
}

func shareErrorText(_ e: Error) -> String {
    if let c = e as? ClError {
        switch c { case let .Failed(message), let .Network(message), let .AccountSwitchRequired(message): if !message.isEmpty { return message } }
    }
    return "Couldn’t send."
}

/// Off the main thread (the store reads behind these calls must never block a frame; perf-clean rule).
func shareIO<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
    await Task.detached(priority: .userInitiated) { work() }.value
}

/// share-redo: iOS share-sheet suggestions. A sent message is donated as an `INSendMessageIntent` whose conversation identifier is the
/// chat / channel id: iOS then offers Cipherline + that chat in the share sheet's top row, and the Share Extension preselects it
/// (`extensionContext.intent`). Names only (no message content) — the same as the chat list on this phone shows.
enum ShareSuggestions {
    static func donate(_ t: ShareTargetFfi, enabled: Bool) { donate(id: t.id, kind: t.kind, title: t.title, avatarKey: t.otherUserId ?? t.serverId ?? t.id, enabled: enabled) }

    /// B6: `enabled` is the "Show chats in share suggestions" setting (`ShareSuggestionPref`); off donates nothing.
    static func donate(id: String, kind: String, title: String, avatarKey: String, enabled: Bool) {
        guard enabled else { return }
        let name = ShareCopy.place(title, channel: kind == "channel")
        let group = INSpeakableString(spokenPhrase: name)
        let intent = INSendMessageIntent(recipients: nil, outgoingMessageType: .outgoingMessageText, content: nil, speakableGroupName: group,
                                         conversationIdentifier: id, serviceName: nil, sender: nil, attachments: nil)
        if let png = initialsImage(key: avatarKey, name: title).pngData() { intent.setImage(INImage(imageData: png), forParameterNamed: \.speakableGroupName) }
        let i = INInteraction(intent: intent, response: nil)
        i.direction = .outgoing
        i.groupIdentifier = id
        i.donate(completion: nil)
    }

    /// Forget every suggestion (sign-out).
    static func clear() { INInteraction.deleteAll(completion: nil) }

    static func initialsImage(key: String, name: String) -> UIImage {
        let size = CGSize(width: 120, height: 120)
        return UIGraphicsImageRenderer(size: size).image { ctx in
            UIColor(avatarColor(key)).setFill()
            ctx.cgContext.fillEllipse(in: CGRect(origin: .zero, size: size))
            let text = initialsFor(name) as NSString
            let font = UIFont(name: "Nunito-ExtraBold", size: 46) ?? .boldSystemFont(ofSize: 46)
            let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: UIColor(red: 0.043, green: 0.059, blue: 0.118, alpha: 1)]
            let s = text.size(withAttributes: attrs)
            text.draw(at: CGPoint(x: (size.width - s.width) / 2, y: (size.height - s.height) / 2), withAttributes: attrs)
        }
    }
}
