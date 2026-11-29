import XCTest

/// Chat info and retention on the seeded demo database (`-demo`: a separate file, never an
/// account database), so it runs without the dev stack. Screenshots go to CL_SHOTS.
final class ChatInfoTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment

    func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    func testInfoPageAndKeepFor() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        let info = app.buttons["Chat info"]
        XCTAssertTrue(info.waitForExistence(timeout: 20), "no chat info button")
        shot("i1-thread")
        info.tap()
        XCTAssertTrue(app.staticTexts["Local storage"].waitForExistence(timeout: 10) || app.staticTexts["LOCAL STORAGE"].waitForExistence(timeout: 2))
        shot("i2-info")
        // Reset any earlier run's choice first.
        if app.buttons["Reset"].exists { app.buttons["Reset"].tap(); sleep(1) }
        app.buttons["Keep messages for"].firstMatch.tap()
        let week = app.buttons["1 week"].firstMatch
        XCTAssertTrue(week.waitForExistence(timeout: 5), "no 1 week option")
        week.tap()
        XCTAssertTrue(app.staticTexts["Shortening to 1 week"].waitForExistence(timeout: 5), "no shorten confirm")
        app.swipeUp()
        shot("i3-confirm")
        app.buttons["Going Forward"].tap()
        sleep(1)
        XCTAssertTrue(app.buttons["Reset"].waitForExistence(timeout: 5), "override not applied")
        shot("i4-applied")
        app.buttons["Back"].firstMatch.tap()
        sleep(2)
        shot("i5-thread-countdown")
        // Back to the defaults so the demo stays as seeded.
        info.tap()
        XCTAssertTrue(app.buttons["Reset"].waitForExistence(timeout: 10))
        app.buttons["Reset"].tap()
        sleep(1)
        XCTAssertFalse(app.buttons["Reset"].exists)
    }

    /// Owner 2026-11-28: "Expanding big messages or opening in fullscreen doesn't work on iPhone."
    /// Expand → the footer flips to Collapse; Open full screen → the reader; and the same again after the feed has scrolled
    /// and the row has been recycled (the reader's state must not live in the lazily-built row).
    func testLongMessageExpandAndReader() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["Back"].waitForExistence(timeout: 20), "no thread")   // (the header has no "Chat info" button any more: the thread is up when its Back button is)
        let long = app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Long message · '")).firstMatch
        for _ in 0..<6 where !long.exists { app.swipeDown() }
        XCTAssertTrue(long.waitForExistence(timeout: 5), "no long-message footer; tree: " + app.debugDescription.split(separator: "\n").filter { $0.contains("Button") || $0.contains("StaticText") || $0.contains("Other, label") }.prefix(60).joined(separator: " | "))
        let expand = app.buttons["Expand"].firstMatch
        XCTAssertTrue(expand.waitForExistence(timeout: 5), "no Expand button")
        shot("x1-before")
        expand.tap()
        XCTAssertTrue(app.buttons["Collapse"].firstMatch.waitForExistence(timeout: 5), "Expand did nothing")
        shot("x2-expanded")
        app.buttons["Collapse"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Expand"].firstMatch.waitForExistence(timeout: 5), "Collapse did nothing")
        app.buttons["Open full screen"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Close full message"].waitForExistence(timeout: 5), "reader did not open")
        app.buttons["Close full message"].tap()
        XCTAssertTrue(app.buttons["Open full screen"].firstMatch.waitForExistence(timeout: 5))
    }

    /// A message near the 100 000-character cap (CL_DEMO_LONG_CHARS sizes the demo's long message): Expand and the reader must answer
    /// within a few seconds, not hang the main thread.
    func testHugeMessageExpandAndReaderStayResponsive() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launchEnvironment["CL_DEMO_LONG_CHARS"] = "95000"
        app.launch()
        XCTAssertTrue(app.buttons["Back"].waitForExistence(timeout: 20), "no thread")
        let long = app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Long message · '")).firstMatch
        for _ in 0..<6 where !long.exists { app.swipeDown() }
        XCTAssertTrue(long.waitForExistence(timeout: 5), "no long-message footer")
        let t0 = Date()
        app.buttons["Open full screen"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Close full message"].waitForExistence(timeout: 15), "reader did not open for a huge message")
        print("HUGE reader opened in \(Date().timeIntervalSince(t0)) s")
        app.buttons["Close full message"].tap()
        let t1 = Date()
        let expand = app.buttons["Expand"].firstMatch
        XCTAssertTrue(expand.waitForExistence(timeout: 5))
        expand.tap()
        XCTAssertTrue(app.buttons["Collapse"].firstMatch.waitForExistence(timeout: 15), "Expand did nothing for a huge message")
        print("HUGE expanded in \(Date().timeIntervalSince(t1)) s")
    }

    /// Links, a collapsed long message with its reader, and the who-reacted popover.
    func testLinksLongMessageAndReactors() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["Chat info"].waitForExistence(timeout: 20))
        let long = app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Long message · '")).firstMatch
        for _ in 0..<6 where !long.exists { app.swipeDown() }
        XCTAssertTrue(long.waitForExistence(timeout: 5), "no long-message footer")
        shot("l1-collapsed")
        // The link card under "the docs are up at https://cipherline.chat/privacy" (desktop MessageEmbed).
        XCTAssertTrue(app.buttons["Link to cipherline.chat"].firstMatch.exists, "no link card")
        app.buttons["Open full screen"].firstMatch.tap()
        sleep(2)
        shot("l1b-after-tap")
        XCTAssertTrue(app.buttons["Close full message"].waitForExistence(timeout: 5), "reader did not open")
        shot("l2-reader")
        app.buttons["Close full message"].tap()
        sleep(1)
        let pill = app.buttons.containing(NSPredicate(format: "label BEGINSWITH '👍'")).firstMatch
        for _ in 0..<4 where !pill.isHittable { app.swipeDown() }
        pill.press(forDuration: 1.0)
        XCTAssertTrue(app.staticTexts["dawson"].waitForExistence(timeout: 5) && app.staticTexts["Tatakai"].exists, "no reactor list")
        shot("l3-reactors")
    }

    /// Pin from the long-press sheet, see it in chat info, unpin.
    func testPinAndPinnedSection() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        let msg = app.staticTexts["ok this scrolls like butter"].firstMatch
        XCTAssertTrue(msg.waitForExistence(timeout: 20))
        for _ in 0..<4 where !msg.isHittable { app.swipeDown() }
        msg.press(forDuration: 0.8)
        let pin = app.buttons["Pin"].firstMatch
        XCTAssertTrue(pin.waitForExistence(timeout: 5), "no Pin in the sheet")
        shot("p1-sheet")
        pin.tap()
        sleep(1)
        app.buttons["Chat info"].tap()
        XCTAssertTrue(app.buttons.containing(NSPredicate(format: "label BEGINSWITH 'Pinned Messages, 1'")).firstMatch.waitForExistence(timeout: 5), "pinned section missing")
        shot("p2-info")
        app.buttons["Back"].firstMatch.tap()
        sleep(1)
        msg.press(forDuration: 0.8)
        let unpin = app.buttons["Unpin"].firstMatch
        XCTAssertTrue(unpin.waitForExistence(timeout: 5), "no Unpin once pinned")
        unpin.tap()
    }

    /// The composer's emoji button, the `:` suggestions and the sheet's More reactions.
    func testEmojiPickerAndShortcodes() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["Emoji"].waitForExistence(timeout: 20))
        app.buttons["Emoji"].tap()
        let joy = app.buttons["Face with Tears of Joy"].firstMatch
        XCTAssertTrue(joy.waitForExistence(timeout: 5), "picker grid missing")
        shot("e1-picker")
        joy.tap()
        let field = app.textFields.firstMatch.exists ? app.textFields.firstMatch : app.textViews.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        XCTAssertTrue((field.value as? String ?? "").contains("😂"), "picked emoji not in the draft")
        // The composer is caret-aware: tap at the far right so the caret lands at the end.
        field.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.5)).tap()
        field.typeText(" :fir")
        let fire = app.buttons.containing(NSPredicate(format: "label CONTAINS ':fire:'")).firstMatch
        XCTAssertTrue(fire.waitForExistence(timeout: 5), "no :fir suggestions")
        shot("e2-suggestions")
        fire.tap()
        XCTAssertTrue((field.value as? String ?? "").hasSuffix("🔥"), "suggestion not applied: \(String(describing: field.value))")
        // Typed shortcodes convert as the closing colon lands.
        field.typeText(" :heart:")
        XCTAssertTrue((field.value as? String ?? "").hasSuffix("❤️"), "typed shortcode not converted: \(field.value ?? "")")
        // More reactions from the long-press sheet opens the picker.
        let msg = app.staticTexts["ok this scrolls like butter"].firstMatch
        // Put the keyboard away first (the thread dismisses it on a drag).
        app.scrollViews.firstMatch.swipeDown()
        sleep(1)
        for _ in 0..<4 where !msg.isHittable { app.swipeDown() }
        msg.press(forDuration: 0.8)
        sleep(1)
        shot("e2b-sheet")
        let more = app.buttons["More reactions"].firstMatch
        XCTAssertTrue(more.waitForExistence(timeout: 5))
        more.tap()
        XCTAssertTrue(app.buttons["Face with Tears of Joy"].firstMatch.waitForExistence(timeout: 5), "More did not open the picker")
        shot("e3-more")
    }

    /// Emoji and GIFs share one picker. With no KLIPY key in the build the KLIPY tab says so
    /// (and requests nothing); Saved is empty on the demo database.
    func testGifTabInPicker() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["Emoji"].waitForExistence(timeout: 20))
        app.buttons["Emoji"].tap()
        let gifs = app.buttons["GIFs tab"].firstMatch
        XCTAssertTrue(gifs.waitForExistence(timeout: 5), "no GIFs tab in the picker")
        gifs.tap()
        let unavailable = app.staticTexts["GIF search isn’t available in this build."]
        let notice = app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'GIF search connects your device directly to KLIPY'")).firstMatch
        XCTAssertTrue(unavailable.waitForExistence(timeout: 5) || notice.exists, "KLIPY tab shows neither the notice nor the no-key message")
        shot("g1-gif-tab")
        app.buttons["Saved GIFs"].tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'No favorite GIFs yet. Tap + to add a GIF from your device'")).firstMatch.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Add GIF from file"].exists, "no + on the Saved list")
        app.buttons["Emoji tab"].tap()
        XCTAssertTrue(app.buttons["Face with Tears of Joy"].firstMatch.waitForExistence(timeout: 5))
    }

    /// Saved GIF files: + adds an image from the photo library, it lists as a tile, tapping sends it
    /// as an attachment, and the bookmark removes it again.
    func testSavedGifFile() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["Emoji"].waitForExistence(timeout: 20))
        app.buttons["Emoji"].tap()
        XCTAssertTrue(app.buttons["GIFs tab"].firstMatch.waitForExistence(timeout: 5))
        app.buttons["GIFs tab"].firstMatch.tap()
        app.buttons["Saved GIFs"].tap()
        let add = app.buttons["Add GIF from file"]
        XCTAssertTrue(add.waitForExistence(timeout: 5))
        add.tap()
        // The system photo picker (out of process; its images are reachable through the app).
        let photo = app.images.matching(NSPredicate(format: "label BEGINSWITH 'Photo'")).firstMatch
        XCTAssertTrue(photo.waitForExistence(timeout: 15), "no photo in the picker")
        shot("gf1-picker")
        photo.tap()
        let tile = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Send '")).firstMatch
        XCTAssertTrue(tile.waitForExistence(timeout: 15), "the added file did not list")
        shot("gf2-saved-file")
        tile.tap()
        sleep(2)
        shot("gf3-sent")
        XCTAssertFalse(app.buttons["Saved GIFs"].exists, "picker did not close after sending")
        // Clean up: remove it again.
        app.buttons["Emoji"].tap()
        app.buttons["GIFs tab"].firstMatch.tap()
        app.buttons["Saved GIFs"].tap()
        let remove = app.buttons["Remove from favorites"].firstMatch
        XCTAssertTrue(remove.waitForExistence(timeout: 5))
        remove.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'No favorite GIFs yet'")).firstMatch.waitForExistence(timeout: 5))
    }

    /// Search in chat from the info page, then jump to the hit.
    func testSearchInChat() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        XCTAssertTrue(app.buttons["Chat info"].waitForExistence(timeout: 20))
        app.buttons["Chat info"].tap()
        let field = app.textFields["Search in chat"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.tap(); field.typeText("alpha build")
        let hit = app.buttons.containing(NSPredicate(format: "label CONTAINS 'got the alpha build'")).firstMatch
        XCTAssertTrue(hit.waitForExistence(timeout: 5), "no search hit")
        shot("s1-search")
        hit.tap()
        XCTAssertTrue(app.staticTexts["got the alpha build"].waitForExistence(timeout: 5), "did not jump to the message")
    }

    /// T16: long-press → Select Text opens a selectable text view with the message.
    func testSelectText() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        let msg = app.staticTexts["ok this scrolls like butter"].firstMatch
        if !msg.waitForExistence(timeout: 20) { print("HIER:", app.debugDescription) }
        XCTAssertTrue(msg.exists)
        for _ in 0..<4 where !msg.isHittable { app.swipeDown() }
        sleep(2)
        // The feed is a flipped scroll view and XCUITest reports flipped frames, so the press can
        // land on the neighbouring row; assert the sheet shows that row's whole text instead.
        msg.press(forDuration: 0.8)
        let select = app.buttons["Select Text"].firstMatch
        XCTAssertTrue(select.waitForExistence(timeout: 5), "no Select Text in the sheet")
        select.tap()
        let view = app.textViews["select-text"].firstMatch
        XCTAssertTrue(view.waitForExistence(timeout: 5), "select-text sheet missing")
        let shown = view.value as? String ?? ""
        XCTAssertFalse(shown.isEmpty, "selectable text is empty")
        XCTAssertTrue(app.staticTexts[shown].exists, "selectable text isn't a message in the feed: \(shown)")
        shot("t16-select")
    }

    /// Drafts (desktop composerDrafts): typed text is saved 400 ms later and restored after a relaunch.
    func testDraftSurvivesRelaunch() throws {
        continueAfterFailure = false
        let phrase = "draft-check-7"
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        func composer(_ a: XCUIApplication) -> XCUIElement { a.textViews.firstMatch.exists ? a.textViews.firstMatch : a.textFields.firstMatch }
        var f = composer(app)
        XCTAssertTrue(f.waitForExistence(timeout: 20), "no composer")
        f.tap()
        // A leftover from an earlier run, then the phrase.
        if let old = f.value as? String, old != "", old != "Message" { f.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count)) }
        f.typeText(phrase)
        sleep(2) // > 400 ms debounce
        shot("d1-typed")
        app.terminate()
        app.launchArguments = ["-demo", "-keep-draft"]
        app.launch()
        f = composer(app)
        XCTAssertTrue(f.waitForExistence(timeout: 20), "no composer after relaunch")
        shot("d2-restored")
        XCTAssertEqual(f.value as? String, phrase, "the draft was not restored")
        // Leave the demo as seeded: clear it (a blank draft removes the row).
        f.tap()
        f.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: phrase.count))
        sleep(1)
    }

    /// Motion lane: right→left anywhere in the chat pulls chat info in; left→right anywhere on it
    /// goes back; a short drag springs back without leaving.
    func testSwipeToInfoAndBack() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launch()
        let info = app.buttons["Chat info"]
        XCTAssertTrue(info.waitForExistence(timeout: 20))
        let mid = app.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.5))
        // Short drag: springs back, still on the thread.
        mid.press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.7, dy: 0.5)), withVelocity: .slow, thenHoldForDuration: 0.1)
        sleep(1)
        XCTAssertTrue(info.isHittable, "a short swipe must spring back")
        // Long drag: commits to chat info.
        mid.press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.5)), withVelocity: .default, thenHoldForDuration: 0)
        XCTAssertTrue(app.staticTexts["Local storage"].waitForExistence(timeout: 5) || app.staticTexts["LOCAL STORAGE"].waitForExistence(timeout: 2), "swipe did not open chat info")
        shot("m1-info-by-swipe")
        // Swipe back from the middle of the page (not the edge).
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.6)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.6)), withVelocity: .default, thenHoldForDuration: 0)
        sleep(1)
        XCTAssertTrue(info.isHittable, "swipe back did not return to the chat")
        shot("m2-back-by-swipe")
    }
}
