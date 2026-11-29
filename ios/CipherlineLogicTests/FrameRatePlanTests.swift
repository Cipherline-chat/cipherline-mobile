import XCTest

/// ios-120-all: the full-rate booster's bookkeeping, the ambient rate rule, and the page tweens that replaced SwiftUI's withAnimation
/// (they must match the old curves / spring and always end exactly on their target).
final class FrameRatePlanTests: XCTestCase {

    // MARK: request range

    func testRangeAsksForTheTopRateWithAHighFloor() {
        XCTAssertEqual(FrameRateSpec.preferred, 120)
        XCTAssertEqual(FrameRateSpec.maximum, 120)
        XCTAssertGreaterThan(FrameRateSpec.minimum, 60, "a floor at or under 60 lets ProMotion settle at 60 again")
        XCTAssertLessThanOrEqual(FrameRateSpec.minimum, FrameRateSpec.preferred)
        // The tail covers the longest release animation (the 0.47 s pager glide) with room to spare.
        XCTAssertGreaterThan(FrameRateSpec.touchTail, PagerEase.duration)
    }

    // MARK: BoostClock

    func testIdleClockWantsNothing() {
        XCTAssertFalse(BoostClock().wants(now: 100))
    }

    func testHoldRunsUntilReleasedThenForTheTail() {
        var c = BoostClock()
        c.hold("touch")
        XCTAssertTrue(c.wants(now: 0))
        XCTAssertTrue(c.wants(now: 1_000), "a hold has no deadline")
        c.release("touch", now: 10, tail: 0.75)
        XCTAssertTrue(c.wants(now: 10.5))
        XCTAssertTrue(c.wants(now: 10.749))
        XCTAssertFalse(c.wants(now: 10.75))
    }

    func testNestedHoldsOfOneReasonNeedAsManyReleases() {
        var c = BoostClock()
        c.hold("page"); c.hold("page")
        c.release("page", now: 0, tail: 0)
        XCTAssertTrue(c.wants(now: 5))
        c.release("page", now: 5, tail: 0)
        XCTAssertFalse(c.wants(now: 5))
    }

    func testDifferentReasonsAreIndependent() {
        var c = BoostClock()
        c.hold("touch"); c.hold("swipe")
        c.release("touch", now: 0, tail: 0.1)
        XCTAssertTrue(c.wants(now: 3), "the swipe still holds")
        c.release("swipe", now: 3, tail: 0.1)
        XCTAssertFalse(c.wants(now: 3.2))
    }

    func testUnmatchedReleaseOnlyExtendsTheTail() {
        var c = BoostClock()
        c.release("touch", now: 0, tail: 0.5)
        XCTAssertTrue(c.holds.isEmpty)
        XCTAssertTrue(c.wants(now: 0.4))
        XCTAssertFalse(c.wants(now: 0.5))
    }

    func testPulsesKeepTheLatestDeadline() {
        var c = BoostClock()
        c.pulse(now: 0, seconds: 1)
        c.pulse(now: 0.2, seconds: 0.3)   // ends earlier: does not shorten
        XCTAssertTrue(c.wants(now: 0.9))
        XCTAssertFalse(c.wants(now: 1.0))
        c.pulse(now: 0, seconds: .nan); c.pulse(now: 0, seconds: -1); c.pulse(now: 0, seconds: .infinity)
        XCTAssertEqual(c.until, 1, "bad lengths are ignored")
    }

    func testClearDropsEveryHoldOfAReason() {
        var c = BoostClock()
        c.hold("touch"); c.hold("touch"); c.hold("touch")
        c.clear("touch")
        XCTAssertFalse(c.wants(now: 0))
    }

    // MARK: AmbientRate

    func testAmbientFollowsTheDisplayUnlessCheap() {
        XCTAssertNil(AmbientRate.interval(lowPower: false, lowEnd: false))
        XCTAssertEqual(AmbientRate.interval(lowPower: true, lowEnd: false), 1.0 / 30)
        XCTAssertEqual(AmbientRate.interval(lowPower: false, lowEnd: true), 1.0 / 30)
    }

    func testLegacyScheduleKeepsTheSlowerRateInCheapMode() {
        XCTAssertNil(AmbientRate.interval(legacy: 0.1, lowPower: false, lowEnd: false))
        XCTAssertNil(AmbientRate.interval(legacy: 1.0 / 15, lowPower: false, lowEnd: false))
        XCTAssertEqual(AmbientRate.interval(legacy: 0.1, lowPower: true, lowEnd: false), 0.1, "snow stays at 10 fps in Low Power Mode")
        XCTAssertEqual(AmbientRate.interval(legacy: 1.0 / 60, lowPower: true, lowEnd: false), 1.0 / 30, "never faster than the cheap rate")
    }

    // MARK: CubicEase

    func testCubicEaseMatchesThePagerCurveAndHitsItsEnds() {
        let glide = CubicEase(x1: 0.24, y1: 0.76, x2: 0.18, y2: 1)
        for t in stride(from: 0.0, through: 1.0, by: 0.05) {
            XCTAssertEqual(glide.value(t), PagerEase.value(t), accuracy: 1e-9, "t=\(t)")
        }
        XCTAssertEqual(glide.value(0), 0); XCTAssertEqual(glide.value(1), 1)
        XCTAssertEqual(glide.value(-1), 0); XCTAssertEqual(glide.value(2), 1); XCTAssertEqual(glide.value(.nan), 0)
    }

    func testLinearEaseIsTheIdentity() {
        let lin = CubicEase(x1: 0, y1: 0, x2: 1, y2: 1)
        for t in stride(from: 0.0, through: 1.0, by: 0.1) { XCTAssertEqual(lin.value(t), t, accuracy: 1e-4) }
    }

    func testEaseIsMonotonic() {
        let std = CubicEase([0.2, 0, 0, 1])
        var last = -1.0
        for i in 0...200 { let v = std.value(Double(i) / 200); XCTAssertGreaterThanOrEqual(v, last); last = v }
    }

    // MARK: PageTween

    func testCurveEndsExactlyOnTimeAndOnTarget() {
        let tw = PageTween.curve(CubicEase([0.24, 0.76, 0.18, 1]), seconds: 0.42)
        XCTAssertEqual(tw.value(from: 0, to: 1, elapsed: 0).value, 0)
        XCTAssertFalse(tw.value(from: 0, to: 1, elapsed: 0.41).done)
        let end = tw.value(from: 0, to: 1, elapsed: 0.42)
        XCTAssertTrue(end.done); XCTAssertEqual(end.value, 1)
        XCTAssertEqual(tw.value(from: 0.3, to: 0, elapsed: 5).value, 0)
        // Negative elapsed (a frame timestamp a hair before the start) is the start.
        XCTAssertEqual(tw.value(from: 0.3, to: 0, elapsed: -0.01).value, 0.3, accuracy: 1e-12)
    }

    func testZeroLengthCurveIsDoneAtOnce() {
        let r = PageTween.curve(CubicEase([0.2, 0, 0, 1]), seconds: 0).value(from: 0, to: 1, elapsed: 0)
        XCTAssertTrue(r.done); XCTAssertEqual(r.value, 1)
    }

    func testSpringFromRestNeverOvershootsAndSettles() {
        let tw = PageTween.spring(stiffness: 300, velocity: 0)
        var last = 1.0, t = 0.0, doneAt: Double?
        while t < 2 {
            let r = tw.remaining(at: t)
            XCTAssertGreaterThanOrEqual(r.u, 0, "critically damped from rest: no overshoot")
            XCTAssertLessThanOrEqual(r.u, last + 1e-12)
            last = r.u
            if r.done { doneAt = t; break }
            t += 1.0 / 120
        }
        XCTAssertNotNil(doneAt)
        // Same feel as the old interpolatingSpring settle: visually done (< 1 %) by the old 0.42 s budget, at rest well before the cap.
        XCTAssertLessThan(tw.remaining(at: 0.42).u, 0.01)
        XCTAssertLessThan(doneAt ?? 9, PageTween.springCap)
    }

    func testSpringStartsWithTheFingersSpeed() {
        // u'(0) = -v: a release at 3 distances/s starts moving at that speed (numerical derivative over one 120 Hz frame).
        let tw = PageTween.spring(stiffness: 300, velocity: 3)
        let dt = 1e-4
        let slope = (tw.remaining(at: dt).u - tw.remaining(at: 0).u) / dt
        XCTAssertEqual(slope, -3, accuracy: 0.05)
        XCTAssertEqual(tw.remaining(at: 0).u, 1, accuracy: 1e-12)
    }

    func testFastFlingSpringCrossesAtMostOnceAndEndsOnTarget() {
        let tw = PageTween.spring(stiffness: 300, velocity: 40)
        var crossings = 0, prev = 1.0
        var t = 0.0
        while t <= PageTween.springCap + 0.01 {
            let r = tw.remaining(at: t)
            if (prev > 0) != (r.u > 0) && r.u != 0 { crossings += 1 }
            prev = r.u
            if r.done { XCTAssertEqual(tw.value(from: 0, to: 1, elapsed: t).value, 1); break }
            t += 1.0 / 120
        }
        XCTAssertLessThanOrEqual(crossings, 1)
    }

    func testSpringHasAHardCap() {
        XCTAssertTrue(PageTween.spring(stiffness: 300, velocity: 1e6).remaining(at: PageTween.springCap).done)
        XCTAssertTrue(PageTween.spring(stiffness: 0, velocity: 0).remaining(at: PageTween.springCap).done, "a zero stiffness still ends")
    }
}
