import Foundation
import os

#if DEBUG
/// DEV ONLY (perf-audit, compiled out of Release): named timestamps for load / open timing.
/// `SIMCTL_CHILD_CL_DEV_PERFLOG=<file>` appends `<ms since process exec> <name>` per mark (also an os_signpost event, category
/// "PointsOfInterest", so Instruments shows them). `DevPerf.mark("x")` is a no-op without the env var.
/// Scripted opens (no XCUITest, whose accessibility snapshots swamp the main thread): `CL_DEV_PERFLOG=<file>` and a command file
/// `<file>.cmd` with `open-dm <index>` / `open-group <index>` / `open-conv <conversation id>` is polled once a second; AppRoot registers `DevPerf.openHook`
/// (see docs/perf/perf-marks.patch). `back` closes the open page.
enum DevPerf {
    static let path: String? = ProcessInfo.processInfo.environment["CL_DEV_PERFLOG"].flatMap { $0.isEmpty ? nil : $0 }
    private static let signposter = OSSignposter(subsystem: "chat.cipherline.perf", category: .pointsOfInterest)
    private static let lock = NSLock()
    /// Seconds between the process being exec'd and now (includes dyld + static init before `main`).
    private static func sinceExec() -> Double {
        var kp = kinfo_proc(); var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, 4, &kp, &size, nil, 0) == 0 else { return -1 }
        let st = kp.kp_proc.p_starttime
        return Date().timeIntervalSince1970 - (Double(st.tv_sec) + Double(st.tv_usec) / 1_000_000)
    }
    static func mark(_ name: String) {
        guard let path else { return }
        signposter.emitEvent("mark", "\(name, privacy: .public)")
        let line = String(format: "%.1f %@\n", sinceExec() * 1000, name)
        lock.lock(); defer { lock.unlock() }
        if let h = FileHandle(forWritingAtPath: path) { h.seekToEndOfFile(); h.write(Data(line.utf8)); try? h.close() }
        else { FileManager.default.createFile(atPath: path, contents: Data(line.utf8)) }
    }
    /// Time a synchronous block: logs `<name> took <ms>`.
    @discardableResult static func time<T>(_ name: String, _ f: () throws -> T) rethrows -> T {
        guard path != nil else { return try f() }
        let t = CFAbsoluteTimeGetCurrent(); let r = try f()
        mark(String(format: "%@ took %.1fms", name, (CFAbsoluteTimeGetCurrent() - t) * 1000)); return r
    }
    /// Registered by AppRoot: opens DM / group number `i` of Home's list as a tap would.
    static var openHook: ((_ kind: String, _ i: Int, _ arg: String) -> Void)?
    static var closeHook: (() -> Void)?
    private static var polling = false
    static func startPolling() {
        guard path != nil, !polling else { return }
        polling = true
        Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in
            guard let path, let txt = try? String(contentsOfFile: path + ".cmd", encoding: .utf8) else { return }
            try? FileManager.default.removeItem(atPath: path + ".cmd")
            let p = txt.split(whereSeparator: { $0 == " " || $0 == "\n" }).map(String.init)
            if p.first == "open-dm" || p.first == "open-group", p.count > 1, let i = Int(p[1]) { DevPerfOnce.reset(); mark("tap \(p[0]) \(i)"); openHook?(p[0], i, "") }
            else if p.first == "open-conv", p.count > 1 { DevPerfOnce.reset(); mark("tap open-conv \(p[1])"); openHook?("open-conv", 0, p[1]) }
            else if p.first == "back" { DevPerfOnce.reset(); mark("tap back"); closeHook?() }
            else if p.first == "mark", p.count > 1 { mark(p[1]) }
        }
    }
}
/// Marks a name only the first time since the last scripted tap (body re-evaluations).
enum DevPerfOnce {
    private static var seen = Set<String>()
    static func once(_ n: String) { if seen.insert(n).inserted { DevPerf.mark(n) } }
    static func reset() { seen.removeAll() }
}
#else
enum DevPerfOnce { static func once(_ n: String) {}; static func reset() {} }
enum DevPerf {
    @inline(__always) static func mark(_ name: String) {}
    @inline(__always) static func time<T>(_ name: String, _ f: () throws -> T) rethrows -> T { try f() }
    static var openHook: ((_ kind: String, _ i: Int, _ arg: String) -> Void)? = nil
    static var closeHook: (() -> Void)? = nil
    static func startPolling() {}
}
#endif
