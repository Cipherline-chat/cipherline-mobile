import XCTest

/// call-popups-dark: the torch control follows the selected camera at once (no torch on a simulator).
final class TorchControlTests: XCTestCase {
    func testFrontCameraNeverShowsIt() {
        for on in [true, false] { for t in [true, false] { for b in [true, false] {
            XCTAssertEqual(TorchControl.of(selectedFront: true, cameraOn: on, backHasTorch: t, sendingBack: b), .hidden)
        } } }
    }
    func testCameraOffOrNoTorchHidesIt() {
        XCTAssertEqual(TorchControl.of(selectedFront: false, cameraOn: false, backHasTorch: true, sendingBack: true), .hidden)
        XCTAssertEqual(TorchControl.of(selectedFront: false, cameraOn: true, backHasTorch: false, sendingBack: true), .hidden)
    }
    func testFlipToBackShowsItAtOnceThenReady() {
        // Frame of the tap: the flip is in flight (target = back), the session still reports front.
        let sel = TorchControl.selectedFront(actualFront: true, flipTarget: false)
        XCTAssertFalse(sel)
        XCTAssertEqual(TorchControl.of(selectedFront: sel, cameraOn: true, backHasTorch: true, sendingBack: false), .waiting)
        // switchCameraPosition finished: session = back.
        let done = TorchControl.selectedFront(actualFront: false, flipTarget: nil)
        XCTAssertEqual(TorchControl.of(selectedFront: done, cameraOn: true, backHasTorch: true, sendingBack: true), .ready)
    }
    func testFlipToFrontHidesItBeforeTheSessionFollows() {
        let sel = TorchControl.selectedFront(actualFront: false, flipTarget: true)
        XCTAssertEqual(TorchControl.of(selectedFront: sel, cameraOn: true, backHasTorch: true, sendingBack: true), .hidden)
    }
    func testFailedFlipFallsBackToTheRealPosition() {
        XCTAssertTrue(TorchControl.selectedFront(actualFront: true, flipTarget: nil))
    }
    func testLitOnlyWhenReadyAndOn() {
        XCTAssertTrue(TorchControl.lit(.ready, torchOn: true))
        XCTAssertFalse(TorchControl.lit(.ready, torchOn: false))
        XCTAssertFalse(TorchControl.lit(.waiting, torchOn: true))
        XCTAssertFalse(TorchControl.lit(.hidden, torchOn: true))
    }
}
