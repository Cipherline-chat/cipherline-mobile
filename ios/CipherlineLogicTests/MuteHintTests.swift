import XCTest

/// Desktop `mutedHint` wording (utils/channelMute.ts): same words, same-day vs later-day, no end.
final class MuteHintTests: XCTestCase {
    private var cal: Calendar { var c = Calendar(identifier: .gregorian); c.timeZone = TimeZone(identifier: "America/Chicago")!; return c }
    private func at(_ d: Int, _ h: Int, _ m: Int = 0) -> Date { cal.date(from: DateComponents(year: 2026, month: 11, day: d, hour: h, minute: m))! }
    private func ms(_ d: Date) -> Int64 { Int64(d.timeIntervalSince1970 * 1000) }
    private let h12: (Date) -> String = { d in let f = DateFormatter(); f.locale = Locale(identifier: "en_US"); f.timeZone = TimeZone(identifier: "America/Chicago"); f.dateFormat = "h:mm a"; return f.string(from: d) }
    private let h24: (Date) -> String = { d in let f = DateFormatter(); f.locale = Locale(identifier: "en_US"); f.timeZone = TimeZone(identifier: "America/Chicago"); f.dateFormat = "HH:mm"; return f.string(from: d) }
    private let day: (Date) -> String = { d in let f = DateFormatter(); f.locale = Locale(identifier: "en_US"); f.timeZone = TimeZone(identifier: "America/Chicago"); f.dateFormat = "EEE"; return f.string(from: d) }

    func testUntilTurnedOffHasNoTime() {
        XCTAssertEqual(muteHintText(untilMs: nil, now: at(21, 14), calendar: cal, clock: h12, day: day), "Muted until you turn it back on")
    }
    func testSameDayShowsOnlyTheClockInTheUsersFormat() {
        XCTAssertEqual(muteHintText(untilMs: ms(at(21, 15, 45)), now: at(21, 14), calendar: cal, clock: h12, day: day), "Muted until 3:45 PM")
        XCTAssertEqual(muteHintText(untilMs: ms(at(21, 15, 45)), now: at(21, 14), calendar: cal, clock: h24, day: day), "Muted until 15:45")
    }
    func testALaterDayNamesTheDay() {
        XCTAssertEqual(muteHintText(untilMs: ms(at(22, 14)), now: at(21, 14), calendar: cal, clock: h12, day: day), "Muted until Sun 2:00 PM")
    }
}
