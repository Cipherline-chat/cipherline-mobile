import Foundation

/// Desktop `mutedHint` (utils/channelMute.ts), pure: "Muted until 3:45 PM" when the mute ends today, "Muted until Sat 3:45 PM" on a
/// later day, "Muted until you turn it back on" without an end. `clock` writes a time of day in the user's Time format; `day` the weekday.
func muteHintText(untilMs: Int64?, now: Date, calendar: Calendar = .current, clock: (Date) -> String, day: (Date) -> String) -> String {
    guard let untilMs else { return "Muted until you turn it back on" }
    let end = Date(timeIntervalSince1970: Double(untilMs) / 1000)
    if calendar.isDate(end, inSameDayAs: now) { return "Muted until \(clock(end))" }
    return "Muted until \(day(end)) \(clock(end))"
}
