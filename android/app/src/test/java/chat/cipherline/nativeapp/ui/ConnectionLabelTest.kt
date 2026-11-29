package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** offline-banner: only a real outage says anything in a header; a socket closed on purpose or not started never says "Offline". */
class ConnectionLabelTest {
    @Test fun openAndPausedAndStoppedSayNothingInAHeader() {
        for (s in listOf("Open", "Paused", "Stopped", "")) assertNull(s, connectionLabel(s))
    }
    @Test fun anOutageAndASlowStartAreNamed() {
        assertEquals("Reconnecting…", connectionLabel("Reconnecting { in_ms: 2000, attempt: 3 }"))
        assertEquals("Connecting…", connectionLabel("Connecting"))
    }
    @Test fun onlyReconnectingIsAnOutage() {
        assertTrue(connectionIsOutage("Reconnecting { in_ms: 1, attempt: 1 }"))
        for (s in listOf("Open", "Connecting", "Paused", "Stopped")) assertFalse(s, connectionIsOutage(s))
    }
    @Test fun diagnosticsStillSaysWhatTheSocketIsDoing() {
        assertEquals("Paused (app in the background)", connectionRawLabel("Paused"))
        assertEquals("Not connected", connectionRawLabel("Stopped"))
        assertEquals("Connected", connectionRawLabel("Open"))
    }
}
