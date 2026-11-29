import XCTest

/// 0xdead10cc: when the process may touch the shared database, and which events wait for the foreground.
final class DbAccessGateTests: XCTestCase {
    func testForegroundIsOpenBackgroundIsClosed() {
        var g = DbAccessGate(foreground: true)
        XCTAssertTrue(g.isOpen)
        XCTAssertEqual(g.appBackground(), .close)
        XCTAssertFalse(g.isOpen)
        XCTAssertEqual(g.appForeground(), .open)
        XCTAssertTrue(g.isOpen)
    }

    func testBackgroundLaunchStartsClosedAndAWindowOpensAndClosesIt() {
        var g = DbAccessGate(foreground: false)
        XCTAssertFalse(g.isOpen, "a process launched in the background holds no database access until something asks for it")
        XCTAssertEqual(g.begin("push"), .open)
        XCTAssertTrue(g.isOpen)
        XCTAssertEqual(g.end("push"), .close, "the end of the wake closes it again before iOS suspends")
    }

    func testOverlappingWindowsCloseOnlyWhenTheLastEnds() {
        var g = DbAccessGate(foreground: false)
        XCTAssertEqual(g.begin("push"), .open)
        XCTAssertEqual(g.begin("voip"), .none, "already open")
        XCTAssertEqual(g.end("push"), .none, "the ring pull still needs it")
        XCTAssertEqual(g.end("voip"), .close)
    }

    func testAWindowEndingWhileTheAppIsOnScreenDoesNotClose() {
        var g = DbAccessGate(foreground: true)
        XCTAssertEqual(g.begin("push"), .none)
        XCTAssertEqual(g.end("push"), .none, "never suspend a running app")
        XCTAssertTrue(g.isOpen)
    }

    func testBackgroundingWithACallInProgressStaysOpenUntilTheCallEnds() {
        var g = DbAccessGate(foreground: true)
        XCTAssertEqual(g.begin("call"), .none)
        XCTAssertEqual(g.appBackground(), .none, "the call keeps the process alive and needs the database")
        XCTAssertTrue(g.isOpen)
        XCTAssertEqual(g.end("call"), .close, "a call that ends in the background leaves nothing open")
    }

    func testLeasesAreIdempotentPerName() {
        var g = DbAccessGate(foreground: false)
        XCTAssertEqual(g.begin("call"), .open)
        XCTAssertEqual(g.begin("call"), .none)
        XCTAssertEqual(g.end("call"), .close, "one end releases it, however many begins")
        XCTAssertEqual(g.end("call"), .none, "a second end is harmless")
        XCTAssertFalse(g.isOpen)
    }

    func testComingToTheForegroundWithALeaseHeldDoesNotReopenTwice() {
        var g = DbAccessGate(foreground: false)
        XCTAssertEqual(g.begin("push"), .open)
        XCTAssertEqual(g.appForeground(), .none)
        XCTAssertEqual(g.end("push"), .none)
        XCTAssertTrue(g.isOpen)
    }
}

final class HeldEventsTests: XCTestCase {
    private enum Ev: Equatable { case messages([String]), servers, call, all }
    private func make(cap: Int = 4) -> HeldEvents<Ev> {
        HeldEvents(cap: cap, refreshKey: { e in
            switch e { case .messages: return "m"; case .servers: return "s"; case .call, .all: return nil }
        }, everything: { [.all] })
    }

    func testRefreshEventsAreHeldAndOthersPass() {
        var h = make()
        XCTAssertTrue(h.offer(.messages(["a"])))
        XCTAssertTrue(h.offer(.servers))
        XCTAssertFalse(h.offer(.call), "a call event is never held")
        XCTAssertEqual(h.drain(), [.messages(["a"]), .servers])
        XCTAssertTrue(h.isEmpty)
    }

    func testTheSameKindCollapsesToTheNewest() {
        var h = make()
        _ = h.offer(.messages(["a"])); _ = h.offer(.servers); _ = h.offer(.messages(["b"]))
        XCTAssertEqual(h.drain(), [.messages(["b"]), .servers], "one replay per kind, oldest slot, newest payload")
    }

    func testAFloodBecomesOneEverythingChanged() {
        var h = make(cap: 2)
        _ = h.offer(.messages([])); _ = h.offer(.servers)
        XCTAssertTrue(h.offer(.messages(["x"])), "same kind: still fits")
        // A third DISTINCT kind would exceed the cap.
        var h2 = HeldEvents<Int>(cap: 2, refreshKey: { "k\($0)" }, everything: { [-1] })
        _ = h2.offer(1); _ = h2.offer(2); _ = h2.offer(3)
        XCTAssertEqual(h2.drain(), [-1])
        XCTAssertTrue(h2.isEmpty)
    }

    func testEphemeralEventsAreDroppedNotReplayed() {
        var h = HeldEvents<Int>(refreshKey: { "k\($0)" }, ephemeral: { $0 < 0 }, everything: { [] })
        XCTAssertTrue(h.offer(-1), "taken (not delivered)")
        XCTAssertTrue(h.isEmpty, "but not kept")
        XCTAssertTrue(h.offer(1))
        XCTAssertEqual(h.drain(), [1])
    }

    func testDrainEmptiesTheBuffer() {
        var h = make()
        _ = h.offer(.servers)
        XCTAssertEqual(h.drain().count, 1)
        XCTAssertEqual(h.drain().count, 0)
    }
}
