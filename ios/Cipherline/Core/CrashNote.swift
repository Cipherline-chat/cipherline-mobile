import Foundation

// ios-crash-capture: the pure half of crash capture (Foundation only, so the logic tests compile it without the app).
//
// A crash is kept as a small JSON "note" in `<Application Support>/crash/`, the SAME shape Android writes to `crash/pending.json`
// (`error_name`, `message`, `stack`, `occurred_at`). On the next launch the app turns it into a `CrashFfi` and either sends it quietly
// ("Automatically send crash reports", `diagMayAutoSend`) or asks (the crash card). The core scrubs everything again when the report is
// built, and `scrub_stack` keeps ONLY frames shaped `name(file[:line])` (core/cl-sync/src/diagnostics.rs), so every frame written here
// is shaped that way: `0x<offset>(<binary>)` for MetricKit frames, `<symbol>(<binary>)` for an Objective-C exception.
//
// Three writers, one reader:
//  * `rust`   — the Rust panic hook (`diagInstallPanicHook`): the panic message + source file:line, written before the process dies.
//  * `inproc` — `NSSetUncaughtExceptionHandler`: exception name, reason and the symbolicated return addresses.
//  * `native` — MetricKit's `MXCrashDiagnostic` on the NEXT launch: signal, exception type/code, termination reason (0xdead10cc,
//               0x8badf00d …), VM-region note and the call-stack tree flattened to the top frames. Covers what no in-process code
//               can see (a kill, a watchdog, EXC_BAD_ACCESS), and is the only writer that survives those.
// One crash usually produces an in-process note AND a MetricKit diagnostic: `addNative` folds the second into the first.

struct CrashNote: Equatable, Codable {
    var errorName: String
    var message: String
    var stack: [String]
    var occurredAt: String

    enum CodingKeys: String, CodingKey {
        case errorName = "error_name", message, stack, occurredAt = "occurred_at"
    }
}

enum CrashDiagnosticMapper {
    /// Frames kept from a call stack (the core keeps 12 as well).
    static let maxFrames = 12
    static let maxMessage = 300
    static let maxName = 80

    static let signals: [Int64: String] = [1: "SIGHUP", 2: "SIGINT", 3: "SIGQUIT", 4: "SIGILL", 5: "SIGTRAP", 6: "SIGABRT", 7: "SIGEMT", 8: "SIGFPE",
                                           9: "SIGKILL", 10: "SIGBUS", 11: "SIGSEGV", 12: "SIGSYS", 13: "SIGPIPE", 14: "SIGALRM", 15: "SIGTERM"]
    static let exceptionTypes: [Int64: String] = [1: "EXC_BAD_ACCESS", 2: "EXC_BAD_INSTRUCTION", 3: "EXC_ARITHMETIC", 4: "EXC_EMULATION", 5: "EXC_SOFTWARE",
                                                  6: "EXC_BREAKPOINT", 7: "EXC_SYSCALL", 8: "EXC_MACH_SYSCALL", 9: "EXC_RPC_ALERT", 10: "EXC_CRASH",
                                                  11: "EXC_RESOURCE", 12: "EXC_GUARD", 13: "EXC_CORPSE_NOTIFY"]

    /// `MXCrashDiagnostic.jsonRepresentation()` → a note. `nil` only when the data is not JSON at all; a diagnostic with missing
    /// fields still produces a note (name "ios_crash") so a report is never dropped for a field Apple left out.
    static func note(fromMetricKitJSON data: Data, occurredAt: Date) -> CrashNote? {
        guard let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
        let meta = root["diagnosticMetaData"] as? [String: Any] ?? [:]
        let signal = int(meta["signal"]).flatMap { signals[$0] ?? "SIG\($0)" }
        let exType = int(meta["exceptionType"]).flatMap { exceptionTypes[$0] ?? "EXC_\($0)" }
        let reason = clean(meta["terminationReason"] as? String, max: 140)

        // Name: "EXC_BAD_ACCESS/SIGSEGV", plus the termination code when there is a well-known one ("EXC_CRASH/SIGKILL 0xdead10cc").
        var name = [exType, signal].compactMap { $0 }.joined(separator: "/")
        if name.isEmpty { name = "ios_crash" }
        if let code = reason.flatMap({ terminationCode(in: $0) }) { name += " \(code)" }

        var parts: [String] = []
        if let r = reason { parts.append(r) }
        if let c = int(meta["exceptionCode"]), c != 0 { parts.append("code 0x" + String(UInt64(bitPattern: c), radix: 16)) }
        let ver = clean(meta["appVersion"] as? String, max: 30), build = clean(meta["appBuildVersion"] as? String, max: 30)
        if let v = ver { parts.append("app " + v + (build.map { " (\($0))" } ?? "")) }
        if let vm = clean(meta["virtualMemoryRegionInfo"] as? String, max: 120) { parts.append("vm: " + vm) }

        return CrashNote(errorName: String(name.prefix(maxName)),
                         message: String(parts.joined(separator: " | ").prefix(maxMessage)),
                         stack: frames(fromCallStackTree: root["callStackTree"] as? [String: Any]),
                         occurredAt: iso(occurredAt))
    }

    /// The crashed thread's chain, innermost frame first: `0x<offset>(<binary>)`. MetricKit's tree is outermost-first (thread start at
    /// the root, the crash at the deepest leaf), so the chain is reversed. Symbol names are absent from the tree; the offset into the
    /// binary lets the owner symbolicate with the build's dSYM.
    static func frames(fromCallStackTree tree: [String: Any]?) -> [String] {
        guard let stacks = tree?["callStacks"] as? [[String: Any]], !stacks.isEmpty else { return [] }
        let stack = stacks.first(where: { ($0["threadAttributed"] as? Bool) == true }) ?? stacks[0]
        guard var node = (stack["callStackRootFrames"] as? [[String: Any]])?.first else { return [] }
        var chain: [String] = []
        for _ in 0..<512 {   // bounded: a malformed (cyclic-looking) tree cannot spin
            chain.append(frame(binary: node["binaryName"] as? String, offset: int(node["offsetIntoBinaryTextSegment"]), address: int(node["address"])))
            // Follow the heaviest child (a crash stack is a single chain; a sampled tree branches).
            guard let subs = node["subFrames"] as? [[String: Any]], let next = subs.max(by: { (int($0["sampleCount"]) ?? 0) < (int($1["sampleCount"]) ?? 0) }) else { break }
            node = next
        }
        return Array(chain.reversed().prefix(maxFrames))
    }

    static func frame(binary: String?, offset: Int64?, address: Int64?) -> String {
        let off = offset ?? address ?? 0
        return "0x" + String(UInt64(bitPattern: off), radix: 16) + "(" + sanitize(binary ?? "unknown", max: 40) + ")"
    }

    /// One `Thread.callStackSymbols` line (`3   CoreFoundation   0x00000001804b3a2c __exceptionPreprocess + 164`) → `symbol(binary)`.
    static func frame(fromSymbolLine line: String) -> String {
        let t = line.split(whereSeparator: { $0 == " " || $0 == "\t" }).map(String.init)
        guard t.count >= 4 else { return "unknown(unknown)" }
        let binary = t[1]
        var symbol = t[3..<t.count].joined(separator: " ")
        if let plus = symbol.range(of: " + ", options: .backwards) { symbol = String(symbol[..<plus.lowerBound]) }
        if symbol.isEmpty { symbol = t[2] }
        return sanitize(symbol, max: 100) + "(" + sanitize(binary, max: 40) + ")"
    }

    /// Only the characters the core's code-frame rule accepts survive; everything else becomes `_`.
    static func sanitize(_ s: String, max: Int) -> String {
        let ok = Set("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.$-")
        let out = String(s.map { ok.contains($0) ? $0 : "_" }.prefix(max))
        return out.isEmpty ? "unknown" : out
    }

    /// A termination code worth putting in the name: the watchdog / lifecycle kills that have a signature of their own.
    static func terminationCode(in reason: String) -> String? {
        for code in ["0xdead10cc", "0x8badf00d", "0xc00010ff", "0xdeadfa11", "0xbaadca11", "0xbad22222", "0xd00dfeed", "0xdead10cd"] where reason.lowercased().contains(code) { return code }
        return nil
    }

    static func iso(_ d: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: d)
    }

    static func date(fromISO s: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.date(from: s)
    }

    private static func int(_ v: Any?) -> Int64? { (v as? NSNumber)?.int64Value }

    /// One line, collapsed whitespace, bounded; `nil` when nothing is left.
    private static func clean(_ s: String?, max: Int) -> String? {
        guard let s else { return nil }
        let t = s.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
        return t.isEmpty ? nil : String(t.prefix(max))
    }
}

enum CrashNoteStore {
    enum Source: String, CaseIterable { case rust, inproc, native }   // priority order: the first one present describes the crash best

    static func file(_ source: Source, in dir: URL) -> URL { dir.appendingPathComponent("pending-\(source.rawValue).json") }
    /// The path the Rust panic hook writes to.
    static func rustPath(in dir: URL) -> String { file(.rust, in: dir).path }

    @discardableResult
    static func write(_ note: CrashNote, _ source: Source, in dir: URL) -> Bool {
        guard let data = try? JSONEncoder().encode(note) else { return false }
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return (try? data.write(to: file(source, in: dir))) != nil
    }

    /// A MetricKit diagnostic: when an in-process note for the same crash is already on disk, the diagnostic is folded into its message
    /// (signal + termination code) instead of becoming a second prompt; otherwise it is the note.
    static func addNative(_ note: CrashNote, in dir: URL) {
        for s in [Source.rust, .inproc] {
            if var existing = read(s, in: dir) {
                existing.message = String((existing.message + " | MetricKit: " + note.errorName).prefix(CrashDiagnosticMapper.maxMessage))
                if existing.stack.count < 2 { existing.stack += note.stack }
                write(existing, s, in: dir)
                return
            }
        }
        write(note, .native, in: dir)
    }

    static func read(_ source: Source, in dir: URL) -> CrashNote? {
        guard let d = try? Data(contentsOf: file(source, in: dir)) else { return nil }
        return try? JSONDecoder().decode(CrashNote.self, from: d)
    }

    /// The note to offer / send: the highest-priority one present (a note that does not decode is deleted, never offered).
    static func pending(in dir: URL) -> CrashNote? {
        for s in Source.allCases {
            if let n = read(s, in: dir) { return n }
            if FileManager.default.fileExists(atPath: file(s, in: dir).path) { try? FileManager.default.removeItem(at: file(s, in: dir)) }
        }
        return nil
    }

    static func clear(in dir: URL) {
        for s in Source.allCases { try? FileManager.default.removeItem(at: file(s, in: dir)) }
    }
}
