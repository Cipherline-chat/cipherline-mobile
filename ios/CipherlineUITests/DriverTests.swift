import XCTest
import ObjectiveC

/// DEV driver: a long-lived UI test that executes command batches dropped into a host directory,
/// so a person (or agent) can drive the simulator app interactively over SSH without rebuilding.
///   TEST_RUNNER_CL_DRIVER_DIR   host directory (default /tmp/cl-driver)
/// The driver polls `<dir>/cmd-<n>.json` (n = 1, 2, …; an array of steps), runs it and writes
/// `<dir>/res-<n>.txt`. A step `{"a":"quit"}` ends the session. Actions: launch (env map),
/// tap (l = label substring | id), tapxy (x, y in 0…1), type (l = field label / placeholder, t),
/// typefocus (t: types into the focused element), swipe (d), longpress (l), dump, shot (n), sleep (s), exists (l).
final class DriverTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!
    var dir: String { env["CL_DRIVER_DIR"] ?? "/tmp/cl-driver" }
    var log = ""

    func el(_ l: String) -> XCUIElement {
        let exact = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR identifier == %@", l, l)).firstMatch
        if exact.exists { return exact }
        return app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] %@ OR placeholderValue CONTAINS[c] %@", l, l)).firstMatch
    }

    /// Taps through SpringBoard's coordinate space: our own app has ambient animations, so an
    /// app-targeted tap waits forever for it to go idle.
    func sbTap(_ x: CGFloat, _ y: CGFloat) {
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y)).tap()
    }

    func sbDrag(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double) {
        app.coordinate(withNormalizedOffset: CGVector(dx: x1, dy: y1)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: x2, dy: y2)))
    }

    func run(_ s: [String: Any]) {
        let a = s["a"] as? String ?? ""
        let l = s["l"] as? String ?? ""
        switch a {
        case "launch":
            app = XCUIApplication()
            for (k, v) in (s["env"] as? [String: String]) ?? [:] { app.launchEnvironment[k] = v }
            for x in (s["args"] as? [String]) ?? [] { app.launchArguments.append(x) }
            app.launch()
            // Ambient animations keep the app from ever reporting "idle": stop XCTest waiting on that.
            app.setValue(false, forKey: "idleAnimationWaitEnabled")
        case "tap":
            let e = el(l)
            if e.waitForExistence(timeout: (s["t"] as? Double) ?? 8) { sbTap(e.frame.midX, e.frame.midY); log += "ok tap \(l)\n" } else { log += "MISSING \(l)\n" }
        case "tapxy":
            sbTap((s["x"] as? Double ?? 0.5) * app.frame.width, (s["y"] as? Double ?? 0.5) * app.frame.height)
        case "longpress":
            let e = el(l)
            if e.waitForExistence(timeout: 8) { e.press(forDuration: 1.2); log += "ok long \(l)\n" } else { log += "MISSING \(l)\n" }
        case "type":
            // The first ON-SCREEN field (other tabs keep theirs off to the side), tapped by coordinates
            // (an element tap can fail the whole test on "scroll to visible").
            let screen = app.frame
            let fields = (app.textFields.allElementsBoundByIndex + app.secureTextFields.allElementsBoundByIndex + app.textViews.allElementsBoundByIndex)
                .filter { $0.frame.minX >= 0 && $0.frame.maxX <= screen.maxX + 1 && $0.frame.minY >= 0 && $0.frame.maxY <= screen.maxY + 1 }
            // A field whose label / placeholder matches wins over the static label text above it.
            let named = fields.first { $0.label == l || ($0.placeholderValue ?? "") == l } ?? fields.first { $0.label.localizedCaseInsensitiveContains(l) || ($0.placeholderValue ?? "").localizedCaseInsensitiveContains(l) }
            let e: XCUIElement? = l.isEmpty ? fields.first : named ?? { let x = el(l); return x.waitForExistence(timeout: 8) ? x : nil }()
            if let e {
                sbTap(e.frame.midX, e.frame.midY); Thread.sleep(forTimeInterval: 0.6)
                // typeText without a focused field fails the whole driver session: check first.
                let hasFocus = (e.value(forKey: "hasKeyboardFocus") as? Bool) == true
                if hasFocus || app.keyboards.firstMatch.waitForExistence(timeout: 2) { app.typeText(s["t"] as? String ?? ""); log += "ok type\n" }
                else { log += "NO FOCUS \(l)\n" }
            } else { log += "MISSING \(l)\n" }
        case "typefocus", "typeslow":
            // Into whatever has keyboard focus (a hardware keyboard means no on-screen one); "typeslow"
            // types one character at a time, ~human pace (bursts drop characters in secure fields).
            let f = app.descendants(matching: .any).matching(NSPredicate(format: "hasKeyboardFocus == true")).firstMatch
            if f.waitForExistence(timeout: 3) {
                let t = s["t"] as? String ?? ""
                // app.typeText never re-taps the field (an element's typeText may, and a secure field clears on re-focus).
                if a == "typeslow" { for c in t { app.typeText(String(c)); Thread.sleep(forTimeInterval: 0.09) } } else { app.typeText(t) }
                log += "ok typed\n"
            } else { log += "NO KEYBOARD\n" }
        case "swipe":
            switch s["d"] as? String ?? "up" {
            case "up": sbDrag(0.5, 0.75, 0.5, 0.3); case "down": sbDrag(0.5, 0.3, 0.5, 0.75)
            case "left": sbDrag(0.85, 0.5, 0.15, 0.5); default: sbDrag(0.1, 0.5, 0.85, 0.5)
            }
        case "dragslow":
            app.coordinate(withNormalizedOffset: CGVector(dx: s["x1"] as? Double ?? 0.5, dy: s["y1"] as? Double ?? 0.5)).press(forDuration: 0.3, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: s["x2"] as? Double ?? 0.5, dy: s["y2"] as? Double ?? 0.5)), withVelocity: .slow, thenHoldForDuration: 0.2)
        case "dragv":
            // A human-like swipe: touch down, hold `p` s, move at `v` pt/s, lift at once.
            let from = app.coordinate(withNormalizedOffset: CGVector(dx: s["x1"] as? Double ?? 0.5, dy: s["y1"] as? Double ?? 0.5))
            let to = app.coordinate(withNormalizedOffset: CGVector(dx: s["x2"] as? Double ?? 0.5, dy: s["y2"] as? Double ?? 0.5))
            from.press(forDuration: s["p"] as? Double ?? 0.02, thenDragTo: to, withVelocity: XCUIGestureVelocity(CGFloat(s["v"] as? Double ?? 900)), thenHoldForDuration: 0)
        case "path":
            // ios-chrome-2: one finger along any path — `pts` = [[x, y, t], …] (x, y in 0…1 of the app frame, t seconds from touch-down),
            // lifted at the last point. Reversed, wiggly and stop-then-go drags, which the straight-line XCUICoordinate API cannot make.
            log += synthPath((s["pts"] as? [[Double]]) ?? []) ? "ok path\n" : "PATH FAILED\n"
        case "sbtap":
            // A tap on SpringBoard (a notification banner while the app is in the background).
            let sb = XCUIApplication(bundleIdentifier: "com.apple.springboard")
            sb.coordinate(withNormalizedOffset: CGVector(dx: s["x"] as? Double ?? 0.5, dy: s["y"] as? Double ?? 0.1)).tap()
        case "home":
            XCUIDevice.shared.press(.home)
        case "activate":
            app.activate()
        case "orient":
            switch s["o"] as? String { case "land", "landL": XCUIDevice.shared.orientation = .landscapeLeft; case "landR": XCUIDevice.shared.orientation = .landscapeRight; default: XCUIDevice.shared.orientation = .portrait }
        case "pinch":
            let e = l.isEmpty ? app.windows.firstMatch : el(l)
            e.pinch(withScale: CGFloat(s["k"] as? Double ?? 2.5), velocity: CGFloat(s["v"] as? Double ?? 1.5))
        case "drag":
            sbDrag(s["x1"] as? Double ?? 0.5, s["y1"] as? Double ?? 0.5, s["x2"] as? Double ?? 0.5, s["y2"] as? Double ?? 0.5)
        case "back":
            sbDrag(0.02, 0.5, 0.9, 0.5)
        case "dump":
            try? app.debugDescription.write(toFile: "\(dir)/dump-\(s["n"] as? String ?? "x").txt", atomically: true, encoding: .utf8)
        case "shot":
            let n = s["n"] as? String ?? "shot"
            try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(n).png"))
        case "alert":
            let sb = XCUIApplication(bundleIdentifier: "com.apple.springboard")
            sb.setValue(false, forKey: "idleAnimationWaitEnabled")
            // ios-verify-fixes #7: the iOS 27 microphone prompt exposes its button twice; a bare `buttons[l]` then fails the tap
            // ("Multiple matching elements"), which ends the test and with it the app (seen as "the mic prompt sent the app home").
            let b = sb.alerts.buttons[l].firstMatch
            if b.waitForExistence(timeout: 5) { b.tap(); log += "ok alert \(l)\n" } else { log += "NO ALERT\n" }
        case "methods":
            var out = ""
            for cn in ["XCUIApplication", "XCUIApplicationProcess", "XCUIApplicationImpl", "XCUIElement", "XCTestConfiguration", "XCUIDevice"] {
                guard let c = NSClassFromString(cn) else { out += "no \(cn)\n"; continue }
                var n: UInt32 = 0
                if let ms = class_copyMethodList(c, &n) { for i in 0..<Int(n) { let nm = NSStringFromSelector(method_getName(ms[i])); if nm.lowercased().contains("quiesc") || nm.lowercased().contains("idle") { out += "\(cn) \(nm)\n" } }; free(ms) }
            }
            try? out.write(toFile: "\(dir)/dump-methods.txt", atomically: true, encoding: .utf8)
        case "darwin":
            // ios-call-2: post a Darwin notification on this simulator (e.g. LiveKit's "iOS_BroadcastStarted" / "iOS_BroadcastStopped"),
            // standing in for the broadcast extension, which the simulator cannot run.
            CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(l as CFString), nil, nil, true)
            log += "posted \(l)\n"
        case "sleep":
            Thread.sleep(forTimeInterval: s["s"] as? Double ?? 1)
        case "exists":
            log += "\(el(l).waitForExistence(timeout: (s["t"] as? Double) ?? 3) ? "YES" : "NO") \(l)\n"
        case "audit":
            // ios-accessibility: Xcode's accessibility audit of what is on screen; every issue is written to audit-<n>.txt
            // (and ignored, so the driver keeps running). Types: all.
            var out = ""
            if #available(iOS 17.0, *) { do {
                try app.performAccessibilityAudit(for: .all) { issue in
                    let e = issue.element
                    out += "[\(issue.auditType.rawValue)] \(issue.compactDescription) | label=\(e?.label ?? "-") id=\(e?.identifier ?? "-") type=\(e?.elementType.rawValue ?? 0) frame=\(e.map { "\($0.frame)" } ?? "-")\n"
                    return true
                }
            } catch { out += "AUDIT ERROR \(error)\n" } }
            try? (out.isEmpty ? "no issues\n" : out).write(toFile: "\(dir)/audit-\(s["n"] as? String ?? "x").txt", atomically: true, encoding: .utf8)
            log += "audit \(out.split(separator: "\n").count) issues\n"
        default: log += "unknown \(a)\n"
        }
    }

    /// XCTest's own event synthesis (XCPointerEventPath / XCSynthesizedEventRecord, what XCUICoordinate uses underneath), reached through the
    /// runtime because the classes are not public API. DEV harness only.
    func synthPath(_ pts: [[Double]]) -> Bool {
        guard pts.count >= 2, pts.allSatisfy({ $0.count == 3 }),
              let pathC = NSClassFromString("XCPointerEventPath"), let recC = NSClassFromString("XCSynthesizedEventRecord") else { log += "no classes\n"; return false }
        let w = app.frame.width, h = app.frame.height
        func pt(_ p: [Double]) -> CGPoint { CGPoint(x: CGFloat(p[0]) * w, y: CGFloat(p[1]) * h) }
        func imp(_ c: AnyClass, _ s: String) -> IMP? { class_getInstanceMethod(c, NSSelectorFromString(s)).map(method_getImplementation) }
        typealias InitPt = @convention(c) (AnyObject, Selector, CGPoint, Double) -> AnyObject
        typealias MovePt = @convention(c) (AnyObject, Selector, CGPoint, Double) -> Void
        typealias Lift = @convention(c) (AnyObject, Selector, Double) -> Void
        typealias InitRec = @convention(c) (AnyObject, Selector, NSString, Int) -> AnyObject
        typealias AddPath = @convention(c) (AnyObject, Selector, AnyObject) -> Void
        typealias Synth = @convention(c) (AnyObject, Selector, UnsafeMutablePointer<NSError?>?) -> Bool
        guard let i1 = imp(pathC, "initForTouchAtPoint:offset:"), let i2 = imp(pathC, "moveToPoint:atOffset:"), let i3 = imp(pathC, "liftUpAtOffset:"),
              let i4 = imp(recC, "initWithName:interfaceOrientation:"), let i5 = imp(recC, "addPointerEventPath:"), let i6 = imp(recC, "synthesizeWithError:"),
              let allocP = (pathC as AnyObject).perform(NSSelectorFromString("alloc"))?.takeUnretainedValue(),
              let allocR = (recC as AnyObject).perform(NSSelectorFromString("alloc"))?.takeUnretainedValue() else { log += "no selectors\n"; return false }
        let path = unsafeBitCast(i1, to: InitPt.self)(allocP, NSSelectorFromString("initForTouchAtPoint:offset:"), pt(pts[0]), pts[0][2])
        for p in pts.dropFirst() { unsafeBitCast(i2, to: MovePt.self)(path, NSSelectorFromString("moveToPoint:atOffset:"), pt(p), p[2]) }
        unsafeBitCast(i3, to: Lift.self)(path, NSSelectorFromString("liftUpAtOffset:"), pts.last![2] + 0.01)
        let rec = unsafeBitCast(i4, to: InitRec.self)(allocR, NSSelectorFromString("initWithName:interfaceOrientation:"), "cl-path" as NSString, UIInterfaceOrientation.portrait.rawValue)
        unsafeBitCast(i5, to: AddPath.self)(rec, NSSelectorFromString("addPointerEventPath:"), path)
        var err: NSError?
        let ok = unsafeBitCast(i6, to: Synth.self)(rec, NSSelectorFromString("synthesizeWithError:"), &err)
        if let err { log += "path error \(err.localizedDescription)\n" }
        return ok
    }

    func testDriver() throws {
        continueAfterFailure = true
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        var n = 1
        let deadline = Date().addingTimeInterval(Double(env["CL_DRIVER_SECONDS"] ?? "7200") ?? 7200)
        while Date() < deadline {
            let f = "\(dir)/cmd-\(n).json"
            guard let d = FileManager.default.contents(atPath: f), let steps = (try? JSONSerialization.jsonObject(with: d)) as? [[String: Any]] else { Thread.sleep(forTimeInterval: 0.5); continue }
            log = ""
            var quit = false
            for s in steps { if s["a"] as? String == "quit" { quit = true; break }; run(s) }
            try? (log + "done\n").write(toFile: "\(dir)/res-\(n).txt", atomically: true, encoding: .utf8)
            if quit { return }
            n += 1
        }
    }
}
