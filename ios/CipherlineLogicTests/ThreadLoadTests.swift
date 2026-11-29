import XCTest

final class ThreadLoadTests: XCTestCase {
    func testAChannelWithNoRowsShowsASpinnerWhileItsFirstFetchRunsNeverABlankFeed() {
        // channel-blank: before, a loading channel with no rows drew nothing at all.
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: true, held: false), .spinner)
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: false, held: false), .empty)
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: true, held: true), .none)
        XCTAssertEqual(feedFill(empty: false, isChannel: true, loading: true, held: false), .none)
        XCTAssertEqual(feedFill(empty: true, isChannel: false, loading: false, held: false), .empty)
    }

    func testNothingIsDrawnBeforeTheFirstLocalReadSoARealConversationNeverFlashesTheEmptyCopy() {
        // ios-swipe-hitch: `messages` starts as [] before the read; a DM with messages used to show "No messages yet" for its first frames.
        XCTAssertEqual(feedFill(empty: true, isChannel: false, loading: false, held: false, firstReadDone: false), .none)
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: true, held: false, firstReadDone: false), .none)
        XCTAssertEqual(feedFill(empty: true, isChannel: false, loading: false, held: false, firstReadDone: true), .empty)
    }

    func testAChannelFetchedBeforeShowsItsEmptyCopyAtOnceNotASpinner() {
        let id = "chan-\(UUID().uuidString)"
        XCTAssertFalse(ChannelSyncMemo.has(id))
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: true && !ChannelSyncMemo.has(id), held: false), .spinner)
        ChannelSyncMemo.remember(id)
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: true && !ChannelSyncMemo.has(id), held: false), .empty)
    }

    func testTheHistoryFetchStopsWaitingForASlowKeyPullButThePullRunsOn() async {
        final class Flag: @unchecked Sendable { var on = false }
        let pulled = Flag()
        let pull = Task { try? await Task.sleep(nanoseconds: 600_000_000); pulled.on = true }
        let t0 = Date()
        await awaitAtMost(0.1, pull)
        XCTAssertLessThan(Date().timeIntervalSince(t0), 0.5, "the wait is bounded")
        XCTAssertFalse(pulled.on, "returned before the pull finished")
        await pull.value
        XCTAssertTrue(pulled.on, "the pull was not cancelled and finished on its own")
        let fast = Flag()
        let quick = Task { try? await Task.sleep(nanoseconds: 20_000_000); fast.on = true }
        await awaitAtMost(2, quick)
        XCTAssertTrue(fast.on, "a fast pull is waited for in full (keys first, as before)")
    }

    // MARK: perf-b

    func testAChatOpensOnItsNewest20RowsAndGrowsToThePageAfterTheSlide() {
        XCTAssertEqual(ThreadWindow.firstRows, 20)
        XCTAssertEqual(ThreadWindow.pageRows, 120)
        XCTAssertTrue(ThreadWindow.reachedStart(rows: 12, asked: ThreadWindow.firstRows), "a 12-message chat is all there")
        XCTAssertFalse(ThreadWindow.reachedStart(rows: 20, asked: ThreadWindow.firstRows), "20 of 20 may have more")
        XCTAssertFalse(ThreadWindow.mayLoadOlder(windowed: true, reachedStart: false, loading: false), "no older page mid-slide")
        XCTAssertTrue(ThreadWindow.mayLoadOlder(windowed: false, reachedStart: false, loading: false))
        XCTAssertFalse(ThreadWindow.mayLoadOlder(windowed: false, reachedStart: true, loading: false))
        XCTAssertFalse(ThreadWindow.mayLoadOlder(windowed: false, reachedStart: false, loading: true))
        XCTAssertTrue(ThreadWindow.applyGrowth(startedAt: 3, now: 3))
        XCTAssertFalse(ThreadWindow.applyGrowth(startedAt: 3, now: 4), "an incoming message's read replaced the rows meanwhile")
    }

    func testThePrefetchCacheKeepsTheMostRecentChatsAndDropsAStaleRead() {
        var c = PrefetchLRU<Int>(capacity: 2)
        c.put("a", 1); c.put("b", 2)
        XCTAssertEqual(c.peek("a"), 1)
        c.put("a", 11)             // a used again: b is now the oldest
        c.put("c", 3)
        XCTAssertNil(c.peek("b"))
        XCTAssertEqual(c.keys, ["a", "c"])
        let g1 = c.begin("a"), g2 = c.begin("a")
        XCTAssertFalse(c.put("a", 100, gen: g1), "an older read never overwrites a newer one")
        XCTAssertTrue(c.put("a", 200, gen: g2))
        XCTAssertEqual(c.peek("a"), 200)
        let g3 = c.begin("c")
        c.clear()                  // sign-out
        XCTAssertFalse(c.put("c", 9, gen: g3), "a read that started before a sign-out never repopulates the cache")
        XCTAssertEqual(c.count, 0)
        let g4 = c.begin("d"); c.remove("d")
        XCTAssertFalse(c.put("d", 1, gen: g4))
    }

    func testReactionFailuresPublishOnlyWhenAConversationsListChanged() {
        struct F { let m: String; let e: String }
        var idx = FailureIndex<F>(messageId: { $0.m }, key: { "\($0.m)|\($0.e)" })
        XCTAssertFalse(idx.set("c1", []), "an open with no failures publishes nothing")
        XCTAssertTrue(idx.set("c1", [F(m: "m1", e: "👍")]))
        XCTAssertFalse(idx.set("c1", [F(m: "m1", e: "👍")]), "the same list read again (every open, every message) publishes nothing")
        XCTAssertEqual(idx.forMessage("m1").map(\.e), ["👍"])
        XCTAssertTrue(idx.set("c2", [F(m: "m2", e: "🎉"), F(m: "m1", e: "❤️")]))
        XCTAssertEqual(Set(idx.forMessage("m1").map(\.e)), ["👍", "❤️"])
        XCTAssertTrue(idx.set("c1", []))
        XCTAssertEqual(idx.forMessage("m1").map(\.e), ["❤️"])
        XCTAssertTrue(idx.forMessage("nope").isEmpty)
    }

    func testAChannelsLoadingStateIsDecidedFromWhatIsAlreadyOnThePhone() {
        // Rows on the phone: the feed (or the core's key-wait layer, decided from those rows) at once; no spinner behind the key pull.
        XCTAssertFalse(channelOpensLoading(isChannel: true, hasLocalRows: true))
        // No rows: still "loading" for the core's pane (genuinely missing keys keep their layer), but a channel fetched before shows
        // its empty copy in the feed area at once, and only a never-fetched one the spinner.
        XCTAssertTrue(channelOpensLoading(isChannel: true, hasLocalRows: false))
        let id = "fetched-\(UUID().uuidString)"
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: channelOpensLoading(isChannel: true, hasLocalRows: false) && !ChannelSyncMemo.has(id), held: false), .spinner)
        ChannelSyncMemo.remember(id)
        XCTAssertEqual(feedFill(empty: true, isChannel: true, loading: channelOpensLoading(isChannel: true, hasLocalRows: false) && !ChannelSyncMemo.has(id), held: false), .empty)
        XCTAssertFalse(channelOpensLoading(isChannel: false, hasLocalRows: false))
    }

    func testTheFetchedChannelMemoSurvivesALaunchAndIsBounded() {
        let a = "memo-a-\(UUID().uuidString)", b = "memo-b-\(UUID().uuidString)"
        let stored = ChannelSyncMemo.remember(a)
        XCTAssertNotNil(stored)
        XCTAssertNil(ChannelSyncMemo.remember(a), "no write when nothing changed")
        ChannelSyncMemo.reset()
        XCTAssertFalse(ChannelSyncMemo.has(a))
        ChannelSyncMemo.load(stored)          // next launch
        XCTAssertTrue(ChannelSyncMemo.has(a))
        _ = ChannelSyncMemo.remember(b)
        ChannelSyncMemo.load(stored)          // a late load never drops what this launch learned
        XCTAssertTrue(ChannelSyncMemo.has(b))
        var last: String?
        for i in 0..<(ChannelSyncMemo.cap + 5) { last = ChannelSyncMemo.remember("cap-\(i)-\(UUID().uuidString)") ?? last }
        XCTAssertEqual(last?.split(separator: ",").count, ChannelSyncMemo.cap)
        XCTAssertFalse(ChannelSyncMemo.has(a), "the oldest fall off")
        ChannelSyncMemo.reset()
    }
}
