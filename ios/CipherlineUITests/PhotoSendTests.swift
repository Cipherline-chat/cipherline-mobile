import XCTest

/// photo-orient: send photos from the system photo library (PHPicker) through the real composer, on the simulator, against the dev stack.
/// The driver script has put a HEIC (GPS, EXIF 6) and a JPEG (GPS, EXIF 6/8) into the simulator's library (`simctl addmedia`) and a peer that will
/// decrypt what arrives. Inputs as ThreadFlowTests: CL_EMAIL, CL_PASSWORD, CL_CODE_FILE, CL_SHOTS, CL_PEER_NAME; CL_PICK = how many library items to send.
final class PhotoSendTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUp() { continueAfterFailure = false; app = XCUIApplication(); app.launch() }

    func shot(_ name: String) { try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(env["CL_SHOTS"] ?? "/tmp")/\(name).png")) }
    func waitFor(_ e: XCUIElement, _ t: TimeInterval = 30) { XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(e)") }

    func testSendLibraryPhotos() throws {
        let signIn = app.buttons.matching(NSPredicate(format: "label == 'Sign in'")).element(boundBy: 0)
        if signIn.waitForExistence(timeout: 8) {
            let email = app.textFields.element(boundBy: 0); email.tap(); email.typeText(env["CL_EMAIL"] ?? "")
            // typeText into the secure field is dropped on this runtime: reveal the password first, then it is an ordinary text field.
            app.buttons["Show"].firstMatch.tap(); usleep(500_000)
            let pw = app.textFields["Password"].firstMatch
            pw.tap(); usleep(500_000); pw.typeText(env["CL_PASSWORD"] ?? "")
            shot("p0-signin")
            signIn.tap(); sleep(6); shot("p0c-after-signin")
            waitFor(app.buttons.matching(NSPredicate(format: "label == 'Verify'")).element(boundBy: 0), 40)
            shot("p0b-2fa")
            var code = ""
            for _ in 0..<60 {
                code = (try? String(contentsOfFile: env["CL_CODE_FILE"] ?? "/tmp/cl-code", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if code.count == 6 { break }
                sleep(1)
            }
            XCTAssertEqual(code.count, 6, "no 2FA code arrived")
            let field = app.textFields.element(boundBy: 0); field.tap(); field.typeText(code)
            // Six digits submit by themselves; a Verify button, if one is still there, is tapped.
            sleep(2)
            let verify = app.buttons.matching(NSPredicate(format: "label == 'Verify'")).element(boundBy: 0)
            if verify.exists && verify.isHittable && verify.isEnabled { verify.tap() }
        }
        addUIInterruptionMonitor(withDescription: "system alerts") { a in
            for b in ["Don’t Allow", "Don't Allow", "Allow", "OK"] where a.buttons[b].exists { a.buttons[b].tap(); return true }
            return false
        }
        sleep(10)
        app.tap()   // lets the interruption monitor see a notification-permission alert
        let rec = app.buttons["Use recommended"].firstMatch
        if rec.waitForExistence(timeout: 15) { rec.tap(); sleep(2) }
        let notNow = app.buttons["Not now"].firstMatch
        if notNow.waitForExistence(timeout: 20) { notNow.tap(); sleep(2) }
        // The restore sheet appears a while after sign-in and its text is not exposed as a static text: wait, then tap "Not now" by position (blank list area if it is not there).
        sleep(25)
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.27, dy: 0.84)).tap(); sleep(2)
        app.tap()
        let sb = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        if sb.alerts.firstMatch.waitForExistence(timeout: 5) { sb.alerts.firstMatch.buttons.element(boundBy: 0).tap(); sleep(1) }   // notifications: Don't Allow
        let looks = app.buttons["Looks right"].firstMatch
        if looks.waitForExistence(timeout: 5) { looks.tap(); sleep(1) }
        shot("p0d-home")
        let row = app.staticTexts[env["CL_PEER_NAME"] ?? "mediapeer"].firstMatch
        waitFor(row, 60); row.tap()
        let attachBtn = app.buttons["Formatting and attachments"].firstMatch
        if !attachBtn.waitForExistence(timeout: 12) { row.tap() }   // a second tap if the first one only dismissed something
        waitFor(attachBtn, 20)
        shot("p1-thread")
        for _ in 0..<3 {
            attachBtn.tap()
            if app.buttons["Photo or video"].firstMatch.waitForExistence(timeout: 4) { break }
        }
        shot("p2-attach-panel")
        app.buttons["Photo or video"].firstMatch.tap()
        sleep(3)
        shot("p3-picker")
        // PHPicker runs out of process; its cells are images inside a scroll view.
        let n = Int(env["CL_PICK"] ?? "2") ?? 2
        // The picker's grid is out of process: tap the first cells by position (3 columns, first row just under the "Private Access" banner).
        for i in 0..<min(n, 3) { app.coordinate(withNormalizedOffset: CGVector(dx: 0.17 + 0.33 * Double(i), dy: 0.42)).tap(); usleep(600_000) }
        shot("p4-picked")
        let add = app.buttons["Add"].firstMatch.exists ? app.buttons["Add"].firstMatch : app.buttons["Done"].firstMatch
        add.tap()
        sleep(5)
        shot("p5-staged")
        app.buttons["Send"].firstMatch.tap()
        sleep(12)
        shot("p6-sent")
    }
}
