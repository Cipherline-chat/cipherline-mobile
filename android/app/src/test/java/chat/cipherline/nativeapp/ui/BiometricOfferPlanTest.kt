package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.ui.BiometricOfferPlan.Capability
import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class BiometricOfferPlanTest {
    @Test fun offersAfterPinSetWhenBiometricsReadyAndOff() {
        assertTrue(BiometricOfferPlan.shouldOffer(pinJustSet = true, capability = Capability.Ready, alreadyEnabled = false))
    }
    @Test fun skipsWhenNoPinWasJustSet() {
        assertFalse(BiometricOfferPlan.shouldOffer(false, Capability.Ready, false))
    }
    @Test fun skipsSilentlyWhenNotEnrolledOrUnavailable() {
        assertFalse(BiometricOfferPlan.shouldOffer(true, Capability.NotEnrolled, false))
        assertFalse(BiometricOfferPlan.shouldOffer(true, Capability.Unavailable, false))
    }
    @Test fun skipsWhenAlreadyEnabled() {
        assertFalse(BiometricOfferPlan.shouldOffer(true, Capability.Ready, true))
    }
    @Test fun everyCombinationOnlyTheOneAboveOffers() {
        var offers = 0
        for (p in listOf(true, false)) for (c in Capability.values()) for (a in listOf(true, false)) if (BiometricOfferPlan.shouldOffer(p, c, a)) offers++
        assertTrue(offers == 1)
    }
}
