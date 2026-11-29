package chat.cipherline.nativeapp.design

import org.junit.Assert.assertEquals
import org.junit.Test

/** Owner rule 2026-11-19: a server icon animates only for the server you are in. Twin: iOS ServerIconRuleTests. */
class ServerIconRuleTest {
    @Test fun currentServerPlays() = assertEquals(true, shouldAnimateServerIcon(isCurrentServer = true, reducedMotion = false))
    @Test fun otherServerIsStill() = assertEquals(false, shouldAnimateServerIcon(isCurrentServer = false, reducedMotion = false))
    @Test fun reducedMotionStopsTheCurrentServer() = assertEquals(false, shouldAnimateServerIcon(true, reducedMotion = true))
    @Test fun autoplayOffStopsTheCurrentServer() = assertEquals(false, shouldAnimateServerIcon(true, false, autoplayGifs = false))
    @Test fun noServerOpenMeansEverythingStill() {
        val current: String? = null
        assertEquals(false, shouldAnimateServerIcon(isCurrentServer = "s1" == current, reducedMotion = false))
    }
    @Test fun exhaustive() {
        for (c in listOf(true, false)) for (r in listOf(true, false)) for (a in listOf(true, false))
            assertEquals(c && !r && a, shouldAnimateServerIcon(c, r, a))
    }
}
