package chat.cipherline.nativeapp.ui

import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import kotlin.test.Test
import kotlin.test.assertEquals

/** Desktop `mutedHint` wording (utils/channelMute.ts): same words, same-day vs later-day, no end. */
class MuteHintTest {
    private val zone = ZoneId.of("America/Chicago")
    private val now = ZonedDateTime.of(2026, 11, 21, 14, 0, 0, 0, zone).toInstant().toEpochMilli()
    private val h12 = { t: ZonedDateTime -> DateTimeFormatter.ofPattern("h:mm a", java.util.Locale.US).format(t) }
    private val h24 = { t: ZonedDateTime -> DateTimeFormatter.ofPattern("HH:mm", java.util.Locale.US).format(t) }
    private val day = { t: ZonedDateTime -> DateTimeFormatter.ofPattern("EEE", java.util.Locale.US).format(t) }

    @Test fun untilTurnedOffHasNoTime() {
        assertEquals("Muted until you turn it back on", muteHintText(null, now, zone, h12, day))
    }

    @Test fun sameDayShowsOnlyTheClock() {
        assertEquals("Muted until 3:45 PM", muteHintText(now + 105 * 60_000, now, zone, h12, day))
        assertEquals("Muted until 15:45", muteHintText(now + 105 * 60_000, now, zone, h24, day))   // follows the Time format setting
    }

    @Test fun aLaterDayNamesTheDay() {
        // 8 hours from 2 PM Saturday is 10 PM the same day; 24 hours from it is Sunday 2 PM.
        assertEquals("Muted until 10:00 PM", muteHintText(now + 8 * 3_600_000, now, zone, h12, day))
        assertEquals("Muted until Sun 2:00 PM", muteHintText(now + 24 * 3_600_000, now, zone, h12, day))
    }
}
