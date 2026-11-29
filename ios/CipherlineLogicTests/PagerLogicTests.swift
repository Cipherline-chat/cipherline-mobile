import XCTest

/// ios-chrome-pass A / C: the Home pager always lands on exactly one page, the shared top bar moves with it, and a mostly
/// vertical drag in the server rail scrolls the rail instead of paging.
final class PagerLogicTests: XCTestCase {
    let w: CGFloat = 375
    let n = 4

    // MARK: settle (released drags)

    func testShortSlowDragSpringsBack() {
        XCTAssertEqual(PagerSettle.target(start: 1, position: 1.2, velocity: 0, width: w, count: n), 1)
        XCTAssertEqual(PagerSettle.target(start: 1, position: 0.8, velocity: 0, width: w, count: n), 1)
    }

    func testPastHalfwayCommits() {
        XCTAssertEqual(PagerSettle.target(start: 1, position: 1.51, velocity: 0, width: w, count: n), 2)
        XCTAssertEqual(PagerSettle.target(start: 1, position: 0.49, velocity: 0, width: w, count: n), 0)
    }

    func testFlickCommitsAndAFlickBackCancels() {
        // Finger moved left (position grows) and flicked left (negative x velocity): next page.
        XCTAssertEqual(PagerSettle.target(start: 1, position: 1.1, velocity: -600, width: w, count: n), 2)
        // Past halfway but flicked back the other way: stays.
        XCTAssertEqual(PagerSettle.target(start: 1, position: 1.6, velocity: 600, width: w, count: n), 1)
        // A slow drift under the flick speed decides by distance only.
        XCTAssertEqual(PagerSettle.target(start: 1, position: 1.1, velocity: -300, width: w, count: n), 1)
    }

    func testNeverLeavesTheStrip() {
        XCTAssertEqual(PagerSettle.target(start: 0, position: -0.3, velocity: 900, width: w, count: n), 0)
        XCTAssertEqual(PagerSettle.target(start: 3, position: 3.3, velocity: -900, width: w, count: n), 3)
        XCTAssertEqual(PagerSettle.target(start: 1, position: 3.9, velocity: 0, width: w, count: n), 3)
    }

    func testCancelledGestureLandsOnAWholePage() {
        // SwipeCenter reports a cancelled / failed pan with velocity 0: the result is a page, decided by distance.
        for p in stride(from: CGFloat(-0.3), through: 3.3, by: 0.05) {
            for s in 0..<n {
                let t = PagerSettle.target(start: s, position: p, velocity: 0, width: w, count: n)
                XCTAssertTrue((0..<n).contains(t), "start \(s) position \(p) -> \(t)")
            }
        }
    }

    func testBrokenInputsStillLandOnAPage() {
        XCTAssertEqual(PagerSettle.target(start: 2, position: .nan, velocity: 0, width: w, count: n), 2)
        XCTAssertEqual(PagerSettle.target(start: 2, position: 2.7, velocity: .infinity, width: w, count: n), 3)
        XCTAssertEqual(PagerSettle.target(start: 2, position: 2.7, velocity: 0, width: 0, count: n), 2)
        XCTAssertEqual(PagerSettle.nearest(.nan, count: n), 0)
    }

    // MARK: interrupted gestures

    func testInterruptedGestureSettlesOnTheNearestPage() {
        XCTAssertEqual(PagerSettle.nearest(0.49, count: n), 0)
        XCTAssertEqual(PagerSettle.nearest(0.51, count: n), 1)
        XCTAssertEqual(PagerSettle.nearest(-0.25, count: n), 0)
        XCTAssertEqual(PagerSettle.nearest(3.2, count: n), 3)
    }

    func testSettledMeansWholePageAndNotDragging() {
        XCTAssertTrue(PagerSettle.isSettled(1, dragging: false))
        XCTAssertFalse(PagerSettle.isSettled(1, dragging: true))
        XCTAssertFalse(PagerSettle.isSettled(0.62, dragging: false))   // the "stuck between pages" state
    }

    func testRubberBand() {
        XCTAssertEqual(PagerSettle.rubberBand(1.4, count: n), 1.4)
        XCTAssertEqual(PagerSettle.rubberBand(-1, count: n), -0.3, accuracy: 1e-9)
        XCTAssertEqual(PagerSettle.rubberBand(4, count: n), 3.3, accuracy: 1e-9)
    }

    // MARK: the shared top bar travels with its page

    func testBarFollowsThePageTowardServers() {
        // Servers = 0, Messages = 1 (the bar's first page). The bar's offset equals how far the Messages page has moved right.
        for p in stride(from: CGFloat(0), through: 1, by: 0.125) {
            let pageX = (1 - p) * w                     // Messages page's x on screen
            XCTAssertEqual(PagerBar.offset(position: p, first: 1, width: w), pageX, accuracy: 1e-6)
        }
        XCTAssertEqual(PagerBar.offset(position: 0, first: 1, width: w), w)   // fully off screen on Servers
        XCTAssertEqual(PagerBar.offset(position: 2.5, first: 1, width: w), 0) // stays put among its own pages
    }

    func testBarAtEveryFrameOfATwoPageJump() {
        // A pill tap Group chats (2) -> Servers (0) animates the POSITION; at each frame the bar matches the Messages page.
        for f in stride(from: CGFloat(0), through: 1, by: 0.1) {
            let p = 2 - 2 * f
            let messagesX = (1 - p) * w
            XCTAssertEqual(PagerBar.offset(position: p, first: 1, width: w), max(0, messagesX), accuracy: 1e-6)
        }
    }

    // MARK: axis (pager vs. list)

    func testSidewaysAndVertical() {
        XCTAssertTrue(PagerAxis.isSideways(translation: CGPoint(x: 30, y: 5), velocity: .zero, strict: false))
        XCTAssertTrue(PagerAxis.isSideways(translation: CGPoint(x: -20, y: 20), velocity: .zero, strict: false))   // 45 deg pages
        XCTAssertFalse(PagerAxis.isSideways(translation: CGPoint(x: 10, y: 30), velocity: .zero, strict: false))
        XCTAssertFalse(PagerAxis.isSideways(translation: CGPoint(x: 0, y: 12), velocity: .zero, strict: false))
    }

    func testRailNeedsAClearlySidewaysDrag() {
        // A thumb's arc on the rail: 45 and 35 degrees scroll the rail; 20 degrees still pages.
        XCTAssertFalse(PagerAxis.isSideways(translation: CGPoint(x: 20, y: 20), velocity: .zero, strict: true))
        XCTAssertFalse(PagerAxis.isSideways(translation: CGPoint(x: 14, y: 10), velocity: .zero, strict: true))
        XCTAssertTrue(PagerAxis.isSideways(translation: CGPoint(x: 27, y: 10), velocity: .zero, strict: true))
    }

    func testVelocityIsOnlyTheFallback() {
        // No travel yet: the velocity decides.
        XCTAssertTrue(PagerAxis.isSideways(translation: .zero, velocity: CGPoint(x: 500, y: 100), strict: false))
        // Travel says vertical even though the last sample's velocity looked sideways.
        XCTAssertFalse(PagerAxis.isSideways(translation: CGPoint(x: 3, y: 14), velocity: CGPoint(x: 500, y: 10), strict: false))
        XCTAssertFalse(PagerAxis.isSideways(translation: .zero, velocity: .zero, strict: false))
    }
}

/// The settle curve the pager writes frame by frame (ios-chrome-pass A).
final class PagerEaseTests: XCTestCase {
    func testEndpointsAreExact() {
        XCTAssertEqual(PagerEase.value(0), 0)
        XCTAssertEqual(PagerEase.value(1), 1)
        XCTAssertEqual(PagerEase.value(-0.5), 0)
        XCTAssertEqual(PagerEase.value(3), 1)
        XCTAssertEqual(PagerEase.value(.nan), 0)
    }

    func testMonotonicAndFrontLoaded() {
        var last = -1.0
        for i in 0...100 {
            let v = PagerEase.value(Double(i) / 100)
            XCTAssertGreaterThanOrEqual(v, last - 1e-9, "at \(i)")
            XCTAssertTrue((0...1).contains(v))
            last = v
        }
        // An ease-out: well past halfway at half time (the page is mostly there early).
        XCTAssertGreaterThan(PagerEase.value(0.5), 0.8)
    }

    func testSettleLandsExactlyOnThePage() {
        XCTAssertEqual(PagerEase.position(from: 0.37, to: 1, elapsed: PagerEase.duration), 1)
        XCTAssertEqual(PagerEase.position(from: 0.37, to: 1, elapsed: 10), 1)
        XCTAssertEqual(PagerEase.position(from: 2, to: 0, elapsed: 0), 2)
        let mid = PagerEase.position(from: 2, to: 0, elapsed: PagerEase.duration / 2)
        XCTAssertTrue(mid > 0 && mid < 2)
        // Every frame of a two-page jump keeps the bar on the Messages page (it is computed from this same number).
        for f in 0...30 {
            let p = PagerEase.position(from: 2, to: 0, elapsed: PagerEase.duration * Double(f) / 30)
            XCTAssertEqual(PagerBar.offset(position: p, first: 1, width: 375), max(0, (1 - p) * 375), accuracy: 1e-6)
        }
    }
}

/// ios-chrome-2 item 2: which Home pages are on screen (an animated banner on a page that is not shown stays still).
final class PagerVisibleTests: XCTestCase {
    func testSettledShowsOnePage() {
        XCTAssertEqual(PagerVisible.range(0, count: 4), 0...0)
        XCTAssertEqual(PagerVisible.range(1, count: 4), 1...1)
        XCTAssertEqual(PagerVisible.range(3, count: 4), 3...3)
    }
    func testBetweenPagesShowsBoth() {
        XCTAssertEqual(PagerVisible.range(0.5, count: 4), 0...1)
        XCTAssertEqual(PagerVisible.range(0.02, count: 4), 0...1)
        XCTAssertEqual(PagerVisible.range(2.97, count: 4), 2...3)
    }
    func testSubPointNoiseIsSettled() {
        XCTAssertEqual(PagerVisible.range(1.0004, count: 4), 1...1)
        XCTAssertEqual(PagerVisible.range(0.9996, count: 4), 1...1)
    }
    func testRubberBandAndGarbageClamp() {
        XCTAssertEqual(PagerVisible.range(-0.3, count: 4), 0...0)
        XCTAssertEqual(PagerVisible.range(3.4, count: 4), 3...3)
        XCTAssertEqual(PagerVisible.range(.nan, count: 4), 0...0)
        XCTAssertEqual(PagerVisible.range(1, count: 0), 0...0)
    }
}

/// ios-chrome-2 item 2: every frame of an animated picture shows for its own time.
final class AnimationTimingTests: XCTestCase {
    func testUniformFrames() {
        let k = AnimationTiming.keyTimes([0.09, 0.09, 0.09, 0.09])
        XCTAssertEqual(k.count, 5)
        assertClose(k, [0, 0.25, 0.5, 0.75, 1], accuracy: 1e-9)
    }
    func testUnevenFramesKeepTheirShare() {
        // 40 / 120 ms alternating: the long frame takes three times the slot of the short one.
        let k = AnimationTiming.keyTimes([0.04, 0.12, 0.04, 0.12])
        assertClose(k, [0, 0.125, 0.5, 0.625, 1], accuracy: 1e-9)
    }
    func testFloorAndGarbage() {
        // 0, negative and NaN count as the 20 ms floor; 5 ms is clamped to it too.
        let k = AnimationTiming.keyTimes([0.005, 0, -1, .nan])
        assertClose(k, [0, 0.25, 0.5, 0.75, 1], accuracy: 1e-9)
    }
    func testEmptyAndSingle() {
        XCTAssertEqual(AnimationTiming.keyTimes([]), [0, 1])
        XCTAssertEqual(AnimationTiming.keyTimes([0.5]), [0, 1])
    }
}

private func assertClose(_ a: [Double], _ b: [Double], accuracy: Double, file: StaticString = #filePath, line: UInt = #line) {
    XCTAssertEqual(a.count, b.count, "count", file: file, line: line)
    for (x, y) in zip(a, b) { XCTAssertEqual(x, y, accuracy: accuracy, file: file, line: line) }
}
