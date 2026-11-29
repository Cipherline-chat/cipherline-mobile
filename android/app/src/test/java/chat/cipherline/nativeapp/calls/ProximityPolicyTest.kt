package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ProximityPolicyTest {
    @Test fun audioOnlyEarpieceBlanks() = assertTrue(ProximityPolicy.mayBlank(true, false, false, false))
    @Test fun otherRoutesNeverBlank() = assertFalse(ProximityPolicy.mayBlank(false, false, false, false))
    @Test fun ownCameraKeepsScreenOn() = assertFalse(ProximityPolicy.mayBlank(true, true, false, false))
    @Test fun ownShareKeepsScreenOn() = assertFalse(ProximityPolicy.mayBlank(true, false, true, false))
    @Test fun remoteVideoKeepsScreenOn() = assertFalse(ProximityPolicy.mayBlank(true, false, false, true))
    @Test fun everyVideoCombinationOnEarpieceKeepsScreenOn() {
        for (c in listOf(false, true)) for (s in listOf(false, true)) for (r in listOf(false, true))
            assertTrue(ProximityPolicy.mayBlank(true, c, s, r) == (!c && !s && !r))
    }
}
