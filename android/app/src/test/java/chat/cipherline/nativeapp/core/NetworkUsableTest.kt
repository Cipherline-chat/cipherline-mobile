package chat.cipherline.nativeapp.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkUsableTest {
    @Test fun noActiveNetworkIsADefiniteNo() = assertFalse(networkUsable(false, null)!!)
    @Test fun noActiveNetworkIsNoEvenIfCapsLookFine() = assertFalse(networkUsable(false, true)!!)
    @Test fun activeNetworkWithInternetIsUsable() = assertTrue(networkUsable(true, true)!!)
    @Test fun activeNetworkWithoutInternetIsNo() = assertFalse(networkUsable(true, false)!!)
    @Test fun unreadableCapabilitiesAreUnknownSoTheGatewayDialsAsBefore() = assertNull(networkUsable(true, null))
    @Test fun neverAnswersNoForAUsableNetwork() = assertEquals(true, networkUsable(true, true))
}
