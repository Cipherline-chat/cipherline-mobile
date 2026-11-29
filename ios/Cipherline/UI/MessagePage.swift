import Foundation

/// perf-2 (iOS twin of Android `ui/MessagePage.kt`; **written blind, not compiled — no Mac on this box**; the generated names
/// `messagesDelta(conversationId:beforeOrderAt:limit:known:)`, `MessageStampFfi(id:stamp:)`, `MessagePageFfi.stamps/.rows` follow the
/// uniffi Swift naming of the Rust `messages_delta` / `MessageStampFfi` / `MessagePageFfi` and are unverified).
///
/// The open thread's rows, read as a DELTA: the core stamps each row with a hash of everything the row is a function of; we send back the stamp
/// of every row we hold and get only the rows that are new or changed. The rest is taken from the list we already have, so the result equals a
/// full `messages()` read (proved in the core's tests against the old reader) while an incoming message no longer re-shapes and re-sends 120 rows.
final class MessagePage {
    private var stamps: [String: UInt64] = [:]

    /// The newest `limit` rows (or those before `before`), oldest first, merging `held` (the rows shown now) with the core's delta.
    func read(_ engine: ClEngine, conversationId: String, before: String?, limit: UInt32, held: [MessageFfi]) -> [MessageFfi] {
        var known: [MessageStampFfi] = []
        known.reserveCapacity(held.count)
        for m in held { if let s = stamps[m.id] { known.append(MessageStampFfi(id: m.id, stamp: s)) } }
        let page = engine.messagesDelta(conversationId: conversationId, beforeOrderAt: before, limit: limit, known: known)
        var fresh: [String: MessageFfi] = [:]
        for r in page.rows { fresh[r.id] = r }
        var heldById: [String: MessageFfi] = [:]
        if fresh.count < page.stamps.count { for m in held { heldById[m.id] = m } }
        var out: [MessageFfi] = []
        out.reserveCapacity(page.stamps.count)
        for s in page.stamps {
            // Unreachable by the protocol; if it ever happens a full read is always right.
            guard let row = fresh[s.id] ?? heldById[s.id] else {
                stamps.removeAll()
                return engine.messages(conversationId: conversationId, beforeOrderAt: before, limit: limit)
            }
            out.append(row)
            stamps[s.id] = s.stamp
        }
        return out
    }

    /// perf-b: `read` with the core call on a worker (the open's page growth runs while the user may already be scrolling). The stamps
    /// are taken and stored on the caller's (main) actor; only the FFI call and the rare full-read fallback leave it.
    @MainActor func readAsync(_ engine: ClEngine, conversationId: String, before: String?, limit: UInt32, held: [MessageFfi]) async -> [MessageFfi] {
        var known: [MessageStampFfi] = []
        known.reserveCapacity(held.count)
        for m in held { if let s = stamps[m.id] { known.append(MessageStampFfi(id: m.id, stamp: s)) } }
        let sent = known
        let page = await engineIO { engine.messagesDelta(conversationId: conversationId, beforeOrderAt: before, limit: limit, known: sent) }
        var fresh: [String: MessageFfi] = [:]
        for r in page.rows { fresh[r.id] = r }
        var heldById: [String: MessageFfi] = [:]
        if fresh.count < page.stamps.count { for m in held { heldById[m.id] = m } }
        var out: [MessageFfi] = []
        out.reserveCapacity(page.stamps.count)
        var newStamps: [(String, UInt64)] = []
        for s in page.stamps {
            guard let row = fresh[s.id] ?? heldById[s.id] else {
                stamps.removeAll()
                return await engineIO { engine.messages(conversationId: conversationId, beforeOrderAt: before, limit: limit) }
            }
            out.append(row)
            newStamps.append((s.id, s.stamp))
        }
        for (id, st) in newStamps { stamps[id] = st }
        return out
    }

    static let windowSlack = 48
    static let anchorTries = 6
    static let pageRows = 120

    /// scroll-fix-2 (twin of Android `MessagePage.readWindow`, written blind): a reload that keeps EVERY row the screen holds. The window used to be the newest
    /// `max(page, held.count)` rows, so one arrival evicted the OLDEST held row (at the top of a thread the reader's view jumped). It is sized from the oldest held row
    /// that still exists (`messageDepth`), with `windowSlack` extra rows so an arrival racing the read cannot shift it, then trimmed back to that anchor.
    func readWindow(_ engine: ClEngine, conversationId: String, held: [MessageFfi]) -> [MessageFfi] {
        var limit = MessagePage.pageRows
        var anchor: String? = nil
        if !held.isEmpty {
            for m in held.prefix(MessagePage.anchorTries) {
                if let d = engine.messageDepth(conversationId: conversationId, messageId: m.id) { limit = max(MessagePage.pageRows, Int(d) + MessagePage.windowSlack); anchor = m.id; break }
            }
            if anchor == nil { limit = max(MessagePage.pageRows, held.count) }
        }
        let rows = read(engine, conversationId: conversationId, before: nil, limit: UInt32(limit), held: held)
        if let a = anchor, let i = rows.firstIndex(where: { $0.id == a }), i > 0 { return Array(rows[i...]) }
        return rows
    }

    /// Forget stamps of rows no longer shown.
    func retain(_ shown: [MessageFfi]) {
        if stamps.count <= shown.count + 64 { return }
        let ids = Set(shown.map(\.id))
        stamps = stamps.filter { ids.contains($0.key) }
    }
}
