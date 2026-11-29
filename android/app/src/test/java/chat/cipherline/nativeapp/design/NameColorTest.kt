package chat.cipherline.nativeapp.design

import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Light-theme sweep: role colours readable on every theme (desktop readableNameColor); twin of iOS NameColorTests. */
class NameColorTest {
    private fun rgb(v: Long) = Color(v)
    private val light = listOf(rgb(0xFFFFF8EE), rgb(0xFFFFFFFF), rgb(0xFFFBF4E8))
    private val dark = listOf(rgb(0xFF0B0F1E), rgb(0xFF131A30), rgb(0xFF0A1120))
    private val midnight = listOf(rgb(0xFF000000), rgb(0xFF0A0C12), rgb(0xFF05060A))

    @Test fun darkKeepsTheColourExactly() { val y = rgb(0xFFFFE066); assertEquals(y, ClNameColor.readable(y, 1.0, dark)) }

    @Test fun lightDarkensPaleRoleColoursToAA() {
        for (v in listOf(0xFFFFE066, 0xFF7CFFB2, 0xFF25E0C8, 0xFFF472B6, 0xFF94A3B8, 0xFFFFFFFF)) {
            val out = ClNameColor.readable(rgb(v), 4.5, light)
            for (g in light) assertTrue("${v.toString(16)} on $g", ClNameColor.contrast(out, g) >= 4.49)
        }
    }

    @Test fun readableColourPassesThrough() { val navy = rgb(0xFF1D4ED8); assertEquals(navy, ClNameColor.readable(navy, 4.5, light)) }

    @Test fun darkThemesWithAFloorLighten() {
        val deepBlue = rgb(0xFF1E3A8A)
        val out = ClNameColor.readable(deepBlue, 4.5, midnight)
        assertTrue(ClNameColor.contrast(out, midnight[1]) >= 4.49)
        assertTrue(ClNameColor.luminance(out) > ClNameColor.luminance(deepBlue))
    }

    @Test fun hueIsKept() {
        val out = ClNameColor.readable(rgb(0xFFF472B6), 4.5, light)
        assertTrue(out.red > out.green); assertTrue(out.blue > out.green)
    }
}
