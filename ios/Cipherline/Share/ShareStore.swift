import Foundation

/// share-redo: where shared files wait (App Group container, so the app can finish what the Share Extension could not), and the
/// one-time "Open chat" hand-off from the extension to the app. Compiled into the app and the Share Extension.
///
/// `<group>/Library/Application Support/share-outbox/`
///   `in-<uuid>/`  the extension's (or "Open in"'s) own copies of what was shared, deleted when the share sheet closes;
///   `out/`        each destination's copy, named by the core's outbox (`_local_path`), deleted by the core after its upload.
/// Both are plaintext until uploaded (as every queued attachment is): protection `completeUnlessOpen`, excluded from backups.
enum ShareStore {
    static var root: URL? { SharedStore.groupRoot?.appendingPathComponent("Library/Application Support/share-outbox", isDirectory: true) }
    static var outDir: URL? { root?.appendingPathComponent("out", isDirectory: true) }

    /// Creates (if needed) a protected, non-backed-up directory.
    @discardableResult
    static func ensure(_ dir: URL) -> Bool {
        let fm = FileManager.default
        do { try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.completeUnlessOpen]) } catch { return false }
        var u = dir
        var v = URLResourceValues(); v.isExcludedFromBackup = true
        try? u.setResourceValues(v)
        return true
    }

    /// A fresh directory for one share's own copies.
    static func newBatch() -> URL? {
        guard let root, ensure(root), let out = outDir, ensure(out) else { return nil }
        let d = root.appendingPathComponent("in-\(UUID().uuidString)", isDirectory: true)
        return ensure(d) ? d : nil
    }

    /// Remove the whole outbox: every plaintext copy of what this account shared in (account switch / delete, sign-out wipe). A13.
    static func removeAll() {
        guard let root else { return }
        try? FileManager.default.removeItem(at: root)
    }

    /// A13: the `out/` copies nothing points at any more. The core deletes every `out/` file that no stored message or outbox row names (a file still queued for
    /// upload is never touched); it does this on every engine start too. Off the main thread: it reads the store. App only (the extension has no engine to ask).
    static func sweepOutbox(_ engine: ClEngine) {
        Task.detached(priority: .utility) { _ = engine.sweepShareOutbox() }
    }

    /// Batches a share sheet that was killed left behind (never `out/` here: those belong to the outbox until uploaded; see `sweepOutbox`).
    static func sweepStale(olderThan age: TimeInterval = 3600) {
        guard let root else { return }
        let fm = FileManager.default
        for b in (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [] where b.lastPathComponent.hasPrefix("in-") {
            let at = (try? b.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantPast
            if Date().timeIntervalSince(at) > age { try? fm.removeItem(at: b) }
        }
        // The retired inbox of the old flow (the extension used to copy here and open the app).
        if let g = SharedStore.groupRoot { try? fm.removeItem(at: g.appendingPathComponent("share-inbox")) }
    }

    // ── "Open chat": the extension → the app, one time ──────────────────────────────────────

    private static var tokenFile: URL? { root?.appendingPathComponent("open-token.json") }
    static let scheme = "cipherline-share"

    /// The extension writes which chat to open and gets the URL to open the app with. A URL alone opens nothing: only a token the
    /// extension wrote a moment ago does (another app cannot navigate Cipherline by calling this scheme).
    static func openURL(conversationId: String) -> URL? {
        guard let root, ensure(root), let f = tokenFile else { return nil }
        let token = UUID().uuidString
        let rec: [String: Any] = ["t": token, "c": conversationId, "at": Date().timeIntervalSince1970]
        guard let d = try? JSONSerialization.data(withJSONObject: rec), (try? d.write(to: f, options: [.atomic, .completeFileProtectionUnlessOpen])) != nil else { return nil }
        return URL(string: "\(scheme)://open?t=\(token)")
    }

    /// The app: the chat a `cipherline-share://open?t=…` URL names, once, within two minutes of the extension writing it.
    static func consumeOpen(_ url: URL) -> String? {
        guard url.scheme == scheme, url.host == "open",
              let t = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first(where: { $0.name == "t" })?.value,
              let f = tokenFile, let d = try? Data(contentsOf: f),
              let rec = (try? JSONSerialization.jsonObject(with: d)) as? [String: Any] else { return nil }
        try? FileManager.default.removeItem(at: f)
        guard rec["t"] as? String == t, let c = rec["c"] as? String, let at = rec["at"] as? Double, Date().timeIntervalSince1970 - at < 120 else { return nil }
        return c
    }
}
