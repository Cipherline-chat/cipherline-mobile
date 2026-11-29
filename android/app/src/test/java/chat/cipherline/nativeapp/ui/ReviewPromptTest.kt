package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The Android "rate the app" dialog's fixed parts. WHEN it shows is decided (and tested) in the Rust core, `cl_sync::review_prompt`
 * (account age, open days, 20th message, 2-minute call, 120-day cooldown, stop after Rate it).
 */
class ReviewPromptTest {
    @Test fun rateItTriesThePlayAppThenTheWebListing() {
        assertEquals(
            listOf("market://details?id=chat.cipherline.app", "https://play.google.com/store/apps/details?id=chat.cipherline.app"),
            ReviewPrompt.listingUris(),
        )
    }

    @Test fun theCopyIsTheAgreedWordingWithNoScreeningQuestion() {
        assertEquals("Enjoying Cipherline?", ReviewPrompt.TITLE)
        assertEquals("A quick rating helps other people find a private place to chat.", ReviewPrompt.BODY)
        assertEquals("Rate it", ReviewPrompt.RATE)
        assertEquals("Not now", ReviewPrompt.NOT_NOW)
        // Review gating: the dialog never asks whether the person is happy, so there is no branch on the answer.
        assertFalse(ReviewPrompt.BODY.contains("happy", ignoreCase = true))
    }

    @Test fun anErrorInThisSessionIsRemembered() {
        assertFalse(ReviewPrompt.errorThisSession)
        ReviewPrompt.noteError()
        assertTrue(ReviewPrompt.errorThisSession)
    }
}
