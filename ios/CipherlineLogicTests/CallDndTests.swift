import XCTest

/// Owner rule 2026-11-25: Do Not Disturb = no call sound (CallDnd.swift; Android twin CallDndTest.kt).
final class CallDndTests: XCTestCase {
    func testDndStatusIsDnd() { XCTAssertTrue(CallDnd.isDnd(status: "dnd", manual: false)) }
    func testOtherStatusesAreNot() {
        for s in ["online", "away", "offline", "", nil] as [String?] { XCTAssertFalse(CallDnd.isDnd(status: s, manual: false), String(describing: s)) }
    }
    func testManualSwitchIsDndWhateverTheStatus() {
        XCTAssertTrue(CallDnd.isDnd(status: "online", manual: true)); XCTAssertTrue(CallDnd.isDnd(status: nil, manual: true))
    }
    func testDndRingsTheSilentFile() {
        XCTAssertEqual(CallDnd.ringtone(flag: true, normalAvailable: true, silentAvailable: true), "cl_silence.wav")
    }
    func testNotDndRingsTheNormalFile() {
        XCTAssertEqual(CallDnd.ringtone(flag: false, normalAvailable: true, silentAvailable: true), "cl_call_sound.wav")
        XCTAssertEqual(CallDnd.ringtone(flag: nil, normalAvailable: true, silentAvailable: true), "cl_call_sound.wav") // unknown = ring
    }
    func testNeverFallsBackToTheSystemRingtoneWhenSilentIsPresent() {
        // nil would mean the system ringtone, so DND with the silent file bundled must name it even if the normal one is missing.
        XCTAssertEqual(CallDnd.ringtone(flag: true, normalAvailable: false, silentAvailable: true), "cl_silence.wav")
    }
    func testMissingFilesFallBack() {
        XCTAssertNil(CallDnd.ringtone(flag: false, normalAvailable: false, silentAvailable: true))
        // Silent file absent (should not ship that way): best effort is the normal ring, never a crash.
        XCTAssertEqual(CallDnd.ringtone(flag: true, normalAvailable: true, silentAvailable: false), "cl_call_sound.wav")
    }
}
