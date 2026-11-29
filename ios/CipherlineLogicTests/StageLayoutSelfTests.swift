import XCTest

/// ios-call-2 #5: no floating self-view; your camera is an ordinary tile, first under the focused picture.
final class StageLayoutSelfTests: XCTestCase {
    private let me = StageLayout.Person(id: "me", isLocal: true, camera: true)

    func testOneToOneBothCamerasIsATwoTileGridWithYou() {
        let p = StageLayout.plan([me, StageLayout.Person(id: "b", isLocal: false, camera: true)])
        XCTAssertFalse(p.floatSelf)
        XCTAssertEqual(p.mode, .grid)
        XCTAssertEqual(Set(p.items.map(\.key)), ["me|Camera", "b|Camera"])
        XCTAssertTrue(p.audio.isEmpty)
    }

    func testFocusPutsYourCameraFirstInTheStrip() {
        let people = [StageLayout.Person(id: "a", isLocal: false, camera: true), me, StageLayout.Person(id: "b", isLocal: false, camera: true), StageLayout.Person(id: "c", isLocal: false, camera: true)]
        let p = StageLayout.plan(people, userMode: .focus, focusKey: "b|Camera", order: ["a|Camera", "b|Camera", "c|Camera", "me|Camera"])
        XCTAssertEqual(p.mode, .focus)
        XCTAssertEqual(p.main?.key, "b|Camera")
        XCTAssertEqual(p.strip.map(\.key), ["me|Camera", "a|Camera", "c|Camera"])
    }

    func testFocusedShareYourCameraBeforeThePresentersCamera() {
        let people = [StageLayout.Person(id: "a", isLocal: false, camera: true, shareWatched: true), me, StageLayout.Person(id: "c", isLocal: false, camera: true)]
        let p = StageLayout.plan(people)
        XCTAssertEqual(p.mode, .focus)
        XCTAssertEqual(p.main?.key, "a|Share")
        XCTAssertEqual(p.strip.map(\.key), ["me|Camera", "a|Camera", "c|Camera"])
    }

    func testYourCameraFocusedLeavesTheRestInOrder() {
        let people = [StageLayout.Person(id: "a", isLocal: false, camera: true), me]
        let p = StageLayout.plan(people, focusKey: "me|Camera")
        XCTAssertEqual(p.main?.key, "me|Camera")
        XCTAssertEqual(p.strip.map(\.key), ["a|Camera"])
    }

    func testCameraOffYouAreAFullGridTile() {
        // ios-verify-fixes #4: grid view, camera off: a full tile ("You"), not the audio strip.
        let p = StageLayout.plan([StageLayout.Person(id: "me", isLocal: true, camera: false), StageLayout.Person(id: "b", isLocal: false, camera: true)])
        XCTAssertEqual(p.mode, .grid)
        XCTAssertEqual(p.items.map(\.key), ["b|Camera", "me|Camera"])
        XCTAssertTrue(p.audio.isEmpty)
        XCTAssertFalse(p.floatSelf)
    }

    func testCameraOffYouTakeTheLastSlotOfTheFirstPage() {
        let remotes = (0 ..< 7).map { StageLayout.Person(id: "r\($0)", isLocal: false, camera: true) }
        let p = StageLayout.plan(remotes + [StageLayout.Person(id: "me", isLocal: true, camera: false)])
        XCTAssertEqual(p.mode, .grid)
        XCTAssertEqual(p.page(0).last?.key, "me|Camera")
        XCTAssertEqual(p.items.count, 8)
    }

    func testCameraOffOthersStayInTheAudioRowNextToYourTile() {
        let p = StageLayout.plan([StageLayout.Person(id: "me", isLocal: true, camera: false), StageLayout.Person(id: "b", isLocal: false, camera: true), StageLayout.Person(id: "c", isLocal: false, camera: false)])
        XCTAssertEqual(p.items.map(\.key), ["b|Camera", "me|Camera"])
        XCTAssertEqual(p.audio, ["c"])
    }

    func testFocusCameraOffYouStayInTheStripRow() {
        // Focus view was already right (verifier B): you are the labelled person row under the focused share.
        let p = StageLayout.plan([StageLayout.Person(id: "me", isLocal: true, camera: false), StageLayout.Person(id: "b", isLocal: false, camera: true, shareWatched: true)])
        XCTAssertEqual(p.mode, .focus)
        XCTAssertEqual(p.audio, ["me"])
    }

    func testNobodyOnCameraIsStillTheRoster() {
        let p = StageLayout.plan([StageLayout.Person(id: "me", isLocal: true, camera: false), StageLayout.Person(id: "b", isLocal: false, camera: false)])
        XCTAssertEqual(p.mode, .roster)
    }

    func testOnlyYourCameraIsAGridOfOne() {
        let p = StageLayout.plan([me, StageLayout.Person(id: "b", isLocal: false, camera: false)])
        XCTAssertEqual(p.mode, .grid)
        XCTAssertEqual(p.items.map(\.key), ["me|Camera"])
        XCTAssertEqual(p.audio, ["b"])
    }
}
