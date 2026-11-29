package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** callservice-fgs: the foreground-service contract decisions. */
class CallFgsPolicyTest {
    private val mic = CallFgsPolicy.TYPE_MICROPHONE
    private val cam = CallFgsPolicy.TYPE_CAMERA
    private val short = CallFgsPolicy.TYPE_SHORT_SERVICE

    @Test fun `always ends with a type that needs no prerequisite`() {
        for (sdk in listOf(26, 29, 30, 33, 34, 36, 37)) for (c in listOf(true, false)) for (m in listOf(true, false)) for (k in listOf(true, false)) {
            val a = CallFgsPolicy.attempts(sdk, c, m, k)
            assertTrue(a.isNotEmpty(), "sdk=$sdk")
            val floor = a.last()
            assertEquals(0, floor and (mic or cam), "floor must not need mic/camera: sdk=$sdk $a")
        }
    }
    @Test fun `microphone type only when RECORD_AUDIO is held`() {
        assertEquals(listOf(short), CallFgsPolicy.attempts(37, false, false, true))
        assertEquals(listOf(mic, short), CallFgsPolicy.attempts(37, false, true, false))
    }
    @Test fun `camera type needs both the camera on and CAMERA granted`() {
        assertEquals(listOf(mic or cam, short), CallFgsPolicy.attempts(36, true, true, true))
        assertEquals(listOf(mic, short), CallFgsPolicy.attempts(36, true, true, false))
        assertEquals(listOf(mic, short), CallFgsPolicy.attempts(36, false, true, true))
    }
    @Test fun `old releases use no type`() {
        assertEquals(listOf(0), CallFgsPolicy.attempts(29, true, true, true))
        assertEquals(listOf(mic, 0), CallFgsPolicy.attempts(33, false, true, true))
        assertEquals(listOf(0), CallFgsPolicy.attempts(33, false, false, false))
    }
    @Test fun `degraded means no microphone yet`() {
        assertTrue(CallFgsPolicy.isDegraded(37, short))
        assertFalse(CallFgsPolicy.isDegraded(37, mic or cam))
        assertFalse(CallFgsPolicy.isDegraded(29, 0))
    }

    @Test fun `stop with nothing started does nothing`() = assertEquals(FgsGate.Stop.NOTHING, FgsGate().requestStop())
    @Test fun `stop after the service foregrounded stops now`() {
        val g = FgsGate(); g.requestStart(); assertFalse(g.commandForegrounded())
        assertEquals(FgsGate.Stop.NOW, g.requestStop()); assertEquals(FgsGate.Stop.NOTHING, g.requestStop())
    }
    @Test fun `stop between start and onStartCommand is deferred then the service stops itself`() {
        val g = FgsGate(); g.requestStart()
        assertEquals(FgsGate.Stop.DEFERRED, g.requestStop())
        assertTrue(g.commandForegrounded())
        assertEquals(FgsGate.Stop.NOTHING, g.requestStop())
    }
    @Test fun `a new start cancels a deferred stop`() {
        val g = FgsGate(); g.requestStart(); g.requestStop(); g.requestStart()
        assertFalse(g.commandForegrounded()); assertFalse(g.commandForegrounded())
    }
    @Test fun `two starts in flight stop only after the last foregrounds`() {
        val g = FgsGate(); g.requestStart(); g.requestStart(); g.requestStop()
        assertFalse(g.commandForegrounded()); assertTrue(g.commandForegrounded())
    }
    @Test fun `a refused start is no longer in flight`() {
        val g = FgsGate(); g.requestStart(); g.startRefused()
        assertEquals(FgsGate.Stop.NOTHING, g.requestStop())
    }
}

class TransferFgsPolicyTest {
    private val ds = TransferFgsPolicy.TYPE_DATA_SYNC
    private val short = CallFgsPolicy.TYPE_SHORT_SERVICE

    @Test fun `dataSync first then a no-prerequisite floor`() {
        assertEquals(listOf(ds, short), TransferFgsPolicy.attempts(37))
        assertEquals(listOf(ds, short), TransferFgsPolicy.attempts(34))
        assertEquals(listOf(ds, 0), TransferFgsPolicy.attempts(30))
        assertEquals(listOf(0), TransferFgsPolicy.attempts(28))
    }
    @Test fun `starts only for a live transfer with no service`() {
        assertTrue(TransferFgsPolicy.shouldStart(true, false, 1_000, 0))
        assertFalse(TransferFgsPolicy.shouldStart(false, false, 1_000, 0))
        assertFalse(TransferFgsPolicy.shouldStart(true, true, 1_000, 0))
    }
    @Test fun `a fresh refusal or timeout is not retried until the backoff passes`() {
        val t0 = 100_000L
        assertFalse(TransferFgsPolicy.shouldStart(true, false, t0 + 1_000, t0))
        assertFalse(TransferFgsPolicy.shouldStart(true, false, t0 + TransferFgsPolicy.RETRY_BACKOFF_MS - 1, t0))
        assertTrue(TransferFgsPolicy.shouldStart(true, false, t0 + TransferFgsPolicy.RETRY_BACKOFF_MS, t0))
    }
    @Test fun `a stop racing the start is deferred and honoured once foreground`() {
        val g = FgsGate(); g.requestStart()
        assertEquals(FgsGate.Stop.DEFERRED, g.requestStop())
        assertTrue(g.commandForegrounded())
    }
}
