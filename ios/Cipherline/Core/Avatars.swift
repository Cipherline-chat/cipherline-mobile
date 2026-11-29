import SwiftUI
import UIKit

/// Profile pictures for ClAvatar (desktop `useEncryptedAvatar`) — the iOS twin of Android
/// `core/Avatars.kt`. The core fetches and decrypts on this device; decoded images stay in memory
/// for the session, and are re-read only when the person's avatar id changes.
@MainActor
final class Avatars: ObservableObject {
    static let shared = Avatars()
    @Published private(set) var generation = 0
    /// Bounded (perf-1): ~96 avatars at 256 px (24 MiB; 40 % on a low-end phone). It was an unbounded dictionary kept for the whole session; an evicted picture is loaded again.
    private let images: NSCache<NSString, UIImage> = { let c = NSCache<NSString, UIImage>(); c.totalCostLimit = DeviceClass.cacheBytes(24 * 1024 * 1024); return c }()
    private var madeFrom: [String: String] = [:]

    // perf-c: avatar ids and on-disk thumbnails come from ONE batched, off-main core read instead of an `engine.avatarId` FFI call per avatar view on
    // the main thread (190 chat rows = 190 main-thread calls in the first second). The thumbnails are small encrypted files the core keeps next to
    // each picture's ciphertext (core `media_thumb.rs`); `warm()` reads them all once at launch into `images`, so a warm launch draws the pictures
    // in the first frame instead of initials-then-swap.
    struct Resolved: Sendable { let userId: String; let avatarId: String?; let thumb: Data? }
    /// The avatar attachment id last read for a user ("" = none); cleared by `invalidate()`.
    private var ids: [String: String] = [:]
    private var idsAt: [String: Date] = [:]
    /// A remembered id is trusted this long (a re-read is one batched off-main call, so the old "read on every load" freshness costs nothing on main).
    private static let idTTL: TimeInterval = 30
    private var waiters: [String: [CheckedContinuation<Resolved, Never>]] = [:]
    private var flushScheduled = false
    private var warmed = false
    /// Thumbnail size on disk (longest side): the 256 bucket serves both the normal and the low-end draw size.
    nonisolated static let thumbPx: UInt32 = 256

    init() { warm() }

    /// Read every stored avatar thumbnail once (off the main thread) and put the decoded pictures in the cache.
    func warm() {
        guard !warmed else { return }
        warmed = true
        let engine = Core.shared.engine   // read on the main actor (Core's own init is main-thread work); the detached task only uses the engine
        Task.detached(priority: .userInitiated) {
            let rows = engine.avatarThumbsKnown(maxPx: Avatars.thumbPx, limit: 400).compactMap { r -> (String, String, UIImage)? in
                guard let id = r.avatarId, let d = r.thumb, let img = Avatars.downsample(d, max: Int(Avatars.thumbPx)) else { return nil }
                return (r.userId, id, img)
            }
            guard !rows.isEmpty else { return }
            // perf-f: published to a locked hand-off FIRST, so a list body that runs before the main-actor hop below (measured: the launch's first
            // Home body ran ~100 ms after this read finished but before the hop, and drew initials) already finds the picture in `cached`.
            Avatars.handoff.withLock { h in for (u, id, img) in rows { h[u] = (id, img) } }
            await MainActor.run {
                let me = Avatars.shared
                for (u, id, img) in rows where me.madeFrom[u] == nil {
                    me.images.setObject(img, forKey: u as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4))
                    me.madeFrom[u] = id; me.ids[u] = id; me.idsAt[u] = Date()
                }
                me.generation += 1
                Avatars.handoff.withLock { $0.removeAll() }   // applied: from here on the cache (and a later avatar change) is the truth
            }
        }
    }

    /// Batch the id lookups of every avatar view that asks in the same pass into one off-main core call.
    private func resolve(_ userId: String) async -> Resolved {
        await withCheckedContinuation { (c: CheckedContinuation<Resolved, Never>) in
            waiters[userId, default: []].append(c)
            if !flushScheduled { flushScheduled = true; Task { await self.flush() } }
        }
    }

    private func flush() async {
        await Task.yield()   // let the rest of this pass's `.task`s queue behind the first
        flushScheduled = false
        let batch = waiters; waiters = [:]
        guard !batch.isEmpty else { return }
        let users = Array(batch.keys)
        let rows = await engineIO { Core.shared.engine.avatarThumbs(userIds: users, maxPx: Avatars.thumbPx).map { Resolved(userId: $0.userId, avatarId: $0.avatarId, thumb: $0.thumb) } }
        var by: [String: Resolved] = [:]
        for r in rows { by[r.userId] = r }
        for (u, cs) in batch {
            let r = by[u] ?? Resolved(userId: u, avatarId: nil, thumb: nil)
            ids[u] = r.avatarId ?? ""; idsAt[u] = Date()
            for c in cs { c.resume(returning: r) }
        }
    }

    /// The bytes kept as a thumbnail: JPEG, or PNG when the picture has transparency. Nil when it cannot be encoded.
    nonisolated static func thumbData(_ img: UIImage) -> Data? {
        let alpha = img.cgImage.map { [.first, .last, .premultipliedFirst, .premultipliedLast].contains($0.alphaInfo) } ?? false
        return MediaBoxPlan.thumbIsPNG(hasAlpha: alpha) ? img.pngData() : img.jpegData(compressionQuality: 0.85)
    }

    func cached(_ userId: String) -> UIImage? {
        if let i = images.object(forKey: userId as NSString) { return i }
        // perf-f: the launch warm read may have finished while its main-actor hop is still queued behind this body: take it from the hand-off.
        guard madeFrom[userId] == nil, let (id, img) = Avatars.handoff.withLock({ $0[userId] }) else { return nil }
        images.setObject(img, forKey: userId as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4))
        madeFrom[userId] = id; ids[userId] = id; idsAt[userId] = Date()
        return img
    }
    /// perf-f: the launch warm read's results, readable from any thread (a dictionary lookup under a lock; no core call).
    nonisolated static let handoff = LockedBox<[String: (String, UIImage)]>([:])

    /// Group photos: conversation id -> avatar attachment id (`GET /conversations`), keyed like a user's picture so `ClAvatar(id: conversation.id)` just works.
    private var groupIds: [String: String] = [:]
    /// `refreshGroups` for the "conversations changed" EVENT path (perf-1; twin of Android): at most one `GET /conversations` per 5 s, ending on
    /// the latest state. Every incoming message emits conversationsChanged, and each used to cost that request.
    private var groupsAt = Date.distantPast
    private var groupsSoonPending = false
    func refreshGroupsSoon() {
        let wait = groupsAt.addingTimeInterval(5).timeIntervalSinceNow
        if wait <= 0 { Task { await refreshGroups() }; return }
        guard !groupsSoonPending else { return }
        groupsSoonPending = true
        Task { try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000)); groupsSoonPending = false; await refreshGroups() }
    }

    func refreshGroups() async {
        groupsAt = Date()
        guard let raw = try? await Core.shared.engine.apiJson(method: "GET", path: "/conversations", bodyJson: nil),
              let any = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) else { return }
        let arr = (any as? [[String: Any]]) ?? ((any as? [String: Any])?["conversations"] as? [[String: Any]]) ?? []
        var changed = false
        for o in arr where (o["type"] as? String) == "group" {
            let id = (o["conversation_id"] as? String) ?? (o["id"] as? String) ?? ""
            let av = ((o["avatar_url"] as? String) ?? (o["avatar_attachment"] as? String)) ?? ""
            if !id.isEmpty, groupIds.updateValue(av, forKey: id) != av { changed = true }
        }
        if changed { generation += 1 }
    }

    func load(_ userId: String) async -> UIImage? {
        guard !userId.isEmpty else { return nil }
        let group = groupIds[userId]
        var known: String? = group ?? (idsAt[userId].map { -$0.timeIntervalSinceNow < Avatars.idTTL } == true ? ids[userId] : nil)
        if known == nil {
            let r = await resolve(userId)
            known = r.avatarId ?? ""
            // The picture's thumbnail is on disk: decode it off the main thread and show it without touching the full file.
            if let id = r.avatarId, let d = r.thumb, madeFrom[userId] != id,
               let img = await Task.detached(operation: { Avatars.downsample(d, max: Int(Avatars.thumbPx)) }).value {
                images.setObject(img, forKey: userId as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4)); madeFrom[userId] = id
            }
        }
        let current = known ?? ""
        let have = images.object(forKey: userId as NSString)
        if madeFrom[userId] == current, !AnimatedMedia.needsBytes("avatar:\(userId)"), have != nil || current.isEmpty { return have }
        if current.isEmpty { images.removeObject(forKey: userId as NSString); madeFrom[userId] = ""; return nil }
        let fetched: Data? = if let group { await Core.shared.engine.profileImage(attachmentId: group) } else { await Core.shared.engine.avatar(userId: userId, network: true) }
        guard let data = fetched else { return have }
        // Drawn at most ~72 pt: downsample, never keep the full upload decoded.
        // An animated picture keeps its bytes for ClAvatar to play (ClAnimatedPicture); `img` is its first frame.
        let animated = AnimatedMedia.offer("avatar:\(userId)", data)
        let px = DeviceClass.lowEnd ? 192 : 256
        let img = await Task.detached { Avatars.downsample(data, max: px) }.value
        if let img {
            images.setObject(img, forKey: userId as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4)); madeFrom[userId] = current
            // Keep a thumbnail for the next launch. An animated picture is skipped: it needs its bytes again to play, so it keeps the full path.
            if !animated, group == nil, !current.isEmpty {
                let id = current
                Task.detached(priority: .utility) { if let d = Avatars.thumbData(img) { _ = Core.shared.engine.avatarThumbPut(avatarId: id, maxPx: Avatars.thumbPx, bytes: d) } }
            }
        }
        return img
    }

    func invalidate() { ids.removeAll(); idsAt.removeAll(); generation += 1 }

    nonisolated static func downsample(_ data: Data, max: Int) -> UIImage? {
        // Security I-05 (audit A5), written blind: a peer's avatar declaring 60000 x 60000 must not reach ImageIO (same limits as Android).
        guard let (w, h) = ImageGuard.dimensions(data), ImageGuard.acceptable(w, h) else { return nil }
        guard let src = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let opts: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: max,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,   // perf-c: decode here, off the main thread, not at first draw
        ]
        guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// Where ClAvatar gets pictures; nil (the default) = initials only (galleries, previews).
private struct AvatarsKey: EnvironmentKey { static let defaultValue: Avatars? = nil }
extension EnvironmentValues {
    var avatars: Avatars? {
        get { self[AvatarsKey.self] }
        set { self[AvatarsKey.self] = newValue }
    }
}

/// perf-f: a value behind a lock, for a hand-off between a worker and the main actor.
final class LockedBox<T>: @unchecked Sendable {
    private var value: T
    private let lock = NSLock()
    init(_ v: T) { value = v }
    func withLock<R>(_ f: (inout T) -> R) -> R { lock.lock(); defer { lock.unlock() }; return f(&value) }
}
