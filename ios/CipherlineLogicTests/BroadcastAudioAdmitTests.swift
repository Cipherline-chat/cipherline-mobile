import XCTest

/// ios-share-audio-2: what the broadcast extension does with each `.audioApp` buffer (the audio forwarding plan; the file under test is the
/// vendored LiveKit patch `BroadcastAudioAdmit.swift`, compiled straight into this bundle).
final class BroadcastAudioAdmitTests: XCTestCase {
    func testNotAskedForMeansNothingIsSentWhateverTheBacklog() {
        XCTAssertEqual(BroadcastAudioAdmit.decide(wanted: false, inFlight: 0), .skipNotWanted)
        XCTAssertEqual(BroadcastAudioAdmit.decide(wanted: false, inFlight: 500), .skipNotWanted)
    }
    func testAskedForSendsUntilTheQueueIsFull() {
        XCTAssertEqual(BroadcastAudioAdmit.decide(wanted: true, inFlight: 0), .send)
        XCTAssertEqual(BroadcastAudioAdmit.decide(wanted: true, inFlight: BroadcastAudioAdmit.maxInFlight - 1), .send)
        XCTAssertEqual(BroadcastAudioAdmit.decide(wanted: true, inFlight: BroadcastAudioAdmit.maxInFlight), .dropBackpressure)
        XCTAssertEqual(BroadcastAudioAdmit.decide(wanted: true, inFlight: BroadcastAudioAdmit.maxInFlight + 40), .dropBackpressure)
    }
    func testTheBoundIsAboutTwoSecondsOfAudio() {
        // ReplayKit delivers about 50 buffers a second; the extension must never hold more than ~2 s of them.
        XCTAssertEqual(BroadcastAudioAdmit.maxInFlight, 100)
    }
    func testCountersStartAtZeroAndRoundTrip() throws {
        var c = BroadcastAudioCounters()
        XCTAssertEqual(c.received, 0); XCTAssertFalse(c.wanted)
        c.received = 7; c.forwarded = 5; c.skippedNotWanted = 1; c.droppedBackpressure = 1; c.wanted = true; c.firstRate = 44_100
        let back = try JSONDecoder().decode(BroadcastAudioCounters.self, from: JSONEncoder().encode(c))
        XCTAssertEqual(back, c)
    }
}
