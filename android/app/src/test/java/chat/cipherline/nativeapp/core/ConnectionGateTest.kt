package chat.cipherline.nativeapp.core

import chat.cipherline.nativeapp.ui.bgDuration
import org.junit.Assert.assertEquals
import org.junit.Test

class ConnectionGateTest {
    @Test fun onScreenEveryStateReachesTheScreens() {
        for (s in listOf("Open", "Connecting", "Reconnecting { in_ms: 1000, attempt: 1 }", "Paused", "Stopped")) assertEquals(s, ConnGate.Pass, connectionGate(true, s))
    }
    @Test fun backgroundedAnOpenIsHeldForTheReturn() = assertEquals(ConnGate.HoldOpen, connectionGate(false, "Open"))
    @Test fun backgroundedEveryOtherStateIsDropped() {
        for (s in listOf("Connecting", "Paused", "Stopped")) assertEquals(s, ConnGate.Drop, connectionGate(false, s))
    }
    // offline-banner: the judge announces an outage once; dropping it off screen left the header saying "connected" over a really offline phone.
    @Test fun backgroundedAnOutageStillReachesTheScreens() = assertEquals(ConnGate.Pass, connectionGate(false, "Reconnecting { in_ms: 1000, attempt: 1 }"))
}

class BgDurationTest {
    @Test fun seconds() = assertEquals("45 s", bgDuration(45))
    @Test fun minutes() = assertEquals("3 min 20 s", bgDuration(200))
    @Test fun hours() = assertEquals("2 h 05 min", bgDuration(2 * 3600 + 5 * 60 + 30))
    @Test fun zero() = assertEquals("0 s", bgDuration(0))
}
