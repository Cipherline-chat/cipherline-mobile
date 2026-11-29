package chat.cipherline.nativeapp.ui

import java.time.Instant
import java.time.ZoneId
import java.time.ZonedDateTime

/**
 * Desktop `mutedHint` (utils/channelMute.ts), pure: "Muted until 3:45 PM" when the mute ends today, "Muted until Sat 3:45 PM" on a later
 * day, "Muted until you turn it back on" without an end. [clock] writes a time of day in the user's Time format; [day] the short weekday.
 */
internal fun muteHintText(untilMs: Long?, nowMs: Long, zone: ZoneId, clock: (ZonedDateTime) -> String, day: (ZonedDateTime) -> String): String {
    if (untilMs == null) return "Muted until you turn it back on"
    val end = Instant.ofEpochMilli(untilMs).atZone(zone)
    val sameDay = end.toLocalDate() == Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
    return if (sameDay) "Muted until ${clock(end)}" else "Muted until ${day(end)} ${clock(end)}"
}
