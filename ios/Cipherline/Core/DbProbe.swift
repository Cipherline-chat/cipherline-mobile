#if DEBUG
import Foundation

/// 0xdead10cc evidence for a build that cannot be killed by it (the simulator never enforces the rule): with `-dbprobe`, log the database
/// gate every half second. A healthy background looks like `gate=up conns=0` with `refusals` the only number that moves (each refusal is
/// something that tried to touch the database while it must not; reading the counters themselves touches no database).
enum DbProbe {
    private static var timer: DispatchSourceTimer?

    static func startIfRequested() {
        guard timer == nil, DevHooks.args.contains("-dbprobe") else { return }
        let q = DispatchQueue(label: "chat.cipherline.dbprobe")
        let t = DispatchSource.makeTimerSource(queue: q)
        var last = ""
        var lastRefusals: UInt64 = 0
        t.schedule(deadline: .now() + 1, repeating: 0.5)
        t.setEventHandler {
            let e = Core.shared.engine
            let refusals = e.dbRefusals()
            let line = "gate=\(e.dbGateUp() ? "up" : "down") swiftOpen=\(DbAccess.isOpen ? 1 : 0) fg=\(DbAccess.isForeground ? 1 : 0) conns=\(e.dbConnectionsOpen() ? 1 : 0)"
            if line != last || refusals != lastRefusals {
                NSLog("DBPROBE %@ refusals=%llu (+%llu)", line, refusals, refusals &- lastRefusals)
                last = line; lastRefusals = refusals
            }
        }
        t.resume()
        timer = t
        // `-dbprobe-poke`: stand in for everything that touched the database in the TestFlight crash logs (a badge count, a settings read
        // behind a server column, a conversation read) every second, whatever state the app is in. Backgrounded, each call must be REFUSED
        // (counted above, no connection opened); in the foreground each must work.
        if DevHooks.args.contains("-dbprobe-poke") {
            let p = DispatchSource.makeTimerSource(queue: DispatchQueue(label: "chat.cipherline.dbprobe.poke"))
            p.schedule(deadline: .now() + 1, repeating: 1.0)
            p.setEventHandler {
                let e = Core.shared.engine
                _ = e.appBadgeCount()
                _ = e.setting(key: "probe.poke")
                _ = e.conversations()
            }
            p.resume()
            poker = p
        }
    }
    private static var poker: DispatchSourceTimer?
}
#endif
