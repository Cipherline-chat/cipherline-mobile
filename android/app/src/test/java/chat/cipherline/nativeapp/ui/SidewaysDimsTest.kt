package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** photo-orient: a size an older build stored for a camera photo is the swapped twin of the upright decode; nothing else is "sideways". */
class SidewaysDimsTest {
    @Test fun swappedTwinIsDetected() {
        assertTrue(sidewaysDims(4000, 3000, 1024, 1365))   // stored landscape, really a portrait
        assertTrue(sidewaysDims(3000, 4000, 1365, 1024))
    }

    @Test fun matchingSizesAndSquaresAreNot() {
        assertFalse(sidewaysDims(4000, 3000, 1365, 1024))   // already agrees
        assertFalse(sidewaysDims(1000, 1000, 800, 800))     // square: swapping changes nothing
        assertFalse(sidewaysDims(null, null, 100, 200))
        assertFalse(sidewaysDims(0, 0, 100, 200))
        assertFalse(sidewaysDims(1600, 900, 1024, 1024))    // unrelated shape: do not "fix" it
    }
}
