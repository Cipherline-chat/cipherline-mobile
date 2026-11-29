package chat.cipherline.nativeapp.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.LinearGradient
import androidx.compose.ui.graphics.SolidColor
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import uniffi.cl_ffi.ChannelFfi

/** Lane desktop-gaps: the app-side pieces that are pure (the rules themselves are core-tested in cl-sync). */
class DesktopGapsTest {
    @Test fun aSwatchIsSolidWithoutASecondColourAndAGradientWithOne() {
        val red = Color(0xFFFF0000); val blue = Color(0xFF0000FF)
        assertEquals(SolidColor(red), roleSwatchBrush(red, null))
        assertEquals(SolidColor(red), roleSwatchBrush(red, red), "the same colour twice is solid")
        assertTrue(roleSwatchBrush(red, blue) is LinearGradient)
    }

    @Test fun channelRecordsBuiltTheOldWayStillCompileAndDefaultToOff() {
        // Every new ChannelFfi field has a default: galleries / tests that predate them keep working and mean "off".
        val c = ChannelFfi("c", "s", "text", "general", null, null, null, null, 0u, 0u, 0u, 0u, false, 0uL)
        assertEquals(0u, c.slowmodeSeconds)
        assertEquals(false, c.ageRestricted)
        assertEquals(false, c.ageGated)
    }
}
