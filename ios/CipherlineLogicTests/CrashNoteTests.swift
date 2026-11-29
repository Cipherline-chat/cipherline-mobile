import XCTest

/// ios-crash-capture: MXCrashDiagnostic.jsonRepresentation() → the note the core turns into a report, and the on-disk note store.
final class CrashNoteTests: XCTestCase {
    /// Shaped like Apple's `jsonRepresentation()` of an MXCrashDiagnostic (a 0xdead10cc kill; the stack is outermost-first).
    private let fixture = """
    {"version":"1.0.0",
     "diagnosticMetaData":{"appBuildVersion":"412","appVersion":"0.2.0","bundleIdentifier":"chat.cipherline.app","deviceType":"iPhone15,2",
       "exceptionCode":0,"exceptionType":10,"osVersion":"iPhone OS 18.1 (22B83)","platformArchitecture":"arm64e","regionFormat":"US","signal":9,
       "terminationReason":"Namespace RUNNINGBOARD, Code 0xdead10cc",
       "virtualMemoryRegionInfo":"0 is not in any region.  Bytes before following region: 4294967296\\n      REGION TYPE   START - END"},
     "callStackTree":{"callStackPerThread":true,"callStacks":[
       {"threadAttributed":false,"callStackRootFrames":[{"binaryName":"dyld","offsetIntoBinaryTextSegment":1,"address":10,"sampleCount":1}]},
       {"threadAttributed":true,"callStackRootFrames":[
         {"binaryName":"libsystem_pthread.dylib","offsetIntoBinaryTextSegment":6104,"address":100,"sampleCount":1,"subFrames":[
           {"binaryName":"Cipherline","offsetIntoBinaryTextSegment":4096,"address":200,"sampleCount":1,"subFrames":[
             {"binaryName":"libsqlite3.dylib","offsetIntoBinaryTextSegment":255,"address":300,"sampleCount":1}]}]}]}]}}
    """.data(using: .utf8)!
    private let at = Date(timeIntervalSince1970: 1_700_000_000)

    func testAWatchdogStyleKeepsItsTerminationCodeInTheNameAndMessage() throws {
        let n = try XCTUnwrap(CrashDiagnosticMapper.note(fromMetricKitJSON: fixture, occurredAt: at))
        XCTAssertEqual(n.errorName, "EXC_CRASH/SIGKILL 0xdead10cc")
        XCTAssertTrue(n.message.hasPrefix("Namespace RUNNINGBOARD, Code 0xdead10cc | app 0.2.0 (412) | vm: 0 is not in any region."), n.message)
        XCTAssertFalse(n.message.contains("\n"))
        XCTAssertEqual(n.occurredAt, "2023-11-14T22:13:20.000Z")
    }

    func testTheAttributedThreadIsFlattenedInnermostFirstAsCodeShapedFrames() throws {
        let n = try XCTUnwrap(CrashDiagnosticMapper.note(fromMetricKitJSON: fixture, occurredAt: at))
        XCTAssertEqual(n.stack, ["0xff(libsqlite3.dylib)", "0x1000(Cipherline)", "0x17d8(libsystem_pthread.dylib)"])
        // the core's scrubber keeps exactly this shape (core diagnostics.rs `is_code_frame`)
        let rule = try NSRegularExpression(pattern: #"^[A-Za-z0-9_.$<>-]{1,160}\([A-Za-z0-9_.$-]{1,80}(?::[0-9]{1,6})?\)$"#)
        for f in n.stack { XCTAssertNotNil(rule.firstMatch(in: f, range: NSRange(f.startIndex..., in: f)), f) }
    }

    func testAnOrdinarySignalCrashIsNamedByExceptionAndSignal() throws {
        let j = #"{"diagnosticMetaData":{"exceptionType":1,"signal":11,"exceptionCode":1,"terminationReason":"Namespace SIGNAL, Code 11"}}"#.data(using: .utf8)!
        let n = try XCTUnwrap(CrashDiagnosticMapper.note(fromMetricKitJSON: j, occurredAt: at))
        XCTAssertEqual(n.errorName, "EXC_BAD_ACCESS/SIGSEGV")
        XCTAssertEqual(n.message, "Namespace SIGNAL, Code 11 | code 0x1")
        XCTAssertEqual(n.stack, [])
    }

    func testMissingFieldsStillGiveANoteAndNonJSONGivesNone() throws {
        let n = try XCTUnwrap(CrashDiagnosticMapper.note(fromMetricKitJSON: Data("{}".utf8), occurredAt: at))
        XCTAssertEqual(n.errorName, "ios_crash")
        XCTAssertNil(CrashDiagnosticMapper.note(fromMetricKitJSON: Data("not json".utf8), occurredAt: at))
    }

    func testStackAndMessageAreBounded() throws {
        var frame = #"{"binaryName":"Cipherline","offsetIntoBinaryTextSegment":1,"sampleCount":1}"#
        for i in 0..<40 { frame = #"{"binaryName":"B\#(i) x/y","offsetIntoBinaryTextSegment":\#(i),"sampleCount":1,"subFrames":[\#(frame)]}"# }
        let j = """
        {"diagnosticMetaData":{"terminationReason":"\(String(repeating: "r", count: 600))","virtualMemoryRegionInfo":"\(String(repeating: "v", count: 600))"},
         "callStackTree":{"callStacks":[{"threadAttributed":true,"callStackRootFrames":[\(frame)]}]}}
        """.data(using: .utf8)!
        let n = try XCTUnwrap(CrashDiagnosticMapper.note(fromMetricKitJSON: j, occurredAt: at))
        XCTAssertEqual(n.stack.count, 12)
        XCTAssertLessThanOrEqual(n.message.count, 300)
        XCTAssertEqual(n.stack.first, "0x1(Cipherline)", "innermost first")
        XCTAssertEqual(n.stack.last, "0xa(B10_x_y)", "binary names are sanitised: no space or slash survives")
        XCTAssertFalse(n.stack.contains { $0.contains(" ") || $0.contains("/") })
    }

    func testAnObjectiveCExceptionLineBecomesASymbolAndBinary() {
        XCTAssertEqual(CrashDiagnosticMapper.frame(fromSymbolLine: "3   CoreFoundation                      0x00000001804b3a2c __exceptionPreprocess + 164"), "__exceptionPreprocess(CoreFoundation)")
        XCTAssertEqual(CrashDiagnosticMapper.frame(fromSymbolLine: "5   Cipherline                          0x0000000102a1c3d8 -[ChatVC reload:] + 88"), "-_ChatVC_reload__(Cipherline)")
        XCTAssertEqual(CrashDiagnosticMapper.frame(fromSymbolLine: "garbage"), "unknown(unknown)")
    }

    // MARK: the store

    private func tmp() -> URL {
        let d = FileManager.default.temporaryDirectory.appendingPathComponent("crash-note-\(UUID().uuidString)")
        addTeardownBlock { try? FileManager.default.removeItem(at: d) }
        return d
    }
    private func note(_ name: String) -> CrashNote { CrashNote(errorName: name, message: "m", stack: ["a.B.c(F.swift:1)"], occurredAt: "2026-11-25T10:00:00.000Z") }

    func testTheAndroidNoteShapeRoundTrips() throws {
        let json = #"{"error_name":"IllegalStateException","message":"boom","stack":["a.B.c(F.kt:1)"],"occurred_at":"2026-11-25T10:00:00.000Z"}"#
        let n = try JSONDecoder().decode(CrashNote.self, from: Data(json.utf8))
        XCTAssertEqual(n.errorName, "IllegalStateException")
        let back = try JSONSerialization.jsonObject(with: JSONEncoder().encode(n)) as? [String: Any]
        XCTAssertEqual(Set(back?.keys.map { $0 } ?? []), ["error_name", "message", "stack", "occurred_at"])
    }

    func testPendingPrefersTheRichestWriterAndClearRemovesAll() {
        let d = tmp()
        XCTAssertNil(CrashNoteStore.pending(in: d))
        CrashNoteStore.write(note("native"), .native, in: d)
        XCTAssertEqual(CrashNoteStore.pending(in: d)?.errorName, "native")
        CrashNoteStore.write(note("inproc"), .inproc, in: d)
        CrashNoteStore.write(note("rust"), .rust, in: d)
        XCTAssertEqual(CrashNoteStore.pending(in: d)?.errorName, "rust")
        CrashNoteStore.clear(in: d)
        XCTAssertNil(CrashNoteStore.pending(in: d))
    }

    func testAMetricKitDiagnosticIsFoldedIntoTheInProcessNoteNotAskedTwice() throws {
        let d = tmp()
        CrashNoteStore.write(note("NSException:NSInvalidArgumentException"), .inproc, in: d)
        CrashNoteStore.addNative(note("EXC_CRASH/SIGABRT"), in: d)
        XCTAssertNil(CrashNoteStore.read(.native, in: d), "no second prompt for the same crash")
        let p = try XCTUnwrap(CrashNoteStore.pending(in: d))
        XCTAssertEqual(p.errorName, "NSException:NSInvalidArgumentException")
        XCTAssertEqual(p.message, "m | MetricKit: EXC_CRASH/SIGABRT")
        // with nothing in-process on disk the diagnostic is the note
        let e = tmp()
        CrashNoteStore.addNative(note("EXC_BAD_ACCESS/SIGSEGV"), in: e)
        XCTAssertEqual(CrashNoteStore.pending(in: e)?.errorName, "EXC_BAD_ACCESS/SIGSEGV")
    }

    func testACorruptNoteIsDeletedNeverOffered() throws {
        let d = tmp()
        try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        try Data("{nope".utf8).write(to: CrashNoteStore.file(.inproc, in: d))
        XCTAssertNil(CrashNoteStore.pending(in: d))
        XCTAssertFalse(FileManager.default.fileExists(atPath: CrashNoteStore.file(.inproc, in: d).path))
    }
}
