import XCTest

/// Explicit images (owner decision D3a): viewers NEVER classify. The model lives in the Rust core, reachable only through the core's send /
/// upload paths; the app's only sender-side call is the Block pre-check. iOS twin of desktop `explicitBlur.wiring.test.ts` and Android
/// `ExplicitWiringTest`: it reads the app's own sources.
final class ExplicitWiringTests: XCTestCase {
    private var appRoot: URL { URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Cipherline") }

    private func sources() throws -> [(String, String)] {
        let e = FileManager.default.enumerator(at: appRoot, includingPropertiesForKeys: nil)!
        var out: [(String, String)] = []
        for case let f as URL in e where f.pathExtension == "swift" { out.append((f.lastPathComponent, try String(contentsOf: f, encoding: .utf8))) }
        return out
    }

    func testNoRenderPathCanReachTheSenderSideCheck() throws {
        let all = try sources()
        XCTAssertFalse(all.isEmpty)
        // The ONLY caller of the Block pre-check: the composer's send in ThreadView.
        XCTAssertEqual(Set(all.filter { $0.1.contains("explicitBlockedStaged") }.map(\.0)), ["ThreadView.swift"])
        for (name, text) in all {
            for bad in ["explicitClassify", "explicitScore", "classifyImage", "explicitModelLoad"] { XCTAssertFalse(text.contains(bad), "\(name) mentions \(bad)") }
        }
    }

    func testGuardedSurfacesReadTheLabelOnly() throws {
        let all = try sources()
        let thread = try XCTUnwrap(all.first { $0.0 == "ThreadView.swift" }?.1)
        XCTAssertTrue(thread.contains("key: m.id, noun: \"sticker\", onLongPress: onLongPress)"))
        XCTAssertTrue(thread.contains("key: m.id, noun: \"GIF\", onLongPress: onLongPress)"))
        XCTAssertTrue(thread.contains("key: m.id, noun: \"image\", onLongPress: onLongPress)"))
        let explicit = try XCTUnwrap(all.first { $0.0 == "Explicit.swift" }?.1)
        // The row fast path: an unlabelled row never calls into the core.
        XCTAssertTrue(explicit.contains("guard contentJson.contains(\"\\\"explicit\\\"\") else { return .show }"))
        XCTAssertFalse(explicit.contains("explicitBlockedStaged"))
    }

    func testSettingsCardIsInPrivacyAndSafety() throws {
        let settings = try XCTUnwrap(try sources().first { $0.0 == "SettingsScreen.swift" }?.1)
        let start = try XCTUnwrap(settings.range(of: "private struct PrivacyPaneView"))
        let pane = settings[start.lowerBound...]
        let end = try XCTUnwrap(pane.range(of: "LinkWarningCards()"))
        XCTAssertTrue(pane[..<end.lowerBound].contains("ExplicitImagesCard()"))
    }
}
