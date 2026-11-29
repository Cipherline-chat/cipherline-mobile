package chat.cipherline.nativeapp.design

import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

/** The Compose glue around the core's accessibility rules (design/A11y.kt). */
class A11yRulesTest {
    private val body = TextStyle(fontSize = 15.sp, lineHeight = 20.5.sp)

    @Test fun defaultsLeaveTheStyleUntouched() = assertSame(body, A11yRules.messageStyle(body, 1f, false, false))

    @Test fun textSizeScalesSizeAndLineHeightTogether() {
        val s = A11yRules.messageStyle(body, 24f / 15f, false, false)
        assertEquals(24f, s.fontSize.value, 0.001f)
        assertEquals(20.5f * 1.6f, s.lineHeight.value, 0.001f)
    }

    @Test fun relaxedLeadingIsOneAndAQuarterTimes() {
        val s = A11yRules.messageStyle(body, 1f, true, false)
        assertEquals(15f, s.fontSize.value, 0.001f)
        assertEquals(20.5f * 1.25f, s.lineHeight.value, 0.001f)
    }

    @Test fun wideTrackingIsDesktopsPointZeroSixEm() = assertEquals(0.06.em, A11yRules.messageStyle(body, 1f, false, true).letterSpacing)

    @Test fun unspecifiedLineHeightStaysUnspecified() {
        val s = A11yRules.messageStyle(TextStyle(fontSize = 12.sp), 2f, true, false)
        assertEquals(24f, s.fontSize.value, 0.001f)
        assertEquals(androidx.compose.ui.unit.TextUnit.Unspecified, s.lineHeight)
    }

    // Same table as core `image_mode_matches_desktop` (cl_sync::a11y).
    @Test fun imageModeMatchesTheCore() {
        assertEquals("always", A11yRules.imageMode(null, "gif", true, false))
        assertEquals("hover", A11yRules.imageMode(null, "gif", false, false))
        assertEquals("always", A11yRules.imageMode(null, "emoji", false, false))
        assertEquals("never", A11yRules.imageMode("never", "avatar", true, false))
        assertEquals("hover", A11yRules.imageMode(null, "emoji", true, true))
        assertEquals("never", A11yRules.imageMode("never", "gif", true, true))
        assertEquals("always", A11yRules.imageMode("bogus", "gif", true, false))
    }

    @Test fun noticeNeverShorterThanTheOsTimeout() {
        assertEquals(8000L, A11yRules.atLeastOs(4000, 8000))
        assertEquals(8000L, A11yRules.atLeastOs(8000, 4000))
    }

    @Test fun sliderIndexMapsToSteps() {
        val steps = listOf(80, 90, 100, 110, 125, 150, 175, 200)
        assertEquals(80, A11yRules.stepAt(steps, -3f))
        assertEquals(125, A11yRules.stepAt(steps, 4f))
        assertEquals(200, A11yRules.stepAt(steps, 99f))
        assertEquals(2, A11yRules.indexOf(steps, 100, 100))
        assertEquals(2, A11yRules.indexOf(steps, 105, 100), "not a step = the default's index")
    }

    private fun assertEquals(expected: Int, actual: Int, @Suppress("UNUSED_PARAMETER") why: String) = org.junit.Assert.assertEquals(expected.toLong(), actual.toLong())
}

class A11yBoldTextTest {
    @Test fun osBoldTextAddsWeightWithinBounds() {
        org.junit.Assert.assertEquals(701, A11yRules.adjustWeight(androidx.compose.ui.text.font.FontWeight(400), 300).weight)
        org.junit.Assert.assertEquals(991, A11yRules.adjustWeight(androidx.compose.ui.text.font.FontWeight(800), 300).weight)
        // Applied twice (a message style that is also drawn through rn()): no extra weight.
        val once = A11yRules.adjustWeight(androidx.compose.ui.text.font.FontWeight(400), 300)
        org.junit.Assert.assertEquals(once, A11yRules.adjustWeight(once, 300))
        org.junit.Assert.assertEquals(400, A11yRules.adjustWeight(androidx.compose.ui.text.font.FontWeight(400), 0).weight)
    }
}
