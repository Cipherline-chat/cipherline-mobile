import Foundation

/// 0xdead10cc, the decision half (pure Foundation, compiled into `CipherlineLogicTests`): WHEN may this process touch the shared
/// database, and which engine events may reach the screens.
///
/// iOS kills a SUSPENDED process that holds a file lock on a file in the App Group container, and the database is one. Closing the
/// connections at backgrounding is not enough on its own: anything that opens one again in the moment before suspension (a badge sync,
/// a server column reload, a socket event, a redraw for the app switcher) holds a lock when iOS freezes the process. So the process
/// has an ACCESS STATE, GRDB-style:
///
///   open   = the app is in the foreground, OR something holds a LEASE (a background wake window: push handler, VoIP ring pull, BG
///            task, notification action; or a call that goes on in the background).
///   closed = everything else. The core REFUSES every database access (`ClEngine.dbRefuse(on: true)`, instant) and the UI starts no
///            database-backed work; the connections are closed in the background (`suspendDb`).
///
/// Only an explicit transition reopens it. This type is the state machine; `DbSuspension` (NseBridge.swift) executes it.
struct DbAccessGate: Equatable {
    /// What the owner must do now.
    enum Transition: Equatable { case none, open, close }

    private(set) var foreground: Bool
    private(set) var leases: Set<String> = []

    init(foreground: Bool) { self.foreground = foreground }

    /// The process may use the database right now.
    var isOpen: Bool { foreground || !leases.isEmpty }

    private mutating func settle(from was: Bool) -> Transition {
        switch (was, isOpen) {
        case (false, true): return .open
        case (true, false): return .close
        default: return .none
        }
    }

    mutating func appForeground() -> Transition { let was = isOpen; foreground = true; return settle(from: was) }
    mutating func appBackground() -> Transition { let was = isOpen; foreground = false; return settle(from: was) }
    /// A named lease: idempotent per name (two begins of one name are one lease), so a reordered or doubled call cannot leak it.
    mutating func begin(_ name: String) -> Transition { let was = isOpen; leases.insert(name); return settle(from: was) }
    mutating func end(_ name: String) -> Transition { let was = isOpen; leases.remove(name); return settle(from: was) }
}

/// Engine events held back while the app is not on screen, replayed once when it comes back (`Core.Listener`). Every subscriber of the
/// event stream (69 of them) reloads from the database in reaction; none of that may run in the background. What is held is a SET:
/// the same kind of refresh asked ten times is one replay, and a flood collapses into the coarse "everything changed" set.
struct HeldEvents<Event> {
    /// `nil` = not a refresh (a call, a session end, a connection state): never held, always passed.
    let refreshKey: (Event) -> String?
    /// An event that is simply dropped while held back (typing indicators: stale by the time anyone looks).
    let ephemeral: (Event) -> Bool
    /// What "re-read everything" is, as events (the replay of an overflow).
    let everything: () -> [Event]
    let cap: Int

    private(set) var held: [(key: String, event: Event)] = []
    private(set) var overflowed = false

    init(cap: Int = 128, refreshKey: @escaping (Event) -> String?, ephemeral: @escaping (Event) -> Bool = { _ in false }, everything: @escaping () -> [Event]) {
        self.cap = cap; self.refreshKey = refreshKey; self.ephemeral = ephemeral; self.everything = everything
    }

    var isEmpty: Bool { held.isEmpty && !overflowed }

    /// True = the event was taken (held); false = the caller passes it on.
    mutating func offer(_ e: Event) -> Bool {
        if ephemeral(e) { return true }
        guard let k = refreshKey(e) else { return false }
        if overflowed { return true }
        // The newest of a kind replaces the older one in place (same key = same refresh).
        if let i = held.firstIndex(where: { $0.key == k }) { held[i] = (k, e); return true }
        if held.count >= cap { overflowed = true; held.removeAll(); return true }
        held.append((k, e))
        return true
    }

    /// What to replay, oldest first; empties the buffer.
    mutating func drain() -> [Event] {
        defer { held.removeAll(); overflowed = false }
        return overflowed ? everything() : held.map(\.event)
    }
}
